# Azure Cost Management connector (`crates/resourcegraph`, module `cost`)

Status: implemented 2026-12-17 (G21), part of the tables. **It has not been tried against a real
billing account or compared with Power BI Desktop.** No account was available, so the REST calls
are implemented from the sources below and tested only against the scripted HTTP server of
`crates/resourcegraph/src/fake.rs`.

It runs `AzureCostManagement.Tables(scope, scopeValue, numberOfMonths [, options])`, the function
of Power BI Desktop's Azure Cost Management connector, in BIcraft's Power Query evaluator, over
the Microsoft.Consumption REST API on Azure Resource Manager. It shares the Azure Resource Graph
connector's HTTPS client, bounds and access token ([resource-graph.md](resource-graph.md)): a
Microsoft Entra token for Azure Resource Manager. It is opt-in like the other connectors
([data-sources.md](data-sources.md), *Connectors*): it runs only for `allow_connectors:
["costmanagement"]`.

**Sources.** Microsoft Learn: the Power Query connector page *Azure Cost Management* (updated
2026-12-02: import mode, Microsoft Entra ID, `AzureCostManagement.Tables` with `scope` (`Billing
Profile Id`, `Enrollment Number`, `Manually Input Scope`), `scopeValue`, `numberOfMonths` (0: the
advanced options' dates) and the options `startDate` and `endDate`, the table list, the RI usage
details sample that picks a table with `{[Key="riusagedetails"]}[Data]`, the unsupported
agreements); the Power BI page *Connect to Azure Cost Management data in Power BI Desktop*
(updated 2026-09-18: which agreement and scope each table applies to, the scope paths of an MCA
billing account and billing profile, the roles); the Microsoft.Consumption REST reference
(api-version 2026-06-01, pages updated 2026-12-01): *Balances - Get By Billing Account*, *Budgets
- List*, *Charges - List*, *Lots - List By Billing Profile*, *Events - List By Billing Profile*,
*Reservation Transactions - List* and *List By Billing Profile*, *Reservation Recommendations -
List*, *Reservations Details - List*, *Reservations Summaries - List*, *Usage Details - List* and
the Consumption overview (updated 2026-01-06: date ranges at most 12 months); *Manage Azure costs
with automation* (updated 2026-05-04: HTTP 429 and `x-ms-ratelimit-microsoft.costmanagement-qpu-retry-after`
in seconds). BIcraft's own black-box record of Desktop 2.159.1231.0's M library
(`crates/mlang/tests/oracle/m_signatures.json`) gives `AzureCostManagement.Tables` three to four
arguments.

## The function

| Argument | Accepted |
|---|---|
| `scope` | `"Enrollment Number"` or `"Manually Input Scope"` (case and spaces ignored). `"Billing Profile Id"` is refused: the REST path of a billing profile also names its billing account, which the id alone does not give; use `Manually Input Scope` with the profile's full path |
| `scopeValue` | For `Enrollment Number`, the enrollment (EA billing account) id: 1 to 128 letters, digits, `-`, `_`, `:` or `.`. For `Manually Input Scope`, `/providers/Microsoft.Billing/billingAccounts/{id}` or `…/billingAccounts/{id}/billingProfiles/{id}` (leading `/` optional, provider names in any case, ids as above) |
| `numberOfMonths` | A whole number 0 to 120 |
| `options` | `null` or a record of `startDate` and `endDate` (dates); other fields refused, among them `startBillingDataWindow` and `endBillingDataWindow`, which Learn's sample uses but does not describe |

Scopes are the ones Learn's connector pages list; subscriptions, resource groups, departments
and management groups are refused.

**Date range.** With `numberOfMonths` N > 0 the range runs from the first day of the month N − 1
months before today (UTC) to today: the current month and the N − 1 before it. Learn does not say
how Desktop counts the months; this is BIcraft's reading. With 0 both `startDate` and `endDate`
are required, the start not after the end. The dates are sent as `YYYY-MM-DD`; a range the service
cannot serve is its error (Learn: RI usage details over more than three months may answer HTTP 400).

## The Navigator

The call is a navigation table with the columns `Name`, `Data`, `Key` and `Kind` (`Table`). `Name`
is Learn's table name; `Key` is that name in lower case without spaces or punctuation. Learn shows
one key, `riusagedetails` for *RI usage details*; the others follow the same rule and have not been
checked against Desktop. The tables listed depend on the scope's level: a billing account
(`Enrollment Number`, or a manual billing account path) or a billing profile (a manual billing
profile path). A table the service does not serve for that account (a Balance summary on an MCA
billing account) answers with the service's error when it is read.

| Table (`Key`) | Scope | REST call (`GET <scope>/providers/Microsoft.Consumption/…`) | Date range |
|---|---|---|---|
| Balance summary (`balancesummary`) | account | `balances` (one object, one row) | none (the current billing period) |
| Billing events (`billingevents`) | profile | `events?startDate=…&endDate=…` | sent |
| Budgets (`budgets`) | both | `budgets` | none |
| Charges (`charges`) | profile | `charges?startDate=…&endDate=…` | sent |
| Credit lots (`creditlots`) | profile | `lots` | none |
| RI recommendations (shared) (`rirecommendationsshared`) | both | `reservationRecommendations?$filter=properties/scope eq 'Shared'` | none (the service's look-back) |
| RI recommendations (single) (`rirecommendationssingle`) | both | `reservationRecommendations?$filter=properties/scope eq 'Single'` | none |
| RI transactions (`ritransactions`) | both | `reservationTransactions?$filter=properties/eventDate ge D1 AND properties/eventDate le D2` | sent |
| RI usage details (`riusagedetails`) | both | `reservationDetails`: a profile `?startDate=…&endDate=…`, an account `?$filter=properties/usageDate ge D1 AND properties/usageDate le D2` | sent |
| RI usage summary (`riusagesummary`) | both | `reservationSummaries?grain=daily` and the range as for RI usage details | sent |

Every request carries `api-version=2026-06-01`. List answers are `{"value": [...], "nextLink":
…}`; the connector follows `nextLink` (an absolute URL that must stay on the endpoint's scheme,
host and port, never the same link twice) up to the page bound. A 204 answer is an empty table. An `error` beside the items,
or in place of one, is an error of the query.

**Columns.** Each table's columns are its item's `properties`, in the order and with the types of
the REST reference: `string` text, `number` a double, `integer` a 64-bit whole number, `boolean`
logical, `date-time` a datetime on UTC's clock (a plain `YYYY-MM-DD` is midnight); objects and
arrays (amounts `{currency, value}`, budget filters, notifications) and properties whose type
differs between the legacy (EA) and modern (MCA) answers are `any`, read as records, lists or
scalars. A property the reference does not list is not read. The columns are known without a
request, so a preview of zero rows asks nothing.

**Tables kept out** (they show no row in the Navigator, so a query naming them fails with "not
found"):

- *Usage details* and *Usage details amortized*: `Usage Details - List` documents no request
  parameter for the date range in any current api-version (the overview says the API takes start
  and end dates without naming them; only the 2018-10-01 and 2019-01-01 versions documented a
  `properties/usageStart`/`usageEnd` filter). Reading them without the range would silently return
  the current billing period.
- *Price sheets*: at billing account and billing profile scope the price sheet is an asynchronous
  download (`POST …/pricesheets/default/download`, 202 and `Location`, then a ZIP or file of CSV),
  not a JSON list.
- *RI charges*: Learn says it is being retired in favour of RI transactions and names no separate
  REST call.

## Errors, throttling and bounds

The HTTP client is the Resource Graph connector's: one deadline per request, the page's bytes
bounded, no redirect or proxy, the token in no message. HTTP 401 and 403 are credential errors
(sign in with `source.sign_in {kind: resourcegraph}`, or `source.credentials {kind:
resourcegraph, token}`), 400, 404, 409 and 422 catchable `DataSource.Error`s with the service's
`error.code` and `error.message`. HTTP 429 is retried after the wait the service names
(`Retry-After`, else `x-ms-ratelimit-microsoft.costmanagement-qpu-retry-after`, in seconds) when
it is short, at most the settings' retries; else it is an error naming the wait. Learn recommends
calling these APIs no more than once a day.

Bounds: 120 months; at most `max_pages` pages of `max_page_bytes` each, the
evaluator's row cap, 4096 properties an item, 64 levels of nesting.

## Credentials and privacy

The token is the Azure Resource Graph connector's (both are Microsoft Entra tokens for Azure
Resource Manager, scope `https://management.azure.com/.default`): `source.sign_in {kind:
resourcegraph}`, else `source.credentials {kind: resourcegraph, token}`, else
`BICRAFT_RESOURCE_GRAPH_TOKEN`. Learn asks for an Enterprise Administrator (read-only) on an EA
billing account, or a contributor on an MCA billing account or profile. The data source, for
privacy levels and Data source settings, is one per session, `AzureCostManagement` (privacy kind
`costmanagement`), like Resource Graph's.

`source.navigate {kind: costmanagement, scope, scope_value, months, start_date?, end_date?}`
writes the call and lists the tables with their columns, without reading any table.

## Not done

Usage details, Usage details amortized, Price sheets and RI charges (above); the `Billing Profile
Id` scope; `startBillingDataWindow`/`endBillingDataWindow`; `AzureCostManagement.Contents`
(Learn names it without parameters). Get data's *Azure Cost Management* entry (2026-12-17, G58)
sends this command with its scope, months and dates and signs in with Azure Resource Manager's
scope.
