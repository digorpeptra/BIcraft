# IBM Db2 connector (DRDA, as implemented in `crates/db2`)

Status: implemented 2026-12-11 (G21), **not yet tried against a real Db2 server**: no Db2 server
was available, so the protocol is implemented from its public specification and tested against
a scripted server of our own (`crates/db2/src/fake.rs`) only. `DB2.Database(server, database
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
length and count read from the server is checked against the bytes received before use.

## Types

| Db2 type (SQLTYPE) | DRDA type read | M type |
|---|---|---|
| `SMALLINT` | 2-byte integer | `Int64.Type` (Int16 at the source) |
| `INTEGER` | 4-byte integer | `Int64.Type` (Int32) |
| `BIGINT` | 8-byte integer | `Int64.Type` |
| `REAL`, `DOUBLE` | IEEE (or hexadecimal) float | `number` |
| `DECIMAL`, `NUMERIC` | packed or zoned decimal | `number` (decimal at the source, its digits kept) |
| `DATE`, `TIME`, `TIMESTAMP` | ISO text `yyyy-mm-dd`, `hh.mm.ss`, `yyyy-mm-dd-hh.mm.ss.ffffff` | `date`, `time`, `datetime` (milliseconds) |
| `CHAR`, `VARCHAR`, `LONG VARCHAR` | fixed, varying or mixed characters in the column's CCSID | `text` (`CHAR` keeps its padding) |
| `GRAPHIC`, `VARGRAPHIC` | UTF-16 characters | `text` |
| `… FOR BIT DATA`, `BINARY`, `VARBINARY` | bytes | `binary` |
| `BOOLEAN` | one byte | `logical` |

CCSIDs read: 1208 (UTF-8), 1200, 13488 and 17584 (UTF-16), 367 (ASCII), 819 (Latin-1), 1252,
and EBCDIC 37 and 500 for printable ASCII characters. Large objects (`BLOB`, `CLOB`, `DBCLOB`),
`XML` and `DECFLOAT` are refused with an error that advises a `CAST` in the query.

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

## Not done

A test against a real Db2 server (none was available: the layouts of the SQL communications area
and descriptor groups follow the specification and have not met a server); connections without
TLS and the encrypted user id and password mechanisms (`EUSRIDPWD`, which need the
Diffie-Hellman exchange of DRDA's security volume); Kerberos; a connection pool; large objects,
`XML` and `DECFLOAT`; EBCDIC characters outside printable ASCII; `HierarchicalNavigation`; text
folding; a test of DirectQuery over Db2 (`view.set_direct_query` accepts the family, but no
test covers it); the error texts, the navigation shape and the type mapping
against Desktop's connector.
