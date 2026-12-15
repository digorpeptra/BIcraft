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
policies, DAX user-defined functions, model settings, generated date tables (DAX or M, fiscal and
ISO weeks, holidays, marked and related in one step: `model.add_date_table`). Renames rewrite the DAX that uses them;
undo and redo, atomic batches, auto-recovery ([recovery.md](recovery.md)). Copy objects between
files (`objects.import`); find what is used and what is not (`model.usage`, `model.unused`);
follow a field, measure or column back through DAX, relationships and Power Query steps to its
source (`model.lineage`, Show lineage); write a data dictionary of the model with where each
object is used, as Markdown, one searchable HTML file or an Excel workbook (`model.document`, File ›
Export › Document the model);
best-practice rules (`model.analyze`, [formats/bpa.md](formats/bpa.md)).

**Edit a model in bulk.** Find and replace across the model's DAX (`model.replace_dax`: text or
regular expression with groups, case, whole word; measures, calculated columns and tables, and on
request calculation items, KPI expressions, DAX functions, dynamic format strings and row filters;
a scope by table, display folder or name; a preview before and after; every new expression
validated by the DAX binder, one undo step). New measures from a template for many base measures
(`measure.from_template`: `{measure}`, `{table}`, `{date}`, a name pattern, ready templates for
year to date, month to date, previous year and year-over-year change, collisions refused or
skipped). The same properties on up to 10,000 selected objects (`model.set_properties`), renames
that rewrite DAX, atomic `batch`, calculation groups, perspectives and translations (with a CSV or
XLSX spreadsheet for translators: `translations.export`, `translations.import` with a preview and
one undo step), best-practice
rules (`model.analyze`), clean-up of what nothing uses (`model.unused`, `model.remove_unused`),
TMDL scripts of any objects (`tmdl.script`, `tmdl.apply`) and DAX layout (`dax.format`). The app
has a dialog for each new command (the Modeling tab, the command palette, the Model explorer's
menu on selected measures).

**Reports.** Pages (report, tooltip, drillthrough; size, background, wallpaper, hidden), visuals
with their field wells, summarization and Show value as, every formatting option checked against
a catalogue ([formats/visual-options.md](formats/visual-options.md)), conditional formatting,
value styles (colours, table-cell icons and images kept on a column by value, list or range, and written into every visual
that shows it as Desktop's own per-value colours and Field value formats:
[formats/value-styles.md](formats/value-styles.md)), analytics lines, small multiples, visual, page and report filters, interactions, bookmarks, sync
slicer groups, text boxes, images, buttons and their actions, groups, mobile layout, themes,
sparklines, visual calculations, custom visual import (`.pbiviz`), and declarative, idempotent
report building (`report.apply`). Thirteen built-in report templates in English and French
(retail, finance P&L, SaaS, sales pipeline, supply chain, marketing, people, hospital, project
portfolio, plant, energy, charity, support): a model with synthetic data, measures, a theme and a
finished report, its dates moved to the last complete month, from File › New's gallery or
`template.new` ([templates.md](templates.md)).

**Power Query.** BIcraft's own M evaluator in Rust (`crates/data`, [formats/data-sources.md](formats/data-sources.md)):
the language, a library checked against Desktop's M engine (see [DAX and M engines](#dax-and-m-engines)),
`#shared`, `#sections` and `Expression.Evaluate` (queries read lazily, inside the firewall; G108),
the privacy firewall, query folding for the database connectors; the Power Query editor (steps,
transforms, preview, profiling, dependencies, query groups), the Navigator, `.pbids` files and
the Advanced editor with formatting, completion and signature help.

**Refresh.** `model.refresh` runs a model's import partitions in BIcraft's evaluator and writes
the rows into a PBIP's data cache or a PBIX's `DataModel` (`bicraft-cli refresh`). A connector
runs only when the caller allows its family. DirectQuery tables can be read live from allowed
sources, with filters and simple aggregates sent to the source (not compared with Desktop, G10).
A refresh, of a project or a PBIX, loads its import tables in parallel (File › Options › Data
load › Parallel loading of tables; a PBIX writes the bytes a serial refresh writes) and applies
the Data load relationship options: SQL Server, PostgreSQL and MySQL foreign keys become
relationships on first load and are updated or deleted on later refreshes; Get data's Load and
Close & Apply autodetect the relationships of the tables they add, a refresh none, with the
matching rules Desktop 2.160.1233.0 was seen to follow (G106).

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
| Icons (Insert › Icons: 2,177 Lucide icons, EN and FR search, theme or hex colour; `icon.add`) | supported | supported | Stored as an SVG image visual; not opened in Desktop yet, colour fixed at insertion (G147) |
| Bookmark navigator | supported | not drawn | |
| Decomposition tree | supported | not drawn | Desktop's scroll steps and some formatting need Desktop (G34) |
| Maps: map, filled map, shape map, Azure Maps | partial | not drawn | Offline only: countries and Natural Earth places, custom TopoJSON or GeoJSON shape maps; no online tiles (G92) |
| Key influencers | partial | not drawn | BIcraft's own estimate, opt-in ([key-influencers.md](key-influencers.md), G33) |
| Gantt chart (preview) | partial | not drawn | No scrolling or zoom axis; not compared with Desktop (G99) |
| Custom visuals (`.pbiviz`) | partial: a placeholder with the package's icon and name | not drawn | Desktop runs them; BIcraft never runs a custom visual's script (G80) |
| Q&A, smart narrative | not drawn | not drawn | (G131) |
| Python and R visuals; Power Apps, Power Automate, paginated report and metrics visuals | out of scope | out of scope | BIcraft never runs a visual's script; the others need a closed service |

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
| BIcraft Line / Area+, Waterfall+, Gauge / KPI+, Scatter+ | Text format cards seen in Desktop on nine of the fourteen visuals (G119); every chart-pack visual takes every colour it draws in its format pane, with gridlines, plot area and outlines where it has them, and BIcraft's Format pane has their cards; a Tooltips well on the Scatter+, Line / Area+, Marimekko, Waterfall+ and Gauge / KPI+; but no colour from a measure (fx) (G151) |

All fourteen write numbers in the report's locale; their names exist in English and French only.
`bicraft-cli visual export` writes their `.pbiviz` files for Desktop's import; they are not
certified and not in Microsoft's store (by the maintainers' decision).

## Data sources and connectors

A connector runs only when the caller allows its family (`allow_connectors`); naming any other
source is an error that `try` cannot catch, and the query text is kept as written. Of about 211
connectors in Desktop 2.160's Get data, 40 run (G21).

| Source | M functions | How it is tested |
|---|---|---|
| Text and CSV files, folders | `File.Contents`, `Csv.Document`, `Lines.*`, `Folder.Files`, `Folder.Contents` | Unit and fuzz tests; CSV streamed into coded columns; refreshed PBIX opened in Desktop (20 M rows) |
| Excel workbooks (`.xlsx`) | `Excel.Workbook` | Unit tests; an Excel-sourced refresh opened in Desktop (G50). `.xls` and `.xlsb` are not read |
| JSON, XML | `Json.Document`, `Xml.Tables`, `Xml.Document` | Unit and hostile-input tests (no DTD, no external entities); XML shapes are BIcraft's reading of the public reference. Get data's XML entry lists the root element and each nested element path as a table (BIcraft's own Navigator queries, not compared with Desktop, G58) |
| Web pages, web APIs | `Web.Contents`, `Web.Page`, `Html.Table` | `Web.Contents` against a local test server (`crates/webdata/tests/http_server.rs`), the HTML readers by unit tests; no real site compared with Desktop |
| OData v2, v3, v4 | `OData.Feed` | A local test server; navigation, complex and collection columns not read (G69) |
| SharePoint | `SharePoint.Files`, `SharePoint.Contents`, `SharePoint.Tables` | A local test server and a local sign-in provider; no real tenant (G69, [formats/sharepoint.md](formats/sharepoint.md)) |
| Hadoop File System (HDFS) | `Hdfs.Files`, `Hdfs.Contents` (the name node's WebHDFS REST API) | A fake name node only (`crates/webdata/tests/hdfs.rs`); **untested** against a real cluster; anonymous or the web credential stored for the URL, no Kerberos; the columns of `Folder.Files`, contents read when used through the data node redirect (same scheme only); Get data's *Hadoop File (HDFS)* entry; the Navigator's M not compared with Desktop (G21, G58, [formats/hdfs.md](formats/hdfs.md)) |
| SQL Server | `Sql.Database`, `Sql.Databases` | A fake TDS server (`crates/sqlserver/tests/fake_tds.rs`), SQL, Entra ID and NTLM logins; no real domain, no Kerberos (G68, [formats/tds.md](formats/tds.md)) |
| PostgreSQL | `PostgreSQL.Database` | A fake server (`crates/postgres/tests/fake_pg.rs`), and one local test server when `BICRAFT_POSTGRESQL_TEST_SERVER` is set; no Kerberos or GSSAPI (G21) |
| Snowflake | `Snowflake.Databases` | A fake account (`crates/snowflake/tests/sql_api.rs`), and one trial account when `BICRAFT_SNOWFLAKE_LIVE_DIR` is set; programmatic access token only (G21). Get data's Snowflake entry (token entered for the host, Navigator) is tested against the fake only (G58) |
| Databricks | `Databricks.Catalogs`, `Databricks.Query` and the multi-cloud forms | A fake warehouse (`crates/databricks/tests/statement_api.rs`); **untested** against a real workspace (G21). Get data's Databricks entry (token entered for the host, Navigator) is tested against the fake only (G58) |
| MySQL | `MySQL.Database` | A fake server (`crates/mysql/tests/`), and MySQL 8.4 in WSL once by hand (TLS, both sign-in methods); not compared with Desktop's connector (G21, [formats/mysql.md](formats/mysql.md)) |
| MariaDB | `MariaDB.Contents` (the MySQL connector's client) | The fake MySQL server's MariaDB mode only; **untested** against a real MariaDB server; TLS with a user and password (`mysql_native_password`, or the password inside TLS); navigation by `Name`/`Kind`, every database or one (`server;database` too); MySQL's folded queries and DirectQuery's grouped query; Get data's MariaDB entry; the Navigator's M not compared with Desktop (G21, G58, [formats/mysql.md](formats/mysql.md) *MariaDB*) |
| Vertica | `Vertica.Database` (the PostgreSQL connector's client in its Vertica mode) | The fake PostgreSQL server's Vertica mode only; **untested** against a real Vertica server; TLS (the PostgreSQL settings) with a user and password (SHA-512, MD5, or the password inside TLS); navigation by schema then table (`Name`/`Kind`), simple queries with text results, folded queries and DirectQuery's grouped query in Vertica's SQL (sorts not folded); no native query or foreign keys; Get data's Vertica entry; the Navigator's M not compared with Desktop (G21, G58, [formats/vertica.md](formats/vertica.md)) |
| ClickHouse | `ClickHouse.Database` (ClickHouse's HTTP interface) | A fake HTTP server only (`crates/clickhouse/tests/`); **untested** against a real ClickHouse server or ClickHouse Cloud; HTTPS with a user and password in headers; navigation by database then table (`Name`/`Kind`), every database or one; answers streamed and bounded in rows, bytes and time; folded queries and DirectQuery's grouped query in ClickHouse's SQL (Currency rounding as an exact `Decimal128`); no native query; Get data's ClickHouse entry; the Navigator's M not compared with Desktop (G21, G58, [formats/clickhouse.md](formats/clickhouse.md)) |
| Google BigQuery | `GoogleBigQuery.Database` (BigQuery's REST API v2) | A fake REST server only (`crates/bigquery/tests/`); **untested** against real BigQuery; an OAuth access token as a bearer header (no service-account key or browser sign-in); navigation by project, dataset and table or view; queries in the billing project, polled and read page by page, bounded in pages, bytes, rows and time; folded queries and DirectQuery's grouped query in GoogleSQL (Currency rounding by an exact `NUMERIC`); no native query or Storage API; Get data's Google BigQuery entry; the Navigator's M not compared with Desktop (G21, G58, [formats/bigquery.md](formats/bigquery.md)) |
| Starburst (Trino) | `StarburstPresto.Contents` (Trino's HTTP client protocol) | A fake coordinator only (`crates/trino/tests/`); **untested** against a real Starburst or Trino server; HTTPS with a user and an optional password (basic authentication, never sent over plain HTTP); the `Catalog` option and `ExtraConnectionString`'s TLS properties, no `Role`, proxy, access token, Kerberos or OAuth; navigation by catalog, schema, then table (`Name`/`Kind`); `nextUri` pages bounded in rows, bytes and time and cancelled when stopped early; folded queries and DirectQuery's grouped query in Trino's SQL; no native query; Get data's Starburst entry; the Navigator's M not compared with Desktop (G21, G58, [formats/trino.md](formats/trino.md)) |
| Azure Data Explorer (Kusto) | `AzureDataExplorer.Contents`, `AzureDataExplorer.Databases`, `Kusto.Contents`, `Kusto.Databases` (the Kusto REST API) | A fake REST server only (`crates/kusto/tests/`); **untested** against a real cluster; HTTPS with a Microsoft Entra access token as a bearer token: entered (kept in memory, not renewed), from BIcraft's own sign-in (`source.sign_in {kind: kusto}`, renewed), or `BICRAFT_KUSTO_TOKEN`; navigation by database then table (`Name`), every database or one; a query argument run as given; the v2 answer streamed and bounded in rows, bytes and time, partial failures reported; folded queries and DirectQuery's grouped query in KQL (no joins, row expressions or text order); the options `MaxRows`, `MaxSize`, `NoTruncate`, `AdditionalSetStatements`, `Timeout`, `ClientRequestIdPrefix` (`CaseInsensitive=true` refused); no `AzureDataExplorer.KqlDatabase` or native query; Get data's Azure Data Explorer entry; the Navigator's M not compared with Desktop (G21, G58, [formats/kusto.md](formats/kusto.md)) |
| Azure Blob Storage, Azure Data Lake Storage Gen2 | `AzureStorage.Blobs`, `AzureStorage.DataLake`, `AzureStorage.BlobContents`, `AzureStorage.DataLakeContents` (the Storage REST API) | A fake storage server only (`crates/azstorage/tests/`); **untested** against a real account; HTTPS with the account key (Shared Key), a Microsoft Entra access token (entered, from BIcraft's own sign-in, `source.sign_in {kind: azurestorage}`) a shared access signature (HTTPS only, or a loopback emulator) or anonymous access, kept in memory; containers then blobs, or a Data Lake folder's files (flat or `HierarchicalNavigation`), as files tables whose `Content` the file functions read; listings paged and bounded; Get data's Azure Blob Storage and Azure Data Lake Storage Gen2 entries list containers, or a container's or folder's files and its CSV files appended, tested against the fake only; no service principal or Table Storage; Data Lake files' `Date created` null; columns and Navigator M not compared with Desktop (G21, G58, [formats/azure-storage.md](formats/azure-storage.md)) |
| IBM Db2 | `DB2.Database` | A fake DRDA server only (`crates/db2/tests/`); **untested** against a real Db2 server; TLS with a user id and password only; large objects, `XML` and `DECFLOAT` refused (G21, [formats/db2.md](formats/db2.md)) |
| IBM Informix | `Informix.Database` (the Db2 connector's DRDA client) | The fake DRDA server's Informix mode only; **untested** against a real Informix server; the server's DRDA port named, TLS with a user id and password; navigation from `systables`, folded queries and DirectQuery's grouped query in Informix's SQL (`SELECT FIRST n`, `MDY` dates, unquoted lower-case names); Get data's IBM Informix database entry (G21, G58, [formats/db2.md](formats/db2.md) *IBM Informix*) |
| SAP HANA | `SapHana.Database` | A fake server only (`crates/hana/tests/`); **untested** against a real SAP HANA server or HANA Cloud; TLS (always for HANA Cloud hosts) with a user and password (SCRAM) only; tables and views by schema, no packages or calculation views in the Navigator; large objects and spatial values refused; Get data's SAP HANA database entry, DirectQuery's grouped query and `Value.NativeQuery` without parameters (G21, [formats/hana.md](formats/hana.md)) |
| Exasol | `Exasol.Database` | A fake server only (`crates/exasol/tests/`); **untested** against a real Exasol server; Exasol's JSON API over a WebSocket, TLS when `encrypted` is `"Yes"` (a certificate fingerprint in the server text pins it), a user and a password encrypted with the server's RSA key; host lists and ranges tried in order, no ODBC data source names; schemas, then tables and views (`Name`/`Kind`); intervals, geometries and hash types read as text; Get data's Exasol entry, folded queries and DirectQuery's grouped query in Exasol's SQL, `Value.NativeQuery` without parameters (G21, [formats/exasol.md](formats/exasol.md)) |
| Spark, Impala | `ApacheSpark.Tables`, `Impala.Database` | A fake HiveServer2 server only (`crates/hive/tests/`); **untested** against a real Spark Thrift server, Impala daemon or HiveServer2; Thrift over TCP (SASL `PLAIN`, or Impala's anonymous access) with TLS, or over HTTP(S) with basic authentication (`SparkProtocol.HTTP`); no Kerberos; Get data's Spark and Impala entries, whose Navigator queries are the ones Power BI Desktop 2.160 wrote against the same fake server (2026-12-14, [formats/desktop-connectors.md](formats/desktop-connectors.md)), `SparkProtocol.Standard` and `SparkProtocol.HTTP`, DirectQuery's grouped query and `Value.NativeQuery` without parameters (G21, [formats/hiveserver2.md](formats/hiveserver2.md)) |
| Hive LLAP, Azure HDInsight Interactive Query | `ApacheHiveLLAP.Database`, `AzureHiveLLAP.Database` (the Spark and Impala connectors' HiveServer2 client) | A fake HiveServer2 server only; **untested** against a real Hive LLAP server or HDInsight cluster; one database's tables and views, the Standard (TCP, SASL `PLAIN`) or HTTP Thrift transport as `0` or `2` (numbers not checked against Desktop), Azure over HTTPS (port 443, path `/hive2`); a user and password, no Kerberos; Get data entries, DirectQuery's grouped query, `Value.NativeQuery` without parameters (G21, [formats/hiveserver2.md](formats/hiveserver2.md)) |
| Azure SQL database, Azure Synapse Analytics SQL, Azure SQL Managed Instance | `Sql.Database` (the SQL Server connector) | Get data entries of their own; always encrypted, Entra ID through `FEDAUTH`; tested against the fake TDS server only, **no real Azure service tried** (G21, [formats/tds.md](formats/tds.md)) |
| Dataverse | `CommonDataService.Database` (the SQL Server connector, over the environment's TDS endpoint) | A Get data entry of its own; Microsoft Entra sign-in only, the environment's tables by logical name, folded `SELECT`s, `Value.NativeQuery` limited to Dataverse's read-only SQL (writes refused before sending); tested against the fake TDS server only, **no real environment tried**; no environment list, no legacy `Cds.Entities` (G21, [formats/tds.md](formats/tds.md) *Dataverse*) |
| Common Data Service (legacy), Dynamics 365 Business Central | `Cds.Entities`, `Dynamics365BusinessCentral.ApiContentsWithOptions` (the OData connector) | Get data entries of their own; Microsoft Entra sign-in only; a Dataverse environment's Web API (entity sets, a `_display` label column per choice field, columns in name order) and Business Central's API v2.0 or a custom route (companies, then each company's entity sets; an environment must be given); fake OData services only, **no real environment or tenant tried**; `DynamicsNav.Contents` refused (G21, [formats/dynamics.md](formats/dynamics.md)) |
| Azure Database for PostgreSQL, Azure Database for MySQL | `AzurePostgreSQL.Database`, `AzureDatabaseForMySQL.Database` (the PostgreSQL and MySQL connectors) | Get data entries of their own; TLS required (refused before connecting when turned off), `user@server` names and an Entra access token as the password; tested against the fake servers only, **no real Azure server tried** (G21, [formats/data-sources.md](formats/data-sources.md), [formats/mysql.md](formats/mysql.md)) |
| Amazon Redshift | `AmazonRedshift.Database` (the PostgreSQL connector) | A Get data entry of its own; TLS required (refused before connecting when turned off), port 5439 by default, schema then table navigation, Redshift's SQL dialect for folded queries and DirectQuery; tested against the fake PostgreSQL server only, **no real Redshift tried** (G21, [formats/data-sources.md](formats/data-sources.md), *Amazon Redshift*) |
| Parquet files | `Parquet.Document`, `Parquet.Metadata` | Unit, round-trip and fuzz tests over files of BIcraft's own test writer (every encoding, codec and page version); flat columns only, nested and repeated ones refused; `Parquet.Metadata` gives the footer named as the Parquet specification names it (no Microsoft page gives its shape), nested files included; not compared with Desktop (G21, [formats/parquet.md](formats/parquet.md)) |
| Native queries | `Value.NativeQuery` on a database of SQL Server, PostgreSQL, MySQL, Snowflake or Databricks, and on an SAP HANA, Exasol, Spark, Impala or Hive LLAP server (no parameters, no folding) | The connector's own query path, with parameters (SQL Server records, PostgreSQL records or lists bound to placeholders, MySQL records or lists bound to a prepared statement, Snowflake lists, Databricks records) and `EnableFolding` (folds further for SQL Server, PostgreSQL and MySQL); tested over an in-memory connector, the statements written and the PostgreSQL and MySQL fake servers; not run against a real server, not compared with Desktop (G108, [formats/data-sources.md](formats/data-sources.md)) |
| Foreign keys | `Tables.GetRelationships` over the tables of SQL Server, PostgreSQL or MySQL as navigated | The foreign keys among them from the source's catalog, multi-column keys in key order; other connectors' tables, changed tables and native queries refused with the reason; tested on each connector's fake server, not run against a real server, not compared with Desktop (G108, [formats/data-sources.md](formats/data-sources.md)) |
| Arrow files | `Arrow.Document`, `Arrow.FromBinary`, `Arrow.ToBinary` | IPC files and streams, flat columns and dictionaries; tested on files BIcraft's tests assemble and on its own writer's streams, not on another implementation's (G108, [formats/arrow.md](formats/arrow.md)) |
| PDF files | `Pdf.Tables` | Each page of an unencrypted PDF as a navigation row (`Id`, `Name`, `Kind` "Page", `Data`), its text in rows by baseline and columns by gaps (BIcraft's own rules), fonts with a `ToUnicode` map or a standard encoding, `StartPage`/`EndPage`; then the tables found inside pages (`Kind` "Table": ruled grids and aligned text, joined across pages with `MultiPageTables`, BIcraft's own rules); pages whose text cannot be known, and image-only pages, give the reason in `Data`; encrypted files refused; tested on files BIcraft's tests write and by a fuzz smoke test, not compared with Desktop (G108, [formats/pdf.md](formats/pdf.md)) |
| Access databases | `Access.Database` on Jet 4 (`.mdb`) and ACE (`.accdb`) files; Get data's *Access database* entry (`source.navigate {kind: access}`), load and refresh | The user tables as a navigation table (`Name`, `Data`, `Schema`, `Item`, `Kind`), each table read when first used, its rows typed, deleted rows left out, long memos read across pages; saved queries' SQL rebuilt from `MSysQueries` and the simple ones run (one table or a join on equal columns, columns, `WHERE`, `LIKE`, `ORDER BY`, `DISTINCT`, `TOP`; their rows compared with the Access engine's on the fixtures), the others errors saying why with their SQL; OLE, attachment and multi-value cells are errors; encrypted and password-protected files refused; tested on databases BIcraft's script created with the Access database engine and by a fuzz smoke test, not compared with Desktop (G108, [formats/access.md](formats/access.md)) |
| SQLite database files | `Odbc.DataSource` and `Odbc.Query` with a SQLite ODBC driver named in the connection string, read by BIcraft without the driver; Get data's *SQLite database* entry (`source.navigate {kind: sqlite}`), load and refresh (issue #22) | The tables and views as a navigation table, each table typed by its declared columns (INTEGER `Int64.Type`, REAL and NUMERIC `number`, TEXT `text`, BLOB `binary`, no type and date, time or boolean names `any`), values kept as stored; `WITHOUT ROWID` tables read; a WAL-mode file read with its `-wal` file's committed frames; views that are `SELECT * FROM` a table load, other views are listed but not loadable; `Odbc.Query` runs `SELECT * FROM <table>` only; other ODBC drivers never run. Power BI Desktop has no SQLite connector: it runs the same M through a third-party SQLite ODBC driver. Tested on databases written by SQLite itself and by a fuzz smoke test; not compared with Desktop ([formats/sqlite.md](formats/sqlite.md)) |
| R data files | `RData.FromBinary` on R workspaces (`.RData`, `.rda`) and `.rds` files, XDR format versions 2 and 3, plain or gzip | A record of the data frames, each a table typed from its columns (logical, integer, double, text, factors as text, `Date`, `POSIXct` at UTC), R's `NA` as null; other objects left out; list, complex, raw, matrix and `integer64` columns are errors in their cells; bzip2, xz and the ASCII and native formats refused by name; tested on files written by the MIT Python package `rdata`, on streams BIcraft's tests write and by a fuzz smoke test; R itself not run, not compared with Desktop (G108, [formats/rdata.md](formats/rdata.md)) |
| Python and R scripts | `Python.Execute` and `R.Execute` in Power Query, with the user's own interpreter, only when the caller allows it (`allow_connectors: ["python"]` / `["r"]`), never in server mode | Each table of the arguments record becomes a data frame named by its field (pandas, base R), every data frame the script leaves comes back as a `Name`/`Value` navigation table, types kept (whole numbers, numbers, text, logicals, dates, date-times, times; nulls), the interpreter's error output as a catchable error, the evaluation's deadline and caps applied (at most 30 minutes); interpreter from `BICRAFT_PYTHON_HOME` / `BICRAFT_R_HOME` or the PATH. Python tested with pandas; R not run yet (no R on the build machine); no Options page or Run script button yet; not compared with Desktop (G108, [formats/scripts.md](formats/scripts.md)) |
| ODBC, Oracle and every other connector | named and type-checked | **Not run**: reported as external sources (G21) |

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
  query, leftover and RLS corpora in [dax-oracle.md](dax-oracle.md)). Visual calculations are checked on tables, matrices, charts with a legend and small multiples (G71); a calculation with an error in a cell, or a chart with a legend and two values, puts the visual in error as Power BI Desktop does. Their window functions walk visuals of up to a million rows in linear time, the rows past the row limit included.
- **Query detail** (G149): `dax.evaluate {detail: true}` (CLI `dax-query --detail`, MCP
  `evaluate_dax_query {detail}`), the DAX query view's Query detail and each row of the
  Performance analyzer split a query's time between BIcraft's column-store requests and the rest
  of its evaluation, and list each request (table, columns, filters pushed into it, rows scanned
  and returned, time, cache hit), with the rows handed to the evaluation. BIcraft's own
  measurements of its own engine ([mcp.md](mcp.md#query-detail)).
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
- **Server mode** (`bicraft-cli serve --root DIR`): a confined workspace over HTTP, or HTTPS served
  by the server itself (`--tls-cert`, client certificates optional or required), with editor and reader roles,
  model roles (row-level and object security, the model's metadata included) applied to readers
  by their grants,
  concurrent sessions, auto-recovery, viewer exports under the role policy
  ([server-mode.md](server-mode.md), [auth.md](auth.md)). OIDC sign-in is tested only against a
  local test provider; the Kubernetes image, Helm charts and controller only in a local kind
  cluster ([kubernetes.md](kubernetes.md)): a preview, **untested** in production. What is
  protected, from whom, and what is left to the operator: [threat-model.md](threat-model.md).
- **Not covered**: publishing to the Power BI service or Report Server (**untested**; the service
  is a closed one), Python and R visuals, Copilot and other service-only features.
