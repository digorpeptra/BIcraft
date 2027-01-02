# IBM Db2 connector (DRDA, as implemented in `crates/db2`)

Status: implemented 2026-12-11 (G21) from the protocol's public specification, tested against a
scripted server of our own (`crates/db2/src/fake.rs`) and, since 2026-12-24, against a real Db2 11.5.8 for
Linux (G612, *Tested*); Db2 for z/OS and for i were not reached. `DB2.Database(server, database
[, options])` in BIcraft's Power Query evaluator, over DRDA on TCP, encrypted with TLS, signing in
with a user id and password. Opt-in like the other database connectors
([data-sources.md](data-sources.md), *Connectors*): it runs only for `allow_connectors: ["db2"]`
(CLI `--allow-connector db2`).

**Sources.** Public specifications and documentation: The Open Group's *DRDA, Version 5*
technical standard, Volume 1 *Distributed Relational Database Architecture* (data stream
structures, connection and SQL statement flows, the SQL descriptor and communications area
groups, query blocks), Volume 2 *Formatted Data Object Content Architecture* (FD:OCA: the
triplets of the answer's descriptor, the DRDA types and their representations) and Volume 3
*Distributed Data Management* (each command, reply message and parameter); IBM's Db2
documentation of SQL data types, the ISO forms of dates and times, `FETCH FIRST n ROWS ONLY`, the
catalog views `SYSCAT.TABLES` (Linux, UNIX and Windows), `SYSIBM.SYSTABLES` (z/OS) and
`QSYS2.SYSTABLES` (i); Microsoft Learn's Power Query M reference page `DB2.Database` (the function
and its options). The numeric values of the code points and DRDA type codes were cross-checked
against the constants of Apache Derby's network client (Apache-2.0); no code was ported. No GPL
source (protocol dissectors, other clients) was read.

## The function

`DB2.Database(server, database [, options])`:

- **Server**: `host`, `host:port`, `[v6]:port` or a bare IPv6 address; port 50000 by default.
  BIcraft connects with TLS from the first byte, so the port is the server's TLS port (its
  `SSL_SVCENAME`). Credentials and privacy levels key it as `host:port` in lower case.
- **Database**: 1 to 18 letters, digits, `_`, `@`, `#` or `$` (the relational database name,
  `RDBNAM`), sent in upper case.
- **Options** (names from the M reference):

| Option | BIcraft |
|---|---|
| `Query` | the native statement, run as written; nothing folds into it |
| `CommandTimeout` | the longest wait for an answer (default 10 minutes) |
| `ConnectionTimeout` | the longest wait for the connection (default 15 s) |
| `PackageCollection` | the collection of the dynamic SQL package the statements are prepared in (default `NULLID`) |
| `Implementation` | `"IBM"` or `"Microsoft"` accepted and ignored: BIcraft is its own client |
| `BinaryCodePage` | only 0: `FOR BIT DATA` columns read as binary |
| `HierarchicalNavigation`, `UseDb2ConnectGateway` | false or null only |
| `CreateNavigationProperties`, `NavigationPropertyNameGenerator` | ignored (no relationship columns) |

Any other option is an error that names it.

## Navigation

The navigation table lists the tables, views and materialized query tables outside the system
schemas, one row each: `Name` (`schema.item`), `Schema`, `Item`, `Kind` (`Table` or `View`),
`Data`. Desktop's navigation step `Source{[Schema="S",Item="T"]}[Data]` selects one. The listing
reads the catalog of the server's platform, chosen by the product id the server gives on
`ACCRDB` (`PRDID`): `DSN…` z/OS (`SYSIBM.SYSTABLES`), `QSQ…` i (`QSYS2.SYSTABLES`, logical files
as views), else Linux, UNIX and Windows (`SYSCAT.TABLES`). A table's columns come from preparing
`SELECT * FROM "S"."T"` (its description, never run).

## Connection

One connection per source (no pool yet):

1. TCP, then TLS (rustls, the Mozilla roots plus `BICRAFT_DB2_CA_FILE`, or any certificate with
   `BICRAFT_DB2_TRUST_SERVER_CERTIFICATE=1`). There is no unencrypted mode: the user id and
   password mechanism sends the password as it is, so it only travels inside TLS.
2. `EXCSAT`: agent, SQL application manager, relational database, security and TCP/IP managers
   at level 7 (5 for TCP/IP), and the Unicode manager for CCSID 1208. The server must speak SQL
   application manager level 7 or later; when it agrees on the Unicode manager, DDM's own
   character parameters are UTF-8, else EBCDIC (CCSID 500, printable ASCII only).
3. `ACCSEC` and `SECCHK` with security mechanism 3 (user id and password). A server that offers
   none of it, or answers `SECCHKCD` other than 0, is a credentials error naming the reason
   (the password is never in it).
4. `ACCRDB`: the database, BIcraft's representation (`QTDSQLASC`, text in UTF-8 and UTF-16) and
   a commit after each statement. The reply gives the server's representation (`TYPDEFNAM`,
   `TYPDEFOVR`), which its answers are read in: little-endian `QTDSQLX86`, big-endian
   `QTDSQLASC`/`QTDSQLJVM`, EBCDIC `QTDSQL400`, and `QTDSQL370` with hexadecimal floats.

Each statement: `PRPSQLSTT` with its text (`SQLSTT`) in section 1 of the package
`<collection>.SYSSH200` (consistency token `SYSLVL01`), returning its description (`SQLDARD`);
`OPNQRY` (query blocks of 32 767 bytes, extra blocks allowed, closed by the server at the end);
`CNTQRY` until the end of the rows (a row may span blocks); `CLSQRY` unless the server ended the
query (`ENDQRYRM`); `RDBCMM`. A failure in the middle of an answer drops the connection; the next
query opens a new one.

Limits: 256 MiB per value, 512 MiB per reply, 4096 columns, the row cap of the evaluator; every
length and count read from the server is checked against the bytes received before use. A
statement must finish within `CommandTimeout` however slowly the server sends, the sign-in within
the connect and command timeouts, and a `CNTQRY` answered by an empty query block without the end
is refused ([checks.md](../dev/checks.md#servers-that-never-stop)).

## Types

| Db2 type (SQLTYPE) | DRDA type read | M type |
|---|---|---|
| `SMALLINT` | 2-byte integer | `Int64.Type` (Int16 at the source) |
| `INTEGER` | 4-byte integer | `Int64.Type` (Int32) |
| `BIGINT` | 8-byte integer | `Int64.Type` |
| `REAL`, `DOUBLE` | IEEE (or hexadecimal) float | `number` |
| `DECIMAL`, `NUMERIC` | packed or zoned decimal | `number` (decimal at the source, its digits kept) |
| `DATE`, `TIME`, `TIMESTAMP` | ISO text `yyyy-mm-dd`, `hh.mm.ss`, `yyyy-mm-dd-hh.mm.ss.ffffff` | `date`, `time`, `datetime` (to 100 ns) |
| `CHAR`, `VARCHAR`, `LONG VARCHAR` | fixed, varying or mixed characters in the column's CCSID | `text` (`CHAR` keeps its padding) |
| `GRAPHIC`, `VARGRAPHIC` | UTF-16 characters | `text` |
| `… FOR BIT DATA`, `BINARY`, `VARBINARY` | bytes | `binary` |
| `BOOLEAN` | one byte, or the `SMALLINT` Db2 for Linux, UNIX and Windows describes and sends it as to a client of SQL application manager level 7 | `logical` |

What the real server showed (2026-12-24, Db2 11.5.8, `QTDSQLX86`), which the specification had not told us:

- The 2-byte count before varying-length data (the names of the descriptor, the message tokens, a `VARCHAR`'s value) is
  big-endian while the numbers are little-endian. Read as the numbers are, no statement could be prepared.
- A `BOOLEAN` column is described as a `SMALLINT`. A table with such columns has one more statement read from
  `SYSCAT.COLUMNS`, whose `TYPENAME` tells the `BOOLEAN`s; a user who may not read it sees them as numbers.
  A native query's stay numbers.

CCSIDs read: 1208 (UTF-8), 1200, 13488 and 17584 (UTF-16), 367 (ASCII), 819 (Latin-1), 1252,
and EBCDIC 37 and 500 for printable ASCII characters.
`XML` and `DECFLOAT` are refused with an error that advises a `CAST` in the query. A load leaves a
`BLOB` column out (2026-12-23, [data-sources.md](data-sources.md#binary-columns)).

**Large objects** (`BLOB`, `CLOB`, `DBCLOB`; 2027-01-01). Their descriptor has the types 0xC8, 0xCA, 0xCC and 0xCE and the length 0x8004: the
high bit says that the 4 bytes in the row are a length, in characters of two bytes for a `DBCLOB`, and that the data follow in an
object of their own (`EXTDTA`, 0x146C), after the block that ends the row, in the order of the rows and columns. A nullable column's has its
null indicator first. Seen on Db2 11.5.8: an empty value and a null one send none; the length is big-endian; the answer to `OPNQRY` holds no row.
Each `CNTQRY` asks for those of every row of its block (`RTNEXTDTA` 0x2148 = 2), else a block holds one row. A row is handed on
when its last object arrives, so that one row's are held, not a block's, and each is at most the largest value (256 MiB).

## SQL and folding

The common steps fold into one `SELECT` (`crates/db2/src/sql.rs`): the column list, row filters
(comparisons, `IN`, null tests, `AND`/`OR`/`NOT`; text columns are never compared at the source,
since the column's collation may differ from M's ordinal comparison), sorts (`ASC NULLS FIRST`,
`DESC NULLS LAST`, M's order of nulls), `Table.FirstN` (`FETCH FIRST n ROWS ONLY`; zero rows as
`WHERE 1 = 0` around the query), groupings (`SUM` of integers as `BIGINT`, row expressions with
`BIGINT`/`DOUBLE` casts) and left joins. Identifiers are double-quoted with `"` doubled; dates
are `DATE('yyyy-mm-dd')`; text literals refuse NUL.

## Credentials

`source.credentials {kind: "db2", server, user, password}` (or `clear`) keeps a user id and
password per server in the session's memory only; without one, `BICRAFT_DB2_USER` and
`BICRAFT_DB2_PASSWORD`. The password is never written, logged, returned, shown in `Debug` or put
in an error. `source.settings` lists the server with the credential kind `database`;
`source.privacy {kind: "db2"}` sets its level. Home › Get data › IBM Db2 database takes the
server, the database, an optional SQL statement, a user and a password; Data source settings
edits or clears them.

## Tested

Unit tests (data stream structures with continuations and extended lengths, code pages, numbers
in both byte orders and hexadecimal floats, dates and times, the SQL, the options), 8 tests
against the fake server (Desktop's navigation step loaded with every type; the values and types
at the source in little-endian Unicode, big-endian EBCDIC-parameter and big-endian Unicode
servers; one folded `SELECT` for the common steps; the listing and a native query; package
collections; 3 000 rows spread over query blocks shorter than a row, with and without the
server's implicit close, and in chunks; refused sign-ins, mechanisms, manager levels, databases,
certificates and connections; SQL errors as catchable M errors; hostile answers, each reaching
its own check), the fuzz smoke test `db2_replies` (and the cargo-fuzz target of the same name),
3 engine tests (credentials, Navigator, preview, load, refresh, folding indicators, native query,
privacy, refusals) and one Get data UI test.

Against a real server (2026-12-24, Db2 Community Edition 11.5.8 in the public container image
`ibmcom/db2`, TLS 1.2 on `SSL_SVCENAME`), when `BICRAFT_DB2_TEST_SERVER`, `_USER` and `_PASSWORD` are set: random
folded queries over difficult tables (`crates/db2/tests/fake_db2/real_server.rs`) and random DirectQuery
models, queries and visuals (`crates/engine/src/preview_eval_dq_same_tests.rs`) give what they give over
the rows imported. Large objects of each type, null, empty and up to 900,000 bytes, are read whole (2027-01-01,
`large_objects_are_read_whole`). The tables are written by Db2's own client, or by the command `BICRAFT_DB2_TEST_CLIENT` names.

## IBM Informix (the same DRDA client)

Status: implemented 2026-12-13 (G21), **not tried against a real Informix server** (none was
available): `Informix.Database(server, database [, options])` runs over the DRDA client above,
tested against the fake server's Informix mode (`Script::informix`) only. Opt-in as
`allow_connectors: ["informix"]` (CLI `--allow-connector informix`).

**Sources.** Microsoft Learn's Power Query M reference page `Informix.Database` (the signature
and the options `CreateNavigationProperties`, `NavigationPropertyNameGenerator`, `Query`,
`CommandTimeout`, `ConnectionTimeout`, `HierarchicalNavigation`; the page does not give the
navigation table's shape or the step Desktop writes). IBM's Informix 14.10 documentation:
*Overview of DRDA* (DRDA clients such as the IBM Data Server drivers, DRDA connections secured
with SSL, encrypted passwords or PAM), *DRDA Support Functions* (Informix implements DRDA Level 5,
SQL application manager level 7), *sqlhosts for HA clusters that use DRDA* (DRDA listeners are
`sqlhosts` entries of protocol `drsoctcp`), the `SYSTABLES` catalog table (`tabtype` `T` table,
`V` view; the first 99 `tabid`s are the system catalog's, the first user object's is 100), *the
SKIP, LIMIT and FIRST options*, *Ascending and Descending Orders* (nulls come first ascending and
last descending unless `NULLS FIRST`/`LAST` says otherwise), the `MDY` function, the `BOOLEAN`
type (`'t'`, `'f'`), *Enabling Delimited Identifiers* and the `DELIMIDENT` variable. No GPL source
was read.

**What differs from Db2.** Only the SQL and the function's surface; the connection flows, type
mapping and limits are the client's above.

| | Db2 | Informix |
|---|---|---|
| Server | port 50000 by default | `host:port` required: Informix's DRDA listener has no usual port (an error asks for it) |
| Database | 1 to 18 of letters, digits, `_@#$`, sent in upper case | a letter or `_`, then letters, digits, `_` or `$`, up to 18 bytes, sent as written |
| Options | the table above | Learn's six: `Query`, `CommandTimeout`, `ConnectionTimeout`, `HierarchicalNavigation` (false or null), the two navigation-property options ignored; Db2's `PackageCollection`, `Implementation`, `BinaryCodePage` are errors |
| Listing | the platform's catalog view | `SELECT owner, tabname, tabtype FROM systables WHERE tabid >= 100 AND tabtype IN ('T', 'V') ORDER BY 1, 2`; `Schema` is the owner |
| Identifiers | always `"…"` | a lower-case name (`[a-z_][a-z0-9_$]*`) unquoted; any other name `"…"`, which Informix reads as a name only while `DELIMIDENT` is set |
| Row limit | `FETCH FIRST n ROWS ONLY` | `SELECT FIRST n …` |
| Sorts | `ASC NULLS FIRST`, `DESC NULLS LAST` | `ASC`, `DESC` (Informix's default null order is M's) |
| Dates, logicals, doubles | `DATE('yyyy-mm-dd')`, `TRUE`, `DOUBLE` | `MDY(m, d, y)` (independent of `DBDATE`), `'t'`, `FLOAT` |
| Messages | `Db2: SQLCODE …` | `Informix: SQLCODE …` |

Credentials are their own: `source.credentials {kind: "informix", server, user, password}`, else
`BICRAFT_INFORMIX_USER` and `BICRAFT_INFORMIX_PASSWORD`; TLS trust is the client's
(`BICRAFT_DB2_CA_FILE`, `BICRAFT_DB2_TRUST_SERVER_CERTIFICATE`, the session's `db2_settings`).
`source.navigate {kind: "informix"}` writes `Informix.Database(server, database)` then
`Source{[Schema="owner",Item="table"]}[Data]`, the shape BIcraft gives Db2 (Desktop's own step for
Informix is not documented and was not observed). Home › Get data › IBM Informix database takes
the server, the database, an optional SQL statement, a user and a password.

**The fake's Informix mode** keeps the database's case, reports a product id of its own
(`IFX14100`; the client does not read it for Informix) and answers a statement holding a
construct of Db2's SQL that the Informix pages above do not describe (`FETCH FIRST`, `NULLS
FIRST`/`LAST`, `DATE('…')`, `AS DOUBLE)`, Db2's catalog views) with SQLCODE -201, so the tests see
the client write Informix's SQL.

**Tested.** Unit tests of the SQL and the options; one test against the fake in Informix mode
(the navigation table from `systables`, Desktop-shaped navigation step loaded, the common steps
folded into `SELECT FIRST …` with `MDY`, an SQL error naming Informix); the DirectQuery fold
test (each visual's grouped query sent in Informix's SQL, its values equal to the row path's);
the Get data UI test (the M written, the preview and the load). **Not done:** a real Informix
server; Informix types the DRDA server may describe differently from Db2's (`DATETIME` fractions,
`INTERVAL`, `MONEY`, `LVARCHAR`, `BOOLEAN` over DRDA) are read as the client reads Db2's and were
not compared; owners in ANSI-compliant databases (upper-cased unless quoted); names that are
Informix keywords (written unquoted when lower case); `HierarchicalNavigation`; Desktop's
navigation shape and type mapping for Informix.

## Not done

Db2 for z/OS and for i, and Db2 12 (the newest image was not reachable); connections without
TLS and the encrypted user id and password mechanisms (`EUSRIDPWD`, which need the
Diffie-Hellman exchange of DRDA's security volume); Kerberos; a connection pool;
`XML` and `DECFLOAT`; EBCDIC characters outside printable ASCII; `HierarchicalNavigation`; text
folding; the error texts, the navigation shape and the type mapping
against Desktop's connector.
