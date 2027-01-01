# Spark, Impala and Hive LLAP connectors (HiveServer2 protocol, as implemented in `crates/hive`)

Status: implemented 2026-12-13 (G21) from the public Thrift IDL and specifications below, tested against a scripted
server of our own (`crates/hive/src/fake.rs`), and tried on real servers since 2026-12-31 (G1307, *Tested*). `ApacheSpark.Tables(server, protocol [, options])`, `Impala.Database(server [, options])`,
`ApacheHiveLLAP.Database(server, database, thriftTransport [, options])` (2026-12-13) and
`AzureHiveLLAP.Database(server, database [, options])` (2026-12-13) in BIcraft's Power Query
evaluator, over the HiveServer2 `TCLIService` Thrift protocol. Opt-in like the other database
connectors ([data-sources.md](data-sources.md), *Connectors*): a caller registers
`HiveConnector` (named `spark`, `impala`, `hivellap` or `azurehivellap`) only when it allows it:
the engine does so for `allow_connectors: ["spark"]`, `["impala"]`, `["hivellap"]` and
`["azurehivellap"]` (*In the engine and the app* below).

**Sources.** Apache Hive's `service-rpc/if/TCLIService.thrift` (Apache-2.0; read as the
specification of the messages, field ids and enums: `OpenSession`, `ExecuteStatement`,
`GetOperationStatus`, `GetResultSetMetadata`, `FetchResults`, `GetSchemas`, `GetTables`,
`CancelOperation`, `CloseOperation`, `CloseSession`, `TTypeId`, `TColumn`, `TRowSet`,
`TStatus`). Apache Thrift's `doc/specs/thrift-binary-protocol.md` (the binary protocol: strict
message header, field headers, lists and maps) and `doc/specs/thrift-sasl-spec.txt` (the SASL
frames), both Apache-2.0. RFC 4616 (the SASL `PLAIN` mechanism) and RFC 7617 (HTTP basic
authentication). Microsoft Learn's connector pages `power-query/connectors/spark` (updated
2026-10-12: `ApacheSpark.Tables(server, protocol, options)`, protocols `SparkProtocol.Standard`
(0) and `SparkProtocol.HTTP` (2), the options `BatchSize`, `HierarchicalNavigation` and
`Implementation`, user name and password or Windows sign-in, DirectQuery) and
`power-query/connectors/impala-database` (updated 2026-12-03: `Impala.Database(server,
options)`, server `hostname:port`, port 21050 by default, the options `Implementation`,
`ConnectionTimeout` and `CommandTimeout`, Anonymous, Database or Windows sign-in, an encrypted
connection by default, Import and DirectQuery, Implementation `"2.0"` described as a HiveServer2
driver) and `power-query/connectors/hive-llap` (updated 2026-12-02: Import and DirectQuery, the
Thrift transports Standard (TCP) and HTTP, a server `http://host:port` with port 10500 (Standard)
or 10501 (HTTP) when none is given, Basic (user name and password) or Windows sign-in, encrypted
connections, the connector's deprecation from April 2026; no M function, constant or option is
named there). The two Hive LLAP functions' parameter counts come from Desktop 2.159.1231.0's
`#shared` (`crates/mlang/tests/oracle/m_signatures.json`: 3 to 4 and 2 to 3 arguments); their
parameter names, types and options from the PowerQuery.io mirror of Microsoft's M function
reference (`ApacheHiveLLAP.Database(server as text, database as text, thriftTransport as number,
optional options as record)`, `AzureHiveLLAP.Database(server as text, database as text,
optional options as record)`, the options `ConnectionTimeout` and `CommandTimeout`, read
2026-12-13). The protocol and transport constants, and the values each function's parameter type
allows, come from Power BI Desktop 2.160.1233.0 (*Constants seen in Desktop* below). Apache Hive's `HiveSessionImpl.configureSession` (Apache-2.0: a configuration key
starting `use:` makes its value the session's database, one starting `set:` sets a variable),
and Microsoft Learn's `azure/hdinsight/hadoop/apache-hadoop-connect-hive-jdbc-driver` (updated
2025-09-05: a cluster's HiveServer2 at `<cluster>.azurehdinsight.net:443` over HTTP with TLS,
HTTP path `/hive2`, the cluster login's user name and password). No GPL, LGPL or AGPL source was read; no code was
ported or generated from the IDL.

## The functions

`ApacheSpark.Tables(server, protocol [, options])`:

- **Server**: for the Standard protocol `host[:port]` (port 10000 by default); a URL's
  `scheme://` and path are dropped. For the HTTP protocol a URL `http[s]://host[:port][/path]`
  as Learn's example writes it (`"http://example.com:10000/cliservice"`), or `host[:port]`; the
  path defaults to `/cliservice` and the port to 10001 (`http`) or 443 (`https`). These defaults
  are the HiveServer2 ones, not taken from Desktop.
- **Protocol**: `0` (`SparkProtocol.Standard`: Thrift over TCP) or `2` (`SparkProtocol.HTTP`:
  Thrift over HTTP); any other number is refused. BIcraft's evaluator defines both constants
  with Learn's values, which Desktop's are, and `SparkProtocol.Azure` (1), which only
  `Spark.Tables` takes (below).
- **Options**: `BatchSize` (rows asked for by each fetch, 1 to 100 000; default 10 000),
  `HierarchicalNavigation` (logical: a database → table tree instead of the flat list),
  `Implementation` (`"1.0"`, `"2.0"` or null; accepted, BIcraft has one implementation; Learn
  documents `"2.0"` for the HTTP protocol only, and BIcraft refuses `"2.0"` with the Standard
  protocol as Learn says Desktop does), `ConnectionTimeout` and `CommandTimeout` (durations, as
  for the other connectors). Each option may be null, as Desktop's Get data writes the ones left
  empty ([desktop-connectors.md](desktop-connectors.md)). Any other option is refused with its
  name.

`Impala.Database(server [, options])`:

- **Server**: `host[:port]` (port 21050 by default, as Learn says).
- **Options**: `Implementation` (`"2.0"`, `"1.0"` or null; accepted, see above),
  `ConnectionTimeout`, `CommandTimeout` (each may be null). Any other option is refused.

`ApacheHiveLLAP.Database(server, database, thriftTransport [, options])`:

- **Server**: as Spark's, with Hive LLAP's ports: `host[:port]` for the Standard transport (port
  10500 by default), a URL `http[s]://host[:port][/path]` or `host[:port]` for HTTP (port 10501,
  or 443 for `https`; path `/cliservice`, HiveServer2's default, as Learn names none).
- **Database**: the database whose tables and views the call lists (text, not empty).
- **thriftTransport**: `1` (`HiveProtocol.Standard`: Thrift over TCP, SASL `PLAIN`) or `2`
  (`HiveProtocol.HTTP`), the constants and allowed values of Desktop's shared environment
  (below); any other number, `0` included, is refused naming the two. BIcraft's evaluator
  defines both constants. (Until 2026-12-13 BIcraft read the transports as `SparkProtocol`'s 0
  and 2, a guess Desktop disproved.)
- **Options**: `ConnectionTimeout` and `CommandTimeout` (durations). Any other option is refused
  with its name (`Implementation`, `BatchSize` included).

`AzureHiveLLAP.Database(server, database [, options])` (Azure HDInsight Interactive Query):

- **Server**: always Thrift over HTTP: `<cluster>.azurehdinsight.net` or a URL; port 443 and path
  `/hive2` by default, `https` unless `BICRAFT_AZUREHIVELLAP_ENCRYPT=0`.
- **Database** and **options**: as `ApacheHiveLLAP.Database`'s.

Credentials and privacy levels key a server as `host:port` in lower case (Spark and Hive LLAP
HTTP: the URL's `host:port`).

## Constants seen in Desktop

Power BI Desktop 2.160.1233.0 (Store), 2026-12-13: a blank query listing
`Record.FieldNames(#shared)` filtered to the connectors' prefixes (`Spark`, `Hive`, `Impala`,
`Odbc`, `ClickHouse`, `Vertica`, `Exasol`, `MariaDB` and names holding `Protocol` or
`Transport`), each value's kind and number, and `Type.FunctionParameters` of the connector
functions with the metadata of each parameter's type, evaluated by Desktop's refresh of the
synthetic project of `cargo xtask oracle-gen settle` and read from its table visuals. Recorded
(names and numbers only) in `crates/data/tests/desktop/shared_constants.json`.

| Name | Value |
|---|---|
| `HiveProtocol.Standard` | 1 |
| `HiveProtocol.HTTP` | 2 |
| `SparkProtocol.Standard` | 0 |
| `SparkProtocol.Azure` | 1 |
| `SparkProtocol.HTTP` | 2 |
| `HiveProtocol.Type`, `SparkProtocol.Type` | types (allowed values 1, 2 and 0, 1, 2) |

| Function, parameter | Allowed values (the parameter type's metadata) |
|---|---|
| `ApacheHiveLLAP.Database` `thriftTransport` (third, required) | 1, 2 |
| `ApacheSpark.Tables` `protocol` (second, required) | 0, 2 |
| `Spark.Tables` `protocol` | 0, 1, 2 |

No other constant of those prefixes exists (the other names are functions:
`ClickHouse.Database` takes `server`, `port`, then optional `database` and `options`;
`Impala.Database` and `AzureSpark.Tables` take `server` and optional `options`;
`AzureHiveLLAP.Database` takes `server`, `database` and optional `options`). BIcraft's
evaluator defines the five constants with these values (`connector_constants_are_desktops`
reads the recording) and Hive LLAP takes exactly the allowed transports
(`hive_llap_lists_its_database_on_each_transport`).

## Navigation

Learn does not describe the Navigator's columns. Spark's flat list and Impala's tree were
compared with what Desktop 2.160.1233.0 wrote and showed against the fake server
([desktop-connectors.md](desktop-connectors.md), 2026-12-14); Spark's tree and Hive LLAP's list
are BIcraft's shapes, **not compared with Desktop**:

- `Impala.Database`: the databases (`GetSchemas`), each a row `Name`, `Kind` = `Schema` (as
  Desktop's Navigator shows them); under each, its tables and views (`GetTables`), `Name`,
  `Kind` = `Table` or `View`, reached as
  `Source{[Name="db",Kind="Schema"]}[Data]{[Name="t",Kind="Table"]}[Data]`. A database asked
  as `Kind="Database"`, the form BIcraft wrote before 2026-12-14, is still found.
- `ApacheSpark.Tables`: a flat list of every table, `Name` `schema.table` (the table alone in
  `default`, as Desktop shows it), `Schema`, `Item`, `Kind` (`Table` or `View`), reached as
  `Source{[Schema="s",Item="t"]}[Data]`; with `HierarchicalNavigation = true`, a database
  (`Kind` = `Database`) → table tree.
- `ApacheHiveLLAP.Database` and `AzureHiveLLAP.Database`: the tables and views of the call's
  database (`GetTables` with that schema), `Name`, `Kind` = `Table` or `View`, reached as
  `Source{[Name="t",Kind="Table"]}[Data]`. The session opens in that database (`OpenSession`'s
  configuration `use:database`), so a native query's unqualified names read from it.

`Value.NativeQuery(Source, "…")` on the connector call's root runs the statement as written
(no parameters: HiveServer2 binds none; `EnableFolding = true` refused).

## Transports

All integers are big-endian (Thrift's binary protocol). Each request is one Thrift message:
the strict header (`80 01 00 01`, the method name, a sequence id), the request struct as field
1, then a stop byte. The reply carries the same name and sequence id, type 2, and the response
struct as field 0; a type-3 message (`TApplicationException`: field 1 the message, field 2 the
type) is an error.

| Protocol | Bytes on the wire | Sign-in | Encryption |
|---|---|---|---|
| Spark Standard | SASL frames on TCP: `START` (01) with the mechanism `PLAIN`, `COMPLETE` (05) with `\0user\0password`; the server's `COMPLETE` ends the negotiation (`BAD` 03 or `ERROR` 04: refused); then each message with a 4-byte length | user name and password (SASL `PLAIN`) | TLS from the first byte by default |
| Spark HTTP | each message the body of an HTTP `POST` to the URL, `Content-Type: application/x-thrift`; the reply is the response body | `Authorization: Basic` on every request | `https` by default (an `http://` URL is still sent over TLS) |
| Impala, Database | as Spark Standard (SASL `PLAIN`, Impala's LDAP sign-in) | user name and password | TLS by default |
| Impala, Anonymous | the messages alone on the TCP stream, no SASL and no length (HiveServer2's `NOSASL`) | none | TLS by default |
| Hive LLAP, Standard | as Spark Standard | user name and password (Learn's Basic) | TLS by default |
| Hive LLAP, HTTP; Azure HDInsight | as Spark HTTP (Azure: path `/hive2`, port 443) | `Authorization: Basic` (Azure: the cluster login) | `https` by default |

TLS is on by default; the certificate is checked against the bundled Mozilla roots and
`BICRAFT_SPARK_CA_FILE` / `BICRAFT_IMPALA_CA_FILE` / `BICRAFT_HIVELLAP_CA_FILE` /
`BICRAFT_AZUREHIVELLAP_CA_FILE` (for HTTP, the CA file replaces the bundled roots), for the host
name; `BICRAFT_<PRODUCT>_TRUST_SERVER_CERTIFICATE` (the same four prefixes) skips that check;
`BICRAFT_<PRODUCT>_ENCRYPT=0` connects without TLS (Learn: Desktop asks before an unencrypted
connection). A reply larger than `max_reply_bytes` (512 MiB) is refused before it is read.
Kerberos (Windows sign-in, Impala's `Realm`) is **not supported**: those sources need a user
name and password, or Impala's anonymous access.

## Session and statements

1. **OpenSession** (`TOpenSessionReq`): `client_protocol` V10 (9), the user name and password
   (for the SASL and HTTP transports the credential travels in the transport; the request
   repeats the user name), and for Spark and Hive LLAP the configuration
   `set:hiveconf:hive.resultset.use.unique.column.names = false`, so columns are not prefixed
   with their table (Hive's default prefixes them); for Hive LLAP also `use:database` = the
   call's database. The reply's `serverProtocolVersion` must be V6 (5) or later: column-based
   row sets (`TRowSet.columns`) came with V6; an older server is refused.
2. **ExecuteStatement** with `runAsync = true`, then **GetOperationStatus** until
   `FINISHED_STATE` (2), waiting 10 ms doubling to 1 s between polls, at most `CommandTimeout`
   (then **CancelOperation**). Spark 4.3.0 and Hive 4.2.1 hold each status answer back for up to 5 s while the
   statement runs (observed on 2026-12-31), so its time is mostly over in the middle of one: over HTTP the statement
   is then cancelled by a request of its own; over TCP, where the answer is still to come, the connection is
   closed, which ends the session and what it runs on both servers. The error says the time that has passed. `ERROR_STATE`, `CANCELED_STATE`, `CLOSED_STATE` or
   `TIMEDOUT_STATE` fail with the server's message.
3. **GetResultSetMetadata**: the columns (`TColumnDesc`: name, the first `TTypeEntry`, the
   precision and scale qualifiers of a decimal).
4. **FetchResults** (`FETCH_NEXT`, `maxRows` = the batch size) until a row set holds no rows
   (Hive sets `hasMoreRows` to false even when rows remain, so it is not trusted). Each
   `TColumn` holds the values of one column and a null bitmap (bit `i % 8` of byte `i / 8` set:
   row `i` is null). Columns of one row set must have the same length.
5. **CloseOperation** after the rows; **CloseSession** when the source is dropped (best effort).

On TCP a statement's calls must be answered within `CommandTimeout` however slowly the server
sends, and the sign-in within the connect and command timeouts; over HTTP each request is bounded
by `CommandTimeout`, and the fetches by the row cap ([checks.md](../dev/checks.md#servers-that-never-stop)).

A `TStatus` of `ERROR_STATUS` (3) or `INVALID_HANDLE_STATUS` (4) becomes the M error
`DataSource.Error` "Spark: error 10001 (42S02): Table not found: …" (the product, the
`errorCode`, the `sqlState`, the `errorMessage` without the Java stack trace Spark puts after it); `SQLSTATE` class 28 or a refused SASL
negotiation or HTTP 401 is a credentials error.

## Types

| `TTypeId` | M type | `TColumn` member |
|---|---|---|
| BOOLEAN | Logical | `boolVal` |
| TINYINT | Int8 | `byteVal` |
| SMALLINT | Int16 | `i16Val` |
| INT | Int32 | `i32Val` |
| BIGINT | Int64 | `i64Val` |
| FLOAT | Single | `doubleVal` |
| DOUBLE | Double | `doubleVal` |
| DECIMAL | Decimal | `stringVal`, the exact digits |
| STRING, VARCHAR, CHAR | Text | `stringVal` |
| DATE | Date | `stringVal`, `yyyy-mm-dd` |
| TIMESTAMP | DateTime | `stringVal`, `yyyy-mm-dd hh:mm:ss[.fffffffff]`, cut to 100 ns |
| BINARY | Binary | `binaryVal` (or `stringVal`'s bytes) |
| NULL | any | any member, every value null |
| ARRAY, MAP, STRUCT, UNIONTYPE, USER_DEFINED, VARIANT, INTERVAL_*, TIMESTAMP WITH LOCAL TIME ZONE, UNKNOWN | Text | `stringVal`, the server's text form |

Integers, `DOUBLE`, `DECIMAL`, `DATE`, `BOOLEAN` and text columns compare as M does (folded filters,
sorts, groups and joins); `CHAR`, `FLOAT` and timestamps do not. A value the column's type cannot read (a member of another type, a malformed date)
fails the query with the column's name.

## SQL and folding

`crates/hive/src/sql.rs`, written to the constructs the Spark SQL, HiveQL and Impala SQL
references document alike: identifiers in backticks (a backtick inside doubled),
text constants `'…'` with `\` and `'` escaped by a backslash (all three read backslash escapes
in string literals), dates `DATE 'yyyy-mm-dd'`, `TRUE`/`FALSE`, a row limit `LIMIT n` (no rows:
an outer `WHERE 1 = 0`), sorts `ASC NULLS FIRST` / `DESC NULLS LAST` (M's order), left joins of
subqueries, `GROUP BY` with `SUM`, `MIN`, `MAX`, `COUNT`; sums of small integers are cast to
`BIGINT`, a row expression computes in `BIGINT`, `DOUBLE` or exact decimals as the other
dialects do.

What the servers do otherwise than M over the same rows (observed on 2026-12-31 on Spark 4.3.0 and Hive 4.2.1, tables in
Parquet), and what is written:

| Point | Spark | Hive | Written |
|---|---|---|---|
| Names given with `AS` | as written | in lower case in the answer | the answer's columns take back the names of the query |
| A `BIGINT` constant beside a `DOUBLE` | compared | an error (`hive.strict.checks.type.safety`) | `CAST(n AS DOUBLE)` for one past an `INT` |
| `x > 5` or `>=` where `x` is `NaN` | true | true | `(x > 5 AND NOT isnan(x))`; `CAST(x AS STRING) = 'NaN'` on Hive, which has no such function; `is_nan` on Impala |
| `x = 0`, `<=`, `>=`, `IN (0, …)` where `x` is `-0.0` | false where a part of the file has no other zero | false | `CASE WHEN ABS(x) = 0 THEN CAST(0 AS DOUBLE) ELSE x END` in place of `x` (Hive takes `x + 0` for `x`) |
| `ORDER BY` and `GROUP BY` of a `DOUBLE` | one zero | `-0.0` before `0.0`, two groups | the same expression, on Hive |
| `MIN` and `MAX` with `NaN` | `NaN` the largest, as M | passed over or kept, by the way they are computed | an explicit `CASE`, on Hive |

**Texts** are compared by their bytes by the three (observed on 2027-01-01 on Spark 4.3.0, Hive 4.2.1 and Impala 4.5.3, over cases,
accents, spaces at the end and an emoji), but for two things. Spark fills the shorter of a `CHAR` and another text with spaces, and describes
the `CHAR` of an answer as a text; and it may give a column a collation, which that description leaves out too. So Spark is asked
`DESCRIBE QUERY SELECT * FROM t`, once with the columns of the table, and only a column it calls `string` and nothing more is compared there;
a comparison is written twice, `(c = 'a' AND concat(c, '') = 'a')`: the bare one lets it skip parts of a file, the other is exact where a view
hides a `CHAR`. A join's key and a group of such a text are `concat(c, '')`. A text with a NUL is not sent.

**Joins by a `DOUBLE`**: Hive finds `-0.0` beside no `0.0`, so both sides take the expression of one zero; Impala does neither that nor find
two `NaN` equal, so the tables are read. **Sums** of whole numbers past 64 bits are an error of Spark and another number of Hive and
Impala: M's own are made of `CAST(c AS DECIMAL(38, 0))`, and a row expression of whole numbers in `DOUBLE`, as M computes it.

A table's columns are read with `SELECT * FROM t LIMIT 0` and
`GetResultSetMetadata`. DirectQuery visuals send the same grouped query (G141).

## Credentials

The caller supplies them through a `CredentialProvider`, asked with the server text when the
first connection opens: a user name and password, or none (Impala's anonymous access; Spark
refuses it). They are never written, logged or returned; the password's `Debug` is hidden. The
engine's provider is described below.

## In the engine and the app

Since 2026-12-13 (`crates/engine/src/hive.rs`; Hive LLAP the same day, later):

- `allow_connectors: ["spark"]` and `["impala"]` register the connectors for `query.preview`,
  `query.folding`, `source.navigate`, `source.load`, `table.import`, `model.refresh` and
  `view.set_direct_query` (each needs network access: refused in server mode).
- `source.credentials {kind: spark | impala, server, user, password}` keeps a user and password
  in memory for the session, keyed by the server as above (Spark: an `http[s]://` text is read
  as a URL, anything else as `host[:port]`); `{kind: impala, server, authentication:
  "anonymous"}` keeps anonymous access. Without one, the provider reads `BICRAFT_SPARK_USER` /
  `BICRAFT_SPARK_PASSWORD` or `BICRAFT_IMPALA_USER` / `BICRAFT_IMPALA_PASSWORD`, else names
  what to do. `source.settings` lists the sources with their credential kind (`database` or
  `anonymous`); `source.privacy {kind: spark | impala}` sets their levels.
- `source.navigate {kind: spark, server, protocol?: standard | http, hierarchical?}` writes
  `ApacheSpark.Tables(server, 0 | 2, [BatchSize=null, HierarchicalNavigation=null,
  Implementation=null])` then a `Source{[Schema=…,Item=…]}[Data]` step per item; with
  `hierarchical: true` (since 2026-12-14; refused by the command today, G476), `HierarchicalNavigation=true` then a `<db>_Schema` and
  a `<table>_Table` (or `_View`) step, the connector listing a hierarchical server's databases as
  `Schema` as Desktop does;
  `{kind: impala, server}` writes `Impala.Database(server, [Implementation=null,
  ConnectionTimeout=null, CommandTimeout=null])` then a `<db>_Schema` and a `<table>_Table` (or
  `_View`) step: what Desktop 2.160.1233.0's Get data wrote against the fake server
  ([desktop-connectors.md](desktop-connectors.md)).
- Get data's *Spark* and *Impala* entries (EN, FR): a server, Spark's protocol, Impala's
  anonymous access check box, a user and password; Data source settings edits and clears the
  credentials.
- Hive LLAP: `allow_connectors: ["hivellap"]` and `["azurehivellap"]` the same way;
  `source.credentials {kind: hivellap | azurehivellap, server, user, password}` (no anonymous
  access: Learn lists Basic and Windows sign-in), else `BICRAFT_HIVELLAP_USER` / `_PASSWORD` or
  `BICRAFT_AZUREHIVELLAP_USER` / `_PASSWORD`; `source.privacy` and `source.settings` list them;
  `source.navigate {kind: hivellap, server, database, protocol?: standard | http}` writes
  `ApacheHiveLLAP.Database(server, database, HiveProtocol.Standard | HiveProtocol.HTTP)` and `{kind: azurehivellap, server,
  database}` writes `AzureHiveLLAP.Database(server, database)`, then a `<table>_Table` (or
  `_View`) step (BIcraft's shape, not compared with Desktop's Navigator). Get data's *Hive LLAP*
  entry (a server, a database, the Thrift transport, a user and password) and *Azure HDInsight
  Interactive Query* entry (a server, a database, a user and password), EN and FR.

## Tested

**On real servers** (2026-12-31, G1307; the scripts of `oracles/real-servers/` start them, tests in
`crates/hive/tests/fake_hive/real_server.rs`): a Spark Thrift server 4.3.0 and a HiveServer2 4.2.1 (through
`ApacheHiveLLAP.Database`, without an LLAP daemon), each over TCP (SASL `PLAIN`) and over HTTP, with TLS and a user and
password that the server checks. On each transport: the certificate checked, and refused when unknown; a wrong password, a
mistake in a statement and a table that is not there told; the lists of tables and views; every type at its edges
(`-128`, `-2^63`, 38 digits, `NaN`, `0001-01-01`, `9999-12-31`, a moment of 1850, accents, an emoji, empty and null texts, `CHAR` padded, a text of 600 KB; on Spark also
arrays, maps, structs, intervals, `TIMESTAMP_NTZ`, `VOID`, as `beeline` shows them); a million rows; native queries. A statement past its time, and one given up by its user, are
gone from the server's list of what it runs. Random folded queries of seeds drawn that day, and a fixed list of steps on `NaN`, the infinities and `-0`, give what they give over the rows
imported. On both, random DirectQuery visuals give those of the tables imported.

An **Impala 4.5.3** (daemon, catalogue, state store and Hive metastore), over TLS and TCP, with its anonymous access without SASL and with a
password that it asks an LDAP directory for (`IMPALA_SIGN_IN=ldap`, over SASL `PLAIN`): the same but for HTTP. What it does otherwise (observed on 2027-01-01):

- **It keeps the session, and what it runs, of a connection that is closed**, for a quarter of an hour by default. The session is closed first,
  by a request sent after the one whose answer nobody waits for; the two others end a session with its connection.
- **Over SASL a long answer comes in several frames**: a text of 600 KB did.
- **It hangs up on a wrong password** without a message: this is told as a refused sign-in.

It sorts `NaN` before every number and takes it for the smallest and the largest, so there a sort is `ORDER BY is_nan(x), x` and the extremes are written as on Hive.

Against the fake server (`crates/hive/tests/fake_hive.rs`,
`crates/hive/tests/fuzz_smoke.rs`; in the engine `crates/engine/tests/model/hive_tests.rs` and
`direct_query_fold_tests::hive`, a DirectQuery visual of each connector equal to the row path;
in the app `get_data_spark_over_http_signs_in_lists_and_previews`,
`get_data_impala_anonymous_lists_and_previews`,
`get_data_hive_llap_standard_signs_in_lists_its_database_and_previews` and
`get_data_azure_hive_llap_signs_in_over_https_lists_and_previews`; Hive LLAP's in
`hive_llap_lists_its_database_on_each_transport`, `hive_tests.rs`' `hive_llap_*` and
`azure_hive_llap_*`, and `direct_query_fold_tests::hive`): a session, a query and its fetches over each transport
(SASL on TCP with and without TLS, `NOSASL`, HTTP with basic authentication), every mapped type
with nulls, rows over several fetches, the asynchronous status polls, server errors, a refused
sign-in on each transport, navigation of both shapes, and hostile replies. The fake implements
the protocol from this note, so a misreading of the specifications would be shared by both
sides: only a real server can settle it. Desktop's own Spark and Impala drivers were pointed at
the fake (2026-12-14, [desktop-connectors.md](desktop-connectors.md)): they signed in, listed,
previewed and loaded once the fake also answered `GetInfo`, `GetColumns`, `set -v` and
`DESCRIBE`, and took a SASL response frame sent with the status `OK`, as Desktop's Spark driver
sends it.

## Not done

- Not tried against an LLAP daemon, a HDInsight cluster, nor Impala over HTTP.
- Hive LLAP: the Navigator's shape (and whether it writes `HiveProtocol.Standard` or the
  number) not checked against Desktop: Desktop 2.160.1233.0's Get data has no Hive LLAP entry;
  Learn announces the connector's deprecation from April 2026.
- `AzureSpark.Tables` (HDInsight), Kerberos, SASL quality of protection, the compressed
  `binaryColumns` row sets, the Thrift compact protocol.
