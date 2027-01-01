# Microsoft Fabric and Azure Synapse sources

Sources: Microsoft Learn, Power Query connector pages *Warehouse*, *Lakehouse*, *Azure Data
Explorer (Kusto) and KQL Database*, *Azure Synapse Analytics workspace* (`synapse`) and *Azure
Synapse Analytics (SQL DW)*; Fabric REST API reference (*List Workspaces*, *List Items*, *List
Warehouses*, *Get Warehouse*, *List Lakehouses*, *Get Lakehouse*, *Get KQL Database*, *Get SQL
Database*, *Get Connection String*, *Pagination*, *Scopes*, *Fabric API quickstart*); Fabric
*Warehouse connectivity*, *Connect to Fabric Data Warehouse*, *Microsoft Entra authentication in
Fabric Data Warehouse*, *Connect to your SQL database*, *Work with customer data in Microsoft
Fabric* (data plane), all read 2026-12-15; Power Query connector pages *SQL database in Fabric*
(`fabricsql`) and *Fabric SQL analytics endpoint* (`onelakesql`) and the Fabric REST API's *List
SQL Databases*, read 2026-12-16. No Fabric tenant, workspace or Desktop session was used:
everything below is tested against BIcraft's fake Fabric REST, TDS and Kusto servers only.

## The Get data entries and their M functions

| Entry | M function (Learn) | Arguments and options (Learn) | What BIcraft runs |
|---|---|---|---|
| Warehouse | `Fabric.Warehouse(options?)` | `HierarchicalNavigation` | Runs (connector family `sqlserver`) |
| Lakehouse | `Lakehouse.Contents(options?)` | `HierarchicalNavigation`, `EnableVorder` (default true), `OutputMetadataRefresh` (default true) | Runs (family `sqlserver`); `OutputMetadataRefresh = true` refused |
| KQL Database | `AzureDataExplorer.KqlDatabase(cluster?, database?, tableOrQuery?, options?)` | the Azure Data Explorer options (`MaxRows`, `MaxSize`, `NoTruncate`, `AdditionalSetStatements`, `Timeout`, `ClientRequestIdPrefix`, `CaseInsensitive`, `ForceUseContains`) | Runs with a cluster (the database's Query URI) and a database (family `kusto`); the discovery mode without them is refused |
| Azure Synapse Analytics SQL | `Sql.Database(server, database?, options?)` | the SQL Server options | Already ran (the SQL Server connector) |
| Azure Synapse Analytics workspace | `Synapse.Contents(option?)` | no option documented | Runs since 2026-12-17 (family `synapse`): workspaces and SQL pools listed through Azure Resource Manager, then the pools' databases over TDS ([synapse-workspace.md](synapse-workspace.md)) |
| SQL database in Fabric | `FabricSql.Contents(options?)` | `HierarchicalNavigation` | Runs (family `sqlserver`), imported |
| Fabric SQL analytics endpoint | `OneLake.SqlAnalytics(workspace, database, artifactType, options?)` | `workspace` a workspace id, `database` the item's name, `artifactType` the item type (Learn's sample `Lakehouse`), options sample `[ConnectionTimeout = 0]` | Runs for `Lakehouse` and `Warehouse` (family `sqlserver`), imported; other item types refused by name |
| OneLake Files | `OneLake.Contents(path, options?)` | `path` sample `/workspaceId/artifactId/partial/path`, options sample `[ConnectionTimeout = 0]` | Runs over OneLake's Data Lake Storage endpoint (family `azurestorage`, [azure-storage.md](azure-storage.md#onelake-files)); no Get data entry yet |
| Datamarts (Power BI datamarts) | `PowerBI.Datamarts(server?)` | `server` a datamart's TDS endpoint (sample `abcyz.xxxx-datamart.pbidedicated.windows.net`) | Runs with a server since 2026-12-17 (family `sqlserver`), imported; without one refused ([below](#power-bi-datamarts)) |

Learn names both Warehouse and Lakehouse as Import only, signed in with a Microsoft Entra ID
account. Its pages for SQL database in Fabric and the SQL analytics endpoint (both Preview, data
source kinds `FabricSql` and `OneLakeSql`, Microsoft Entra ID) list DirectQuery as their only
capability; BIcraft has no DirectQuery to these sources and imports them. Neither page gives an
M sample, a Navigator description or the list of `artifactType` values. No M sample is given for either, and their Navigator is described only as the items the
account can reach ("choose the entities"); the levels below are BIcraft's own.

## Workspaces and items (Fabric REST API)

- Base URL `https://api.fabric.microsoft.com/v1`. `GET /workspaces` lists the workspaces (`value[]`
  of `id`, `displayName`, `type`, …); `GET /workspaces/{workspaceId}/warehouses` and
  `…/lakehouses` list one kind of item, each with its `properties`.
- Paging: a page that is not the last carries `continuationToken` (and `continuationUri`); the next
  page is asked with the same URL and `?continuationToken=<token>`. Both fields are absent or null on
  the last page. No page size is documented.
- A warehouse's SQL endpoint is `properties.connectionString`, a bare host
  (`<id>.datawarehouse.fabric.microsoft.com`). A lakehouse's is
  `properties.sqlEndpointProperties.connectionString`, with `provisioningStatus`
  (`InProgress`, `Success`, `Failed`).
- `GET /workspaces/{workspaceId}/sqlDatabases` lists the SQL databases (*List SQL Databases*,
  scope `Workspace.Read.All`). Each one's `properties` has `serverFqdn` (in Learn's sample a
  host with `,1433`), `databaseName` (the database on that server, not the display name) and
  `connectionString` (a whole `Data Source=…;Initial Catalog=…` string); BIcraft connects to
  `serverFqdn` in `databaseName`.
- Errors carry `errorCode`, `message` and `requestId`.
- Scopes (delegated): `Workspace.Read.All` for the workspaces, `Item.Read.All` (or
  `Warehouse.Read.All`, `Lakehouse.Read.All`) for the items, on the resource
  `https://api.fabric.microsoft.com`.

BIcraft asks for the workspaces, then the items of the chosen workspace, each listing at most
1,000 pages, 100,000 entries, 16 MiB per page, 256 MiB in all and the command timeout; a repeated
continuation token stops the listing. Ids are kept only when they are letters, digits and `-`, so
they can go into a URL path as they are; the continuation token is percent-encoded. The
`continuationUri` is not followed, so requests stay on the configured base URL.

## The SQL endpoint (TDS)

- Warehouses and SQL analytics endpoints speak TDS on TCP 1433; the database is the item's name
  (Learn: the warehouse name as the initial catalog; a lakehouse's SQL analytics endpoint carries
  its lakehouse's name). SQL authentication is not supported: Microsoft Entra ID only. Only ODBC
  Driver 18 or later is supported, whose default is an encrypted connection; BIcraft's TDS client
  always encrypts.
- The token for SQL access: the data plane page gives the scope
  `https://database.windows.net//user_impersonation`, the resource the Azure SQL entries already
  use (BIcraft asks for `https://database.windows.net/.default`).

BIcraft sends the endpoint token only to a host under `fabric.microsoft.com` (or, in tests, the
fake API's own loopback host); any other connection string the API gives is refused before a
connection opens. A lakehouse whose endpoint is not `Success` is refused with its status.

## Navigation (BIcraft's own)

| Level | `Name` | Own column | `Kind` |
|---|---|---|---|
| Workspaces | `displayName` | `workspaceId` | `Workspace` |
| Items | `displayName` | `warehouseId`, `lakehouseId` or `sqlDatabaseId` | `Warehouse`, `Lakehouse` or `SQLDatabase` |
| Inside an item | as `Sql.Database` navigates the database (flat `Name`, `Schema`, `Item`, `Kind` `Table`/`View`; schemas first with `HierarchicalNavigation = true`) | | |

So `Fabric.Warehouse([]){[workspaceId="…"]}[Data]{[warehouseId="…"]}[Data]{[Schema="dbo",Item="Orders"]}[Data]`
loads a table; two workspaces or items with the same name are ambiguous by name and must be
navigated by id. The steps that fold over `Sql.Database` fold here into the item's `SELECT`
(columns, filters, sorts, grouping, first rows); joins are not folded, and the foreign keys
(`Tables.GetRelationships`) are read inside each item. `Value.NativeQuery` on an item's node runs
in its database. `FabricSql.Contents` navigates the same way (`{[sqlDatabaseId="…"]}`).

`OneLake.SqlAnalytics(workspace, database, artifactType)` has no workspace or item level: BIcraft
finds the workspace by id in the workspace listing and the item by name in the listing of its
type (`Lakehouse` or `Warehouse`, any case), and the call's value is the item's database, as
`Sql.Database` navigates it. An unknown workspace id or item name is refused by name; another
item type before any request. `ConnectionTimeout` is a duration or a number of seconds (0 keeps
the connector's bounded default).

`source.navigate {kind: fabric_warehouse | fabric_lakehouse, workspace?, database?}` lists one level: the workspaces, a workspace's items, then an item's
tables with their queries (`Fabric.Warehouse(){[workspaceId="…"]}[Data]{[warehouseId="…"]}[Data]{[Schema="…",Item="…"]}[Data]`); an entry above the tables has a
`navigate`, the parameters of the next. `{kind: kql_database, server, database}` lists the tables of a KQL database at its query URI
(`AzureDataExplorer.KqlDatabase(server, database){[Name="…"]}[Data]`). The three are entries of Get data since 2026-12-31.

`source.navigate {kind: fabric_sql, workspace, database}` (ids) and `{kind: fabric_sql_analytics,
workspace, database, artifact_type}` list one item's tables with their queries.

## Credentials

- The REST token: the `sqlserver` credential of `api.fabric.microsoft.com` (an access token through
  `source.credentials`, or `source.sign_in {kind: sqlserver, server: api.fabric.microsoft.com}`,
  whose default scopes are the two above).
- The endpoint token: the endpoint's own credential, else the one kept under
  `fabric.microsoft.com` (`source.sign_in {kind: sqlserver, server: fabric.microsoft.com}`, the
  Azure SQL scope), so one sign-in serves every warehouse and lakehouse.
- A SQL Server or Windows login is refused for both, before any request.
- Privacy levels and Data source settings list `Fabric.Warehouse`, `Lakehouse.Contents`,
  `FabricSql.Contents` and `OneLake.SqlAnalytics` under the `sqlserver` source
  `api.fabric.microsoft.com`.

## Power BI datamarts

Sources: Microsoft Learn, Power Query connector page *Datamarts* (`power-bi-datamarts`, read
2026-12-17). No datamart or Desktop session was used: tested against BIcraft's fake TDS server
only.

- Learn: entry point `PowerBI.Datamarts`, data source kind `PowerBIDatamarts`, Preview, category
  Fabric, DirectQuery only, Microsoft Entra ID. One optional parameter, `server` (*ServerName*,
  nullable text): "a Datamart TDS endpoint to connect directly to single Datamart tables", sample
  `abcyz.xxxx-datamart.pbidedicated.windows.net`. The page gives no connect dialog, Navigator,
  M sample or database name.
- **With a server**, BIcraft reads the endpoint over TDS as `Sql.Databases` reads a server, signed
  in with a Microsoft Entra token only (the Warehouse entry's rule: a SQL Server or Windows login
  is refused before anything is sent). The Navigator lists the databases the login reaches
  (`sys.databases`, `Kind` `Database`), then each one's tables and views as `Sql.Database`
  lists them, so no database name is guessed; each table's query is
  `Source = PowerBI.Datamarts(server)`, `{[Name=<database>,Kind="Database"]}[Data]`, then
  `{[Name=<table>,Kind="Table"]}[Data]`. These levels are BIcraft's own, not compared with
  Desktop. Steps fold into one `SELECT` as for `Sql.Database`. Imported (BIcraft has no
  DirectQuery to it).
- **Without a server** Desktop lists the account's datamarts. No public API gives a datamart's
  TDS endpoint (the Power BI REST API has no datamarts group; the Fabric admin
  `items?type=Datamart` listing gives no connection string), so BIcraft refuses that form and asks
  for the endpoint.
- The token: the endpoint's own `sqlserver` credential (`source.sign_in {kind: sqlserver, server:
  <endpoint>}`, the Azure SQL scope by default; the resource Learn's datamarts take was not
  confirmed). Privacy levels and Data source settings name the source by the endpoint (`sqlserver`).
- `source.navigate {kind: datamarts, server}` lists the tables of every database with their
  queries.
- Get data's *Power BI datamarts* entry (G58, 2026-12-17): the server, then the shared *Sign in
  with Microsoft Entra ID* section for that endpoint (`{kind: sqlserver, server}`); Connect runs
  `source.navigate {kind: datamarts, server}` and the Navigator shows each database as a folder
  of its tables. Tested with egui_kittest against the fake TDS server.

## KQL Database

A KQL database's Query URI (copied from the database in Fabric; Learn's notebook sample has the
form `https://<…>.kusto.data.microsoft.com`) is the cluster argument of
`AzureDataExplorer.KqlDatabase`; with a database it lists and reads that database's tables as
`AzureDataExplorer.Contents` does, with its options, and the token's resource is the Query URI (the
Kusto connector's rule). Learn's discovery mode (no cluster) needs the KQL databases of the
workspaces: the REST API gives their `queryServiceUri` but no database name the Kusto endpoint
takes, so BIcraft refuses that form and asks for the Query URI and the database.

## Left

- `AzureDataExplorer.KqlDatabase`'s discovery mode.
- `OutputMetadataRefresh = true` (the SQL analytics endpoint's metadata synchronization).
- Joins across tables folded into one `SELECT`.
- Get data's Warehouse, Lakehouse and KQL Database entries in the app, and `source.navigate`
  for the first two (*SQL database in Fabric* and *Fabric SQL analytics endpoint* have entries
  since 2026-12-16: a workspace id and the database id, or the item and its type; no credential
  typed, the Microsoft Entra sign-in).
- DirectQuery to SQL database in Fabric and the SQL analytics endpoint (imported only).
- `OneLake.SqlAnalytics` for item types other than `Lakehouse` and `Warehouse` (mirrored
  databases: Learn documents no list of values).
- The Navigator's M and columns compared with Desktop; a real Fabric tenant.
