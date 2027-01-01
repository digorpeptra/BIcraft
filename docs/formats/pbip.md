# PBIP projects: what `project.new` writes (Power BI Desktop 2.158.1304.0)

Implemented by `bicraft_pbip::create_project` / `create_project_with_ids` and `save_model`
(`crates/pbip/src/create.rs`). The loader rules this relies on are in
[pbix-package.md, section 6](pbix-package.md#6-pbip-power-bi-project-layout).

Sources: Microsoft's public JSON schemas and Learn pages on PBIP, black-box tests against Power BI
Desktop 2.157 and 2.158, and the packaging facts of pbix-package.md; detailed provenance is kept
privately by the maintainers.

## Sources

| Source | Used for |
|---|---|
| `pbix-package.md` §6 (Desktop 2.158.1304.0) | File inventory, `version` values and what they gate, `$schema` matching rule (major version must be known), UTF-8 without BOM, `.gitignore` lines |
| Microsoft's public JSON schemas, <https://github.com/microsoft/json-schemas/tree/main/fabric> (fetched 2026-10-13; those of the four files outside the report's definition are vendored for tests, `crates/pbip/schemas/`, and every one BIcraft writes is checked against the schema it names) | Required properties and the latest schema version of every file; release dates in each `CHANGELOG.md` |
| A project saved by Power BI Desktop 2.157 on the development machine (not committed) | What Desktop actually writes today: property order, 2-space indentation, which files carry `$schema`, PBIR schema versions, report `settings` |

## Files created

For `create_project(parent, "Sales", model, format)`:

| Path (under `parent`) | Content |
|---|---|
| `Sales.pbip` | `$schema` pbipProperties 1.0.0, `version` `1.0`, `artifacts: [{report: {path: "Sales.Report"}}]`, `settings: {enableAutoRecovery: true}` |
| `.gitignore` | `**/.pbi/localSettings.json` and `**/.pbi/cache.abf`. Created when absent; when present, only the missing lines are appended. |
| `Sales.SemanticModel/definition.pbism` | `$schema` semanticModel/definitionProperties 1.0.0, `version` `4.2`, `settings: {}` |
| `Sales.SemanticModel/.platform` | `$schema` platformProperties 2.0.0, `metadata: {type: "SemanticModel", displayName: "Sales"}`, `config: {version: "2.0", logicalId: <GUID>}` |
| `Sales.SemanticModel/definition/` | TMDL, from `bicraft_tmdl::write_folder` (format `Tmdl`) |
| `Sales.SemanticModel/model.bim` | TMSL, from `bicraft_tmsl::write` (format `Tmsl`); never both |
| `Sales.Report/definition.pbir` | `$schema` report/definitionProperties 2.0.0, `version` `4.0`, `datasetReference: {byPath: {path: "../Sales.SemanticModel"}}` |
| `Sales.Report/.platform` | as above with `type: "Report"` and its own GUID |
| `Sales.Report/definition/version.json` | `$schema` versionMetadata 1.0.0, `version` `2.0.0` |
| `Sales.Report/definition/report.json` | `$schema` report 3.3.0, `themeCollection: {}`, `settings` as Desktop writes them for a new report |
| `Sales.Report/definition/pages/pages.json` | `$schema` pagesMetadata 1.1.0, `pageOrder: [<page>]`, `activePageName: <page>` |
| `Sales.Report/definition/pages/<page>/page.json` | `$schema` page 2.1.0, `name`, `displayName: "Page 1"`, `displayOption: "FitToPage"`, `height: 720`, `width: 1280` |

`<page>` is 20 random hex digits (Desktop's page-name shape); logical ids are random version-4
GUIDs drawn from `std` entropy (`RandomState` keys, clock, process id, counter: unique, not
cryptographic). `create_project_with_ids` takes the three ids from the caller, so the output is
byte-for-byte deterministic.

No `.pbi/` folder is written: `localSettings.json`, `editorSettings.json` and `cache.abf` are
local state that Desktop creates on first open.

## Editor settings (`.pbi/editorSettings.json`, G106)

Sources: Microsoft's schema `fabric/item/semanticModel/editorSettings/1.0.0/schema.json` in
`microsoft/json-schemas` (MIT, vendored unmodified under `crates/pbip/schemas/` for tests), and a
project saved by Desktop in the maintainers' corpus (not committed), which holds this file.

The schema describes an optional, source-controlled JSON object: `$schema` (required, any 1.x
minor) and eight booleans, `showHiddenFields`, `autodetectRelationships`,
`parallelQueryLoading`, `typeDetectionEnabled`, `relationshipImportEnabled`,
`relationshipRefreshEnabled`, `runBackgroundAnalysis`,
`shouldNotifyUserOfNameConflictResolution`. Three of them are File › Options › Current file ›
Data load's relationship options:

| Property | Option | BIcraft |
|---|---|---|
| `relationshipImportEnabled` | Import relationships from data sources on first load | applied by `model.refresh` (below) |
| `relationshipRefreshEnabled` | Update or delete relationships when refreshing data | applied by `model.refresh` (below) |
| `autodetectRelationships` | Autodetect new relationships after data is loaded | applied by `source.load` and `query.apply` (below) |

`bicraft_pbip::read_editor_settings` and `write_editor_settings` move the text; the engine
(`crates/engine/src/editor_settings.rs`) keeps it as read at `file.open` and changes it only when
`model.set {relationship_import, relationship_refresh, autodetect_relationships}` sets a value
the object does not have yet. Then the object is written back pretty-printed with two spaces,
every other property kept, in its place (a property the schema does not list too, so a newer
minor's options survive). A new file starts with the 1.0.0 `$schema` and the four properties
Desktop writes true in a new file (`autodetectRelationships`, `parallelQueryLoading`,
`typeDetectionEnabled`, `relationshipImportEnabled`), then the change. A save writes the file only
when the session's text differs from the file's, so a project whose options did not change keeps
the file's bytes, and a project without the file gets none. A save as a new project writes the
session's text when there is one (a PBIX's `Settings`, below, turned into this form).

**What Desktop writes and reads** (Power BI Desktop 2.160.1233.0, Store; synthetic projects
saved after changing File › Options › Current file › Data load, 2026-12-13):

| Situation | Desktop |
|---|---|
| New file, default options | `{"version": "1.0", "autodetectRelationships": true, "parallelQueryLoading": true, "typeDetectionEnabled": true, "relationshipImportEnabled": true}` (key order as listed; `relationshipRefreshEnabled` and `shouldNotifyUserOfNameConflictResolution` follow when true) |
| An option turned off | its property is left out; Desktop writes only the true ones |
| File present, property absent | read as off (the dialog shows the box unchecked) |
| No file | Desktop's defaults: import on, refresh off, autodetect on, parallel loading Default |
| A file with `$schema` instead of `version` (BIcraft's) | read as usual |
| Parallel loading "One" | `parallelQueryLoading` left out, and `maxParallelismPerRefresh: 1` on the model (`model.tmdl`) |
| "Import relationships" turned off | "Update or delete relationships" turns off with it |

Since an absent property reads as off when the file exists, a file holding only the option
`model.set` changed would turn type detection and parallel loading off in Desktop; that is why a new
file starts from Desktop's defaults. BIcraft keeps `$schema` (the schema requires it; Desktop
reads it) rather than Desktop's `version`, which the published schema does not list.

Absent property in BIcraft's results: the option is reported as not set (`null` in the snapshot
and in `model.set`'s result) and nothing is applied.

**What Desktop's refresh does (2026-12-13).** Power BI Desktop 2.160.1233.0 (Store), four
synthetic projects of two `#table` queries, Sales and Product, sharing a `ProductKey` column
that `relationship.autodetect` relates, opened, refreshed and saved in Desktop:

| Project opened | File Desktop saved | Relationship after the refresh |
|---|---|---|
| `editorSettings.json` with `$schema` and `autodetectRelationships` true, no data cache | `{"version":"1.0","autodetectRelationships":true}` | none |
| no `editorSettings.json` | `{"version":"1.0","autodetectRelationships":true,"parallelQueryLoading":true,"typeDetectionEnabled":true,"relationshipImportEnabled":true,"shouldNotifyUserOfNameConflictResolution":true}` | none |
| `autodetectRelationships` false | `{"version":"1.0"}` | none |
| the first project as Desktop saved it (with `cache.abf`), plus a table Price with a `ProductKey` column added to its TMDL | unchanged | none |

So Desktop writes a `version` property instead of `$schema`, writes only the true options of a
file it read (a false one is dropped, so absent reads as false), and gives a project without the
file its own defaults, five options on. Its refresh adds no relationship for tables the model
already defines, whether never loaded (no cache) or added to the model outside Desktop. BIcraft
still writes `$schema`, not `version`, and creates no file for a project without one; Desktop
opened the `$schema` form.

**When Desktop autodetects relationships (2026-12-14).** Power BI Desktop 2.160.1233.0 (Store,
French UI), started without a file (a new report, its Data load options at their defaults), then
synthetic CSV files loaded one at a time with Home › Get data › Text/CSV › Load, one blank query
typed in the Power Query editor and applied with Close & Apply, File › Options › Current file ›
Data load › "Autodetect new relationships after data is loaded" turned off and on, Home ›
Refresh, and the file saved; the relationships read from the saved file after each batch. The
steps and what each added are recorded in `crates/engine/tests/desktop/autodetect_on_load.json`.

| Step | Relationships Desktop added |
|---|---|
| Get data › Load of a table, option on | those between the loaded table and the tables already there |
| Close & Apply of a new query, option on | the same, for the query's table |
| Load with the option off | none |
| Refresh, option on, two tables already loaded that would match | none |
| Load of an unrelated table, option on, two tables already loaded that would match | none: only pairs with the loaded table at one end are looked at |
| Columns `saleid` and `SaleId` | related: names compare without regard to case |
| Columns `Pos2` and `Pos`, `Omega7` and `Omega`, `Sx3` and `Sx2` | related: digits that end a name are ignored |
| Columns `AlphaX` and `Alpha`, `Bet` and `Beta`, `Gamme` and `Gamma` | not related |
| A whole-number and a text column of one name | not related: the types must be equal |
| Text, whole-number and decimal keys | related |
| Date/time keys of one name sharing values, with and without auto date/time | not related |
| Whole-number keys of one name sharing no value | not related |
| A many side holding one value the one side lacks (1, 1, 9 against 1, 2, 3) | related |
| A column named `Column1` from a CSV header | related like any other name |
| Both columns unique | one-to-one, cross filter both directions, the loaded table at the "from" end |
| One column unique | many-to-one, single direction, from the repeating side |
| A new table matching a table by a one-to-one key and another by a many-to-one key whose path would be ambiguous with it | the one-to-one relationships kept, the many-to-one one left out |

The relationships were all active. Six CSV files of text only, whose header Desktop kept as a
row (columns `Column1`, `Column2`), are left out of the recorded steps: two of them, whose
`Column1` values were the same unique texts, stayed unrelated, for a reason these files do not
settle.

BIcraft follows this. `relationship.autodetect`'s rules ([model-objects.md](model-objects.md))
compare names ignoring case and the digits that end them, pass over date/time columns and
columns that share no value (`no_shared_value`), add one-to-one candidates before many-to-one
ones, and make the later table of a one-to-one pair its "from" end. With
`autodetectRelationships` on, `source.load` (Get data's Load) and `query.apply` (Close & Apply,
for the new tables it loads) add the candidates with one of the tables they added at one end, in
their own undo step, listed in their result's `autodetected.added`; a failure to autodetect is a
warning, never a failed load. `model.refresh` adds none. On means the option set true, or no
setting at all (a new model, Desktop's default); a project file without the property, or a PBIX
`Settings` part with `IsRelationshipAutodetectionEnabled: false`, is off. `table.import` and
`table.enter_data` do not autodetect (Enter data was not observed).

**Relationships from the data sources.** Microsoft Learn's Data load options page names the two
options; what a key becomes and which relationships a refresh may touch are BIcraft's own rules
(`crates/engine/src/relationship_source.rs`). With `relationshipImportEnabled` true and tables
loaded for the first time, `model.refresh` reads the foreign keys the sources' catalogs hold
among the model's import tables of one M partition whose query reaches `Sql.Database`,
`PostgreSQL.Database` or `MySQL.Database` (as `Tables.GetRelationships` reads them; the queries
are evaluated together so equal connector calls are one connection, and no row is fetched). A
key with a new table at one end becomes a many-to-one, single-direction relationship from the
table holding it to the table it references, between the model columns that load the key's
source columns; it is active unless that makes a filter path ambiguous. A key of several
columns, a key whose columns the model does not load, a key between two tables already related, a
table a step changed and a connector that reads no keys are passed over with why
(`source_relationships.passed`); a failure to read the keys never fails the refresh. The
relationships imported so are recorded in the data snapshot (notes `source-relationship`,
BIcraft's own), so that with `relationshipRefreshEnabled` true a later refresh reads the keys
again and touches only them: a recorded relationship whose column no longer starts a key is
deleted, one whose key now references another column moves its one side there; relationships the
user made are never changed. The changes are in the refresh's undo step, before autodetect runs,
and listed in `source_relationships` (`added`, `removed`, `updated`). Either option false or
absent: nothing is read or changed. Desktop's own handling (which tables count as first loaded,
whether an update adds keys that appear later) was not observed.

**Parallel loading of tables.** A project's `model.refresh` loads its import tables in parallel,
at most the model's `maxParallelismPerRefresh` at once (a public TOM model property, written to
the model file, in a PBIX the Model row's `MaxParallelismPerRefresh` column; absent or below 1:
BIcraft's default, the machine's cores, at most 8; 1: one table at a time; at most 64).
`model.set {parallel_loading}` sets it (0 removes it), where Desktop keeps "Custom" too; 1 also
turns `parallelQueryLoading` off in the editor settings (a PBIX's
`ReportSettings.IsParallelQueryLoadingEnabled`), as Desktop writes "One" (tables above and
below). The tables' results and errors keep the model's order, so a parallel refresh writes what a serial one writes; while a
Databricks or Snowflake connector logs its statements, tables load one at a time so that each
reports its own. A PBIX refresh loads its tables the same way, writing the bytes a serial refresh
writes ([mcp.md](../dev/mcp.md#refreshing-data)).

**PBIX: the `Settings` part.** A PBIX keeps the same options in its `Settings` part, UTF-16LE
JSON (Power BI Desktop 2.160.1233.0, Store; a synthetic PBIX saved after each change, 2026-12-13):

| Option | Where | Absent |
|---|---|---|
| Import relationships on first load | `QueriesSettings.RelationshipImportEnabled` | off (Desktop leaves the key out when off) |
| Update or delete relationships on refresh | `QueriesSettings.RelationshipRefreshEnabled` | off (likewise) |
| Autodetect new relationships | `ReportSettings.IsRelationshipAutodetectionEnabled` | on (Desktop writes `false` when off; a BIcraft file without the key showed it checked) |
| Type detection | `QueriesSettings.TypeDetectionEnabled` | not observed; BIcraft reads it as on, Desktop's default |
| Parallel loading "One" | `ReportSettings.IsParallelQueryLoadingEnabled: false`, and `maxParallelismPerRefresh: 1` on the model | on |
| Parallel loading "Custom" n | `maxParallelismPerRefresh: n` on the model, no `Settings` key | |
| Parallel loading "Default" | no model property | |

BIcraft keeps the part's text in the session like a project's file: `model.set` sets the key in its
section (other keys kept, compact JSON as Desktop writes it), `file.save` and `file.save_as` to a
PBIX write the part only when the text changed (its name's case, encoding and compression kept),
and a save as a new project writes the project's form, each option as Desktop reads the package
(absent keys as in the table). A project saved as a PBIX gets the writer's default `Settings`
part; its options reach the part at the next `file.save`. `model.set {parallel_loading}` writes the model
property and, for 1, the `Settings` flag (above).

**PBIX refresh.** A PBIX refresh reads the options from the part as opened or changed by
`model.set` and applies the two relationship options from the sources as a project's does.
Changed and not yet saved, they are still unsaved edits for saving and closing, but the next
refresh applies them instead of refusing them as unsaved edits (a model edit beside them is still
refused), and they stay unsaved until `file.save` writes them. A PBIX lists no earlier loads, so a
table counts as loaded for the first time when the file held no rows for it (written without
rows, `empty_tables`, or never loaded); the relationships added, moved or deleted are written into
the file with the rows, only between tables the refresh writes again (whose key columns are then
stored as a relationship's "one" side needs), and recorded in the model's own annotation
`BIcraft_SourceRelationships` (a JSON list of from table, from column, to table, to column)
instead of the project's data snapshot. A refresh autodetects nothing (above).

## Versions chosen, and why

| File | Choice | Why |
|---|---|---|
| `.pbip` | schema 1.0.0, `version` 1.0 | Only version that exists. |
| `definition.pbism` | schema 1.0.0, `version` 4.2 | Desktop 2.157 writes 4.2. TMDL is read from 4.0 (Learn; 3.0 also opens, ORA-j05); 6.0 also reads the `Copilot/` folder (pbix-package.md §2), so BIcraft raises it only when it writes one. Harmless for `model.bim`, because a `definition/` folder is not created then. |
| `definition.pbir` | schema 2.0.0, `version` 4.0 | Desktop writes exactly this. PBIR `definition/` is read from 4.0 (Learn; 3.0 also opens, ORA-j01). |
| `.platform` | schema 2.0.0, `config.version` 2.0 | What Desktop 2.157 writes; 2.1.0 only adds the optional `sensitivityLabelId`. |
| PBIR `version.json` | schema 1.0.0, `version` 2.0.0 | What Desktop writes. |
| `report.json` | schema 3.3.0 | Latest published (May 2026) and what Desktop 2.157 writes. Requires only `$schema` and `themeCollection`. |
| `pages.json` | schema 1.1.0 | Latest (May 2026), what Desktop writes. |
| `page.json` | schema 2.1.0 | Latest (March 2026), what Desktop writes. Requires `$schema`, `name` (≤ 50 chars), `displayName`, `displayOption`. |

Desktop opens a newer minor version of a schema major it knows (ORA-j12), so these choices also open in a slightly older Desktop as long as the majors match.

All these values live in one table, `crates/versions/src/lib.rs` (`bicraft-versions`), which the
writers use. `cargo xtask schema-watch` compares that table with the schemas Microsoft publishes
(see [../checks.md](../dev/checks.md#format-version-watch)).

## Deliberate differences from Desktop's own output

- **LF line endings.** Desktop on Windows writes CRLF. Every reader (JSON, TMDL) is line-ending
  agnostic, and LF keeps output byte-identical on Windows and Linux. No trailing newline, as
  Desktop.
- **`$schema` on `.pbip` and `definition.pbism`.** Desktop 2.157 omits it there (V1 form);
  the newer `$schema` form is accepted by the loader and required by the public schemas.
- **Base theme by name, without its file** (since 2026-12-13, below). Desktop writes
  `StaticResources/SharedResources/BaseThemes/<theme>.json`, a Microsoft asset we must not ship,
  and a `SharedResources` package listing it; BIcraft writes only the `baseTheme` reference.
- **1280 × 720 page.** Desktop 2.160.1233.0's new report has a 1920 × 1080 page and a
  `report.json` `objects.section` `verticalAlignment` of `'Top'` (below); BIcraft keeps its
  16:9 page of 1280 × 720.

### Base theme of a new report (2026-12-13)

Power BI Desktop 2.160.1233.0 (Store, French UI), 2026-12-13: Desktop started without a file
offers a blank report; saved as a PBIX through Save As (the Save button by UI Automation, the
file dialog by window messages: `oracles/packaging-oracle/save-as.ps1`), its
`Report/definition/report.json` (PBIR inside the PBIX) holds `themeCollection.baseTheme` = `{name:
"Fluent2-CY26SU11", reportVersionAtImport: {visual: "2.15.0", report: "3.4.0", page: "2.3.1"},
type: "SharedResources"}`, a `resourcePackages` entry `SharedResources` whose one item is that
theme's file (`BaseThemes/Fluent2-CY26SU11.json`, type `BaseTheme`), the same `settings` as
BIcraft's, and one page of 1920 × 1080 named `Page 1`.

Then a BIcraft project (a column chart and a table) opened in Desktop four ways, the drawn
titles read from the page DOM (`oracles/render-oracle/cells.mjs`):

| `report.json` | Desktop draws |
|---|---|
| `themeCollection: {}` (BIcraft until 2026-12-13) | the classic look: a 12 px light grey title on one line |
| `baseTheme` Fluent2-CY26SU11 and its `resourcePackages` item, no file | Desktop's new-report look: a 20 px #242424 title and a 16 px #616161 subtitle |
| `baseTheme` only, no package, no file | the same |
| `baseTheme`, package and Desktop's own theme file (local check only) | the same |

So Desktop draws a named base theme it ships without the report carrying the file. `report.new`
and `project.new` (`bicraft_pbip::blank_report` and the created project) now write the
`baseTheme` reference alone, with Desktop's `reportVersionAtImport`
(`NEW_REPORT_BASE_THEME`), so a new BIcraft report opens in Desktop as Desktop's own new report
does. BIcraft's renderer draws such a report with its own measurements of Desktop's Fluent 2
look (2026-12-14, [render.md](../dev/render.md#the-fluent-2-look), "Fluent 2 base theme").

`report.new {base_theme: "none"}` writes `themeCollection: {}` as before, the table's first row, for
a report whose own theme was drawn over that look: the built-in report templates
([templates.md](../dev/templates.md#the-look)).

## Names of files on the three systems

A project made on one system opens on the others, so files and folders named after an object follow the strictest
of the three, on every system (`crates/env/src/names.rs`):

- **One file.** Two names are one when their full case folding (Unicode Standard, section 3.13) is the same whatever
  their normalisation: `STRASSE` and `straße`, `é` and `e` with a combining accent. macOS compares so: "APFS
  implements normalization and case insensitivity according to the Unicode 9.0 standard" (Apple, *Apple File System
  Guide*, FAQ, retired); a page of two such visuals written on a Mac lost one of them (GitHub's runner, 2026-12-25).
  Windows compares letter by letter without case, Linux by the bytes: both tell more names apart.
- **Refused characters.** `< > : " / \ | ? *` and control characters (Windows), and the code points that have no
  character, which the same page says APFS refuses: `U+FFFF` gave `Illegal byte sequence` on that runner. Unassigned is
  told by the Unicode data of the `icu_properties` crate, newer than the 9.0 of Apple's page: characters added since
  (`U+1F970`) are written as they are, as Desktop writes them. That a Mac takes them was not tried.
- **What becomes of such a name.** A TMDL file is written with `%XX` and `~2` ([tmdl.md](tmdl.md)). A page, visual,
  bookmark, query tab or project has the name of its file, so it is refused before anything is written, with why.

## Safety rules

- The name must be non-empty, ≤ 128 bytes, without `/ \ : * ? " < > |`, control characters or
  `..`, must not start with a space or end with a space or dot, and must not be a Windows device
  name (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`, with or without an extension).
  Nor may it hold a code point without a character (below).
- Creation fails with `AlreadyExists` if `parent` holds `<name>.pbip`, `.SemanticModel`,
  `.Dataset` or `.Report` under **any letter case** or form of accents, so a project made on
  Linux stays valid on Windows and macOS. Files are opened with `create_new`; on any failure, everything this
  call created is removed again (nothing pre-existing is touched).
- `locate` prefers the items named like the `.pbip` file (or item folder) it is given, so several
  projects can share one folder.
- `save_model` writes only the semantic model, in the project's current format: `model.bim` is
  replaced through a temporary sibling file and a rename; TMDL goes through
  `bicraft_tmdl::write_folder`. The report folder and the metadata files are never touched.

## Saving a report (`read_report` / `save_report`, `crates/pbip/src/report.rs`)

- `read_report` reads PBIR (`definition/`, through `bicraft_pbir::read_dir`) or the legacy
  `report.json` (UTF-8 or UTF-16, through `bicraft_layout::read_layout`), as `locate` classified
  the report folder.
- `save_report` always writes PBIR through `bicraft_pbir::write_dir`. A legacy (or empty) report
  folder is converted, in this order: `definition.pbir` is read and checked first; `definition/` is
  written; the write is checked (`definition/report.json` must exist, else the legacy file is kept
  and the call fails); `definition.pbir` `version` is raised to `4.0` when it is below 3.0 (Desktop
  reads `definition/` from 3.0 on, see pbix-package.md §6; Microsoft documents 4.0 for a
  `definition/` folder), other properties kept in order; finally `report.json` is removed
  (PBIR and `report.json` together are an error for Desktop). `mobileState.json` is left alone.
- `blank_report(page)` is the report `create_project` writes, in memory; the engine's
  `report.new` uses it.

## Data cache: `<Name>.SemanticModel/.pbi/cache.abf`

What Desktop keeps next to a project so it reopens with data. Compared on a project and a PBIX
that Desktop 2.158.1304.0 saved from the same model (local sample, held locally and not
committed: only structure is recorded here; tool: `bicraft_xpress9::inspect_datamodel` and `bicraft_abf`):

| Property | `cache.abf` | PBIX `/DataModel` |
|---|---|---|
| Framing | XPress9, **single-threaded** layout: the 102-byte banner, then (u32 uncompressed, u32 compressed, payload) chunks (`xpress9.md` §6) | same |
| Banner bytes | identical | identical |
| Encoder parameters | window 2^22, MTF 4, pointer min match 4, MTF min match 2, from the block headers (re-encoding with the `EncoderParams::power_bi_desktop` preset reproduces the bytes) | same |
| Decompressed | an ABF backup ([MS-XLDM]), same size and page count | same |
| ABF files | same file set (310 here) | |

Inside the two backups:

| ABF file | Same bytes? |
|---|---|
| Column storage: every `.idf`, `.idfmeta`, `.dictionary`, `.hidx` | yes |
| `ADDITIONAL_LOG`, `PARTITIONS` | yes |
| `metadata.sqlitedb` | no (same model, different ids and timestamps) |
| `LOG` (backup log), `0.CryptKey.bin`, the database `.db.xml` | no: each save is a new database (new id, so a different database folder name) |

So the cache is **compressed, in exactly the PBIX `DataModel` format**, and the two are
interchangeable as far as the format goes: `bicraft_pbix::read_data_model` /
`write_data_model` read and write both. The conversions rely on this (see below and the Desktop
check in `pbix-package.md` §10, where Desktop opens a project whose `cache.abf` is a PBIX's
`DataModel`).

## Conversions (`file.save_as` / `file.convert`, `crates/engine/src/convert.rs`)

A project written from another kind of file gets, besides what `create_project` writes:

- **`.pbi/cache.abf`** from the source's data: a PBIX's `DataModel` part as is (with the session's
  metadata edits written in through `write_data_model` when there are some), or another project's
  cache. `cache: false` leaves it out; a source with no data (PBIT, `model.bim`, new model) gets
  none, and Desktop opens the project without data until it is refreshed.
- **`diagramLayout.json`** from the PBIX/PBIT `DiagramLayout` part (UTF-16LE there, UTF-8 here).
- **A legacy report stays legacy** unless `report_format: "pbir"`: `write_legacy_report` writes the
  layout as `report.json` (UTF-8 without BOM), copies `StaticResources/` and `CustomVisuals/`, and
  removes the blank PBIR `definition/` folder (Desktop refuses a folder holding both).
  `definition.pbir` keeps version 4.0: with no `definition/` folder Desktop reads `report.json`.
- The report's raw `StaticResources/` and `CustomVisuals/` files; PBIX part names are
  percent-decoded into file names.

The other way, a project becomes a PBIX with the newest rows known of each table: those its last refresh by BIcraft kept,
or its cache's ([data-sources.md](data-sources.md#the-rows-a-project-keeps-g270), *In a PBIX*). With a cache, its bytes become
the `DataModel` part, with the model's edits and the newer rows written in; without one the part is built from scratch. A
project model read from TMDL does not record three things the cache's model has, which are taken from the cache before
comparing (none is user metadata): the database and model object names, the engine-internal `RowNumber-…` columns, and the
letter case of a few property names (only letter case differs). A table neither the cache nor the kept rows hold as it is
defined now is read from its files, or refused with what to do: refresh first.

## Desktop answers (2026-10-14)

Settled with Power BI Desktop 2.158.1304.0 on projects `project.new` wrote (opened, saved with the
Save button, files compared):

1. An empty `themeCollection` opens, and Desktop saves it back unchanged.
2. On save, Desktop rewrites `.pbip`, `definition.pbism` **and** `definition.pbir` in the V1 form:
   same properties, no `$schema`, CRLF. BIcraft keeps writing `$schema` (accepted, and required
   by the public schemas); a project Desktop saved simply loses it.
3. A `definition.pbir` that declares the `definitionProperties` 1.0.0 `$schema` with `version` 4.0
   opens (PBIR `definition/` read); `version` decides, not the `$schema` minor/major. On save it
   becomes V1 like the others.

## Public and black-box evidence

The project layout, versions and encodings used here rest on Microsoft Learn (PBIP, report folder,
semantic model folder) and on Desktop runs; see [packaging-verification.md](packaging-verification.md)
(P-* facts). The legacy-to-PBIR save raises `definition.pbir` to `4.0`, the version Microsoft
documents for a `definition/` folder (P-PBIR-VER). Desktop 2.158 also reads
PBIR at 3.0.

A semantic model folder holding both `model.bim` and a TMDL `definition/` folder is now refused
on read (`Error::BothModelFormats`), as Desktop refuses it (P-BOTH); `model.bim` used to win.
