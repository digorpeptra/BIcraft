# Web and OData connectors (as implemented in `crates/webdata`)

Status: implemented 2026-11-19 (M11 lot 11). `Web.Contents(url, options)` and
`OData.Feed(serviceUri, headers, options)` in BIcraft's Power Query evaluator, over HTTP or HTTPS,
anonymously or with a credential set per URL (2026-11-20, [sharepoint.md](sharepoint.md) *Web
credentials*). Opt-in like the other connectors ([data-sources.md](data-sources.md), *Connectors*):
`Web.Contents` runs only for `allow_connectors: ["web"]`, `OData.Feed` only for `["odata"]`.

**Sources.** Public documentation only: the Power Query M reference on Microsoft Learn
(`Web.Contents` and its options, `OData.Feed` and its options), the Power Query connector
articles *Web* and *OData Feed* on Microsoft Learn (the From Web basic dialog, the
`[Implementation="2.0"]` option and the `Source{[Name=…,Signature="table"]}[Data]` navigation
step they show), and the OASIS OData v4.01 standards: *Part 1: Protocol* (service document,
server-driven paging, `OData-MaxVersion`), *Part 2: URL Conventions* (system query options,
literals, `null` in comparisons, `$orderby` null order), *JSON Format* (`@odata.context`,
`@odata.nextLink`, `IEEE754Compatible`, primitive value representations; v3 JSON light names
`odata.metadata`, `odata.nextLink`) and *CSDL XML Representation* (`EntityContainer`,
`EntitySet`, `EntityType`, `BaseType`, `Property`, `EnumType`, `TypeDefinition`, schema
`Alias`, `ComplexType`, `NavigationProperty`, `NavigationPropertyBinding`, `Key`; the v3
`Association` and its `End` `Multiplicity`); for v2 and v3 services (2026-12-01, G69), the OData v2/v3 protocol documents *Atom
Format* and *JSON Verbose Format* (`d`, `results`, `__next`, `EntitySets`, `__metadata`), RFC
4287 (Atom) and RFC 5023 (AtomPub service documents, `xml:base`). The tests run against an in-process HTTP server of our own
(`crates/webdata/src/fake.rs`); no Desktop capture and no public service were used, and the M
shapes were not compared with a file Desktop saved.

## HTTP

| Point | What BIcraft does |
|---|---|
| Client | `ureq` 3 (blocking), rustls with the Mozilla roots (webpki-roots), no proxy, `User-Agent: bicraft/<version>`; plain `http://` is allowed, as in Desktop |
| Deadlines | connect 30 s; each request 100 s (Power Query's documented default), or the query's `Timeout` <!-- perf-guard: ok (BIcraft's own time-outs, not a measurement) --> |
| Caps | a response body of at most 256 MiB (and the evaluation's `max_bytes`), headers 64 KiB; more is `Error::LimitExceeded` |
| Redirects | up to 10, followed by the client |
| Cache | each connector keeps its successful responses by request (URL, headers, body), up to 64 MiB: a query that reads one URL twice sends one request; `IsRetry = true` skips it |
| URLs | absolute `http`/`https` only, a host and no user name, no space or control character, at most 64 KiB |

## Web.Contents

`Web.Contents(url, [options])` returns the response body as a binary value (the evaluator's
`Json.Document`, `Csv.Document`, `Excel.Workbook`, `Text.FromBinary`… read it). Options:

| Option | Effect |
|---|---|
| `RelativePath` | appended to the URL's path, one `/` between them, before its query |
| `Query` | a record of texts (or lists of texts, one pair per item) added to the query string, percent-encoded (UTF-8, space as `%20`) |
| `Headers` | a record of texts sent as headers; `Host`, `Content-Length`, `Transfer-Encoding`, `Connection`, `Upgrade`, `TE`, `Trailer` are refused |
| `Timeout` | a duration: the request's deadline |
| `Content` | a binary: the request is a `POST` with that body |
| `ManualStatusHandling` | a list of status codes whose body is returned instead of an error |
| `IsRetry` | `true`: the cache is not read |
| `ExcludedFromCacheKey` | accepted, without effect (every request is its own cache key) |
| `ApiKeyName` | refused: it needs a stored Web API key |

Any other option is refused (`Error::UnsupportedSource`). A status outside 200–299 (and outside
`ManualStatusHandling`) is a catchable `DataSource.Error` with the message
`Web.Contents failed to get contents from '<url>' (<status>): <reason>`. A failed connection is
`Error::Connector` (fatal). The binary's metadata (`Value.Metadata`: `Content.Type`,
`Response.Status`, …) is not given.

**Get data › Web** (`source.navigate {kind: web, url}`) reads the URL once, then lists it as a
JSON file when its first non-blank byte is `{` or `[` (`Json.Document(Web.Contents(url))`), as a
delimited text file when it does not start with `<` (`Csv.Document(Web.Contents(url),[Delimiter=…,
Encoding=…, QuoteStyle=QuoteStyle.Csv])`, the header and type steps of a local file), and as the
tables of an HTML page (2026-12-01, G69: `Web.Page(Web.Contents(url))`, each table with rows an
item, [data-sources.md](data-sources.md), *Navigator (Get data)* and *Library*, Web pages). An XML document is
refused (read it with `Xml.Tables(Web.Contents(url))`); `Web.BrowserContents` is not
implemented. A JSON or text item is named after the last segment of the URL's path without its
extension (else the host).

## OData.Feed

`OData.Feed(serviceUri, headers, options)`: `headers` is a record of texts (as `Headers`);
options:

| Option | Effect |
|---|---|
| `Implementation`, `ODataVersion`, `EnableBatch`, `Concurrent` | accepted, without effect |
| `FunctionOverloads` | accepted; each overload of a function import is its own entry whatever its value (Learn: the v4 default); `false`, one union function per name (Learn: the v3 default), is not implemented |
| `Headers` | more headers (as `Web.Contents`) |
| `Query` | custom query options (texts), sent with every request; a name starting with `$` is refused, except `$expand` (2026-12-17, G69), sent with the entity set's requests only ([Navigation, complex and collection columns](#navigation-complex-and-collection-columns)) |
| `Timeout` | each request's deadline |
| `MoreColumns` | `false` accepted; `true` refused |

Any other option (`IncludeAnnotations`, `OmitValues`, `ApiKeyName`, …) is refused. Requests send
`Accept: application/json;odata.metadata=minimal;IEEE754Compatible=true` and
`OData-MaxVersion: 4.0`; the `$metadata` request sends `Accept: application/xml`.

### Formats

Requests accept JSON light first (`Accept: application/json;odata.metadata=minimal;
IEEE754Compatible=true`), then plain JSON, Atom (`application/atom+xml`, `application/atomsvc+xml`)
and XML, with `OData-MaxVersion: 4.0` and `MaxDataServiceVersion: 3.0`. Since 2026-12-01 (G69) a
v2 or v3 service's other answers are read too, rewritten into the JSON light shape before
anything else looks at them (`crates/webdata/src/legacy.rs`):

| Answer | Read as |
|---|---|
| AtomPub service document (`<service>`) | each `workspace`'s `collection`: name its `atom:title` (else its `href`), URL its `href` resolved against `xml:base` (else the service root); the `$metadata` beside `xml:base` |
| Atom feed (`<feed>`) or entry | each `entry`'s `m:properties` (in its `content`, or in the entry for a media entry): `m:null="true"` null, `Edm.Boolean` values logical, the others their text, read by the column's type below; complex values left out; the entity set from the feed's `self` link (else the URL's last segment); `<link rel="next">` resolved against `xml:base` |
| verbose JSON `{"d": …}` | `d.EntitySets` (a list of names): a service document; `d.results` (with `d.__next`) or a `d` list (v1): an entity set's page, named after the URL's last segment, `$metadata` beside it; `__metadata` and deferred navigation properties are not columns |

Such a service is *legacy*: a date literal in a folded filter is written
`datetime'YYYY-MM-DDT00:00:00'` (v2 and v3 have no date type), a `datetime` `datetime'…'` and a
`datetimezone` `datetimeoffset'…'` ([Folding](#folding)). The XML is read without a DTD,
with a node cap (8 million) and the depth check of `$metadata`. An Atom or XML error body gives
its `message` element's text.

### Navigation

Opening a feed reads the document at its URL once:

- `@odata.context` (v3: `odata.metadata`) without a `#` fragment, or no context: a **service
  document**. Its `value` entries of kind `EntitySet` (no `kind`: an entity set, as in v3) become
  the navigation table `Name`, `Data`, `Signature` (`"table"`), `Kind` (`"Table"`); then its
  entries of kind `Singleton` that `$metadata` describes, and the function imports of
  `$metadata` (2026-12-18, G69, [Singletons and function imports](#singletons-and-function-imports)).
  An entry whose `url` is on another origin is left out. Listing reads `$metadata` (once per
  evaluation, as before for a table).
- A fragment (`$metadata#Products`, `#Products(ID,Name)`): the feed is that **entity set**, a
  table whose rows are that document and its next pages; nothing folds into it.

The `$metadata` URL is the context's part before `#` (relative to the request's folder when
relative), else `<service>/$metadata`; it must be on the feed's origin. It is read once per feed.

**Get data › OData feed** (`source.navigate {kind: odata, url}`) lists the entity sets, each with
the query

```m
let
    Source = OData.Feed("https://host/service/", null, [Implementation="2.0"]),
    Products_table = Source{[Name="Products",Signature="table"]}[Data]
in
    Products_table
```

(a feed that is an entity set: one item, `Source` alone). The `Kind` column and the step names
are BIcraft's; whether Desktop's navigation table has a `Kind` column was not checked. The
Navigator lists the entity sets only: a singleton and a function import are reached in M
(`Source{[Name="Me",Signature="record"]}[Data]`).

### Columns and values

The columns are the entity type's structural properties, base types first (`BaseType` followed
up to 32 levels, aliases resolved), in `$metadata` order:

| EDM type | M type | JSON value read |
|---|---|---|
| `Edm.String`, `Edm.Guid`, an enumeration | text | a string |
| `Edm.Boolean` | logical | `true` / `false` (or the texts `"true"` / `"false"`) |
| `Edm.SByte`, `Edm.Byte`, `Edm.Int16`, `Edm.Int32`, `Edm.Int64` | `Int8`, `Int16` (both), `Int16`, `Int32`, `Int64` | a number or a string of digits (`IEEE754Compatible`), range-checked |
| `Edm.Single`, `Edm.Double` | `Single`, `Double` | a number, or `"INF"`, `"-INF"`, `"NaN"`, a numeric string |
| `Edm.Decimal` | decimal | a number (its JSON text) or a numeric string, exact |
| `Edm.Date` | date | `YYYY-MM-DD` |
| `Edm.DateTimeOffset` | datetimezone | `YYYY-MM-DDThh:mm[:ss[.f…]]` and `Z` or `±hh:mm` (milliseconds kept) |
| `Edm.DateTime` (v2/v3) | datetime | ISO text, or `/Date(ms[±offset])/` (ms since 1970 UTC) |
| `Edm.TimeOfDay` | time | `hh:mm[:ss[.f…]]` |
| `Edm.Binary` | binary | base64 or base64url, padding optional |
| a `TypeDefinition` | its underlying type | |
| `Edm.Duration` (v4), `Edm.Time` (v2/v3) | duration (since 2026-12-18; `any` before) | `[-]P[nD][T[nH][nM][n[.f]S]]` |
| a complex type | record | an object |
| `Collection(…)` | any (the values are lists) | an array |
| a navigation property | record (one entity), table (a collection) | read when used |

The last four since 2026-12-17 (G69), in the next section. Left out (no column): `Edm.Stream`,
geography and geometry types, a collection of collections. A missing property is `null`; annotations
(`@odata.etag`, `Prop@odata.type`) are ignored. A value that does not read as its type is
`Error::Connector`.

### Navigation, complex and collection columns

Since 2026-12-17 (G69). Sources: OASIS *OData Version 4.01 Part 1: Protocol* (§10 *Context URL*,
§11.2.6 *Requesting Related Entities*, 204 No Content for a single-valued navigation property
with no entity), *Part 2: URL Conventions* (§4.3 *Addressing Entities*, §4.3.1 key predicates,
§4.4 *Addressing References between Entities*, §5.1.3 `$expand`, the ABNF's `durationValue`),
*JSON Format* (§8 *Navigation Property*, `@odata.navigationLink`, `@odata.id`, an expanded
collection's `Nav@odata.nextLink`; the v3 names `navigationLinkUrl`, `odata.id`), *CSDL XML
Representation* (§6 *Structural Property*, `Collection(…)`, §7 *Navigation Property*, §8
*Complex Type*, §4.4 `Edm.Duration`), the OData v2/v3 documents (`Edm.Time`, `nL` and
`guid'…'` key literals, `__deferred`, `__metadata.uri`, `Association`), Learn's *OData.Feed*
page and *OData Feed* connector article (expanding a column of records or tables). The shapes
were not compared with Desktop; no real service was tried.

The columns follow the structural properties: each navigation property, in `$metadata` order,
after them. A property whose target entity type `$metadata` does not describe has no column.

| Property | Cell |
|---|---|
| complex | a record of its properties (base type first), nested complex values at most 32 deep |
| collection of primitives or complex values | a list; the values of all collections in one page count toward the evaluation's row cap |
| `Edm.Duration`, `Edm.Time` | a duration (days, hours, minutes and seconds to the millisecond; years and months refused) |
| navigation to one entity | a record, read only when used; `null` when the service answers 204 |
| navigation to a collection | a table, read only when used, its pages followed as the entity set's |

**Read only when used.** A navigation cell sends no request until its value is needed: a field
of the record (`[Manager][Name]`), a row or the rows of the table, an operator on it, a library
function given it (`Table.ExpandRecordColumn`, `Table.ExpandTableColumn`, `Table.RowCount`, …).
A function defined in M receives it unread, so `each [Manager]` in `Table.TransformColumns` or a
type test (`v is record`) reads nothing; the type test is true even when the read would give
`null`. Each value is read once per evaluation. The request goes to the navigation link the
payload gives (`Nav@odata.navigationLink`, v3 `Nav@odata.navigationLinkUrl`, verbose
`Nav.__deferred.uri`), else to the entity's URL and `/Nav`: the entity's URL is its
`@odata.id` (v3 `odata.id`, verbose `__metadata.uri`), else its set's URL and key predicate
(`Customers(1)`, `Rows(K='O''Hara',N=7)`; v2/v3 `7L` and `guid'…'`). Links resolve against the
page read; one on another origin is refused. It uses the feed's credentials, headers and custom
query options (not `$expand`) and the HTTP client's caps. A read entity's record has an
`@odata.id` field, its own URL, so its navigation cells can be read in turn.

**`$expand`.** A navigation property the payload holds inline is read from it: `null`, an
object (a record), or an array (a table whose next pages follow `Nav@odata.nextLink`). It is
there when the entity-set URL has `$expand=…` or the `Query` option gives `#"$expand"` (sent
with the entity set's requests, not the service document's or `$metadata`'s). The value is sent
as written, so it may nest options (OData v4 *Part 2: URL Conventions*, §5.1.3:
`Orders($expand=Customer($select=Name);$select=ID,Amount)`): each level the payload holds is
read inline, an entity's unselected properties `null`, and a level it does not hold is read from
its link when used (tested against the test server, 2026-12-18). A level read inline counts as
the link it stands for: past 32 levels, the same limit error as links followed one by one. Atom
inline expansions are not read. A folded `$select` names the selected structural properties and
the key; navigation columns are not sent in it.

**Bounds.** Errors, not hangs: navigation links followed more than 32 deep from the feed
(`OData.Feed: <url> is more than 32 navigation links away from the feed`, which stops a cycle
of links), the pages of a collection whose next link repeats one already read (`… link back
to …`) or past the client's page cap, a complex value nested more than 32 deep, collection
values past the row cap. These are limit errors, which `try` does not catch.

**Loading.** A model load (Navigator *Load*, `table.import`, `model.refresh`) leaves out the
navigation, complex and collection columns a query keeps as the connector gave them, without
reading them, so an entity set loads the columns it loaded before these columns existed: its
primitive properties. This is BIcraft's choice; what Power BI Desktop does with such columns on
load was not observed. A duration column (2026-12-18) is typed `duration` and loads as Power
Query loads a duration: a decimal number of days (Learn, *Data types in Power BI Desktop*: a
Duration "converts into a Decimal number when loaded into the model"), whether the rows stream
from the connector or a local step ran over them. The marker follows the column through steps that keep
its type (a rename, a filter, a sort); a streamed query does not ask the service for those
columns. The load's answer names them in its `warnings` (`columns left out of the load,
unread: …`). A column the query expands (`Table.ExpandRecordColumn`,
`Table.ExpandTableColumn`) or builds from one (`Table.AddColumn(…, each [Address][City])`)
loads as any column; a record or table column built otherwise is refused as before (``a
record value cannot be loaded into a column``), and so is a query whose columns are all left
out. The editor's preview still shows them, as `[Record]`, `[Table]` and `[List]`. The
Dynamics and Dataverse feeds, which run on this connector, load the same way.

### Singletons and function imports

Since 2026-12-18 (G69). Sources: OASIS *OData Version 4.01 CSDL XML Representation* (§13
*Entity Container*: `Singleton`, `FunctionImport` and its `Function`, `EntitySet`,
`IncludeInServiceDocument`; §12 *Action and Function*: `Function`, `IsBound`, `Parameter`,
`Nullable`, `ReturnType`, overloads; `ActionImport`), *Part 1: Protocol* (§11.5.4 *Functions*,
§11.5.5 *Actions*: a function has no side effects and is read with `GET`, an action is
`POST`), *Part 2: URL Conventions* (§4.11 *Addressing Operations*, function parameters in
parentheses, `Name()` for none; §5.1.1 literals), *JSON Format* (§7 *Structural Property*: a
primitive or collection answer in `value`, a complex or entity answer the object itself), the
OData Core vocabulary (`Core.OptionalParameter`), the OData v2/v3 documents (`FunctionImport`
with `ReturnType`, `EntitySet`, `m:HttpMethod`, `IsSideEffecting`; service-operation parameters
as query options; literal suffixes `L`, `M`, `d`, `f`; `guid'…'`, `datetime'…'`), and Learn's
*OData.Feed* page, which documents only `FunctionOverloads` (v4: each overload its own entry).
Learn does not say what a singleton or a function import looks like in the navigation table:
the shapes below are BIcraft's choice and were not compared with Desktop; no real service was
tried.

| Entry | `Data` | `Signature` | `Kind` |
|---|---|---|---|
| a singleton the service document lists (kind `Singleton`) and `$metadata` describes | its entity, a record read when used (as a single-valued navigation property: its URL is the service document's, its navigation properties read from `<url>/<Nav>`) | `"record"` | `"Record"` |
| a function import (v4: of an unbound `Function`; v2/v3: one read with `GET`) | an M function | its M function type, `function (Count as number, Name as nullable text) as table` | `"Function"` |

The singletons and function imports come after the entity sets, singletons in service-document
order, functions in `$metadata` order. A singleton's request is sent when a field is used; listing
calls nothing.

**Function imports.** Each overload of a v4 function is its own row (same `Name`, its own
`Signature`). A parameter's type is its EDM type's M type (an enumeration is text, a type
definition its underlying type), `nullable` unless `Nullable="false"`, `optional` when it is
annotated `Core.OptionalParameter`; a parameter of a complex, collection or entity type is `any`.
A call first checks its arguments as M checks a typed function's (the count, then each value's
type; an error value is that error), then sends one request:

| Service | URL |
|---|---|
| v4 | `<root>/Name(p1=v1,p2=v2)` (`Name()` without parameters), percent-encoded, the custom query options after it |
| v2/v3 | `<root>/Name?p1=v1&p2=v2`, then the custom query options |

Literals follow the URL syntax: `null`, `true`/`false`, a quoted text (`'O''Hara'`), a GUID
(v2/v3 `guid'…'`), whole numbers for the integer types (v2/v3 `5L` for `Edm.Int64`), a
number for `Edm.Single`, `Edm.Double`, `Edm.Decimal` (`NaN`, `INF`, `-INF` for the first two;
v2/v3 suffixed `f`, `d`, `M`), a date (v2/v3 `datetime'…T00:00:00'`). A value of another type
(a `datetime`, `datetimezone`, `time`, binary or duration argument, a complex parameter) is
refused by name, nothing sent (`OData.Feed: the parameter … is not sent by BIcraft for this
value`). The answer reads by the return type:

| Return type | Value |
|---|---|
| a collection of entities | a table, read when used, its pages followed as an entity set's; its entities' keys follow the function import's `EntitySet` (`Customers(1)/Orders`), so their navigation columns work |
| one entity | a record (`null` for 204 No Content) |
| a primitive type | that value (`{"value": …}`, verbose `{"d": {"Name": …}}`) |
| `Edm.Duration` | a duration |
| a complex type | a record (the answer's object) |
| a collection of primitive or complex values | a list |
| none, or another type | refused by name when called |

The function uses the feed's credentials, headers, caps and custom query options; its request is
checked by the privacy firewall as a request of the feed, carrying what the calling step holds.
A feed's functions are called at most 10,000 times per evaluation (a limit error after that).

**Actions.** An action import (v4 `ActionImport`; a v2/v3 `FunctionImport` without
`m:HttpMethod="GET"` or `IsSideEffecting="false"`) is not listed: an action changes the
service's data, and a query does not run it. `Source{[Name="Reset"]}` (the name alone) is
refused by name (``OData.Feed: `Reset` is an action import: …``, a catchable
`DataSource.Error`); a lookup with other fields finds no row, as for any missing name.

**Bounds.** At most 1,000 function imports (overloads included) and 64 parameters each are read
from `$metadata`; the answers have the caps of the entity sets (rows, collection items, complex
nesting, pages).

### Folding

The remote table folds as the other connectors do ([data-sources.md](data-sources.md), *Query
folding*), into the system query options:

| Plan | Option |
|---|---|
| columns | `$select=A,B` |
| filter | `$filter=…`: `Col eq 5`, `ne`, `lt`, `le`, `gt`, `ge`; `Col eq null` / `Col ne null`; `(a) and (b)`; literals `true`/`false`, whole numbers, `YYYY-MM-DD` dates, `dateTimeOffset` values (below) |
| sort | `$orderby=A desc,B` (`folds_sort`) |
| limit | `$top=n`; a limit of 0 sends no request (the columns come from `$metadata`) |

OData compares with `null` as M does (`eq` and the order comparisons never match a null value,
`ne` does), and orders nulls first ascending, last descending, as M. Text columns are not
compared by the service (its collation is unknown: `[Name] = "x"` runs locally after the fetch),
nor `Edm.Single` and binary columns.

**Date and time literals** (2026-12-16, G21). Source: OASIS *OData Version 4.01 Part 2: URL
Conventions*, §5.1.1.14.1 (primitive literals) and the ABNF construction rules
(`odata-abnf-construction-rules.txt`, rules `dateValue`, `dateTimeOffsetValue`,
`timeOfDayValue`, `durationValue`, `year`, `fractionalSeconds`, `SIGN`), read 2026-12-16. In v4 a
date is unquoted `YYYY-MM-DD` (a year of at least four digits, maybe negative); a
`dateTimeOffset` is unquoted `YYYY-MM-DDThh:mm[:ss[.f…]]` (1 to 12 fractional digits) followed by
`Z` or `±hh:mm`; a `timeOfDay` is `hh:mm[:ss[.f…]]`; a duration is `duration'P…'`. The ABNF's
`SIGN` is `+`, `%2B` or `-`. The text does not spell out how two `dateTimeOffset` values compare;
their difference (`sub`, §5.1.1.2.2) is a duration, so BIcraft takes the comparison to be of the
instants, as M compares two `datetimezone` values. What folds:

| M value | Property (`$metadata`) | Written (v4) | Written (v2/v3) |
|---|---|---|---|
| `#date` | `Edm.Date` | `2024-03-01` | `datetime'2024-03-01T00:00:00'` |
| `#datetimezone` | `Edm.DateTimeOffset` | `2025-01-03T08:30:00.500+02:00` (its own offset, `Z` for 0; milliseconds only when not whole seconds; `+` sent as `%2B`) | `datetimeoffset'…'` |
| `#datetime` | `Edm.DateTime` (v2/v3 only) | not folded (v4 has no such type) | `datetime'2025-01-03T08:30:00'` |

Any other pair is not folded: a `#datetime` or a `#date` against an `Edm.DateTimeOffset`
property (M never finds a `datetime` or a `date` equal to a `datetimezone`; whether Desktop
converts one to the other before folding was not checked), a `#datetimezone` against
an `Edm.Date`, a property of a type `$metadata` does not give (no column) or that BIcraft does not
read. `Edm.TimeOfDay` and `Edm.Duration` comparisons are not folded yet. Only the OData connector
takes these literals (`Source::folds_datetime`); the evaluator builds none for the other
connectors, which keep such a filter local as before. No real service was tried: the
`dateTimeOffset` folding is tested against the fake warehouse of `crates/webdata/src/fake.rs`,
the date folding against its shop.

Server-driven paging: `@odata.nextLink` (v3 `odata.nextLink`; absolute, or relative to the page
read) is followed until the limit, the evaluation's row cap or 10 000 pages; a link to another
origin is refused.

### Errors

| Case | Error |
|---|---|
| 401, 403, 407 | `Error::Connector` (credentials): set the feed's credentials in Data source settings (`source.credentials`) |
| another status outside 200–299 | catchable `DataSource.Error` `OData.Feed: <url> answered <status> <reason>: <message>` (the OData error body's `error.message`, v3 `odata.error.message.value`) |
| not JSON, no `value` list, a value of the wrong type, `$metadata` not CSDL | `Error::Connector` |
| an entity set the service document does not name | catchable `DataSource.Error` |

The same client runs `Cds.Entities` (a Dataverse environment's Web API) and
`Dynamics365BusinessCentral.ApiContentsWithOptions` (Business Central's API): see
[dynamics.md](dynamics.md). A feed can then hold label columns read from another property's
instance annotation (`<field>_display`, from `<field>@OData.Community.Display.V1.FormattedValue`;
selecting one selects its property) and give its columns in name order.

## Not implemented

Windows authentication and OAuth sign-in (Basic, Web API key and a supplied bearer token are
read since 2026-11-20, [sharepoint.md](sharepoint.md)), the privacy firewall,
`Web.BrowserContents`, `Web.Headers`, the binary's metadata, `FunctionOverloads = false` (one
union function), bound functions and actions, function parameters of date-and-time, binary,
duration or structured types, the Navigator's singletons and functions, Atom `$links`, inline
expansions and navigation links, `$count`, delta links, a type of its own for collection
columns (they are `any`), OData batch requests (SharePoint: [sharepoint.md](sharepoint.md)).
See docs/gaps.md, G69.
