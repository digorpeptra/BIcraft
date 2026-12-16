# Intune Data Warehouse (v2) connector (`crates/webdata`, `intune.rs`)

Status: implemented 2026-12-16 (G21). **It has not been tried against a real Intune tenant or
compared with Power BI.** No tenant was available. The connector is implemented from the sources
below and tested only against the scripted HTTP server of `crates/webdata/src/fake.rs`
(`fake::intune`).

It runs `IntuneV2.Contents(dataWarehouseAsuUri [, options])`, the function of Power Query's
*Intune Data Warehouse (v2)* connector, in BIcraft's Power Query evaluator. The warehouse is an
OData v4 feed, so the connector is the OData connector's ([odata.md](odata.md)) `Feed` with
Intune's URL rules and sign-in; it runs for `allow_connectors: ["odata"]` (CLI
`--allow-connector odata`), like `Cds.Entities` and Business Central ([dynamics.md](dynamics.md)).

**Sources.** Microsoft Learn: *Intune Data Warehouse (v2)* (Power Query connector page, updated
2026-10-09); *Intune Data Warehouse API endpoint* (`ref-api-endpoints`, updated 2026-07-01);
*Data Warehouse data model* (`ref-data-model`); *Connect to the Data Warehouse with Power BI*
(`connect-power-bi`); *Configure application-only authentication* (`configure-app-only-auth`).
No code read.

- Learn (connector page): entry point `IntuneV2.Contents`, data source kind `IntuneV2`, Preview,
  Microsoft Entra ID only. One required parameter, `dataWarehouseAsuUri` (*OData feed for
  reporting service*: the URL the Intune admin center shows under Reports, Data warehouse), and
  an optional record whose one field, `maxHistoryDays`, takes 1, 2, 3, 4, 5, 6, 7, 14 or 30 and
  applies only to the large daily collections. The sample URL is
  `https://fef.<location>.manage.microsoft.com/…/DataWarehouseFEService?api-version=v1.0`.
- Learn (API endpoint): collections are read at
  `https://fef.{location}.manage.microsoft.com/ReportingService/DataWarehouseFEService/{entity-collection}?api-version={api-version}`,
  `api-version` `v1.0` (or `beta`); the optional `maxhistorydays` applies to the collections
  keyed by `dateKey`; `$filter`, `$select`, `$skip` and `$top` are the query options, `$filter`
  only on `DateKey` or `RowLastModifiedDateTimeUTC`.
- Learn (application-only authentication): tokens are for the resource
  `https://api.manage.microsoft.com/`; the account needs an Intune licence and a role that reads
  the data warehouse.
- Learn (Power BI): the retired v1 connector's queries move to `OData.Feed("<endpoint>", null,
  [Implementation="2.0", Query=[#"api-version"="v1.0"]])`.

## What BIcraft does

- **Arguments.** The URL must be http or https (a fragment is dropped). Its query options are
  decoded and sent with **every** request of the feed: the service document, `$metadata`, each
  collection and its next pages (`OData.Feed` sends its `Query` option everywhere but
  `$metadata`; Intune's `$metadata` is read with them, as Learn's URLs always carry
  `api-version`). `api-version=v1.0` is added when the URL names none. A query option starting
  with `$` is refused (the folded query writes those), as are more than 32 options.
  `maxHistoryDays` is sent as `maxhistorydays=<n>`, replacing one the URL holds; another value,
  another option or a non-record options argument is refused by name.
- **Sign-in.** Microsoft Entra ID only: the credential for the feed URL must be a bearer token,
  from `source.sign_in {kind: odata, url}` (BIcraft's own sign-in; for a URL on a
  `*.manage.microsoft.com` host the default scope is `https://api.manage.microsoft.com/.default`)
  or a pasted organizational token (`source.credentials {kind: web, url, authentication:
  bearer | organizational, token}`). A request is never sent with another credential: the call
  fails first, naming the kind found. A token never appears in an error.
- **Navigation.** The service document's entity sets, as `OData.Feed` lists them (`Name`, `Data`,
  `Signature` `"table"`, `Kind` `"Table"`), navigated
  `Source{[Name="dates",Signature="table"]}[Data]`. Learn shows no Navigator; this shape is
  BIcraft's own, not compared with Desktop. `source.navigate {kind: intune, url,
  max_history_days?}` answers one item per collection, each query
  `Source = IntuneV2.Contents(url[, [maxHistoryDays = n]])` then that step.
- **Rows.** Columns and types come from `$metadata`; rows follow `@odata.nextLink` on the feed's
  origin within the OData connector's page and row caps. Folding is the OData connector's
  (`$select`, `$filter`, `$orderby`, `$top`); the warehouse answers a `$filter` on another
  property than `DateKey` or `RowLastModifiedDateTimeUTC` with an error, which BIcraft passes on.
- **Privacy.** The feed is a web source (`web`, by URL), as for `OData.Feed`.

## Left

A real tenant; a Get data entry; folding limited to the filters the warehouse accepts; `beta`
checked; Desktop's Navigator compared.
