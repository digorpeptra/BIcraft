# What is not finished or not tested

- **Not a full Analysis Services engine.** BIcraft's DAX evaluator answers 438 of the 472 functions and
  refuses the others by name (G442). An unusual model can make a query slow, or stop it at its time
  limit (G490). DirectQuery tables are read live only from sources the session allows; many visuals are
  grouped at the source, the rest read rows (capped). They give what the same rows give imported on
  PostgreSQL, MySQL, MariaDB, SQL Server, ClickHouse, Trino and Db2; none of it has been compared with
  Desktop (G10, G548, G612).
- **Data sources: most connectors have met test servers only.** PostgreSQL, MySQL, MariaDB, SQL Server,
  ClickHouse, Trino, Db2, Spark, Hive and Impala were read on real servers in containers, Databricks and Snowflake on one account each. Every other
  database, cloud service and web connector ran only against a test server of BIcraft's own: no
  real tenant, Azure SQL, SharePoint Online, Fabric or Google account, no domain server and no Kerberos.
  [FEATURES.md](../FEATURES.md#data-sources-and-connectors) says how each was tested. Access, SQLite and
  DuckDB databases, PDF tables and R data files are read by BIcraft's own readers and not compared with
  Desktop; R scripts were never run in BIcraft's tests. The privacy firewall has not been compared with
  Desktop's. Other connectors are reported, not run, and a connector runs only when the caller
  allows it: building a new PBIX without a data cache does not compute those tables.
- **Server and Kubernetes are a preview.** Sign-in was checked against Keycloak, Dex and oauth2-proxy
  on one machine, with no cloud identity provider (G435); the Helm charts and the controller only in a
  one-node local cluster, never on a managed one; load tests ran on one 4-core machine; client
  certificates, revocation lists and OCSP only against test authorities and responders of
  BIcraft's own. One controller serves at a time (a second can stand by), and rate limits and browser
  logins are not shared by replicas (G432).
- **Platforms.** Windows and Linux on x86-64, and macOS (Apple silicon and Intel) built and
  tested on GitHub's macOS runners; on a Mac by hand, the Intel command-line tool has run (on
  macOS 10.12, where the desktop app does not start: it needs macOS 11) and, on macOS 11, the
  desktop app's offscreen render, but not its window (its graphics card is one wgpu cannot use; the
  OpenGL fallback has not been tried on that Mac) (G133).
- **Power BI.** Files and visuals are checked in Power BI Desktop; the Power BI service and
  Report Server are not tested. BIcraft's visuals are not certified, so they cannot be exported
  to PowerPoint or PDF from the service.
- **Large tables.** A 20 M-row table BIcraft built opens in Desktop; a refresh of more than
  16.7 M rows has not been opened in Desktop, the coded columns of a table being loaded stay in memory until they are written,
  and the 100 M-row bench file BIcraft builds itself was measured but not checked against
  reference results (G31, G50).
- **Translations to review.** Six of the seven interface languages wait for a native speaker
  (G257). Japanese and Chinese need a font of the computer, or of the server for the browser app
  (G258).
- **Unsigned binaries.** The release archives are not code-signed (Windows SmartScreen may warn on
  first run; the macOS programs are not notarized, see [Installing](install.md)), and the Linux
  desktop app has not been run in a full desktop session.

Every known shortfall is listed in [docs/gaps.md](../gaps.md), and
[docs/standing.md](../standing.md) scores each area from 0 to 5 against Power BI Desktop; the
plan is in [ROADMAP.md](../../ROADMAP.md).
