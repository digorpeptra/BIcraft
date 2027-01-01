# Google BigQuery connector (BigQuery's REST API, `crates/bigquery`)

Status: implemented 2026-12-14 (G21; `GoogleBigQueryAad.Database` 2026-12-16), **not yet tried against real BigQuery**: no Google Cloud
project was used, so the client is implemented from the sources below and tested against the
scripted REST server of `crates/bigquery/src/fake.rs` only. `GoogleBigQuery.Database([options])` in
BIcraft's Power Query evaluator, over BigQuery's REST API v2 with an OAuth access token. Opt-in like
the other database connectors ([data-sources.md](data-sources.md), *Connectors*): it runs only for
`allow_connectors: ["bigquery"]` (CLI `--allow-connector bigquery`).

**Sources.** Microsoft Learn's page `power-query/connectors/google-bigquery` (updated 2026-12-02:
the function with an optional options record, `BillingProject` (by default the first project
listed), `UseStorageApi`, `ConnectionTimeout`, `CommandTimeout` and `Implementation="2.0"`; the
Navigator by project, dataset, then tables and views; organizational and service-account sign-in;
nested fields loaded as JSON text; materialized views not shown by Desktop). Google Cloud's public
BigQuery documentation, read on 2026-12-14: the REST reference v2 (`projects.list`,
`datasets.list`, `tables.list`, `tables.get`, `jobs.query`, `jobs.getQueryResults`, their
`pageToken`/`nextPageToken` paging, `maxResults` and `timeoutMs`, `jobComplete`, the error object
with its `reason`), `TableFieldSchema` (types, `mode`, nested `fields`, `collation`), the GoogleSQL
reference (lexical structure: backtick-quoted identifiers and backslash escapes, a decimal literal
being a `FLOAT64`, `NUMERIC '…'` and `DATE '…'` literals, function names case-insensitive; data
types and their ranges; conversion rules; `NULLS FIRST`/`NULLS LAST`) and the REST encoding of
query results (every scalar as a string, `TIMESTAMP` as microseconds since the epoch, asked so by `formatOptions.useInt64Timestamp`, `BYTES` in
base64). No code was read or copied; no GPL source was read.

## The function

`GoogleBigQuery.Database()` or `GoogleBigQuery.Database([options])`. The record's fields:

| Option | Effect |
|---|---|
| `BillingProject` | the project whose jobs run every query (and are billed); empty or absent: the first project the token lists |
| `UseStorageApi` | accepted (a logical); the rows are always read through the REST API, the Storage Read API is not implemented |
| `ConnectionTimeout` | seconds (1 to 86 400) or a duration: the TCP and TLS connection deadline (15 s by default) |
| `CommandTimeout` | seconds or a duration: the deadline of one query, its polls and every page included (10 minutes by default) |
| `Implementation` | `"2.0"` accepted; the REST client gives the same rows |

Any other option is refused with an error naming it.

## Navigation

The source is a table of projects (`Name`, `Data`), each a table of its datasets (`Name`,
`Kind = "Schema"`, `Data`), each a table of its tables and views (`Name`, `Kind = "Table"` or
`"View"`, `Data`). BIcraft's Navigator writes:

```
let
    Source = GoogleBigQuery.Database(),
    #"my-project" = Source{[Name="my-project"]}[Data],
    shop_Schema = #"my-project"{[Name="shop",Kind="Schema"]}[Data],
    orders_Table = shop_Schema{[Name="orders",Kind="Table"]}[Data]
in
    orders_Table
```

with `[BillingProject="…"]` in the call when one is given. The step names are BIcraft's own; the M
Desktop's Navigator writes for BigQuery has not been observed. Projects, datasets and tables come
from the three listings, each read page by page; a table whose `type` ends in `VIEW` (`VIEW`,
`MATERIALIZED_VIEW`) is a view, so materialized views are listed (Learn says Desktop hides them).
A table's columns come from `tables.get`.

## Requests

Every request carries `Authorization: Bearer <token>`; the token is never put in a URL, a log or an
error text. A query is `POST projects/{billing}/queries` with `useLegacySql: false`, `maxResults`
(10 000 rows a page) and `timeoutMs`; while `jobComplete` is false, `GET
projects/{billing}/queries/{jobId}` is polled with a growing pause (200 ms to 2 s) and the job's
`location`; then each `pageToken` is read until none is left. The API root is
`https://bigquery.googleapis.com/bigquery/v2/`; `BICRAFT_BIGQUERY_API_ROOT` replaces it, for tests
and private endpoints (HTTPS, or plain HTTP to a loopback address only; no query string, fragment or
user in it). The client follows no redirect and uses no proxy.

**Errors.** Status 401, and 403 with reason `accessDenied` or `forbidden` (or none), are credentials
errors (Get data asks for the token again); 400, 404, 409 and other 403s are a `DataSource.Error`
carrying BigQuery's message; anything else is a network error. Nothing is retried.

**Bounds.** One deadline (the command timeout) covers a query's first request, its polls and its
pages, so a job that never completes or a server that drips bytes is stopped at the deadline; each
request also has its own 120 s limit. Each answer is at most 64 MiB, the whole query at most 1 GiB;
at most 100 000 pages; page tokens at most 4 096 characters without control characters; the rows
capped by the caller (more rows than asked is an error, not a silent cut); a schema at most 16
levels deep and 100 000 fields. A server that names a next page forever stops at the page cap.

## Types

| BigQuery | M type | Note |
|---|---|---|
| `STRING` | text | compared in folded filters, unless the column has a collation |
| `BYTES` | binary | base64 in the answer |
| `INT64` (`INTEGER`) | `Int64.Type` | |
| `FLOAT64` (`FLOAT`) | number | `NaN`, `Infinity` and `-Infinity` read |
| `NUMERIC` (`DECIMAL`) | decimal | exact |
| `BIGNUMERIC` (`BIGDECIMAL`) | decimal | not compared in folded filters (wider than M's decimal) |
| `BOOL` (`BOOLEAN`) | logical | |
| `DATE` | date | |
| `DATETIME` | datetime | not compared in folded filters |
| `TIME` | time | not compared in folded filters |
| `TIMESTAMP` | datetimezone at offset 0 | the answer's microseconds since the epoch, read exactly to 9999-12-31; not compared in folded filters |
| `RECORD` (`STRUCT`), `REPEATED` fields, `JSON`, `GEOGRAPHY`, `INTERVAL`, `RANGE` and any other type | text | records and repeated fields as JSON text (Learn: nested fields load as JSON text); not compared |

## SQL and folding

Folded queries (columns, filters, sorts, row limits, `Table.Group`, left joins of two tables of the
same call) and DirectQuery's grouped query are written in GoogleSQL (`sql.rs`), always in the
billing project:

- **Identifiers** in backticks, each part of `` `project`.`dataset`.`table` `` quoted on its own,
  a backtick or backslash escaped with a backslash.
- **Texts** in single quotes, `\`, `'`, `` ` `` and line breaks escaped with a backslash, other
  control characters as `\uXXXX`. `STRING` compares by UTF-8 bytes, so no `COLLATE` is written; a
  column with a collation of its own is not compared.
- **Dates** as `DATE 'yyyy-mm-dd'`, years 1 to 9999. Logical constants `TRUE` and `FALSE`.
- **Sorts** write `ASC NULLS FIRST` and `DESC NULLS LAST`, M's order.
- **Casts** to `INT64` and `FLOAT64`; the sum of an `INT64` column is not cast (it is already an
  `INT64`). Without keys, a grouped query adds `HAVING COUNT(*) > 0` (no row for no rows, as M).
  Function names (`SUM`, `COUNT`, `NULLIF`, `COALESCE`, `SIGN`, `FLOOR`, `ABS`) are written in
  capitals, which GoogleSQL reads in any case; divisions keep the shared `NULLIF` form rather than
  `SAFE_DIVIDE`.
- **Rounded products** (DAX's Currency result of a Currency by a double, `RowExpr::Round`): a
  decimal literal such as `0.0001` is a `FLOAT64` in GoogleSQL, so the shared form's last step, the
  rounded whole number of ten-thousandths times `0.0001`, is written `CAST(… AS INT64) * NUMERIC
  '0.0001'`, an exact `NUMERIC` (scale 9), which holds every 64-bit count of ten-thousandths.

`query.native` shows the statement. `Value.NativeQuery` on a BigQuery source is not supported.

## Credentials

`source.credentials {kind: "bigquery", token}` (held by the session in memory; at most 8 192
characters without control characters), else `BICRAFT_BIGQUERY_TOKEN`. `GoogleBigQuery.Database`
names no server, so a session holds one token for every BigQuery call, and privacy levels and Data
source settings use the kind `bigquery` with the one source `GoogleBigQuery`. The token is an OAuth
2.0 access token (for example from `gcloud auth print-access-token`); BIcraft does not refresh it.

## Microsoft Entra ID sign-in (`GoogleBigQueryAad.Database`)

**Sources.** Microsoft Learn's page `power-query/connectors/google-bigquery-aad` (updated
2026-12-02): data source kind `GoogleBigQueryAad`, function `GoogleBigQueryAad.Database` with a
required text `billingProject` and an optional options record (`Implementation`, `UseStorageApi`,
`ConnectionTimeout`, `CommandTimeout`, `BYOID_AudienceUri`, which the page's prose calls
`AudienceUri`); Microsoft Entra ID sign-in only; the audience
`//iam.googleapis.com/locations/global/workforcePools/<pool>/providers/azuread`, the default pool
being `powerquery-<TenantId>`; a Google workforce pool with an OIDC provider that accepts Entra's
JWTs. Google Cloud's public IAM documentation, read on 2026-12-16: the Security Token Service
reference (`POST https://sts.googleapis.com/v1/token`, its request fields, the `Options` type with
`userProject`, the OIDC JWT rules, the response fields) and *Obtain short-lived tokens for
workforce identity federation* (the form-encoded request). RFC 8693 (OAuth 2.0 Token Exchange)
and RFC 6749 §5.2 (the `error` and `error_description` of a refused request). The Microsoft
identity platform's *access token claims reference* (`tid`, the tenant id). No code was read.

`GoogleBigQueryAad.Database(billingProject)` or `GoogleBigQueryAad.Database(billingProject,
[options])` runs over the same client as `GoogleBigQuery.Database`: the same Navigator (projects,
datasets, tables and views), rows, types and folded GoogleSQL, every query in `billingProject`.
Its options are `Implementation` (`"2.0"`), `UseStorageApi`, `ConnectionTimeout` and
`CommandTimeout` as above, and `BYOID_AudienceUri` (or `AudienceUri`): the workforce pool
provider's audience, text starting with `//iam.googleapis.com/`. Any other option, `BillingProject`
included, is refused. Without an audience, BIcraft uses Learn's default with the tenant id read
from the Entra token's `tid` claim (the token is not verified there: Google's STS verifies it), and
says to set `BYOID_AudienceUri` when the token has none.

**The exchange.** Before its first API request, the source exchanges the Microsoft Entra access
token (a JWT whose `aud` is the client id the workforce provider names) for a Google access token,
as RFC 8693 and Google's guide describe: `POST https://sts.googleapis.com/v1/token`, form-encoded
(`application/x-www-form-urlencoded`), with no `Authorization` header:

| Field | Value |
|---|---|
| `grant_type` | `urn:ietf:params:oauth:grant-type:token-exchange` |
| `audience` | the provider's audience (above) |
| `scope` | `https://www.googleapis.com/auth/cloud-platform` |
| `requested_token_type` | `urn:ietf:params:oauth:token-type:access_token` |
| `subject_token_type` | `urn:ietf:params:oauth:token-type:jwt` (an OIDC JWT; STS treats it as an ID token) |
| `subject_token` | the Entra access token |
| `options` | `{"userProject":"<billingProject>"}` (the workforce pool user project for quota and billing; a project id or number) |

The answer carries `access_token` (Google's, at most 12 KB), `issued_token_type`, `token_type`
(`Bearer`) and `expires_in` (seconds; Google's example shows 3 600). BIcraft keeps the Google token
in memory for the source and exchanges again (asking for the Entra token again, which a sign-in
renews) when it is within 60 s of `expires_in`. A refused exchange (HTTP 400, 401 or 403, with
RFC 6749's `error` and `error_description`) is a credentials error naming the STS and its
`error`; another status is a network error. The request is bounded like the API's (connection
and request timeouts, an answer of at most 64 KiB), follows no redirect and uses no proxy;
`BICRAFT_BIGQUERY_STS_URL` replaces the STS URL for tests (HTTPS, or HTTP to a loopback address).
Neither token is put in a URL, a log or an error text.

**Credentials.** The Entra token is the one `source.credentials {kind: bigquery, server:
"GoogleBigQueryAad", token}` stored (a pasted bearer token, kept in memory), else the access
token of the session's Microsoft Entra sign-in `source.sign_in {kind: bigquery, scope}`, whose
`scope` is the Entra application the provider trusts (such as `api://<application id>/.default`;
there is no default). Without either, the source fails with a credentials error before any
request. The call has one source, `GoogleBigQueryAad`, for privacy levels and Data source
settings (kind `bigquery`). `source.navigate {kind: bigquery_entra, billing_project, audience?,
use_storage_api?, connection_timeout?, command_timeout?}` writes
`GoogleBigQueryAad.Database("<billing>"[, [BYOID_AudienceUri="…", UseStorageApi=false,
ConnectionTimeout=#duration(…), CommandTimeout=#duration(…)]])`, each option only when given
(timeouts in whole seconds, 1 to 86 400), and the same steps as above.

**In the app (2026-12-16).** Get data has a *Google BigQuery (Microsoft Entra ID)* entry, right
after *Google BigQuery*, with the fields Learn's page lists: the billing project ID, then the
advanced options (Audience URI, Use Storage API, Connection timeout and Command timeout in
seconds), and a pasted Entra access token, stored with `source.credentials {kind: bigquery,
server: GoogleBigQueryAad, token}` when typed (the field emptied, the token kept out of the command
history). *Sign in with Microsoft Entra ID* runs `source.sign_in {kind: bigquery, scope}` with the
scope typed (required: the Entra application the workforce pool trusts), the flow, application
ID, tenant and authority, and follows the sign-in through `source.settings`. Learn's *Use new
implementation* and the native query's *ProjectID* have no field (BIcraft runs one
implementation and no native query). Tested with egui_kittest against the local OAuth provider of
`bicraft-auth`, the fake STS (which accepts the provider's tokens for the scope) and the fake
BigQuery server (`crates/ui/src/tests/get_data_service_ui_tests.rs`).

## Tested

Against the fake server only (`crates/bigquery/tests/fake_bigquery.rs`): the bearer header and a
wrong token (401), navigation over several listing pages, every type above, folded filters, sorts
and limits in the billing project, a job polled until complete and read page by page with the row
cap, API errors, and hostile answers (endless pages and listings stopped at the page cap, a job that
never completes and a dripping answer stopped by the command timeout, an oversized answer stopped at
the byte cap); plain HTTP refused but to loopback. The answer parser is in the fuzz smoke test
(`tests/fuzz_smoke.rs`) and the `bigquery_answers` fuzz target. In the engine
(`crates/engine/tests/model/bigquery_tests.rs`) Get data to refresh, the billing project,
credentials, privacy level and Data source settings; DirectQuery's grouped query equal to the
rows' answer (`direct_query_fold_tests.rs`); the Get data entry
(`crates/ui/src/tests/get_data_cloud_ui_tests.rs`). `GoogleBigQueryAad.Database` against the fake STS: the
exchange's form fields (no `Authorization` header), the Navigator and a table read with the
exchanged token in the billing project, the default audience from the token's `tid`, a refused
exchange (wrong audience, an unverifiable token echoed back by the server) as a credentials error
without either token, and no request at all without an Entra token; in the engine, Get data to
preview with a pasted Entra token, the sign-in's required scope, and Data source settings.

## Not done

- Real BigQuery: the requests, paging, error reasons and value encodings are from Google's
  documentation, never checked against the service.
- Service-account sign-in (a JSON key signing a JWT), browser sign-in and token refresh; only an
  access token typed or in `BICRAFT_BIGQUERY_TOKEN`.
- The Storage Read API (`UseStorageApi`); retries on `rateLimitExceeded` or 5xx answers.
- `Value.NativeQuery` (and `ProjectID`, which Learn lists for native queries of the Entra ID
  connector).
- `GoogleBigQueryAad.Database` against Google's real STS and a workforce pool: the form-encoded
  request and the JWT subject token type for an Entra access token are from Google's documentation,
  unchecked.
- Materialized views hidden as Desktop does; records and repeated fields as M records and lists.
- The Navigator's M, the types and the nested JSON text compared with Desktop's connector.
