# What is not finished or not tested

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
  (G258), and text boxes misplace the caret in Hebrew and
  Arabic text (G254).
- **Unsigned binaries.** The release archives are not code-signed (Windows SmartScreen may warn on
  first run; the macOS programs are not notarized, see [Installing](install.md)), and the Linux
  desktop app has not been run in a full desktop session.

Every known shortfall is listed in [docs/gaps.md](gaps.md), and
[docs/standing.md](standing.md) scores each area from 0 to 5 against Power BI Desktop; the
plan is in [ROADMAP.md](../ROADMAP.md).
