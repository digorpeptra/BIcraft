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
(`crates/ui/src/import_notes.rs`, from the snapshot's `import`, [interface.md](../dev/interface.md#names-and-lists-for-the-forms-and-the-panes)).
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
  manifest's is left out and named, unless it is one of its sub-manifests.
- `dataPartitionPatterns` (2026-12-31): the files under `rootLocation` whose path `globPattern` or `regularExpression` matches whole, in the
  order of their paths, schema documents aside, 10,000 at most. They are those there when the manifest is opened, and a note says so and how
  many; a pattern without a file is told.
- `incrementalPartitions` and their patterns: files of the trait `is.partition.incremental` whose `type` is `Insert` are rows of the table.
  Those that update or delete rows are not applied, and a note says how many.
- `subManifests`: their entities and relationships, their paths read from their own folder, 16 levels and 256 manifests at most. An entity whose
  name is taken has its manifest's beside it (`Sales (People)`). One that is not read is told.
- Listed as not used: other traits, `extendsEntity`, a location in another storage (`adls:/…`).

Documents and files are read from the manifest's own folder only (no path out of it, no other storage, links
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

`file.redact {path, out, data?, texts?, pictures?, overwrite?, dry_run?}` writes a copy of a PBIX, PBIT, PBIP project or model.bim for a
bug report (`crates/engine/src/redact.rs`). It does not look for secrets and keep the rest: a search knows the
forms it was taught. **It keeps what is known to be harmless; the rest is taken out, or listed with its place.**

**Taken out, whatever it says** (`redact_strip.rs`; `left_out: [{code, count, what}]` in the answer):

- `queries`: the text of every Power Query query. A table's becomes `#table(type table [columns and types], {})`; a
  shared one `null`; a parameter `null` with its type. The stored rows stay. A table whose rows are nowhere but in its query
  (Enter data in a PBIT, a model.bim, a project without a cache) keeps those rows, computed, up to 200,000 cells (and, when its query needs others of the file, for 200 tables at most). The
  query of a refresh policy, `mAttributes` and the older `query` partitions (`SELECT 1`) go the same way;
- `comments` of DAX, in the model, the report's own measures and the DAX query files;
- `descriptions`, in the model and the report;
- `annotations` and extended properties, but those Power BI writes (`PBI_QueryOrder`, `PBI_FormatHint`, …) when they say
  what it writes;
- `source_settings`: every text of the model's data sources but their names, and the words that say how one signs in;
- `synonyms`: the linguistic metadata of the cultures; `tags`: lineage tags that are neither a GUID nor a name;
- `parts`: `SecurityBindings`, `UnappliedChanges`, and in a project the script tabs and the files that are none of its own
  (a `.bak`, a hidden folder, the model in its other form), named in `removed_parts`.

The **`DataMashup`** part ([pbix-package.md](pbix-package.md#mashup-datamashup-and-unappliedchanges)) is written anew: the
queries that the copy's model has, no permission, no metadata, its permission bindings (sealed for the machine that wrote them) zeroed. One that does not read fails the command.
The model's own text (TMDL, TMSL) is written again whole, so nothing that the model does not carry is copied.

**Replaced where it is found**, in what stays (`redact_find.rs`, `redact_wide.rs`, `redact_m.rs`): the values that read as
a secret by their place or by what they look like (URLs, paths, connection strings, e-mail addresses, `password=…`, the shapes
of well-known keys, properties named as a credential's, role members), those of the queries too, become placeholders,
the same value always the same one: `server_N.redacted.invalid`, `database_N`, `C:\redacted\path_N.ext`,
`https://redacted.invalid/url_N`, `connection_N`, `credential_N`, `account_N@redacted.invalid`, `text_N`. This makes the lists
below shorter; nothing rests on it. A value shorter than 4 characters, or that a name of the model holds too, is replaced at its places only.
In the report's files every other byte is kept (`redact_patch.rs`).

**A project's rows** (`redact_rows.rs`) are the newest known of each table: those of BIcraft's last refresh
(`.pbi/bicraft-data.bin`) when they are newer than `cache.abf`, else the cache's. A table whose query changed since
that refresh is written without rows, and so named: the cache's are older and may hold rows deleted since. When a
calculated table or column cannot be computed over the newest rows, the copy has no data at all. What the metadata database of
a `DataModel` keeps of deleted rows is zeroed, a table whose dictionary holds texts of no row is written again, and the folder of the
machine that saved the file, which the backup's log says before the name of each stored file ([abf.md](abf.md)), gives way to another of
the same length (`C:\redacted\xxx…`).

**With `data`**, the stored text values of import and calculated tables become `value_N`, and so do the rows kept in a query,
the text literals of measures, calculated columns, calculated tables' rows, roles' filters and calculation groups (but the format argument
of `FORMAT`), and the report's literals of them. Numbers, dates, times, logicals and binary values are kept, and so are names, titles
and pictures; numbers and dates also where they are stored as text.

**With `texts` and `pictures`** (`redact_plain.rs`), what the report shows gives way: a text of a text box, a title, a
button or a tooltip becomes "text text …" of its length, and a picture a plain grey one of its size, as a file, in a theme or
in a text (`data:` addresses). They are counted in `left_out` under `texts` and `pictures`, and no longer in the lists below. Names stay, those
of fonts too, and the values that a filter, a condition or a bookmark compares with: figures depend on them, and the lists still name them.

**The check.** The copy is opened again; it must hold the redacted model's objects and a report that
differs from the source's by strings only. Every byte is searched for the values replaced (each package part, the decompressed
`DataModel` and `cache.abf`, each part of the `DataMashup`, UTF-8, UTF-16LE and as JSON spells it, the texts of the stored columns,
decoded), and the file is collected again from nothing. A survivor deletes the copy.

**What the answer tells** (`redact_audit.rs`). The finished copy is read once more, and everything it says that is not known to be
harmless (`redact_known.rs`) is listed. Harmless is: the words of the published schemas, of the visuals' catalog and of the model's
format; the names of the file's own objects; colours, number and date formats, GUIDs under a name that says so; numbers of four digits at
most; texts of two characters or without a letter or digit. `verified` is always `false`: nothing proves that a copy holds no
secret. `check: {summary, bytes_searched, kept, kept_count, unchecked, unchecked_count}`, each item `{code, place, what}`; `summary`
is the kinds of `unchecked` with their number, `{code, count, what}`, and both are in one order, what is most likely to tell something first (rows, formulas, texts of the report, pictures):

- `kept`, on purpose: `names` (by table, and for the pages, the visuals, the files…) and `words`;
- `unchecked`, kept and checked by nobody: `rows` or, with `data`, `numbers`, by table; `formula_text` (a text, a number of
  more than four digits or an unknown word in DAX), `format_text`, `report_text` (by visual, page or part), `file_text`, `picture`,
  `font`, `visual_code`, `property`, `metadata_record`, `backup_text`, `old_files` (a stored file of no known kind; the rows, dictionaries and indexes that no table of the metadata has, as those of a deleted table, are taken out since 2026-12-31), `part_unknown`, `part_unread`, `data_kept`, `data_unread`, `old_rows`,
  `query_kept`, `too_deep`; and `in_a_name`, `picture_text` where what is kept reads as an account or a credential.

**What a copy loses**: the text, the steps and the shape of the queries, so a fault of Power Query itself cannot be shown with it; a
refresh; comments, descriptions, tools' notes, Q&A synonyms; lineage tags that are no GUID. A measure over a table without stored rows is
blank instead of unavailable. Measures and visuals give the same values as in the source.

**`dry_run`** needs no `out` and keeps nothing: the copy is made in a folder of its own under the temporary one, read as any copy
is, and the folder goes. Its answer is the copy's: `left_out`, `placeholders: [{kind, placeholder, count, places}]`, each
with up to 20 places, and `check`, what the copy would keep (since 2026-12-31). It takes the time and the room of a copy. No answer holds an original value.
In the app, File › Export › Redact a copy has **Show what would be replaced**; the copy, once written, comes with the lists.

Not tried on a file that Desktop saved, nor opened in Desktop: whether it takes the copy's `DataMashup` and a DirectQuery table whose
query is an empty table is not known.

**A model's documentation** (`model.document {m_source: "redact"}`) shows the shape of each query alone (`crates/data/src/m/shape.rs`,
since 2026-12-31): the functions of the library, the keywords, the operators, the usual names of options and navigation fields, and the names of
the model's own objects. Every other name (`step_1`), text (`"literal_1"`, native SQL with its literals included) and number of more than two
digits (`0`) is replaced, the same one always by the same, and no comment is left; the source, database and address placeholders above stay. Nothing is searched for
there, so nothing is missed. A query in the source's own language is left out, by `omit` too. The formulas and descriptions are as their author
wrote them, but for the connection values recognised in them; the document says so.