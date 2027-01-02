# Azure Resource Graph connector (`crates/resourcegraph`)

Status: implemented 2026-12-15 (G21). **It has not been tried against a real Azure tenant or
compared with Power BI Desktop.** No tenant was available, so the REST API is implemented from the
sources below and tested only against the scripted HTTP server of
`crates/resourcegraph/src/fake.rs`.

It runs `AzureResourceGraph.Query(query [, scope, subscription, managementGroup, options])`, the
function of Power BI Desktop's Azure Resource Graph connector, in BIcraft's Power Query
evaluator, over Resource Graph's REST API on Azure Resource Manager. It reads over HTTPS unless
the caller turns encryption off, and sends a Microsoft Entra access token for Azure Resource
Manager. It is opt-in like the other connectors ([data-sources.md](data-sources.md),
*Connectors*): it runs only for `allow_connectors: ["resourcegraph"]` (CLI `--allow-connector
resourcegraph`).

**Sources.** Microsoft Learn: the Power Query connector page *Azure Resource Graph* (updated
2026-12-02: import mode, Microsoft Entra ID only, the parameters `query`, `scope` with the values
`Tenant`, `Subscription` and `Management group`, `subscription` and `managementGroup` as
comma-separated ids, the options record's `resultTruncated`, true by default, returning up to 1000
records); the REST API page *Resources - Resources* (api-version 2024-04-01: `POST
https://management.azure.com/providers/Microsoft.ResourceGraph/resources`, the `QueryRequest`
body, `QueryRequestOptions` `$top`, `$skip`, `$skipToken`, `resultFormat` `table` or
`objectArray`, the `QueryResponse` with `totalRecords`, `count`, `resultTruncated`, `$skipToken`
and `data`, the error response, the `user_impersonation` scope); *Work with large data sets*
(1000 records per page, `$skipToken` paging, when `resultTruncated` is true and no skip token is
returned, the table format's `columns` and `rows`); *Guidance for throttled requests*
(`x-ms-user-quota-remaining`, `x-ms-user-quota-resets-after` as `hh:mm:ss`, the `RateLimiting`
error). BIcraft's own black-box record of Desktop 2.159.1231.0's M library
(`crates/mlang/tests/oracle/m_signatures.json`) gives `AzureResourceGraph.Query` one to five
arguments.

## The function

| Argument | Accepted |
|---|---|
| `query` | Text, 1 byte to 256 KiB, sent as written |
| `scope` | `null` or empty, `"Tenant"`, `"Subscription"`, `"Management group"` (case and spaces ignored) |
| `subscription` | `null` or comma-separated subscription ids (trimmed, empty ones dropped; at most 1000 of at most 256 characters) |
| `managementGroup` | `null` or comma-separated management group ids, likewise |
| `options` | `null` or a record whose only non-null field is `resultTruncated` (logical) |

The scope sent:

| Arguments | Request body |
|---|---|
| no scope and no ids, or `"Tenant"` and no ids | neither `subscriptions` nor `managementGroups` (every subscription the account can read) |
| `"Subscription"`, or no scope, with subscription ids only | `subscriptions` |
| `"Management group"`, or no scope, with management group ids only | `managementGroups` |
| `"Tenant"` with ids, a scope without its ids, both kinds of ids, another scope | refused before any request, with the reason |

Another option (`$top`, `authorizationScopeFilter`, `allowPartialScopes`…) is refused with a
reason: the connector page documents `resultTruncated` only.

The call returns one table, whose columns, their order and their types come from the answer:
every request asks for the table format (`resultFormat: table`), so `data` carries `columns` (name
and type) and `rows`. An answer in the object-array format is read too: its columns are the
objects' property names in the order they first appear, untyped.

| Resource Graph type | M type | Values |
|---|---|---|
| `string` | text | JSON strings |
| `integer` | `Int64.Type` | JSON numbers that fit 64 bits |
| `number` | number | JSON numbers |
| `boolean` | logical | JSON logicals |
| `datetime` | datetime | ISO 8601 text, on UTC's clock, to 100 ns (a value without offset is read as UTC) |
| `object`, another or none | any | objects as records, arrays as lists, scalars as themselves, at most 64 levels |

`null` is `null` in every column; any other value that does not match its column's type is a
`DataSource.Error`. These types are BIcraft's own reading of Resource Graph's: Learn's connector
page documents none, and they are not compared with Desktop.

## Requests, paging and truncation

Each page is one `POST <endpoint>/providers/Microsoft.ResourceGraph/resources?api-version=2024-04-01`
with `Authorization: Bearer <token>` and the JSON body `{query, subscriptions?,
managementGroups?, options: {$top: 1000, resultFormat: "table", $skipToken?}}`.

- `resultTruncated` true (the default): one request, its rows (at most 1000), as the connector
  page describes. Where the service counts more records, a load and a preview say how many are missing.
- `resultTruncated` false: the `$skipToken` of each answer is sent back until an answer has none.
  An answer marked `resultTruncated` without a skip token while `totalRecords` counts more records
  than were returned (a query Resource Graph cannot page: Learn names `limit`, `take`, `sample` and
  results whose columns are all dynamic) is a `DataSource.Error` naming both counts, never a
  silent cut. The same skip token twice in a row is an error.

Bounds: 15 s to connect, 5 minutes per request (the whole answer read), 64 MiB per page, 10 000
pages, the evaluator's row cap; no proxy, no redirect.

## Errors and throttling

| HTTP status | M error |
|---|---|
| 401, 403 | a credentials error naming `source.sign_in {kind: resourcegraph}` and `source.credentials` (never the token) |
| 400, 404, 409, 422 | a catchable `DataSource.Error` with the service's `error.code`, `error.message` and up to five `details` |
| 429 | retried after `Retry-After` (seconds), else `x-ms-user-quota-resets-after` (`hh:mm:ss`), else after a backoff (1 s, doubled), when that wait is at most 10 s, at most 5 times and 50 s in all per call (`bicraft_data::retry`, the policy shared with Google Analytics and Azure Cosmos DB); otherwise an error naming the reset time |
| others, network failures, timeouts | an error of the network |

## Credentials and the source

`AzureResourceGraph.Query` names no server, so a session has one Azure Resource Graph source,
named `AzureResourceGraph` (privacy levels key it `azureresourcegraph`). Its token is, in order:

1. the token entered for the session, `source.credentials {kind: resourcegraph, token}` (kept in
   memory only, never renewed);
2. the organizational sign-in `source.sign_in {kind: resourcegraph}` (no `server`, `account` or
   `url`), whose access token's scope defaults to Azure Resource Manager's,
   `https://management.azure.com/.default` (the endpoint's own URL when
   `BICRAFT_RESOURCE_GRAPH_ENDPOINT` names another cloud), renewed when due ([sign-in](../dev/sign-in.md));
3. `BICRAFT_RESOURCE_GRAPH_TOKEN`.

`BICRAFT_RESOURCE_GRAPH_ENDPOINT` (default `https://management.azure.com`),
`BICRAFT_RESOURCE_GRAPH_CA_FILE`, `BICRAFT_RESOURCE_GRAPH_TRUST_SERVER_CERTIFICATE` and
`BICRAFT_RESOURCE_GRAPH_ENCRYPT` set how it connects. Data source settings list the source, its
credential kind (`token` or `organizational`) and its privacy level.

## Get data

`source.navigate {kind: resourcegraph, query, scope?, subscriptions?, management_groups?,
result_truncated?}` checks the arguments as the connector does, runs the query once and returns one
item, `Query` (a name of BIcraft's own), with its column names and its `m`, one `Source` step:

```
let
    Source = AzureResourceGraph.Query("Resources | project name, type", "Subscription", "sub-a, sub-b", null, [resultTruncated = false])
in
    Source
```

Arguments after the query are written up to the last one set; the options record only when every
record is asked. This M is BIcraft's own and not compared with Desktop's.

The desktop and browser app's Get data window has an *Azure Resource Graph* entry (2026-12-15): a
query box, a scope (Default, Tenant, Subscription, Management group), the subscription and
management group ids, *Every record* (`result_truncated: false`) and an optional access token,
stored with `source.credentials` before `source.navigate` runs; the one item comes checked and
previewed. Data source settings list the source as `AzureResourceGraph`, take a new token, sign in
and out (`source.sign_in {kind: resourcegraph}`) and clear it. The entry's fields are BIcraft's
own, not compared with Desktop's dialog.
