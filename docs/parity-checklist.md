# Power BI Desktop feature checklist

> **Generated:** 2026-11-05 (summary by `cargo xtask parity`; rows scored against `main` at
> ccb96e3, gap review; rows touched since by each lot, last rescored 2026-11-18 on `main` at 816a4cb) · **Target:** Power BI Desktop as Microsoft Learn describes it (November 2026); since
> 2026-11-23 also as Desktop 2.159.1231.0 (Store) shows it, read as a black box
> ([Desktop UI inventory](#desktop-ui-inventory), M11.28)

The row-by-row checklist behind the breadth numbers of
[target-app-parity.md](target-app-parity.md). Two axes, scored separately:

- **Authoring**: what a report author does in Desktop (model, Power Query, report, files). Status
  is BIcraft's, through its engine commands (CLI, MCP, `batch`); **Button** says whether the
  BIcraft app (one egui UI, desktop and browser) reaches it and how. Since M11 every command has
  a button ([ROADMAP.md](../ROADMAP.md) M11.3), most of them through the generic parameters form.
- **Viewer**: what Desktop's reading view shows and lets a reader do, for three surfaces:
  **render** = `bicraft-cli render` / `report.render` (PNG), **web** = the older HTML
  viewer (`crates/view/src/page.html`, `bicraft-cli view --ui html` since 2026-12-23, removed in the
  next version), **app** = the BIcraft egui app (desktop and browser, [webui.md](dev/webui.md)), which
  `bicraft-cli view` and `serve` open.

Status: **D** done, **P** partial, **M** missing, **O** out of scope (left out of every share),
**–** not applicable to that surface (a PNG has no clicks; also left out). Priority **P0** is a
common workflow, **P1** a frequent one, **P2** a less common one; weights 3 / 2 / 1. "Kept"
means BIcraft reads the object, keeps it byte for byte on save and follows renames, but has no
command that creates or changes it: that scores **M** for authoring.

Do not edit between the summary markers: change the rows, then run `cargo xtask parity`.
`cargo xtask docs` (part of `cargo xtask ci`) fails when the summary or the headline of
target-app-parity.md is stale.

<!-- SUMMARY -->
**Authoring: 135 of 145 items done (93%), weighted parity 97%** (P0 99%, P1 97%, P2 93%); 9 partial, 1 missing, 9 out of scope. 144 of the 144 items BIcraft has (done or partial) have a button in the app.

| Area | Items | Done | Partial | Missing | Parity |
|---|---|---|---|---|---|
| Tables | 6 | 6 | 0 | 0 | 100% |
| Columns | 6 | 6 | 0 | 0 | 100% |
| Measures | 4 | 4 | 0 | 0 | 100% |
| Hierarchies | 1 | 1 | 0 | 0 | 100% |
| Relationships | 3 | 3 | 0 | 0 | 100% |
| Calculation groups | 1 | 1 | 0 | 0 | 100% |
| Parameters | 3 | 3 | 0 | 0 | 100% |
| Security | 2 | 2 | 0 | 0 | 100% |
| Metadata | 4 | 3 | 1 | 0 | 88% |
| Storage | 4 | 3 | 1 | 0 | 83% |
| Power Query | 9 | 8 | 1 | 0 | 94% |
| Data | 5 | 4 | 1 | 0 | 85% |
| Views | 6 | 6 | 0 | 0 | 100% |
| Editing | 4 | 4 | 0 | 0 | 100% |
| Files | 9 | 7 | 2 | 0 | 92% |
| Pages | 6 | 6 | 0 | 0 | 100% |
| Visuals | 22 | 20 | 2 | 0 | 98% |
| Formatting | 11 | 11 | 0 | 0 | 100% |
| Filters | 6 | 6 | 0 | 0 | 100% |
| Interactions | 3 | 3 | 0 | 0 | 100% |
| Themes | 3 | 3 | 0 | 0 | 100% |
| Report | 2 | 2 | 0 | 0 | 100% |
| Report UI | 14 | 14 | 0 | 0 | 100% |
| Model UI | 7 | 7 | 0 | 0 | 100% |
| Accessibility | 2 | 2 | 0 | 0 | 100% |
| Localisation | 1 | 0 | 1 | 0 | 50% |
| Tools | 1 | 0 | 0 | 1 | 0% |

Open P0 authoring items: Refresh from databases and online services (SQL Server, SharePoint, web, OData…).

**Viewer** (Desktop's reading view):

| Surface | Items | Done | Partial | Missing | Done share | Weighted parity |
|---|---|---|---|---|---|---|
| `bicraft-cli render` (PNG) | 33 | 27 | 4 | 2 | 82% | 92% (P0 100%, P1 85%, P2 75%) |
| Web viewer (`bicraft-cli view`, page.html) | 56 | 33 | 10 | 13 | 59% | 77% (P0 95%, P1 66%, P2 32%) |
| BIcraft app (egui, desktop and browser) | 56 | 48 | 7 | 1 | 86% | 94% (P0 100%, P1 89%, P2 86%) |

| Area | render | web | app |
|---|---|---|---|
| Visuals | 92% | 80% | 92% |
| Page | 100% | 89% | 100% |
| Data | 90% | 90% | 90% |
| Interactions | 100% | 89% | 95% |
| Navigation | – | 100% | 100% |
| Reader tools | 50% | 22% | 94% |
| Export | 100% | 80% | 100% |

Open P0 viewer items in the app: none.

**Desktop UI inventory** (185 groups, 1615 controls read in Desktop, 127 of them out of scope): of the 1488 in-scope controls, 779 sit in groups BIcraft has done, 582 partial, 127 missing; **coverage 72%** (done 1, partial 0.5, weighted by controls).

| Surface | Groups | Controls | Done | Partial | Missing | Out of scope | Coverage |
|---|---|---|---|---|---|---|---|
| Report ribbon | 39 | 182 | 113 | 43 | 1 | 25 | 86% |
| Visual tabs | 7 | 18 | 18 | 0 | 0 | 0 | 100% |
| Table view | 6 | 69 | 48 | 21 | 0 | 0 | 85% |
| Model view | 11 | 96 | 25 | 71 | 0 | 0 | 63% |
| DAX query view | 4 | 34 | 34 | 0 | 0 | 0 | 100% |
| TMDL view | 3 | 21 | 21 | 0 | 0 | 0 | 100% |
| Chrome | 4 | 21 | 19 | 0 | 0 | 2 | 100% |
| Menus | 8 | 87 | 23 | 64 | 0 | 0 | 63% |
| File view | 9 | 36 | 6 | 27 | 0 | 3 | 59% |
| Panes | 29 | 420 | 296 | 109 | 0 | 15 | 87% |
| Dialogs | 43 | 480 | 78 | 207 | 126 | 69 | 44% |
| Power Query | 22 | 151 | 98 | 40 | 0 | 13 | 86% |
<!-- /SUMMARY -->

## Authoring rows

**Button** names how the app reaches the command since M11 (every command has its button,
`every_command_has_a_button`; [commands-ui.md](agents/commands-ui.md)): `ribbon`, `menu` (right-click),
`palette`, a `pane` (Data, Build, Filters), the `formula bar`, the `page tabs`; `form` means the
button opens the generic parameters form (`crates/ui/src/form.rs`), not a dialog or pane shaped
like Desktop's. `no`: nothing to reach (no command). Rows in the **Report UI** and **Model UI**
areas score Desktop's dedicated surfaces themselves (a pane, a mode, direct manipulation): there a
command reached only through a form is **P**.

| Area | Feature | Priority | Status | Commands | Button |
|---|---|---|---|---|---|
| Tables | Add, rename, remove a table (relationships, roles and DAX follow) | P0 | D | `table.add`, `table.rename`, `table.remove` | yes (ribbon, menu, form) |
| Tables | Enter data or import a table from CSV, an M query or a DAX literal | P0 | D | `table.import`, `table.set_data` | yes (ribbon Get data, form) |
| Tables | Get data: source gallery and Navigator (Excel, Text/CSV, JSON, XML, Parquet, Folder, SQL Server database, Web, OData feed; preview, check items, load) | P0 | D | `source.navigate`, `source.load`, `query.preview` | yes (Home › Get data, Navigator) |
| Tables | Enter data and Edit data as an editable typed grid | P1 | D | `table.enter_data`, `table.entered_data` | yes (Home › Enter data, Data pane menu Edit data) |
| Tables | Calculated tables | P1 | D | `table.import {dax}`, `partition.set` | yes (formula bar) |
| Tables | Table properties: description, hidden, mark as date table | P1 | D | `table.set` | yes (Table tab, form; Data pane Hide) |
| Columns | Calculated columns | P0 | D | `column.add {expression}`, `column.set` | yes (formula bar, ribbon) |
| Columns | Rename and remove columns (DAX follows) | P0 | D | `column.rename`, `column.remove` | yes (menu, Data pane) |
| Columns | Data type, format string, summarize by, display folder, hidden, description | P0 | D | `column.set` | yes (ribbon, form) |
| Columns | Sort by column, data category, key column | P1 | D | `column.set {sort_by_column, data_category, is_key}` | yes (ribbon, form) |
| Columns | Groups and bins | P2 | D | `column.group` (list groups with Other and (Blank), numeric bins by size or count, date bins by years, months, days, hours, minutes or seconds, or into a number of bins; Group data on selected data points (`visual.group_points`); a calculated column with `GroupingMetadata` and `GroupingDesignState` in the form Desktop saves; Edit groups with `replace`; G75) | yes (Data pane menu New group, Column tools › Data groups, Groups dialog, a data point's Group data) |
| Columns | Auto date/time variations | P2 | D | `model.set {auto_date_time}` gives each date column its hidden date table and variation, now and at every later load (`auto_date_time_gives_each_date_column_its_hidden_date_table`), and removes them; `column.remove_variation` removes one | yes (File › Options › Current file › Data load; ribbon, form) |
| Measures | Add, edit, rename, move, remove measures (DAX checked, references follow) | P0 | D | `measure.add`, `measure.set`, `measure.rename`, `measure.move`, `measure.remove` | yes (formula bar, ribbon, menu) |
| Measures | Static and dynamic format strings | P1 | D | `measure.set {format_string, format_string_definition}` | yes (ribbon, form) |
| Measures | Quick measures | P2 | D | `measure.quick` (27 calculations: per category, filtered value and differences, sales from new customers, YTD (fiscal year end too)/QTD/MTD, YoY/QoQ/MoM, rolling average, running total, totals for a category, arithmetic, correlation coefficient, star rating, concatenated list; BIcraft's own DAX templates, G76) | yes (Home › Quick measure, Data pane menu New quick measure, Quick measures dialog) |
| Measures | DAX user-defined functions | P2 | D | `function.add`, `function.set` (expression, or parameters with type, subtype and pass mode plus a body; description, hidden), `function.rename` (calls follow, report-level measures too), `function.remove` (refused while called), `model.validate` lists a function that stops validating, Update model saves a `DEFINE FUNCTION` (`dax.apply_define {functions}`); definitions validated as `DEFINE FUNCTION`, call sites checked by the binder (arity, scalar or table arguments); measures and queries that call one are evaluated (val eager, expr lazy); TMDL, TMSL and PBIX round trips; `objects.import {functions}` ([formats/dax-udf.md](formats/dax-udf.md), G97) | yes (Model explorer Functions node: New, Edit with the DAX editor form, Rename, Delete, Script TMDL)|
| Hierarchies | User hierarchies and levels | P1 | D | `hierarchy.add`, `hierarchy.set`, `hierarchy.remove` | yes (ribbon, menu, form) |
| Relationships | Create, edit, delete (cardinality, cross filter, active, security filter) | P0 | D | `relationship.add`, `relationship.set`, `relationship.remove`, `relationship.list` | yes (ribbon, menu, form) |
| Relationships | Saved model diagram layouts | P2 | D | `diagram.move`, `diagram.add`, `diagram.rename`, `diagram.remove` (layout tabs saved in `diagramLayout.json` / the PBIX `DiagramLayout` part; a table rename follows; no "add related tables", no removal of one table from a layout) | yes (drag a card, layout tabs and their menu) |
| Relationships | Autodetect relationships | P2 | D | `relationship.autodetect` (same name and type, a unique side in the data, no ambiguous path; a preview, then `apply` of the ticked ones in one undo step) | yes (Model explorer, Relationships menu › Autodetect relationships, dialog) |
| Calculation groups | Groups, items, precedence, selection and format string expressions | P1 | D | `calculation_group.add`, `calculation_group.set`, `calculation_item.add`, `calculation_item.set` | yes (ribbon, menu, form) |
| Parameters | Field parameters | P1 | D | `parameter.fields` (tuple table with `NAMEOF`, `ParameterMetadata`, a slicer; the preview shows the chosen fields; renames follow `NAMEOF`) | yes (Model ribbon New parameter, dialog) |
| Parameters | What-if (numeric range) parameters | P2 | D | `parameter.what_if` (`GENERATESERIES` table, `SELECTEDVALUE` measure, a single-value slicer) | yes (Model ribbon New parameter, dialog) |
| Parameters | Power Query parameters and query groups | P1 | D | `expression.add`, `expression.set`, `env.apply` | yes (ribbon, form) |
| Security | Roles with DAX row filters (RLS) | P0 | D | `role.add`, `role.set_filter`, `role.remove` | yes (ribbon, menu, form) |
| Security | Object-level security (OLS) | P2 | D | `role.set_permission` (a table or a column hidden from a role, refused when it would break a relationship chain); View as treats hidden objects as missing; TMDL, TMSL and PBIX round trips | yes (Model explorer, Roles menu › Manage roles, dialog) |
| Metadata | Perspectives | P2 | D | `perspective.add`, `perspective.set`, `perspective.remove` (tables, columns, measures and hierarchies; renames and removals follow); the Model view filters its diagram to one; TMDL, TMSL and PBIX round trips | yes (Model explorer, Perspectives menu › Manage perspectives, dialog; Model view Perspective list) |
| Metadata | Translations: cultures, captions, descriptions, display folders | P2 | D | `culture.add`, `culture.remove`, `translation.set`, `translation.list` | yes (ribbon, menu, form) |
| Metadata | Q&A linguistic schema and synonyms | P2 | P | synonyms of tables, columns and measures (`model.set_properties` `synonyms`, the Properties pane's Synonyms); the rest of the schema (phrasings, relationships, conditions) kept; no more is planned, Q&A is being retired (G131) | yes (Properties pane) |
| Metadata | Model settings: culture, discourage implicit measures | P2 | D | `model.set` | yes (ribbon, form) |
| Storage | Storage mode (Import, DirectQuery, Dual), composite models | P1 | D | `table.set_storage_mode` (every partition's `mode`; Desktop's rules: calculated tables Import only, a connector needed, limited relationships and Dual on a fact table warned, `dual_related` sets the DirectQuery dimension tables to Dual); the snapshot's `storage_mode`; TMDL, TMSL and PBIX round trips; DirectQuery tables are read live only when allowed (next row) | yes (Model view › Properties › Advanced › Storage mode, with the switch-to-Import dialog; a mode badge on each card of a composite model) |
| Storage | DirectQuery execution: visuals query the source live | P1 | P | `view.set_direct_query` (allowed connectors, a row cap): the table's M query runs through the connector with the model's columns and the visual's safe number filters folded, rows cached for the session, DAX over them, a `direct_query` note on the results (`path`); visuals of simple aggregates of one table get groups from a `GROUP BY` instead of rows (BIcraft's own design, not Desktop's SQL), measure filters and top N answered from the groups; left: a comparison with Desktop, the shapes still read row by row (G10) | yes (View › Preview › DirectQuery sources; the status bar notes live values) |
| Storage | Incremental refresh policy | P2 | D | `table.set_refresh_policy` (archive and refresh periods, only complete periods, real time as a hybrid policy, detect data changes; checks the RangeStart/RangeEnd Date/Time parameters, the Import mode and the filter step, and says what is missing), `table.remove_refresh_policy`; the snapshot's `refresh_policy`; TMDL, TMSL and PBIX round trips; the service applies it, and BIcraft's own refresh when asked (`model.refresh {apply_refresh_policy}`; real time excepted) | yes (a table's menu › Incremental refresh in the Data pane and on the model diagram: the dialog with the switch, the periods, the optional settings and the review sentences) |
| Storage | User-defined aggregations (Manage aggregations, `alternateOf`) | P2 | D | `table.set_aggregations` (each column's summarization and detail column or table, with the dialog's checks from Learn; precedence; hides the table); the snapshot's `aggregation`; TMDL, TMSL and PBIX round trips. Visuals and DAX queries are answered from the aggregation tables that cover them, but under View as roles (G190; BIcraft's own derived aggregations, `dax.aggregations`, are a different feature) | yes (a table's menu › Manage aggregations in every Data pane and on the model diagram: the dialog) |
| Power Query | Partitions and queries as M text | P0 | D | `partition.set`, `partition.add`, `partition.remove`, `m.validate` | yes (ribbon, form) |
| Power Query | Power Query editor: applied steps, transformations, preview | P0 | D | `query.list`, `query.steps`, `query.apply_step`, `query.edit_step`, `query.remove_step`, `query.new`, `query.rename`, `query.apply` (Close & Apply with renames and deletions, one undo step), `query.preview {step}`; 19 transforms writing M (the filter menu's value list as `filter_values`), the user's text kept for untouched steps | yes (Transform data window: queries list with new, duplicate, reference, rename and delete, applied steps, preview with column type and filter menus, formula bar, transform ribbon; closing with changes asks) |
| Power Query | Advanced editor: edit a query's M with a syntax check | P1 | D | `expression.set`, `partition.set`, `m.validate`; in the Power Query editor `query.steps` checks the whole query's draft; `m.format` lays the M out (comments kept, idempotent, optionally applied in one undo step); `m.complete`, `m.signature`, `m.hover`: completion, signature help and hover from BIcraft's catalogue of the functions its evaluator runs | yes (ribbon, form with an M editor; the Power Query editor's Advanced editor and formula bar, each with a Format button, completion as you type or with Ctrl+Space, the signature of the call being typed and what the name under the pointer is) |
| Power Query | Data preview of a query's result | P1 | D | `query.preview {name or expression, limit}`: the first rows through BIcraft's M evaluator, nothing loaded; connectors only when allowed | yes (Home › Preview query, the Data view's query entries, the grid) |
| Power Query | Data profiling: column quality, distribution, profile | P2 | D | `query.profile {step, column?, full?}`: valid, error and empty shares, distinct and unique counts, the most frequent values, a column's statistics and value distribution, over the top 1000 rows or the entire data set | yes (Power Query editor › View: Column quality and Column distribution under each header, Column profile in a bottom pane, the top 1000 rows / entire data set switch and status line) |
| Power Query | Query dependencies view | P2 | D | `query.dependencies {queries?}`: the queries, the sources they read, the queries they reference and the model tables they load into, in layers | yes (Power Query editor › View › Query dependencies: the diagram with zoom in, zoom out, fit and drag) |
| Power Query | Query diagnostics, view native query, folding indicators | P2 | D | `query.folding` (each step: folded, partially folded, not folded, unknown; Databricks, SQL Server, OData), `query.native` (the SQL or OData URL BIcraft would send), `query.diagnose` (BIcraft's own time per step, rows, the source requests with their native text); `query.start_diagnostics` and `query.stop_diagnostics` record the editor's evaluations between the two (2026-12-23); no recording of a model refresh, no saved diagnostics queries | yes (Power Query editor: an icon and a word per applied step; a step's context menu has View native query, greyed out with why, and Diagnose step) |
| Power Query | The editor's other ribbon transforms (seen in Desktop 2.159.1231.0): transpose, reverse rows, count rows, detect data type, fill, move, convert to list; the text, number and date and time column transforms; index, conditional and duplicate columns, column from examples, invoke a custom function; keep or remove rows by position, range or errors; combine files | P1 | P | `query.apply_step`: the 19 first kinds plus keep and remove rows (top, bottom, range, alternate, blank, errors), replace errors, fill, transpose, reverse rows, use headers as first row, move, duplicate, index and conditional columns, merge columns, and `column_op`: Format, Extract (between delimiters included), Standard, Scientific, Trigonometry, Rounding, Information, Date, Time and Duration, in place or as a new column (`bicraft_data::m::transform_more`). Statistics (`statistics`: a column's sum, minimum, maximum, median, average, standard deviation, count or distinct count as the query's value, or each row's over several columns as a new column) and Parse › JSON (`column_op` `parse_json`). Since 2026-12-23 `count_rows`, `to_list` (Convert to list, Drill down), `split_length`, `invoke_function`, `column_arithmetic` (Standard between columns), `query.column_from_examples` and `query.detect_types`; Group by with several aggregations. Left: combine files, split by positions or case | yes (Power Query editor Home, Transform and Add column tabs; Advanced editor) |
| Power Query | Export a query's results to a file (the editor's Home › Output data, seen in Desktop 2.159.1231.0) | P2 | D | `query.export {out}`: every row of the query (or of one step) to a CSV file; only CSV | yes (Power Query editor › Home › Export results, ribbon, form) |
| Data | Refresh from local files (CSV, Excel, JSON, folders) | P0 | D | `model.refresh` (PBIP projects into BIcraft's own data snapshot; a PBIX into its `DataModel` since M11.18, G50, opened in Desktop up to 1.2 M refreshed rows and a 20 M-row build), `table.import`, `table.set_data` | yes (ribbon Refresh, F5) |
| Data | Refresh from databases and online services (SQL Server, SharePoint, web, OData…) | P0 | P | 82 of about 211 connectors run through BIcraft's own clients (list and tests in G21), each opt-in by family (`allow_connectors`), with folding where the source takes it, credentials and Microsoft Entra ID sign-in (`source.credentials`, `source.sign_in`); SQL Server checked against SQL Server 2022 with a SQL login (2026-12-23, G68), PostgreSQL, MySQL and Snowflake against one server each, the others against in-process test servers. Left: real servers and tenants for the others, Kerberos, `Web.BrowserContents`, the connectors that do not run (G21, G68, G69) | yes (Home › Get data, an entry per source; the Navigator) |
| Data | Databricks connector | P2 | D | `model.refresh {allow_connectors: ["databricks"]}` | yes (ribbon, form) |
| Data | Data source settings: paths, servers, parameters per environment | P1 | D | `sources.list`, `sources.rebase`, `env.apply`, `env.check` | yes (ribbon, form) |
| Data | Privacy levels and stored credentials per source | P2 | D | `source.credentials` (SQL Server login; web sources: anonymous, Basic, Web API key, bearer token per URL prefix; session memory only, never in a file or log); `source.privacy` sets None / Public / Organizational / Private per source, saved with the model, and the M evaluator enforces them (the privacy firewall, `Formula.Firewall` errors; `source.firewall` ignores them for the file); `source.settings` lists sources, credential kinds and levels; tested by `privacy_firewall_tests` and `get_data_connectors_ui_tests`, the firewall not compared with Desktop (G69) | yes (Home › Data source settings, Edit Permissions, Clear Permissions; Get data's Authentication; File › Options and settings › Privacy) |
| Views | DAX query view: write, check and run queries | P1 | D | `dax.validate_query`, `dax.evaluate`, `dax.apply_define` | yes (DAX query view, ribbon, form, result grid) |
| Views | TMDL view: script objects, edit, apply | P2 | D | `tmdl.script {objects}` (createOrReplace, members under `ref table`), `tmdl.apply {script}` (objects replaced with all their descendants, one undo step; a parse, `ref` or DAX error changes nothing and says `line L, column C`; KPIs, annotations, levels and calculation items under `ref` members applied alone; renames by lineage tag), `tmdl.check` (Problems and Preview), `tmdl.scripts`/`tmdl.set_scripts` (tabs saved in `TMDLScripts/`) ([formats/tmdl-view.md](formats/tmdl-view.md), G98) | yes (TMDL view: script tabs, Apply, Script model, Copy, Go to the error, Preview, Problems pane, syntax colours; Script TMDL on the Data pane and Model explorer menus; the palette) |
| Views | Data view: browse a table's rows | P1 | D | `table.rows` (paged, sort and filter as view state, calculated columns computed); Column tools through `column.set` | yes (Data view: virtualized grid, header menus, Column tools, copy as TSV) |
| Views | Model view and properties pane | P1 | D | `model.get`, `diagram.move`, `relationship.*`, `table.set`, `column.set`, `measure.set` (the diagram is editable, the Properties pane edits the selected object) | yes (Model view, Properties pane) |
| Views | Optimize ribbon (Pause visuals, Refresh visuals, optimization presets) | P2 | D | `report.pause_visuals` (`settings.pauseQueries`), `report.refresh_visuals`, `visual.refresh`, `report.query_reduction` (`slowDataSourceSettings`; default cross-highlighting off, a slicer's own Apply button and the Filters pane's Apply buttons honoured), `report.add_apply_all_slicers` (G60) | yes (Optimize tab, paused banner, a visual's pending-changes strip, File › Options › Query reduction) |
| Views | Performance analyzer | P2 | D | `perf.start`, `perf.stop`, `perf.clear`, `perf.refresh`, `perf.results`, `perf.render`, `perf.export` (BIcraft's own times: evaluation, render, copy query) | yes (Analyze › Performance analyzer pane) |
| Editing | Undo and redo | P0 | D | `edit.undo`, `edit.redo`, `edit.history` | yes (ribbon, Ctrl+Z, Ctrl+Y) |
| Editing | DAX errors and warnings while editing | P0 | D | `dax.validate`, `model.validate` | yes (formula bar live check, Analyze) |
| Editing | Copy objects between files (measures, tables, pages, visuals, bookmarks, theme) | P1 | D | `objects.import` | yes (ribbon Import, form) |
| Editing | Auto-recovery of unsaved work | P1 | D | `recovery.list`, `recovery.apply`, `recovery.discard` | yes (prompt, File view, palette) |
| Files | Open PBIX, PBIT, PBIP and model.bim | P0 | D | `file.open` | yes (File view, Ctrl+O) |
| Files | Open a Power BI data source file (.pbids) | P2 | D | `file.open` (also `.vpax`, `.pq`/`.m`, `.pqt`, Dataflow Gen2, CDM `model.json`: a new model; `objects.import` sources, G103), `source.export_pbids` | yes (File view, Open dialog's Other sources) |
| Files | New blank file | P0 | D | `model.new`, `report.new`, `project.new` | yes (File view, Ctrl+N) |
| Files | Save a PBIX with model, report and data | P0 | D | `file.save`, `file.save_as` | yes (File view, Ctrl+S) |
| Files | Save as a template (PBIT) | P1 | D | `file.save_as`, `file.convert` | yes (File view) |
| Files | Save as a project (PBIP: TMDL or TMSL, PBIR) | P1 | D | `file.save_as`, `file.convert`, `project.new` | yes (File view) |
| Files | Upgrade a legacy report layout to PBIR | P2 | D | `file.save_as`, `file.convert` | yes (File view) |
| Files | Import an Excel Power Pivot workbook | P2 | P | `file.open` (`.xlsx`, `.xlsm`; then `file.save_as`, `file.convert`; checked on a workbook Excel 16.0 saved; left: connections, cultures and perspectives, not pursued, G100) | yes (File view, Ctrl+O) |
| Files | Options dialog: the global and current-file settings (data load, regional settings, privacy, auto recovery, semantic model settings, query reduction, report settings) | P1 | P | a modal dialog arranged as Desktop 2.160's (GLOBAL and CURRENT FILE pages, changes applied by OK, a search box of BIcraft's own, 2026-12-14); `report.settings` (the Report settings page, Export data, the default locale for format strings), `report.query_reduction`, `model.set {culture}` (Regional settings: the model culture from the cultures BIcraft formats with); Save automatically and the auto-recovery journal (window preferences, docs/dev/recovery.md); Data load (type detection for Get data, a window preference; auto date/time, `model.set_annotation`), Privacy (the Data source settings dialog; levels applied by the privacy firewall), Semantic model (discourage implicit measures, `model.set`); relationships on load and parallel loading applied by a refresh; left: the global pages BIcraft has no state for (updates, diagnostics, scripting, security), listed as not applied with the reason (G106) | yes (File › Options and settings: Regional settings, Data load, Privacy, Semantic model, Report settings, Query reduction, Save automatically, Global options) |
| Pages | Add, duplicate, remove, rename, reorder pages; set the opening page | P0 | D | `page.add`, `page.remove`, `page.rename`, `page.move`, `page.set_active`; duplicate is `report.extract` then `report.apply` | yes (page tabs) |
| Pages | Hide a page; page size and display option | P1 | D | `page.add {width, height, display_option}`, `page.set_type {hidden, width, height}` | yes (page tabs, form) |
| Pages | Page background and wallpaper | P1 | D | `page.format {background_*, wallpaper_*, size, vertical_alignment}` (colour, transparency, image, fit) | yes (Design › Page format window) |
| Pages | Drillthrough pages (fields, keep all filters, cross-report, back button) | P1 | D | `page.set_type {type: "drillthrough"}` | yes (page tabs, form) |
| Pages | Report page tooltips | P1 | D | `page.set_type {type: "tooltip"}`, `visual.tooltip_page` | yes (page tabs, ribbon, form) |
| Pages | Mobile (phone) layout | P2 | D | `visual.mobile` | yes (ribbon, form) |
| Visuals | Add, move, resize, remove visuals | P0 | D | `visual.add`, `visual.set_position`, `visual.move`, `visual.remove` | yes (drag, handles, arrows, Delete, ribbon, form) |
| Visuals | Bind fields to data roles (role rules checked per type), a new visual from a field | P0 | D | `visual.bind`, `visual.unbind`, `visual.move_field`, `visual.bind_hierarchy` | yes (Data and Build panes, drag and drop) |
| Visuals | Change a visual's type, keeping its fields | P0 | D | `visual.set_type` | yes (Build pane) |
| Visuals | Summarize a field; rename a field for this visual | P1 | D | `visual.set_aggregation`, `visual.rename_field` | yes (Build pane) |
| Visuals | Show value as: percent of grand total, of column, of row | P1 | D | `visual.show_value_as` (PBIR Arithmetic/ScopedEval; percentages from evaluated totals) | yes (Build pane well menu) |
| Visuals | Show items with no data | P1 | D | `visual.show_items_no_data` (role showAll) | yes (Build pane well menu) |
| Visuals | Copy, cut, paste and duplicate visuals (Ctrl+C, Ctrl+X, Ctrl+V), within and across pages | P0 | D | `visual.copy`, `visual.cut`, `visual.paste` (`x`, `y` for the menu's paste at the pointer), `visual.duplicate` (across pages and files; missing fields kept as broken references) | yes (Ctrl+C, Ctrl+X, Ctrl+V, Ctrl+D, menus, Home Paste) |
| Visuals | Charts: bar, column, line, area, combo, ribbon, waterfall, funnel, scatter, pie, donut, treemap | P0 | D | `visual.add {visual_type}` | yes (Build pane type picker) |
| Visuals | Cards, KPI, gauge, table, matrix | P0 | D | `visual.add {visual_type}` | yes (Build pane type picker) |
| Visuals | Slicers: list, dropdown, tiles, range, relative date, button, text | P0 | D | `visual.add {visual_type}`, `visual.format` | yes (Build pane type picker) |
| Visuals | Maps: map, filled map, shape map, Azure Maps | P2 | D | `visual.add {visual_type}` (roles checked; wells and format cards, docs/formats/maps.md), `shape_map.set_map` (a custom TopoJSON or GeoJSON map stored as a `ShapeMap` resource, or `builtin: world_countries`: Natural Earth's countries written as an ordinary custom TopoJSON map; PBIP and PBIR PBIX; a legacy-layout PBIX refuses it on save) | yes (Build pane type picker; Format › Map settings › Add a map type, World countries (Natural Earth)) |
| Visuals | AI visuals: key influencers, decomposition tree, Q&A, smart narrative | P2 | P | `visual.add` (roles checked for the first two only); decomposition trees drawn and expanded (G34), key influencers by BIcraft's own estimate (G33); left: the narrative and Q&A are added but not drawn (closed services, Q&A retired) | yes (Build pane type picker) |
| Visuals | Gantt chart (core visual, preview since October 2026) | P2 | D | `visual.add {visual_type: "ganttChart"}` and `visual.format` on its objects (`bar`, `milestone`, `progress`, `axis`, `row`, columns), the type and objects from the public report theme schema 2.159; its seven wells (`Task`, `StartDate`, `EndDate`, `Progress`, `Category`, `Columns`, `Tooltips`) from a wells test against Desktop 2.159.1231.0; drawn with its task list, bars, milestones, progress, zoom and collapsed categories (`gantt_tests`, `gantt_ui_tests`; not compared with Desktop, G99) ([formats/gantt.md](formats/gantt.md)) | yes (gallery, Build pane wells, Format visual cards) |
| Visuals | Text boxes with formatted text | P0 | D | `textbox.add`, `textbox.set` (runs: font, size, bold, italic, underline, colour, links; alignment, lists; dynamic values) | yes (Insert › Text box, editor in place with its toolbar) |
| Visuals | Buttons, shapes, images, navigators | P1 | D | `button.add` (Desktop's Buttons list, navigators), `visual.set_action` (every action type but Data function; conditional fx destination and tooltip `destination_field` / `tooltip_field`; drillthrough enabled / disabled tooltips), Default / On hover / On press / Disabled / Selected states through `visual.format {state}` drawn by the readers under the pointer, drillthrough buttons disabled without a selected point, `image.add` / `image.set` (stored as a registered resource); page and bookmark navigators applied by the readers, Allow deselection (`view.interact {action: "bookmark_deselect"}`); `shape.add` (23 tile shapes), fill, outline, rotation and text through `visual.format`; [formats/buttons.md](formats/buttons.md) | yes (Insert › Buttons, Shapes, Image; Format › Action with fx and the button or shape style; Format pane cards with Apply settings to: State) |
| Visuals | Group and ungroup visuals | P2 | D | `visual.group`, `visual.ungroup` (groups move and scale their members) | yes (Format tab Arrange) |
| Visuals | Layer order and alignment | P1 | D | `visual.order`, `visual.align`, `page.arrange`, `visual.place` | yes (Format tab Arrange menus, form) |
| Visuals | Custom visuals (.pbiviz import) | P1 | D | `visual.import_custom {path or data}` (a .pbiviz read as hostile input, stored as Desktop stores an embedded visual), `visual.remove_custom`, `report.custom_visuals`; never run: drawn as a placeholder with its icon and name (G80) | yes (Visualizations pane gallery cell with its icon, … › Import a visual from a file, Remove a custom visual; Insert › Import a visual) |
| Visuals | Custom visual projects (pbiviz new / package) | P2 | D | `visual.scaffold` (a project with the data roles and format options chosen), `visual.build` (its TypeScript compiled and bundled with swc, no Node), `visual.pack` (the `.pbiviz` that `visual.import_custom` reads), `bicraft-cli visual new`, `build` and `pack` (M11.30); `visual.export_bicraft_visual` and `bicraft-cli visual export` write BIcraft's own visuals as `.pbiviz` files (M12.5); a packaged visual not yet opened in Desktop | yes (Insert › Visuals › New visual project, Compile a visual, Package a visual, Export a BIcraft visual) |
| Visuals | AppSource visuals (Get more visuals) | P1 | O | — (Microsoft's online store: network and a signed-in service, G80) | – |
| Visuals | Visual calculations | P2 | D | `visual.calculation.add`, `visual.calculation.set` (expression, rename, hide any field), `visual.calculation.remove` (PBIR `NativeVisualCalculation`; axes, resets, window shortcuts, COLLAPSE/EXPAND, ISATLEVEL, RANGE, LOOKUP and the window functions evaluated and checked against the engine on tables, matrices and charts, G71; `visual_calculations`, `viscalc_ui_tests`; Desktop's drawing of the values not compared) | yes (More options › New calculation: edit window with templates, formula bar, Hide switches, fields dragged into the formula, visual matrix) |
| Visuals | Python and R visuals | P2 | O | — (BIcraft never runs scripts) | – |
| Visuals | Sparklines in table and matrix cells (Insert › Add a sparkline) | P2 | D | `visual.add_sparkline` (Y axis, summarization, X axis, line or column, colour, width, markers; at most 5 per visual), `visual.edit_sparkline`, removed by `visual.unbind`: a `SparklineData` projection and an `objects.sparklines` entry (public schemas), evaluated per row (at most 52 points) and drawn in the cell by bicraft_render ([formats/sparklines.md](formats/sparklines.md)); the queryRef, marker bits and sampling checked against Desktop (G106) | yes (Insert › Sparklines › Add a sparkline; a value field's menu in the Build pane › Add a sparkline…, a sparkline's › Edit sparkline…; Format › Sparklines card) |
| Visuals | Analyze a data point: explain an increase or decrease, find where a distribution differs (the visual's context menu, seen in Desktop 2.159.1231.0) | P2 | P | `visual.analyze {page, visual, point, kind?}`: BIcraft's own ranking of the model's columns (the change against the previous point of a date or number axis; the distribution under the point against the other points), not Desktop's algorithm and not compared with it; an answer is added to the page by `visual.add_analysis`; left: Desktop's ranking (G62, [analyze-point.md](dev/analyze-point.md)) | yes (a data point's right-click › Analyze this point, the answer window's list) |
| Formatting | Title, subtitle, background, border, shadow, padding, header | P0 | D | `visual.set_title`, `visual.format` | yes (Format visual General cards, palette form) |
| Formatting | Axes, legend, data labels, gridlines, display units | P0 | D | `visual.axis`, `visual.format` | yes (Format visual cards, palette form) |
| Formatting | Series and category colours, line styles | P0 | D | `visual.series` | yes (Format visual Data colours card, palette form) |
| Formatting | Any format pane property by name, checked against the type's catalog | P1 | D | `visual.format {objects}`, `visual.options` | yes (ribbon, form, JSON) |
| Formatting | Conditional formatting: scales, rules, field value, icons, data bars, web URL | P1 | D | `visual.conditional` | yes (Format visual fx buttons, palette form) |
| Formatting | Analytics lines: constant, average, min, max, median, percentile, trend, forecast, error bars, anomaly detection (BIcraft's estimate), ratio line, symmetry shading | P2 | D | `visual.analytics`; `visual.explain_anomaly` (an anomaly's explanations, BIcraft's own ranking) | yes (Analytics tab, ribbon, form; an anomaly's right-click › Explain the anomaly) |
| Formatting | Small multiples | P2 | D | `visual.small_multiples` | yes (ribbon, form) |
| Formatting | Sort a visual | P1 | D | `visual.set_sort` | yes (menu, form) |
| Formatting | Format painter | P2 | D | `visual.copy_format {page, from, to}` (one undo step; what the December 2015 Desktop post lists: title but its text, data labels but units and decimals, axes but start and end, legend but its text, colours of the same field, borders, backgrounds, slicers; options the target lacks dropped; fields, filters, size and position kept; [formats/format-painter.md](formats/format-painter.md); not compared with a Desktop run) | yes (Home › Format painter toggle: the next click on a visual applies, Esc cancels; no double-click lock, which Microsoft does not document) |
| Formatting | Accessibility: alt text and tab order | P1 | D | `visual.format {alt_text}`, `visual.order` | yes (ribbon, form) |
| Formatting | The Format pane's Data format card (General tab, seen in Desktop 2.159.1231.0) | P2 | D | `visual.set_data_format` (auto, general, whole, decimal, percentage, currency, scientific, date, custom; decimals, thousands separator, currency symbol): the projection's visual-scoped `format` (public PBIR schema; PBIX legacy layout `columnProperties.formatString`), the model unchanged; the values drawn with it ([formats/sparklines.md](formats/sparklines.md)) | yes (Format › General › Data format: Apply settings to, Format, Decimal places, Thousands separator, Currency symbol, Date format, Format code, Apply) |
| Filters | Visual-level filters: basic, advanced, top N, hidden, locked | P0 | D | `visual.filter`, `visual.clear_filters` | yes (Filters pane) |
| Filters | Page-level and report-level filters | P0 | D | `page.filter`, `page.clear_filters`, `report.filter`, `report.clear_filters` (columns; basic, advanced, relative; Top N refused, visual-only as in Desktop) | yes (Filters pane) |
| Filters | Relative date and relative time filtering | P1 | D | `relative` param of `visual.filter`, `page.filter`, `report.filter` (PBIR RelativeDate / RelativeTime) | yes (Filters pane) |
| Filters | Lock and hide filter cards | P1 | D | `*.filter {locked, hidden}` (`isLockedInViewMode` / `isHiddenInViewMode`); readers honour them | yes (card icons) |
| Filters | Filter pane formatting and card order | P2 | D | `page.format_filter_pane {card}` (the pane, available or applied cards: `objects.outspacePane`, `objects.filterCard`; theme defaults; PBIR and legacy layout); `filter.order {sort, field, to}` (`filterSortOrder`, `ordinal`: A to Z, Z to A, custom) | yes (Format tab, nothing selected: Filter pane, Filter cards; Filters pane: drag a card, each section's sort list) |
| Filters | Sync slicers across pages | P1 | D | `slicer.set_sync` (`syncGroup` per slicer), `slicer.sync_list`; the viewers apply them, fields too (`fieldChanges`, 2026-11-18) | yes (Sync slicers pane) |
| Interactions | Edit interactions (filter, highlight, none) | P1 | D | `page.interactions` | yes (Format tab Edit interactions mode, icons on the canvas) |
| Interactions | Bookmarks: create, update, group, bookmark navigator | P1 | D | `bookmark.capture`, `bookmark.update`, `bookmark.group`, `bookmark.ungroup`, `bookmark.rename_group`, `bookmark.set`, `bookmark.remove`, `bookmark.list`, `bookmark.apply`; applied by the readers, the bookmark navigator and Bookmark buttons (`view.interact {action: "bookmark"}`, 2026-11-18); slicer selections captured and restored, navigators drawn in their per-state styles (2026-11-19); drill states not captured (G55) | yes (Bookmarks pane) |
| Interactions | Drill: hierarchies on axes, saved expand state | P2 | D | `visual.bind`, `visual.bind_hierarchy` (hierarchy levels); `view.keep_drill` writes the reader's drill and expansion as Desktop saves them, `visual.expand` edits a matrix's expansion directly (documented, not measured) | yes (Build pane, Visual menu) |
| Themes | Custom theme JSON: install, export, remove | P1 | D | `theme.set`, `theme.import`, `theme.export`, `theme.remove`, `theme.get` | yes (ribbon, form) |
| Themes | Customize the theme: colours, text classes, visual styles | P1 | D | `theme.set_colors`, `theme.set_text_classes`, `theme.set_visual_style`, `theme.customize` (all in one step) | yes (ribbon, form) |
| Themes | Built-in theme gallery | P2 | D | `theme.set {builtin}`: BIcraft's own eight themes (contrast-checked; not Power BI's), installed as a custom theme; Browse for themes (`theme.import`), Customize current theme (the Customize theme dialog, `theme.customize`), Save current theme | yes (Design › Themes gallery with swatches) |
| Report | Report-level measures | P2 | D | `report_measure.add`, `report_measure.set`, `report_measure.remove`, `report_measure.list` | yes (ribbon, form) |
| Report | Report settings (persistent filters, personalization, cross-report drillthrough) | P2 | D | `report.settings {default_interaction, drill_filters_other_visuals, export_data, persistent_filters, personalize_visuals, cross_report_drillthrough, filter_pane_visible, allow_change_filter_types, hide_visual_header, filter_pane_search, …}` (PBIR and legacy layout; every `ExplorationSettings` key has a parameter); the viewer applies the interactions, export data, the Filters pane's visibility, search and filter types and the visual header; persistent filters, personalize visuals and cross-report drillthrough are written, not acted on (G63) | yes (File › Options and settings; the Filters pane's eye; Format tab Interaction settings) |
| Report UI | Data, Build and Filters panes with drag and drop | P0 | D | the commands of the Visuals and Filters rows | yes (panes) |
| Report UI | DAX formula bar: colours, autocomplete, signature help, live check | P0 | D | `measure.set`, `column.set`, `measure.add`, `dax.validate`, `dax.functions` | yes (formula bar) |
| Report UI | Canvas: drag to move, resize handles, multi-select, align and distribute | P0 | D | `visual.move`, `visual.align`, `visual.order`; smart guides, grid snap, arrow nudges, rubber band, Ctrl+A | yes (canvas, Format tab Arrange) |
| Report UI | Format pane: cards per visual type, search, reset to default | P0 | D | `visual.set_title`, `visual.format`, `visual.axis`, `visual.tooltip_page`, `image.set`, `visual.props` (the Build pane's Format visual tab, M11.22); other types and any property through Format visual's form | yes (Build pane Format visual, ribbon Format) |
| Report UI | Analytics pane | P2 | D | `visual.analytics` (the Visualizations pane's Analytics tab, G56) | yes (Analytics tab) |
| Report UI | Conditional formatting dialog (gradient, rules, field value, preview) | P1 | D | `visual.conditional`: the fx buttons' dialog on data colours, table and matrix values and a card's callout (2026-11-18, G54), titles, subtitles, background, border, data labels and a card's category label, a title's text from a field (2026-11-19); 2026-11-20: a table's or matrix's Cell elements card opens the data bars, icons and web URL dialogs; the gradient's numbers, middle colour (diverging) and empty values, Apply to (values, totals), rules with a second condition, Reverse colour order, icon sets, layout and alignment, data bars' colours, axis, direction and Show bar only, and a live preview; rules' Percent bounds and the gradient's Percent and Percentile stops are not offered (no public shape) | yes (Format visual fx buttons, Cell elements, palette, form) |
| Report UI | Edit interactions mode: filter, highlight and none icons on the other visuals | P1 | D | `page.interactions` (one rule per icon click), `report.settings` (cross-filter by default) | yes (Format tab toggle, icons on the canvas) |
| Report UI | Selection pane: layers, show and hide, rename, tab order | P1 | D | `visual.set_hidden`, `visual.rename_group`, `visual.tab_order`, `visual.order`, `visual.group`, `visual.ungroup` | yes (Selection pane, Format tab Arrange) |
| Report UI | Bookmarks pane | P1 | D | `bookmark.capture`, `bookmark.update`, `bookmark.set`, `bookmark.remove`, `bookmark.group`, `bookmark.ungroup`, `bookmark.rename_group`, `bookmark.apply` | yes (Bookmarks pane) |
| Report UI | Sync slicers pane | P1 | D | `slicer.set_sync`, `slicer.sync_list` | yes (Sync slicers pane) |
| Report UI | Visual header in editing: more options, focus mode, sort, show as table | P1 | D | More options (⋯) and right-click menu: `visual.export_data`, Delete, Sort axis (`visual.set_sort`), Focus mode and Show as a table (`view.interact` focus / show_table); the Focus icon in the header | yes (header, menu, Esc) |
| Report UI | Mobile layout view (phone canvas, drag visuals onto it) | P2 | D | `visual.mobile`, `visual.mobile_format`, `visual.props` `layout` | yes (View › Mobile layout, Page visuals pane, drag, handles, Delete, X, Format pane; G72) |
| Report UI | Customize theme dialog | P1 | D | `theme.customize` (one undo step): the dialog of Microsoft Learn's Customize current theme, read from the snapshot's theme: Name and colors (name, theme colours with More colours, sentiment, divergent; Advanced: structural colours), Text (General, Title, Cards and KPIs, Tab headers: family, size, colour), Visuals (background, border, header, tooltips), Page (wallpaper, page background), Filter pane (pane, available and applied cards); not compared with Desktop's dialog run (G73) | yes (Design › Themes › Customize current theme, ribbon, palette) |
| Report UI | View options: gridlines, snap to grid, lock objects, zoom slider, page thumbnails | P2 | D | `page.set_display_option` (View › Page view: Fit to page, Fit to width, Actual size, saved as the page's `displayOption`, PBIR and legacy layout); Gridlines, Snap to grid (moves and resizes) and Lock objects (no move, resize or nudge; selection and menus kept) as window preferences, independent, as Microsoft Learn describes them (the report schema has no property for them); the status bar's zoom: Fit page, Fit width, Actual size, Zoom out, the slider (10–400 %), Zoom in, the percentage; page thumbnails: none, Learn describes none in Desktop, whose pages are tabs below the canvas (the page tabs); Smart guides (on by default) turns snapping to the other visuals and the page, and the guides, off; the grid is drawn under the visuals | yes (View › Page view menu, View › Gridlines, Snap to grid, Smart guides, Lock objects; status bar) |
| Model UI | Diagram: drag cards, drag a column onto another to create a relationship | P1 | D | `diagram.move`, `relationship.add`; double-click `relationship.set`, Delete `relationship.remove` | yes (Model view) |
| Model UI | Model explorer: the semantic model's tree (calculation groups and items, cultures, measures, perspectives, relationships, roles, shared expressions, tables), its menus, calculation items ordered by drag | P2 | D | `calculation_item.set {ordinal}`, `calculation_group.*`, `role.*`, `culture.*`, `expression.*`, `relationship.*`, `perspective.*`, `function.*`, renames and removals; hierarchies with their levels, functions and data sources listed, a search box, each object edited in the Properties pane (`model_explorer_ui_tests`, `the_model_explorer_lists_functions_and_edits_renames_and_scripts_them`) | yes (Model view, Data / Model pane) |
| Model UI | Properties pane: edit one or several selected objects in place | P1 | D | `model.set_properties` (Ctrl+click in the diagram, Ctrl or Shift+click in the Data pane; the shared properties, mixed values blank, one change on all in one undo step: description, display folder, is hidden, format, data category, summarize by, sort by column, storage mode), synonyms of one object (Q&A schema), one object or relationship through `table.set`, `column.set`, `measure.set`, `relationship.set` and renames, a table's key column and row label (`table.set`); left: Is featured table (removed from Desktop in June 2026) | yes (Properties pane) |
| Model UI | Manage relationships dialog with a data preview | P1 | D | `relationship.list` (the list: active box, from, to, cardinality, cross filter), `relationship.add` / `relationship.set` with `check: true` (the review as columns are picked: suggested cardinality and direction from the data, duplicates on the one side, no unique side, many-to-many warning, made inactive when ambiguous), `new_from` / `new_to`, `assume_referential_integrity`, `security_filtering`; `table.rows` for the previews; `relationship.remove`, `relationship.autodetect` | yes (Modeling › Manage relationships, New, Edit, Delete, Autodetect; a double click on a line) |
| Model UI | Manage roles dialog: tables, DAX filter editor, check | P1 | D | Manage security roles (2026-11-20): roles (New, Rename `role.rename`, Delete), Select tables (filtered and hidden marked), Filter data in the default editor (column / condition / value rows, And / Or, written as DAX) or the DAX editor (colours, completion), Check `role.check_filter` (errors and warnings listed, nothing saved), Revert, Save `role.set_filter`; Hide table and columns (`role.set_permission`) | yes (Model explorer, Roles menu › Manage roles, dialog) |
| Model UI | DAX query view as a view: query tabs, editor, results grid, update the model from DEFINE | P1 | D | the DAX query view (`crates/ui/src/dax_query.rs`): query tabs per document (new, rename, duplicate, close; view state), the DAX editor with the formula bar's colours, Run / Ctrl+Enter / F5 through `dax.evaluate`, the results grid with its row count and errors inline; `dax.apply_define` (Update model: Add new measure / Overwrite measure per DEFINE MEASURE, Update model with changes for all, one undo step); the Data pane with insert-on-click and quick queries, Comment (Ctrl+/), Find and replace (`crates/ui/src/dax_query_tools.rs`); Define all measures and Define with references (`dax.define_query`), hierarchies and calculation items, fields dragged into the editor, lenses on their own line; the Data pane's Model tab (the model's objects grouped by kind, their menus running their commands); left in G81 (queries not saved into a PBIX) | yes (the view rail, Analyze › Run DAX query and Update model, the tool bar's Update model with changes, the lenses) |
| Model UI | Editing tools of the DAX query and TMDL editors: format, comment and uncomment, find and replace (their ribbon's Formatting and Editing groups) | P2 | D | both editors' tool bars (`crates/ui/src/dax_query_tools.rs`, view state as typing): Cut, Copy, Paste (the shell's clipboard reader), Comment, Uncomment, Ctrl+/, Find and replace (Ctrl+F, Ctrl+H, match case, whole word, the matches marked), the command palette; Format through `dax.format` in the DAX query view and `tmdl.format` in the TMDL view (BIcraft's TMDL writer's layout) | yes (the DAX query view's and the TMDL view's tool bars) |
| Accessibility | App keyboard navigation and screen readers (chrome, panes, dialogs) | P1 | D | view state (`crates/ui/src/keyboard.rs`, 2026-11-20): Ctrl+F6 / Ctrl+Shift+F6 between the window's sections (ribbon, view rail, formula bar, view, each pane, page tabs, status bar), F6 to the Selection pane, Tab / Shift+Tab inside a section, arrows between controls, Right / Left to unroll and roll the Data pane's tables, Enter / Space; dialogs modal (Tab trapped, Escape closes, the focus returns to the opener); a 2 px focus ring at 4.5:1 in every theme; every control of the views and dialogs named in the AccessKit tree (EN, FR); left in G84 (Alt key tips, Shift+?, Shift+F10, heard with Orca on Linux, not with a Windows or macOS reader); visuals on the canvas: the Reader tools row | yes (shell) |
| Accessibility | High-contrast mode in the app and for reports | P2 | D | view state, no file change: the high-contrast UI theme (7:1 text tokens; the browser follows the system's `forced-colors` / `prefers-contrast`, the desktop does not detect Windows contrast themes) and report pages drawn with a high-contrast palette | yes (the title row's theme menu, View › High-contrast colours) |
| Localisation | App UI languages (Desktop ships 40+) | P2 | P | English, French and five catalogues written by machine (German, Spanish, Japanese, Brazilian Portuguese, Simplified Chinese), each to be read by a native speaker; report text in 70 cultures (M10) | yes (shell) |
| Tools | External tools: launch DAX Studio or Tabular Editor on the open model (local XMLA port) | P2 | M | — (BIcraft exposes CLI and MCP, not an XMLA endpoint) | no |
| Out of scope | Publish to the Power BI service, workspaces, apps, sharing | P0 | O | — (excluded by the task) | – |
| Out of scope | Thin reports on a published semantic model (live connection) | P2 | O | — (needs the service) | – |
| Out of scope | Sign-in, Fabric items, Direct Lake editing, dataflows, datamarts | P2 | O | — (needs the service) | – |
| Out of scope | Scheduled refresh, gateways, deployment pipelines, Git integration | P2 | O | — (service features) | – |
| Out of scope | Copilot and Skills for Fabric | P2 | O | — | – |
| Out of scope | Sensitivity labels | P2 | O | — (needs the service) | – |
| Out of scope | Service-bound items seen in Desktop 2.159.1231.0: metrics (goals), paginated report, Power Apps, Power Automate and ArcGIS visuals; OneLake catalog and Dataverse sources; Copilot's Summarize and Prepare data for AI; Q&A verified answers; the online theme gallery | P2 | O | — (need the service or a sign-in) | – |

## Viewer rows

The app's drill, matrix expand and collapse, drillthrough and report-page tooltip rows (2026-11-06,
M11.19, G51) follow Microsoft Learn's pages: **documented, not measured** in Desktop.

| Area | Feature | Priority | render | web | app |
|---|---|---|---|---|---|
| Visuals | Cards: card, new card, multi-row card | P0 | D | D | D |
| Visuals | KPI and gauge | P0 | D | D | D |
| Visuals | Bar and column charts: clustered, stacked, 100 % | P0 | D | D | D |
| Visuals | Line, area, stacked area, line-and-column combos | P0 | D | D | D |
| Visuals | Pie, donut, treemap, funnel, waterfall | P0 | D | D | D |
| Visuals | Scatter and bubble charts | P1 | D | D | D |
| Visuals | Ribbon chart | P2 | D | P | D |
| Visuals | Table: totals, data bars, icons, URLs, column styles | P0 | D | D | D |
| Visuals | Matrix: subtotals at every level, expand and collapse | P0 | D | D | D |
| Visuals | Slicers, every kind | P0 | D | D | D |
| Visuals | Text boxes, shapes, buttons, images, page navigator | P0 | D | D | D |
| Visuals | Bookmark navigator | P2 | D | M | D |
| Visuals | Maps: map, filled map, shape map, Azure Maps | P1 | P | M | P |
| Visuals | Decomposition tree | P2 | D | M | D |
| Visuals | Key influencers | P2 | P | M | P |
| Visuals | Q&A and smart narrative | P2 | M | M | M |
| Visuals | Gantt chart (preview) | P2 | D | P | D |
| Visuals | Custom visuals (.pbiviz) | P1 | P | M | P |
| Visuals | Python and R visuals | P2 | O | O | O |
| Visuals | Power Apps, Power Automate, paginated report and metrics visuals (service) | P2 | O | O | O |
| Visuals | Small multiples | P2 | D | D | D |
| Visuals | Reference and trend lines, log axes, axis bounds, data labels, legends | P1 | D | D | D |
| Visuals | Conditional formatting: colours, icons, data bars | P1 | D | D | D |
| Page | Theme, page background, wallpaper, visual containers | P0 | D | D | D |
| Page | Numbers and dates in the culture, display units, format strings | P0 | D | D | D |
| Page | Model translations and the language of generated text | P2 | D | D | D |
| Page | Fit to page, fit to width, zoom | P1 | D | P | D |
| Data | Visuals show the model's data (stored data or BIcraft's evaluator) | P0 | D | D | D |
| Data | Every DAX function a measure uses is evaluated (window functions, balances, `GROUPBY` and natural joins since lot 20; `ADDMISSINGITEMS`, `SUBSTITUTEWITHINDEX`, `SAMPLE`, `TOPNSKIP` since 2026-11-20; the `*WEEK` balances, `ADDMISSINGITEMS` subtotals, `TOPNSKIP` ties and `SEARCH`/`CONTAINSSTRING` wildcards since 2026-11-25; visual calculations since 2026-12-13; left: a few refused by name, `ISONORAFTER`, `EARLIER` and `EARLIEST` among them, being listed by a lot of its own) | P1 | P | P | P |
| Data | Report, page and visual filters applied | P0 | D | D | D |
| Data | View as a role (test RLS) | P1 | D | D | D |
| Interactions | Slicer selection: click, Ctrl+click, select all, range, date and text popups | P0 | – | D | D |
| Interactions | Cross-filter and cross-highlight from bars, columns, lines, pies, funnels, treemaps, table rows | P0 | – | D | D |
| Interactions | Point selection in matrices, scatter, waterfall, ribbon, gauges, KPIs, cards, small multiples (the app: all but gauges, KPIs and single cards, which hold no category to select; the HTML viewer: matrices, scatter, waterfall, small multiples) | P1 | – | P | P |
| Interactions | Edit-interactions rules followed (filter, highlight, none) | P1 | – | D | D |
| Interactions | Synced slicers | P1 | – | D | D |
| Interactions | Reader state drawn: dimmed points, highlights, selections | P1 | D | D | D |
| Interactions | Apply all and Clear all slicers buttons | P2 | – | D | D |
| Interactions | Default tooltips | P0 | – | D | D |
| Interactions | Report page tooltips | P1 | – | D | D |
| Interactions | Drill down, drill up, expand to the next level | P0 | – | D | D |
| Interactions | Drillthrough (context menu, button, back) | P1 | – | D | D |
| Interactions | Bookmarks: apply, navigator, bookmark buttons | P1 | – | P | D |
| Interactions | Other button actions: Q&A, web URL | P2 | – | M | P |
| Navigation | Page tabs, hidden pages left out | P0 | – | D | D |
| Navigation | Page navigator, page and back buttons | P0 | – | D | D |
| Reader tools | Filters pane: see and change report, page and visual filters | P0 | – | M | D |
| Reader tools | Focus mode | P1 | – | M | D |
| Reader tools | Spotlight | P2 | – | M | D |
| Reader tools | Show as a table, see records | P1 | – | P | D |
| Reader tools | Sort a visual from its header | P1 | – | M | D |
| Reader tools | Visual header: more options, drill icons | P1 | – | P | D |
| Reader tools | Mobile (phone) layout | P2 | M | M | D |
| Reader tools | Keyboard navigation and screen readers on visuals | P1 | – | P | P |
| Reader tools | High-contrast rendering | P2 | D | P | D |
| Export | Export to PDF | P1 | D | D | D |
| Export | Export a visual's data (CSV, Excel) | P1 | – | D | D |
| Export | Print | P2 | – | M | D |
| Out of scope | Export to PowerPoint, Analyze in Excel (service) | P2 | O | O | O |
| Out of scope | Comments, subscriptions, alerts, personal bookmarks (service) | P2 | O | O | O |
| Out of scope | Automatic page refresh (DirectQuery) | P2 | O | O | O |
| Out of scope | Personalize visuals (service) | P2 | O | O | O |

## Desktop UI inventory

ROADMAP M11.28 and M11.29. Power BI Desktop **2.160.1151.0** (Microsoft Store edition, November
2026, French UI) read as a black box on **2026-12-02**, replacing the 2.159.1231.0 reading of
2026-11-23. Most groups were read on a synthetic multi-table report written by `bicraft-cli run`
(a marked date table, three dimension tables and a fact table, three relationships, six measures,
eleven pages with one visual of each type); a real local report, copied and opened read-only in
an instance of our own, was used only for surfaces the synthetic file cannot show (a display
folder's menu), and neither it nor anything from it is kept. The web views were driven with input
events only (DevTools `Input.dispatchMouseEvent` and `dispatchKeyEvent`) and read from what they
render (the accessibility tree, the rendered elements' boxes, labels and text, screenshots); the
native windows (Options, Get data, About, the Power Query editor) were read from window captures
and driven with mouse, wheel and key messages posted to the window under the point. No script,
network payload or binary of Desktop was read (AGENTS.md §1). The captures stay outside the
repository (§2); only this list is kept, in our own words.

One row per ribbon group, pane, menu, dialog or Options page. **Controls** is the number of
labelled controls counted in that group (**measured**; a split button counts once, a gallery's or
a list's items each; the Options pages and the Get data list were counted on window captures,
±1 a page and ±3 in Get data's long list). **Status** is BIcraft's for the group as a whole, a
judgement against the rows above and a search of `crates/ui` and `crates/engine/src/commands.rs`:
**D** every in-scope control has a done row and a button, **P** some do, **M** none, **O** out of
scope (a closed service, sign-in, links to Microsoft's sites, Desktop's own internals). "(new in
2.160)" marks a control the 2.159 reading did not show on a surface it reached; "(first read)"
marks a surface first reached on 2026-12-02. The last cell holds the checklist row, then the
**service** the controls need in Desktop (**none**: works from the file alone; **closed**: a
proprietary online service, named by family; **open**: a service on open standards; **user's
own**: the user's own data source), then **where BIcraft puts its equivalent** (a ribbon tab ›
group, a context menu, the Power Query editor's own ribbon, the palette) and whether that is
**placed** (where a Desktop user looks for it) or **misplaced**, and, for a P or M group, the
[gap](gaps.md) that tracks what is missing; the reorganisation is proposed in
[Desktop UI placement](#desktop-ui-placement).

Not reached on 2.160: the Format cards of the map, filled map and Azure map visuals (map visuals
are off in Options and need a closed map service), of the R and Python visuals (no scripting
installed) and of the narrative visual (it would not take a selection); the Sync slicers pane with
a slicer selected; the column properties of the model view; the drillthrough and tooltip page
settings of the Format page pane; the DAX query view's quick queries submenu; the calendar editor
of the enhanced time intelligence (a preview feature left off); the paginated report dialog; the
third and later scroll pages of the longest Options pages (counted approximately); the inside of
Publish, Share and sign-in (they need an account).

| Surface | Group and its controls | Controls | Status | Checklist row · service · BIcraft place |
|---|---|---|---|---|
| Report ribbon | Home › Clipboard: paste, cut, copy, format painter | 4 | D | Copy, cut, paste; Format painter · none · Home › Clipboard, also in the visual menu (placed) |
| Report ribbon | Home › Data: get data, Excel workbook, OneLake catalog, SQL Server, enter data, Dataverse, recent sources | 7 | P | Get data; Enter data; Dataverse an entry of Get data (left: recent sources) · user's own; OneLake catalog closed (Microsoft cloud/Fabric), Dataverse closed (Power Platform) · Home › Data (placed) · G58 |
| Report ribbon | Home › Get data menu (first read): the common sources of the File view's list, More, and the switch to the new Power Query experience (new in 2.160) | 13 | P | Get data · user's own; Fabric items closed (Microsoft cloud/Fabric) · Home › Data › Get data (placed) · G58 |
| Report ribbon | Home › Queries: transform data, refresh | 2 | D | Power Query editor; Refresh · none · Home › Queries (placed) |
| Report ribbon | Home › Transform data menu (first read): transform data, data source settings, edit parameters, edit variables | 4 | D | Data source settings; Power Query parameters (variables are a Fabric item) · none; variables closed (Microsoft cloud/Fabric) · Home › Queries, Transform data's menu with Edit parameters (`parameter.set`, 2026-12-11) · G67 |
| Report ribbon | Home › Refresh menu (first read): refresh schema and data, schema only, data only | 3 | D | Refresh (data only; `schema: true` schema and data), Refresh schema (schema only) · user's own · Home › Queries, Refresh's menu (placed) · G130 |
| Report ribbon | Home › Insert: new visual, text box, more visuals | 3 | D | Add visuals; Text boxes; Custom visuals · none · Home › Insert, More visuals on Insert › Visuals (placed) |
| Report ribbon | Home › Calculations: new visual calculation, new measure, quick measure | 3 | D | Visual calculations; Measures; Quick measures · none · Home › Calculations, the visual menu (placed) · G71 |
| Report ribbon | Home › Sensitivity, Share, Copilot: sensitivity label, publish, prepare data for AI, Copilot | 4 | O | Out of scope · closed (Microsoft cloud/Fabric, sign-in/tenant, Copilot/AI service) · none |
| Report ribbon | Insert › Pages: new page | 1 | D | Pages · none · Insert › Pages and the page tabs' + (placed) |
| Report ribbon | Insert › Visuals: new visual, more visuals, visual type menu | 3 | D | Add visuals · none · Insert › Visuals, the Visual tab's Type (placed) |
| Report ribbon | Insert › More visuals menu (first read): from the visual store, from a file | 2 | D | Custom visuals; the store out of scope · closed for the store (visual store), none for a file · Insert › Visuals (placed) |
| Report ribbon | Insert › AI visuals: key influencers, decomposition tree, narrative | 3 | P | AI visuals (P) · none (BIcraft's own estimates); the narrative's summary closed (Copilot/AI service) · the Visual tab's Type (misplaced: no AI visuals group) · G33, G34 |
| Report ribbon | Insert › Power Platform: paginated report, Power Apps, Power Automate | 3 | O | Out of scope · closed (Power Platform, Microsoft cloud/Fabric) · none |
| Report ribbon | Insert › Elements: text box, buttons, shapes, image | 4 | D | Text boxes; Buttons, shapes, images · none · Insert › Elements (placed) |
| Report ribbon | Insert › Buttons menu (first read): ten button kinds, and Navigator (page, bookmark) | 12 | D | Buttons, shapes, images · none · Insert › Elements › Buttons (placed) |
| Report ribbon | Insert › Shapes menu (first read): six rectangles, twelve basic shapes, five arrows | 23 | D | Buttons, shapes, images · none · Insert › Elements › Shapes (placed) |
| Report ribbon | Insert › Sparklines: add a sparkline | 1 | D | Sparklines · none · Insert › Sparklines (placed) · G106 |
| Report ribbon | Modeling › Relationships: manage relationships | 1 | D | Manage relationships dialog · none · Modeling › Relationships (placed) |
| Report ribbon | Modeling › Calculations: new visual calculation, new calculation group, new measure, quick measure, new column, new table | 6 | D | Visual calculations; the rest done · none · Modeling › Calculations, Home › Calculations, the Table tab (placed) · G71 |
| Report ribbon | Modeling › Calendars: mark as date table | 1 | D | Table properties · none · Modeling › Calendars, Table tab › Properties (placed) |
| Report ribbon | Modeling › Page refresh: change detection | 1 | O | Automatic page refresh (DirectQuery) · user's own · none |
| Report ribbon | Modeling › Parameters: new parameter, its menu (numeric range, fields) | 3 | D | Field and what-if parameters · none · Modeling › Parameters (placed) |
| Report ribbon | Modeling › Security: manage roles, view as | 2 | D | Roles; View as a role · none · Modeling › Security (placed) |
| Report ribbon | Modeling › Q&A: Q&A setup, language, linguistic schema | 3 | P | Q&A linguistic schema (P); Q&A retires in February 2027 (Desktop's banner) · none · no Q&A group (misplaced) · G131 |
| Report ribbon | Modeling › Q&A menus (first read): English, Spanish (preview); three linguistic schema items | 5 | P | Q&A linguistic schema (P) · none · no Q&A group (misplaced) · G131 |
| Report ribbon | Design › Themes: current theme, reset to default, four gallery themes, themes menu, online theme gallery, customize, save current theme, import theme | 11 | D | Themes rows (the online gallery out of scope) · none; the gallery closed (visual store) · Design › Themes (placed) |
| Report ribbon | Design › Themes menu (first read): twelve named themes, among them Innovate, Soft dark, Tide and Copilot default (new in 2.160); the older colour themes now palettes | 12 | P | Themes rows: BIcraft offers its own eight themes, Desktop's named themes are Microsoft's · none · Design › Themes › Themes (placed) · G73 |
| Report ribbon | Design › Customize page: page size, page background, wallpaper | 3 | D | Page size; Page background · none · Design › Customize page › Page format (placed) |
| Report ribbon | Design › Help: how to make a theme (link) | 1 | O | Link · closed (Microsoft's site) · none |
| Report ribbon | View › Scale to fit: page view menu (fit to page, fit to width, actual size) | 3 | D | View options · none · View › Page view (placed) |
| Report ribbon | View › Mobile: mobile layout | 1 | D | Mobile layout view · none · View › Mobile layout (placed) |
| Report ribbon | View › Page options: gridlines, snap to grid, lock objects | 3 | D | View options · none · View tab and the canvas (placed) |
| Report ribbon | View › Show panes: filters, bookmarks, selection, performance analyzer, sync slicers | 5 | D | Panes rows; Performance analyzer · none · View › Show panes and the window's pane rails (placed) |
| Report ribbon | Optimize: pause visuals, refresh visuals, optimization presets, performance analyzer, apply-all-slicers button | 5 | D | Optimize ribbon (G60) · none · Optimize (placed) |
| Report ribbon | Optimize › Optimization presets menu (first read): query reduction, interactivity, customize, learn more | 4 | D | Optimize ribbon (G60); the link out of scope · none · Optimize › Optimization presets (placed) |
| Report ribbon | Help: about, guided learning, training videos, documentation, support, blog, community, developers, submit an idea, external tools, samples, consulting services | 12 | O | Links · closed (Microsoft's sites) · none |
| Report ribbon | Help › Samples menu (first read): four sample downloads | 4 | O | Out of scope · closed (Microsoft's samples online) · none |
| Report ribbon | External tools: the registered tools (one installed here) | 1 | M | External tools · none · none · G132 |
| Visual tabs | Format › Interactions: edit interactions, drill filters apply to (the same two tabs on every visual type and element, re-checked) | 2 | D | Edit interactions; Report settings · none · Format tab › Interactions (placed) |
| Visual tabs | Format › Arrange: bring forward, send backward, layer menu, selection, align, group | 6 | D | Layer order and alignment; Group · none · Format tab › Arrange (placed) |
| Visual tabs | Data and drill › Show: visual table, data point table | 2 | D | Show as a table, see records · none · Visual tab › Show, the visual menu (placed) |
| Visual tabs | Data and drill › Interactions: drill filters apply to | 1 | D | Report settings · none · Format tab › Interactions (placed) |
| Visual tabs | Data and drill › Drill actions: drill to next level, expand next level, drill up, drill down, drillthrough | 5 | D | Drill; Drillthrough · none · Visual tab › Drill actions, the visual header and menu (placed) |
| Visual tabs | Data and drill › Data groups: groups | 1 | D | Groups and bins · none · Visual tab › Data groups, Table tab › Groups, the visual menu (placed) |
| Visual tabs | Data and drill › AI: find anomalies | 1 | D | Analytics lines (anomaly detection, BIcraft's own estimate) · none (Desktop's runs locally too) · Visual tab › Format › Analytics lines (placed) |
| Table view | Home ribbon: clipboard (3), data (7), queries (2), relationships, calculations (4), security (2), sensitivity, publish | 21 | P | As the report view's Home and Modeling groups · as those groups · Home and Model tabs (placed) · G58, G71 |
| Table view | Table tools: name, manage relationships, new measure, quick measure, new column, new table, mark as date table (re-checked, the same) | 7 | D | Tables; Measures; Columns · none · Table tab (placed) |
| Table view | Column tools: name, data type, format, currency, decimal places, percent, thousands separator, summarization, data category, sort by column, data groups, manage relationships, new column (re-checked, the same) | 13 | D | Columns rows · none · Table tab › Columns, the column's properties (placed) |
| Table view | Measure tools: name, home table, format, currency, decimal places, percent, thousands separator, data category, new measure, quick measure | 10 | D | Measures rows · none · Measure tab (placed) |
| Table view | Grid: rows with column filters and sort, formula bar, table status line | 3 | D | Data view · none · the Data view (placed) |
| Table view | A column header's menu (first read): sort ascending, sort descending, clear sort, clear filter, clear all filters, copy, new measure, new column, refresh data, edit query, rename, delete, hide, show all, new group | 15 | D | Data view; Columns rows (`header_menu`; Clear all filters 2026-12-23) · none · the Data view's header and the model object menu (placed; some only on the Table tab) · G128 |
| Model view | Home ribbon: clipboard (3), data (7), queries (2), relationships, calculations (measure, column, table, calculation group), parameters, security (2), Q&A (3), sensitivity, publish | 25 | P | As the report view's Home and Modeling groups · as those groups · Home and Model tabs (placed) · G58, G71 |
| Model view | Home › Cards (new in 2.160): three card display options | 3 | D | Model view and properties pane (`diagram.set`, 2026-12-23) · none · the diagram's menu (placed) |
| Model view | Diagram: table cards with columns and measures, layout tabs (all tables, new layout), zoom out, zoom in, reset layout, fit to page | 7 | D | Diagram; Saved layouts · none · the diagram, Model › Layouts (placed) |
| Model view | Properties pane with no selection: database in card headers, related fields when a card is collapsed, pin related fields | 3 | D | Model view and properties pane (`diagram.set`, 2026-12-23) · none · the Properties pane (placed) |
| Model view | Properties of a table (first read): name, description, synonyms, row label, key column, is hidden, storage mode | 7 | D | Table properties (`table.set`: row label and key column too; synonyms through `model.set_properties`) · none · Table tab › Properties (placed) |
| Model view | A table card's menu (first read): new measure, new column, add related tables, select columns, select measures, hide in report view, is hidden, rename, delete, refresh data, edit query, manage relationships, incremental refresh, manage aggregations, mark as date table, collapse, expand | 17 | P | Model view; User-defined aggregations (left on the card: add related tables, select columns, select measures) · none · the model object menu (placed) · G61, G128 |
| Model view | A column's menu (first read) | 12 | P | Columns rows · none · the model object menu (placed) · G61 |
| Model view | A measure's menu (first read) | 9 | P | Measures rows · none · the model object menu (placed) · G61 |
| Model view | A relationship line's menu (first read): delete, properties | 2 | D | Manage relationships dialog · none · the model object menu (placed) |
| Model view | The canvas menu (first read): add related tables, refresh data, three card options, and three more layout items | 8 | P | Diagram · none · the diagram (placed) · G61 |
| Model view | Data pane: Tables and Model tabs, search | 3 | D | Model explorer · none · the model explorer (placed) |
| DAX query view | Ribbon: cut, copy, paste, format, comment, uncomment, find, replace, command palette, Copilot | 10 | D | Editors' tools; Copilot out of scope · none; Copilot closed (Copilot/AI service) · the DAX query editor's own bar (placed) |
| DAX query view | Editor: run, query tabs, new query, results pane, Data pane with Tables and Model tabs, zoom | 6 | D | DAX query view · none · the DAX query editor (placed) |
| DAX query view | Editor: update the model with the changes and their count (new in 2.160); a query tab's menu (new, rename) | 3 | D | DAX query view (`dax.apply_define`) · none · the DAX query editor; also Analyze › DAX (placed) |
| DAX query view | A table's menu in its Data pane (first read), quick queries among them | 15 | D | DAX query view (`daxq.quick_query`, `daxq.column_statistics`) · none · the Data pane's menus (placed) |
| TMDL view | Ribbon: cut, copy, paste, format, find, replace, command palette | 7 | D | Editors' tools · none · the TMDL editor's own bar, Model › TMDL (placed) |
| TMDL view | Editor: apply, preview the changes, problems pane, output pane, script tabs, new script, semantic model tree (cultures, expressions, functions, calculation groups, measures, perspectives, relationships, roles, tables) | 7 | D | TMDL view · none · the TMDL editor, Model › TMDL (placed) |
| TMDL view | The tree's menu (first read): script TMDL to, show all, collapse all, expand all; a script tab's menu: new, rename, close to the right | 7 | D | TMDL view (the tree's menu 2026-12-23: a script tab or the clipboard; a tab's Close to the right 2026-12-23; the tree always shows hidden objects) · none · the tree's menu (placed) · G98 |
| Chrome | View switcher: report, table, model, DAX query, TMDL | 5 | D | Views · none · the view switcher (placed) |
| Chrome | Title bar: save, undo, redo, settings, light and dark theme | 5 | D | Undo and redo; Save · none · the title row (placed) |
| Chrome | Title bar: share, sign in | 2 | O | Out of scope · closed (sign-in/tenant) · none |
| Chrome | Page tabs and status bar: page tabs, new page, previous and next pages, desktop and mobile layout, zoom out, zoom in, zoom level, fit to page | 9 | D | Pages; View options; Mobile layout · none · page tabs and status bar (placed) |
| Menus | A page tab's menu (first read): set as landing page, duplicate, rename, delete, hide, move to | 6 | D | Pages (hide, show, duplicate, move, set as landing page done: `page.set_landing`) · none · the page tab menu (placed) · G129 |
| File view | Home: blank report, recommended, recent files, shared with me, keyword filter, filter menu | 6 | P | New blank file; shared files out of scope · none; shared with me closed (sign-in/tenant) · File (placed) · G132 |
| File view | Open (first read): recent, browse this device, OneDrive, SharePoint, files and folders tabs, pin | 6 | P | Files rows · none; OneDrive and SharePoint closed (Microsoft cloud/Fabric) · File › Open (placed) · G132 |
| File view | Save, save as | 2 | D | Files rows · none · File (placed) |
| File view | Share, publish, sign in | 3 | O | Out of scope · closed (Microsoft cloud/Fabric, sign-in/tenant) · none |
| File view | Get data list: Excel workbook, Power BI semantic models, dataflows, SQL Server, Analysis Services, Text/CSV, web, OData feed, blank query, template apps, more | 11 | P | Get data; Refresh from databases (P) · user's own; semantic models, dataflows and template apps closed (Microsoft cloud/Fabric) · Home › Data › Get data (misplaced: not in File) · G58 |
| File view | Import: Power BI template, visual from a file, visual from the visual store, Excel workbook contents | 4 | P | Open; Custom visuals; the store out of scope; Power Pivot import (P) · none; the store closed (visual store) · File › Import, Insert › Visuals (placed) · G58, G80, G100 |
| File view | Export: PDF (export as a template no longer shown in 2.160) | 1 | D | Export to PDF · none · File › Export (placed) |
| File view | Options and settings: options, data source settings | 2 | D | Options dialog (D: a modal dialog with Desktop's page list, OK and Cancel, 2026-12-14); Data source settings · none · File › Options and settings (both entries), Home › Queries (placed) · G106 |
| File view | About | 1 | D | Licences page · none · File › About (placed) |
| Panes | Visualizations › Build: about 44 visual types (new or changed: goals (preview), Gantt (preview), image, ArcGIS, Power Apps, Power Automate, paginated report; the Q&A visual and the multi-row card left the gallery), all visual types, get more visuals | 46 | P | Visuals rows (AI visuals, Gantt P; service visuals out of scope) · none; ArcGIS, Power Apps, Power Automate, paginated report and goals closed · Build pane gallery, Visual tab › Type (placed) · G33, G34, G99 |
| Panes | Visualizations › Theme tab (new in 2.160): update the theme from this visual, theme settings, colours, text, visual properties, page, filter pane, filter cards | 8 | P | Themes rows (customize the current theme; the pane's Theme tab 2026-12-23, without updating the theme from a visual) · none · Theme tab, Design › Themes › Customize (placed) · G128 |
| Panes | Visualizations › Format page (first read): page information, canvas settings, canvas background, wallpaper | 4 | D | Page size; Page background; Page information · none · the Format pane with no visual, Design › Customize page (placed) |
| Panes | Visualizations › wells of a column chart: X axis, Y axis, legend, small multiples, tooltips, drillthrough fields, cross-report, keep all filters | 8 | D | Bind fields; Drillthrough pages · none · Build pane (placed) |
| Panes | Format › Style presets card (new in 2.160), on every visual | 1 | P | Format pane (the object is written as any other; BIcraft's own presets on tables and matrices 2026-12-23, not Desktop's names) · none · Format pane (placed) · G128 |
| Panes | Format › General cards: properties, title, effects, data format, header icons, tooltips, alt text (table and matrix add action buttons) | 8 | D | Format pane; Data format card · none · Format pane (placed) |
| Panes | Format › Visual cards of a column or bar chart (six kinds, 10 to 12 cards): X axis, Y axis, legend, small multiples, gridlines, zoom slider, columns or bars, data labels, plot area background, among them | 12 | D | Format pane · none · Format pane (placed) |
| Panes | Format › Visual cards of a line, area, stacked area and ribbon chart (first read; 14, 14, 15 and 12 cards) | 55 | D | Format pane · none · Format pane (placed) |
| Panes | Format › Visual cards of the two line and column combos (first read; 15 and 16 cards) | 31 | D | Format pane · none · Format pane (placed) |
| Panes | Format › Visual cards of pie, donut, funnel, treemap, waterfall and scatter (first read; 5, 6, 5, 6, 9 and 9 cards) | 40 | D | Format pane · none · Format pane (placed) |
| Panes | Format › Visual cards of card, multi-row card, KPI and gauge (first read; 3, 4, 5 and 6 cards) | 18 | D | Format pane · none · Format pane (placed) |
| Panes | Format › Visual cards of the new card (first read) | 10 | P | Format pane (from the public catalog, not compared with Desktop) · none · Format pane (placed) · G106 |
| Panes | Format › Visual cards of goals (scorecard, first read) | 7 | O | Out of scope · closed (Microsoft cloud/Fabric) · none |
| Panes | Format › Visual cards of table and matrix (first read; 12 cards each) | 24 | D | Format pane; Conditional formatting · none · Format pane (placed) |
| Panes | Format › Visual cards of slicer and date slicer (first read; 5 cards each) | 10 | D | Format pane; Slicers · none · Format pane (placed) |
| Panes | Format › Visual cards of button, list and input slicers (first read; 9, 13 and 6 cards) | 28 | P | Format pane (from the public catalog, not compared with Desktop) · none · Format pane (placed) · G106 |
| Panes | Format › Visual cards of key influencers and decomposition tree (first read; 4 and 8 cards) | 12 | P | AI visuals (P) · none · Format pane (placed) · G33, G34 |
| Panes | Format › Visual cards of shape map (first read) | 4 | P | Maps (P: Desktop's built-in maps are Microsoft's; BIcraft's own world map) · closed for the built-in maps (map tiles/geocoding) · Format pane (placed) · G92 |
| Panes | Format › Visual cards of the Q&A visual and the paginated report visual (first read; 4 cards each) | 8 | O | Out of scope · closed (Copilot/AI service for Q&A in the service, Microsoft cloud/Fabric) · none |
| Panes | Format › Visual cards of page navigator, bookmark navigator, image, shape and button (first read; 3, 3, 1, 5 and 5 cards) | 17 | D | Buttons, shapes, images · none · Format pane (placed) |
| Panes | Analytics of a column chart: constant line, min, max, average, median, percentile, error bars | 7 | D | Analytics pane · none · Analytics pane (placed) |
| Panes | Analytics of a line chart (first read): those of a column chart and find anomalies | 8 | D | Analytics pane · none (BIcraft's own anomaly estimate) · Analytics pane (placed) |
| Panes | Analytics of a scatter chart (first read): trend, constant X and Y, min, max, average, median, percentile, symmetry shading, ratio line | 10 | D | Analytics pane · none · Analytics pane (placed) |
| Panes | Filters: search, on this visual, on this page, on all pages | 4 | D | Filters rows · none · Filters pane (placed) |
| Panes | Data: search, table tree | 2 | D | Data pane · none · Data pane (placed) |
| Panes | Selection (first read): up, down, show, hide, layer order and tab order tabs | 6 | D | Selection pane · none · Selection pane (placed) |
| Panes | Bookmarks (first read): add, view | 2 | D | Bookmarks · none · Bookmarks pane, View › Bookmarks (placed) |
| Panes | Performance analyzer (first read): start recording, refresh visuals, stop | 3 | D | Performance analyzer · none · Performance analyzer pane (placed) |
| Panes | Quick measure (first read): 27 calculations in six categories | 27 | D | Quick measures (27 kinds) · none; the Copilot hint closed · Home › Calculations › Quick measure (placed) |
| Menus | A visual's context menu: copy, show as table, analyze, group, summarize, new visual calculation, set up a verified answer | 7 | P | Analyze (P, BIcraft's own ranking); Summarize and verified answers out of scope · none; summarize and verified answers closed (Copilot/AI service) · the visual menu (placed) · G62 |
| Menus | A visual's More options: export data, show as table, remove, spotlight, sort by, new visual calculation, set up a verified answer | 7 | P | Visual header; verified answers out of scope · none; verified answers closed (Copilot/AI service) · the visual menu (placed) · G47 |
| Menus | A table's menu in the Data pane: select, new measure, new column, new quick measure, edit query, refresh data, manage relationships, incremental refresh, manage aggregations, rename, delete from model, hide, mark as date table, view hidden, show all, collapse all, expand all | 17 | D | User-defined aggregations; the rest done · none · the model object menu (placed) |
| Menus | A column's menu in the Data pane (first read), create hierarchy and new group among them | 16 | P | Columns rows; Hierarchies; Groups and bins · none · the model object menu, create hierarchy and new group among its items, also on the Table tab (placed) |
| Menus | A measure's menu in the Data pane (first read) | 14 | P | Measures rows · none · the model object menu, the Measure tab (placed) · G127 |
| Menus | A calculated table's menu in the Data pane (first read) | 13 | P | Tables · none · the model object menu (placed) · G127 |
| Menus | A display folder's menu in the Data pane (first read, seen in a real local report) | 7 | P | Display folders · none · the model object menu (placed) · G128 |
| Dialogs | Manage relationships (first read): new, autodetect, edit, delete, filter by cardinality and direction, four sortable columns each with its menu, select all, a check box and a menu (edit, delete, make active or inactive) per row, close | 15 | P | Manage relationships dialog (filters, column sort and a row menu 2026-12-23; left: rows selected together, select all) · none · Model › Relationships (placed) · G128 |
| Dialogs | New or edit relationship (first read): back, the from table and its preview, the to table and its preview, cardinality, cross filter direction, make active, assume referential integrity, save, cancel | 11 | D | Manage relationships dialog · none · Model › Relationships › New (placed) |
| Dialogs | Manage security roles: roles, new, tables, rules, switch to the DAX editor, clear, delete, group, ungroup, save, close | 11 | D | Manage roles dialog · none · Model › Security (placed) |
| Dialogs | Q&A setup (first read): get started, synonyms, relationships, teach Q&A, review questions, suggest questions | 6 | P | Q&A linguistic schema (P) · none in Desktop; reviewing questions closed (Microsoft cloud/Fabric) · none (misplaced: no Q&A group) · G131 |
| Dialogs | Numeric range parameter (first read): name, data type, minimum, maximum, increment, default, add a slicer, create, cancel | 9 | D | Field and what-if parameters · none · Model › Parameters › Numeric range (placed) |
| Dialogs | Fields parameter (first read): name, search, field tree, add a slicer | 4 | D | Field and what-if parameters · none · Model › Parameters › Fields (placed) |
| Dialogs | Manage aggregations (first read): aggregation table, precedence, summarization per column, detail table, detail column, clear, apply all, cancel | 8 | D | User-defined aggregations · none · a table's menu › Manage aggregations (placed) |
| Dialogs | Incremental refresh (first read): table, on or off (off until RangeStart and RangeEnd exist), apply, cancel | 4 | D | Incremental refresh policy · none · the model object menu (placed) |
| Dialogs | Mark as date table (first read): on or off, date column, save, cancel | 4 | D | Table properties · none · Modeling › Calendars, Table tab › Properties (placed) |
| Dialogs | New calculation group (first read): the prompt about discouraging implicit measures; an item's name, formula and dynamic format string | 4 | D | Calculation groups · none · Model › Calculation groups (placed) |
| Dialogs | Mobile layout (first read): page visuals pane, optimize the layout, filter page visuals, clear visuals, optimize the page for mobile | 5 | P | Mobile layout view · none · View › Mobile layout (placed) · G72 |
| Dialogs | About (first read): version, copy diagnostics, privacy statement | 3 | D | Licences page · none; the statement a link to Microsoft's site · File › About (placed) · G132 |
| Dialogs | Options › Global: data load, Power Query editor, DirectQuery, R scripting, Python scripting, security, privacy, regional settings, updates, usage data, diagnostics, preview features, save and recover, report settings, Copilot | 15 | P | Options dialog (P) · none · File › Options (placed) · G106 |
| Dialogs | Options › Global › Data load (first read): type detection (3), background data (3), parallel loading (2), auto date/time, value filter behaviour independent in new files (new in 2.160), data cache (3), Q&A cache (3), folded artifacts cache | 17 | P | Options dialog (P: auto date/time and type detection; caches are Desktop's own) · none · File › Options (placed) · G106 |
| Dialogs | Options › Global › Power Query editor (first read): query settings pane, formula bar, monospaced, show whitespace, always allow parameters, M IntelliSense | 6 | P | Power Query editor (its View tab; left: always allow parameters) · none · Power Query editor › View (misplaced: not in Options) · G128 |
| Dialogs | Options › Global › DirectQuery (first read): SAP HANA as relational | 1 | M | DirectQuery · user's own · none · G21 |
| Dialogs | Options › Global › R scripting and Python scripting (first read): home folders, IDE, detected installs | 9 | O | Python and R (BIcraft never runs scripts) · none · none |
| Dialogs | Options › Global › Security (first read): native query approval, certificate revocation (3), web preview warning, data extensions (2), desktop bridge for external tools (new in 2.160), custom visual warning, ArcGIS, map visuals, authentication browser, protection rights cache, new connection experience, approved AD FS services | 15 | P | Options dialog (P: native query approval and data extensions are BIcraft's own allow lists) · none; ArcGIS and map visuals closed (map tiles/geocoding), AD FS and protection closed (sign-in/tenant) · File › Options (placed) · G106 |
| Dialogs | Options › Global › Privacy (first read): always combine, combine by each file's levels, always ignore | 3 | P | Privacy levels (applied; each file's choice, no global one) · none · File › Options (placed) · G106 |
| Dialogs | Options › Global › Regional settings (first read): application language, model language, query step names, DAX separators | 4 | P | Localisation rows · none · File › Options, View › Language (placed) · G106 |
| Dialogs | Options › Global › Updates and Usage data (first read) | 2 | O | Out of scope · closed (Microsoft's update and telemetry services) · none |
| Dialogs | Options › Global › Diagnostics (first read): tracing, bypass the geocoding cache, crash dumps, open the traces folder, clear traces, collect diagnostics, version, query diagnostics options | 9 | O | Desktop's own traces (BIcraft's query diagnostics have their own row) · none; geocoding closed (map tiles/geocoding) · none |
| Dialogs | Options › Global › Preview features (first read): 27 switches, among them enhanced DAX time intelligence (calendars), user-context-aware calculated columns, reloading external changes to a PBIP, the new Power Query experience, Gantt, exporting queries from the editor, an Outlook connector | 27 | O | Desktop's own switches; the features have their own rows · none · none |
| Dialogs | Options › Global › Save and recover (first read): auto-recovery, its interval and folder, save automatically, recovery files | 8 | P | Auto-recovery (G56); Save automatically · none · File › Options (placed) · G128 |
| Dialogs | Options › Global › Report settings (first read): smart guides, page alignment (2), expand the format pane's subcategories, start screen, appearance, copy object names on right-click | 7 | P | Options dialog (P) · none · File › Options, the window settings (placed) · G128 |
| Dialogs | Options › Global › Copilot (first read) | 1 | O | Out of scope · closed (Copilot/AI service) · none |
| Dialogs | Options › Current file: data load, regional settings, privacy, auto recovery, semantic model settings, query reduction, report settings | 7 | P | Options dialog (P) · none · File › Options (placed) · G106 |
| Dialogs | Options › Current file › Data load (first read): type detection, relationships on load (3), auto date/time, background data, parallel loading (3 and a custom value), Q&A (2) | 12 | P | Options dialog (P: auto date/time, type detection, relationships on load (import from sources, update on refresh, autodetect; projects), parallel loading (projects)) · none · File › Options (placed) · G106 |
| Dialogs | Options › Current file › Regional settings (first read): import locale, default locale for format strings and its display units none by default (new in 2.160) | 3 | P | Localisation rows (the model culture done; the locale and display units none written by `report.settings`, their effect on the drawing not compared with Desktop) · none · File › Options (placed) · G106 |
| Dialogs | Options › Current file › Privacy, Auto recovery, Semantic model settings (first read): privacy levels (2), auto recovery, SAP variables, prevent DirectQuery connections | 5 | P | Privacy levels, Auto recovery; Semantic model options (no SAP variables or DirectQuery switch) · none · File › Options (placed) · G106 |
| Dialogs | Options › Current file › Query reduction (first read) | 5 | D | Query reduction · none · File › Options, Optimize (placed) |
| Dialogs | Options › Current file › Report settings (first read): persistent filters, hide the visual header, modern header, cross-filter by default, export data (3), filter type change, filter search, cross-report drillthrough, personalize, develop a visual, auto-scaled tooltips (preview), default summaries, query limit simulation, field parameters keep the hierarchy level | 16 | P | Report settings (G63: every key written, the field parameter levels and query limit among them; personalize closed) · none; personalize closed (Microsoft cloud/Fabric) · File › Options (placed) · G63 |
| Dialogs | Get data: search, eight categories (all, file, database, Microsoft Fabric, Power Platform, Azure, online services, other), certified connectors, template apps, connect, cancel | 13 | P | Get data; Refresh from databases (P) · user's own; Fabric, Power Platform and template apps closed · Home › Data › Get data (placed) · G58 |
| Dialogs | Get data › files BIcraft reads (first read): Excel workbook, Text/CSV, XML, JSON, Parquet, folder, SharePoint folder | 7 | D | Get data (each has an entry; the XML Navigator's M not compared with Desktop) · user's own · Home › Data › Get data (placed) · G58 |
| Dialogs | Get data › PDF files (first read) | 1 | D | Get data (a PDF's pages and tables, `the_pdf_entry_lists_pages_and_tables_and_loads_one`) · user's own · Home › Data › Get data (placed) |
| Dialogs | Get data › databases BIcraft runs (first read): SQL Server, PostgreSQL, Snowflake | 3 | D | Refresh from databases (an entry each) · user's own · Home › Data › Get data (placed) · G58 |
| Dialogs | Get data › other databases with an entry (first read): Access, Analysis Services, Oracle, Db2, Informix, Netezza, MySQL, SAP HANA, Redshift, Impala, two BigQuery, Vertica, AtScale | 14 | P | Refresh from databases (`get_data_*_ui_tests`; test servers, not real ones) · user's own · Home › Data › Get data (placed) · G58, G69 |
| Dialogs | Get data › databases without one (first read): Sybase, Teradata, two SAP BW, Essbase | 5 | M | Refresh from databases · user's own · none · G21 |
| Dialogs | Get data › Microsoft Fabric (first read): semantic models, dataflows, datamarts, warehouses, lakehouses, KQL databases, SQL databases, warehouse snapshots | 8 | O | Out of scope · closed (Microsoft cloud/Fabric) · none |
| Dialogs | Get data › Azure (first read): SQL database, Synapse, Analysis Services, Database for PostgreSQL, Blob and Table storage, Cosmos DB, Data Explorer, Data Lake Storage, HDInsight and the like | 13 | O | Out of scope · closed (Azure services) · none |
| Dialogs | Get data › web sources BIcraft runs (first read): web, OData feed, SharePoint list, blank query | 4 | D | Get data; web and OData · open (a plain URL) or user's own · Home › Data › Get data (placed) |
| Dialogs | Get data › other online services and third-party connectors with an entry (Salesforce, Dataverse, Business Central, Google Sheets and Analytics, Spark, Databricks, ClickHouse, Exasol, Starburst, Athena, S3, OpenSearch, FHIR, Smartsheet, ODBC and OLE DB over mapped drivers, scripts…; about 36, counted in `Source::ALL` 2026-12-23) | 36 | P | Get data (test servers, not real ones) · user's own, open or closed (Microsoft's online services) · Home › Data › Get data (placed) · G58, G21 |
| Dialogs | Get data › the rest of that list, without an entry | 120 | M | Get data; G21 · user's own or closed · none · G21 |
| Power Query | Home › Close and New query: close and apply, new source, recent sources, enter data | 4 | D | Power Query editor; Get data · none · Power Query editor › Home (placed) |
| Power Query | Home › Data sources and Parameters: data source settings, manage parameters | 2 | D | Data source settings; Power Query parameters · none · Power Query editor › Home (placed) |
| Power Query | Home › Output data: export the query's results | 1 | D | Export a query's results · none · Power Query editor › Home (placed) |
| Power Query | Home › Query: refresh preview, properties, advanced editor, manage | 4 | D | Power Query editor; Advanced editor · none · Power Query editor › Home (placed) |
| Power Query | Home › Manage columns, Reduce rows, Sort: choose columns, remove columns, keep rows, remove rows, sort ascending, sort descending | 6 | D | Editor's other transforms (keep and remove rows) · none · Power Query editor › Home (placed) |
| Power Query | Home › Transform: split column, group by, data type, use first row as headers, replace values | 5 | D | Power Query editor · none · Power Query editor › Home (placed) |
| Power Query | Home › Combine: merge queries, append queries, combine files (the right end of the tab, re-checked: nothing after it) | 3 | D | Editor's other transforms (combine files: `query.combine_files`) · none · Power Query editor › Home (placed) · G67 |
| Power Query | Transform › Table: group by, use first row as headers, transpose, reverse rows, count rows | 5 | D | Editor's other transforms (count rows 2026-12-23) · none · Power Query editor › Transform (placed) · G67 |
| Power Query | Transform › Any column: data type, detect data type, rename, replace values, fill, pivot, unpivot, move, convert to list | 9 | D | Editor's other transforms (`query.detect_types`, `to_list` 2026-12-23) · none · Power Query editor › Transform (placed) · G67 |
| Power Query | Transform › Text column: split column, format, merge columns, extract, parse | 5 | P | Editor's other transforms (Split by delimiter, number of characters, positions and case; left: split into rows) · none · Power Query editor › Transform (placed) · G67 |
| Power Query | Transform › Number column: statistics, standard, scientific, trigonometry, rounding, information | 6 | D | Editor's other transforms · none · Power Query editor › Transform (placed) |
| Power Query | Transform › Date and time column: date, time, duration | 3 | D | Editor's other transforms · none · Power Query editor › Transform (placed) |
| Power Query | Transform › Scripts: run an R script, run a Python script | 2 | O | Python and R (BIcraft never runs scripts) · none · none |
| Power Query | Add column › General: column from examples, custom column, invoke a custom function, conditional column, index column, duplicate column | 6 | D | Editor's other transforms (column from examples: BIcraft's own search, `query.column_from_examples`; `invoke_function`, both since 2026-12-23) · none · Power Query editor › Add column (placed) |
| Power Query | Add column › From text, from number, from date and time: format, merge, extract, parse; statistics, standard, scientific, trigonometry, rounding, information; date, time, duration | 13 | D | Editor's other transforms (Parse › XML done; the Standard menu over several columns since 2026-12-23, `column_arithmetic`) · none · Power Query editor › Add column (placed) |
| Power Query | View: query settings, formula bar, monospaced, show whitespace, column quality, column distribution, column profile, always allow parameters, go to column, advanced editor, query dependencies | 11 | P | Data profiling; Query dependencies; Advanced editor; Go to column 2026-12-23 (left: hide the settings pane or the formula bar, monospaced, whitespace, always allow parameters) · none · Power Query editor › View (placed) · G67 |
| Power Query | Tools: diagnose step, start diagnostics, stop diagnostics, diagnostic options | 4 | P | Query diagnostics (start and stop over a session since 2026-12-23, `query.start_diagnostics`, `query.stop_diagnostics`; no diagnostic options) · none · Power Query editor › Tools (placed) and the step menu · G67 |
| Power Query | Help (first read): guided learning, documentation, training videos, support, about; blog, community, developers, samples, community galleries, submit an idea | 11 | O | Links · closed (Microsoft's sites) · none |
| Power Query | Panes: queries list, formula bar, data grid with column type icons, query settings (name, all properties, applied steps), status bar | 5 | D | Power Query editor · none · Power Query editor (placed) |
| Power Query | A query's menu in the queries list (first read): copy, paste, delete, rename, enable load, include in report refresh, duplicate, reference, move to group, move up, move down, create function, convert to parameter, advanced editor, properties | 15 | D | Power Query editor; query groups; Include in report refresh (`excludeFromModelRefresh`) · none · the queries list and its menu (placed) · G67, G130 |
| Power Query | A column header's menu (first read): copy, remove, remove other columns, duplicate, add column from examples, remove duplicates, remove errors, change type, transform, replace values, replace errors, group by, fill, unpivot columns, unpivot other columns, unpivot only selected columns, rename, move, drill down, add as new query | 20 | P | Editor's other transforms (detect type, replace errors, move, drill down, add as new query, add column from examples 2026-12-23; left: copy) · none · the editor's column header menu (placed) · G67 |
| Power Query | An applied step's menu (first read): edit settings, rename, delete, delete until end, insert step after, move before, move after, extract previous, view native query, diagnose, properties | 11 | D | Power Query editor · none · the step menu (Delete until end, Move up and Move down, Extract previous and Properties since 2026-12-18); native query and diagnose also on the editor's Tools tab (placed) |

**Service summary (2026-12-02, measured from the rows above).** Of the 1615 controls read,
1114 sit in groups that need **no service** (the Table and Model views' Home ribbons, 46, counted
with them); 88 in groups that only exist through a **closed** service, all O; 35 in groups on the
**user's own** sources and 4 on an **open** one; 374 in groups that mix (most of them the Get data
list's 156 other connectors, the Data pane's and visuals' menus with a Copilot entry, and
Security's map and sign-in options). The controls tied to a **closed** service are the Copilot entries (Home, DAX query view, Options, the visual menu's
summarize and verified answer), sign-in, share and publish, the Fabric, Azure and Microsoft
online-service connectors, OneLake and Dataverse, the visual store, the Power Platform visuals and
goals, the map visuals' tiles and geocoding, the samples and every help link; all are **O**, and
BIcraft does not reach for any of them. Where Desktop ties a feature that BIcraft covers to a
closed or Desktop-internal service, BIcraft avoids the service:

- **Anomalies, Analyze and key influencers**: BIcraft's own local estimates (no AI service).
- **Maps**: a shape map draws BIcraft's own bundled Natural Earth world map; map, filled map and
  Azure map draw bubbles and country outlines offline. Place names need geocoding, which BIcraft
  does not do: an equivalent would need an offline gazetteer or an open geocoder (OSM-style).
- **Themes**: BIcraft's eight built-in themes are its own; the online theme gallery stays O.
- **Custom visuals**: a `.pbiviz` file imports offline; the visual store stays O.
- **Q&A**: the linguistic schema is a file part BIcraft keeps; answering questions is not done,
  and Desktop retires Q&A in February 2027.

The **open** services are a plain URL (web, OData) and ODBC or OLE DB; the **user's own**
sources are the databases and files.

## Desktop UI placement

Where BIcraft's ribbon tabs put what Desktop users look for (docs/agents/commands-ui.md). Read on `main`
at 0911d13d (321 commands, 191 on ribbon tabs, 53 in menus, 79 in the palette only; the Data tab
held 31), then reorganised by G127 on 2026-12-02: the counts are now 324 commands, 153 on ribbon
tabs (File included), 55 in context menus, 14 in the Power Query editor window and 102 in the palette only
(**measured** from docs/agents/commands-ui.md on `feat/g127-ribbon`). The rule: every command stays
reachable, the palette included; only actions a user looks for get a visible button, at the place
a Desktop user would look ("Interoperability first" in [gaps.md](gaps.md): a placement difference
changes no file or result).

**BIcraft's tabs and the Desktop surfaces they correspond to.**

- **File**: Desktop's File view (open, save, export, import, options, about); compare, convert,
  redact and the text form are BIcraft's own.
- **Title row**: Desktop's title bar (save, undo, redo, settings, light and dark theme); high
  contrast in the theme's menu and History in Undo's are BIcraft's own.
- **Home**: Desktop's Home, in its order (Clipboard, Data, Queries, Insert, Calculations), then
  Open in Desktop; placed. Transform data's menu holds Data source settings, Change sources
  (`sources.rebase`) and Edit parameters, Refresh's menu Refresh schema.
- **Insert**: Desktop's Insert (Pages, Visuals, Elements, Sparklines); the visual project tools
  (scaffold, build, pack) are BIcraft's own, one menu at the end.
- **Modeling** (registry `model`): Desktop's Modeling tab (Relationships, Calculations, Calendars'
  Mark as date table, Parameters, Security) and, on a thin report, its report measures; the
  Translations and Value styles menus are BIcraft's own.
- **The Report tab is gone** (Desktop has none, 2026-12-23): New visual is on Insert and Home, the
  filters in the Filters pane, Previous and Next page in the status bar, the Spec tools in File ›
  Export and the palette.
- **Design**: Desktop's Design tab: Themes (the gallery, browse, save, reset, colours, text
  classes, visual styles, customize) and Customize page (Page format: size, background,
  wallpaper).
- **Analyze**: BIcraft's own (the Problems pane, best practices, usage, storage, VPAX, tests), and
  last **BIcraft deployment**: the
  stored data file (`file.set_cache_abf`) and the environment profiles (`env.apply`, `env.check`),
  BIcraft's own.
- **View**: Desktop's View (page view, mobile, page options, Show panes' five panes); the reading
  views, language, as-of date and DirectQuery preview are BIcraft's own.
- **Optimize**: Desktop's Optimize; placed. The DAX engine group (cache, aggregations, memory) is
  BIcraft's own.
- **Format, Visual, Table, Measure (contextual)**: Desktop's Format (Interactions, Arrange) and
  Data/Drill contextual tabs, Table tools and Column tools, Measure tools; placed. In the Data view the Table tab appears with the
  table shown (its Table tools) and adds the Column tools when a column is selected.
- **The Data tab is gone.** The view rail shows the Data view; Home and the Table tab are its
  ribbon, as in Desktop.

**What landed (G127, 2026-12-02).** Each command that was on a ribbon tab is one of three kinds:

- **(a)** a user action Desktop users look for: on the ribbon or in a menu, at Desktop's place;
- **(b)** already done by an interaction in the UI: the palette only. `m.complete`,
  `m.signature`, `m.hover` (the M editor completes, shows signatures and names as you type,
  `crates/ui/src/m_box.rs`), `m.validate` (the editor checks M when a step is applied),
  `query.edit_step` (the step's gear and rename), `query.preview` (the editor's and the Data
  view's previews), `dax.validate`, `dax.validate_query` (the formula bar and the DAX query
  editor check as you type). Each interaction was checked in the UI before the move.
- **(c)** an agent or automation primitive: the palette only. `query.steps`, `query.apply_step`,
  `expression.add`, `expression.set`, `table.set_data`, `sources.list`, `env.list`,
  `report_measure.list`, `translation.list`, `theme.get`, `visual.fix_query_refs`,
  `report.rebind`, `report.remove_reference`. `partition.set`, listed here by the proposal, went
  to the table's menu with the other partition commands instead.

Kind (a), moved to Desktop's place:

- **The Power Query editor window** (the registry's `query_editor` place, its own ribbon and
  menus; out of the main ribbon): `m.format` (Format next to the formula bar and in the Advanced
  editor), `query.new` (the queries list's New query, Duplicate, Reference), `query.export`
  (Home › Export results), `query.profile` and `query.dependencies` (View), `query.native` and
  `query.diagnose` (a new **Tools** tab on the selected step, and the step's menu),
  `query.rename`, `query.set_group`, `query.set_load`, `query_group.add`, `query_group.rename`,
  `query_group.remove`, `query_group.order` (the queries list, its menus and drag and drop).
- **Home › Queries**: `sources.rebase` (Change sources), beside Data source settings (both in
  Transform data's menu since 2026-12-23).
- **A table's menu** (Data pane, model diagram): `partition.add`, `partition.set`,
  `partition.remove` (BIcraft's own: Desktop shows no partitions).
- **A column's menu** (Data pane): create hierarchy (`hierarchy.add`) and new group
  (`column.group`), also on the Table tab.
- **Modeling › Calendars**: Mark as date table (`table.set`'s form with the date category), also
  on the Table tab › Properties.
- **Design**: `theme.*` (from View) and `page.format` (from the former Report tab).
- **Analyze › BIcraft deployment**: `file.set_cache_abf`, `env.apply`, `env.check` (from the
  Data tab), labelled as BIcraft's own.

**Left** (G127, P3): Edit parameters in Home's Transform data menu (parameters are edited in the
Power Query editor only), and the measure's and calculated table's menus of the Data pane, whose
items the 2.160 reading marked partial.

## Revision history

| Date | Change | Summary |
|---|---|---|
| 2026-12-23 | major | Every row marked partial or missing read again against the code and its tests, branch `claude/parity-ledger`: 7 authoring rows, the app's Gantt, two rows of `bicraft-cli render`, six of the HTML viewer (whose drill, drillthrough and page tooltips had landed) and the menus, Power Query and Get data groups of the inventory raised with their evidence; the connector lists split into those with an entry and those without; six Power Query groups raised by the items added the same day (G67). Nothing was read in Desktop |
| 2026-12-23 | minor | The ribbon and the title row at Desktop's places (interface audit, findings 8, 9, 12, 16 and 21): Save, Undo, Redo and Settings in the title row, Home and Modeling in Desktop's order, View › Show panes, the drill actions and data groups on the Visual tab, the Report tab removed; the placement rows updated |
| 2026-12-02 | minor | Viewer rows that had stayed behind the code: Gantt chart (G99) partial for `bicraft-cli render` and the app, which draw it since 2026-11-23 (task list, bars, milestones, progress, date axis, tooltips and cross-filtering; not compared with Desktop), still not drawn by the HTML viewer; the HTML viewer's Export to PDF and Export data done (G53, 2026-12-01) and its high contrast partial (on `bicraft-cli view`, not on `bicraft-cli serve`, G73) |
| 2026-12-02 | minor | G127: the ribbon reorganised to Desktop's places: the Data tab removed (the Power Query commands in the editor's own ribbon, queries list and a new Tools tab; partitions on a table's menu; BIcraft's stored data and environments on Analyze › BIcraft deployment), a Design tab (themes, page format), Mark as date table on Modeling › Calendars, New page on Insert, create hierarchy and new group on a column's menu; 21 commands run by an interaction or meant for agents moved to the palette only; the placement rows updated |
| 2026-12-02 | major | M11.28, M11.29: Desktop 2.160.1151.0 (Store) read as a black box on a synthetic multi-table report: the Desktop UI inventory rewritten (Manage relationships, every visual type's Format cards, the inside of each Options page, the whole Get data list, the Power Query editor's Help tab and menus, the right-click menus and dialogs first read), with the service each group needs and where BIcraft places it; the Desktop UI placement section and its proposed reorganisation (G127) |
| 2026-12-01 | minor | G106: the TMDL view's Format (`tmdl.format`), Options' Data load, Privacy, Semantic model and global pages (the options BIcraft does not apply listed with the reason), the Data format card's currency (30) and date (24) lists; G63: every report `settings` key has a parameter, the viewer hides a reader's visual header and the Filters pane's search box when the report says so |
| 2026-11-30 | minor | G106: Power Query Statistics (Transform and Add column) and Parse › JSON, the DAX query and TMDL editors' shared editing tools (cut, copy, paste, comment, uncomment, find and replace, command palette), Options › Regional settings (the model culture) and Save automatically on the Options page; the editors' tools row partial, the Transform › Number column and DAX query view ribbon inventory rows done |
| 2026-11-23 | minor | G106: the Data format card done (`visual.set_data_format`, the projection's visual-scoped `format`), sparklines partial (`visual.add_sparkline`, `visual.edit_sparkline`, evaluated per row and drawn in the cell; the queryRef spelling and marker bits not checked against Desktop); the Insert › Sparklines and General cards inventory rows follow |
| 2026-11-23 | major | M11.28, M11.29: Desktop 2.159.1231.0 (Store) read as a black box; the Desktop UI inventory section (one row per ribbon group, pane, menu and dialog, with its controls counted) and its ledger in the summary; 8 authoring rows added (Power Query transforms and Output data, the Options dialog, sparklines, Analyze, the Data format card, the editors' tools, service-bound items out of scope) |
| 2026-11-20 | minor | Maps (G92), real geography: bundled Natural Earth country outlines under map, filled map and Azure Maps drawings, country names and ISO codes placed offline (filled maps fill them), the built-in World countries (Natural Earth) shape map written as an ordinary custom TopoJSON map; the viewer row stays partial (other places need geocoding, no tiles, web not done) |
| 2026-11-20 | minor | Maps (G92): the viewer row partial (render and app: bubbles at latitude and longitude drawn offline, a shape map's custom map with saturation, legend, tooltips and cross-filtering; place names need geocoding and built-in shape maps are Microsoft's: placeholders; web not done); `shape_map.set_map` on the authoring row |
| 2026-11-19 | minor | Custom visuals (G80): .pbiviz import and removal done; AppSource split into its own row, out of scope; the viewer row partial (render and app: a placeholder with the package's icon) |
| 2026-11-18 | minor | Lot 18 part 2 (G61): saved diagram layouts done (layout tabs); one Model UI row added (Model explorer, partial) |
| 2026-11-05 | major | Gap review (target-app-parity.md "Gap review 2026-11-05"): rows rescored against `main` at ccb96e3 (buttons since M11, Filters pane, formula bar, decomposition tree, matrix expansion); 39 authoring rows (one out of scope) and 7 viewer rows (two out of scope; AI visuals split in three) added (Report UI, Model UI, Power Query depth, storage, accessibility, localisation, tools, service exclusions) |
| 2026-11-04 | major | First checklist (M11.7): 97 authoring rows and 55 viewer rows scored against `main` at 132b199 |
