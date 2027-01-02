# SQL Server connector (TDS, as implemented in `crates/sqlserver`)

Status: implemented 2026-11-18 (M11 lot 11). `Sql.Database(server, database, [options])` and
`Sql.Databases(server, [options])` in BIcraft's Power Query evaluator, over TDS 7.4 on TCP,
always encrypted, with SQL Server authentication. Opt-in like Databricks
([data-sources.md](data-sources.md), *Connectors*): the connector runs only for
`allow_connectors: ["sqlserver"]`.

**Sources.** Public specifications only: `[MS-TDS]` *Tabular Data Stream Protocol* (Microsoft
Open Specifications: packet header, PRELOGIN, TLS inside PRELOGIN, LOGIN7, SQLBatch with
ALL_HEADERS, the token stream, TYPE_INFO and the data type encodings, collations, PLP, ENVCHANGE
routing and transactions), `[MC-SQLR]` *SQL Server Resolution Protocol* (instance port over UDP 1434), the T-SQL
reference on Microsoft Learn (`sys.objects`, `sys.schemas`, `sys.databases`, `HAS_DBACCESS`,
`TOP`, `DATEFROMPARTS`, quoted identifiers) and the Power Query M reference (`Sql.Database`,
`Sql.Databases` and their options). The tests run against a scripted server of our own
(`crates/sqlserver/src/fake.rs`); since 2026-12-23 it is also checked against a real SQL Server
(*Checked against a real server*).

## Connection

| Step | What BIcraft sends / accepts |
|---|---|
| Server text | `host`, `host,port`, `host\instance`, `tcp:` prefix, `(local)`, `.`; an instance without a port asks the SQL Server Browser (`CLNT_UCAST_INST`, UDP 1434, 3 s) |
| PRELOGIN | version, `ENCRYPTION = ENCRYPT_ON`, `INSTOPT`, `THREADID`, `MARS` off; an answer of `ENCRYPT_OFF` or `ENCRYPT_NOT_SUP` is refused: nothing is sent unencrypted |
| TLS | rustls (TLS 1.2 and 1.3), handshake records wrapped in PRELOGIN packets as `[MS-TDS]` 2.2.6.5 says, then raw TLS for the rest of the connection; the server certificate is checked against the Mozilla roots (webpki-roots), the PEM file of `BICRAFT_SQLSERVER_CA_FILE`, and the name typed; `BICRAFT_SQLSERVER_TRUST_SERVER_CERTIFICATE=1` skips the check (Desktop's *Trust server certificate*). The certificate a SQL Server given none makes for itself is an X.509 version 1 one, which the certificate reader refuses: when any certificate is trusted, the handshake's signature under a certificate that cannot be read is not checked (a signature under a certificate nobody vouches for says nothing about the server); without that trust the connection is refused |
| LOGIN7 | TDS 7.4, packet size 4096 (the server's `PACKETSIZE` change is followed), the user, the password (nibble-swapped and XOR `0xA5`, as the spec says), the database, application name `BIcraft`, client library `bicraft` |
| Packets | a message longer than a packet is sent packet by packet, each a TLS record of its own (2026-12-23): SQL Server 2022 closed the connection on a record that held more than one, so every statement past about 2 000 characters failed (*the server's answer ended early*) |
| Routing | an `ENVCHANGE` type 20 (Azure SQL gateway) is followed once, to the host and port it names |
| Batch | one `SQLBatch` per statement, with the transaction descriptor header; the answer is read token by token, every value bounded (256 MiB per value, 4096 columns) |

Timeouts: connection 15 s (`ConnectionTimeout` option), each statement 10 minutes
(`CommandTimeout` option, 1 s to 24 h). The statement's timeout bounds its whole answer, not only
each read: a server that sends one byte within each read timeout is still stopped there, and the
login within the connect and command timeouts ([checks.md](../dev/checks.md#servers-that-never-stop)).

**Connections.** BIcraft's own design (2026-12-08, `bicraft_data::pool`, the shape of
PostgreSQL's in [data-sources.md](data-sources.md)): the connectors of one session share up to 4
idle connections, each kept for the server text's host, port and instance, the database, the
authentication (its kind, and the login and password, the domain account, or the access token:
a connection opened with one token is reused only while the token is the same) and the
connection settings it was opened with, at most 60 s. A source gives its connection back when
its last answer was read to the end without an `ERROR` token and outside a transaction
(`ENVCHANGE` 8 opens one, 9, 10 and 17 end it, `[MS-TDS]` 2.2.7.9); one of a `[Query=…]`
source never goes back, and one stopped in the middle of an answer or left after a server error
is dropped. Before reuse, an idle connection must answer the batch `SELECT 1` with one row
within 5 s (the bound and its reason are in [data-sources.md](data-sources.md) "PostgreSQL"),
else it is closed and another one logs in. A DirectQuery visual's evaluations (the query's
columns, a dimension's key check, whether the grouping folds, the grouped query) used to log in
once each, about ten times; they now log in once. Tested against the scripted server only
(`sources_sharing_a_pool_sign_in_once`, `sql_server_visual_evaluations_log_in_once`,
`a_silent_pooled_connection_is_replaced_within_the_check_bound`).

## Credentials

- SQL Server authentication: `source.credentials {server, user, password}` stores a login
  for the session, in memory, keyed by the normalized server name (`host[\instance][,port]`, lower
  case); without one, `BICRAFT_SQLSERVER_USER` and `BICRAFT_SQLSERVER_PASSWORD` of the process are
  used. They are read when a connection opens, never written to a file, the recovery journal
  (`Replay::Skip`), an answer, a log or `Debug` output.
- `source.credentials` is refused in server mode (a server session is shared) and to readers.
- Windows authentication (`authentication: "windows"`, 2026-12-01): `LOGIN7` with
  `OptionFlags2.fIntSecurity` and an NTLM `NEGOTIATE` in its SSPI field, the server's `SSPI`
  tokens (0xED) answered with SSPI messages (packet type 0x11); as the signed-in Windows user
  (Windows' SSPI) or as a given domain account (NTLMv2 in Rust). No Kerberos.
- Microsoft Entra ID (`source.sign_in`, 2026-12-01): `PRELOGIN` with `FEDAUTHREQUIRED`, `LOGIN7`
  with the `FEDAUTH` feature extension carrying the access token (security-token library, the
  server's echo and nonce), `FEATUREEXTACK` read. Tokens are never logged or shown; a sign-in
  comes after a stored login and before the environment variables. Both:
  [sign-in.md](../dev/sign-in.md).
- A refused login (errors 18452, 18456, 18470, 18486 to 18488) is a credentials error, which `try` cannot catch.

## Azure SQL, Synapse and SQL Managed Instance (2026-12-12, G21)

**Sources.** Microsoft Learn's Power Query connector pages "Azure SQL database"
(`power-query/connectors/azure-sql-database`) and "Azure Synapse Analytics (SQL DW)"
(`power-query/connectors/azure-sql-data-warehouse`) give `Sql.Database` and `Sql.Databases` as the
functions both connectors use; Learn has no Power Query page for SQL Managed Instance, which is a
SQL Server reached through the same connector. Server name forms come from Azure's public
documentation: `<server>.database.windows.net`, `<workspace>.sql.azuresynapse.net` and
`<workspace>-ondemand.sql.azuresynapse.net` (serverless endpoint),
`<instance>.public.<zone>.database.windows.net,3342` (a managed instance's public endpoint).

Get data has three entries of BIcraft's own wording, *Azure SQL database*, *Azure Synapse
Analytics SQL* and *Azure SQL Managed Instance*, each running `source.credentials {kind:
sqlserver}` and `source.navigate {kind: sqlserver}`: the same M as the SQL Server entry. What
these services need is already the connector's behaviour:

| Need | In BIcraft |
|---|---|
| Encryption (Azure SQL requires it) | always: an `ENCRYPT_OFF`/`ENCRYPT_NOT_SUP` answer is refused before `LOGIN7` (`refused_logins_and_connections` in `tests/fake_tds.rs`); there is no setting that turns TLS off, so an Azure name gets the same refusal |
| `login@server` | the login goes as typed in `LOGIN7` |
| Gateway redirect | `ENVCHANGE` routing followed once (*Connection*); parsed, never exercised against a fake or a real gateway |
| Microsoft Entra ID | `FEDAUTH` with an access token (*Credentials*), tested only against the scripted server (`entra_access_token_login_through_fedauth`) |

**No real Azure service was tried**: the three entries are tested against the scripted server
(`the_azure_sql_entries_write_sql_database_and_read_rows` in `crates/ui`).

## Dataverse (2026-12-14, G21)

**Sources.** Microsoft Learn: the Power Query connector page "Dataverse"
(`power-query/connectors/dataverse`, updated 2026-12-02), "Use SQL to query data"
(`power-apps/developer/data-platform/dataverse-sql-query`, 2026-06-02) and "How Dataverse SQL
differs from Transact-SQL" (`…/how-dataverse-sql-differs-from-transact-sql`, 2026-02-28).

The Dataverse connector's function is `CommonDataService.Database(server, options)`: `server` the
environment's domain (`<org>.crm.dynamics.com`, typed without `https://` or the trailing `/`),
optional (without it Desktop lists the environments the user can reach), and one documented
option, `CreateNavigationProperties` (relationship columns). The environment answers TDS on
port 1433 (5558 when 1433 is blocked, written `<org>.crm.dynamics.com,5558`), read-only,
Microsoft Entra ID only; SQL Server and Windows logins fail. Native queries go through
`Value.NativeQuery(Source, query, null, [EnableFolding=true])`.

BIcraft runs it in the SQL Server connector (`allow_connectors: ["sqlserver"]`):

| Need | In BIcraft |
|---|---|
| Server | the environment's domain, optionally `,port`; logged in to the environment's default database (`LOGIN7` with no database). Without a server, the function is refused: listing environments needs the Power Platform service, which BIcraft does not call. A `https://` address, an instance name or another option than `CreateNavigationProperties` (which changes nothing: BIcraft adds no relationship columns) is refused |
| Sign-in | only a Microsoft Entra access token (`FEDAUTH`): a stored login, a Windows account or the environment variables' login is refused before any connection. `source.sign_in {kind: sqlserver, server}` asks for a token whose resource is the environment's own URL (`https://<org>.crm[N].dynamics.com/.default`; Azure SQL's resource for other servers); without a sign-in, the error says to sign in |
| Navigation | the flat list of the SQL Server connector over `sys.objects` and `sys.schemas`: Dataverse's tables are in `dbo`, so each is named by its logical name alone; each item's `m` is `CommonDataService.Database(server){[Schema="dbo",Item=…]}[Data]` (`source.navigate {kind: dataverse, server}`) |
| Folding | the SQL Server connector's `SELECT` (columns, filter, sort, `TOP`, groupings, joins): Learn lists all of these in Dataverse's SQL |
| Native query | checked before it is sent: it must start with `SELECT` or `DECLARE`, and no word outside its literals, quoted names and comments may be one Learn lists as refused: DML (`INSERT`, `UPDATE`, `DELETE`, `MERGE`, `TRUNCATE`, `SELECT … INTO`), DDL, DCL, transactions, procedures (`EXEC`), control of flow, `WITH` (common table expressions, hints), `OPTION`, `OVER`, `ROLLUP`, `CUBE`, grouping sets, `FREETEXT`, `AT TIME ZONE` (`sql::dataverse_refusal`) |
| Relationships | not read: Dataverse's SQL refuses the metadata functions, so `Tables.GetRelationships` finds none |

**No real Dataverse environment was tried**: the connector is tested against the scripted
server taking tokens (`dataverse_signs_in_with_entra_only_and_reads_its_tables` in
`tests/fake_tds.rs`, `dataverse_lists_and_previews_its_tables_after_an_entra_sign_in_only` in
the engine's tests). Whether the environment answers the `sys.objects` listing, the token
resource and the type mapping of Dataverse's own column types (choice, lookup, owner) are
unverified. The legacy connector (`Cds.Entities`, over the OData Web API) is not run.

## Navigation

`Sql.Database(server, database)` is a navigation table of the database's user tables and views
(`sys.objects` types `U` and `V`, not `is_ms_shipped`), one row each:

| Column | Value |
|---|---|
| `Name` | `schema.item`, the item alone in `dbo` |
| `Data` | the table (lazy) |
| `Schema`, `Item` | the schema and the object name |
| `Kind` | `Table` or `View` |

so the query `Source{[Schema="dbo",Item="Orders"]}[Data]` finds its table without listing the
database again. `HierarchicalNavigation = true` lists the schemas first. `Sql.Databases(server)`
lists the databases the login may open (`HAS_DBACCESS`), `Kind = "Database"`. With `[Query =
"…"]`, `Sql.Database` is the result of that statement, sent as typed; nothing folds into it.

The Navigator (`source.navigate {kind: "sqlserver", server, database, query?}`) lists the same
items and writes each one's query:

```
let
    Source = Sql.Database("server", "database"),
    dbo_Orders = Source{[Schema="dbo",Item="Orders"]}[Data]
in
    dbo_Orders
```

Desktop 2.160.1233.0 wrote this query, and showed `dbo`'s items without their schema, against
BIcraft's scripted server ([desktop-connectors.md](desktop-connectors.md), 2026-12-14); no real
server was involved. Desktop's own driver signed in, listed, previewed and loaded once the fake
answered its version query with four columns and took its login-only encryption
(`PRELOGIN` `ENCRYPT_OFF`: TLS around `LOGIN7`, the session in clear text), which Desktop asks
for after the user agrees to connect without encryption. BIcraft's client still always encrypts
the whole session.

## Query folding

The steps of [data-sources.md](data-sources.md), *Query folding*, fold into one `SELECT`, plus
`Table.Sort`:

| M | T-SQL |
|---|---|
| `Table.SelectColumns`, `Table.RemoveColumns` | the column list (`[name]`, `]` doubled) |
| `Table.SelectRows` (comparisons below, `and`) | `WHERE`, `<>` as `(c <> v OR c IS NULL)` |
| `Table.Sort` | `ORDER BY`, a later sort's keys first; only before a `Table.FirstN` and only on non-text columns |
| `Table.FirstN(t, n)` | `TOP (n)` |
| `Table.Skip`, `Table.Range` after a sort by a unique key (2026-12-31) | `OFFSET m ROWS FETCH NEXT n ROWS ONLY` |
| a condition, a sort or a limit on groups; the steps over the rows of a query (2026-12-31) | `SELECT … FROM (SELECT …) AS [bicraft_groups]`, `[bicraft_rows]`: [data-sources.md](data-sources.md#query-folding) |

Constants are written as numbers (past 32 bits `CAST(n AS bigint)`: a bare one is a `numeric`), `1`/`0` for logicals and `DATEFROMPARTS(y, m, d)` for dates.
Comparisons fold on whole numbers, decimals, `float`, `bit` and `date` columns. Text never
folds (comparison or sort): SQL Server compares text by the column's collation, usually case- and
accent-insensitive and ignoring trailing spaces, while M compares code units exactly. `real`,
`datetimeoffset` and `time` columns do not fold. Everything else runs locally after the fetch,
as for Databricks. For DirectQuery's stored texts (2026-12-13), a character column whose
collation is not binary groups under its binary twin, `COLLATE Latin1_General_100_BIN2` on the
group key and on a text list of the grouped query: Microsoft Learn ("Collation and Unicode
support", *Binary collations*) gives `_BIN2` a comparison by code point for Unicode data and by
bytes for code-page data, so `nchar` / `nvarchar` values compare exactly up to trailing spaces
whatever their own collation, as do `char` / `varchar` values in Windows-1252 (that collation's
code page, so `COLLATE` converts no character); UTF-8 `char` / `varchar` take
`Latin1_General_100_BIN2_UTF8`, and other code pages kept the rows (`TypeInfo::binary_twin`).
A filter's `=`, `<>` or `IN` on such a column folds under the same collation in `WHERE`
(`[c] COLLATE Latin1_General_100_BIN2 IN (N'…')`). Since 2026-12-20 (G10) `char` / `varchar` in
the other single-byte Windows code pages take the `_100_BIN2` collation of their own code page
(`Czech_100_BIN2` for 1250, `Cyrillic_General_100_BIN2` 1251, `Greek_100_BIN2` 1253,
`Hebrew_100_BIN2` 1255, `Arabic_100_BIN2` 1256, `Lithuanian_100_BIN2` 1257,
`Vietnamese_100_BIN2` 1258, `Thai_100_BIN2` 874: Microsoft Learn, "Windows collation name"), and
since 2026-12-21 the others (Turkish 1254, whose collations upper-case `i` to `İ`; the double-byte code pages 932,
936, 949 and 950, where a `_BIN2` collation compares bytes and two byte sequences may decode to
one character; a code page BIcraft does not know) are compared as the Unicode text BIcraft reads
them as: `CAST([c] AS nvarchar(max)) COLLATE Latin1_General_100_BIN2` wherever another column
gets its `COLLATE`. Since 2026-12-31 a key under a binary Turkish or Azeri collation (`Turkish_BIN2`) is
compared so too when it is upper-cased for a join, for `UPPER('i')` is `İ` there. On SQL Server 2022, keys of `i`, `I`, `İ` and `ı` under `Turkish_BIN2` and
`Turkish_100_CI_AS` are joined, in a folded query and in a DirectQuery relationship, as the rows imported are.

### Code pages

`varchar`, `char` and `text` columns are read through `CAST(… AS nvarchar(n))` so that their
text arrives as UTF-16 whatever the code page. A native query's result is sent as it is: its
values are decoded from the code page of their collation (`crates/sqlserver/src/codepage.rs`,
2026-12-23): UTF-8, 1250 to 1258, 874, 437 and 850, and 932, 936, 949 and 950 since 2026-12-24. The code page of a collation is the one its
sort order id (`SQL_*` collations) or its LCID's language has, read from SQL Server 2022's own
answers to the documented `fn_helpcollations()` and `COLLATIONPROPERTY(name, 'CodePage')`; the
characters are Unicode's public mappings of the code pages (the WHATWG Encoding Standard's for the
double-byte ones). A value of Bosnian or Azeri (two scripts under one language id) or of a collation
without a code page is an error that asks for the cast, unless it is ASCII.

## Types

| SQL Server | M type |
|---|---|
| `tinyint`, `smallint`, `int`, `bigint` | `Int8.Type` … `Int64.Type` |
| `bit` | `logical` |
| `real` / `float` | `Single.Type` / `Double.Type` |
| `decimal`, `numeric`, `money`, `smallmoney` | `Decimal.Type` (a decimal number in the model) |
| `date` | `date` |
| `datetime`, `smalldatetime`, `datetime2` | `datetime` (`datetime` and `smalldatetime` to the millisecond, `datetime2` to 100 ns). Over DirectQuery a constant of .003 or .007 is compared with a `datetime` as one: 300ths of a second, which are no `datetime2(3)` since compatibility level 130 (*datetime2 (Transact-SQL)*; seen on SQL Server 2022) |
| `datetimeoffset` | `datetimezone` |
| `time` | `time` |
| `char`, `varchar`, `nchar`, `nvarchar`, `text`, `ntext`, `xml`, `uniqueidentifier` | `text` (a GUID in lower case) |
| `binary`, `varbinary`, `image`, CLR types | `binary` |
| `sql_variant` | `any`: each value has its own type (2026-12-23; refused before, with every other column of its table) |

A load into the model leaves the `binary` columns out and says so: the `SELECT` does not name them
(2026-12-23, [data-sources.md](data-sources.md#binary-columns)). A query that converts one
(`Binary.ToText`, `Binary.Length`) loads it.

A parameter of `Value.NativeQuery` is declared by its M type: `bit`, `bigint` or `float`,
`nvarchar(max)`, `varbinary(max)`, and since 2026-12-23 `date`, `time(3)`, `datetime2(3)` and
`datetimeoffset(3)`, written in the ISO 8601 form that Microsoft Learn (*datetime2*,
*datetimeoffset*, *time*) says does not depend on the session's language.

A CLR type's value (`hierarchyid`, `geography`, `geometry`) is always sent in chunks, whatever
longest length its column declares (`[MS-TDS]` 2.2.5.4.3).

A column of a native query without a name is `Column1`, `Column2`, … by its place, and a repeated
name gets `_1`, `_2`, … (BIcraft's choice, 2026-12-23: a table needs distinct names; what
Desktop shows was not observed).

## Errors

A server `ERROR` token of class 11 or more is a catchable `DataSource.Error` "Microsoft SQL: message"
(the prefix of Power Query's SQL Server errors; not compared with Desktop). Network, TLS and protocol failures
are connector errors. Readers of the token stream are fuzzed (`tds_tokens`,
[docs/dev/checks.md](../dev/checks.md#fuzzing)).

Only the first result set of a batch is read; counts and messages (`PRINT`, `RAISERROR` below
class 11) before it are skipped. An error after rows were sent fails the whole read: no partial
result is given.

## Checked against a real server

2026-12-23, SQL Server 2022 (16.0.4335.5, Developer edition, Linux container
`mcr.microsoft.com/mssql/server:2022-latest`). Its licence terms (*Microsoft SQL Server 2022
Developer, Express, Evaluation*, section 1.a.i) allow any device, third party shared ones
included, to design, develop, test and demonstrate one's programs, not production; they forbid
publishing benchmark results, so no timing is recorded.

`crates/sqlserver/tests/real_server.rs` runs when `BICRAFT_SQLSERVER_TEST_SERVER`,
`BICRAFT_SQLSERVER_USER` and `BICRAFT_SQLSERVER_PASSWORD` are set (with
`BICRAFT_SQLSERVER_TRUST_SERVER_CERTIFICATE=1` for the container's own certificate); it makes one
table in `tempdb` and drops it.

| Checked | Result |
|---|---|
| `PRELOGIN`, TLS 1.2 inside it, `LOGIN7` with a SQL login, a refused login | as written; the server's own certificate was refused even when trusted (fixed, *Connection*) |
| Every type of the table above at its limits, `varchar(max)` and `nvarchar(max)` of 100,000 characters, NULLs | `hierarchyid` shifted every column after it (fixed), `sql_variant` refused the table (fixed) |
| Navigation of `Sql.Database` and `Sql.Databases`, `Table.RowCount`, folded filters on numbers, dates, `datetime`, `datetime2` and text, `Table.Group`, `Table.Sort` with `Table.FirstN`, a join, a union, `Value.NativeQuery` with parameters and with folding | the rows M gives |
| A table with `rowversion`, `hierarchyid` and `geography` columns loaded as it is; date, time and date-and-time parameters of a native query | the other columns' rows; the values given |
| Native queries: several result sets, messages, an error after rows, a second batch separator, unnamed and repeated columns, Cyrillic, Polish and Greek `varchar` | unnamed or repeated columns failed the load and only Windows-1252 was read (fixed) |
| A statement past `CommandTimeout`, a database that does not exist | given up; the server's message |
| Statements of 10 to 20 000 characters (2026-12-23, G482) | those longer than a packet failed (fixed, *Connection*) |
| The same tests on SQL Server 2017 (14.0.3580.5) and 2019 (15.0.4520.7), with 200 drawn questions of each of six kinds over DirectQuery (2027-01-01) | the same answers; 2017 has no UTF-8 collation, which the test of every type asks for |
| A statement cancelled at 16 moments from 0 to 0.45 s, computing or sending rows, on 2017, 2019 and 2022 (2027-01-01) | each ends within 2 s and the server runs none of them any more |
| Random folded queries over difficult tables, DirectQuery visuals of a star schema and of difficult values (2026-12-23, G482) | those of the rows imported ([data-sources.md](data-sources.md), *Compared on real databases*) |

## Not done

- Kerberos (Windows authentication is NTLM only); Entra ID with a service principal, a managed
  identity or a password (only the interactive sign-in); `MultiSubnetFailover`, `MaxDegreeOfParallelism` and the
  other options listed in `IGNORED_OPTIONS` are accepted and change nothing.
- `Sql.Databases` is not offered by the Get data gallery (M only).
- Dataverse: no environment list without a server, no Dataverse (legacy) `Cds.Entities`, never
  run against a real environment (*Dataverse*).
- Never run against Azure SQL, a domain (Windows authentication), a named instance or
  SQL Server 2025 (its container does not start where this was tried): routing, the Browser lookup, NTLM and `FEDAUTH` are tested
  against our scripted server only.
- TDS 8.0 (*strict* encryption, TLS before `PRELOGIN`) is not offered.
- `Value.NativeQuery` takes no duration parameter (T-SQL has no such type).
- `HierarchicalNavigation`: a schema is found by `Name`, not by `Schema`; what Desktop writes was
  not observed.
