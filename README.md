<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo/bicraft-logo-dark.svg">
    <img alt="BIcraft" src="assets/logo/bicraft-logo-light.svg" width="330">
  </picture>
</p>

<h1 align="center">BIcraft</h1>

<p align="center">
  <b>Open-source Power BI alternative, written in Rust: an independent interoperability implementation that reads and writes Power BI files (PBIX, PBIT, PBIP, PBIR, TMDL and TMSL). Create, read, edit, validate and convert reports and semantic models, generate reports from AI agents (MCP server), DAX validation, CLI, desktop and browser app. Power BI Desktop is not needed.</b>
</p>

<p align="center">
  Create, read, modify, validate and convert PBIX, PBIT and PBIP files, their TMDL and TMSL models
  and their PBIR reports, and check every DAX expression against the model. Two programs share
  one engine: <code>bicraft</code>, the desktop app, and <code>bicraft-cli</code>, both a CLI and
  an MCP server, so people, scripts and agents use the same commands. Native on Windows, Linux and macOS;
  files it writes open in the free Power BI Desktop. BIcraft is not made by or affiliated with
  Microsoft; it names Power BI only to say which files it works with
  (<a href="#interoperability">Interoperability</a>).
</p>

<p align="center">
  <img alt="Status: pre-1.0" src="https://img.shields.io/badge/status-pre--1.0-f26b1d?style=flat-square">
  <img alt="License: MIT OR Apache-2.0" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue?style=flat-square">
  <img alt="Written in Rust" src="https://img.shields.io/badge/written%20in-Rust-b7410e?style=flat-square">
  <img alt="Platforms" src="https://img.shields.io/badge/platforms-Windows%20%C2%B7%20Linux%20%C2%B7%20macOS-555?style=flat-square">
  <img alt="Agent-drivable over MCP" src="https://img.shields.io/badge/agents-MCP-555?style=flat-square">
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/bicraft-app-dark.png">
    <img src="docs/images/bicraft-app-light.png" alt="The BIcraft desktop app, in its light theme or, on a dark GitHub theme, its dark theme: the view rail at the left edge (report, data, model, DAX query, TMDL and validation views), the Home ribbon (open, connect to server, recent files, reload, light, dark and high-contrast themes, open in Desktop, transform data, refresh, get data, enter data, new measure, quick measure, paste, format painter, undo history), the Filters pane with a Year offset filter, the Visualizations pane and the Data pane with the Channel, Date, Product, Sales and Store tables; on the canvas, the Overview page of the built-in Retail executive template: on a burgundy band, year-to-date revenue of €2.30M up 6.5% against 2025 with a sentence saying Home leads the growth at 18.8%, gross margin, average basket and online share with their changes, and a line chart of revenue by month in 2026 against a dashed 2025 line; below, on a light background, bar charts of growth by category, share of revenue by channel in 2026 and 2025, and revenue of the top five countries; the page tabs Overview and Stores at the bottom" width="100%">
  </picture>
  <br><sub><b>BIcraft's own app</b> (<code>bicraft</code>) with the built-in <a href="docs/templates.md#retail">Retail executive</a> template open, made by File › New (<code>template.new</code>) and drawn by <code>bicraft --render</code>, in the <a href="docs/images/bicraft-app-light.png">light</a> or <a href="docs/images/bicraft-app-dark.png">dark</a> theme as your GitHub theme; every value is synthetic.</sub>
</p>

<p align="center">
  <a href="#what-sets-bicraft-apart">What sets it apart</a> ·
  <a href="#what-works-today">What works</a> ·
  <a href="#getting-started">Getting started</a> ·
  <a href="#templates">Templates</a> ·
  <a href="#agents-cli-and-mcp">Agents, CLI and MCP</a> ·
  <a href="#server-and-kubernetes">Server</a> ·
  <a href="#how-it-is-built">How it is built</a> ·
  <a href="#roadmap">Roadmap</a> ·
  <a href="#downloads">Downloads</a> ·
  <a href="#interoperability">Interoperability</a> ·
  <a href="#the-crafting-apps">The Crafting Apps</a> ·
  <a href="#license-and-credits">License</a>
</p>

## What sets BIcraft apart

- **Its own report app, on the desktop and in the browser.** `bicraft` and the browser
  app run the same Rust UI (egui), draw the same pixels and reach every engine command from a
  button: model, Data and Report views, the Format pane, Power Query, DAX with a formula bar.
  Native on Windows and Linux, no web engine inside ([docs/desktop.md](docs/desktop.md),
  [docs/webui.md](docs/webui.md)).
- **A server for teams, with a Kubernetes deployment (preview).** `bicraft-cli serve` hosts
  workspaces for many users over MCP Streamable HTTP, with API tokens or OIDC sign-in,
  per-workspace access control and a sandboxed root. A static container image, a Helm chart and a
  controller that creates workspaces on demand. Tested so far in a local kind cluster and against
  a test identity provider only ([docs/kubernetes.md](docs/kubernetes.md),
  [docs/server-mode.md](docs/server-mode.md)).
- **Fourteen visuals of its own, for the charts people keep asking Power BI for.** Org chart,
  Waterfall+ (horizontal, subtotals), histogram, bullet chart, box plot, Venn, Marimekko,
  dumbbell and slope, calendar heatmap, Sankey, Scatter+, Line / Area+, Gauge / KPI+, and the
  Spec visual (a chart described in a few lines of JSON). They ship as standard custom visual
  packages that open in Power BI Desktop, draw the same in BIcraft and in Power BI, follow the
  report's language, and still draw when the visual is very small
  ([docs/community-visuals.md](docs/community-visuals.md),
  [docs/formats/bicraft-visuals.md](docs/formats/bicraft-visuals.md)).
- **An engine built for large volumes.** A columnar storage engine over the VertiPaq segments
  answers the 22 queries of its star-schema bench at every size from 10 k to 100 M fact rows;
  measured on the maintainers' laptop, a 100 M-row model opens in under half a second (0.48 s
  for the 1.05 GB file BIcraft built itself on 2026-12-01, one run) and most repeated queries come
  back from its caches in under a millisecond. Aggregations derived from the report, distinct
  counts included, are kept between sessions, and models larger than memory are read by windows
  ([docs/benchmarks.md](docs/benchmarks.md), [docs/storage-engine.md](docs/storage-engine.md),
  [docs/beyond-ram.md](docs/beyond-ram.md)).
- **Its own Power Query engine.** Refresh, previews and the Power Query editor run on an M
  evaluator written in Rust, with folding to SQL Server, PostgreSQL, MySQL, Snowflake and Databricks
  and the privacy firewall, so a model can be refreshed on a Linux server with no Power BI installed
  ([docs/formats/data-sources.md](docs/formats/data-sources.md)).
- **Made for AI agents and pipelines.** Every operation is a command that the CLI, the MCP
  server and the UI share, so an agent can do anything a person can; `bicraft-cli test` gates a
  project in CI.

## What works today

BIcraft is pre-1.0 and under active development (see the [roadmap](ROADMAP.md)). Today it can:

- **Read every Power BI file format**: PBIX and PBIT packages (including the XPress9-compressed
  `DataModel`, its ABF backup, `metadata.sqlitedb` and VertiPaq column data), PBIP projects with
  TMDL or TMSL (`model.bim`) models, PBIR reports and legacy `Report/Layout` / `report.json`
  reports; paginated report files (`.rdl`) are outlined, read only (`bicraft-cli rdl`).
- **Author semantic models**: tables, columns, measures, relationships, hierarchies, calculation
  groups, roles, perspectives, translations and aggregation tables, with byte-stable TMDL and
  TMSL writers. Renames
  rewrite the DAX that uses them; undo/redo and all-or-nothing batches.
- **Author reports**: pages and visuals with every formatting option checked against a catalog,
  themes, filters, conditional formatting, and declarative, idempotent report building
  (`report.apply`); a gallery of 2,177 Lucide icons searchable in English and French (Insert ›
  Icons, `icon.add`), inserted as standard image visuals in a theme or hex colour; 13 ready
  report templates in English and French, with synthetic data dated to the last complete month
  (File › New, `template.new`, [docs/templates.md](docs/templates.md)).
- **An interface in seven languages**: English, French, German, Spanish, Brazilian Portuguese,
  Japanese and Simplified Chinese. All but the English are automatic translations that no native
  speaker has reviewed yet; reviewers are welcome, and credited if they wish. Each language is one
  file, edited on GitHub without building anything ([docs/translating.md](docs/translating.md)).
- **Validate DAX**: measures, calculated columns and tables, row filters and DAX queries
  (`DEFINE` / `EVALUATE`), with a typed catalog of 472 functions, type and context checks and
  circular-reference detection. Its verdicts are calibrated against the Analysis Services engine.
  The same checks, completion and go to definition work in any editor through a language server
  (`bicraft-cli lsp`, [docs/lsp.md](docs/lsp.md)).
- **Write full PBIX files**: edits of an existing PBIX (metadata, structure and data), and new
  PBIX files built from a model, a PBIT or a PBIP project, with data encoded by a pure-Rust
  VertiPaq encoder and compressed with XPress9. Tables go up to the format's 1,999,999,997 rows;
  a 20 M-row table BIcraft built opens in Power BI Desktop with the same answers.
- **Load and refresh data with its own Power Query engine**: an M evaluator in Rust refreshes a
  model from CSV, Excel, JSON, XML, Parquet, PDF tables, Access databases, SQLite databases, DuckDB databases, R data files and
  folders, and, when the caller allows it, from SQL Server (with Azure SQL, Synapse and Managed
  Instance), PostgreSQL and MySQL (with their Azure services, Azure HorizonDB and Amazon Redshift), MariaDB, SingleStore,
  Vertica, Data Virtuality LDW, ClickHouse, Starburst, IBM Db2, IBM Informix, IBM Netezza, SAP HANA, Oracle Database, Exasol, Spark, Impala, Hive LLAP,
  Snowflake, Databricks, Google BigQuery (and with Microsoft Entra ID), Salesforce, Google Sheets, Google Analytics, Smartsheet, SIS-CC SDMX, Azure Data Explorer, Microsoft Fabric (Warehouse, Lakehouse, SQL database, SQL analytics endpoint, KQL Database), Azure Synapse Analytics workspace, SQL Server Analysis Services (a DAX or MDX statement over HTTP), AtScale cubes, Azure Blob Storage, Azure Data Lake Storage Gen2, Azure Table Storage, Azure HDInsight (HDFS), OneLake Files, Azure Cosmos DB (and its v2 connector), Azure Resource Graph, Azure Cost Management, Active Directory, Amazon S3, Amazon Athena, Delta Sharing, OpenSearch (Project and Amazon OpenSearch Service), FHIR, Elasticsearch, Dataverse, Business Central (online and on-premises), Dynamics NAV, Intune Data Warehouse (v2), Cognite Data Fusion (OData), Power BI datamarts, Microsoft Outlook Calendar, Web, OData, SharePoint and Hadoop (HDFS), and Python and R scripts in the user's own
  interpreter, with query folding, sign-in with a Microsoft
  Entra ID account or Windows authentication, privacy levels and the privacy firewall. The
  Power Query editor, the Navigator and `.pbids` files lead to the same queries; DirectQuery
  tables can be read live from allowed sources ([docs/formats/data-sources.md](docs/formats/data-sources.md),
  [docs/sign-in.md](docs/sign-in.md)).
- **Convert**: PBIX → PBIP/PBIT, PBIT ↔ PBIP, TMSL ↔ TMDL, PBIP/PBIT/new model → PBIX. Every
  conversion goes through one in-memory model.
- **Query and preview**: run DAX queries over a file's data, render report pages to PNG, and watch
  a project in a live web viewer while an agent builds it. `bicraft` reads the same reports
  natively (Windows and Linux, no web engine), from a file or a BIcraft server. Readers can
  cross-filter, drill, follow drillthrough (also to another report), see report-page tooltips
  and the records behind a value, and export a page to PDF (tagged for accessibility) or a
  visual's data, from the app and from `bicraft-cli view`'s HTML viewer, in light, dark or high
  contrast.
- **Redact a file before sharing it**: `file.redact` replaces server and database names, URLs,
  paths, connection strings and credentials in the model, the report and the Power Query text,
  and with `data` the stored text values too ([docs/formats/import-sources.md](docs/formats/import-sources.md#fileredact)).
- **Find what is used and what is not**: `bicraft-cli usage` lists every place a table, column or
  measure is used (DAX, row-level security, relationships, visuals, filters, bookmarks), and
  `bicraft-cli unused` lists, or removes, what nothing uses.
- **Gate a project in CI**: `bicraft-cli test` runs DAX assertions over the data, best-practice and
  declarative model rules and report rules from a `bicraft.tests.yaml`, with JUnit or SARIF
  output for the pipeline ([docs/ci-tests.md](docs/ci-tests.md)).

### Edit a model in bulk

Many model changes touch dozens or thousands of objects at once. BIcraft does them as single,
validated edits, each one undo step:

- **Find and replace in DAX** (`model.replace_dax`; the Modeling tab's Find and replace in DAX):
  a text or a regular expression with groups, case and whole-word options, across measures,
  calculated columns and tables, and on request calculation items, KPI expressions, DAX
  functions, dynamic format strings and row filters, narrowed by table, display folder or name.
  The preview shows each expression before and after with the matches highlighted; every new
  expression is checked by the DAX binder before anything is written.
- **Measures from a template** (`measure.from_template`; Measures from a template, or the Model
  explorer's menu on selected measures): one measure per base measure from a DAX template with
  `{measure}`, `{table}` and `{date}`, a name pattern, target table, display folder and format
  string; ready templates for year to date, month to date, previous year and year-over-year
  change; names already taken are refused or skipped.
- **Translations in a spreadsheet** (`translations.export`, `translations.import`; the Modeling
  tab's Export translations and Import translations): every caption, description and display
  folder with the model's text and one column per culture, to CSV or XLSX (all rows or only the
  missing ones); the translator's file comes back with a preview of what changes, the cultures
  added, the rows whose object is gone or whose text changed, in one undo step. Nothing is
  machine-translated.
- **Value styles** (`column.set_value_styles`, `model.apply_value_styles`; a column's menu and
  the Modeling tab's Value styles): colour, icon and image rules kept on a column (a value or a list, starts with,
  contains, number and date ranges, blanks, a fallback) that every visual showing the column
  uses, written as Power BI's own per-value colours, Field value cell formats, table-cell icons and Image URL measures, so the report
  stays consistent in BIcraft and in Power BI Desktop. The author's colours are kept unless asked.
- **The same properties on many objects** (`model.set_properties`, the Properties pane with
  several tables, columns or measures selected, up to 10,000): description, hidden, display
  folder, format, data category, summarization, sort by column, synonyms, storage mode.
- **Renames that follow through**: renaming a table, column or measure rewrites the DAX that uses
  it, and with `update_report` the report too.
- **Atomic batches** (`batch` over MCP and `bicraft-cli`): any list of commands, all or nothing,
  one undo step; a step can use a value an earlier step answered (`{"$ref": "0.visual"}`).
- **Model-wide structures**: calculation groups, perspectives and translations, each edited as a
  whole (`calculation_group.*`, `perspective.set`, `translation.set`).
- **Rules and clean-up**: best-practice rules and model and report checks over the whole file
  (`model.analyze`), re-run after each edit in the app's Problems pane, and what nothing uses
  listed and removed in one edit (`model.unused`, `model.remove_unused`).
- **Model documentation**: a data dictionary of tables, columns, measures, relationships, roles,
  calculation groups, perspectives and translations, with where each object is used, as Markdown,
  one searchable HTML file or an Excel workbook (`model.document`).
- **Scripts**: the TMDL view scripts any set of objects (`tmdl.script`), to edit as text and apply
  back in one step (`tmdl.apply`); `dax.format` lays out a DAX expression or query.

### What is not finished or not tested

- **Not a full Analysis Services engine.** BIcraft's DAX evaluator serves previews, calculated
  data and refresh, and a few DAX forms are left (G30). DirectQuery tables are read live only
  from sources the session allows; visuals of simple aggregates and of iterators over products,
  sums, `RELATED` columns and simple `FILTER` conditions are grouped at the source, over
  partitions, snowflaked dimensions, `USERELATIONSHIP`, text keys and both-direction
  relationships filtered on the fact too; the rest read rows (capped), and none of it has been
  compared with Desktop (G10, G141).
- **Data sources: connectors tested against fake and test servers only.** SQL Server (with
  Entra ID and Windows NTLM logins), Web, OData and SharePoint are tested only against local
  test servers and a local sign-in provider, never a real tenant, Azure SQL, SharePoint Online
  or a domain server; no Kerberos. Databricks has not been tried against a real workspace,
  Snowflake against one trial account only, PostgreSQL and MySQL against one local test server each,
  and Azure SQL, Synapse, Azure PostgreSQL and MySQL, Azure HorizonDB, Amazon Redshift, IBM Db2, IBM Informix,
  SAP HANA, Oracle Database, Spark, Impala, Hive LLAP, MariaDB, SingleStore, Vertica, Data Virtuality LDW, ClickHouse, Exasol, IBM Netezza, Starburst (with Entra ID), Google BigQuery (with Entra ID), Salesforce, Azure Data Explorer, Microsoft Fabric, Azure Synapse Analytics workspace, SQL Server Analysis Services, AtScale cubes, Azure Blob Storage, Azure Data Lake Storage Gen2, Azure Table Storage, Azure HDInsight (HDFS), Azure Cosmos DB (v1 and v2), Azure Resource Graph, Azure Cost Management, Active Directory, Amazon S3, Amazon Athena, Delta Sharing, OpenSearch (Project and Amazon), FHIR, Elasticsearch, Dataverse (its SQL endpoint and,
  through Common Data Service (legacy), its Web API), Business Central (online and on-premises), Dynamics NAV, Intune Data Warehouse (v2), Cognite Data Fusion (OData), Power BI datamarts, Microsoft Outlook Calendar, HDFS, Google Sheets, Google Analytics, Smartsheet and SIS-CC SDMX against a fake
  server of BIcraft's own only. Access databases, SQLite and DuckDB databases, PDF tables and R data files are read by
  BIcraft's own readers and not compared with Desktop; R scripts were never run in BIcraft's
  tests. The privacy firewall has not been compared with
  Desktop's. Other connectors are reported, not run, and a connector runs only when the caller
  allows it: building a new PBIX without a data cache does not compute those tables.
- **Server and Kubernetes are a preview.** OIDC is tested only against a local test provider,
  never a real identity provider; the Helm charts and the controller only in a local kind
  cluster, never on a managed cluster; load tests ran on one 4-core test machine only; client
  certificates, revocation lists and OCSP only against test authorities and responders of
  BIcraft's own; one controller replica, no state shared between replicas.
- **Platforms.** Windows and Linux on x86-64, and macOS (Apple silicon and Intel) built and
  tested on GitHub's macOS runners; on a Mac by hand, the Intel command-line tool has run (on
  macOS 10.12, where the desktop app does not start: it needs macOS 11) and, on macOS 11, the
  desktop app's offscreen render, but not its window (wgpu failed there; the OpenGL fallback
  ships in v0.10.0, not yet tried on that Mac); macOS archives since v0.3.0 (G133).
- **Power BI.** Files and visuals are checked in Power BI Desktop; the Power BI service and
  Report Server are not tested. BIcraft's visuals are not certified, so they cannot be exported
  to PowerPoint or PDF from the service.
- **Large tables.** A 20 M-row table BIcraft built opens in Desktop; a refresh of more than
  16.7 M rows has not been opened in Desktop, sources other than CSV are loaded whole in memory,
  and the 100 M-row bench file BIcraft builds itself was measured once, not checked against
  reference results (G31, G50).
- **Translations to review.** Six of the seven interface languages wait for a native speaker
  (G257). Japanese and Chinese need a font of the computer, or of the server for the browser app
  (G258), and Hebrew and Arabic text is drawn but not in right-to-left order yet (G254, G256).
- **Unsigned binaries.** The release archives are not code-signed (Windows SmartScreen may warn on
  first run; the macOS programs are not notarized, see [Downloads](#downloads)), and the Linux
  desktop app has not been run in a full desktop session.

Every known shortfall is listed in [docs/gaps.md](docs/gaps.md), and
[docs/standing.md](docs/standing.md) scores each area from 0 to 5 against Power BI Desktop; the
plan is in [ROADMAP.md](ROADMAP.md).

## Getting started

Download a release archive ([Downloads](#downloads)) or build from source with Rust 1.95 or
newer (the CLI is not on crates.io yet):

```sh
git clone <this repository> bicraft
cd bicraft
cargo build --release -p bicraft-cli       # target/release/bicraft-cli (bicraft-cli.exe on Windows)
cargo build --release -p bicraft-desktop   # target/release/bicraft, the desktop app (bicraft.exe)
```

`cargo xtask dist` builds the Windows x64 and Linux x64 release archives locally, with an
install script, the licences, the notices and `SHA256SUMS` ([docs/releasing.md](docs/releasing.md)).

Every subcommand prints JSON to stdout and errors to stderr. Exit codes: `0` success or valid,
`1` invalid or a command failed, `2` usage or I/O error.

```sh
bicraft-cli new-project out Sales --format tmdl        # a new PBIP project
bicraft-cli inspect Sales.pbix                         # kind, parts, model, pages, visuals
bicraft-cli validate-model out/Sales.pbip              # every measure and calculated column
bicraft-cli validate-dax "DIVIDE(SUM(Sales[Amount]), COUNTROWS(Sales))" --model out/Sales.pbip --table Sales
bicraft-cli validate-report out/Sales.pbip             # PBIR schemas, structure, bound fields
bicraft-cli usage out/Sales.pbip "[Total Amount]"      # where a field is used (DAX, RLS, visuals, filters...)
bicraft-cli unused out/Sales.pbip --remove --dry-run   # what nothing uses; then --remove --save
bicraft-cli test out/Sales.pbip --format junit --output bicraft-junit.xml   # CI quality gates (docs/ci-tests.md)
bicraft-cli convert Sales.pbix out/Sales.pbip --format pbip-tmdl
bicraft-cli diff Sales.pbix out/Sales.pbip            # semantic diff across formats (docs/diff.md)
bicraft-cli diff --git main HEAD out/Sales.pbip --markdown   # a project between git revisions, for a PR
bicraft-cli merge base.tmdl ours.tmdl theirs.tmdl -o merged.tmdl   # 3-way merge by object (also a git merge driver)
bicraft-cli dax-query Sales.pbix "EVALUATE SUMMARIZECOLUMNS(Sales[Region], \"Total\", [Total Amount])"
bicraft-cli view out/Sales.pbip --open                 # live viewer in the browser
bicraft out/Sales.pbip                             # native desktop app, no browser (docs/desktop.md)
bicraft-cli licenses                                   # licence and third-party notices
```

### An example dashboard

[`examples/ridgeline-cycles.json`](examples/ridgeline-cycles.json) builds a dashboard from
nothing: a model of made-up sales for a fictional bike shop (a date table, a sales table,
measures with `TOTALYTD`, `SAMEPERIODLASTYEAR` and `DIVIDE`), BIcraft's own theme, and one report
page with built-in visuals and three of BIcraft's own (Gauge / KPI+ as KPI cards and a bullet
gauge, Bullet, Dumbbell as a slope chart). Every step is an engine command, so an agent can do
the same over MCP.

```sh
bicraft-cli run --file examples/ridgeline-cycles.json                # writes ridgeline-cycles.pbip
bicraft-cli render ridgeline-cycles.pbip --page 0 --scale 1.25 --out dashboard.png
bicraft ridgeline-cycles.pbip --render app.png --size 1920x1080 --set '{"ribbonTab": "home", "theme": "dark"}'   # the app around it
```

<p align="center">
  <img src="docs/images/dashboard-ridgeline.png" alt="The example dashboard drawn by bicraft-cli render without the app: KPI cards for year-to-date revenue, gross margin and units with their change against last year and sparklines, a margin-rate bullet gauge, a monthly revenue line chart against last year, a bullet chart of revenue against target by category, a gross margin column chart, a slope chart of revenue by region, and a category matrix" width="100%">
  <br><sub>The dashboard alone, drawn by <code>bicraft-cli render</code> (no window, no Power BI Desktop).</sub>
</p>

## Templates

Thirteen finished reports to start from, each a model with synthetic data for a fictional
organisation, its measures, a theme and two report pages. Pick one with File › New in the app, or
create it with `template.new` from the CLI or MCP
(`bicraft-cli run --cmd 'template.new={"id": "retail", "lang": "en"}' --cmd 'file.save_as={"path": "Retail.pbip"}'`);
each comes in English and French, with its data shifted to the last complete month. Every page
is in the [template gallery](docs/templates.md#gallery).

<table>
  <tr>
    <td width="25%" align="center"><a href="docs/templates.md#retail"><img src="assets/templates/retail/thumb.png" alt="Retail executive: Sales, margin and tickets by month, store and channel, against last year." width="100%"></a><br><sub><a href="docs/templates.md#retail">Retail executive</a></sub></td>
    <td width="25%" align="center"><a href="docs/templates.md#sales-pipeline"><img src="assets/templates/sales-pipeline/thumb.png" alt="Sales pipeline: Open pipeline by stage, coverage and attainment by rep, and the quarter's forecast." width="100%"></a><br><sub><a href="docs/templates.md#sales-pipeline">Sales pipeline</a></sub></td>
    <td width="25%" align="center"><a href="docs/templates.md#marketing-campaigns"><img src="assets/templates/marketing-campaigns/thumb.png" alt="Marketing campaigns: Spend, leads, pipeline and revenue by campaign and channel, year on year." width="100%"></a><br><sub><a href="docs/templates.md#marketing-campaigns">Marketing campaigns</a></sub></td>
    <td width="25%" align="center"><a href="docs/templates.md#finance-pnl"><img src="assets/templates/finance-pnl/thumb.png" alt="Finance P&amp;L: Profit and loss by account and department, with budget against actual to date." width="100%"></a><br><sub><a href="docs/templates.md#finance-pnl">Finance P&amp;L</a></sub></td>
  </tr>
  <tr>
    <td width="25%" align="center"><a href="docs/templates.md#saas-metrics"><img src="assets/templates/saas-metrics/thumb.png" alt="SaaS metrics: Recurring revenue, its movements and net retention by signup cohort." width="100%"></a><br><sub><a href="docs/templates.md#saas-metrics">SaaS metrics</a></sub></td>
    <td width="25%" align="center"><a href="docs/templates.md#supply-chain"><img src="assets/templates/supply-chain/thumb.png" alt="Supply chain: Weekly on time in full, stock cover and stock-outs, and supplier delays and scores." width="100%"></a><br><sub><a href="docs/templates.md#supply-chain">Supply chain</a></sub></td>
    <td width="25%" align="center"><a href="docs/templates.md#plant"><img src="assets/templates/plant/thumb.png" alt="Plant performance: Overall equipment effectiveness by line and shift, downtime causes, scrap and yield." width="100%"></a><br><sub><a href="docs/templates.md#plant">Plant performance</a></sub></td>
    <td width="25%" align="center"><a href="docs/templates.md#energy"><img src="assets/templates/energy/thumb.png" alt="Energy and utilities: Electricity and gas use by site against forecast and weather, peaks, cost and carbon." width="100%"></a><br><sub><a href="docs/templates.md#energy">Energy and utilities</a></sub></td>
  </tr>
  <tr>
    <td width="25%" align="center"><a href="docs/templates.md#project-portfolio"><img src="assets/templates/project-portfolio/thumb.png" alt="Project portfolio: Project schedule and milestones, budget against cost, performance indices and risks." width="100%"></a><br><sub><a href="docs/templates.md#project-portfolio">Project portfolio</a></sub></td>
    <td width="25%" align="center"><a href="docs/templates.md#support"><img src="assets/templates/support/thumb.png" alt="Customer support: Service levels by priority and channel, the open queue and each agent's workload." width="100%"></a><br><sub><a href="docs/templates.md#support">Customer support</a></sub></td>
    <td width="25%" align="center"><a href="docs/templates.md#people-analytics"><img src="assets/templates/people-analytics/thumb.png" alt="People analytics: Headcount, hires and leavers by team, attrition and why people leave." width="100%"></a><br><sub><a href="docs/templates.md#people-analytics">People analytics</a></sub></td>
    <td width="25%" align="center"><a href="docs/templates.md#care"><img src="assets/templates/care/thumb.png" alt="Hospital operations: Emergency arrivals and waits against the four-hour standard, bed occupancy and discharges." width="100%"></a><br><sub><a href="docs/templates.md#care">Hospital operations</a></sub></td>
  </tr>
  <tr>
    <td width="25%" align="center"><a href="docs/templates.md#charity"><img src="assets/templates/charity/thumb.png" alt="Donations and grants: Gifts and donors by channel, grants in the pipeline and income by fund." width="100%"></a><br><sub><a href="docs/templates.md#charity">Donations and grants</a></sub></td>
  </tr>
</table>

## Agents, CLI and MCP

Every operation in BIcraft is an engine command with a stable id, so people, scripts and AI
agents use the same verbs:

```sh
bicraft-cli commands measure                           # list commands
bicraft-cli describe measure.add                       # parameters of one command
bicraft-cli run --open out/Sales.pbip \
  --cmd 'measure.add={"table":"Sales","name":"Total Amount","expression":"SUM(Sales[Amount])"}' \
  --save                                               # DAX is validated before it is applied
bicraft-cli mcp                                        # MCP server over stdio
bicraft-cli setup                                      # register `bicraft-cli mcp` with your agents
bicraft-cli lsp                                        # language server for .tmdl, .dax and .m files (docs/lsp.md)
```

Register the MCP server with any MCP client:

```json
{ "mcpServers": { "bicraft": { "command": "bicraft-cli", "args": ["mcp"] } } }
```

`bicraft-cli setup` writes this entry for Claude Code, Claude Desktop, VS Code, Cursor and Codex.
[docs/mcp.md](docs/mcp.md) lists the tools (`list_commands`, `run_command`, `batch`,
`open_file`, `inspect_file`, `validate_*`, `model_usage`, `model_unused`, `remove_unused`, `save`,
`save_as`, `convert`, …), the editing rules, undo/redo, the live viewer and a typical agent
workflow.

**Agent skills.** [skills/](skills/) holds guides for coding agents, in the `SKILL.md` format
(frontmatter `name` and `description`, with optional `references/`):
[bicraft-visual-authoring](skills/bicraft-visual-authoring/SKILL.md) takes an agent from "make
me a visual that…" to a packaged Power BI visual. It picks a built-in BIcraft visual, a Spec
visual or a scaffolded TypeScript visual, then checks, packs and exports it. Copy the folder into
your agent's skills directory (for Claude Code, `.claude/skills/` or `~/.claude/skills/`).

## Server and Kubernetes

`bicraft-cli serve` exposes the same engine over MCP Streamable HTTP, one workspace per folder, with
authentication (API tokens or OIDC, token introspection), per-workspace access control with
reader, editor and owner levels, model roles for readers, browser sign-in for the viewer with
logout, a viewer for readers, reports embedded in other sites with short-lived embed
tokens, TLS with client certificates (revocation lists and OCSP), a read-only mode, rate limits
and server-wide caps, and a sandboxed workspace root. The HTTP surface was reviewed and fuzzed, and
load-tested on one 4-core machine (`cargo xtask load`). A static container image and a Helm chart run one workspace per pod; a controller creates
workspaces on demand. See [docs/kubernetes.md](docs/kubernetes.md),
[docs/server-mode.md](docs/server-mode.md), [docs/auth.md](docs/auth.md),
[docs/embedding.md](docs/embedding.md) and [docs/web-deployment.md](docs/web-deployment.md).

## How it is built

A Rust workspace (edition 2024) of layered crates: primitives (OPC, XPress9, SQLite, ABF,
VertiPaq) → model and report → DAX → serializations (TMSL, TMDL, PBIR, legacy layout) →
containers (PBIX, PBIP) → engine → MCP server and viewer → `bicraft-cli`. A crate depends
only on lower layers (`cargo xtask layers`), and conversions always go through the model.

Input files are treated as hostile: no `unsafe`, no panicking calls, checked arithmetic, capped
allocations, bounded recursion, and fuzzed readers. BIcraft never calls Power BI Desktop, Analysis
Services or any Windows DLL at run time. [docs/architecture.md](docs/architecture.md) describes
the layers, [AGENTS.md](AGENTS.md) has the rules and [CONTRIBUTING.md](CONTRIBUTING.md) the
development setup.

## Roadmap

Every item of milestones M0–M12 is done: PBIP models, PBIR reports, PBIT and PBIX writing, the
`DataModel` reader and writer, DAX validation, distribution, the live viewer, languages, the one
egui UI and BIcraft's fourteen Power BI visuals. [ROADMAP.md](ROADMAP.md) says what is left, with
the headline numbers and readiness by audience; [docs/roadmap.md](docs/roadmap.md) has the core-workflow gate
and the plan to the next release; [docs/FEATURES.md](docs/FEATURES.md) lists the supported formats,
visuals, connectors and engines; [docs/gaps.md](docs/gaps.md) lists the open gaps, the top 14
ranked; [CHANGELOG.md](CHANGELOG.md) has the changes by release and
[docs/history/roadmap-log.md](docs/history/roadmap-log.md) is the progress log;
[docs/benchmarks.md](docs/benchmarks.md) has BIcraft's performance numbers.

## Downloads

The current release is **v0.12.1** (2026-12-23), whose AppImage opens on a minimal Linux system. It
follows v0.12.0 of the same day, with the interface in German, Spanish,
Brazilian Portuguese, Japanese and Simplified Chinese, a faster engine and Power Query, a
three-way merge of project files, several visuals formatted at once, and exports and an owner's
screen for embedded reports (v0.1.0 came out on 2026-11-28,
v0.2.0 and v0.3.0, the first with macOS archives, on 2026-12-02, v0.4.0, with the report
templates, on 2026-12-04, v0.5.0, with faster loads and a portable mode, on 2026-12-09, v0.6.0,
with server access levels and an IBM Db2 connector, on 2026-12-12, v0.7.0, with fourteen more
database connectors, Access databases and PDF tables, on 2026-12-14, v0.8.0, with nine more
connectors and SQLite database files, on 2026-12-15, v0.9.0, with 32 more connectors, DuckDB
database files, embedding, a viewer for the server's readers and a Linux AppImage, on
2026-12-16, v0.10.0, with tables that scroll through all their rows, right-click menus where
Power BI Desktop has one, ten more connectors and SQL over local SQLite and DuckDB files, on
2026-12-18, v0.11.0, with matrices, charts, cards and slicers that scroll through all their
content, a language server and a Problems pane, on 2026-12-21, and its fixes, v0.11.1, on
2026-12-22). Its archives are
on the [releases page](https://github.com/digorpeptra/BIcraft/releases), with `SHA256SUMS`, one
checksum per archive, and, since v0.6.0, a CycloneDX bill of materials of both programs
(`bicraft-<version>.cdx.json`). Each archive holds both programs: `bicraft`, the desktop app, and
`bicraft-cli`, the command-line tool and MCP server.

| Platform | Archive | Holds |
|---|---|---|
| Windows x64 (Windows 10 or later) | `bicraft-0.12.1-windows-x64.zip` | `bicraft.exe`, `bicraft-cli.exe` and `install.ps1` at the top; the README, `docs/mcp.md`, the visuals, the licences and the notices |
| Linux x64 (glibc) | `bicraft-0.12.1-linux-x64.tar.gz` | `bin/bicraft`, `bin/bicraft-cli` and `install.sh`; under `share/`, the menu entry, icons, file types (.pbix, .pbit, .pbip) and AppStream metadata of the app, the README, the MCP reference, the licences and the notices (`share/doc/bicraft/`) and the visuals (`share/bicraft/visuals/`) |
| Linux x64 (glibc), no install | `bicraft-0.12.1-x86_64.AppImage` | the Linux archive's two programs, menu entry and icons in one file that runs as it is (see below) |
| macOS, Apple silicon or Intel | `bicraft-0.12.1-macos-arm64.tar.gz`, `bicraft-0.12.1-macos-x64.tar.gz` | `bin/bicraft`, `bin/bicraft-cli` and `install.sh`; the README, the MCP reference, the licences and the notices (`share/doc/bicraft/`) and the visuals (`share/bicraft/visuals/`) |

Both run from the extracted folder. `install.ps1` copies the two programs to
`%LOCALAPPDATA%\bicraft\bin`; `install.sh` copies `bin/` and `share/` under `~/.local` (or a
prefix you give), so the app gets its menu entry and file types. Neither changes `PATH`, the
registry, default applications or client configurations. BIcraft's fourteen Power BI visuals come
as `.pbiviz` files in each archive.

**Portable mode** (a USB stick, a shared folder): put an empty file named `portable` next to
`bicraft` and `bicraft-cli` (the Windows `-portable.zip` archive already has it). Both programs
then keep their settings, recovery journals and cache in a `data` folder beside them (`data/config`,
`data/state`, `data/cache`) instead of the user's profile, so the copy carries its settings from
one machine to the next. The start screen says so, and `bicraft-cli folders` prints the folders in
use. On a read-only medium the programs fall back to the user's folders and say why. Sign-ins
stay in the user's credential store (Windows) or folder, never on the stick
([docs/desktop.md](docs/desktop.md#where-settings-live)).

The Linux programs are linked against glibc (dynamically, built on Ubuntu 22.04); the archive's
README states the oldest glibc they need. The desktop app needs a graphical session (Wayland or
X11) and a Vulkan or OpenGL driver. It has been built and checked in WSL Ubuntu (its offscreen
render of a project, `bicraft FILE --render`) and its window under Xvfb, but not yet run in a full
Linux desktop session. When a library of the window is missing, it names the package to install.

**AppImage (Linux, from v0.9.0).** `bicraft-<version>-x86_64.AppImage`, next to the Linux
archive, is the same two programs and desktop files in one file that runs without installing:

```sh
chmod +x bicraft-0.12.1-x86_64.AppImage
./bicraft-0.12.1-x86_64.AppImage Sales.pbix        # the desktop app
./bicraft-0.12.1-x86_64.AppImage cli --version     # the CLI: `cli` first, or a link named bicraft-cli
```

It mounts itself with FUSE (`fusermount3` or `fusermount`, from the `fuse3` or `fuse` package).
Where FUSE is missing (containers, some minimal installs), add `--appimage-extract-and-run` as the
first argument: it extracts to a temporary folder and runs from there. It carries the window
libraries a minimal system may lack (libxkbcommon, libXcursor and others); like the
archive, it needs the same glibc, graphical session and driver.

**macOS.** The desktop app needs macOS 11 (Big Sur) or later: it links a system library that
macOS 11 added (`UniformTypeIdentifiers`), and on an older release it stops at launch with a
"Library not loaded" error. The command-line tool also runs on older releases: the Intel
archive's `bicraft-cli` ran on macOS 10.12. Apart from that run and the desktop app's offscreen
render on macOS 11, the macOS archives are built and smoke-tested on GitHub's macOS runners only;
the desktop app's window has not opened on a Mac by hand yet. They
are not signed with an Apple Developer ID nor notarized, so
macOS (Gatekeeper) refuses the first run of a downloaded program. Allow it once, either way:

- in Terminal, in the extracted folder: `xattr -dr com.apple.quarantine .` (removes the download
  mark from every file);
- or run `bin/bicraft-cli --version`, open System Settings › Privacy & Security, click Open
  Anyway, and run it again (the same for `bin/bicraft`); before macOS 15, a right click › Open on
  the file in Finder does the same.

`install.sh` copies `bin/` and `share/` under `~/.local` (or a prefix you give). There is no
`.app` bundle yet: start the desktop app from Terminal (`bicraft Sales.pbix`). When the
graphics card is one wgpu cannot use (seen on a 2014 Intel Mac: `WGPU error: Parent device is
lost`), the app starts again with OpenGL by itself; `bicraft --renderer gl` (or
`BICRAFT_RENDERER=gl`) asks for OpenGL from the start.

The archives are built by `cargo xtask dist`, locally or by the GitHub workflow
`.github/workflows/release.yml` for a `v*` tag; [docs/releasing.md](docs/releasing.md) describes
both. You can also build from source, as in [Getting started](#getting-started).

**From crates.io.** Not published yet. Once it is, the command-line tool and MCP server will also
install with Cargo (Rust 1.95 or newer):

```sh
cargo install bicraft-cli
```

Only `bicraft-cli` and the library crates it uses are published; the desktop app is not. A
`bicraft-cli` built from crates.io has no browser app (its `/app/` page says so) and usually no
commit in `--version`; use a release archive for the desktop app and the browser app
([docs/releasing.md](docs/releasing.md#cratesio)).

## Interoperability

BIcraft is an interoperability implementation. It builds on Microsoft's public specifications
(`[MS-XLDM]` and the Open Specifications), Microsoft's published schemas (PBIR/PBIP JSON, report
themes) and the TMDL/TMSL documentation, open-source code and data under their licences (MIT, Apache-2.0,
BSD-3-Clause, CC0, the SIL Open Font License and others, listed in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)) and black-box testing with Power BI
Desktop on our own synthetic files. The format notes are in [docs/formats/](docs/formats/).

The XPress9 codec (`crates/xpress9`) is a Rust port of the C source Microsoft published under the
MIT licence in [microsoft/Extensible-Storage-Engine](https://github.com/microsoft/Extensible-Storage-Engine).
The PBIR and report theme schemas, the best-practice rules and the Selawik fonts are Microsoft
releases under MIT or the SIL Open Font License, vendored unmodified with their licences. The
repository holds no other Microsoft code and no Power BI files authored by others; test
fixtures are generated by the project.

[docs/interoperability.md](docs/interoperability.md) describes the sources, the black-box testing
and the rules contributors follow.

**Trademarks.** Power BI, Power BI Desktop, Analysis Services and Microsoft are trademarks of the
Microsoft group of companies. BIcraft is an independent open-source project. It is not affiliated
with, endorsed by or sponsored by Microsoft. The names are used only to describe the file formats
BIcraft works with and the software it interoperates with, including in "Power BI alternative".

## The Crafting Apps

BIcraft follows the development method of the **Crafting Apps**, the free, open-source Rust
tools of the [ArtCraft](https://getartcraft.com/) team, in particular
[DeckCraft](https://github.com/storytold/deckcraft): the same rules for agents, the same
"everything is a command" engine, one egui UI for the desktop and the browser, and the same
quality gate. [docs/method.md](docs/method.md) compares the two and lists where BIcraft keeps a
stricter rule of its own. BIcraft is a separate project: it is not made, endorsed or supported
by the ArtCraft team, and it does not use the ArtCraft name or marks.

| App | What it's for | Code |
|---|---|---|
| **PhotoCraft** | Image editing: layers, masks, type and real PSD files | [GitHub](https://github.com/storytold/photocraft) |
| **VectorCraft** | Vector illustration | [GitHub](https://github.com/storytold/vectorcraft) |
| **FilmCraft** | Video editing, color and sound | [GitHub](https://github.com/storytold/filmcraft) |
| **LightCraft** | Photo library and raw development | [GitHub](https://github.com/storytold/lightcraft) |
| **PdfCraft** | Reading, organizing and protecting PDFs | [GitHub](https://github.com/storytold/pdfcraft) |
| **EffectCraft** | Motion graphics and visual effects | [GitHub](https://github.com/storytold/effectcraft) |
| **DesignCraft** | Page layout and publishing | [GitHub](https://github.com/storytold/designcraft) |
| **FigCraft** | Interface design and prototyping | [GitHub](https://github.com/storytold/figcraft) |
| **WordCraft** | Word processing and documents | [GitHub](https://github.com/storytold/wordcraft) |
| **SoundCraft** | Audio recording and editing | [GitHub](https://github.com/storytold/soundcraft) |
| **DeckCraft** | Presentations and slide decks | [GitHub](https://github.com/storytold/deckcraft) |
| **CADCraft** | Computer-aided design | [GitHub](https://github.com/storytold/cadcraft) |
| **GridCraft** | Spreadsheets and data | [GitHub](https://github.com/storytold/gridcraft) |
| **TextureCraft** | 3D texture painting | [GitHub](https://github.com/storytold/texturecraft) |
| **Craft Anything** | Agent tooling for driving and checking applications | [GitHub](https://github.com/storytold/craft-anything) |
| **BIcraft** (this repository, independent) | Power BI files from the command line and from AI agents | [GitHub](https://github.com/digorpeptra/BIcraft) |

## License and credits

BIcraft is dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
Copyright (c) 2026 the BIcraft contributors. Required notices are in [NOTICE](NOTICE).

Embedded third-party material keeps its own licence: each component is described in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md), every asset is listed with its author, source
and licence in [ATTRIBUTION.md](ATTRIBUTION.md), and the licence texts are under
[`licenses/`](licenses/). `bicraft-cli licenses` prints them.

BIcraft's icons, themes, custom visuals, screenshots, sample reports and test files are its own
work, drawn or generated in code on synthetic data. Apart from the open-licensed Microsoft
releases listed in THIRD_PARTY_NOTICES.md (the XPress9 source, JSON schemas, best-practice rules
and the Selawik font) and the Lucide icon set (ISC) of Insert › Icons, no Microsoft icons, logos, themes, templates, sample reports or files saved
from someone else's content are included.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in
the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without
any additional terms or conditions.
