# Google Analytics connector (as implemented)

Status: implemented 2026-12-15 (G21, G58). `GoogleAnalytics.Accounts` in BIcraft's Power Query
evaluator (`crates/webdata/src/google_analytics.rs`), opt-in like the other connectors: it runs
only for `allow_connectors: ["googleanalytics"]`. Get data's *Google Analytics* entry lists the
accounts' properties, then a property's dimensions and measures, through `source.navigate {kind:
googleanalytics, property?, dimensions?, measures?}`.

**Sources.** Public documentation only: Microsoft Learn's *Google Analytics* Power Query
connector page (Import only; a Google account; the `Implementation` option, `"2.0"` for Google
Analytics 4 by default and `"1.0"` for Universal Analytics; the Navigator shows the accounts, their
properties, then the property's fields in display folders; its troubleshooting section shows a
query of the form `Source{[Id=…]}[Data]` then `Cube.Transform` with
`Cube.AddAndExpandDimensionColumn` and `Cube.AddMeasureColumn`; Google's request quotas apply) and
Learn's M reference for `GoogleAnalytics.Accounts` (one optional options record); Google's
Analytics Admin API v1beta reference (*accountSummaries.list*: `pageSize` up to 200,
`pageToken`/`nextPageToken`), Google's Analytics Data API v1beta reference (*properties.runReport*:
dimensions, metrics, `dateRanges`, string `offset` and `limit`, `rowCount`, `dimensionHeaders`
and `metricHeaders` with `MetricType`; *properties.getMetadata*: `apiName`, `uiName`, `category`,
`type`; *DateRange*: `startDate` and `endDate`, inclusive, as `YYYY-MM-DD`, `today`, `yesterday`
or `NdaysAgo`; *Quotas*: an exhausted quota answers `429 RESOURCE_EXHAUSTED`, and Google advises
retrying such errors with an exponential backoff; *Dates*: the earliest date a report takes is
2015-08-14), Google's error model for its APIs (an error's `details` may hold a
`google.rpc.RetryInfo` whose `retryDelay`, a duration such as `"1.5s"`, is the wait before a
retry), Google's *OAuth 2.0 Scopes for Google APIs*
(`analytics.readonly`) and Google's *OAuth 2.0 for iOS & Desktop Apps* page. The tests run
against an in-process Admin and Data API of our own (`crates/webdata/src/fake/google_analytics.rs`,
synthetic accounts and facts); no real Google account and no Desktop capture were used.

## The function

`GoogleAnalytics.Accounts()` and `GoogleAnalytics.Accounts([Implementation = "2.0"])` give the
accounts' navigation table. `Implementation = "1.0"` is refused with a reason (Universal
Analytics was retired by Google, so no API answers it); any other value or option is refused as
unsupported. Navigation tables have the columns `Name`, `Data`, `Id` and `Kind` (`Folder` for an
account, `Cube` for a property); `Source{[Id="<account>"]}[Data]`
then `{[Id="<property>"]}[Data]` reach a property. Names are display names; a repeated name gets
its id appended, an empty name is the id.

## A property is a cube

A property is never fetched whole. The evaluator folds the cube steps over it into one view:

- `Cube.Transform(cube, {step, …})` runs its steps in order;
- `Cube.AddAndExpandDimensionColumn(cube, dimension, {attribute}, {name})` adds a dimension column
  (the attribute must be the dimension's own API name);
- `Cube.AddMeasureColumn(cube, name, measure)` adds a measure column;
- `Cube.CollapseAndRemoveColumns(cube, {name, …})` removes columns of the view;
- `Table.FirstN` over the view becomes the report's `limit`;
- `Table.SelectRows` over the view comparing the `date` column (under any name) with dates, `=`,
  `<`, `<=`, `>`, `>=` (`<>` and nulls too), `List.Contains({dates…}, [date])` and their `and`,
  folds: the report's `dateRanges` cover only the dates such a filter can keep (between, equal, on
  or after, before; a strict bound is kept and its day dropped from the rows), and the filter is
  applied to the report's rows by the connector, exactly as M does, before a `Table.FirstN` that
  follows it. When no date can match, no report runs.
- The library's relative date tests of the `date` column (`Date.IsInPreviousNDays([date], 7)`,
  `Date.IsInCurrentWeek`, `Date.IsInYearToDate`, the next and previous day, week, month, quarter
  and year, their N forms, and the `DateTime.IsIn…` tests given the date), alone or in an `and`
  with the comparisons above, fold the same way. The evaluator turns each into the first and last
  days it keeps under the evaluation's clock (the refresh's clock and local offset, the one the M
  functions read; weeks from the culture's first day), found from the test's own periods, so the
  folded rows are those the test keeps when it runs; the comparisons are then applied to the
  rows as above. A test whose count is not a whole number, or run without a clock, does not fold
  (it then fails as it does over local rows). Only a cube folds them: its report's dates are read
  once, as the query runs.
- A filter on another column, a `not` or an `or`, or one written with another function
  (`Date.Day([date]) = 1`), runs over the rows of the whole range, as before.

Any other `Cube.*` function over a property (`Cube.Dimensions`, `Cube.Measures`,
`Cube.ApplyParameter`, a dimension or measure picked by a function, …) is refused, naming the
connector. Other table functions run over the report's rows after the fetch, as for any remote
table.

The view runs as `POST <data root>properties/<id>:runReport` with its dimensions and metrics over
`2015-08-14`..`today` (or the dates a folded filter narrows them to), page by page: `offset` and `limit` (100 000 rows a page) until the answer's
`rowCount` is reached or a page is empty. The names are checked first against `GET <data
root>properties/<id>/metadata`. Columns come in the view's order and names, typed:

| Google type | M type |
|---|---|
| dimension `date` (`yyyyMMdd`) | date |
| dimension `dateHour`, `dateHourMinute` | datetime |
| other dimensions | text |
| metric `TYPE_INTEGER` | Int64 |
| metric `TYPE_CURRENCY` | decimal number |
| other metrics (`TYPE_FLOAT`, durations, …) | number |

## What a report lacks

Google's reference (*ResponseMetaData* of the Data API v1beta) has an answer say, in `metadata`, what its rows are not. A load and a preview
tell each, in BIcraft's own words, once for all the pages (2027-01-02, G1521):

| Field | Told |
|---|---|
| `dataLossFromOtherRow` true | rows are gathered under `(other)`; the flag is that of the table the report is made from, whatever the filters |
| `samplingMetadatas` with an entry | the report is made from a sample: `samplesReadCount` of `samplingSpaceSize` events |
| `subjectToThresholding` true | the rows of too few users may be left out |
| `dataTruncationReasons` | days not wholly served, with Google's message |
| `schemaRestrictionResponse.activeMetricRestrictions` | each metric restricted for the account |

## Requests and bounds

- Accounts: `GET <admin root>accountSummaries?pageSize=200` then `&pageToken=…` while
  `nextPageToken` is set, at most 100 pages and 10 000 accounts (and properties per account).
- Reports: at most 10 000 pages, 64 dimensions and measures a view, the evaluation's row and byte
  caps, and 30 minutes for all pages together; a metadata list of at most 20 000 fields.
- The roots are Google's `https://analyticsadmin.googleapis.com/v1beta/` and
  `https://analyticsdata.googleapis.com/v1beta/` unless `BICRAFT_GOOGLE_ANALYTICS_ADMIN_ROOT` and
  `BICRAFT_GOOGLE_ANALYTICS_DATA_ROOT` (or the session's setting, for tests) name others: HTTPS, or
  plain HTTP to a loopback address only.
- Credentials: a Google OAuth access token for the `analytics.readonly` scope, sent as
  `Authorization: Bearer` to the two roots only. `source.credentials {kind: googleanalytics,
  token}` keeps it in memory for the session, else `BICRAFT_GOOGLE_ANALYTICS_TOKEN`. It is never
  written to a file, a log or an answer.
- Errors: no token, `401` or `UNAUTHENTICATED` is a credentials error asking for a new token;
  `403` or `PERMISSION_DENIED` a credentials error (the account cannot read the property, or the
  token lacks the scope); `429` or `RESOURCE_EXHAUSTED` is retried after the `retryDelay` its
  `RetryInfo` names, else after a backoff of 1 s doubled each time, at most 5 times, at most 10 s a
  wait and 30 s in all (the policy shared with Azure Cosmos DB and Azure Resource Graph,
  `bicraft_data::retry`); past those bounds (an hourly or daily quota does not refill within
  them) it is a catchable `DataSource.Error` naming the exhausted quota, how often it was retried
  and the wait Google asked for; a `5xx` a network error; any other status a data source error
  with Google's message.

## Get data, privacy levels, Data source settings

`source.navigate {kind: googleanalytics}` lists every property as `Account › Property`, kind
`Cube`, with its `account` and `property` ids; a property cannot be loaded as such. With
`property`, it lists the property's `fields` (dimensions and measures, with folder and type) and
one item per field (a one-column report); with `dimensions` and `measures` (API names) as well, one
`Table` item, the report. The M it writes:

```
let
    Source = GoogleAnalytics.Accounts([Implementation="2.0"]),
    #"1001" = Source{[Id="1001"]}[Data],
    #"2001" = #"1001"{[Id="2001"]}[Data],
    #"Added Items" = Cube.Transform(#"2001", {{Cube.AddAndExpandDimensionColumn, "country", {"country"}, {"Country"}}, {Cube.AddMeasureColumn, "Active users", "activeUsers"}})
in
    #"Added Items"
```

Desktop's own M for the same choices was not observed. Privacy levels and Data source settings
know one source, `GoogleAnalytics` (kind `googleanalytics`), which shows the session's token.

## Left

Google's browser sign-in (authorization code with PKCE on a loopback redirect) instead of a pasted
token; the other cube functions; a first
run against the real APIs and a Google account; the Navigator and its M compared with Desktop's.
