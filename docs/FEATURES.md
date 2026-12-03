# Features

What BIcraft does today (`main` at e5ee3576, 2026-12-02), by area, with the format, visual and
connector matrices. The [README](../README.md) has the short version; [gaps.md](gaps.md) lists
every shortfall and [roadmap.md](roadmap.md) the plan. Where something works but has not been
checked against Power BI Desktop or a real server, the row says so. Desktop is used only as a
black box, to open BIcraft's files and compare results ([interoperability.md](interoperability.md)).

## By area

**Files.** Reads and writes PBIX, PBIT and PBIP projects (TMDL or TMSL models, PBIR reports),
and `model.bim`; reads legacy `Report/Layout` and `report.json` reports and writes them back as
PBIR. Every conversion goes through one in-memory model (`file.save_as`, `file.convert`). A PBIX's
`DataModel` (XPress9, ABF, `metadata.sqlitedb`, VertiPaq) is read and written in pure Rust; tables
go up to the format's 1,999,999,997 rows. Details: [formats/pbix-package.md](formats/pbix-package.md),
[formats/pbip.md](formats/pbip.md), [formats/pbir.md](formats/pbir.md), [formats/tmdl.md](formats/tmdl.md),
[formats/vertipaq.md](formats/vertipaq.md), [formats/xpress9.md](formats/xpress9.md).

**Semantic model.** Tables, columns, calculated columns and tables, measures with dynamic format
strings, relationships, hierarchies, calculation groups, roles (RLS and OLS), perspectives,
translations, field and what-if parameters, groups and bins, quick measures, incremental refresh
policies, DAX user-defined functions, model settings. Renames rewrite the DAX that uses them;
undo and redo, atomic batches, auto-recovery ([recovery.md](recovery.md)). Copy objects between
files (`objects.import`); find what is used and what is not (`model.usage`, `model.unused`);
best-practice rules (`model.analyze`, [formats/bpa.md](formats/bpa.md)).

**Reports.** Pages (report, tooltip, drillthrough; size, background, wallpaper, hidden), visuals
with their field wells, summarization and Show value as, every formatting option checked against
a catalogue ([formats/visual-options.md](formats/visual-options.md)), conditional formatting,
analytics lines, small multiples, visual, page and report filters, interactions, bookmarks, sync
slicer groups, text boxes, images, buttons and their actions, groups, mobile layout, themes,
sparklines, visual calculations, custom visual import (`.pbiviz`), and declarative, idempotent
report building (`report.apply`).

**Power Query.** BIcraft's own M evaluator in Rust (`crates/data`, [formats/data-sources.md](formats/data-sources.md)):
the language, a library checked against Desktop's M engine (see [DAX and M engines](#dax-and-m-engines)),
the privacy firewall, query folding for the database connectors; the Power Query editor (steps,
transforms, preview, profiling, dependencies, query groups), the Navigator, `.pbids` files and
the Advanced editor with formatting, completion and signature help.

**Refresh.** `model.refresh` runs a model's import partitions in BIcraft's evaluator and writes
the rows into a PBIP's data cache or a PBIX's `DataModel` (`bicraft-cli refresh`). A connector
runs only when the caller allows its family. DirectQuery tables can be read live from allowed
sources, with filters and simple aggregates sent to the source (not compared with Desktop, G10).

**Viewing and export.** One renderer (`crates/render`) draws report pages for `bicraft-cli render`
(PNG), PDF export and the app; `bicraft-cli view` adds an HTML viewer. Readers cross-filter,
cross-highlight, drill, follow drillthrough, see report-page tooltips and records, apply
bookmarks, view as a role, and export a page to PDF (tagged) or a visual's data to CSV or XLSX
([render.md](render.md), [view-snapshot.md](view-snapshot.md)).

**Testing a project.** `bicraft-cli test` runs DAX assertions, model and report rules from a
`bicraft.tests.yaml`, with JUnit or SARIF output ([ci-tests.md](ci-tests.md)); `bicraft-cli diff`
compares two models and reports ([diff.md](diff.md)); `file.redact` writes a copy without
connection details, credentials, paths and, on request, text values.

## Supported formats

"Read" means opened into the model; "write" means saved so that Desktop opens it. Desktop
acceptance was checked on BIcraft's synthetic files with Desktop 2.158, 2.159 and 2.160 (G17 lists
what other releases may change).

| Format | Model | Data | Report | Notes |
|---|---|---|---|---|
| PBIX | read, write | read, write (VertiPaq in `DataModel`), refresh | read, write (PBIR or legacy layout) | Structural edits keep untouched parts byte for byte; a few `metadata.sqlitedb` objects stay opaque (G16) |
| PBIT | read, write | none (a template) | read, write | [formats/pbit.md](formats/pbit.md) |
| PBIP project, TMDL or TMSL | read, write | `.pbi/cache.abf` read, written on conversion; BIcraft's own data snapshot on refresh | PBIR read, write; `report.json` read | Byte-stable writers; PBIR folder names from page and visual names, the same on every OS |
| TMDL | read, write (a PBIP's definition); TMDL scripts (`tmdl.script`, `tmdl.apply`) | – | – | [formats/tmdl.md](formats/tmdl.md), [formats/tmdl-view.md](formats/tmdl-view.md) |
| TMSL, `model.bim` | read, write (`file.save_as` format `bim`) | – | – | |
| ABF backup | read, write inside a PBIX `DataModel` and a PBIP `cache.abf` | read, write | – | A standalone `.abf` file is not opened ([formats/abf.md](formats/abf.md)) |
| VPAX | read (a new model, with its storage statistics); write (`bicraft-cli vpax`, `model.storage_stats`) | statistics only | – | Read from public descriptions; no real VPAX export read yet (G103) |
| `.pbids` | connections, leading to the Navigator | – | – | Navigator after a `.pbids` not compared with Desktop (G103) |
| `.pq`, `.m`, `.pqt`, Dataflow Gen2, CDM `model.json` | M queries read into a new model | refreshed like any M query | – | No real export read yet (G103); [formats/import-sources.md](formats/import-sources.md) |
| Excel workbook with a Power Pivot model (`.xlsx`, `.xlsm`) | import (saved as PBIX or PBIP) | values imported | – | Kept, not developed further (G100); [formats/powerpivot.md](formats/powerpivot.md) |
| `.pbiviz` | – | – | import, embed, pack, build, export | A custom visual's script is stored, never run by BIcraft; BIcraft's own visuals built from their TypeScript ([formats/pbiviz.md](formats/pbiviz.md)) |
| PDF, PNG, CSV, XLSX | – | – | write only (export, render, export data) | PDF/UA and PDF/A checked by veraPDF on synthetic files only (G53) |

## Supported visuals

Levels from the viewer rows of [parity-checklist.md](parity-checklist.md) (measured by
`cargo xtask parity`, each a judgement): **supported** (the common case drawn as Desktop draws it),
**partial** (drawn, with the limits listed), **not drawn**. "Renderer" is `bicraft-cli render`,
PDF export and the app (desktop and browser), which share one drawing; the HTML viewer of
`bicraft-cli view` has its own. Drawing fidelity was measured against Desktop 2.158 captures of a
synthetic report: mean similarity 0.981 over 27 visual families ([render.md](render.md) "Results").

**Desktop's built-in visuals**

| Visual | Renderer and app | HTML viewer | Notable limits |
|---|---|---|---|
| Cards (card, new card, multi-row card), KPI, gauge | supported | supported | No point selection in classic cards, gauges and KPIs (G29) |
| Bar and column (clustered, stacked, 100 %), line, area, stacked area, combos | supported | supported | |
| Pie, donut, treemap, funnel, waterfall | supported | supported | |
| Scatter and bubble | supported | supported | |
| Ribbon chart | supported | partial (stacked columns) | Not compared with Desktop |
| Table and matrix (totals, subtotals at every level, expand and collapse, data bars, icons, URLs) | supported | supported | Matrix expansion not observed in Desktop (G51) |
| Slicers (list, dropdown, tiles, range, relative date, button, text) | supported | supported | |
| Text boxes, shapes, buttons, images, page navigator | supported | supported | Button looks not compared with Desktop (G52) |
| Bookmark navigator | supported | not drawn | |
| Decomposition tree | supported | not drawn | Desktop's scroll steps and some formatting need Desktop (G34) |
| Maps: map, filled map, shape map, Azure Maps | partial | not drawn | Offline only: countries and Natural Earth places, custom TopoJSON or GeoJSON shape maps; no online tiles (G92) |
| Key influencers | partial | not drawn | BIcraft's own estimate, opt-in ([key-influencers.md](key-influencers.md), G33) |
| Gantt chart (preview) | partial | not drawn | No scrolling or zoom axis; not compared with Desktop (G99) |
| Custom visuals (`.pbiviz`) | partial: a placeholder with the package's icon and name | not drawn | Desktop runs them; BIcraft never runs a custom visual's script (G80) |
| Q&A, smart narrative | not drawn | not drawn | (G131) |
| Python and R visuals; Power Apps, Power Automate, paginated report and metrics visuals | out of scope | out of scope | BIcraft never runs scripts; the others need a closed service |

**BIcraft's own visuals.** Fourteen Power BI custom visuals, written in TypeScript in this
repository, built by `bicraft_tsbuild` (no Node) and embedded in a report on first use, so
Desktop opens the file without installing anything; BIcraft's renderer draws the same layout
(golden tests compare the two). Their latest versions were seen in Desktop 2.160 on 2026-12-02
([community-visuals.md](community-visuals.md), [formats/chart-pack.md](formats/chart-pack.md),
[formats/bicraft-visuals.md](formats/bicraft-visuals.md), [formats/spec-visual.md](formats/spec-visual.md),
[formats/waterfall-gauge.md](formats/waterfall-gauge.md)).

| Visual | Notable limits |
|---|---|
| BIcraft Spec (a chart from a declarative JSON spec) | Landing page not seen in Desktop; no stacked areas or lines (G105) |
| BIcraft Histogram, Bullet, Box Plot, Dumbbell | High contrast not checked in Desktop; bin and value caps (G110) |
| BIcraft Org Chart, Venn, Marimekko, Calendar Heatmap | Org chart images drawn as placeholders by BIcraft's renderer; no drag (G109) |
| BIcraft Sankey | Cycles left out with a note (G113) |
| BIcraft Line / Area+, Waterfall+, Gauge / KPI+, Scatter+ | Text format cards seen in Desktop on nine of the fourteen visuals (G119) |

All fourteen write numbers in the report's locale; their names exist in English and French only.
`bicraft-cli visual export` writes their `.pbiviz` files for Desktop's import; they are not
certified and not in Microsoft's store (by the maintainers' decision).

## Data sources and connectors

A connector runs only when the caller allows its family (`allow_connectors`); naming any other
source is an error that `try` cannot catch, and the query text is kept as written. Of about 211
connectors in Desktop 2.160's Get data, 16 run (G21).

| Source | M functions | How it is tested |
|---|---|---|
| Text and CSV files, folders | `File.Contents`, `Csv.Document`, `Lines.*`, `Folder.Files`, `Folder.Contents` | Unit and fuzz tests; CSV streamed into coded columns; refreshed PBIX opened in Desktop (20 M rows) |
| Excel workbooks (`.xlsx`) | `Excel.Workbook` | Unit tests; an Excel-sourced refresh opened in Desktop (G50). `.xls` and `.xlsb` are not read |
| JSON, XML | `Json.Document`, `Xml.Tables`, `Xml.Document` | Unit and hostile-input tests (no DTD, no external entities); XML shapes are BIcraft's reading of the public reference |
| Web pages, web APIs | `Web.Contents`, `Web.Page`, `Html.Table` | `Web.Contents` against a local test server (`crates/webdata/tests/http_server.rs`), the HTML readers by unit tests; no real site compared with Desktop |
| OData v2, v3, v4 | `OData.Feed` | A local test server; navigation, complex and collection columns not read (G69) |
| SharePoint | `SharePoint.Files`, `SharePoint.Contents`, `SharePoint.Tables` | A local test server and a local sign-in provider; no real tenant (G69, [formats/sharepoint.md](formats/sharepoint.md)) |
| SQL Server | `Sql.Database`, `Sql.Databases` | A fake TDS server (`crates/sqlserver/tests/fake_tds.rs`), SQL, Entra ID and NTLM logins; no real domain, no Kerberos (G68, [formats/tds.md](formats/tds.md)) |
| PostgreSQL | `PostgreSQL.Database` | A fake server (`crates/postgres/tests/fake_pg.rs`), and one local test server when `BICRAFT_POSTGRESQL_TEST_SERVER` is set; no Kerberos or GSSAPI (G21) |
| Snowflake | `Snowflake.Databases` | A fake account (`crates/snowflake/tests/sql_api.rs`), and one trial account when `BICRAFT_SNOWFLAKE_LIVE_DIR` is set; programmatic access token only (G21) |
| Databricks | `Databricks.Catalogs`, `Databricks.Query` and the multi-cloud forms | A fake warehouse (`crates/databricks/tests/statement_api.rs`); **untested** against a real workspace (G21) |
| MySQL | `MySQL.Database` | A fake server (`crates/mysql/tests/`), and MySQL 8.4 in WSL once by hand (TLS, both sign-in methods); not compared with Desktop's connector (G21, [formats/mysql.md](formats/mysql.md)) |
| Parquet files | `Parquet.Document` | Unit, round-trip and fuzz tests over files of BIcraft's own test writer (every encoding, codec and page version); flat columns only, nested and repeated ones refused; not compared with Desktop (G21, [formats/parquet.md](formats/parquet.md)) |
| PDF, Access, ODBC, Oracle and every other connector | named and type-checked | **Not run**: reported as external sources (G21) |

Sign-in: SQL logins, Entra ID (browser with PKCE, or device code) and Windows NTLM, web
credentials per URL prefix, tokens in the OS credential store ([sign-in.md](sign-in.md)).
Privacy levels are stored per source and the firewall applies them; **not compared** with Desktop
(G69). A refresh of more than 16.7 M rows has not been opened in Desktop, and sources other than
CSV are loaded whole in memory (G50).

## DAX and M engines

- **DAX validation** (`crates/dax`): lexer, parser and binder with a typed catalogue of 472
  functions; measures, calculated columns and tables, row filters, DAX queries (`DEFINE`,
  `EVALUATE`) and user-defined functions; type, context and circular-reference checks. Its
  verdicts are replayed from Microsoft's engine on 1166 expressions and 3807 signature probes
  ([dax-oracle.md](dax-oracle.md)); five justified arity deviations remain (G19).
- **DAX evaluation** (`crates/engine`): previews, calculated tables and columns, refresh, visuals
  and `dax.evaluate`, over stored VertiPaq data or BIcraft's own columnar store, with row-level
  security, calculation groups, visual calculations and report-derived aggregations. Query
  results are compared with the engine's recorded answers on BIcraft's synthetic models (the
  query, leftover and RLS corpora in [dax-oracle.md](dax-oracle.md)). A few forms are left (G30);
  visual calculations are checked on tables and matrices only (G71).
- **M** (`crates/data`, `crates/mlang`): the language, a lazy evaluator with caps on depth, steps,
  rows and bytes, the library recorded against Desktop's M engine (every recorded signature
  agrees; the functions Desktop has and BIcraft lacks are counted in
  [dax-oracle.md](dax-oracle.md) "M signatures"), Desktop's number and date conversions per
  culture (59 cultures, [formats/locales.md](formats/locales.md)), static checks without
  evaluation, a formatter, completion, hover and signature help. M error messages are in English.
- **Speed**: BIcraft's own numbers on synthetic models from 10 k to 100 M fact rows are in
  [benchmarks.md](benchmarks.md); the 100 M tier was measured once, not against reference results
  (G31).

## The app, the CLI, MCP and server mode

- **The app** (`bicraft`, `crates/ui`): one egui UI for the desktop (Windows, Linux) and the
  browser (WebAssembly, through `bicraft-cli view` or `serve`), drawing the same pixels. Views:
  Report, Data, Model, DAX query, TMDL and Validation; the ribbon, the formula bar, the Data,
  Build, Format, Filters, Selection, Bookmarks and Sync slicers panes, the Power Query editor,
  canvas editing, the command palette (Ctrl+Shift+P). Every engine command has its button
  (`every_command_has_a_button`). Light, dark and high-contrast themes; English and French; an
  AccessKit tree with every control named, keyboard navigation to every control and visual
  ([desktop.md](desktop.md), [webui.md](webui.md), [design.md](design.md)). An opt-in control
  channel lets agents drive the running app and take screenshots. The Linux desktop app has not
  been run in a full desktop session; the macOS build is not yet made (AGENTS.md §5).
- **The CLI** (`bicraft-cli`): `inspect`, `convert`, `new-project`, `run` (any command), `diff`,
  `import`, `validate-dax`, `validate-model`, `validate-report`, `validate-dax-query`,
  `validate-m`, `dax-query`, `analyze`, `usage`, `unused`, `test`, `refresh`, `render`,
  `export-pdf`, `vpax`, `redact`, `visual`, `sources`, `env`, `view`, `ui`, `serve`, `controller`,
  `mcp` and `setup`.
- **MCP** (`bicraft-cli mcp`, stdio): 37 tools, among them `list_commands`, `run_command` and
  `batch`, which reach all 323 engine commands; the same results as the CLI because both run the
  engine's commands ([mcp.md](mcp.md)). Every command returns an error, never a panic, on hostile
  parameters (`crates/engine/tests/hostile_params.rs`).
- **Server mode** (`bicraft-cli serve --root DIR`): a confined workspace over HTTP with editor and
  reader roles, concurrent sessions, auto-recovery, viewer exports under the role policy
  ([server-mode.md](server-mode.md), [auth.md](auth.md)). OIDC sign-in is tested only against a
  local test provider; the Kubernetes image, Helm charts and controller only in a local kind
  cluster ([kubernetes.md](kubernetes.md)): a preview, **untested** in production. What is
  protected, from whom, and what is left to the operator: [threat-model.md](threat-model.md).
- **Not covered**: publishing to the Power BI service or Report Server (**untested**; the service
  is a closed one), running Python or R, Copilot and other service-only features.
