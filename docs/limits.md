# What is not finished or not tested

BIcraft is before its version 1.0. This page says what to check before you rely on it.

- **Queries.** 439 of the 472 DAX functions are computed; the others are refused by name. An unusual model can make a
  query slow, or stop it at its time limit. BIcraft rounds a sum of decimal numbers once, Desktop at each step: where large
  numbers cancel out, the two can differ. Prices multiplied by a rate in `SUMX` can differ from Power BI by a ten-thousandth
  on some rows. Two slicers on columns of one table are read as Power BI reads them; three columns,
  two tables that lead one to the other and a live database follow the same rule, which was not seen there.
- **Tables read live (DirectQuery).** They give the same figures as the same rows imported on PostgreSQL, MySQL,
  MariaDB, SQL Server, ClickHouse, Trino, Db2 and Spark. They were not compared with Power BI Desktop. Some visuals still read
  many rows, up to a limit. An amount beyond 900 trillion on one row can give a number where Power BI gives an error.
  A page can ask its sources again at an interval, or when a measure changes.
- **A summary table (user-defined aggregation) beside facts read live.** Where facts have a key that is missing from an imported dimension,
  the row without a name can show another value than the facts themselves give. What Power BI shows there is not known yet.
- **Data sources.** Ten kinds of database, OpenSearch, FHIR and HDFS were read on real servers in containers, Snowflake and Databricks on one
  account each.
  Every other database, cloud service and web connector ran only against BIcraft's own test servers: no real Microsoft
  tenant, Azure SQL, SharePoint Online, Fabric or Google account, no company domain, no Kerberos
  ([the list](FEATURES.md#data-sources-and-connectors)). R scripts were never run.
- **Large tables.** A table of 20 million rows made by BIcraft opens in Desktop. A refresh of more than 16.7 million
  rows was not opened there. A sort or a merge past the memory waits on the
  disk; the packed columns of a table being loaded stay in memory until they are written.
- **Scatter charts of many points.** Past 10,000 points they are a heat map of every row, in BIcraft. Asked for one by one, 100,000 points at most are drawn, a sample of more, and the chart says it. A point that others hide does not
  answer the pointer: the one over it does. In Power BI, BIcraft Scatter+ is given 30,000 rows at most, and a map by the names of places shows its first 1,000 rows in BIcraft.
- **Long tables on a page.** A table of millions of rows shows its first rows, and makes the others when you scroll far
  down or search. Sorted by a share, a rank or another value that its own rows do not bound, a table of many millions of
  rows can be refused.
- **Server and Kubernetes: a preview.** Sign-in was tried with Keycloak, Dex and oauth2-proxy on one machine, with no
  cloud provider. Kubernetes was tried on a local cluster of one node. Several copies of the server share their sign-ins when they
  share a folder, never their limits. Unsaved edits put aside by a server that stops may not be offered by the one that takes its place at that very moment:
  the next opening offers them, whole. The server has no timetable of refreshes: [your system's does it](guide/scheduled-refresh.md).
- **Power BI.** Files and visuals are checked in Power BI Desktop, not in the Power BI service nor in Report Server.
  BIcraft's visuals are not certified, so the service does not export them to PowerPoint or PDF.
  They were opened in Power BI Desktop with their motifs, icons, shapes and visual identities, not in high contrast.
  A dark theme, or a colour given to a page, can be lighter there than in BIcraft.
  Without a visual identity, the base theme of the report can change their legend, gridlines and label colours there.
- **Key influencers, Q&A and smart narrative** are not computed as Power BI does ([key influencers](analyze-point.md#the-key-influencers-visual)).
  A custom visual made by others shows its name and fields, not its drawing.
- **macOS and Linux.** On a Mac the command line was used by hand, the window was not: it is only checked by
  automatic tests. On Linux the app was not used in a full desktop session.
- **Not signed.** Windows may warn at the first start, and macOS asks for a permission ([installing](install.md)).
- **Languages.** Six of the seven languages of the window wait for a native reader. Japanese and Chinese need a font
  of the computer, or of the server for a browser.

## Left out on purpose

The maintainers looked at each of these on 2026-12-31. It stays as it is until somebody needs it.

- **A report linked to a model published in the Power BI service.** BIcraft edits its pages, never its model: it does not sign in
  to the service.
- **Starting DAX Studio or Tabular Editor.** They expect Desktop's engine, which BIcraft does not have. They open the files it
  saves.
- **A reader who changes a visual's type or fields for themselves.** The report's setting for it is written in the file and does
  nothing in BIcraft. To keep a visual's data from being exported, use the report's **Export data** setting: hiding the visual's menu
  is not enough. The app and a report shown in another site open as the author saved the report, not as the reader left it.
- **Web pages that need a browser** (`Web.BrowserContents`). `Web.Contents`, `Web.Page` and `Html.Table` read a page's own text.
- **A table that has both a query and a DAX partition** is not loaded again, and says why. The loading of a table that holds
  measures cannot be turned off.
- **Live tables over more than five relationships**, and some divisions by zero, read the rows instead of the totals: the figures
  are right, the visual is slower.
- **A report edited on a phone.** There it is read.
- **Smaller limits**, one line each: [what stays as it is](dev/kept-limits.md).

[Every known gap](gaps.md) is listed one by one, [the comparison with Power BI Desktop](standing.md) gives each area a
mark from 0 to 5, and the [roadmap](../ROADMAP.md) says what comes next.
