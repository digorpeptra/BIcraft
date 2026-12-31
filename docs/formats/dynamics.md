# Dataverse's Web API and Business Central (as implemented in `crates/webdata`)

Status: implemented 2026-12-15 (G21, G58). Four of Power Query's connectors to Microsoft business
applications read OData v4 services, so BIcraft runs them over its OData client
([odata.md](odata.md)) with `allow_connectors: ["odata"]`: `Cds.Entities` (Common Data Service
(legacy), a Dataverse environment's Web API),
`Dynamics365BusinessCentral.ApiContentsWithOptions` (Dynamics 365 Business Central online),
`DynamicsNav.Contents` (Dynamics NAV) and `Dynamics365BusinessCentralOnPremises.Contents`
(Dynamics 365 Business Central on premises; the same service as Dynamics NAV's).
**Tested only against an in-process fake of these services** (`crates/webdata/src/fake.rs`,
`dynamics`); no real Dataverse environment or Business Central tenant was tried, and the M was not
compared with a file Desktop saved.

**Sources.** Microsoft Learn, Power Query connector articles *Common Data Service (Legacy)* (data
source kind `Cds`, Microsoft Entra ID only, `Cds.Entities(url, options)` with `ReorderColumns` and
`UseFormattedValue`, which adds a `_display` column to each choice field, pages of 5000 records, the
`_display` column needing its field), *Dynamics 365 Business Central* (Microsoft Entra ID only,
`ApiContentsWithOptions(environment, company, apiRoute, options)` with `UseReadOnlyReplica`,
`AcceptLanguage`, `Timeout` and `ODataMaxPageSize`), *Dynamics 365 Online (legacy)* and
*Dataverse*; the Dataverse Web API documentation (service root `/api/data/v9.2/`, `Prefer:
odata.maxpagesize` and `odata.include-annotations`, the `OData.Community.Display.V1.FormattedValue`
annotation, table definitions through `EntityDefinitions` and their `Attributes`' `AttributeType`);
the Business Central documentation (the API v2.0 endpoint
`https://api.businesscentral.dynamics.com/v2.0/<environment name>/api/v2.0`, the endpoint
structure `/api/v2.0/companies(<companyGuid>)/{endpoint}`, the `company` resource's `id` and
`name` and its list request `GET …/companies`, custom API routes
`api/<publisher>/<group>/<version>/companies(<id>)/<entity set>`, the scope
`https://api.businesscentral.dynamics.com/.default` of *Develop connect apps*, and the read scale-out
overview, by which Business Central online already reads nearly every OData GET request with
read-only intent). Read on Learn on
2026-12-15. For Dynamics NAV: the connector article *Dynamics NAV* (data source kind `Dynamics
NAV`, authentication Basic, `DynamicsNav.Contents` with a required `url`, the OData URL, sample
`https://dynamicsnavserver:Port/<instance>/ODataV4/`, and an optional nullable `company`), and the
Business Central developer articles *OData web services*, *Using filter expressions in OData URIs*
(the form `https://<server>:<port>/<instance>/ODataV4/Company('<name>')/<web service>`),
*Retrieving the service metadata document* (`<url>$metadata`, for page and query web services),
*Server-driven paging in OData web services* (at most 20 000 entities a page by default, `Prefer:
odata.maxpagesize`) and *Web services authentication* (a user name with a password or a web
service access key; Windows), read on 2026-12-15. For Business Central on premises: the
connector article *Dynamics 365 Business Central (on-premises)* (updated 2026-10-12, read on
2026-12-15: data source kind `Dynamics 365 Business Central (on-premises)`, authentication Basic
only, entry point `Dynamics365BusinessCentralOnPremises.Contents` with a required `url`, the OData
URL, sample `https://dynamics365businesscentralonpremises:Port/<instance>/ODataV4/`, and an
optional nullable `company`, sample `Microsoft`; no Navigator, options or limitations described;
its M reference page `dynamics365businesscentralonpremises-contents` answered 404 on 2026-12-15).
The M function reference has no page for
`Cds.Entities`, `Dynamics365BusinessCentral.ApiContentsWithOptions` or `DynamicsNav.Contents` (404
on 2026-12-15); the connector pages do not give the navigation tables' columns.

## Sign-in

Both connectors sign in with a Microsoft Entra ID organizational account only, as their Learn
pages say. A request is sent only when the credential the session holds for its URL is a bearer
token: the access token of `source.sign_in {kind: odata, url}` ([../sign-in.md](../dev/sign-in.md);
scope `https://<org>.crm.dynamics.com/.default` for an environment's URL,
`https://api.businesscentral.dynamics.com/.default` for Business Central's) or an organizational
account's token stored by `source.credentials {kind: web, authentication: organizational}`.
Anonymous, basic and key credentials are refused before any request, with the `source.sign_in`
to run.

## `Cds.Entities(url [, options])`

| Point | What BIcraft does |
|---|---|
| `url` | the environment's URL (`https://<org>.crm.dynamics.com/`), http or https, without a path; the Web API is read at `<url>api/data/v9.2/` (Learn's `[Organization URI]/api/data/v9.2/`) |
| `ReorderColumns` | `true` or `null` (the default): the columns in name order (ordinal); `false`: `$metadata` order |
| `UseFormattedValue` | `true` or `null` (the default): a text column `<field>_display` for each field whose `AttributeType` is `Picklist`, `State` or `Status`, read from `EntityDefinitions?$filter=EntitySetName eq '<set>'&$select=LogicalName&$expand=Attributes($select=LogicalName,AttributeType)` once per table, its value the field's `OData.Community.Display.V1.FormattedValue` annotation; `false`: none |
| other options | refused |
| Requests | `Prefer: odata.maxpagesize=5000` (the Web API's default and largest page), plus `odata.include-annotations="OData.Community.Display.V1.FormattedValue"` with labels; pages followed by `@odata.nextLink` |
| Navigation | the root has one row, `Name` and `Group` `entities` (kind `Folder`); its `Data` lists the service document's entity sets, `Name` and `EntitySetName` the set (kind `Table`): `Source{[Group="entities"]}[Data]`, then `entities{[EntitySetName="accounts"]}[Data]` |
| Folding | as OData's: `$select`, `$filter`, `$orderby`, `$top`; a `_display` column selects its field, so its label is never null for want of the field (Learn's note on Desktop) |

The columns and types come from `$metadata` as for any OData feed ([odata.md](odata.md),
*Columns and values*); a lookup is its `_<name>_value` property (a GUID, text). The navigation
table's column names are BIcraft's: Learn does not give them, and they were not compared with
Desktop.

**Get data › Common Data Service (legacy)** (`source.navigate {kind: dataverse_legacy, url}`)
lists the entity sets, each with the query

```m
let
    Source = Cds.Entities("https://org.crm.dynamics.com/", [ReorderColumns=null, UseFormattedValue=null]),
    entities = Source{[Group="entities"]}[Data],
    accounts = entities{[EntitySetName="accounts"]}[Data]
in
    accounts
```

## `Dynamics365BusinessCentral.ApiContentsWithOptions(environment, company, apiRoute [, options])`

| Point | What BIcraft does |
|---|---|
| `environment` | required: letters, digits, `-` and `_` (`Production`, a sandbox's name); `null` is refused, because listing the environments needs Business Central's administration service, which BIcraft does not call |
| `company` | a company's `name`, or `null`: the companies are listed (`<api>/v2.0/companies`) |
| `apiRoute` | `v2.0`, or a custom API's `publisher/group/version`; `null`: the routes are listed (only `v2.0`: custom routes are reached by giving them) |
| `UseReadOnlyReplica` | `true`, `false` or `null`, accepted without a header: Learn documents no request header for it, and Business Central online already reads almost every OData GET request with read-only intent |
| `AcceptLanguage` | text: the `Accept-Language` header |
| `Timeout` | a positive duration: each request's deadline |
| `ODataMaxPageSize` | a whole number from 1 to 1 000 000: `Prefer: odata.maxpagesize=<n>` |
| other options | refused |
| URLs | `https://api.businesscentral.dynamics.com/v2.0/<environment>/api/<route>/` (the service document and `$metadata`); an entity set at `companies(<id>)/<set>` below it, the id read from the companies list (a GUID, checked); the environment variable `BICRAFT_BUSINESSCENTRAL_API_ROOT` sends the requests to another root (tests, private endpoints) |
| Navigation | from the first argument not given: companies (`Name`, kind `Company`), routes (`Name`, kind `Folder`), then the route's entity sets but `companies` (`Name`, `Signature` `table`, kind `Table`) |

The tenant is not in the URL: the organizational account's token names it. The navigation
table's column names are BIcraft's (Learn does not give them).

**Get data › Dynamics 365 Business Central** (`source.navigate {kind: business_central,
environment, company?}`) lists the standard API's entity sets of each company (of `company`
alone when given; name `company.set`), each with the query

```m
let
    Source = Dynamics365BusinessCentral.ApiContentsWithOptions("Production", null, null, [UseReadOnlyReplica = null]),
    #"CRONUS USA, Inc." = Source{[Name="CRONUS USA, Inc."]}[Data],
    #"v2.0" = #"CRONUS USA, Inc."{[Name="v2.0"]}[Data],
    customers_table = #"v2.0"{[Name="customers",Signature="table"]}[Data]
in
    customers_table
```

## `DynamicsNav.Contents(url, company)`

| Point | What BIcraft does |
|---|---|
| `url` | required: the server instance's OData V4 URL (`https://<server>:<port>/<instance>/ODataV4/`), http or https, without a query; the service document and `$metadata` are read there |
| `company` | required by BIcraft: a company's name; `null` or a missing company is refused, because Learn does not say what the connector lists without one |
| other arguments | refused (Learn documents no options record) |
| URLs | a web service at `<url>Company('<name>')/<service>`, the name's quotes doubled and the name percent-encoded (`/` included, so the segment stays one): `Company('CRONUS%20International%20Ltd.')/Customer` |
| Credentials | Basic only, as Learn's summary says: a user name and a password or web service access key, stored for the URL by `source.credentials {kind: web, url, authentication: basic, user, password}`; anonymous, key and bearer credentials are refused before any request. Windows sign-in is not sent |
| Requests | no `Prefer` header: the server's own page size (Learn: at most 20 000 entities a page by default); pages followed by `@odata.nextLink` |
| Navigation | the service document's entity sets but `Company` (the companies, no web service): `Name` and `Signature` `table`, kind `Table`: `Source{[Name="Customer",Signature="table"]}[Data]` |
| Folding | as OData's: `$select`, `$filter`, `$orderby`, `$top` |

The columns and types come from `$metadata` as for any OData feed ([odata.md](odata.md)). The
navigation table's column names are BIcraft's (Learn does not give them).

`source.navigate {kind: dynamics_nav, url, company}` lists the company's web services, each with
the query

```m
let
    Source = DynamicsNav.Contents("https://nav.example:7048/BC/ODataV4/", "CRONUS International Ltd."),
    Customer_table = Source{[Name="Customer",Signature="table"]}[Data]
in
    Customer_table
```

Get data's *Dynamics NAV* entry (2026-12-15) takes the URL, the company and a Basic credential
(a user name and a password or web service access key, the Basic fields the ODBC entry shares):
Connect stores the credential with `source.credentials {kind: web, url, authentication: basic}`
when a user name is typed (the password field emptied once sent), then runs `source.navigate
{kind: dynamics_nav, url, company}`.

## `Dynamics365BusinessCentralOnPremises.Contents(url, company)`

Business Central on premises' own connector reaches the same OData V4 endpoint of a server
instance as `DynamicsNav.Contents` (Learn's sample URL has the same shape, and the Business
Central developer articles above describe that endpoint for both), so BIcraft runs it with the
same code (`dynamics::Nav`, the function name kept for its messages): every row of the table
above holds, Basic only. Learn lists Basic as the connector's only authentication kind; a
Windows sign-in is not sent (BIcraft has no NTLM or Kerberos client for web sources), and the
refusal says so. Learn's `company` is nullable, but what the connector lists without one is not
documented, so `null` is refused with that reason, as for Dynamics NAV.

`source.navigate {kind: business_central_onprem, url, company}` lists the company's web services,
each with the query

```m
let
    Source = Dynamics365BusinessCentralOnPremises.Contents("https://bc.example:7048/BC/ODataV4/", "CRONUS International Ltd."),
    Customer_table = Source{[Name="Customer",Signature="table"]}[Data]
in
    Customer_table
```

The navigation table's column names are BIcraft's own, not compared with Desktop. Get data has no
entry for it yet (as for Dynamics NAV).

## Privacy levels and Data source settings

`DynamicsNav.Contents` and `Dynamics365BusinessCentralOnPremises.Contents` are web sources by
their URL. The other two are web sources: `Cds.Entities` by its URL, every Business Central call by
`https://api.businesscentral.dynamics.com/` (its calls name no URL). Data source settings lists
them with their credential kind; privacy levels are set on those URLs.

## Not run

- `Dynamics365BusinessCentral.ApiContents`, `.Contents`, `.EnvironmentContents`, `Cds.Contents`:
  Learn names them but documents only `ApiContentsWithOptions` and `Cds.Entities` as the entry
  points; they stay refused.
- `DynamicsNav.Contents` and `Dynamics365BusinessCentralOnPremises.Contents` without a company,
  and with Windows sign-in: Learn describes neither the listing without a company nor how Windows
  credentials are sent.
- Azure DevOps and Azure DevOps Server (`VSTS.Feed`, `VSTS.AnalyticsViews`, `VSTS.Views`,
  `VSTS.AccountContents`): Learn's *Azure DevOps (Boards only)* page documents only
  `VSTS.AnalyticsViews(url, project, options)`, without the options' names, and no page gives
  `VSTS.Feed`'s arguments or the API that lists Analytics views; they stay refused. The Analytics
  OData endpoint (`https://analytics.dev.azure.com/<organization>/<project>/_odata/<version>/`)
  reads through `OData.Feed` already, with a personal access token as a Basic credential's password
  (Learn, *Client authentication options*).
- Dynamics 365 Customer Insights (`CustomerInsights.Contents(options)`): its Learn page gives no
  URL, API or navigation.
- Dynamics 365 Online (legacy): Learn shows only the Web API URL to type
  (`https://<tenant>.crm.dynamics.com/api/data/v9.0`) and the OData feed's authentication kinds,
  not the M function it writes; such a URL read with `OData.Feed` already runs ([odata.md](odata.md)).
- Business Central's environment list, the `Cds.Entities` relationship columns, multi-select
  choice fields' labels (`MultiSelectPicklist`), and Dataverse's 5-minute and 80 MB limits (not
  enforced: BIcraft's own row and byte caps apply).
