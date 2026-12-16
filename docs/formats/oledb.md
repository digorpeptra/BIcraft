# OLE DB connection strings

| | |
|---|---|
| Used for | `OleDb.DataSource` and `OleDb.Query` whose connection string names a provider BIcraft stands in for: the SQL Server providers, the Access providers, Analysis Services over HTTP(S) and the provider for ODBC (since 2026-12-15) |
| Code | `crates/data/src/m/oledb_providers.rs` (the properties, the provider map), `crates/data/src/m/lib/oledb.rs` (the M functions), `crates/engine/src/get_data.rs` (`source.navigate {kind: oledb}`) |
| Sources | Microsoft Learn: the M reference for `OleDb.DataSource` and `OleDb.Query` (options, the record form); *Connection String Syntax* of the OLE DB Programmer's Reference and `OleDbConnection.ConnectionString` (separators, quoting, `==` in a keyword, spaces, case, the last of a repeated keyword, `MSDASQL` when no provider is named); *Using connection string keywords with OLE DB Driver for SQL Server* (`MSOLEDBSQL`, `MSOLEDBSQL19`, the `IDataInitialize` keywords and their values); the ADO appendixes *Microsoft OLE DB Provider for SQL Server* (`SQLOLEDB`), *for Microsoft Jet* (`Microsoft.Jet.OLEDB.4.0`, its `Jet OLEDB:` properties) and *for ODBC* (`MSDASQL` hands its other keywords to the ODBC driver manager); *Connection string properties* of Analysis Services (`MSOLAP`, `MSOLAP.<version>`, Data Source forms, credential properties); [odbc.md](odbc.md) for what `MSDASQL` hands on |
| Method | Implemented from those documents; tried against BIcraft's fake SQL Server, the Access fixtures of `crates/access/tests/data` and, through the ODBC mapping, the fakes [odbc.md](odbc.md) lists. Not compared with Desktop (no OLE DB source was opened in Desktop) |
| Date | 2026-12-15 |

BIcraft loads no OLE DB provider (they are Windows COM components). When the connection string
names a provider whose database one of BIcraft's own connectors or readers reaches, the call runs
as that connector's M function would: the same navigation table, folding, native statements,
credentials and privacy level. Any other provider stays an external source, never run, and its
error names the provider.

## Properties

The connection string is a list of `keyword=value` properties separated by `;`, as OLE DB reads
them:

- A value holding `;`, `'` or `"` is enclosed in double quotes, or in single quotes; the enclosing
  quote is doubled inside the value (`"""new"""` is `"new"`). Text after a closing quote other than
  `;` is an error, as is a quote never closed.
- `==` in a keyword is an `=` of the keyword (`Verification==Security=True`).
- Spaces around keywords and unquoted values are ignored; inside quotes they are kept. Keywords
  are compared without regard to case.
- A repeated keyword: **the last occurrence wins** (OLE DB's rule; ODBC keeps the first). Of two
  synonyms (`Data Source` and `Server`, `Initial Catalog` and `Database`), the later one wins too.
  The SQL Server driver's page says the first value of a provider-specific property in a provider
  string is used, but that its `IDataInitialize` strings, which this grammar describes, use the
  last; BIcraft reads the last.
- Caps: 8 192 bytes, 128 properties. A malformed string is a `DataSource.Error` that names the
  property by its position only, never by its text.
- The connection may also be a record (`[Provider = "…", #"Data Source" = "…"]`), its fields text
  or numbers, as the M reference allows.
- Without a `Provider`, the provider for ODBC, as OLE DB reads such a string.

## Providers

| `Provider` (case ignored) | Runs as | Credentials, privacy |
|---|---|---|
| `MSOLEDBSQL`, `MSOLEDBSQL19`, `SQLOLEDB`, `SQLNCLI`, `SQLNCLI10`, `SQLNCLI11` (each also `.<version>`, a COM version-dependent name such as `SQLOLEDB.1`) | `Sql.Database(server, database)`; without a database, `Sql.Databases(server)` | kind `sqlserver`, the server as written |
| `Microsoft.ACE.OLEDB.<version>` (`12.0`, `16.0`), `Microsoft.Jet.OLEDB.4.0`, with an `.accdb` or `.mdb` file | `Access.Database(File.Contents(path))`, read by BIcraft ([access.md](access.md)) | a file source |
| `MSOLAP`, `MSOLAP.<version>`, with an `http://` or `https://` data source | `AnalysisServices.Databases(url)`; with `Initial Catalog`, `AnalysisServices.Database(url, catalog)` ([xmla.md](xmla.md)) | kind `analysisservices`, the URL |
| `MSDASQL` (`MSDASQL.<version>`), or no provider | the ODBC mapping over the other keywords ([odbc.md](odbc.md)): the last of each repeated keyword at the place of its first, ODBC braces around a value removed, `Persist Security Info` dropped | the mapped connector's, as for ODBC |

Every other provider (Oracle's, IBM's, a `.udl` file's) is refused by name; a value that does not
look like a provider name (letters, digits, `.`, `_`, `-`, at most 64) is not repeated.

Keywords each provider maps:

| Provider | Mapped | Accepted, no effect on the rows | Refused, with the reason |
|---|---|---|---|
| SQL Server | `Data Source` (or `Server`; `tcp:host,port`, `host\instance`), `Initial Catalog` (or `Database`) | `Application Name` (`APP`), `Workstation ID` (`WSID`), `Application Intent`, `MultiSubnetFailover`, `Connect Retry Count`, `Connect Retry Interval`, `Connect Timeout`, `Persist Security Info`, `Auto Translate`, `Packet Size`, `MARS Connection`, `TransparentNetworkIPResolution`; `Use Encryption for Data` (or `Encrypt`) `Optional`, `Mandatory`, `true`, `false`, `yes`, `no` (BIcraft always encrypts, checking the certificate); `Trust Server Certificate` false; `Integrated Security` (`SSPI`, true, false) and `Trusted_Connection`, `Authentication` `SqlPassword`, `ActiveDirectoryIntegrated`, `ActiveDirectoryInteractive` (the sign-in is the credentials' kind: a SQL Server login, Windows or a Microsoft Entra token) | `Use Encryption for Data=Strict`; `Trust Server Certificate=true` (`BICRAFT_SQLSERVER_TRUST_SERVER_CERTIFICATE`, `BICRAFT_SQLSERVER_CA_FILE`); `Authentication` `ActiveDirectoryMSI`, `ActiveDirectoryServicePrincipal`, `ActiveDirectoryPassword`; `Network Library`, `Network Address`, `Current Language`, `Failover Partner`, `Initial File Name`, `Server Certificate`, `Server SPN` and the other keywords |
| Access | `Data Source` (the file: a relative path from the first allowed file root, as `File.Contents` reads it) | `Persist Security Info`, `Mode` (BIcraft only reads), `Jet OLEDB:Engine Type` | another file type (a workbook or text file has its own function); `Jet OLEDB:System Database` and the other `Jet OLEDB:` properties |
| Analysis Services | `Data Source` (an HTTP(S) endpoint, `…/msmdpump.dll`), `Initial Catalog` | `Persist Security Info`, `Application Name`, `Connect Timeout`, `Timeout`; `Integrated Security` empty or `Basic` | a server name, `asazure://`, `powerbi://`, `link://` and a local cube (BIcraft's Analysis Services connector speaks XMLA over HTTP only); `Integrated Security` `SSPI`, `ClaimsToken`; `Cube`, `Roles`, `CustomData`, `EffectiveUserName` and the other keywords |

**Credentials.** BIcraft refuses `User ID`, `UID`, `User`, `Username`, `Password`, `PWD`,
`Access Token`, `Jet OLEDB:Database Password`, `Jet OLEDB:New Database Password` and
`Encryption Password` in the string, whatever the provider (the provider for ODBC also refuses
the vendors' secrets [odbc.md](odbc.md) lists). The error names the keyword, never its value, and
BIcraft signs in with the mapped connector's credentials (`source.credentials {kind: sqlserver |
analysisservices | …, server}`, else that connector's environment variables). The credentials and
the privacy level are keyed by the mapped connector's kind and server, not by the connection
string: `source.settings` lists the server once, with `Sql.Database` and `OleDb.DataSource` both.
An Access file is a file source, under the allowed file roots. Learn does not say how Desktop
keys OLE DB credentials.

## Options

| Option | `OleDb.DataSource` | `OleDb.Query` |
|---|---|---|
| `ConnectionTimeout`, `CommandTimeout` | passed to the mapped function (accepted, no effect, for an Access file) | passed |
| `HierarchicalNavigation` | **true by default** (Learn), passed to `Sql.Database`; through `MSDASQL`, as `Odbc.DataSource` takes it (true refused for PostgreSQL and MySQL), true by default for a SQL Server driver too | — |
| `Query` | the statement, run as `OleDb.Query` would | — |
| `CreateNavigationProperties` | accepted (no relationship columns are made) | — |
| `SqlCompatibleWindowsAuth` | accepted (it shapes a Windows sign-in BIcraft does not make) | accepted |
| `NavigationPropertyNameGenerator`, others | refused | refused |

## Navigation and queries

`OleDb.DataSource` over SQL Server is `Sql.Database`'s navigation table with
`HierarchicalNavigation = true`: the database's schemas (`Kind` `Schema`), then each schema's
tables and views, reached as `Source{[Name="dbo",Kind="Schema"]}[Data]{[Name="Orders",Kind="Table"]}[Data]`,
the steps after it folding as they do over `Sql.Database`. With `[HierarchicalNavigation=false]`
it is the flat list (`Name`, `Data`, `Schema`, `Item`, `Kind`). Over Access it is
`Access.Database`'s table; over Analysis Services `AnalysisServices.Databases`'s list (a database
without a statement is refused, as `AnalysisServices.Database` refuses it); through `MSDASQL`, the
ODBC mapping's.

`OleDb.Query(connection, statement)` runs the statement as `Value.NativeQuery` over the SQL
Server database (refused without `Initial Catalog`), as the `Query` option of
`AnalysisServices.Database` (refused without `Initial Catalog`), and through `MSDASQL` as
`Odbc.Query` does; it is refused for Access (BIcraft's Access reader runs no SQL).

Get data's `source.navigate {kind: oledb, connection_string, query?}` lists the tables through
the mapped connector: a SQL Server database's as `schema.table` items, each
`OleDb.DataSource(connection_string)` with a `{[Name, Kind]}[Data]` step for the schema and one
for the table; through `MSDASQL`, as the ODBC listing does, over `OleDb.DataSource`. With a SQL
statement there is one item, `OleDb.Query(connection_string, query)`. An Access file (kind
`access`), an Analysis Services endpoint (no Navigator yet) and a SQL Server provider without a
database are refused. The answer's `credentials` {kind, server} says where `source.credentials`
keeps the sign-in. There is no Get data gallery entry for OLE DB yet.

**The shape and the M were not compared with Desktop.** Learn documents `HierarchicalNavigation`
true by default for `OleDb.DataSource` ("groups tables by schema name") but gives no key columns or
step for it; BIcraft's levels are those of `Sql.Database`'s own hierarchical navigation table,
keyed by `Name` and `Kind`, and Desktop's may differ.

**Count.** Desktop's OLE DB connector runs any installed provider; BIcraft stands in for four
provider families. OLE DB is therefore not counted among the connectors that run (G21).

**Pages not read.** The ACE provider names (`Microsoft.ACE.OLEDB.12.0`, `16.0`) were not on a
Microsoft page read (Jet's ADO appendix names `Microsoft.Jet.OLEDB.4.0` only); `SQLNCLI*` was
not on a page read either; `Initial Catalog` for `MSOLAP` is OLE DB's initialization property,
not on Analysis Services' page (which names `Cube`); the ADO `ConnectionString` property page
did not load.
