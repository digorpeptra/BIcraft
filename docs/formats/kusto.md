# Azure Data Explorer connector (the Kusto REST API, `crates/kusto`)

Status: implemented 2026-12-14 (G21). **It has not been tried against a real Azure Data Explorer
cluster.** No cluster was available, so the REST API is implemented from the sources below and
tested only against the scripted HTTP server of `crates/kusto/src/fake.rs`.

It runs these functions in BIcraft's Power Query evaluator:

- `AzureDataExplorer.Contents(cluster [, database [, tableOrQuery [, options]]])`;
- `AzureDataExplorer.Databases(cluster [, options])`;
- their older names, `Kusto.Contents` and `Kusto.Databases`.

The connector reads over the Kusto REST API, using HTTPS unless the caller turns encryption off,
and authenticates with a Microsoft Entra access token. It is opt-in like the other database
connectors ([data-sources.md](data-sources.md), *Connectors*): it runs only for
`allow_connectors: ["kusto"]` (CLI `--allow-connector kusto`).

**Sources.**

- Microsoft Learn, `power-query/connectors/azure-data-explorer`:
  - the functions and their arguments;
  - the options `MaxRows`, `MaxSize`, `NoTruncate`, `AdditionalSetStatements`, `CaseInsensitive`,
    `ForceUseContains`, `Timeout` and `ClientRequestIdPrefix`;
  - Microsoft Entra authentication only;
  - Import and DirectQuery;
  - `==` comparing text case-sensitively.
- Microsoft Learn, the Kusto REST API pages under `azure/data-explorer/kusto/api/rest/`:
  - `request` (`POST /v2/rest/query` and `/v1/rest/mgmt`, the JSON body `db`, `csl`, `properties`,
    and the headers);
  - `response-v2` (the frames `DataSetHeader`, `DataTable`, `TableHeader`, `TableFragment`,
    `TableProgress`, `TableCompletion`, `DataSetCompletion`, the table kinds, `OneApiErrors`, and
    an error object in place of a row);
  - `response` (v1: `Tables` with `TableName`, `Columns`, `Rows`);
  - `request-properties` (`truncationmaxrecords`, `truncationmaxsize`, `notruncation`,
    `servertimeout`);
  - `authentication` (a bearer token whose audience is the cluster).
- Microsoft Learn, the Kusto query language pages under `azure/data-explorer/kusto/query/`:
  - scalar data types and string literals (the `['name']` quoting, the escapes);
  - `null` values (comparisons with null are false; strings are never null);
  - the `where`, `project`, `take`, `top`, `sort` (nulls first ascending, last descending by
    default) and `summarize` operators (one row without keys, even for no rows);
  - `count()`, `countif()`, `sum()`, `min()`, `max()`, `isnull()`, `isnotnull()`, `iff()`;
  - the query limits (result truncation at 500 000 rows or 64 MB by default, a partial failure
    `E_QUERY_RESULT_SET_TOO_LARGE`).
- Microsoft Learn, the management commands `.show databases` and `.show tables`.
- The M signatures BIcraft already holds (`m_signatures.json`), for the arities.

All read on 2026-12-14. No code was read or copied, and no GPL source was read.

## The functions

`cluster` is Learn's URL form `https://<cluster>.<region>.kusto.windows.net` or that host alone. It
may carry a `:port` (443 by default) and a trailing `/`. Any other path, query or user part is
refused.

`database` is optional: when given, the Navigator lists that database's tables only.

`tableOrQuery` needs a database. It is run as given: a table name is a KQL query too. It is at most
1 MiB.

`.Databases` takes the cluster and the options only.

`options` is a record, a null value counting as absent:

| Option | Effect |
|---|---|
| `MaxRows` | request property `truncationmaxrecords` |
| `MaxSize` | request property `truncationmaxsize` (bytes) |
| `NoTruncate` | `true`: request property `notruncation` |
| `AdditionalSetStatements` | written before every query, with a `;` added when missing |
| `Timeout` | a duration: the client's deadline for the whole answer, and `servertimeout` (capped at 1 hour, the service's most) |
| `ClientRequestIdPrefix` | prefix of the `x-ms-client-request-id` header (at most 200 visible ASCII characters) |
| `CaseInsensitive` | `false` accepted; `true` refused (BIcraft compares text as M does) |
| `ForceUseContains` | accepted and ignored: BIcraft folds no `Text.Contains`, so neither `has` nor `contains` is written |

Any other option is refused with an error naming it. `AzureDataExplorer.KqlDatabase` (the Fabric
function) and `Value.NativeQuery` on this source are not supported.

## Navigation

The source is a table of databases (`Name`, `Kind = "Database"`, `Data`), each a table of its
tables (`Name`, `Kind = "Table"`, `Data`). With a database argument, the source is that database's
table list. BIcraft's Navigator writes:

```
let
    Source = AzureDataExplorer.Databases("https://help.kusto.windows.net"),
    Samples_Database = Source{[Name="Samples"]}[Data],
    StormEvents_Table = Samples_Database{[Name="StormEvents"]}[Data]
in
    StormEvents_Table
```

or `AzureDataExplorer.Contents(cluster, database)` and `Source{[Name=…]}[Data]` when a database is
given. The step names are BIcraft's own: the M that Desktop's Navigator writes for this connector
has not been observed.

The databases come from `.show databases` (`DatabaseName`) and a database's tables from
`.show tables` (`TableName`), run on `/v1/rest/mgmt`. Functions, materialized views and external
tables are not listed. A table's columns are read with `['T'] | take 0`.

## Requests

Each query is one `POST /v2/rest/query`, and each listing one `POST /v1/rest/mgmt`, sent to
`https://cluster:port`. The body is JSON: `{"db": database, "csl": text, "properties":
{"Options": {…}}}`.

The headers are:

- `Authorization: Bearer <token>`;
- `Accept: application/json`;
- `Content-Type: application/json; charset=utf-8`;
- `x-ms-client-request-id: <prefix>bicraft;<drawn for this connection>;<n>`, by which a query nobody waits for is cancelled;
- `x-ms-app: bicraft`;
- `x-ms-client-version`.

The client follows no redirect and uses no proxy. Over HTTPS it checks the server's certificate
against the bundled roots:

- `BICRAFT_KUSTO_CA_FILE` replaces the roots with a PEM file of CAs;
- `BICRAFT_KUSTO_TRUST_SERVER_CERTIFICATE=1` skips the check, for a test server only;
- `BICRAFT_KUSTO_ENCRYPT=0` uses plain HTTP, for the fake server.

**Answers.** A v2 answer is read as it arrives, frame by frame, with a streaming JSON reader:

- It must start with a `DataSetHeader` and end with a `DataSetCompletion`.
- The first `PrimaryResult` table gives the rows, whether it comes as one `DataTable` or
  progressively (`TableHeader`, `TableFragment` of type `DataAppend`, `TableCompletion`).
- Other tables (`QueryProperties`, `QueryCompletionInformation`) are skipped without being kept.
- A `DataReplace` fragment is refused.
- An answer with no completion is an error, not a short result.

**Errors.**

- HTTP 401 or 403, or the codes `Unauthorized` and `Forbidden`, are credentials errors: Get data
  asks for a token again.
- Any other status other than 2xx is an error; the first 64 KiB of the body are read as the message.
- An answer of status 200 can still fail:
  - an error object among the rows;
  - a `DataSetCompletion` with `HasErrors` or `Cancelled` (its `OneApiErrors` give the message);
  - a `TableCompletion` with errors.
- All of these are `DataSource.Error`s worded "Azure Data Explorer: code: message". A result cut at
  the service's truncation limit (`E_QUERY_RESULT_SET_TOO_LARGE`) names the `MaxRows`, `MaxSize`
  and `NoTruncate` options.

**Bounds.**

- At most 10 000 columns and 1 000 000 frames.
- Rows capped by the caller: an answer with more rows than asked is an error, not a silent cut.
- The body is capped in bytes (1 GiB by default; 16 MiB for a listing).
- The command timeout (10 minutes by default, or `Timeout`) covers the whole answer, so a server
  that never ends or drips bytes is stopped.
- Connections time out after 15 s.

## Types

The column's `ColumnType` gives the M type. Without one, its .NET `DataType` is used (`System.Int64`
reads as `long`, and so on).

| Kusto | M type | Compared in folded filters |
|---|---|---|
| `bool` | logical | yes |
| `int` | `Int32.Type` | yes |
| `long` | `Int64.Type` | yes |
| `real` | number | yes |
| `decimal` | decimal | yes |
| `string` | text | `==`, `!=` and `in` only (case-sensitive); no order |
| `datetime` | datetime (to 100 ns, years 1 to 9999) | no |
| `timespan`, `guid` | text | no |
| `dynamic` | text (the JSON text) | no |

Cell values follow these rules:

- `NaN`, `Infinity` and `-Infinity` written as text are read as doubles.
- A decimal is read from its text without loss.
- Kusto strings are never null: an empty string stays `""`.

## KQL and folding

Folded queries and DirectQuery's grouped query are written in KQL (`kql.rs`), Kusto's own
language. Power BI's connector also generates KQL. BIcraft does not use Kusto's T-SQL subset
because the REST pages above document its transport, its null rules and its types less fully than
KQL's.

**What folds:** the columns, row filters, sorts, row limits, and `Table.Group`/DirectQuery
groupings (sums, minimums, maximums, counts, rows).

**What does not fold:** joins, row expressions (products, roundings), and text ordering
comparisons. These read the rows.

**Dialect differences from the SQL sources:**

- **Names** are written `['name']`, with `'` and `\` escaped by a backslash.
- **Texts** are written `'…'`, with `\'`, `\\`, `\n`, `\t` and `\uXXXX` for other control
  characters. `==` and `in` compare case-sensitively, as M does, so no collation is written.
  `CaseInsensitive=true` is refused.
- **Dates** are written `datetime(yyyy-mm-dd)`. Logical constants are `true` and `false`. An empty
  `in` list is `false`.
- **`<>`**: Kusto's `!=` is false against null, but M's `<>` is true, so it is written
  `(c != v or isnull(c))`.
- **Sorts** are written `asc nulls first` and `desc nulls last` (M's order). A sort with a limit is
  `top n by …`, or `sort by …` and `take n` over several keys (`top` takes one). A limit alone is `take n`. `project` comes last.
- **Sums**: `sum()` ignores nulls, so each sum comes with `countif(isnotnull(c))`. The result is
  `iff(n == 0, long(null), sum)` (`real(null)` or `decimal(null)` by type), which makes a sum over
  blanks alone a blank, as in DAX and M. Counts of values are `countif(isnotnull(c))`, and rows are
  `count()`.
- **Groupings without keys** give one row even for no rows in Kusto. BIcraft adds
  `['bicraft_kusto_rows'] = count()` and `| where ['bicraft_kusto_rows'] > 0`, so that no rows give
  no row.
- **Order of operators**: `where`, then `summarize … by`, then `project`. `AdditionalSetStatements`
  come before the whole query.

## Credentials and sign-in

The token for a cluster is found in this order:

1. The token `source.credentials {kind: "kusto", server, token}` stored for the cluster. It is held
   in memory only, keyed by the cluster's host in lower case (with `:port` when not 443). It is used
   as given until it expires: BIcraft does not renew a token entered this way.
2. The cluster's organizational sign-in, `source.sign_in {kind: "kusto", server}`. **BIcraft runs
   this Microsoft Entra sign-in itself** (browser with PKCE, or device code; see
   [../sign-in.md](../dev/sign-in.md)), with the scope `https://<cluster host>/.default`, and renews
   the token with the refresh token.
3. `BICRAFT_KUSTO_TOKEN`.

With none of these, the request is refused with a credentials error naming all three. A token is
never written, logged or returned. Privacy levels and Data source settings use the kind `kusto`,
keyed by the same host, whether the query names the cluster as a URL or as a host.

## Tested

All tests run against the fake server only.

- `crates/kusto/tests/fake_kusto.rs`:
  - the bearer header, and a wrong token (401);
  - navigation with and without a database;
  - every type above;
  - folded KQL, a query argument and the options;
  - progressive frames;
  - partial failures (`HasErrors`), an error among the rows, and service errors;
  - an endless answer stopped at the row cap and at the byte cap;
  - a dripping answer stopped by the command timeout.
- `crates/kusto/tests/fuzz_smoke.rs` and the `kusto_answers` cargo-fuzz target: the answer parsers.
- `crates/engine/tests/model/kusto_tests.rs`: Get data to refresh in the engine, credentials,
  privacy level and Data source settings.
- `direct_query_agg_tests.rs`: DirectQuery's grouped query equal to the rows' answer.
- `crates/ui/src/tests/get_data_ui_tests.rs`: the Get data entry, in English and French.

## Not done

- A real cluster: the frames, properties, error codes and management commands come from Learn and
  have never been checked against the service.
- `AzureDataExplorer.KqlDatabase` (Fabric), `Value.NativeQuery`, and `CaseInsensitive=true`.
- Functions, materialized views and external tables in the Navigator.
- `timespan` as an M duration; `dynamic` as M lists and records.
- Joins, row expressions and text order in folds.
- The Navigator's M compared with Desktop's.
