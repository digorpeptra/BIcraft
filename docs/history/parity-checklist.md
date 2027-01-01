# The former page of the parity checklist

Its rows are in [where BIcraft stands](../standing.md). This is the rest of it, as it was on 2026-12-31, then the former text of `docs/standing.md`.

## The checklist

> **Generated:** 2026-11-05 (summary by `cargo xtask parity`; rows scored against `main` at
> ccb96e3, gap review; rows touched since by each lot, last rescored 2026-11-18 on `main` at 816a4cb) · **Target:** Power BI Desktop as Microsoft Learn describes it (November 2026); since
> 2026-11-23 also as Desktop 2.159.1231.0 (Store) shows it, read as a black box
> ([Desktop UI inventory](#desktop-ui-inventory), M11.28)

The row-by-row checklist behind the breadth numbers of
[target-app-parity.md](target-app-parity.md). Two axes, scored separately:

- **Authoring**: what a report author does in Desktop (model, Power Query, report, files). Status
  is BIcraft's, through its engine commands (CLI, MCP, `batch`); **Button** says whether the
  BIcraft app (one egui UI, desktop and browser) reaches it and how. Since M11 every command has
  a button ([ROADMAP.md](../../ROADMAP.md) M11.3), most of them through the generic parameters form.
- **Viewer**: what Desktop's reading view shows and lets a reader do, for three surfaces:
  **render** = `bicraft-cli render` / `report.render` (PNG), **web** = the older HTML
  viewer (`crates/view/src/page.html`, `bicraft-cli view --ui html` since 2026-12-23, removed in the
  next version), **app** = the BIcraft egui app (desktop and browser, [webui.md](webui.md)), which
  `bicraft-cli view` and `serve` open.

Status: **D** done, **P** partial, **M** missing, **O** out of scope (left out of every share),
**–** not applicable to that surface (a PNG has no clicks; also left out). Priority **P0** is a
common workflow, **P1** a frequent one, **P2** a less common one; weights 3 / 2 / 1. "Kept"
means BIcraft reads the object, keeps it byte for byte on save and follows renames, but has no
command that creates or changes it: that scores **M** for authoring.

Do not edit between the summary markers: change the rows, then run `cargo xtask parity`.
`cargo xtask docs` (part of `cargo xtask ci`) fails when the summary or the headline of
target-app-parity.md is stale.

(The summary and the rows are in [standing.md](../standing.md).)

## Authoring rows

**Button** names how the app reaches the command since M11 (every command has its button,
`every_command_has_a_button`; [commands-ui.md](../agents/commands-ui.md)): `ribbon`, `menu` (right-click),
`palette`, a `pane` (Data, Build, Filters), the `formula bar`, the `page tabs`; `form` means the
button opens the generic parameters form (`crates/ui/src/form.rs`), not a dialog or pane shaped
like Desktop's. `no`: nothing to reach (no command). Rows in the **Report UI** and **Model UI**
areas score Desktop's dedicated surfaces themselves (a pane, a mode, direct manipulation): there a
command reached only through a form is **P**.


## Viewer rows

The app's drill, matrix expand and collapse, drillthrough and report-page tooltip rows (2026-11-06,
M11.19, G51) follow Microsoft Learn's pages: **documented, not measured** in Desktop.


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
[gap](../gaps.md) that tracks what is missing; the reorganisation is proposed in
[Desktop UI placement](#desktop-ui-placement).

Not reached on 2.160: the Format cards of the map, filled map and Azure map visuals (map visuals
are off in Options and need a closed map service), of the R and Python visuals (no scripting
installed) and of the narrative visual (it would not take a selection); the Sync slicers pane with
a slicer selected; the column properties of the model view; the drillthrough and tooltip page
settings of the Format page pane; the DAX query view's quick queries submenu; the calendar editor
of the enhanced time intelligence (a preview feature left off); the paginated report dialog; the
third and later scroll pages of the longest Options pages (counted approximately); the inside of
Publish, Share and sign-in (they need an account).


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
a Desktop user would look ("Interoperability first" in [gaps.md](../gaps.md): a placement difference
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

## The former text of standing.md

One score per area against what Power BI Desktop does there, with one line on what is missing
and the open gaps the score rests on. The gaps themselves are in [gaps.md](../gaps.md), what works in
[FEATURES.md](../dev/FEATURES.md), the feature-by-feature checklist in
[target-app-parity.md](target-app-parity.md). Where Desktop has nothing of the kind (the server, agents),
the area is scored against the Power BI service's embedding and Desktop's external tools. Scores are the maintainers' judgement, reviewed
whenever a gap they rest on opens or closes; they say nothing about speed (BIcraft's own numbers
are in [benchmarks.md](../benchmarks.md)).

### Scoring rule

Each area is scored on what changes files and results first (as [gaps.md](../gaps.md) ranks:
interoperability first), then on the common workflows:

| Score | Meaning |
|:-:|---|
| 5 | Everything Desktop does in the area that changes files or results is done and checked against Desktop or its engine; only look and workflow differences are left. |
| 4 | The common workflows work and are checked against Desktop; the open gaps are less common cases, or corners not checked yet. |
| 3 | The common workflows work, but some open gaps change files or results, or large parts are checked only against BIcraft's own tests or test servers. |
| 2 | Partial: several common workflows are missing. |
| 1 | A start: files are read or shown, little can be done with them. |
| 0 | Nothing yet. |

`cargo xtask plan-check` keeps the table in step with the gaps: it fails when a row cites a gap
that is no longer open, and when an open gap names a crate a row lists (the last column) without
that row citing it. `engine` and `ui` serve every area, so no row lists them; a gap naming only
them is cited where it belongs, by hand.

### Scores by area
