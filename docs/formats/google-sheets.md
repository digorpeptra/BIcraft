# Google Sheets connector (as implemented)

Status: implemented 2026-12-15 (G21, G58). `GoogleSheets.Contents` in BIcraft's Power Query
evaluator (`crates/webdata/src/google_sheets.rs`), opt-in like the other connectors: it runs only
for `allow_connectors: ["googlesheets"]`. Get data's *Google Sheets* entry lists a spreadsheet's
sheets through `source.navigate {kind: googlesheets, url}`.

**Sources.** Public documentation only: Microsoft Learn's *Google Sheets* Power Query connector
page (updated 2026-12-02: Import only, a Google account, the function `GoogleSheets.Contents` with
one required parameter, the spreadsheet's URL; the Navigator lists the spreadsheet's sheets; the
URL must start with `https://docs.google.com/spreadsheets/d/`, the connector takes the
spreadsheet's id from it and ignores the rest, and each URL is its own resource path, signed in to
separately); Google's Drive API v3 reference (*files.export*: `GET
https://www.googleapis.com/drive/v3/files/{fileId}/export?mimeType=…`, exported content limited
to 10 MB; *Export MIME types*: a spreadsheet exports as Microsoft Excel,
`application/vnd.openxmlformats-officedocument.spreadsheetml.sheet`; the `drive.readonly`
scope) and Google's *OAuth 2.0 Scopes for Google APIs*. Learn's M reference page for
`GoogleSheets.Contents` was not found (404 on 2026-12-15): no options are known. The tests run
against an in-process Drive API of our own (`crates/webdata/src/fake.rs`, `start_google_drive`)
exporting workbooks the tests write; no real Google account and no Desktop capture were used.

## Why an export to a workbook

The connector page says the Navigator lists the spreadsheet's sheets and their data. Drive's
`files.export` turns a spreadsheet into an Office Open XML workbook with one worksheet per sheet,
so BIcraft reads it with its own workbook reader, the one behind `Excel.Workbook`, and
`GoogleSheets.Contents(url)` is that workbook's navigation table (`Name`, `Data`, `Item`, `Kind`,
`Hidden`; kind `Sheet`, and `Table` or `DefinedName` if the export holds any). The Sheets API v4
(`spreadsheets.values.get`) would give each sheet's cells as text and need a type reading of its
own; one export request gives the values with their number formats, and the same reader, limits
and fuzzing as local workbooks. The navigation table's columns are those of `Excel.Workbook`;
Desktop's own Google Sheets navigation table was not observed.

## Requests

- One `GET <api root>files/<id>/export?mimeType=application%2Fvnd.openxmlformats-officedocument.spreadsheetml.sheet`
  per spreadsheet and evaluation (the connector's response cache answers a second read of the
  same spreadsheet). The API root is Google's `https://www.googleapis.com/drive/v3/` unless
  `BICRAFT_GOOGLE_SHEETS_API_ROOT` (or the session's setting, for tests) names another: HTTPS, or
  plain HTTP to a loopback address only.
- The answer is read up to 10 MB (10 485 760 bytes, Drive's export limit) and the evaluation's
  byte cap, whichever is smaller; a larger answer is a limit error. It must be a ZIP package
  (`PK\3\4`), else a data source error. Rows and cells are then bounded as a local workbook's
  are (the evaluator's limits).
- Credentials: a Google OAuth access token, sent as `Authorization: Bearer` to the API root only
  (a redirect elsewhere goes without it). `source.credentials {kind: googlesheets, token}` keeps
  one token in memory for every spreadsheet of the session (Desktop signs in once per URL; BIcraft
  keeps one Google account's token), else `BICRAFT_GOOGLE_SHEETS_TOKEN`; a token for the
  `drive.readonly` scope reads every spreadsheet the account can open (shared drives, which
  Learn says the connector supports, are untried).
  The token is obtained outside BIcraft (no browser sign-in to Google yet), as for Google
  BigQuery ([bigquery.md](bigquery.md)). It is never written to a file, a log or an answer.
- Errors: no token, or a `401`, is a credentials error asking to sign in again; a `403` is a
  credentials error (the account may not read the spreadsheet, or the token lacks a Drive read
  scope), except Drive's `exportSizeLimitExceeded`, a limit error; a `404` is a catchable
  `DataSource.Error` (no such spreadsheet, or the account cannot see it); any other status a data
  source error with Drive's message.

## URLs

Only `https://docs.google.com/spreadsheets/d/<id>…` is taken (scheme and host without regard to
case); the id is what follows up to the next `/`, `?` or `#` (letters, digits, `-` and `_`, at
most 256 characters) and the rest is ignored, as Learn says. Other URLs (a document, a Drive file
link, `http://`, another host) are refused before any request, with the form to use.

## Get data, privacy levels, Data source settings

`source.navigate {kind: googlesheets, url}` lists the sheets as an Excel workbook's Navigator does
([data-sources.md](data-sources.md), *Navigator*): `Source = GoogleSheets.Contents(url)`, then
`Source{[Item=…,Kind="Sheet"]}[Data]`, headers promoted when the first row reads as headers, and
types detected from the first 200 rows. Get data's *Google Sheets* entry (EN, FR) takes the URL and
an access token; previews and Load pass `allow_connectors: ["googlesheets"]`. Privacy levels and
Data source settings key each spreadsheet by its URL (kind `googlesheets`, scheme and host in
lower case, query and fragment left out; no URL covers another), and show the session's token on
every spreadsheet's row.

## Left

A first run against the real Drive API and a Google account; Google's browser sign-in (OAuth
authorization code with PKCE) instead of a pasted token, and its refresh; Desktop's navigation
table columns, item kinds and Navigator M compared (Desktop not used: interoperability of the M
is unchecked); spreadsheets over 10 MB (the Sheets API v4 would read them sheet by sheet).
