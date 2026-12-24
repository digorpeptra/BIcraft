# Other files `file.open` reads and writes (M11.36), and `file.redact` (M11.37)

Sources: Microsoft Learn ("Create Power BI data source files (.pbids)", "Power Query template",
"Dataflow definition" of the Fabric REST API item definitions, "The metadata file (model.json)
for the Common Data Model", "Data sources in Power BI Desktop", *Use PBIDS files to get data*, the
Azure Data Catalog "Data source reference specification", "Power Query M language specification": *Lexical structure* and
*Sections*); the public VertiPaq Analyzer project (sql-bi/VertiPaq-Analyzer, MIT) for the
`DaxModel.json` serialization BIcraft already writes (`crates/engine/src/vpax.rs`,
[vertipaq-stats.md](vertipaq-stats.md)); a blog description of the `.pqt` ZIP (RADACAD, "Power
Query Template: One Giant Leap") for the part name `MashupDocument.pq`. The fixtures are written
by hand (`crates/engine/tests/fixtures/import-sources/SOURCE.txt`). The idea of these readers
and of redaction comes from DashCraft (MIT OR Apache-2.0, commit 0958fd82); the code is ours.

Each file opens as a **new, unsaved model** (as `model.new` makes one; `file.save_as` saves it),
so `objects.import` takes it as a source too. `crates/engine/src/readers.rs` (`pbids.rs`, `cdm.rs`).

**Nothing is dropped in silence.** Beside `notes`, the result has `unread: [{place, count}]`
(`unread.rs`): every field or part of the file that holds something and that the reader does not
use, by its place (`connections[0].options.commandTimeout`, `entities[].schemas`, `part
Other.json`), one of the notes naming the first of them; and `about`, what the file says of itself
that a model has no place for (its producer, its dates, the kinds of its connections).

The app says the same: the status bar gives the number of notes, and the **Import notes** dialog
lists them with the places left out, in the window's language. It opens by itself once the file is
read (after Get data for a `.pbids`) and again from the status bar or File › Info
(`crates/ui/src/import_notes.rs`, from the snapshot's `import`, [view-snapshot.md](../view-snapshot.md)).
`objects.import` answers with the same of its source (`source_read`), which the dialog lists too.

A folder opens as the `model.json` or `queryMetadata.json` it holds, when it holds no Power BI
project.

## `.vpax` (VertiPaq Analyzer)

A ZIP (OPC) with `DaxModel.json` and, optionally, `Model.bim` (TMSL). The model comes from
`Model.bim` when present, else from `DaxModel.json`: `Tables.$values[]` (`TableName`, `IsHidden`,
`Description`, `TableExpression` for calculated tables), their `Columns` (`ColumnName`,
`DataType` in TOM names, `ColumnType` — `RowNumber` columns are left out —, `ColumnExpression`,
`SourceColumn`, `FormatString`, `DisplayFolder`, `SortByColumnName`) and `Measures`
(`MeasureName`, `MeasureExpression`, …), and `Relationships` whose `FromColumn` / `ToColumn`
are Json.NET references (`{"$ref": id}`) to the column objects (`$id`). Also read: a table's
`IsPrivate`, `IsDateTable` and `UserHierarchies` (levels by reference), a column's `IsKey`,
`IsUnique`, `IsNullable`, `IsAvailableInMDX`, `EncodingHint`, a measure's
`FormatStringExpression`, a relationship's `RelyOnReferentialIntegrity`, `JoinOnDateBehavior`,
`SecurityFilteringBehavior`. Names and notes are read
as plain strings or as objects holding `Name` / `Note` / `Expression`. Arrays are read wrapped
(`{"$id", "$values": […]}`) or plain. Without `Model.bim`, tables have no partition (no query).
A VPAX holds no data. The storage statistics are returned by `file.open` as `statistics`:
per table `rows` (`RowsCount`), `columns_size` (sum of the columns' `TotalSize`),
`user_hierarchies_size`, `total_size`, `referential_integrity_violations`, per column
`cardinality`, `data_size`, `dictionary_size`, `hierarchies_size`, `total_size`, `encoding`;
per relationship `from` and `to` (`Table[Column]`, resolved through the `$ref`s), `used_size_from`,
`used_size_to`, `missing_keys`, `invalid_rows`. While the model read from the file is not saved
(the session has no file), `model.storage_stats` returns the same figures in its own shape, with
`source: "vpax"` (no partitions, segments or refresh; `segments: true` is refused), so Analyze ›
Storage statistics shows them; `file.open` of another file or `model.new` drops them.

## `.pbids` (Power BI data source file)

JSON: `{"version": "0.1", "connections": [{"details": {"protocol", "address": {…},
"authentication", "query"}, "options", "mode"}]}`. The published examples hold a comma after an
object's last field: they are read all the same. Each connection becomes one import (or, with
`"mode": "DirectQuery"`, DirectQuery) table named after the file, with the query Desktop's Get
data starts from:

| `protocol` | `address` | Query |
|---|---|---|
| `tds` | `server`, `database?` (+ `details.query`) | `Sql.Database(server, database[, [Query = …]])`, `Sql.Databases(server)` |
| `analysis-services` | `server`, `database?` | `AnalysisServices.Database(…)` / `.Databases(server)` |
| `folder` | `path` | `Folder.Files(path)` |
| `file` | `path` | by extension: `Csv.Document` + `Table.PromoteHeaders` (csv, txt, tsv), `Excel.Workbook`, `Json.Document`, `Xml.Tables`, `Parquet.Document`, else `File.Contents` |
| `odata` | `url` | `OData.Feed(url)` |
| `http` | `url` | `Web.Contents(url)` |
| `sharepoint-list` | `url` | `SharePoint.Tables(url, [ApiVersion = 15])` |
| `powerbi-dataflows` | `workspace`, `dataflow?`, `entity?` | `PowerBI.Dataflows(null)` and one step per id given |
| `mysql`, `postgresql`, `db2`, `sybase` | `server`, `database` | `MySQL.Database(server, database)`… |
| `oracle`, `teradata`, `sap-hana-sql` | `server` | `Oracle.Database(server)`, `Teradata.Database`, `SapHana.Database` |
| `sap-bw-olap` | `server`, `systemNumber`, `clientId` | `SapBusinessWarehouse.Cubes(…)` |
| `salesforce-com` | `loginServer?` | `Salesforce.Data(loginServer)` |
| `document-db` | `url`, `database?`, `collection?` | `DocumentDB.Contents(…)` |
| `webhdfs` | `url` | `Hdfs.Files(url)` |
| `azure-blobs`, `azure-tables` | `account`, `domain?`, `container?` | `AzureStorage.Blobs("https://account.domain")`, `.Tables` |

A `schema` and `object` beside a database's address add the step to that table. Other protocols
(`ftp`, `hive`, `odbc`, `reporting-services`…) are refused with the list. No `mode` means Desktop asks for
one: Import is taken, and a note says so; Desktop refuses a file with more than one connection, which
a note says too. The table has no columns
until its query runs (load them with `table.import`, or through the Navigator below).

**Navigator.** Desktop opens a data source file into the Navigator of its source. BIcraft does
the same through `source.navigate {path: "….pbids", connection?}` (`kind: "pbids"` is the default
for the extension; `connection` 1-based, default 1). Each connection maps to Get data's own
Navigator parameters: `tds` with a database to `{kind: "sqlserver", server, database, query?}`,
`folder` to `{kind: "folder", path}`, `file` to `csv` (csv, txt, tsv), `excel` (xlsx, xlsm) or
`json` by extension, `odata` to `{kind: "odata", url}`, `http` to `{kind: "web", url}`,
`sharepoint-list` to `{kind: "sharepoint_list", url}`, `mysql`, `postgresql`, `db2`, `oracle`,
`sap-hana-sql` and `webhdfs` to their connectors' kinds. A local file or folder is listed at once
(a relative path is read from the `.pbids` file's folder; in server mode it must stay under the
root); a database or a URL is not contacted: the answer gives its parameters (`navigate`) for
the caller to run once credentials are set. `analysis-services`, a `tds` server without a
database and other file types have no Navigator and are refused with the reason. `file.open`
lists the same mapping per connection in its `connections`. In the app, opening a `.pbids` file
opens Get data on its first connection: the Navigator of a local source, or the database or
address filled in for Connect.

**Writing.** `source.export_pbids {path, query?, mode?, overwrite?}` writes the source of one query of
the model: the arguments of its source function (literals, steps, text parameters and their
concatenations) under the protocol of the table above (`Sql.Database`, `AnalysisServices.*`,
`Folder.*`, `File.Contents`, `OData.Feed`, `Web.Contents`, `SharePoint.Tables`, `Hdfs.Files` and the
databases). A computed argument, several sources without `query`, or a source without a protocol is
refused. The file holds no credential, as the format has no place for one.

## `.pq`, `.m` and `.pqt` (Power Query)

M text is either a **section document** (`section Name; [attributes] shared Member = expr; …`,
the M specification's *Sections*; an attribute record may come before `section`, as in a Dataflow's
`mashup.pq`), split into members by a token scan that counts brackets,
braces and parentheses (`bicraft_data::m::scan::section_members`), or **one expression**,
named after the file. A `.pqt` is a ZIP whose `MashupDocument.pq` (else any `.pq`, else any
`.m` part) holds the section document; a JSON part holding `queriesMetadata` (at any depth up to
4) says which queries load (`loadEnabled`, true when it is not said), are hidden or belong to a group,
with `documentLocale` / `culture`; `Metadata.json` gives the template's name and description. A
member's `Description` attribute becomes the query's. Loaded queries
become import tables (no columns until they run: `table.import` with `replace: true` loads them), the others shared expressions. Without
metadata, every query loads except functions (`(x) => …`, `each …`) and parameters
(`meta [IsParameterQuery = true …]`). Connections and credentials are not in a template (Learn).

**Writing.** `query.export_template {path, name?, description?, overwrite?}` writes a `.pqt`:
`MashupDocument.pq` (one member per query, a table's first M partition or a shared expression, with
its `Description`), `MashupMetadata.json` (`queriesMetadata`, `queryGroups`, `documentLocale`,
`fastCombine`, in the documented shape of a Dataflow's `queryMetadata.json`), `Metadata.json` (name,
description, version) and `[Content_Types].xml`. Learn describes what a template holds, not its parts;
the part names come from public posts, and no template Power Query wrote was compared: whether
Power Query takes the file is unverified, which the result says. What is written is read back before
it is saved.

## Dataflow Gen2 and the CDM `model.json`

A Dataflow Gen2 definition has the parts `mashup.pq` (the section document) and
`queryMetadata.json` (`name`, `documentLocale`, `queriesMetadata: {Query: {queryId,
queryName, loadEnabled}}`, …). Opening either file reads the other beside it; the model is named
after `name`. The query groups (`queryGroups`, nested by `parentId`), hidden queries and `fastCombine`
become the model's; the connections' kinds are named, never their ids; `computeEngineSettings`,
`allowNativeQueries: false`, `gatewayObjectId` and the like are listed as not used. A query that stands
for a mapping data flow (`.mdf`) is kept, and a note says it does not run.

A CDM `model.json` (`name`, `culture`, `entities`, `relationships`, and for a Power BI dataflow
`pbi:mashup: {document, queriesMetadata}`): each `LocalEntity` becomes a table with its
`attributes` as columns (`dataType`: string, int64, double, decimal, dateTime, dateTimeOffset,
date, time, boolean, guid, json; others as text), its query the mashup member of the same name, else
every one of its `partitions`, one CSV after the other: `Csv.Document(Web.Contents(location),
[Delimiter, Columns = {the attributes}, Encoding, QuoteStyle])` with each partition's own
`fileFormatSettings` (`columnHeaders` skips the first row), then the attributes' types in the model's
`culture`. An entity without a location is an empty table with its columns. Descriptions, `isHidden` and
`annotations` of the model, the entities and the attributes are kept; `application`, `version` and
`modifiedTime` are in `about`. A `ReferenceEntity` is left out, and a note names the entity and the
`model.json` it refers to. The other mashup queries follow their `loadEnabled`.
`SingleKeyRelationship`s (`fromAttribute` → `toAttribute`, entity and attribute names) become
relationships when both columns exist.

### The CDM manifest (`*.manifest.cdm.json`)

Sources: Learn, "The Common Data Model Manifest object", "Introducing Common Data Model metadata
manifest" and the object model's `CdmDataFormat`. A manifest (`manifestName`, `entities` with
`entityName`) is turned into the shape of a `model.json` and read as one
(`crates/engine/src/cdm_manifest.rs`); a folder opens as its `default.manifest.cdm.json` when it has no
`model.json`.

- `entityPath` (or `entitySchema`) names a schema document and the entity in it
  (`local:/Person/Person.cdm.json/Person`): its `hasAttributes` are the columns, by `dataFormat`, else
  `dataType`; a group's `members` stand in its place.
- `dataPartitions`: `location` under the manifest's folder (`File.Contents`) or a URL; the traits
  `is.partition.format.CSV` (`columnHeaders`, `delimiter`, `quoteStyle`, `encoding`) and
  `is.partition.format.parquet` (`Parquet.Document`).
- `relationships`: `fromEntity` and `toEntity` are the entities' paths; an entity whose path is another
  manifest's is left out and named.
- Listed as not used: `dataPartitionPatterns`, incremental partitions, `subManifests`, other traits,
  `extendsEntity`, a location in another storage (`adls:/…`).

Schema documents are read from the manifest's own folder only (no `..`, no other storage, links
followed first), 64 MiB in all; one that is not read is said, and its table has no columns.

## Hostile input

Text files are read up to 64 MiB, ZIPs up to 512 MiB with BIcraft's decompression caps (512 MiB
a part, 1 GiB in all: a ZIP bomb is refused part by part, a forged size is refused before any
allocation). JSON nesting is capped at 128 levels by the parser, M nesting by
`bicraft_data::Limits::max_depth`; at most 10 000 connections, queries, entities, tables,
columns or relationships are read. No reader parses XML, so DTDs, external entities and entity
expansion in a `[Content_Types].xml` are never resolved. Fuzz smoke:
`crates/engine/tests/fuzz_smoke.rs` (`import_readers`).

## `file.redact`

`file.redact {path, out, data?, overwrite?, dry_run?}` copies a PBIX, PBIT, PBIP project or
model.bim without its secrets (`crates/engine/src/redact.rs`).

**What is a secret.** By its place:

- in a query (`redact_m.rs`): the arguments of data source functions (any call outside the M standard
  library's namespaces), also through a step, a parameter (its allowed and default values too) or a
  `&` concatenation; the text in a credential field (`Password`, `Pwd`, `ApiKey`, `Key`, `Token`,
  `Authorization`, `User`…), at any depth of its expression, and in a step or parameter named as one;
  the names an item access navigates to (`Source{[Name = "db"]}`, `{[Schema = "dbo", Item =
  "Orders"]}`): a database by the record's `Kind`, the `Database` or `Catalog` field or a `Name` alone;
  the same in the query's comments, which often keep an older version;
- in the model, the `Connections` part and a report's `byConnection`: `connectionString`, `server`,
  `database`, `url`, `path`, `account`, `domain`, `username`, `password`, `credential` (how it signs in is
  kept), role members;
- anywhere, a property, annotation or setting whose name is a credential's (`apiKey`, `accessToken`,
  `clientSecret`, `dbPassword`…): the settings of custom visuals and their copies in bookmarks too. A
  setting bound to a field, or that holds no text, is kept.

By what it looks like (`redact_find.rs`), in every string of the model, the report and the package's
text parts, and in JSON kept inside a string: URLs and absolute paths (`C:\…`, `\\server\…`, `/a/b`),
also inside a sentence; connection strings; e-mail addresses and sign-in names; `password=…`,
`"token": "…"` pairs; JSON web tokens, private keys and the shapes of well-known services' keys.

**Placeholders**, numbered in the order found, the same value always the same one:
`server_N.redacted.invalid`, `database_N`, `C:\redacted\path_N.ext` (the extension kept),
`https://redacted.invalid/url_N`, `connection_N`, `credential_N`, `account_N@redacted.invalid`,
`schema_N`, `item_N`, `text_N`. A value is replaced wherever it is met, except one that is shorter than 4
characters, that names a schema or an item, that is a piece of a server's name, or that the name of
a table, column, measure, query or role holds too: it is replaced at its places only (a table named
like its database keeps its name), and is not searched for in the output.

**Every other byte is kept.** JSON parts are patched string by string (`redact_patch.rs`): spacing,
escapes, order and numbers stay. A TMDL file is patched line by line, its expressions in place. A part
or file without a secret is copied as it is. Exceptions: `SecurityBindings` is left out (it seals the
parts of the last save), a `DataModel` that holds a secret is written again with its stored rows (a table
whose query was redacted is not run again), and a model text whose patched form does not read as the
redacted model is written whole by BIcraft's writer, which a note says. A project's `.pbi` folder
holds only `cache.abf`, rebuilt (when that fails the copy has no cache and a note says why): its other
files are the machine's. The code of custom visuals is copied as it is. A project copy may have another
name: the `.pbip`, `definition.pbir` and `.platform` files follow.

**`DataMashup`** ([pbix-package.md](pbix-package.md#mashup-datamashup-and-unappliedchanges)): its
section documents are read as queries, its permissions, metadata and other text parts as text; its
permission bindings are kept, so Desktop may not trust the copy's permissions (untested). One that does
not read fails the command.

**With `data`**, the stored text values of import and calculated tables become `value_N`, and so do the
texts of the queries' literal data (Enter data's compressed JSON rows, inflated and written again;
`#table` rows), the text literals inside braces of calculated tables' DAX (`DATATABLE` rows, `{…}`
tables), every text literal of measures and calculated columns (but the format argument of `FORMAT`,
which shapes the result; a comparison with a stored value still matches, while a literal the measure
only shows, or compares with a name rather than data, changes too) and the report's literals of them.
Numbers, dates, times and logicals are kept, also where they are stored or written as text (Enter
data keeps every cell as text and types it in a later step): replacing them would change the column
types and the model's results.

**The check.** The copy is opened again; it must hold the redacted model's objects and a report that
differs from the source's by strings only. Every byte is searched (each package part, the decompressed
`DataModel` and `cache.abf`, each part of the `DataMashup` with its ZIPs opened, UTF-8, UTF-16LE and as
JSON spells it), and the queries again for a value at a secret's place. A survivor deletes the copy. In
a custom visual's code only credentials are searched for.

**`dry_run`** writes nothing and needs no `out`: the answer is the run's own, `placeholders: [{kind,
placeholder, count, places}]`, each with up to 20 places (`model: query Orders`, `Report/Layout:
sections.[Page 1].visualContainers.[0].config`). No answer holds an original value.
In the app, File › Export › Redact a copy has **Show what would be replaced**, which lists them by
kind; the copy, once written, comes with the same list. A property whose name holds a replaced value
shows the placeholder in the place.

**Native SQL** (`redact_sql.rs`): in the text of `Value.NativeQuery` and of a source's `Query` option,
whole, in pieces or through a step, the names after `FROM`, `JOIN`, `INTO`, `UPDATE` and `EXEC` (up to
`server.database.schema.table`, bare or quoted) are replaced as navigated names are, and where they
qualify a column; the text's own `WITH` queries, functions, temporary tables and the system's schemas
are kept. No dialect is parsed.

Not collected: the text literals of a native SQL text, and secrets that nothing marks as such (a password alone
in a text box). Not tried on a file that Desktop saved.
