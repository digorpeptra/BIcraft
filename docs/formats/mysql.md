# MySQL connector (client/server protocol, as implemented in `crates/mysql`)

Status: implemented 2026-12-02 (G21). `MySQL.Database(server, database [, options])` in BIcraft's
Power Query evaluator, over MySQL's classic client/server protocol on TCP, encrypted with TLS by
default, signing in with a user name and password. Opt-in like the other database connectors
([data-sources.md](data-sources.md), *Connectors*): it runs only for
`allow_connectors: ["mysql"]` (CLI `--allow-connector mysql`).

**Sources.** Public documentation only: the MySQL Source Code Documentation's *Client/Server
Protocol* pages on dev.mysql.com (*MySQL Packets*, *Basic Data Types* (fixed and length-encoded
integers and strings), *Connection Phase* (`Protocol::HandshakeV10`, `Protocol::SSLRequest`,
`Protocol::HandshakeResponse41`, `Protocol::AuthSwitchRequest`, `Protocol::AuthMoreData`),
*Authentication Methods* (`mysql_native_password`, `caching_sha2_password` and its *Caching_sha2
authentication exchanges*), *Capabilities Flags*, *OK_Packet* (its status flags), *ERR_Packet*, *EOF_Packet*, `COM_PING`,
*Text Protocol* (`COM_QUERY`, *Text Resultset*, `Protocol::ColumnDefinition41`, *Text Resultset
Row*), *Prepared Statements* (`COM_STMT_PREPARE` and its `COM_STMT_PREPARE_OK`, `COM_STMT_EXECUTE`,
`COM_STMT_CLOSE`), *Binary Protocol Resultset* and *Binary Protocol Value*, `enum_field_types` and
the column definition flags); the MySQL Reference Manual's *Data
Types* chapter (the text form of each type), `INFORMATION_SCHEMA.TABLES`, identifier quoting,
hexadecimal literals and character set introducers; Microsoft Learn's *Power Query MySQL
database connector* page and the Power Query M reference page `MySQL.Database` (the function,
its options, the authentication kinds, the supported capabilities). MySQL's own client libraries
and connectors (GPL) were not read; no GPL code or crate is used. The tests run against a
scripted server of our own (`crates/mysql/src/fake.rs`) and once against a real MySQL server
(below).

**A statement given up** (2026-12-29, G1096). When whoever asked leaves (a cancelled visual, a command whose time is over), the connection is closed and the server is asked on another one, signed in the same way, to end it: `KILL CONNECTION <id>`, the
identifier being the one of the handshake (MySQL Reference Manual, *KILL Statement*: a user may end its own threads). `KILL QUERY` passes over a statement the server has not begun. Tried on MariaDB 10.11.14.

## The function

`MySQL.Database(server, database [, options])`:

- **Server**: `host`, `host:port`, `[v6]:port` or a bare IPv6 address; port 3306 by default
  (the M reference: "the port may be optionally specified with the server, separated by a
  colon"). Credentials and privacy levels key it as `host:port` in lower case.
- **Options** (names from the M reference):

| Option | BIcraft |
|---|---|
| `Query` | the native statement, run as written; its first result set is the table (a statement without one, such as `SET`, is skipped) |
| `CommandTimeout` | the longest wait for an answer (1 s to 24 h; default 10 minutes, as the reference says) |
| `ConnectionTimeout` | the longest wait for the connection (1 s to 24 h; default 15 s) |
| `TreatTinyAsBoolean` | default true: a `TINYINT(1)` column is `logical`; false: a whole number |
| `ReturnSingleDatabase` | default false: the tables of every database the user sees; true: those of `database` only |
| `CreateNavigationProperties`, `NavigationPropertyNameGenerator` | accepted, not used (no relationship columns) |
| `Encoding` | `null` or `TextEncoding.Utf8` only (statements are sent in UTF-8); any other is an error |
| `OldGuids`, `HierarchicalNavigation` | `false` accepted; `true` is an error (not implemented) |

Any other option is an error. Learn lists the authentication kinds Windows, Database and Basic;
BIcraft signs in with a user name and password (Database / Basic), never with Windows
authentication.

## Navigation

One listing statement over `information_schema.TABLES` (`TABLE_SCHEMA`, `TABLE_NAME`,
`TABLE_TYPE`), which shows only the tables a user has privileges on: every database but
`information_schema`, `mysql`, `performance_schema` and `sys`, or with `ReturnSingleDatabase =
true` only `TABLE_SCHEMA = DATABASE()`. Each row has `Name` (`database.table`), `Schema` (the
database), `Item` and `Kind` (`View` for `VIEW`, else `Table`), the navigation shape of
`Sql.Database` and `PostgreSQL.Database`: `Source{[Schema="shop",Item="orders"]}[Data]`. The
Get data Navigator writes that step (`source.navigate {kind: "mysql", server, database,
query?}`). Stored functions, which the M reference also lists, are not. A table's columns come
from `SELECT * FROM `db`.`table` LIMIT 0` (column definitions, no rows). This shape was **not
compared with what Desktop writes** (Desktop's MySQL connector needs Oracle's Connector/NET,
which is not installed on the test machine).

## Connection

| Step | What BIcraft sends / accepts |
|---|---|
| TCP | to the host and port of the query only |
| Handshake | protocol version 10 only; the server must offer `CLIENT_PROTOCOL_41`, `CLIENT_SECURE_CONNECTION` and `CLIENT_PLUGIN_AUTH` (MySQL 5.5 and later); an `ERR_Packet` in its place is the server's error |
| TLS | by default: the server must offer `CLIENT_SSL`, else the connection is refused; BIcraft sends `SSLRequest` and runs rustls (TLS 1.2 or 1.3) on the bare stream, checking the certificate against the Mozilla roots of `webpki-roots` plus `BICRAFT_MYSQL_CA_FILE` (PEM); `BICRAFT_MYSQL_TRUST_SERVER_CERTIFICATE=1` accepts any certificate (a server's self-generated one); `BICRAFT_MYSQL_ENCRYPT=0` connects without TLS |
| Capabilities | `LONG_PASSWORD`, `LONG_FLAG`, `CONNECT_WITH_DB`, `PROTOCOL_41`, `TRANSACTIONS`, `SECURE_CONNECTION`, `MULTI_STATEMENTS`, `MULTI_RESULTS`, `PLUGIN_AUTH`, `PLUGIN_AUTH_LENENC_CLIENT_DATA` (those the server offers), `SSL` with TLS; never `LOCAL_FILES`, and a `LOAD DATA LOCAL` request (`0xFB`) is refused; not `DEPRECATE_EOF` (result sets end with `EOF_Packet`s) |
| Collation | `utf8mb4_general_ci` (id 45): results come in UTF-8 |
| Sign-in | the method the handshake names, then any `AuthSwitchRequest`: `mysql_native_password` (`SHA1(password) XOR SHA1(nonce + SHA1(SHA1(password)))`), `caching_sha2_password` (fast path `SHA256(password) XOR SHA256(SHA256(SHA256(password)) + nonce)`; after `0x01 0x04`, the full path, the password itself, sent only inside TLS), `sha256_password` and `mysql_clear_password` (the password, inside TLS only). Without TLS, the full path is refused with an explanation (the RSA exchange that protects it on plain connections is not implemented); other methods (Kerberos, LDAP SASL, PAM, …) are refused |
| Queries | `COM_QUERY` (text protocol); the answer is read to its end: `OK_Packet`s, result sets (column count, `ColumnDefinition41`s, EOF, text rows, EOF) chained by `SERVER_MORE_RESULTS_EXISTS`, or an `ERR_Packet` |
| Bound values | only a `Value.NativeQuery` with parameters, and the statements folded over it (since 2026-12-12): `COM_STMT_PREPARE` with the `?` text; its `COM_STMT_PREPARE_OK` (statement id, column and parameter counts, then their definitions, each list ending with an EOF) must count as many parameters as BIcraft binds, else the statement is closed and the query refused; `COM_STMT_EXECUTE` (no cursor, one iteration, the null bitmap, the types sent with the values: null `MYSQL_TYPE_NULL`, logical `TINY` 1 or 0, whole number up to 2^53 `LONGLONG`, other number `DOUBLE`, text `VAR_STRING` in utf8mb4, binary `BLOB`); the answer as above with binary rows; `COM_STMT_CLOSE` once the answer was read to its end (a server error included). A prepared statement holds one statement: a multi-statement query with parameters is the server's error |
| Reuse | `COM_PING` before a connection of the session's pool is used again ([data-sources.md](data-sources.md) "MySQL", *Connections*) |
| End | `COM_QUIT` when the connection is dropped |

A server error is the M error `MySQL: <code> (<SQLSTATE>): <message>` (a `DataSource.Error`,
catchable with `try`); SQLSTATE class `28` or error 1045 is a credentials error.

The rows of the first result set are handed over as they arrive, in chunks of 65,536
(`Source::fetch_chunked`, see [data-sources.md](data-sources.md) "Interface"), so a refresh never
holds the whole answer; a chunk the receiver refuses ends the read and the connection is dropped.
For a refresh each value is decoded from the packet into its column (`Source::fetch_columns`),
one reused packet buffer for the whole answer.

**Binary rows** (an execution's answer): `0x00`, a null bitmap of (columns + 9) / 8 bytes whose
bits start at 2, then each value that is not null by its column type: `TINY` 1 byte, `SHORT` and
`YEAR` 2, `LONG`, `INT24` and `FLOAT` 4, `LONGLONG` and `DOUBLE` 8 (little-endian, signed unless
`UNSIGNED`); `DATE`, `DATETIME` and `TIMESTAMP` a length byte (0, 4, 7 or 11) then year (2
bytes), month, day, hour, minute, second, microseconds (4 bytes); `TIME` a length byte (0, 8 or
12) then the sign, days (4 bytes), hours, minutes, seconds, microseconds; every other known type a
length-encoded string (decimals as digits, text, bytes, `BIT` big-endian). Each number, date and
time is written in the text form a text row carries (a `FLOAT` in its shortest single-precision
form, so `0.1` reads as the text row's `0.1`; the days of a `TIME` counted in its hours) and read
by the text decoder, so both protocols give the same values and refuse the same ones. A column
type without a known binary layout (one the text path would read as text) is refused with its
code before any row is read; a value for a `NULL` column, a value cut short, a date or time of
another length, more than 999,999 microseconds, a sign byte other than 0 or 1, or bytes after the
last value are errors, and the connection is dropped.

**Hostile answers.** A payload (its 16 MiB packets joined) is at most 512 MiB and a value
256 MiB; every length and every sequence id is checked before it is used, and buffers grow only
with bytes that arrived; a result over the evaluator's `max_rows` is an error; an answer out of
order, cut short, a row with more values than columns, a column count outside 1–4096 or an
invalid length-encoded integer is an error and the connection is dropped, never reused. A
statement must be answered within `CommandTimeout` however slowly the server sends, the sign-in
within the connect and command timeouts ([checks.md](../dev/checks.md#servers-that-never-stop)). The
fuzz smoke test `mysql_packets` ([checks.md](../dev/checks.md#fuzzing)) runs mutated handshakes, sign-ins,
`COM_STMT_PREPARE_OK`s and result sets (text and binary rows) through the parsers and every
decoder.

## Types

From the column definition: the type code (`enum_field_types`), the `UNSIGNED` and `BINARY`
flags, the collation id (63 is binary) and the length. Values come as text, `BIT` as its bytes
(big-endian).

| MySQL | M type | Folded comparisons |
|---|---|---|
| `TINYINT(1)` (`BOOL`), with `TreatTinyAsBoolean` | `logical` (any value but 0 is true) | none |
| `TINYINT` | `Int8.Type` (`Int16.Type` unsigned) | all |
| `SMALLINT`, `YEAR` | `Int16.Type` (`SMALLINT UNSIGNED`: `Int32.Type`) | all |
| `MEDIUMINT` | `Int32.Type` | all |
| `INT` | `Int32.Type` (unsigned: `Int64.Type`) | all |
| `BIGINT` | `Int64.Type` | all |
| `BIGINT UNSIGNED` | `Decimal.Type` (up to 18446744073709551615, the exact text) | all |
| `DECIMAL`, `NUMERIC` | `Decimal.Type` (the exact text) | all |
| `FLOAT` | `Single.Type` | none (single precision) |
| `DOUBLE` | `Double.Type` | all |
| `BIT(1)` | `logical` | none |
| `BIT(2)`–`BIT(63)` | `Int64.Type` | none |
| `BIT(64)` | `Decimal.Type` | none |
| `DATE` | `date`; a zero date (`0000-00-00`, a zero month or day) is null, and counts, groups, compares and sorts as one in folded queries: `TO_DAYS(c) >= 366` holds for the real dates alone (MySQL 8.4, MariaDB 11, observed), where `c >= DATE '0001-01-01'` lets `2020-00-10` through. An index on the column still serves a range of dates, no longer the first rows by date nor the last one | all (`DATE 'YYYY-MM-DD'`) |
| `DATETIME`, `TIMESTAMP` | `datetime` (to the microsecond; `TIMESTAMP` in the session's time zone); a zero date is null | none |
| `TIME` | `time`; a value outside 00:00:00–23:59:59 (MySQL's `TIME` spans ±838 hours) is an error naming the column | none |
| `CHAR`, `VARCHAR`, `TEXT` types, `ENUM`, `SET`, `JSON` | `text` | none (see below) |
| `BINARY`, `VARBINARY`, `BLOB` types, `GEOMETRY`, `VECTOR` | `binary` | none |
| the `NULL` type | `any` | none |

Text is never compared or grouped at the source by default: MySQL's usual collations ignore
case (and accents), and its `_bin` collations ignore trailing spaces, so a filter, sort, group or
join on a text column runs in BIcraft, with M's ordinal comparison. A result's column
descriptions give the collation the values were sent in (the connection's), not the column's,
so since 2026-12-13 the connector reads each text column's character set and collation from
`information_schema.COLUMNS` (`TABLE_SCHEMA` and `TABLE_NAME` as hexadecimal literals, once per
table and connector call; a failure, or a table the listing does not hold, leaves the text
uncompared). Only utf8mb4 columns change, since every text BIcraft sends is a utf8mb4 literal
(MySQL Reference Manual, *Collation Coercibility in Expressions*: the column's collation wins, and
the literal converts to its character set without loss only there): `utf8mb4_0900_bin` and
MariaDB's `utf8mb4_nopad_bin` (`NO PAD`, byte comparison) compare exactly, so filters and groups
fold on them; `utf8mb4_bin` (`PAD SPACE`) compares up to trailing spaces, folded as SQL Server's
`BIN2` text for DirectQuery's stored texts; any other utf8mb4 collation groups and compares
exactly up to trailing spaces under an explicit `COLLATE utf8mb4_bin` (*The binary Collation
Compared to _bin Collations*, *Trailing Space Handling in Comparisons*), which DirectQuery's
grouped query writes on the group key, on a text list and, since the same day, on the column of
a filter's `=`, `<>` or `IN` in `WHERE` (`` `c` COLLATE utf8mb4_bin IN (_utf8mb4 X'…') ``).
Since 2026-12-21 (G10) a text column of another character set (latin1, utf8mb3, …), whatever
its collation, is compared converted to utf8mb4, the text the connection receives, under
`utf8mb4_bin`: `` CONVERT(`c` USING utf8mb4) COLLATE utf8mb4_bin `` wherever a utf8mb4 column
gets `COLLATE utf8mb4_bin` (MySQL Reference Manual, *CONVERT*; `COLLATE utf8mb4_bin` on the
column itself is an error, and a `latin1_bin` comparison would convert the utf8mb4 literal to
latin1, a character it lacks becoming `?`). The binary character set is bytes, not text.
A `UNION ALL` (`Table.Combine`, a table of several partitions) gives a `TINYINT(1)` column the
width 4 in its answer, on MySQL 8.4 and MariaDB 10.11 alike (observed on 2026-12-23): the
connector reads there as `logical` the columns that are so in their table. The mapping follows the protocol and
the values; it was **not compared with Desktop's MySQL connector**, whose own mapping Learn does
not document.

## SQL and folding

Selection, removal, filters, lists (`IN`), `Table.FirstN` (`LIMIT n`), sorts, groups (integer
sums as `CAST(SUM(x) AS SIGNED)`, MySQL summing integers as `DECIMAL`, but M's own sums of a `BIGINT`
column, left as that `DECIMAL`: the cast cuts a sum past 64 bits to the largest without an error,
observed on 2026-12-23; `COUNT`; without keys
`HAVING COUNT(*) > 0`) and left joins fold into one `SELECT`, with the rules of *Query
folding* ([data-sources.md](data-sources.md)). MySQL sorts nulls first ascending and last
descending, M's order, so sorts carry no null clause. Identifiers are in backticks (doubled
inside); constants are written so they read the same under any `sql_mode` (`ANSI_QUOTES`,
`NO_BACKSLASH_ESCAPES`): numbers, `TRUE`/`FALSE`, `DATE 'YYYY-MM-DD'` (years 1–9999; another
year is an error), text as `_utf8mb4 X'…'` (its UTF-8 bytes in hexadecimal). View native query
shows that `SELECT`, or the `[Query=…]` text as written. `Value.NativeQuery` runs on the database;
its parameters' markers become `?` and their values are bound to a prepared statement, never
written into the text (2026-12-12; *Connection*, "Bound values"), so View native query shows the
`?` ([data-sources.md](data-sources.md), *Native queries*).
Desktop offers MySQL for import only (Learn's supported capabilities); BIcraft's DirectQuery (`view.set_direct_query
{allow_connectors: ["mysql"]}`) runs on it too: visuals answered from folded groups give the values
of the rows (an engine test against the fake server).

## Credentials

`source.credentials {kind: "mysql", server, user, password}` (or `clear`) keeps a user name and
password per server in the session's memory only; without one, `BICRAFT_MYSQL_USER` and
`BICRAFT_MYSQL_PASSWORD`. The password is never written, logged, returned, shown in `Debug` or
put in an error. `source.settings` lists the server with the credential kind `database`;
`source.privacy {kind: "mysql"}` sets its level, and the firewall treats it as a source of kind
`mysql` named by its server text as written. Home › Get data › MySQL database takes the server,
the database, an optional SQL statement, a user and a password; Data source settings edits or
clears the user and password.

## Azure Database for MySQL (2026-12-12, G21)

Source: Microsoft Learn, Power Query connector page "Azure Database for MySQL"
(`power-query/connectors/azure-database-mysql`): the connector's function is
`AzureDatabaseForMySQL.Database`, the server `<name>.mysql.database.azure.com[:3306]`, and the
page says the Flexible Server enforces encrypted connections by default. BIcraft runs
`AzureDatabaseForMySQL.Database(server, database)` through the MySQL connector exactly as
`MySQL.Database` (credentials and privacy kind `mysql`, `allow_connectors: ["mysql"]`), except that
an Azure server, named by that function or by a host under `.mysql.database.azure.com` (or
`.mysql.database.usgovcloudapi.net`, `.mysql.database.chinacloudapi.cn`), is refused before any
connection when `BICRAFT_MYSQL_ENCRYPT=0` turned TLS off, so no password or scramble goes out in
clear. A `user@server` user name goes as typed. A Microsoft Entra sign-in is the Entra user or
group and an access token as the password, which the server asks for through
`mysql_clear_password` and BIcraft sends inside TLS only; passwords up to 16,384 characters are
taken for it. Get data's *Azure Database for MySQL* entry writes the function's navigation query
(`source.navigate {kind: azure_mysql}`, no SQL statement). Learn lists the connector for Power BI
semantic models and Power Query Online; whether Desktop's Get data offers it was not checked in
this change. **No real Azure server was tried**: tested against the fake server
(`azure_servers_run_over_tls_only` in `tests/fake_mysql.rs`,
`the_azure_mysql_entry_writes_its_function_and_loads_rows` in `crates/ui`).

## MariaDB (2026-12-13, G21)

Sources: Microsoft Learn, Power Query connector page "MariaDB" (`power-query/connectors/mariadb`:
the function `MariaDB.Contents`, the data source `servername:portnumber;databasename` with the
port and the database optional, an optional database argument, an optional logical
`CreateNavigationProperties`, Basic authentication, and a Navigator that lists the databases when
none is given and the tables and views of the database otherwise); the M signature corpus
(`MariaDB.Contents`, 1 to 3 arguments); MariaDB's public protocol documentation, *Connection*
(`mariadb.com/kb/en/connection/`), *OK_Packet* and *EOF_Packet*. No MariaDB source code was read.

**The function.** `MariaDB.Contents(server [, database [, CreateNavigationProperties]])` runs
through the MySQL connector's client as its own connector, `mariadb` (`allow_connectors:
["mariadb"]`, CLI `--allow-connector mariadb`; `MySqlConnector::mariadb`). The server is the MySQL
server text, optionally followed by `;database`; a database argument that is text and not empty
wins, and naming two different databases is an error. `CreateNavigationProperties` may be a
logical or null (no relationship columns are made either way); any other third argument, or a
database that is not text or null, is an error. The connection settings are the MySQL connector's
(`BICRAFT_MYSQL_CA_FILE`, `_TRUST_SERVER_CERTIFICATE`, `_ENCRYPT`: TLS by default) and its pool.

**Navigation.** By `Name` and `Kind`, as the Navigator Learn describes:

| Call | Root | Then |
|---|---|---|
| with a database | its tables and views (`Kind` `Table` or `View`, `Name` the table): `Source{[Name="orders",Kind="Table"]}[Data]` | |
| without one | the databases that hold a table or view the user may see (`Kind` `Database`) | `Source{[Name="shop",Kind="Database"]}[Data]{[Name="orders",Kind="Table"]}[Data]` |

Both are read from `information_schema.TABLES` with MySQL's statements (`TABLE_SCHEMA =
DATABASE()` with a database, every database but the system ones without one), so a database with
no table is not listed. Get data's *MariaDB* entry writes `MariaDB.Contents(server[, database])`
then a `<database>_Database` step (without a database) and a `<table>_Table` or `_View` step
(`source.navigate {kind: "mariadb", server, database?}`). This shape was **not compared with what
Desktop writes**: Learn shows no M, and Desktop's MariaDB connector needs MariaDB's ODBC driver,
which is not installed on the test machine.

**On the wire.** MariaDB speaks MySQL's protocol; what differs, per MariaDB's *Connection* page:

| | MariaDB | BIcraft |
|---|---|---|
| Server version | MariaDB 10 prefixes it with `5.5.5-` (`5.5.5-10.11.6-MariaDB-…`); 11.0 and later by default not | only shown in messages; never parsed |
| `CLIENT_MYSQL` (bit 0, MySQL's `CLIENT_LONG_PASSWORD`) | cleared by servers that announce MariaDB's own capabilities | asked for only when offered, so not with such a server |
| MariaDB's capabilities (`MARIADB_CLIENT_PROGRESS` 1 << 32, `_COM_MULTI` 1 << 33, `_STMT_BULK_OPERATIONS` 1 << 34, `_EXTENDED_METADATA` 1 << 35, `_CACHE_METADATA` 1 << 36, `_BULK_UNIT_RESULTS` 1 << 37) | in the handshake's last 4 reserved bytes when `CLIENT_MYSQL` is cleared; the client's in the last 4 of its 23 reserved bytes | never asked for: those bytes stay zero, so result sets keep MySQL's layout (column definitions without extended metadata, `EOF_Packet`s, as `DEPRECATE_EOF` is not asked for either) |
| No database | a handshake response without `CLIENT_CONNECT_WITH_DB` carries no database field | sent so when the call names no database (MySQL's connector always names one); every statement then names `database`.`table` |
| Sign-in | `mysql_native_password`, `mysql_clear_password` (TLS only), `client_ed25519`, `parsec`, PAM (`dialog`), GSSAPI | the first two; the others are refused with their name |

**SQL.** MariaDB takes the statements BIcraft writes for MySQL (backticks, `_utf8mb4 X'…'`
literals, `DATE '…'`, `CAST(… AS SIGNED)`, `LIMIT`, `COLLATE utf8mb4_bin`), so folding and
DirectQuery's grouped query are MySQL's. Text columns' collations come from
`information_schema.COLUMNS` as for MySQL (see *Types*): MariaDB's `utf8mb4_nopad_bin` compares
exactly; its other utf8mb4 collations, such as MariaDB 11's default `utf8mb4_uca1400_ai_ci`, group
and compare under an explicit `COLLATE utf8mb4_bin`, which MariaDB has.

**Credentials and messages.** `source.credentials {kind: "mariadb", server, user, password}` keeps
a user name and password per server (`host:port`, the `;database` left out: one credential serves
every database of the server) in memory only; without one, `BICRAFT_MARIADB_USER` and
`BICRAFT_MARIADB_PASSWORD`. `source.settings` lists the server with kind `mariadb`;
`source.privacy {kind: "mariadb"}` sets its level, the firewall naming it by the server text as
written. Protocol and server errors read `MySQL: …` (the client's), MariaDB using MySQL's error
codes; a missing credential names MariaDB.

**Tested** against the fake server's MariaDB mode only (`Script::mariadb`: the `5.5.5-` greeting,
`CLIENT_MYSQL` cleared and MariaDB's capabilities offered, a client asking for any of them
refused): `mariadb_contents_runs_over_the_mysql_client` (`tests/fake_mysql.rs`: both navigation
shapes, `server;database`, folding, the sign-in without a database), the engine test
`mariadb_from_get_data_to_refresh`, the DirectQuery fold test
`mariadb_iterators_and_text_conditions_are_sent_in_the_group_by` and the Get data UI test
`the_mariadb_entry_lists_every_database_and_loads_rows`. MariaDB 10.11.14 was read through `MySQL.Database` (2026-12-23, without TLS).

**On MariaDB 11.8.10 over TLS only** (2026-12-31, G1307; `require_secure_transport`, a certificate of an authority of our own; `oracles/real-servers/mariadb.sh` starts it, tests in
`crates/mysql/tests/fake_mysql/mariadb_server.rs`), through `MariaDB.Contents`, with and without a database, and through `MySQL.Database`: the authority given by `BICRAFT_MYSQL_CA_FILE` and an unknown one refused;
a wrong password, a connection without TLS and an account of `ed25519` told plainly; a table, a view; `UUID` and `INET6` as texts, `DECIMAL(65,0)`, `DECIMAL(38,38)`, `BIGINT UNSIGNED`, a moment of 1850, `JSON`, `ENUM`, `SET`, `BIT(1)`, a text of 600 KB;
binary and geometry columns left out of a load; zero dates; a million rows; statements stopped at 24 moments each and gone from the server. Random folded queries of seeds drawn that day, under the server's default collation
`utf8mb4_uca1400_ai_ci`, and the steps on doubles, give what they give over the rows imported.

## SingleStore (2026-12-15, G21)

Sources: Microsoft Learn, Power Query connector page "SingleStore"
(`power-query/connectors/singlestore`, updated 2026-12-02: the connector is owned by SingleStore,
its data source kind `SingleStoreODBC`, the entry function `SingleStoreODBC.Contents(ServerAddr,
Database [, options])` with a server such as `127.0.0.1:3306`, a required database and an options
record with no documented field; Windows (Kerberos) and Basic sign-in, Basic only for
SingleStore's cloud service; Import and DirectQuery; an optional native query). SingleStore's
documentation (`docs.singlestore.com`, *Connect with MySQL*, *Connect to SingleStore Helios using
TLS/SSL*, *Connect Power BI Desktop to SingleStore*): "SingleStore is wire-compatible with MySQL",
port 3306, TLS with a server certificate (a user may be made to `REQUIRE SSL`),
`mysql_native_password` in its client example; Desktop's connector needs SingleStore's ODBC driver
installed.

**The function.** BIcraft runs `SingleStoreODBC.Contents(server, database [, options])` through
the MySQL connector (`allow_connectors: ["mysql"]`, credentials and privacy kind `mysql`,
`BICRAFT_MYSQL_USER` / `_PASSWORD`, the MySQL TLS settings): SingleStore's ODBC driver speaks the
MySQL protocol, which BIcraft's client speaks itself, so no driver is needed. The server is the
MySQL server text (`host[:port]`, port 3306); a server text holding `=` (an ODBC data source name
or connection string) is refused, as BIcraft reads no ODBC data source. The database is required.
An options record with any field is refused (Learn documents none), and so are
`SingleStoreODBC.Query`, `.Database` and `.DataSource`, whose signatures Learn does not give.
Windows (Kerberos) sign-in is not supported.

**Navigation.** Learn does not describe the Navigator; BIcraft lists the database's tables and
views (`information_schema.TABLES` of that database, as `MySQL.Database` with
`ReturnSingleDatabase`) by `Name` and `Kind` (`Table`, `View`), the shape of `MariaDB.Contents`
with a database, so a table's query is `SingleStoreODBC.Contents(server, database)` then
`<table>_Table = Source{[Name=…,Kind="Table"]}[Data]`. Not compared with Desktop.

**Folding.** As `MySQL.Database`'s: one `SELECT` in MySQL's SQL, which SingleStore accepts as a
MySQL-compatible server; DirectQuery's grouped query too. A SQL statement runs through
`Value.NativeQuery` on the database (Get data offers none).

**Tested** against the fake MySQL server only: `singlestore_contents_runs_over_the_mysql_client`
(`tests/fake_mysql.rs`: navigation, a folded load, a DSN and an option refused, a missing
credential refused before any connection), the option checks of `options_are_checked`, and the
Get data UI test `the_singlestore_entry_writes_its_function_and_loads_rows`. **No real SingleStore
server was tried**: its catalog, collations, types and SQL dialect are MySQL's as BIcraft reads
them, unchecked against SingleStore.

## Tested

Unit tests (framing and split packets, length-encoded integers, error packets, both scrambles
checked the way a server checks them, the type kinds and every value form, the SQL), 10 tests
against the fake server (Desktop's navigation step loaded with every type, the values and M
types at the source, one folded `SELECT` for the common steps, the listing, `ReturnSingleDatabase`
and a multi-statement `[Query=…]`, every sign-in method with and without TLS and with
authentication switches both ways, refused sign-ins and connections, server errors as M errors,
row caps and hostile answers, since 2026-12-08 `sources_sharing_a_pool_sign_in_once`; since
2026-12-12 `native_query_parameters_are_bound_to_a_prepared_statement`,
`binary_rows_decode_as_text_rows`, a table of every type read as text rows and as binary rows to
the same values, and `hostile_binary_answers_are_errors`, with unit tests of the execution packet,
binary rows and every binary value form), the fuzz smoke test, 5 engine tests (credentials, Navigator,
preview, load, refresh, folding indicators, native query, privacy, refusals, DirectQuery groups,
`mysql_visual_evaluations_sign_in_once`) and one Get data UI
test. Seen failing first: asking for `LOCAL_FILES`, or sending the full-path password without
TLS, turns the fake-server tests red.

The opt-in live test `real_server_opt_in` in `crates/mysql/tests/fake_mysql.rs` runs when
`BICRAFT_MYSQL_TEST_SERVER` is set (with `BICRAFT_MYSQL_USER`, `BICRAFT_MYSQL_PASSWORD`,
optionally `BICRAFT_MYSQL_TEST_DATABASE`, default `bicraft_test`, which must exist, and the TLS
variables above): it creates and drops `bicraft_live_types` (27 columns of the types above),
checks the M types and values, and runs a folded filter and group through the evaluator. Run on
2026-12-02 on Linux (WSL Ubuntu) against MySQL 8.4.13 (Ubuntu's `mysql-server-core` package, a
private instance on 127.0.0.1 stopped and deleted afterwards): with TLS and its self-generated
certificate (`BICRAFT_MYSQL_TRUST_SERVER_CERTIFICATE=1`) for a `caching_sha2_password` user
(full path, then fast path) and a `mysql_native_password` user, and without TLS for both (the
fast path of the cached user); all passed. After `FLUSH PRIVILEGES` emptied the server's cache,
the `caching_sha2_password` user without TLS was refused with the explanation above, as
designed.

## Not done

The RSA public-key exchange of `caching_sha2_password` and `sha256_password` on unencrypted
connections; `OldGuids` and `HierarchicalNavigation`; stored functions in the navigation table;
text folding on columns whose collation could not be read; prepared statements
against a real server (the bound values, the binary rows and how a server reads a `BLOB`-typed
value as bytes are tested against the fake server only); cursors and `COM_STMT_SEND_LONG_DATA`
(a value goes in the execution's packets);
MariaDB-specific sign-in methods (`ed25519`, `parsec`) and
the MariaDB Navigator's M against Desktop's; compression;
the error texts, the navigation shape and the type mapping against Desktop's connector.
