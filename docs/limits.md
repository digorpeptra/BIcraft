# What is not finished or not tested

BIcraft is before its version 1.0. This page says what to check before you rely on it.

- **Queries.** 438 of the 472 DAX functions are computed; the others are refused by name. An unusual model can make a
  query slow, or stop it at its time limit.
- **Tables read live (DirectQuery).** They give the same figures as the same rows imported on PostgreSQL, MySQL,
  MariaDB, SQL Server, ClickHouse, Trino, Db2 and Spark. They were not compared with Power BI Desktop. Some visuals still read
  many rows, up to a limit.
- **Data sources.** Ten kinds of database were read on real servers in containers, Snowflake and Databricks on one
  account each.
  Every other database, cloud service and web connector ran only against BIcraft's own test servers: no real Microsoft
  tenant, Azure SQL, SharePoint Online, Fabric or Google account, no company domain, no Kerberos
  ([the list](FEATURES.md#data-sources-and-connectors)). R scripts were never run.
- **Large tables.** A table of 20 million rows made by BIcraft opens in Desktop. A refresh of more than 16.7 million
  rows was not opened there. A sort or a merge past the memory waits on the
  disk; the packed columns of a table being loaded stay in memory until they are written.
- **Server and Kubernetes: a preview.** Sign-in was tried with Keycloak, Dex and oauth2-proxy on one machine, with no
  cloud provider. Kubernetes was tried on a local cluster of one node. Several copies of the server do not share their
  limits nor their sign-ins.
- **Power BI.** Files and visuals are checked in Power BI Desktop, not in the Power BI service nor in Report Server.
  BIcraft's visuals are not certified, so the service does not export them to PowerPoint or PDF.
  Their icons, images, coloured zones, parts placed by hand and visual identities were not opened in Power BI Desktop yet.
- **Key influencers, Q&A and smart narrative** are not computed as Power BI does ([key influencers](analyze-point.md#the-key-influencers-visual)).
  A custom visual made by others shows its name and fields, not its drawing.
- **macOS and Linux.** On a Mac the command line was used by hand, the window was not: it is only checked by
  automatic tests. On Linux the app was not used in a full desktop session.
- **Not signed.** Windows may warn at the first start, and macOS asks for a permission ([installing](install.md)).
- **Languages.** Six of the seven languages of the window wait for a native reader. Japanese and Chinese need a font
  of the computer, or of the server for a browser.

## Left out on purpose

Looked at on 2026-12-31 and kept as it is until somebody needs it ([each, with its reason](dev/limits.md#left-out-on-purpose)):

- the model of a report linked to a model published in the Power BI service: BIcraft edits its pages only;
- starting DAX Studio or Tabular Editor from BIcraft: they expect Desktop's engine;
- a reader who changes a visual's fields or type for themselves;
- web pages that need a browser to be read (`Web.BrowserContents`);
- a report edited on a phone: there it is read.

[Every known gap](gaps.md) is listed one by one, [the comparison with Power BI Desktop](standing.md) gives each area a
mark from 0 to 5, and the [roadmap](../ROADMAP.md) says what comes next. The same page with its evidence:
[limits, for developers](dev/limits.md).
