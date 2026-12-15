# Google BigQuery connector (BigQuery's REST API, `crates/bigquery`)

Status: implemented 2026-12-14 (G21), **not yet tried against real BigQuery**: no Google Cloud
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
query results (every scalar as a string, `TIMESTAMP` as seconds since the epoch, `BYTES` in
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
| `TIMESTAMP` | datetimezone at offset 0 | the answer's seconds since the epoch, read exactly; not compared in folded filters |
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
(`crates/ui/src/tests/get_data_cloud_ui_tests.rs`).

## Not done

- Real BigQuery: the requests, paging, error reasons and value encodings are from Google's
  documentation, never checked against the service.
- Service-account sign-in (a JSON key signing a JWT), browser sign-in and token refresh; only an
  access token typed or in `BICRAFT_BIGQUERY_TOKEN`.
- The Storage Read API (`UseStorageApi`); retries on `rateLimitExceeded` or 5xx answers.
- `Value.NativeQuery`; `GoogleBigQueryAad.Database` (Microsoft Entra ID sign-in).
- Materialized views hidden as Desktop does; records and repeated fields as M records and lists.
- The Navigator's M, the types and the nested JSON text compared with Desktop's connector.
