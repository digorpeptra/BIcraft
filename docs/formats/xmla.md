# Analysis Services connector (XML for Analysis over HTTP, `crates/xmla`)

Status: implemented 2026-12-15 (G21), import mode with a native statement only. **It has not been
tried against a real Analysis Services server.** No server was available, so the protocol is
implemented from the sources below and tested only against the scripted endpoint of
`crates/xmla/src/fake.rs`.

It runs these functions in BIcraft's Power Query evaluator:

- `AnalysisServices.Databases(server [, options])`: the server's databases;
- `AnalysisServices.Database(server, database, [Query = "…"] )`: the rowset of a DAX or MDX
  statement.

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
    `/as/msmdpump.dll`).
- Microsoft Learn, `powerquery-m/analysisservices-database` and
  `powerquery-m/analysisservices-databases`: the signatures and the options `Query`,
  `TypedMeasureColumns`, `Culture`, `CommandTimeout`, `ConnectionTimeout`, `SubQueries` (0, 1 or
  2, default 2) and `Implementation`.
- Microsoft Learn, `power-query/connectors/sql-server-analysis-services` (Basic, Microsoft account,
  organizational account and Windows sign-in; the *MDX or DAX query* option; Import and Connect
  live) and `power-query/connectors/azure-analysis-services` (organizational account only).
- Microsoft Learn, `analysis-services/instances/configure-http-access-to-analysis-services-on-iis-8-0`:
  the endpoint is the URL of `msmdpump.dll` (`https://<server>/olap/msmdpump.dll`); Windows, Basic
  and anonymous sign-in; Basic sends the password as is, so HTTPS; from SQL Server Analysis
  Services 2025 msmdpump requires a secure channel by default.
- ISO/IEC 9075-14 (SQL/XML), the `_xHHHH_` escape of characters an XML name cannot hold.

All read on 2026-12-15. No client library was read or used, and no GPL source was read.

## The functions

`server` is the URL of an endpoint, `http://` or `https://`, with a path
(`https://bi.example.com/olap/msmdpump.dll`); a user part, a query or a fragment is refused. Other
servers are refused with the reason:

| Server | Why it is refused |
|---|---|
| `asazure://<region>.asazure.windows.net/<server>` (Azure Analysis Services) | Microsoft documents no HTTPS endpoint for its XMLA requests (Learn documents its asynchronous refresh REST API, not XMLA) |
| `powerbi://api.powerbi.com/v1.0/myorg/<workspace>` (Power BI's XMLA endpoint) | the same |
| a server name (`localhost`, `server\instance`) | Analysis Services' own TCP protocol with Windows sign-in, which BIcraft does not have |

`AnalysisServices.Database` needs `Query`: without it the function returns the database's cubes,
which the Navigator then opens with the cube functions (`Cube.Transform`,
`Cube.AddAndExpandDimensionColumn`, `Cube.AddMeasureColumn`, …), not run by BIcraft; the error says
so and asks for a statement. Opening a database of `AnalysisServices.Databases` is refused the same
way.

`options` is a record, a null value counting as absent:

| Option | Effect |
|---|---|
| `Query` | the DAX or MDX statement (text, at most 1 MiB), sent as `Execute`'s `Statement`; `.Database` only |
| `TypedMeasureColumns` | `true` or `false`, accepted: the rowset's schema types every column of a statement's answer |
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
by the same URL.

## Not done

- A database's cubes in the Navigator and the cube functions Desktop's Navigator writes
  (`Cube.Transform`, `Cube.AddAndExpandDimensionColumn`, `Cube.AddMeasureColumn`, …): their M has
  not been observed in Desktop, and BIcraft does not run them.
- Get data's *SQL Server Analysis Services database* and *Azure Analysis Services database*
  entries (the second would only be refused, see above).
- Azure Analysis Services and Power BI's XMLA endpoint (no documented HTTPS endpoint for XMLA),
  Windows sign-in, Analysis Services' TCP transport.
- `Culture`, `SubQueries` 0 and 1, `Value.NativeQuery`, Connect live.
- Reading the answer as it arrives: it is held whole, so a very large rowset meets the byte or node
  cap.
- A comparison with Desktop: its column names, types (measure columns as numbers without
  `TypedMeasureColumns`) and errors for the same statement have not been observed.
