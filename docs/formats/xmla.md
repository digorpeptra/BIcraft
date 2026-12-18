# Analysis Services connector (XML for Analysis over HTTP, `crates/xmla`)

Status: implemented 2026-12-15 (G21), import mode with a native statement; a database's cubes and
their cube functions since 2026-12-17 ([Cubes](#cubes)). **It has not been
tried against a real Analysis Services server.** No server was available, so the protocol is
implemented from the sources below and tested only against the scripted endpoint of
`crates/xmla/src/fake.rs`.

It runs these functions in BIcraft's Power Query evaluator:

- `AnalysisServices.Databases(server [, options])`: the server's databases;
- `AnalysisServices.Database(server, database, [Query = "…"] )`: the rowset of a DAX or MDX
  statement;
- `AnalysisServices.Database(server, database [, options])` without `Query`: the database's cubes,
  whose views the cube functions choose ([Cubes](#cubes)).
- `AtScale.Cubes(server [, options])`: the cubes of an AtScale XMLA endpoint's catalogs, over the
  same client ([AtScale](#atscale)).

It is opt-in like the other database connectors ([data-sources.md](data-sources.md),
*Connectors*): it runs only for `allow_connectors: ["analysisservices"]` (CLI
`--allow-connector analysisservices`).

**Sources.**

- Microsoft Open Specifications, [MS-SSAS] *SQL Server Analysis Services Protocol*, revision
  37.0 (2026-05-25):
  - 2.1.2 *HTTP/HTTPS* (the `SOAPAction`, `X-Transport-Caps-Negotiation-Flags` and
    `Content-Type` headers) and 3.2.3 *Content Type Negotiation* (the five flags);
  - 3.1.4.2 *Discover*, 3.1.4.2.2.1.3.1 *DBSCHEMA_CATALOGS* (`CATALOG_NAME`) and 3.1.4.2.2.2
    *DiscoverResponse*;
  - 3.1.4.3 *Execute*, 3.1.4.3.2.1.1.2 *Statement* and 3.1.4.3.2.2 *ExecuteResponse*;
  - 3.1.4.2.2.1.2.1 *PropertyList* (`Catalog`, `Timeout` in seconds, `Format` `Tabular`,
    `Content` `Schema` / `SchemaData`);
  - 2.2.4.1.2 *xmla-e:emptyresult*, 2.2.4.1.3 *xmla-rs:rowset* (the inline schema, then `row`
    elements; the `sql:field` attribute in the schema rowsets' examples), 2.2.4.1.5 *Error and
    Warning Complex Types* (`Exception` at any point of an answer, `Messages`, `Error` with
    `ErrorCode` and `Description`);
  - 4.2 *Client Obtains a List of Cubes from the Server over HTTP* (a request to
    `/as/msmdpump.dll`);
  - the schema rowsets `MDSCHEMA_CUBES` (`CUBE_NAME`, `CUBE_TYPE`, `BASE_CUBE_NAME`),
    `MDSCHEMA_DIMENSIONS` (`DIMENSION_UNIQUE_NAME`, `DIMENSION_TYPE`), `MDSCHEMA_LEVELS`
    (`DIMENSION_UNIQUE_NAME`, `HIERARCHY_UNIQUE_NAME`, `LEVEL_UNIQUE_NAME`, `LEVEL_TYPE`,
    `LEVEL_CAPTION`) and `MDSCHEMA_MEASURES` (`MEASURE_NAME`, `MEASURE_UNIQUE_NAME`,
    `MEASURE_CAPTION`, `DATA_TYPE`, `MEASURE_DISPLAY_FOLDER`, folders nested with `\`), and the
    `Restrictions`/`RestrictionList` of a `Discover` (`CATALOG_NAME`, `CUBE_NAME`);
  - 2.2.4.1.4 *mddataset* (the `Axes`, each `Axis` with its `Tuples`, each `Tuple` one `Member`
    per hierarchy with `UName` and `Caption`; `CellData` with one `Cell` per non-empty cell, its
    `CellOrdinal` and `Value`), and the `Format` `Multidimensional`, `AxisFormat` `TupleFormat`
    and `Content` `Data` properties.
- Microsoft Learn, the MDX reference: `SELECT` with axes `ON 0`/`ON 1`, `NON EMPTY`, `FROM`, the
  `*` (crossjoin) of sets, `MEMBERS`, `FILTER`, `CurrentMember`, `Properties("MEMBER_CAPTION")`,
  `DefaultMember`, and the case-insensitive comparison of strings.
- Microsoft Learn, `powerquery-m/cube-transform`, `cube-addandexpanddimensioncolumn`,
  `cube-addmeasurecolumn` and `cube-collapseandremovecolumns` (the attribute columns named by
  `newColumnNames`, else by the attribute names; a measure applied in each row's context), and the
  `TypedMeasureColumns` option of `powerquery-m/analysisservices-database` (false: every measure
  column a number).
- Microsoft Learn, `powerquery-m/analysisservices-database` and
  `powerquery-m/analysisservices-databases`: the signatures and the options `Query`,
  `TypedMeasureColumns`, `Culture`, `CommandTimeout`, `ConnectionTimeout`, `SubQueries` (0, 1 or
  2, default 2) and `Implementation`.
- Microsoft Learn, `power-query/connectors/sql-server-analysis-services` (Basic, Microsoft account,
  organizational account and Windows sign-in; the *MDX or DAX query* option; Import and Connect
  live; in import mode the Navigator shows a cube's dimensions with their hierarchies and
  attributes, and its measures by display folder, and the fields selected become the query) and
  `power-query/connectors/azure-analysis-services` (organizational account only).
- Microsoft Learn, `analysis-services/instances/configure-http-access-to-analysis-services-on-iis-8-0`:
  the endpoint is the URL of `msmdpump.dll` (`https://<server>/olap/msmdpump.dll`); Windows, Basic
  and anonymous sign-in; Basic sends the password as is, so HTTPS; from SQL Server Analysis
  Services 2025 msmdpump requires a secure channel by default.
- ISO/IEC 9075-14 (SQL/XML), the `_xHHHH_` escape of characters an XML name cannot hold.

Read on 2026-12-15, the cube parts on 2026-12-17 (the Navigator's fields the same day). No client library was read or used, and no GPL source was read.

## The functions

`server` is the URL of an endpoint, `http://` or `https://`, with a path
(`https://bi.example.com/olap/msmdpump.dll`); a user part, a query or a fragment is refused. Other
servers are refused with the reason:

| Server | Why it is refused |
|---|---|
| `asazure://<region>.asazure.windows.net/<server>` (Azure Analysis Services) | Microsoft documents no HTTPS endpoint for its XMLA requests (Learn documents its asynchronous refresh REST API, not XMLA) |
| `powerbi://api.powerbi.com/v1.0/myorg/<workspace>` (Power BI's XMLA endpoint) | the same |
| a server name (`localhost`, `server\instance`) | Analysis Services' own TCP protocol with Windows sign-in, which BIcraft does not have |

`AnalysisServices.Database` without `Query`, and a database of `AnalysisServices.Databases`, is
the navigation table of the database's cubes ([Cubes](#cubes)).

`options` is a record, a null value counting as absent:

| Option | Effect |
|---|---|
| `Query` | the DAX or MDX statement (text, at most 1 MiB), sent as `Execute`'s `Statement`; `.Database` only |
| `TypedMeasureColumns` | `true` or `false`: a statement's answer is typed by its rowset's schema either way; a cube's measure columns are typed by their `DATA_TYPE` when true, numbers (`Double.Type`) when false or absent ([Cubes](#cubes)) |
| `CommandTimeout` | a duration: the client's deadline for each request, and the `Timeout` property (whole seconds) |
| `ConnectionTimeout` | a duration: the deadline to connect |
| `SubQueries` | `2` (the default) accepted; `0` and `1` refused |
| `Implementation` | text, accepted and ignored (it picks Desktop's client library) |
| `Culture` | refused: the server's locale applies |

Any other option is refused with an error naming it. `Value.NativeQuery` on this source is not
supported; nothing folds into a statement (its later steps run in BIcraft).

## Requests

Each request is a `POST` to the endpoint's URL, its body one SOAP 1.1 envelope in clear text XML
with no session header. The headers are:

- `Content-Type: text/xml`;
- `SOAPAction: "urn:schemas-microsoft-com:xml-analysis:Discover"` or `…:Execute`;
- `X-Transport-Caps-Negotiation-Flags: 0,0,0,0,0` (NEGO, REQ_SX, REQ_XPRESS, RESP_SX,
  RESP_XPRESS: every request is a first one, in and out as clear text XML, so no binary XML and no
  compression);
- `Authorization: Basic …` or `Authorization: Bearer …`, or none for anonymous access.

The databases come from a `Discover` of `DBSCHEMA_CATALOGS` without restrictions (`CATALOG_NAME`).
A statement runs as an `Execute` with the `PropertyList` `Catalog` (the database), `Format`
`Tabular` (a flat rowset, also for MDX), `Content` `SchemaData`, and `Timeout` when
`CommandTimeout` is given. The columns alone, which the evaluator asks for first, come from the same
`Execute` with `Content` `Schema`, so a statement is sent twice: once for its columns, once for its
rows.

The client follows no redirect and uses no proxy. Over HTTPS it checks the server's certificate
against the bundled roots; `BICRAFT_ANALYSISSERVICES_CA_FILE` replaces them with a PEM file of CAs
and `BICRAFT_ANALYSISSERVICES_TRUST_SERVER_CERTIFICATE=1` accepts any certificate (still
encrypted).

## Answers

The answer is read whole, at most 256 MiB (`Settings::max_response_bytes`), then parsed without a
DTD, at most 16 million XML nodes and 10 000 columns; more rows than the caller's cap is a limit
error. The whole request, answer included, has the command timeout (10 minutes by default).

A rowset's columns are the elements of the `row` complex type of its inline XML Schema, in order.
A column's name is its `sql:field` attribute, else its element name with the `_xHHHH_` escapes
decoded (`Sales_x005B_Region_x005D_` is `Sales[Region]`): a DAX statement's columns are named
`Table[Column]` and `[Measure]` as the server writes them. A cell the row leaves out is null, as is
one with `xsi:nil="true"`.

| `xsd` type | M type |
|---|---|
| `string`, `duration`, `anyURI` | text |
| `boolean` | logical |
| `byte` | `Int8.Type` |
| `unsignedByte`, `short` | `Int16.Type` |
| `unsignedShort`, `int` | `Int32.Type` |
| `unsignedInt`, `long`, `integer` | `Int64.Type` |
| `unsignedLong`, `decimal` | `Decimal.Type` (exact text) |
| `float` | `Single.Type` |
| `double` | `Double.Type` (`INF`, `-INF`, `NaN` read) |
| `dateTime` | datetime (the server's clock; a trailing `Z` dropped, finer than milliseconds truncated) |
| `date` | date |
| `time` | time |
| `base64Binary`, `hexBinary` | binary |
| none (a DAX column of mixed values) | `any`: each cell typed by its `xsi:type`, text without one |

A column whose schema element holds a simple type of its own is typed by its restriction's base.

## Errors

| Answer | M error |
|---|---|
| HTTP 401 or 403 | credentials error (fatal): the endpoint refused the credential |
| a SOAP fault (HTTP 500) | catchable `DataSource.Error` "Analysis Services: \<Description\> (error code \<ErrorCode\>)" from its `detail`'s `Error` elements, else its `faultstring` |
| an `Exception` anywhere, with `Messages/Error` | catchable `DataSource.Error`, the errors' descriptions and codes |
| a statement whose answer is an empty result | catchable `DataSource.Error` "the statement returned no rowset" |
| another HTTP status, an HTML error page, unreadable XML | network error (fatal) |
| too many bytes, nodes, columns or rows | limit error (fatal) |
| the command timeout | network error (fatal) naming the timeout |

Messages are capped at 2000 characters per error, eight errors at most; no credential appears in
them.

## Credentials

BIcraft sends a password or a token over HTTPS only: with an `http://` endpoint only anonymous
access is allowed, and any other credential is refused before a request is sent. In order:

1. the session's credential, `source.credentials {kind: analysisservices, server, authentication?:
   basic | token | anonymous, user?, password?, token?}`, kept in memory only and keyed by the
   endpoint's URL (scheme and host in lower case, the scheme's default port dropped, no trailing
   `/`); `windows` is refused (BIcraft has no Kerberos or NTLM client for HTTP);
2. the endpoint's organizational sign-in, `source.sign_in {kind: analysisservices, server}` (the
   token's scope defaults to `https://<host>/.default`, as for web sources; renewed when due);
3. `BICRAFT_ANALYSISSERVICES_USER` and `BICRAFT_ANALYSISSERVICES_PASSWORD` (Basic), else
   `BICRAFT_ANALYSISSERVICES_TOKEN`.

Without any, the request is not sent and the error names these ways. Privacy levels
(`source.privacy {kind: analysisservices, source: <URL>}`) and Data source settings key an endpoint
by the same URL. Data source settings list an endpoint as soon as its credential is entered
(2026-12-17), and Edit Permissions changes it (a user name and password, an access token or
anonymous access; the secret held is never shown) or Clear Permissions forgets it; Sign in… there
runs the endpoint's organizational sign-in.

## Cubes

Without `Query`, `AnalysisServices.Database(server, database)` is a navigation table of the
database's cubes, and each cube's views are read with the cube functions, folded into one MDX
query per view. The navigation is BIcraft's own shape, written to take the M the Navigator is
reported to write (not observed in Desktop: no server was available):

```
Source = AnalysisServices.Database("https://bi.example.com/olap/msmdpump.dll", "Shop",
    [TypedMeasureColumns = true, Implementation = "2.0"]),
Cube = Source{[Id = "Sales"]}[Data]{[Id = "Sales"]}[Data],
View = Cube.Transform(Cube, {
    {Cube.AddAndExpandDimensionColumn, "[Customer]", {"[Customer].[City].[City]"}, {"Customer.City"}},
    {Cube.AddMeasureColumn, "Amount", "[Measures].[Amount]"}})
```

**Navigation.** A `Discover` of `MDSCHEMA_CUBES` restricted to `CATALOG_NAME` gives the
database's cubes and perspectives. The database's table has one row per cube (`CUBE_TYPE`
`CUBE`, no `BASE_CUBE_NAME`; dimension cubes, `CUBE_TYPE` `DIMENSION`, are left out): `Name`
and `Id` the cube's name, `Kind` `Cube`. Its `Data` is a table of the cube itself (`Kind`
`Cube`) and of its perspectives (the rows whose `BASE_CUBE_NAME` is the cube, `Kind`
`Perspective`), by `Name` and `Id`; each `Data` there is a cube value. At most 100 000 rows per
listing.

**A cube's dimensions and measures.** Opening a view sends `Discover`s of
`MDSCHEMA_DIMENSIONS`, `MDSCHEMA_LEVELS` and `MDSCHEMA_MEASURES`, restricted to `CATALOG_NAME`
and `CUBE_NAME` (the cube or the perspective) and with the `Catalog` property, at most 100 000
rows each. The measure dimension (`DIMENSION_TYPE` 2) and the `All` levels (`LEVEL_TYPE` 1) are
left out. `MDSCHEMA_HIERARCHIES` is not read: a level's row names its hierarchy.

**The view.** `Cube.AddAndExpandDimensionColumn(cube, dimension, attributes, names)` names the
dimension by its unique name (`[Customer]`) and each attribute by the unique name of a level of
that dimension (`[Customer].[City].[City]`, `[Customer].[Geography].[Country]`), as
`MDSCHEMA_LEVELS` gives them (matched exactly); the column holds each member's caption, as text.
`Cube.AddMeasureColumn(cube, name, measure)` names the measure by its unique name
(`[Measures].[Amount]`) or its `MEASURE_NAME`. `Cube.CollapseAndRemoveColumns` removes columns,
and the next query aggregates the measures over the coarser rows on the server. `Cube.Transform`
of these steps is the same as the steps one by one. The other cube functions are refused on an
Analysis Services cube (data-sources.md, *Connectors*, `folds_cube`). The column names are the
ones the query gives (Learn: `newColumnNames`, else the attribute names).

**The query.** A view becomes one `Execute` with `Catalog`, `Format` `Multidimensional`,
`AxisFormat` `TupleFormat` and `Content` `Data`, of:

```
SELECT {[Measures].[Amount], …} ON 0,
  NON EMPTY {[Customer].[City].[City].MEMBERS} * {[Product].[Color].[Color].MEMBERS} ON 1
FROM [Sales]
```

the levels in the order their columns first appear, each once; the measures likewise. Without a
measure column, axis 0 is `{[Measures].DefaultMember}` and its cells are not read (the rows are
the combinations with data for the default measure); without an attribute column there is no axis
1 and the view is one row, the totals; a view without columns is an empty table and sends nothing.
Names come from the server's rowsets (checked to be bracketed MDX names), the cube's in brackets
with `]` doubled. Two levels of one hierarchy in one view are refused (MDX cannot cross-join a
hierarchy with itself).

**The answer.** The `mddataset` result: axis 0's tuples are the measures in the query's order,
axis 1's each a row, one `Member` per level in the query's order (its `Caption` the column's
value); cell `i × (axis 0's tuple count) + j` is row `i`'s measure `j`, a missing `Cell` null.
A cell's `Value` is read by its `xsi:type` and converted to the measure column's type: with
`TypedMeasureColumns = true` the type of `MDSCHEMA_MEASURES`' `DATA_TYPE` (OLE DB type codes:
2 and 17 `Int16.Type`, 16 `Int8.Type`, 3 and 18 `Int32.Type`, 20 and 19 `Int64.Type`, 4
`Single.Type`, 5 `Double.Type`, 6, 14, 21 and 131 `Decimal.Type`, 11 logical, 7 datetime, 130
text, any other `Double.Type`), else `Double.Type`. A cell holding an `Error` is a catchable
`DataSource.Error` with its description. Axis 0 has at most 10 000 tuples, axis 1 at most the
caller's row cap (more is a limit error); the byte, node and time bounds of [Answers](#answers)
apply.

**Filters.** A `Table.SelectRows` on the view's attribute columns that the evaluator folds
(`=`, `List.Contains`, `and` of them, on text) narrows that level's set on axis 1 to
`FILTER([level].MEMBERS, [hierarchy].CurrentMember.Properties("MEMBER_CAPTION") = "…" OR …)`
(at most 1 000 captions per level; a `"` doubled). MDX compares strings without regard to case,
so this may keep more members than M would: the filter is then applied again to the rows, exactly
as M does, and a `Table.FirstN` after the cube steps is taken after it. Any other filter, and any
filter on a measure column, runs in the evaluator over the rows read.

**Navigator.** `source.navigate {kind: analysisservices, server, database?}` (2026-12-17, G58)
lists the cubes and perspectives of the server's databases, or of the one database named, named
`database.view`, with the same steps as AtScale's (see [AtScale](#atscale)) from
`AnalysisServices.Databases(server)` or `AnalysisServices.Database(server, database)`. Each item
carries an `error` saying it loads once `Cube.Transform` adds its dimensions and measures, and a
`view` `{database, cube, view}`. It needs `source.credentials {kind: analysisservices}` first and
runs only for `allow_connectors: ["analysisservices"]`.

**A view's fields** (2026-12-17, G21 and G58). The same command with `view: {database, cube,
view?}` answers one cube or perspective instead of the list: its `dimensions`, each with its
`hierarchies` and their `levels` (unique name and caption), and its `measures` (unique name,
caption, display folder), read through the schema rowsets the view's query already reads
([Cubes](#cubes); `MDSCHEMA_HIERARCHIES` is not read: a level's row names its hierarchy, and a
dimension or a hierarchy is captioned by the last part of its unique name). A level is captioned
by `LEVEL_CAPTION` and a measure by `MEASURE_CAPTION` when the rowset has them, else by the last
part of the unique name and by `MEASURE_NAME`. At most 10 000 levels and as many measures (more is
a limit error); a rowset without the columns the view needs is a protocol error. With `fields`
(the unique names of levels and measures, at most 256, each one of the cube's) the answer's `m`
is the view's query: the navigation steps, then

```
#"Added Items" = Cube.Transform(Sales_Cube, {
    {Cube.AddAndExpandDimensionColumn, "[Customer]", {"[Customer].[City].[City]"}, {"Customer.City"}},
    {Cube.AddMeasureColumn, "Units", "[Measures].[Units]"}})
```

one `Cube.AddAndExpandDimensionColumn` per dimension with its chosen levels, then one
`Cube.AddMeasureColumn` per measure, all in the cube's order whatever the order chosen; a level's
column is named `<dimension caption>.<level caption>`, a measure's by its caption, a repeated name
followed by ` (2)`, ` (3)`…. Its `error` is null: the item loads. Without fields the `m` is the
view alone and keeps the `error`. Two levels of one hierarchy are written as chosen and refused
when the query runs ([Cubes](#cubes)). Get data's *SQL Server Analysis Services database* and
*AtScale cubes* entries show a clicked cube's fields as a tree under it (dimensions > hierarchies >
levels, then *Measures* > display folders > measures) with a box per level and measure; each
change asks the command again, gives the item its query, ticks it and previews it, and Load writes
it. The step name, the column names and the tree are BIcraft's own: Desktop's Navigator was not
observed (no server, and Desktop was not used for this).

## AtScale

Status: implemented 2026-12-17 (G21), import mode. **It has not been tried against a real AtScale
server**; it is tested only against the scripted endpoint of `crates/xmla/src/fake.rs` in its
AtScale mode.

**Sources.** Microsoft Learn, `power-query/connectors/atscale-cubes` (updated 2026-10-09):
`AtScale.Cubes(server [, options])`, the server a URL such as
`https://contoso.atscale.com:10502/xmla/…`, the options `TypedMeasureColumns`, `CommandTimeout`
and `ConnectionTimeout`, authentication kind *AtScale*, Import and DirectQuery; the page shows no
Navigator. AtScale's public documentation (documentation.atscale.com, read 2026-12-17): the
*Data Catalog API* request reference (the XMLA endpoint `http://HOST:10502/xmla/ORGANIZATION`, each
request a SOAP `Execute` with the catalog in `Properties/PropertyList/Catalog`, an
`Authorization: Bearer` API token) and its pages *catalogs*, *cubes*, *dimensions*,
*hierarchies*, *levels* and *measures* (`SELECT <columns> FROM $system.DBSCHEMA_CATALOGS`,
`$system.MDSCHEMA_CUBES` … with each rowset's column list; "a catalog corresponds to a project
in AtScale"; no restriction or `WHERE` shown); *Authentication* (the API token generated in
Design Center); *Create a new connection in Excel* (Excel connects to the endpoint as to Analysis
Services, with the AtScale user name and password, or Windows sign-in through Kerberos).
AtScale's pages list no MDX functions; the queries sent are the plain shapes of
[Cubes](#cubes), the MDX Excel's Analysis Services client sends.

**The function.** `server` is the URL of AtScale's XMLA endpoint, `https://` or `http://` with a
path (`https://atscale.example.com:10502/xmla/default`); a URL without a path, with a user part,
a query or a fragment, or a bare host is refused. `options` may hold `TypedMeasureColumns`,
`CommandTimeout` and `ConnectionTimeout`, as for Analysis Services (see [The
functions](#the-functions)); any other option, such as `Query` (AtScale's Power BI page: "Do not
enter an MDX or DAX query as a connection parameter"), is refused with an error naming it. It
runs only for `allow_connectors: ["atscale"]`.

**Navigation.** `AtScale.Cubes(server)` is the table of the endpoint's catalogs (AtScale
projects), `Kind` `Database`; each catalog's `Data` is the table of its cubes, each cube's `Data`
the cube and its perspectives, as for an Analysis Services database ([Cubes](#cubes)). This is
BIcraft's own shape: Learn shows no Navigator, and Desktop's was not compared. `source.navigate
{kind: atscale, server}` lists each catalog's cubes and perspectives, named `catalog.view`, with
the query reaching the view:

```
Source = AtScale.Cubes("https://atscale.example.com:10502/xmla/default"),
#"Sales Insights_Database" = Source{[Name="Sales Insights",Kind="Database"]}[Data],
#"Internet Sales_Cube" = #"Sales Insights_Database"{[Id="Internet Sales"]}[Data],
Lite_Perspective = #"Internet Sales_Cube"{[Id="Lite"]}[Data]
```

and an `error`: a cube's rows are its views, so the query loads once `Cube.Transform` adds its
dimensions and measures (as in [Cubes](#cubes)).

**Requests.** The same client as Analysis Services ([Requests](#requests): `POST`, the same
headers, no redirect, no proxy, the same certificate settings). The schema rowsets are read the
way AtScale's Data Catalog API documents them: a tabular `Execute` of

| Rowset | Statement |
|---|---|
| the catalogs | `SELECT CATALOG_NAME FROM $system.DBSCHEMA_CATALOGS` (no `Catalog` property) |
| a catalog's cubes | `SELECT CUBE_NAME, CUBE_TYPE, BASE_CUBE_NAME FROM $system.MDSCHEMA_CUBES` |
| a cube's dimensions | `SELECT CUBE_NAME, DIMENSION_UNIQUE_NAME, DIMENSION_TYPE FROM $system.MDSCHEMA_DIMENSIONS` |
| its levels | `SELECT CUBE_NAME, DIMENSION_UNIQUE_NAME, HIERARCHY_UNIQUE_NAME, LEVEL_UNIQUE_NAME, LEVEL_TYPE FROM $system.MDSCHEMA_LEVELS` |
| its measures | `SELECT CUBE_NAME, MEASURE_NAME, MEASURE_UNIQUE_NAME, DATA_TYPE FROM $system.MDSCHEMA_MEASURES` |

each with `Catalog` the catalog. AtScale shows no restriction, so the statements read every
cube's rows and the connector keeps those whose `CUBE_NAME` is the view's (an answer without that
column is a protocol error). A view's query and its answer are those of [Cubes](#cubes), the same
`Execute` of MDX with `Catalog`. The bounds and errors of [Answers](#answers) and
[Errors](#errors) apply; messages start with `AtScale:`.

**Credentials.** Learn names the authentication kind *AtScale* without its fields; AtScale
documents a user name and password (Excel) and an API token sent as `Authorization: Bearer`
(Data Catalog API). BIcraft sends either over HTTPS only (an `http://` endpoint gets no request
once a credential is set): `source.credentials {kind: atscale, server, authentication?: basic |
token, user?, password?, token?, clear?}`, kept in memory only and keyed by the endpoint's URL as
[Credentials](#credentials) keys it, else `BICRAFT_ATSCALE_USER` and `BICRAFT_ATSCALE_PASSWORD`
(Basic), else `BICRAFT_ATSCALE_TOKEN`. Windows sign-in (Kerberos) is refused. Privacy levels and
Data source settings key the endpoint by the same URL (`source.privacy {kind: atscale}`), list
it once a credential is entered and edit (a user name and password or an API token, never shown
back) or clear it (2026-12-17).

**A view's fields.** `source.navigate {kind: atscale, server, view: {database, cube, view?},
fields?}` (`database` the catalog) answers as Analysis Services' does ([A view's
fields](#cubes)), from the same `$system` statements: AtScale's pages list no caption or display
folder column in them that BIcraft could check (its documentation pages could not be read on
2026-12-17), so the statements are unchanged and an AtScale level or measure is captioned by the
last part of its unique name or its `MEASURE_NAME`, with no display folder.

**Not done.** A real AtScale server; the token form of the `/auth` endpoint (a user name and
password exchanged for a token on another port); the model-specific `/engine/xmla/…` endpoints
of AtScale's DAX connections; DirectQuery; captions
and display folders. Get data's *AtScale cubes* entry (2026-12-17, G58) lists the cubes, sends the
user name and password or the API token through `source.credentials`, and chooses a view's
dimensions and measures in the Navigator; Data source settings edits and clears that credential.

## Not done

- Two levels of one hierarchy in one view (a user hierarchy's levels expanded together), member
  keys and properties (`Cube.AttributeMemberId`, `Cube.AttributeMemberProperty`), parameters
  (`Cube.ApplyParameter`), `Cube.ReplaceDimensions`, measures given as functions, and display
  folders: refused on an Analysis Services cube.
- Comparing the cube navigation, the Navigator's fields, step and column names and types with
  Desktop's (the Navigator chooses a view's dimensions and measures since 2026-12-17, BIcraft's
  own shape).
- Get data's *Azure Analysis Services database* entry (it would only be refused, see above).
- Azure Analysis Services and Power BI's XMLA endpoint (no documented HTTPS endpoint for XMLA),
  Windows sign-in, Analysis Services' TCP transport.
- `Culture`, `SubQueries` 0 and 1, `Value.NativeQuery`, Connect live.
- Reading the answer as it arrives: it is held whole, so a very large rowset meets the byte or node
  cap.
- A comparison with Desktop: its column names, types (measure columns as numbers without
  `TypedMeasureColumns`) and errors for the same statement have not been observed.
