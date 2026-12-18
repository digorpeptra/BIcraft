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
- Learn (API endpoint, `ref-api-endpoints`, updated 2026-07-01, read again 2026-12-16 for the
  filter rule): collections are read at
  `https://fef.{location}.manage.microsoft.com/ReportingService/DataWarehouseFEService/{entity-collection}?api-version={api-version}`,
  `api-version` `v1.0` (or `beta`); the optional `maxhistorydays` applies to the collections
  keyed by `dateKey` and is ignored when a `$filter` on `DateKey` is given; `$filter`, `$select`,
  `$skip` and `$top` are the query options it lists (no `$orderby`). `$filter` may compare only
  `DateKey` or `RowLastModifiedDateTimeUTC`, any other property being a bad request; on
  `DateKey` it takes `lt`, `le`, `eq`, `ge` and `gt` joined by `and` (the page's only
  `RowLastModifiedDateTimeUTC` example uses `ge`; it says nothing of `or`). Read again
  2026-12-16 for the literal: that example compares with an unquoted UTC date-time with seven
  fractional digits and `Z` (the OData `dateTimeOffset` literal, [odata.md](odata.md#folding));
  the `DateKey` example with a whole number `yyyymmdd`.
- Learn (*Devices*, `ref-devices`, updated 2026-07-01): the `devices` collection has
  `rowLastModifiedDateTimeUTC`, the date and time in UTC the device was last changed in the
  warehouse; the page gives no EDM type, so BIcraft reads it from `$metadata`.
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
  origin within the OData connector's page and row caps.
- **Folding.** The OData connector's (`$select`, `$top`), limited to what the warehouse accepts
  (`Feed::filter_only`, 2026-12-16): a `Table.SelectRows` is sent as `$filter` only when every
  condition compares `DateKey` or `RowLastModifiedDateTimeUTC` (the property's name in any case:
  the v1.0 model spells it `dateKey`) with `<`, `<=`, `=`, `>=` or `>`, joined by `and`; a
  condition on another column, `<>`, a null test, an `or` or a list of values keeps the whole
  step in BIcraft, which filters the rows once they are read. `Table.Sort` is not sent
  (`$orderby` is not among the warehouse's query options) and is applied after reading. Since
  2026-12-16 a `RowLastModifiedDateTimeUTC` condition folds too, as on any OData feed
  ([odata.md](odata.md#folding)): when `$metadata` types the property `Edm.DateTimeOffset`, a
  `datetimezone` value is written as a `dateTimeOffset` literal with its offset
  (`rowLastModifiedDateTimeUTC ge 2025-01-03T00:00:00Z`); a `datetime` or a `date` compared with
  it (M never finds them equal to a `datetimezone`), or a property of another or unknown type,
  keeps the step local. **Tested against the fake warehouse only**: whether the real warehouse
  types the property `Edm.DateTimeOffset` and accepts an offset other than `Z` was not seen.
- **Get data.** The gallery's *Intune Data Warehouse (v2)* entry (2026-12-16, G58) takes the
  feed URL, the days of history (not set, 1 to 7, 14 or 30) and an organizational account's
  access token. Connect stores a typed token for the feed URL (`source.credentials {kind: web,
  url, authentication: organizational, token}`, the field emptied, the token kept out of the
  command history), then runs `source.navigate {kind: intune, url, max_history_days?}`; without
  a token it uses the one entered before, or the sign-in to the feed's URL (`source.sign_in`,
  from the command palette). Preview and Load pass the answer's `allow_connectors: ["odata"]`.
- **Privacy.** The feed is a web source (`web`, by URL), as for `OData.Feed`.

## Left

A real tenant (the property's `$metadata` type and the offsets the warehouse accepts seen);
`beta` checked; Desktop's Navigator compared; the browser sign-in from the Get data entry itself
(it is run from the command palette or Data source settings).
