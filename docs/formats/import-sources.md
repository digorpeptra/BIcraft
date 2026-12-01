# Other files `file.open` reads (M11.36), and `file.redact` (M11.37)

Sources: Microsoft Learn ("Create Power BI data source files (.pbids)", "Power Query template",
"Dataflow definition" of the Fabric REST API item definitions, "The metadata file (model.json)
for the Common Data Model", "Power Query M language specification": *Lexical structure* and
*Sections*); the public VertiPaq Analyzer project (sql-bi/VertiPaq-Analyzer, MIT) for the
`DaxModel.json` serialization BIcraft already writes (`crates/engine/src/vpax.rs`,
[vertipaq-stats.md](vertipaq-stats.md)); a blog description of the `.pqt` ZIP (RADACAD, "Power
Query Template: One Giant Leap") for the part name `MashupDocument.pq`. The fixtures are written
by hand (`crates/engine/tests/fixtures/import-sources/SOURCE.txt`). The idea of these readers
and of redaction comes from DashCraft (MIT OR Apache-2.0, commit 0958fd82); the code is ours.

Each file opens as a **new, unsaved model** (as `model.new` makes one; `file.save_as` saves it),
so `objects.import` takes it as a source too. `crates/engine/src/readers.rs`.

## `.vpax` (VertiPaq Analyzer)

A ZIP (OPC) with `DaxModel.json` and, optionally, `Model.bim` (TMSL). The model comes from
`Model.bim` when present, else from `DaxModel.json`: `Tables.$values[]` (`TableName`, `IsHidden`,
`Description`, `TableExpression` for calculated tables), their `Columns` (`ColumnName`,
`DataType` in TOM names, `ColumnType` — `RowNumber` columns are left out —, `ColumnExpression`,
`SourceColumn`, `FormatString`, `DisplayFolder`, `SortByColumnName`) and `Measures`
(`MeasureName`, `MeasureExpression`, …), and `Relationships` whose `FromColumn` / `ToColumn`
are Json.NET references (`{"$ref": id}`) to the column objects (`$id`). Names and notes are read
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
"authentication", "query"}, "options", "mode"}]}`. Each connection becomes one import (or, with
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

Other protocols (`powerbi-dataflows`, …) are refused with the list. The table has no columns
until its query runs (load them with `table.import`, or through the Navigator below).

**Navigator.** Desktop opens a data source file into the Navigator of its source. BIcraft does
the same through `source.navigate {path: "….pbids", connection?}` (`kind: "pbids"` is the default
for the extension; `connection` 1-based, default 1). Each connection maps to Get data's own
Navigator parameters: `tds` with a database to `{kind: "sqlserver", server, database, query?}`,
`folder` to `{kind: "folder", path}`, `file` to `csv` (csv, txt, tsv), `excel` (xlsx, xlsm) or
`json` by extension, `odata` to `{kind: "odata", url}`, `http` to `{kind: "web", url}`,
`sharepoint-list` to `{kind: "sharepoint_list", url}`. A local file or folder is listed at once
(a relative path is read from the `.pbids` file's folder; in server mode it must stay under the
root); a database or a URL is not contacted: the answer gives its parameters (`navigate`) for
the caller to run once credentials are set. `analysis-services`, a `tds` server without a
database and other file types have no Navigator and are refused with the reason. `file.open`
lists the same mapping per connection in its `connections`. In the app, opening a `.pbids` file
opens Get data on its first connection: the Navigator of a local source, or the database or
address filled in for Connect.

## `.pq`, `.m` and `.pqt` (Power Query)

M text is either a **section document** (`section Name; [attributes] shared Member = expr; …`,
the M specification's *Sections*), split into members by a token scan that counts brackets,
braces and parentheses (`bicraft_data::m::scan::section_members`), or **one expression**,
named after the file. A `.pqt` is a ZIP whose `MashupDocument.pq` (else any `.pq`, else any
`.m` part) holds the section document; a JSON part holding `queriesMetadata` (at any depth up to
4) says which queries load (`loadEnabled`), with `documentLocale` / `culture`. Loaded queries
become import tables (no columns until they run: `table.import` with `replace: true` loads them), the others shared expressions. Without
metadata, every query loads except functions (`(x) => …`, `each …`) and parameters
(`meta [IsParameterQuery = true …]`). Connections and credentials are not in a template (Learn).

## Dataflow Gen2 and the CDM `model.json`

A Dataflow Gen2 definition has the parts `mashup.pq` (the section document) and
`queryMetadata.json` (`name`, `documentLocale`, `queriesMetadata: {Query: {queryId,
queryName, loadEnabled}}`, …). Opening either file reads the other beside it; the model is named
after `name`.

A CDM `model.json` (`name`, `culture`, `entities`, `relationships`, and for a Power BI dataflow
`pbi:mashup: {document, queriesMetadata}`): each `LocalEntity` becomes a table with its
`attributes` as columns (`dataType`: string, int64, double, decimal, dateTime, dateTimeOffset,
date, time, boolean; others as text), its query the mashup member of the same name, else its
first partition's `location` read as a CSV without header row (`Csv.Document(Web.Contents(…),
[Columns = n, …])`). The other mashup queries follow their `loadEnabled`.
`SingleKeyRelationship`s (`fromAttribute` → `toAttribute`, entity and attribute names) become
relationships when both columns exist.

## Hostile input

Text files are read up to 64 MiB, ZIPs up to 512 MiB with BIcraft's decompression caps (512 MiB
a part, 1 GiB in all: a ZIP bomb is refused part by part, a forged size is refused before any
allocation). JSON nesting is capped at 128 levels by the parser, M nesting by
`bicraft_data::Limits::max_depth`; at most 10 000 connections, queries, entities, tables,
columns or relationships are read. No reader parses XML, so DTDs, external entities and entity
expansion in a `[Content_Types].xml` are never resolved. Fuzz smoke:
`crates/engine/tests/fuzz_smoke.rs` (`import_readers`).

## `file.redact`

`crates/engine/src/redact.rs`. Collected: the text arguments of data source functions (any call
outside the M standard library's namespaces), the values of credential record fields
(`Password`, `Pwd`, `ApiKey`, `Key`, `Token`, `Authorization`, `User`, `UserName`, `Uid`, …),
the value of a parameter passed to a source function, M literals that read as a URL, an
absolute path (`C:\…`, `\\server\…`, `/a/b`) or a connection string (`server=`, `data source=`,
`pwd=`… with `;`), the model's `connectionString`, `server`, `database`, `url`, `path`,
`account`, `domain` and credential properties, and strings of the model, report and other
package text parts that read as a URL or an absolute path, or hold a URL inside a longer text
(a text box sentence) (`$schema` URLs kept) or a path inside a sentence (from `C:\`, `\\server`
or a `/a/b` after a space to the next space; a Windows path goes on over a space while the next
word holds `\` or `/`). The names an item access navigates to (`Source{[Name = "db"]}`,
`{[Schema = "dbo", Item = "Orders"]}`, `{[Name = …, Kind = "Database"]}`) are redacted too: a
database (by the record's `Kind`, the `Database` or `Catalog` field, or a `Name` alone in its
record, as after `Sql.Databases`) like a source's database argument, everywhere; a schema or an
item only in the queries (`schema_N`, `item_N`), since it is often also a model table's name,
which is kept. Placeholders,
numbered in the order found: `server_N.redacted.invalid`, `database_N`, `C:\redacted\path_N.ext`
(the extension kept), `https://redacted.invalid/url_N`, `connection_N`, `credential_N`, `text_N`;
with `data`, the stored text values of import and calculated tables become `value_N`, and so do
the texts of the queries' literal data (Enter data's compressed JSON rows, inflated and written
again; `#table` rows), the text literals inside braces of calculated tables' DAX (`DATATABLE`
rows, `{…}` tables), every text literal of measures and calculated columns (but the format
argument of `FORMAT`, which shapes the result; a comparison with a stored value still matches,
while a literal the measure only shows, or compares with a name rather than data, changes too)
and the report's literals of them, the same text always the same placeholder. Numbers, dates,
times and logicals are kept, also where they are stored or written as text (Enter data keeps
every cell as text and types it in a later step): replacing them would change the column types
and the model's results. Values
shorter than 4 characters are replaced only as whole strings and are not searched for in the
output. `SecurityBindings` is left out. A `DataMashup` part (an older model's Power Query
document, [pbix-package.md](pbix-package.md#mashup-datamashup-and-unappliedchanges)) is read:
the members of its section documents are scanned like the model's queries (also those found
only there), its M documents rewritten like them (the same placeholders; with `data`, their
literal data too), its permissions, metadata XML and other text parts like text parts; its
permission bindings are kept, so Desktop may not trust the copy's permissions (untested). A
`DataMashup` that does not read fails the command. A PBIX keeps its stored rows (a table whose
query was redacted is written from its stored columns, not run again); a PBIP copy is a new project whose
`.pbi` folder holds only `cache.abf`, rebuilt from the source's the same way (aligned with the
cache's model as `file.convert` does; when that fails the copy has no cache and the result's
notes say why); the source's `localSettings.json`, `editorSettings.json` and other `.pbi` files
are machine and editor state and are not copied. The written copy is opened again and searched
byte by byte (each package part, the decompressed `DataModel` and `cache.abf`, each part of the
`DataMashup` with its ZIPs opened, UTF-8 and UTF-16LE), and its queries (the `DataMashup`'s
too) for the navigated schema and item names; a survivor deletes it. Not tried on a PBIX that Desktop saved with a `DataMashup` part.
