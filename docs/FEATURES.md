# What BIcraft does

Create, read, change, check and convert Power BI files, in a window, a browser, on the command line or with an AI
agent. Power BI Desktop is not needed.

Read [what is not finished](limits.md) beside this page. The detail of each line, with how it was tested, is in
[every feature](dev/FEATURES.md).

- [Files](#files)
- [Reports](#reports)
- [Models](#models)
- [Data](#data)
- [Data sources and connectors](#data-sources-and-connectors)
- [Work as a team](#work-as-a-team)
- [Agents and scripts](#agents-and-scripts)

## Files

| File | Read | Written |
|---|:-:|:-:|
| PBIX, PBIT | yes | yes |
| PBIP project, with TMDL or TMSL and PBIR | yes | yes |
| `model.bim` | yes | yes |
| Reports in the older layout | yes | yes, also turned into PBIR |
| VPAX | yes | yes |
| `.pbids`, `.pq`, `.m`, `.pqt`, Dataflow Gen2 | yes | `.pbids` only |
| Excel workbook with a Power Pivot model | yes | no |
| Paginated report (`.rdl`) | its outline | no |
| PDF, PNG, CSV, XLSX | – | yes |

Any of the first four turns into another. Files are checked in Power BI Desktop.

## Reports

- **Pages**: size, background, tooltip and drillthrough pages, a layout for the phone.
- **Visuals**: bars, columns, lines, areas, combined charts, pies, treemaps, funnels, waterfalls, ribbons, scatter
  charts, gauges, KPIs, cards, tables, matrices, slicers, maps, decomposition trees, text, buttons, shapes and images.
- **[Nineteen visuals of its own](visuals.md)**, such as Sankey, box plot and org chart, which also work in Power BI.
- **Look**: themes, conditional formatting, data bars, icons, sparklines, a style for all of BIcraft's visuals at once.
- **Analysis**: averages and other lines, error bars, forecasts, anomalies, [explain a figure](analyze-point.md),
  visual calculations. Forecasts and anomalies are BIcraft's own estimates.
- **Reading**: cross-filtering, drill, bookmarks, focus, sorting, export to Excel or CSV, and
  [PDF and pictures](images-and-pdf.md).
- **[Nineteen templates](templates.md)** in English and French, and [a report of ideas](inspiration.md).
- **[Macros](macros.md)**: do it once, play it on another report.

## Models

- Tables, calculated columns and tables, measures, relationships, hierarchies, calculation groups, perspectives,
  translations, parameters, groups.
- Roles: which rows and which columns people see, and **View as** to try them.
- Date tables made in one step, and quick measures.
- DAX with completion, signatures and errors as you type; 438 of its 472 functions are computed, and the others are
  refused by name.
- Queries in DAX, and the model edited as TMDL text.
- [Changes to many objects at once](bulk-editing.md), and a list of what nothing uses.
- Best-practice rules, and a document that describes the model.

## Data

- A Power Query editor of its own, with a preview at each step, that runs without Power BI.
- Refresh of a whole report, of one table, or only of the new period. It can run [every night](guide/scheduled-refresh.md).
- Tables read live from a database (DirectQuery), which a page can read again by itself at an interval.
- Tables measured up to 100 million rows ([benchmarks](benchmarks.md)).

## Data sources and connectors

82 connectors run. Few have met a real account so far:

| Tried on | Sources |
|---|---|
| [Files of many programs](guide/files.md) | CSV, text, JSON, XML, Parquet, Excel (`.xlsx`, `.xlsm`, `.xls`, `.xlsb`), OpenDocument, saved web pages, ZIP, folders |
| Real servers | PostgreSQL, MySQL, MariaDB, SQL Server, ClickHouse, Trino, Db2, Spark, Hive, Impala, OpenSearch, FHIR, HDFS (in containers); Snowflake and Databricks (one account each) |
| BIcraft's own test servers only | Azure SQL, Synapse, Fabric, Dataverse, Business Central, Azure storage, Cosmos DB, Data Explorer, Resource Graph, Cost Management, Intune; SharePoint, OData, web pages, SDMX; BigQuery, Athena, Amazon S3, Delta Sharing, Elasticsearch; Oracle, SAP HANA, Vertica, Exasol, Netezza, Informix; Salesforce, Google Sheets, Google Analytics, Smartsheet; Active Directory, Analysis Services |
| BIcraft's own readers, not compared with Desktop | Access, SQLite, DuckDB, tables of a PDF, R data files |

[Every connector](dev/FEATURES.md#data-sources-and-connectors) says which sign-in it takes and what it leaves out.
[Sign in to a data source](guide/sign-in.md) says how to give your account.
On your computer, Databricks results over 25 MB come through the workspace's cloud storage, by links that hold a few minutes; a switch in
Data source settings turns this off.

## Work as a team

- [Compare two versions and merge branches](diff.md) by measure and by visual, with or without Git.
- [Several programs on one file](several-programs.md) without losing work, and [recovery](recovery.md) after a crash.
- [Profiles for test and production](guide/sources-env.md).
- A [server](guide/share.md) (preview) where people read reports [in a browser or on a phone](browser.md), each with
  their own rights, and which can show a report [inside another site](server/embedding.md).
- Seven languages: English, and automatic translations in French, German, Spanish, Portuguese, Japanese and Chinese
  that [wait for reviewers](dev/translating.md).

## Agents and scripts

- Everything the window does is a command, also for [the command line](agents/cli.md) and for
  [AI agents](agents/mcp.md).
- [Tests](agents/ci-tests.md) of a project in a pipeline: values, rules, performance.
- [Checks and completion](agents/lsp.md) in a text editor.
