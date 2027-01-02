# FHIR connector (`crates/fhir`)

Status: implemented 2026-12-16 (G21); typed columns, query folding and the row limit the same
day. It has not been compared with Power BI, nor tried with a sign-in on a real server. The client is implemented from the sources
below, and the connector is tested against the scripted HTTP server of
`crates/fhir/src/fake.rs`, and against a real HAPI FHIR 9.0.0 (R4) in a container (2027-01-01, `crates/fhir/tests/real_server.rs`,
`oracles/real-servers/fhir.sh`): 130 patients and as many observations read page by page, and 21 filters, twelve of them asked of the server, whose
answers are those of all the resources. That server holds no `StructureDefinition` of its own, so its columns have no type and nothing folds until somebody puts them there, as the test does.

It runs `Fhir.Contents(url, searchQuery)`, the function of Power Query's *FHIR* connector, in
BIcraft's Power Query evaluator, over the RESTful API of HL7 FHIR R4, with JSON answers. It works
over HTTPS unless the caller turns encryption off. It is opt-in like the other connectors
([data-sources.md](data-sources.md), *Connectors*): it runs only for `allow_connectors: ["fhir"]`
(CLI `--allow-connector fhir`).

**Sources.** Microsoft Learn, *FHIR* (Power Query connector page, updated 2026-12-02, with its
*FHIR relationships*, *FHIR query folding* and *FHIR query folding patterns* sections, read again
2026-12-16); HL7 FHIR R4's public specification (hl7.org/fhir/R4): *RESTful API* (`http.html`),
*Search* (`search.html`), *Bundle* (`bundle.html`), *CapabilityStatement*
(`capabilitystatement.html`), *StructureDefinition* (`structuredefinition.html`),
*ElementDefinition* (`elementdefinition.html`), *Data Types* (`datatypes.html`), *JSON
representation* (`json.html`), *OperationOutcome* (`operationoutcome.html`). No code read.

- Learn: `Fhir.Contents(url as text, optional searchQuery as nullable text)`; `url` is the FHIR
  server's base URL, `searchQuery` the *Query* field, a search such as
  `Patient?address-postalcode=98052`; its examples navigate with
  `Fhir.Contents(url, null){[Name = "Patient"]}[Data]`. Authentication: Anonymous (Desktop only)
  or Organizational account (Microsoft Entra ID, scope `user_impersonation`, the server's
  audience its base URL). Import only. Imported resources carry a `<referenceId>` column,
  `<resourceType>/<id>`, to relate them (*FHIR relationships*). Filters fold into search
  parameters (*FHIR query folding*: `[birthDate] < #date(1980, 1, 1)` → `birthdate=lt1980-01-01`;
  `Table.MatchesAnyRows` over `[category]` and `[coding]` → `category=vital-signs`). Learn does
  not describe the Navigator's columns or a table's columns.
- FHIR R4: `GET [base]/metadata` answers the CapabilityStatement, whose `rest[]` (mode `server`)
  lists each `resource[].type` with its `interaction[].code` (`search-type` for a type search);
  `GET [base]/[type]?[parameters]` answers a `searchset` Bundle: `entry[].resource`,
  `entry[].search.mode` (`match`, `include`, `outcome`), `link[]` with `relation` and `url`, the
  `next` link giving the following page; `_count` asks for a page size; errors are
  OperationOutcome resources (`issue[].diagnostics`, `details.text`, `code`); the JSON media type is
  `application/fhir+json`.

## The function

| Call | Returns |
|---|---|
| `Fhir.Contents(url)`, `Fhir.Contents(url, null)` | A navigation table of the resource types the server searches |
| `Fhir.Contents(url, "Patient?gender=female")` | A navigation table of `Patient` alone, its table that search |

The URL is an `http` or `https` URL with a host and an optional path (`https://h/r4`); no user
info, query string or fragment; plain HTTP is refused unless `BICRAFT_FHIR_ENCRYPT=0`. The search
query is relative to the URL: a resource type (an upper-case letter, then letters and digits), then
optionally `?` and the parameters, sent as written; a scheme, host, leading `/` or `\`, space,
control character or `#` is refused, and so is a query longer than 4 KiB. Null or empty means no
search.

## Navigation

The navigation table lists the resource types of the CapabilityStatement's `server` rests whose
interactions include `search-type` (or that list no interaction), in its order, without repeats,
each a table (`Kind = "Table"`, BIcraft's own; not compared with Desktop). With a search query, the
table lists the searched type alone and `/metadata` is not read. `source.navigate {kind: fhir, url,
search_query?}` writes each item's M as

```m
let
    Source = Fhir.Contents("https://h/r4", null),
    Patient = Source{[Name="Patient"]}[Data]
in
    Patient
```

## A resource type's table

- The search is `GET [base]/<Type>?<parameters>`, with `_count=1000` appended when the parameters
  set no `_count` (BIcraft's page size; the server may give fewer). Each Bundle's `next` link is
  followed until there is none, or until a query with a row limit has its rows (below). A link must be on the server's base: the same scheme, host and
  port and a path at or under the base's; it is refused otherwise, and so is a link already
  followed. Entries of mode `include` are skipped, and of an `outcome` the issues of severity `warning`,
  `error` or `fatal` are told at a load and in a preview (ten at most; 2027-01-02, G1521); every other
  entry must hold a resource.
- Each resource is one row, then `<referenceId>` (`<resourceType>/<id>`, null when either is
  missing). The columns come from the type's StructureDefinition when the server serves it
  (*Typed columns*, below); otherwise they are the resources' top-level elements, in the order
  they first appear across the resources read, an element a resource lacks null there, all
  untyped (`any`). Objects are records, arrays whose items are all objects nested tables (their
  keys as columns), other arrays lists, whole numbers that fit 64 bits whole numbers, other
  numbers doubles. The column order, types and `<referenceId>`'s place are BIcraft's own, not
  compared with Desktop.
- A table read whole is read once per call and kept. Sorts, groups and joins run in BIcraft;
  filters, column selections and the row count run in the connector over the rows read, after
  the filters that fold were sent to the server (*Query folding*).
- **Row limit.** A query with a row limit (a preview, which evaluates `Table.FirstN(query, n)`)
  reads pages only until the rows it keeps reach the limit, then stops following `next` links.
  When it filters nothing it asks pages of that size (`_count=n`, at most BIcraft's page size,
  unless the search query sets `_count`). Without a StructureDefinition, the columns of such a
  read are the elements of the resources it read, so a preview may show fewer columns than the
  loaded table. A limit of 0 (a read of the columns alone) reads nothing when the
  StructureDefinition gives the columns, and every page otherwise.

## Typed columns

Before reading a type, BIcraft asks `GET [base]/StructureDefinition/<Type>` (FHIR R4 gives each
base resource's definition the id of its type) once per call. When the answer is a
StructureDefinition of kind `resource` for that type with a `snapshot`, the table's columns are,
in order: `resourceType` (text), each top-level element of the snapshot (`<Type>.<name>`, `max`
not `0`), a choice element `name[x]` as one column per type named as JSON names it
(`deceasedBoolean`, `deceasedDateTime`, `json.html`), then `<referenceId>`. Its columns are known
without reading a row. A top-level key of a resource that the definition does not list (a
primitive's extension `_birthDate`, an element of another FHIR version) is not a column.

An element of at most one value (`max` `1`) with one type is typed from FHIR's primitive types
(`datatypes.html`); everything else is untyped (`any`) and read as above:

| Element type | Column | Value |
|---|---|---|
| `date` | date | `YYYY-MM-DD`; a partial date (`1979`, `1979-05`) stays text |
| `dateTime`, `instant` | date-time with offset | `YYYY-MM-DDThh:mm:ss[.fff](Z\|±hh:mm)`; a partial value, or one without a time or offset, stays text |
| `boolean` | logical | |
| `integer`, `positiveInt`, `unsignedInt` | whole number | |
| `decimal` | decimal | |
| `code`, `string`, `id`, `uri`, `url`, `canonical`, `markdown`, `oid`, `uuid` | text | |

A value that stays text keeps the column's type: as in M, comparing it with a date by `<` is an
error. Any failure to read the definition (no such resource, an error, another shape) leaves the
table untyped; the search itself reports a sign-in or network failure. Learn's folding example
compares `[birthDate]` with `#date(1980, 1, 1)`, so a date column, but says nothing of the column
types or of choice elements: these are BIcraft's own, not compared with Desktop.

## Query folding

Learn's *FHIR query folding* gives two patterns and their search:

```m
// birthdate=lt1980-01-01
Table.SelectRows(Patients, each [birthDate] < #date(1980, 1, 1))
// category=vital-signs
Table.SelectRows(Observations, each Table.MatchesAnyRows([category],
    each Table.MatchesAnyRows([coding], each [code] = "vital-signs")))
```

and says that filters fold only when they match supported patterns and the search parameters
FHIR defines, whose names can differ from the element names; that filters should come before
expanding columns; and that other expressions are not guaranteed to fold. It says nothing of
sorts, `Table.FirstN`, column selections or null tests.

BIcraft folds a `Table.SelectRows` on a typed column into a search parameter the server's
CapabilityStatement declares for the type (`rest[].resource[].searchParam[]`, read once per call
when a filter could fold), named as the element in lower case (`birthDate` → `birthdate`), of the
matching type, and defined by FHIR itself (no `definition`, or one under
`http://hl7.org/fhir/SearchParameter/`). A parameter the server does not declare is never sent.

| M filter | Element | Parameter sent (`search.html`) |
|---|---|---|
| `[e] = d`, `<`, `<=`, `>`, `>=` a date | `date` | `e=eqYYYY-MM-DD`, `lt`, `le`, `gt`, `ge` |
| `[e] = "t"`, `List.Contains({…}, [e])` | `code` | token: `e=t`, the codes joined by `,` |
| `[e] = "t"`, `List.Contains({…}, [e])` | `string` | string: `e=t`, joined by `,` |
| `[e] = true` or `false` | `boolean` | token: `e=true`, `e=false` |
| `[e] = n`, `<`, `<=`, `>`, `>=` a whole number | `integer`, `decimal` | number: `e=eqn`, `lt`… |
| `a and b` | | each part that folds |

Values escape `\`, `,`, `|` and `$` with `\` (*Escaping Search Parameters*), then are
percent-encoded. Each such search answers at least the resources the filter keeps (a string
search matches the texts that start with the value in any case, a token may match in any case, a
partial date overlaps a range), so every filter is applied again to the rows read: the table is
the same whether a filter folds or not. `<>` (a search skips resources without the element, M
keeps them), `or`, null tests, filters on untyped columns and Learn's nested
`Table.MatchesAnyRows` pattern do not fold; they run over the rows read. No sort folds into
`_sort` (Learn does not say one does) and no column selection into `_elements`.

## Sign-in

`source.credentials {kind: fhir, url, authentication?: organizational | anonymous, token?,
clear?}`: `organizational` (the default) keeps an organizational account's Microsoft Entra
access token for the server's base URL, in memory only; it is sent as `Authorization: Bearer` on
every request to that server and nowhere else (no redirect is followed, links stay on the base).
`anonymous` or `clear` forgets it. A server without a token is read anonymously. Other kinds
(Basic, a key, Windows) are refused by name: Learn lists only these two. HTTP 401 and 403 are
credential errors naming `source.credentials`; the token is masked in every message, including a
server's that repeats it.

**Microsoft Entra sign-in (2026-12-16).** `source.sign_in {kind: fhir, url}` signs an
organizational account in for the server, keyed by its base URL. Sources: Microsoft Learn, *FHIR*
(Power Query connector page, updated 2026-12-02), *Authentication*: the server's expected
audience is its base URL, and the client asks for the delegated scope `user_impersonation`.
BIcraft therefore asks Microsoft Entra ID for the scope `<base URL>/user_impersonation` (Entra
reads the audience from everything before the last `/`); `scope` replaces it. The browser or device
flow, the application id, tenant and authority are those of every sign-in
([sign-in.md](../dev/sign-in.md)). The connector uses a token typed with `source.credentials` first,
else the sign-in's access token for the server it is reading, renewed when due; a sign-in to one
server is never sent to another (the connector asks by the server's base URL). The sign-in
replaces a token typed for the server, and Data source settings list it, sign it in again and sign
it out. Tested against the local OAuth provider of `bicraft-auth` and the fake server
(`crates/engine/tests/model/signin_tests.rs`); never against a real Entra tenant or FHIR server.

## Bounds

One request: 64 MiB, 5 minutes, 15 s to connect. A StructureDefinition: 4,096 columns. A
CapabilityStatement: 4,096 search parameters a type. One search: 10,000 pages, 1,000,000 resources.
A Bundle: 64 links, one `next`. A table: 4,096 columns. Nesting: 64 levels. The CapabilityStatement:
1,000,000 types. A hostile answer (not JSON, not a Bundle, an OperationOutcome) is an error, never
a panic (`tests/fuzz_smoke.rs`, `fhir_answers`, which also mutates StructureDefinitions and search
parameters).

## Privacy and settings

Privacy levels key the server by its base URL (`kind: fhir`, as a web URL). Data source settings
list each server the model's queries call and each server a token is kept for, with its
credential (`token`, or not set), and edit or clear the token.

## In the app

Get data has a *FHIR* entry (2026-12-16): the server's base URL, an optional search query and an
organizational account's access token (pasted); Connect runs `source.credentials {kind: fhir,
url, token}` when a token is typed (the field is emptied, the token kept out of the command
history), then `source.navigate {kind: fhir, url, search_query?}`. Under the token, *Sign in
with Microsoft Entra ID* (the flow, application ID, tenant, authority and Stay signed in) runs
`source.sign_in {kind: fhir, url}` for the URL typed, opens the sign-in page in the browser (or
shows the device code), and follows the sign-in through `source.settings` until the account
shows; Connect with no token typed then reads with the sign-in. A model column holds no record,
list or nested table: when a resource type's preview shows such values (`[Table]`, `[Record]`,
`[List]`, which `query.preview` shows only when the rows do not load as they are), the Navigator
names those columns under the preview, in a live region, and says to expand or remove them with
Transform data before loading. Load itself does not refuse the table: like every connector's, it
keeps the query and its columns, and the rows are read at refresh. Tested with egui_kittest
against the fake server (`crates/ui/src/tests/get_data_service_ui_tests.rs`).

## Not done

Learn's nested pattern (`Table.MatchesAnyRows` over `[category]` and `[coding]` →
`category=vital-signs`): BIcraft's evaluator has no predicate over a nested table's rows, so it
runs over the rows read; element types when the server does not serve the StructureDefinition
(FHIR R4's published definitions are not bundled); primitive extensions (`_element`) and
undefined elements as columns of a typed table; folding by the SearchParameter's expression
rather than its name, `:missing` for null tests, `_sort`, `_elements`; a sign-in against
a real tenant; a cargo-fuzz target; FHIR versions other than R4 (not checked: the
CapabilityStatement's `fhirVersion` is not read); XML answers. Folding, typed columns and the
row limit were tested only against the fake server (`crates/fhir/tests/fake_fhir.rs`), whose
StructureDefinition and search parameters are written for the tests, not a server's.
