# Cognite Data Fusion (OData) connector (`crates/webdata`, `cognite.rs`)

Status: implemented 2026-12-17 (G21). **It has not been tried against a real Cognite Data Fusion
(CDF) project or compared with Power BI.** No project was available. The connector is implemented
from the sources below and tested only against the scripted HTTP server of
`crates/webdata/src/fake.rs` (`fake::cognite`).

It runs `Cognite.Contents(project [, environment])`, the function of Power Query's *Cognite Data
Fusion (OData)* connector, in BIcraft's Power Query evaluator. CDF's OData services are OData
feeds, so the connector is the OData connector's ([odata.md](odata.md)) `Feed` with the URL built
from the arguments and a Microsoft Entra sign-in; it runs for `allow_connectors: ["odata"]` (CLI
`--allow-connector odata`), like `IntuneV2.Contents` ([intune.md](intune.md)).

**Sources.** Microsoft Learn: *Cognite Data Fusion (OData)* (Power Query connector page,
`cognite-data-fusion-(odata)`, read 2026-12-17). Cognite's public documentation, read 2026-12-17:
*Set up the OData connector* (`cdf/dashboards/guides/powerbi/set_up_odata_connector`), the OData
references *Asset-centric data* (`cdf/dashboards/references/odata/classic_odata`), *Data
modeling* (`…/dm_odata`) and *Custom OData queries* (`…/custom_queries`). No code read.

- Learn: entry point `Cognite.Contents`, data source kind `Cognite`, general availability, Import
  only, Microsoft Entra ID only. Parameters: `project` (*Data Source Identifier*, required text,
  sample `"publicdata"`: a project name, a data model URL or a custom query) and `environment`
  (*CDF API URL*, optional nullable text, sample `"https://api.cognitedata.com"`; the page's other
  examples are `https://az-eastus-1.cognitedata.com` and `https://bluefield.cognitedata.com/20230821`,
  "to access some OData services, you might also need to add the API version"). A guest user adds
  `?tenantId=<tenant>` to the identifier. The page shows the Navigator only as screenshots.
- Cognite (*Set up the OData connector*): the connector is deprecated, for existing reports only,
  and retires on 2026-12-31; new reports use the *Cognite Data Fusion (REST API)* connector
  (`CogniteDataSource.Contents`). Sign-in is Microsoft Entra ID; an administrator first consents
  to the *Microsoft Power Query for Excel* application.
- Cognite (*Asset-centric data*): the service is
  `https://{cluster}.cognitedata.com/odata/{apiVersion}/projects/{project}`, `{apiVersion}` latest
  `v1`; its tables are assets, time series (with data points), events, files, sequences and the
  RAW databases, tables and rows.
- Cognite (*Data modeling*): a data model's service is
  `https://{cluster}.cognitedata.com/odata/{apiVersion}/projects/{project}/models/spaces/{space}/datamodels/{dataModel}/versions/{version}`,
  `{apiVersion}` latest `20230821`; each view of the model is a table.
- Cognite (*Custom OData queries*): a custom query is a resource URL with query options, such as
  `…/Assets?$filter=startswith(Name,'Pump')&$select=Id,Name`.
- Not stated by any page: how the connector turns the *CDF API URL* into the service URL, the
  OData version, and the Entra token's resource.

## What BIcraft does

- **The service URL.** BIcraft builds it as follows. This is its own reading of the pages above,
  which do not give the rule.
  - A **project name** (ASCII letters, digits, `-` and `_`, at most 255 characters) is read at
    `{environment}/odata/{apiVersion}/projects/{project}`. `environment` defaults to
    `https://api.cognitedata.com`. Its path may hold one segment, the API version (Learn's
    `https://bluefield.cognitedata.com/20230821` reads `…/odata/20230821/projects/{project}`);
    without one the version is `v1`, the asset-centric service's. An environment with more path
    segments, a query or a fragment is refused.
  - An identifier that is an **http or https URL** (a data model's service URL, say) is the
    service URL itself; `environment` is then not used.
  - `tenantId=…` after the identifier's `?` is dropped: it picks the guest's tenant for Desktop's
    sign-in, and BIcraft's sign-in takes its tenant as `source.sign_in {tenant}`. Any other query
    option is refused before a request: a **custom query** (a `$` option) by name, as not
    supported.
- **Sign-in.** Microsoft Entra ID only: the credential for the service URL must be a bearer
  token, from `source.sign_in {kind: odata, url}` (BIcraft's own sign-in, whose default scope is
  the URL's origin with `/.default`, such as `https://api.cognitedata.com/.default`; `scope`
  overrides it) or a pasted organizational token (`source.credentials {kind: web, url,
  authentication: bearer | organizational, token}`). A request is never sent with another
  credential: the call fails first, naming the kind found. A token never appears in an error.
- **Navigation.** The service document's entity sets, as `OData.Feed` lists them (`Name`, `Data`,
  `Signature` `"table"`, `Kind` `"Table"`), navigated `Source{[Name="Assets",Signature="table"]}[Data]`.
  Learn's Navigator is shown only in screenshots; this shape is BIcraft's own, not compared with
  Desktop. `source.navigate {kind: cognite, project, environment?}` answers one item per entity
  set, each query `Source = Cognite.Contents(project[, environment])` then that step.
- **Rows and folding.** The OData connector's: columns and types from `$metadata`, rows following
  `@odata.nextLink` on the service's origin within its page and row caps, `$select`, `$filter`,
  `$orderby` and `$top` folded as for any OData feed.
- **Privacy.** A web source (`web`), as for `OData.Feed`, named by the identifier as written (the
  project name or the URL).

## Get data

The *Cognite Data Fusion (OData)* entry (G58, 2026-12-17) takes Learn's two parameters, the
*Data source identifier* and the optional *CDF API URL*, and runs `source.navigate {kind:
cognite, project, environment?}`; its description says Cognite retires the connector on
2026-12-31. No token is typed: the shared *Sign in with Microsoft Entra ID* section signs in
(`source.sign_in {kind: odata, url}`) for the origin of the host that serves the project, the
data model URL's when the identifier is one, else the CDF API URL's, else
`https://api.cognitedata.com`; a token held for the origin applies to the service under it.
**BIcraft's choice**: the sign-in is per host because the service URL's rule is BIcraft's own
(above). Tested with egui_kittest against `fake::cognite`.

## Left

A real project (the service URL rule, the Entra token's resource and the API version segment
checked); custom queries; Desktop's Navigator compared. The connector retires
on 2026-12-31 (Cognite), so it serves existing reports only.
