# Azure Synapse Analytics workspace (`Synapse.Contents`)

Sources: Microsoft Learn, Power Query connector page *Azure Synapse Analytics workspace*
(`power-query/connectors/synapse`, updated 2026-10-12), read 2026-12-17; Azure Resource Manager
REST reference *Subscriptions - List* (api-version 2022-12-01), and for Microsoft.Synapse
(api-version 2021-06-01) *Workspaces - List*, *Sql Pools - List By Workspace* and *Sql Pools -
Pause*, read 2026-12-17; Learn's *Connect to Synapse SQL* (updated 2026-05-03) for the SQL
endpoint names. No Azure tenant, Synapse workspace or Desktop session was used: everything below
is tested against BIcraft's fake Azure Resource Manager and TDS servers only.

## What Learn documents

| Item | Learn |
|---|---|
| M function | `Synapse.Contents`, no required parameter, one optional `option` (a nullable record); no option field is documented |
| Release state, products | Preview; Power BI semantic models and Power Query Online |
| Data source kind | `Synapse` |
| Authentication | Microsoft Entra ID only |
| Capabilities | Import only: no native query, no DirectQuery (the page says so in a note) |
| Navigator | "a list of the workspaces you have access to. Drill through the workspaces, databases, and tables"; the data reached includes the serverless (on-demand) SQL pool and Spark tables |
| Workspace discovery | through Azure role-based access control: a workspace shared only through Synapse RBAC may not be listed |

Learn gives no M sample, no navigation key and no column list, and does not name the API behind
the discovery. BIcraft reads the discovery as Azure Resource Manager's listings (the API Azure
RBAC governs) and gives the levels below its own names; Desktop's Navigator was not compared.

## Listings (Azure Resource Manager)

Base `https://management.azure.com`; every request carries a Microsoft Entra bearer token for
Azure Resource Manager (scope `https://management.azure.com/.default`, the Azure Resource Graph
sign-in's).

| Listing | Request | Fields read |
|---|---|---|
| Subscriptions | `GET /subscriptions?api-version=2022-12-01` | `subscriptionId` |
| Workspaces of a subscription | `GET /subscriptions/{id}/providers/Microsoft.Synapse/workspaces?api-version=2021-06-01` | `id` (the resource id), `name`, `properties.connectivityEndpoints.sql` and `.sqlOnDemand` |
| SQL pools of a workspace | `GET {workspace id}/sqlPools?api-version=2021-06-01` | `name`, `properties.status` |

- Every answer is `{"value": [...], "nextLink": "..."}`; a page that is not the last names the
  whole URL of the next one in `nextLink`. BIcraft follows it only when it is on the same base
  URL (a link elsewhere is refused before any token is sent), and stops at a link given twice.
- An error answer is `{"error": {"code", "message"}}`; 401 and 403 are credentials errors.
- A workspace's resource id must have the form
  `/subscriptions/{s}/resourceGroups/{g}/providers/Microsoft.Synapse/workspaces/{name}`; another
  form drops the entry, and each segment is percent-encoded in the pool listing's path.
- The REST reference gives the status values only by example: `Online`, in the pool listing and
  in the pause operation's answers; no page read names the value of a paused pool. BIcraft opens
  a dedicated pool only when its status is `Online` (or absent) and names any other status in the
  error (the fake server answers `Paused`).

## SQL endpoints

A dedicated SQL pool is a database named after the pool on `<workspace>.sql.azuresynapse.net`;
the serverless (built-in) pool is `<workspace>-ondemand.sql.azuresynapse.net`, which holds its
own databases (lake databases included). BIcraft takes the endpoints from
`connectivityEndpoints.sql` and `.sqlOnDemand`, else builds these names from the workspace's
name. An endpoint must be under `sql.azuresynapse.net` (or, for tests, the loopback host of the
configured Azure Resource Manager URL): a token never goes elsewhere. The TDS login sends a
Microsoft Entra token for Azure SQL (`https://database.windows.net/.default`), the SQL Server
connector's sign-in: the endpoint's own, else one kept under `sql.azuresynapse.net` for every
workspace; no SQL Server or Windows login is sent.

## Navigation (BIcraft's)

| Level | Entries | `Kind` | More columns |
|---|---|---|---|
| `Synapse.Contents()` | workspaces of every subscription, by name | `Workspace` | — |
| a workspace | `Built-in` (the serverless pool), then the dedicated pools in the listing's order | `ServerlessSqlPool`, `DedicatedSqlPool` | `Status` (the REST status; empty for `Built-in`) |
| a pool | its databases: the serverless endpoint's (`sys.databases`), a dedicated pool's one database | `Database` | — |
| a database | its tables and views, as `Sql.Database` lists them | `Table`, `View` | `Schema`, `Item` |

Workspace names are unique in Azure (they name DNS hosts); two entries of one name are refused as
ambiguous. A table's query is `Synapse.Contents(){[Name=workspace]}[Data]{[Name=pool]}[Data]
{[Name=database]}[Data]{[Schema=schema,Item=item]}[Data]`, and the steps after it fold into one
`SELECT` on the pool as they do on `Sql.Database`. A paused dedicated pool's listing is an error
naming its status; nothing is sent to its endpoint.

## In BIcraft

- Connector family `synapse` (`allow_connectors: ["synapse"]`), in `crates/sqlserver`
  (`synapse.rs`): the Fabric entries' REST client with `nextLink` paging, and their
  Microsoft-Entra-only SQL source.
- Sign-in: the listings send the Azure Resource Graph token (`source.sign_in {kind:
  resourcegraph}` or `source.credentials {kind: resourcegraph, token}`); the pools send the SQL
  Server sign-in of the endpoint, else the one of `sql.azuresynapse.net` (`source.sign_in {kind:
  sqlserver, server: sql.azuresynapse.net}`, scope `https://database.windows.net/.default`).
- Privacy kind `synapse`, one source `Synapse` per session, shown in Data source settings.
- `source.navigate {kind: synapse_workspace, workspace?, pool?, database?}` lists one level:
  without `workspace` the workspaces, with a workspace alone its pools (each with its `status`;
  a pool that is not `Online` carries an `error` naming the status and cannot be opened), with
  `Built-in` and no database its databases, each entry with no M and the `navigate` parameters
  that list what it holds; else a database's tables with their M (a dedicated pool's database
  defaults to the pool).
- Get data's *Azure Synapse Analytics workspace* entry (2026-12-17, G58) has nothing to type:
  Connect lists the workspaces, and the Navigator opens a workspace, a pool and a database in
  turn (*Up one level* goes back). Its *Sign in with Microsoft Entra ID* section signs in to
  Azure Resource Manager (`source.sign_in {kind: resourcegraph}`) or to `sql.azuresynapse.net`
  (`{kind: sqlserver, server: sql.azuresynapse.net}`).

## Left

- Native queries (Learn: not supported by the connector either) and DirectQuery.
- National clouds (another Azure Resource Manager URL and SQL domain).
- Spark pools as such: their tables are reached through the serverless pool's lake databases.
- A first run against a real tenant; the Navigator's M and columns against Desktop's.
