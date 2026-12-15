# Dataverse's Web API and Business Central (as implemented in `crates/webdata`)

Status: implemented 2026-12-15 (G21, G58). Two of Power Query's connectors to Microsoft business
applications read OData v4 services, so BIcraft runs them over its OData client
([odata.md](odata.md)) with `allow_connectors: ["odata"]`: `Cds.Entities` (Common Data Service
(legacy), a Dataverse environment's Web API) and
`Dynamics365BusinessCentral.ApiContentsWithOptions` (Dynamics 365 Business Central online).
**Tested only against an in-process fake of both services** (`crates/webdata/src/fake.rs`,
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
2026-12-15. The M function reference has no page for `Cds.Entities`,
`Dynamics365BusinessCentral.ApiContentsWithOptions` or `DynamicsNav.Contents` (404 on
2026-12-15); the connector pages do not give the navigation tables' columns.

## Sign-in

Both connectors sign in with a Microsoft Entra ID organizational account only, as their Learn
pages say. A request is sent only when the credential the session holds for its URL is a bearer
token: the access token of `source.sign_in {kind: odata, url}` ([../sign-in.md](../sign-in.md);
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

## Privacy levels and Data source settings

Both are web sources: `Cds.Entities` by its URL, every Business Central call by
`https://api.businesscentral.dynamics.com/` (its calls name no URL). Data source settings lists
them with their credential kind; privacy levels are set on those URLs.

## Not run

- `Dynamics365BusinessCentral.ApiContents`, `.Contents`, `.EnvironmentContents`,
  `Dynamics365BusinessCentralOnPremises.Contents`, `Cds.Contents`: Learn names them but documents
  only `ApiContentsWithOptions` and `Cds.Entities` as the entry points; they stay refused.
- `DynamicsNav.Contents` (Dynamics NAV, Business Central on premises): no Learn page documents its
  arguments or navigation, and those services sign in with Windows or NAV user accounts, which
  BIcraft's web client does not send; it stays refused.
- Dynamics 365 Online (legacy): Learn shows only the Web API URL to type
  (`https://<tenant>.crm.dynamics.com/api/data/v9.0`) and the OData feed's authentication kinds,
  not the M function it writes; such a URL read with `OData.Feed` already runs ([odata.md](odata.md)).
- Business Central's environment list, the `Cds.Entities` relationship columns, multi-select
  choice fields' labels (`MultiSelectPicklist`), and Dataverse's 5-minute and 80 MB limits (not
  enforced: BIcraft's own row and byte caps apply).
