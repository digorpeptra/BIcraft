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
| Azure Synapse Analytics workspace | `Synapse.Contents(option?)` | no option documented | Not run: Learn says workspaces are found through Azure role-based access control but names no API |
| SQL database in Fabric | `FabricSql.Contents(options?)` | `HierarchicalNavigation` | Runs (family `sqlserver`), imported |
| Fabric SQL analytics endpoint | `OneLake.SqlAnalytics(workspace, database, artifactType, options?)` | `workspace` a workspace id, `database` the item's name, `artifactType` the item type (Learn's sample `Lakehouse`), options sample `[ConnectionTimeout = 0]` | Runs for `Lakehouse` and `Warehouse` (family `sqlserver`), imported; other item types refused by name |
| OneLake Files | `OneLake.Contents(path, options?)` | `path` sample `/workspaceId/artifactId/partial/path`, options sample `[ConnectionTimeout = 0]` | Runs over OneLake's Data Lake Storage endpoint (family `azurestorage`, [azure-storage.md](azure-storage.md#onelake-files)); no Get data entry yet |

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

## KQL Database

A KQL database's Query URI (copied from the database in Fabric; Learn's notebook sample has the
form `https://<…>.kusto.data.microsoft.com`) is the cluster argument of
`AzureDataExplorer.KqlDatabase`; with a database it lists and reads that database's tables as
`AzureDataExplorer.Contents` does, with its options, and the token's resource is the Query URI (the
Kusto connector's rule). Learn's discovery mode (no cluster) needs the KQL databases of the
workspaces: the REST API gives their `queryServiceUri` but no database name the Kusto endpoint
takes, so BIcraft refuses that form and asks for the Query URI and the database.

## Left

- `Synapse.Contents` (workspace discovery through Azure resource management, not named by Learn).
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
