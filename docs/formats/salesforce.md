# Salesforce Objects and Salesforce Reports (Salesforce's REST API, `crates/salesforce`)

Status: implemented 2026-12-15 (G21, G58), **not yet tried against a real Salesforce org**: no
org was used, so the client is implemented from the sources below and tested against the scripted
REST and OAuth server of `crates/salesforce/src/fake.rs` only. `Salesforce.Data([loginUrl,
options])` and `Salesforce.Reports([loginUrl, options])` in BIcraft's Power Query evaluator, over
Salesforce's REST API with an OAuth access token. Opt-in like the other connectors
([data-sources.md](data-sources.md), *Connectors*): they run only for `allow_connectors:
["salesforce"]` (CLI `--allow-connector salesforce`).

**Sources.** Microsoft Learn's pages `power-query/connectors/salesforce-objects`,
`power-query/connectors/salesforce-reports` and the M reference pages `Salesforce.Data` and
`Salesforce.Reports`: the two functions and their optional login URL (production's
`https://login.salesforce.com` by default, a sandbox's `https://test.salesforce.com`, or a custom
URL), the options `CreateNavigationProperties` (default false), `ApiVersion` (default 29.0) and
`Timeout`; only `salesforce.com` and `cloudforce.com` domains supported, Lightning URLs not; the
Navigator's "Include relationship columns" check box; reports limited to 2,000 rows by
Salesforce's API; sign-in with PKCE enabled not supported by Desktop's Objects connector.
Salesforce's public developer documentation (the REST API Developer Guide: `sobjects/`, an
object's `describe/`, `query/?q=` and its `nextRecordsUrl` pages, the `Sforce-Query-Options:
batchSize` header, the JSON error array and its `errorCode`; the field types of the describe
result; the Analytics REST API's report describe and synchronous run with `includeDetails=true`,
its `factMap`, `T!T` key and `allData` flag; the OAuth 2.0 web server flow with PKCE, the
`authorize`, `token` and `userinfo` endpoints, the `refresh_token` grant and connected apps'
callback URLs). developer.salesforce.com refused automated fetches (HTTP 403) on 2026-12-15, so
these API facts come from that public documentation as known, not re-read that day. No code was
read or copied; no GPL source was read.

## The functions

| Function | Navigation table | A table's rows |
|---|---|---|
| `Salesforce.Data([loginUrl, options])` | the org's queryable objects (`sobjects/`, `queryable: true`), by API name, `Kind = "Table"` | one SOQL `SELECT` of the object's fields, read page by page |
| `Salesforce.Reports([loginUrl, options])` | the org's reports (`SELECT Id, Name FROM Report ORDER BY Name`), by name | the report's synchronous run, its detail rows |

The login URL, when given, must be `https://` on `salesforce.com`, `cloudforce.com` or one of
their subdomains (a My Domain, a sandbox), with no path but `/`, no user, query or fragment;
anything else is refused before a request. Plain `http://` is accepted only to a loopback address
(BIcraft's tests). The options record:

| Option | Effect |
|---|---|
| `ApiVersion` | the REST API version (`48` and `48.0` are both `v48.0`); default 29.0, as Learn documents |
| `Timeout` | a duration: the whole read's time limit (default 10 minutes) |
| `CreateNavigationProperties` | `Salesforce.Data` only; false or null accepted, true refused (relationship columns are not created) |
| anything else | refused, naming the field |

## Navigation and the M written

`source.navigate {kind: "salesforce", url?, reports?, api_version?}` lists the objects (or, with
`reports: true`, the reports) and writes each item's query as Desktop's Navigator does for a
flat navigation table:

```m
let
    Source = Salesforce.Data("https://login.salesforce.com", [ApiVersion=48]),
    Account = Source{[Name="Account"]}[Data]
in
    Account
```

The `url` argument is written only when one was typed (production's URL otherwise), the options
record only with an API version. These are BIcraft's choices, not compared with Desktop's
Navigator: the step name is the item's name as an M identifier (`#"Open deals"`), `Source 1` when
the item is named `Source`; the API version is written as a number without `.0`.

## Requests

1. The token comes from the session (`source.credentials {kind: "salesforce", url, token}`), else
   the login URL's sign-in (`source.sign_in {kind: "salesforce"}`), else
   `BICRAFT_SALESFORCE_TOKEN`. Without one, the read fails with a credentials error naming those
   commands.
2. `GET <login>/services/oauth2/userinfo` with the token: its `urls.rest` names the org's instance.
   The instance must be `https://` (or loopback for the tests); it is cached for the source.
3. Every API request goes to `<instance>/services/data/v<version>/…` with `Authorization: Bearer`,
   no redirect followed and no proxy. A query's `nextRecordsUrl` must stay under
   `/services/data/`, without `..`, `//` or characters outside a URL path; anything else is a
   protocol error.

Every read is bounded: 15 s to connect, 2 minutes per request, the `Timeout` for the whole read,
64 MiB per answer, 1 GiB and 100,000 pages per read, the evaluator's row limit, 100,000 listed
items. An HTTP 401 (`INVALID_SESSION_ID`) is a credentials error, 400, 403 and 404 are source
errors `try` catches, the rest network errors; the token never appears in a message.

## Types

| Salesforce field type | M type |
|---|---|
| `boolean` | logical |
| `int`, `long` | Int64 |
| `double`, `percent`, `currency` | number |
| `date` | date |
| `datetime` | datetimezone (the offset the API writes: `Z`, `+0000` or `+00:00`) |
| `time` | time |
| `address`, `location` | record of their parts |
| `id`, `reference`, `string`, `picklist`, `textarea`, `email`, `url`, `phone` and the others | text |

A report cell reads its `value`; a currency `{amount, currency}` reads its amount; a text column
whose value is not text reads the cell's `label`. These conversions are BIcraft's reading of the
API and were not compared with Desktop.

## Folding

`Salesforce.Data` folds the columns kept and the first rows (`LIMIT n`, only without a filter);
null tests (`= null`, `<> null`) are read with the columns they test and applied locally. Sorts,
groups, joins and comparison filters are not folded: the evaluator applies them to the rows read.
Reports fold nothing. `Value.NativeQuery` is not supported; `query.native` shows the SOQL a read
sends. Records come from `query` (deleted records are not read: no `queryAll`).

## Reports

Only tabular reports are read (a summary or matrix report is refused, pointing to Salesforce
Objects). Columns are the report's detail columns, named by their labels; a repeated label takes
the column's key, then a ` (n)` suffix. The rows are the `T!T` fact map's detail rows, at most the
2,000 Salesforce returns; more rows than the evaluator's limit is an error. A run whose `allData`
is false keeps the rows Salesforce sent, as Learn describes the limit, and a load and a preview say that the others are
missing (`Source::cut`); a run without `allData` is judged by its 2,000 rows.

## Sign-in

`source.sign_in {kind: "salesforce", url?, client_id?, redirect_port?, scope?}` runs the OAuth 2.0
web server flow in the browser only (the device flow is refused): `<login>/services/oauth2/authorize`
with the consumer key of a connected app the user registers (`client_id` or
`BICRAFT_SALESFORCE_CLIENT_ID`; BIcraft ships none), a PKCE `S256` challenge, a random `state` and
the loopback callback `http://localhost:<port>/`; the code is exchanged at
`<login>/services/oauth2/token`, the refresh token remembered like the other sign-ins
([../sign-in.md](../dev/sign-in.md)) and used to renew the access token. Salesforce's token answer
has no `expires_in`, so the token is taken to live one hour (the sign-in machinery's default for
an answer without one), then renewed. The scope is `api` (plus `openid profile offline_access`). A connected
app matches its callback URL exactly, port included, so `redirect_port` fixes the port (1024 to
65535). PKCE is used although Learn says Desktop's Objects connector does not support it: BIcraft
is a public client and has no secret to send.

## Tested

`crates/salesforce/tests/fake_salesforce.rs` against the fake server: a missing or rejected token
is a credentials error that never shows the token; objects listed by API name with typed columns;
every page read by `nextRecordsUrl`; `LIMIT` folding and local null tests; reports listed by name
and run; source errors catchable, unsupported options and summary reports refused; endless pages,
slow answers and a plain-http instance stopped. `crates/engine/tests/model/salesforce_tests.rs`:
Get data to refresh, the sign-in remembered, renewed and forgotten, privacy levels and Data
source settings by login URL. `crates/ui/src/tests/get_data_cloud_ui_tests.rs`: the Get data
entry. `salesforce_answers` fuzzes the answer readers ([../checks.md](../dev/checks.md#fuzzing)).

## Not done

- No real org tried; the Navigator's M not compared with Desktop.
- No relationship columns (`CreateNavigationProperties=true`, "Include relationship columns").
- No `queryAll`, Bulk API, or summary and matrix reports; an org whose session lasts less than an
  hour fails with a credentials error until the next sign-in renewal.
- Lightning URLs refused, as Learn says Desktop does; no proxy.
