# Changelog

Notable changes to BIcraft, by release. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/) (BIcraft is pre-1.0: a minor version may change
behaviour). Day-by-day detail is in the progress log,
[docs/history/roadmap-log.md](docs/history/roadmap-log.md); open shortfalls are in
[docs/gaps.md](docs/gaps.md). Every figure here is BIcraft's own, measured on its own synthetic
files.

## [Unreleased]

## [0.3.0] - 2026-12-02

Third public release, the first with macOS. Archives for Windows x64, Linux x64 and macOS
(Apple silicon and Intel, unsigned and not notarized) with `SHA256SUMS`.

### Added

- **Parquet files**: `Parquet.Document` reads flat Parquet files (every common encoding; Snappy,
  GZIP, ZSTD and LZ4 pages) with BIcraft's own reader, typed by the file, and Get data has a
  Parquet button; nested and repeated columns are refused (G21, G58).
- **macOS archives** for Apple silicon and Intel, built and smoke-tested on GitHub's macOS
  runners (nobody has run them on a Mac by hand yet); the app keeps its settings and caches in
  the macOS per-user folders and its shortcuts use Cmd (G133).
- **PostgreSQL and MySQL connectors** in Rust (PostgreSQL protocol 3.0 with SCRAM-SHA-256; MySQL
  protocol with both sign-in methods; TLS for both): navigation, query folding, refresh, native
  queries, DirectQuery and their Get data buttons; run only when allowed (G21, G58).
- **Threat model** ([docs/threat-model.md](docs/threat-model.md)): what BIcraft protects, from
  whom, how, and what it leaves out.
- **Power Query editor**: Expand reads the nested columns from the data; query groups keep their
  order in the file (`PBI_QueryGroupOrder`); drag and drop of queries; the Advanced editor asks
  before discarding; calculated tables recalculated on save after Close & Apply; French step
  names, groups and Enable load applied at Close & Apply (G67, G46).
- **24 more M library functions**: expression trees, well-known-text geography and geometry,
  number and content-type inference, function and diagnostics helpers (G108).
- **View rail**: one icon button per view (Report, Data, Model, DAX query, TMDL, Validation) at
  the left of the window, in the desktop app and the browser.
- **Exports from the server viewer**: editors and readers export a visual's data and the report
  to PDF under the role policy, each from its own view's state (G53).
- **BIcraft's visuals**: the Spec visual draws small multiples, a right axis and 100 % stacks,
  and stacks and sorts bars; Gauge / KPI+ draws a grid of gauges per small-multiples value;
  Line / Area+ stacks to 100 % and takes thresholds and a colour per series; Waterfall+ breaks
  each measure down by category; the histogram draws a density curve, the box plot notches and
  violins, the Venn five sets or more as a combination matrix; the Org Chart draws an avatar per
  image URL; Sankey colours every node; text format cards, legend position and axis ranges on
  the visuals that lacked them (G105, G109, G110, G113, G116, G117, G118, G119).
- **Key influencers**: measures in Explain by, drill into an influencer, rows that are focusable
  buttons announced to screen readers (G33, G62).
- **Gantt chart**: the today line and the Format pane's choices (G99).
- **DAX user-defined functions**: renaming a function updates the report's measures,
  `model.validate` lists functions, and Update model saves `DEFINE FUNCTION`; the TMDL view
  checks, previews, colours and keeps its script tabs (G97, G98).
- Formatting a paused visual shows at once; Apply all slicers on the Optimize tab (G60).
- The HTML viewer draws a what-if slicer as a keyboard slider (G64).
- **Desktop 2.160 UI inventory**: 183 groups and 1615 controls read as a black box, each with the
  service it needs and where BIcraft places it; every partial or missing group tracked by a gap
  (M11.28, G127–G132).

### Changed

- **Privacy levels are kept per user, not in the file**: the session holds the levels you set
  (the desktop app remembers them in its settings); a source without a level blocks combining
  until you set one, and a file's option to ignore privacy levels applies only once you confirm
  it (G46, G69).
- BIcraft's visuals write every number in the report's locale (grouping, decimals, percents) in
  tooltips, axes and labels, in both drawers (G110, G116, G117, G118).
- The Model ribbon tab is now Modeling and no longer switches the view; the view rail does.
- The ribbon follows Desktop's places: the Data tab is gone (Power Query commands in the query
  editor's ribbon and a Tools tab, partitions on a table's menu), a Design tab is added, and 21
  commands that are agent primitives or done by an interaction are in the command palette only
  (G127).
- Power Query gaps reclassified under "Interoperability first": Desktop's look and workflow are no
  longer goals where files and results stay the same.
- Report-derived aggregations answer MEDIAN, STDEV, VAR and real-number sums from per-group value
  counts, bit-identical to the scan, and distinct counts over columns with blanks (G32).
- The row-by-row fallback's group cap follows the memory limit (G70).

### Fixed

- Snowflake: timestamps before 1677 or after 2262 load instead of failing the query (G134,
  fuzz finding F6).
- DAX: one-to-one relationships' blank rows paired as Microsoft's engine pairs them; SUMMARIZE
  with ROLLUP, ROLLUPGROUP inside ROLLUP, NONVISUAL and subtotal measures; ISSUBTOTAL, FORMAT
  literals and ROLLUPADDISSUBTOTAL filters; the evaluator's leftover corpus agrees on 957 of 957
  cases (G30, G65).
- Row-level security with several roles keeps a dimension's blank row only for a blank fact key;
  the RLS corpus agrees on 510 of 510 cases (G65).
- Selections over tables no single table reaches filter each table by its part; matrix row
  headers and card rows select; See records applies conditions over unreachable tables (G29,
  G49).

## [0.2.0] - 2026-12-02

Second public release. Archives for Windows x64 and Linux x64 with `SHA256SUMS`.

### Added

- **Large tables**: tables up to the PBIX format's 1,999,999,997 rows. A 20 M-row table built by
  BIcraft opens in Power BI Desktop with the same answers; BIcraft builds its own 100 M-row bench
  file (measured once).
- **Snowflake connector** (SQL API v2 with a programmatic access token): navigation, folding,
  refresh and preview.
- **Sign-in** for SQL Server, Web, OData and SharePoint with Microsoft Entra ID (browser with
  PKCE, or device code; tokens kept in the OS credential store); SQL Server Windows
  authentication (NTLM).
- **Privacy levels** stored per source and the privacy firewall applied to every M evaluation,
  with a per-file option to ignore them.
- **DirectQuery** tables read live from the sources a session allows, with filters and simple
  aggregates sent to the source.
- **148 more M library functions** (among them `Xml.Tables`, `Cube.*`, `Table.View`, fuzzy joins,
  `Type.*`, `BinaryFormat.*`) and every join kind.
- Web pages read as tables, OData v2 and v3 feeds, SharePoint lookups as display text; `.pbids`
  files open the Navigator; VPAX statistics read.
- Power Query editor: query groups, Enable load, the Statistics and Parse menus; previews
  evaluate only the rows they show.
- A table's Key column and Row label in the Model view, kept through TMDL, TMSL and PBIX; the
  TMDL view's Format; more Options pages; currency and date lists in the Data format card.
- Viewer: drill header icons, the data point's right-click menu, report-page tooltips,
  cross-report drillthrough, point selection in matrices, scatter, waterfall and small
  multiples.
- Export: matrices tagged as tables in PDF, export data with the applied filters, Export to PDF
  and Export data from `bicraft-cli view`; veraPDF finds no failed rule on synthetic exports.
- High contrast in PDF export and the HTML viewer; the desktop app follows the system setting
  while running.
- BIcraft's visuals: Gauge / KPI+ 1.0.5.0 (threshold ticks, needle, trend axis), Venn 1.3.6.0
  (four sets), Calendar Heatmap 1.3.5.0 (week ranges, fiscal years).
- `bicraft-cli` and its 40 library crates packaged for crates.io at 0.2.0 (not yet published).

### Changed

- Refreshing a 30 M-row CSV source uses about half the memory (peak 4.26 GB, was 7.55 GB;
  measured, one run).
- Report-derived aggregations answer distinct counts, are kept between sessions and are rebuilt
  after a refresh.
- `file.redact` also rewrites Power Query text and, with `data`, text values in DAX.
- An upload over a file with unsaved edits merges them instead of refusing; a never-saved model
  is recovered into a new tab; recovered sessions get their data sources back.
- Helm charts and image tags at 0.2.0.

### Fixed

- DAX queries checked against Microsoft's engine on BIcraft's synthetic models (508 of 510 agree
  in the latest set): SUMMARIZECOLUMNS, ROLLUPADDISSUBTOTAL and FORMAT.
- See records follows the clicked measure; Group data shows the group; the what-if box takes
  typed values.
- Checked in Power BI Desktop 2.160.1151.0 on synthetic files: drill, drillthrough, tooltip pages
  and View as; RLS and an Excel source in a refreshed PBIX; the Optimize ribbon, mobile layout,
  bookmarks of drilled charts, conditional format Percent rules, Show value as, groups and bins,
  the tile shapes and the latest versions of BIcraft's visuals. Most differences found were
  fixed; the rest are in [docs/gaps.md](docs/gaps.md).

### Known limits

- Connectors are tested only against fake and test servers (no real tenant, Azure SQL,
  SharePoint Online or domain; no Kerberos); Snowflake against one trial account; Databricks
  against no real workspace.
- DirectQuery and the privacy firewall are not compared with Desktop.
- A refresh over 16.7 M rows has not been opened in Desktop; sources other than CSV load whole in
  memory.
- Server OIDC and Kubernetes are a preview (a local test provider and a local kind cluster only).
- The Power BI service and Report Server are not tested; no macOS build; binaries not
  code-signed.

## [0.1.0] - 2026-11-28

First public release: milestones M0–M12
([docs/history/roadmap-done.md](docs/history/roadmap-done.md), [ROADMAP.md](ROADMAP.md)).
Archives for Windows x64 and Linux x64 (glibc 2.35 or newer) with `SHA256SUMS`.

### Added

- Read every Power BI file format: PBIX and PBIT (with the XPress9-compressed `DataModel`, its
  ABF backup, `metadata.sqlitedb` and VertiPaq data), PBIP projects with TMDL or TMSL models,
  PBIR reports and legacy layouts.
- Author semantic models and reports by command, with byte-stable TMDL and TMSL writers, renames
  that rewrite DAX, undo, redo and atomic batches; declarative report building (`report.apply`).
- Write full PBIX files: edits of an existing PBIX and new files from a model, a PBIT or a PBIP
  project, with a pure-Rust VertiPaq encoder and XPress9.
- DAX validation with a typed catalogue of 472 functions, calibrated against Microsoft's engine;
  a DAX evaluator for previews, calculated data and refresh.
- BIcraft's own Power Query engine: refresh from CSV, Excel, JSON, XML and folders, and, when
  allowed, from SQL Server, Databricks, Web, OData and SharePoint.
- Conversions between PBIX, PBIT, PBIP, TMSL and TMDL, all through one in-memory model.
- `bicraft`, the desktop app: Report, Data and Model views, the Format pane, Power Query and a
  DAX formula bar; every engine command has its button. The same UI runs in a browser through
  `bicraft-cli view`.
- `bicraft-cli`, the command-line tool and MCP server (`bicraft-cli mcp`), so AI agents can author
  and edit the files Power BI Desktop opens; `bicraft-cli serve` for a shared workspace.
- Fourteen BIcraft Power BI visuals, built in and shipped as `.pbiviz` files.
- Export to PDF and of a visual's data; render pages to PNG.

### Known limits

- The Linux desktop app was built and checked offscreen, not run in a full desktop session.
- Many details still to be compared with Power BI Desktop ([docs/gaps.md](docs/gaps.md)).
- The binaries are not code-signed.

[Unreleased]: https://github.com/digorpeptra/BIcraft/compare/v0.3.0...HEAD
[0.3.0]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.3.0
[0.2.0]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.2.0
[0.1.0]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.1.0
