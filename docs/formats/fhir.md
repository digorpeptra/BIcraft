# FHIR connector (`crates/fhir`)

Status: implemented 2026-12-16 (G21). **It has not been tried against a real FHIR server or
compared with Power BI.** No FHIR server was available. The client is implemented from the sources
below, and the connector is tested only against the scripted HTTP server of
`crates/fhir/src/fake.rs`.

It runs `Fhir.Contents(url, searchQuery)`, the function of Power Query's *FHIR* connector, in
BIcraft's Power Query evaluator, over the RESTful API of HL7 FHIR R4, with JSON answers. It works
over HTTPS unless the caller turns encryption off. It is opt-in like the other connectors
([data-sources.md](data-sources.md), *Connectors*): it runs only for `allow_connectors: ["fhir"]`
(CLI `--allow-connector fhir`).

**Sources.** Microsoft Learn, *FHIR* (Power Query connector page, updated 2026-12-02, with its
*FHIR relationships* and *FHIR query folding* sections); HL7 FHIR R4's public specification
(hl7.org/fhir/R4): *RESTful API* (`http.html`), *Search* (`search.html`), *Bundle*
(`bundle.html`), *CapabilityStatement* (`capabilitystatement.html`), *JSON representation*
(`json.html`), *OperationOutcome* (`operationoutcome.html`). No code read.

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
  followed until there is none. A link must be on the server's base: the same scheme, host and
  port and a path at or under the base's; it is refused otherwise, and so is a link already
  followed. Entries of mode `include` or `outcome` are skipped; every other entry must hold a
  resource.
- Each resource is one row. Its top-level elements are the columns, in the order they first
  appear across the resources, an element a resource lacks null there, then `<referenceId>`
  (`<resourceType>/<id>`, null when either is missing). Columns are untyped (`any`): FHIR's
  StructureDefinitions are not read, so `birthDate` is text, not a date. Objects are records,
  arrays whose items are all objects nested tables (their keys as columns), other arrays lists,
  whole numbers that fit 64 bits whole numbers, other numbers doubles. The column order, types and
  `<referenceId>`'s place are BIcraft's own, not compared with Desktop.
- The rows are read once per call and kept; filters, sorts and groups run in BIcraft (nothing
  folds into the search yet), but for null tests, column selections and the row count, which run
  in the connector over the rows read. A preview reads every page.

## Sign-in

`source.credentials {kind: fhir, url, authentication?: organizational | anonymous, token?,
clear?}`: `organizational` (the default) keeps an organizational account's Microsoft Entra
access token for the server's base URL, in memory only; it is sent as `Authorization: Bearer` on
every request to that server and nowhere else (no redirect is followed, links stay on the base).
`anonymous` or `clear` forgets it. A server without a token is read anonymously. Other kinds
(Basic, a key, Windows) are refused by name: Learn lists only these two. HTTP 401 and 403 are
credential errors naming `source.credentials`; the token is masked in every message, including a
server's that repeats it. BIcraft does not sign in to Microsoft Entra for this connector itself:
the token is pasted.

## Bounds

One request: 64 MiB, 5 minutes, 15 s to connect. One search: 10,000 pages, 1,000,000 resources.
A Bundle: 64 links, one `next`. A table: 4,096 columns. Nesting: 64 levels. The CapabilityStatement:
1,000,000 types. A hostile answer (not JSON, not a Bundle, an OperationOutcome) is an error, never
a panic (`tests/fuzz_smoke.rs`, `fhir_answers`).

## Privacy and settings

Privacy levels key the server by its base URL (`kind: fhir`, as a web URL). Data source settings
list each server the model's queries call and each server a token is kept for, with its
credential (`token`, or not set), and edit or clear the token.

## In the app

Get data has a *FHIR* entry (2026-12-16): the server's base URL, an optional search query and an
organizational account's access token (pasted); Connect runs `source.credentials {kind: fhir,
url, token}` when a token is typed (the field is emptied, the token kept out of the command
history), then `source.navigate {kind: fhir, url, search_query?}`. A model column holds no record,
list or nested table: when a resource type's preview shows such values (`[Table]`, `[Record]`,
`[List]`, which `query.preview` shows only when the rows do not load as they are), the Navigator
names those columns under the preview, in a live region, and says to expand or remove them with
Transform data before loading. Load itself does not refuse the table: like every connector's, it
keeps the query and its columns, and the rows are read at refresh. Tested with egui_kittest
against the fake server (`crates/ui/src/tests/get_data_service_ui_tests.rs`).

## Not done

Query folding of filters into search parameters; element types from the StructureDefinitions;
Microsoft Entra sign-in in the app; reading only the pages a preview needs; a
cargo-fuzz target; FHIR versions other than R4 (not checked: the CapabilityStatement's
`fhirVersion` is not read); XML answers.
