# What is not finished or not tested

- **Not a full Analysis Services engine.** BIcraft's DAX evaluator answers 438 of the 472 functions and
  refuses the others by name (G442). An unusual model can make a query slow (G490). DirectQuery tables are read live only from sources the session allows; many visuals are
  grouped at the source, the rest read rows (capped). They give what the same rows give imported on
  PostgreSQL, MySQL, MariaDB, SQL Server, ClickHouse, Trino and Db2; none of it has been compared with
  Desktop (G10, G548, G612). One difference is kept: an amount beyond 900 trillion on a row, which other rows bring back
  into range or which `MINX` or `MAXX` passes over, gives a number over DirectQuery where DAX gives an error.
- **Sums of decimal numbers are exact.** BIcraft rounds a sum once, whatever the order of the rows; Desktop rounds each
  step. Where large numbers cancel out the two can differ: 10^16 + 1 - 10^16 is 1 here and 0 there (G772).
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
  BIcraft's own. One controller serves at a time (a second can stand by), and rate limits and the
  controller's gateway forgets the sessions a provider ended when it restarts (G435). The server has no refresh schedules of its own: cron, Task Scheduler or a
  Kubernetes job runs the refresh ([an example](../guide/scheduled-refresh.md)), and an incremental refresh policy is
  applied only when the refresh asks for it (`apply_refresh_policy`).
- **Platforms.** Windows and Linux on x86-64, and macOS (Apple silicon and Intel) built and
  tested on GitHub's macOS runners; on a Mac by hand, the Intel command-line tool has run (on
  macOS 10.12, where the desktop app does not start: it needs macOS 11) and, on macOS 11, the
  desktop app's offscreen render, but not its window (its graphics card is one wgpu cannot use; the
  OpenGL fallback has not been tried on that Mac) (G133). The desktop app does not run on Alpine, nor on another
  Linux without glibc. The browser app holds no engine: it opens a report through a server. On a phone a report is
  read; it is edited on a computer.
- **Power BI.** Files and visuals are checked in Power BI Desktop; the Power BI service and
  Report Server are not tested. BIcraft's visuals are not certified, so they cannot be exported
  to PowerPoint or PDF from the service.
- **Large tables.** A 20 M-row table BIcraft built opens in Desktop; a refresh of more than
  16.7 M rows has not been opened in Desktop (G50), the coded columns of a table being loaded stay in memory until they are written,
  and the answers over the bench file of 100 M rows were compared with a second engine, not with the reference engine.
- **Translations to review.** Six of the seven interface languages wait for a native speaker
  (G257). Japanese and Chinese need a font of the computer, or of the server for the browser app
  (G258).
- **Unsigned binaries.** The release archives are not code-signed (Windows SmartScreen may warn on
  first run; the macOS programs are not notarized, see [Installing](install.md)), and the Linux
  desktop app has not been run in a full desktop session.

## Left out on purpose

The maintainers looked at each of these on 2026-12-31 and keep it as it is. Nobody works on them; one is taken up again when
somebody needs it.

- **A report linked to a model published in the Power BI service.** BIcraft reads and edits its pages, and never its model: it does not
  sign in to the service for it. A signed-out Power BI Desktop opened one BIcraft wrote as a blank report; a signed-in one was not tried.
- **Tools that expect Desktop's engine** (DAX Studio, Tabular Editor) are not started from BIcraft: it has no engine to give them. They open
  the files it saves.
- **What a reader can do.** A reader cannot change a visual's type or fields for themselves: the report's "personalize visuals" setting is written in the
  file and does nothing in BIcraft. Hiding a visual's More options icon does not stop its data from being exported: the
  report's Export data setting does. The desktop app and a report framed in another site open the report as its author saved it, not as the reader left it.
- **Web pages that need a browser.** `Web.BrowserContents` is refused: BIcraft carries and drives no browser. `Web.Contents`, `Web.Page` and
  `Html.Table` read a page's own text.
- **A table with a query beside a DAX or an entity partition** is not loaded again, and says why; nor can the loading of a table that holds measures or
  other objects be turned off.
- **DirectQuery over long chains.** A measure that goes through more than five relationships, and some divisions by zero, read the rows of the source
  instead of its totals: the figures are right, the visual is slower.

Every known shortfall is listed in [docs/gaps.md](../gaps.md), and
[docs/standing.md](../standing.md) scores each area from 0 to 5 against Power BI Desktop; the
plan is in [ROADMAP.md](../../ROADMAP.md).
