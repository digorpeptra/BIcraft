# Smartsheet connector (as implemented)

Status: implemented 2026-12-17 (G21). `SmartsheetGlobal.Contents(region)` in BIcraft's Power Query
evaluator (`crates/webdata/src/smartsheet.rs`), opt-in like the other connectors: it runs only for
`allow_connectors: ["smartsheet"]`. `source.navigate {kind: smartsheet, region?, within?}` lists
what the token reaches. Get data's *Smartsheet* entry (2026-12-17, G58) takes the region (US or EU)
and a pasted access token, sent by `source.credentials {kind: smartsheet}` and emptied once sent,
never in the command history; its Navigator is the root's (the workspaces, then `Sheets › …` and
`Reports › …`), and a workspace or folder opens on what it holds (`source.navigate {within}`,
*Up one level* back); a sheet or report loads under its own name (`Tasks`, not `Sheets › Tasks`).

**Sources.** Public documentation only: Microsoft Learn's *Smartsheet* Power Query connector page
(updated 2026-12-02: general availability, Import only, OAuth sign-in only, data source kind
`SmartsheetGlobal`; the function table names `SmartsheetGlobal.Contents` and
`SmartsheetGlobal.Query` and documents parameters for the first only: `region`, a required text
whose allowed values are `"US"` and `"EU"`, then an optional options record; the function returns
a nested table of the sheets, reports, folders and workspaces the account reaches, and the
Navigator shows the folders and workspaces), and Smartsheet's public REST API 2.0 reference on
developers.smartsheet.com (the introduction's base URLs; *List sheets*, *List reports*, *Get
sheet*, *Get report*, *List workspaces*, *Get workspace children*, *Get folder children*; the
*Pagination* guide; the *Columns* page's column types and cell values; the *Scalability options*
guide's rate limit; the *Error codes* page; the changelog's 2026-06-15 removal of
`GET /workspaces/{id}` and `GET /folders/{id}` in favour of their `/children` lists). The tests run
against an in-process API of our own (`crates/webdata/src/fake/smartsheet.rs`, synthetic sheets);
no real Smartsheet account and no Desktop capture were used.

## The function

`SmartsheetGlobal.Contents(region)` and `SmartsheetGlobal.Contents(region, options)`:

- `region` is `"US"` or `"EU"` (case and surrounding spaces ignored); any other value is refused
  as unsupported. The API hosts are the introduction's: US `https://api.smartsheet.com/2.0`, EU
  `https://api.smartsheet.eu/2.0`. The API also has an Australian
  (`https://api.smartsheet.au/2.0`) and a Government (`https://api.smartsheetgov.com/2.0`) host,
  which Learn's region list does not offer: they are refused too.
- `options` may be `null` or an empty record; Learn documents no field, so any field is refused.
- `SmartsheetGlobal.Query` is named on Learn without its parameters: a call is refused as
  unsupported, naming the function (no guessed signature).

## Navigator

Learn shows no layout beyond "folders and workspaces"; this is BIcraft's own shape over what the
API lists. Every navigation table has the columns `Name`, `Data`, `Id` and `Kind`; `Id` is the
Smartsheet id as text, and `Source{[Id="…"]}[Data]` reaches an item. Names are the API's names; a
repeated name in one listing gets its id appended, an empty one is its id.

| Level | Rows | Kind | From |
|---|---|---|---|
| root | each workspace | `Workspace` | `GET /workspaces` (`maxItems`, `lastKey` pages) |
| root | `Sheets` (Id `sheets`): every sheet the token opens | `Folder` | `GET /sheets` (`page`, `pageSize` pages) |
| root | `Reports` (Id `reports`): every report | `Folder` | `GET /reports` (same envelope) |
| workspace, folder | its folders, sheets and reports | `Folder`, `Sheet`, `Report` | `GET /workspaces/{id}/children`, `GET /folders/{id}/children` (`maxItems`, `lastKey`; dashboards and templates are left out) |

A `Sheet` or `Report` row is a table. The old *Sheets* home folder is deprecated by Smartsheet and
`GET /home` is slated for removal, so the root's `Sheets` folder lists `GET /sheets` instead: every
sheet, wherever it lives.

## Sheets and reports

A sheet is read with `GET /sheets/{id}?page=N&pageSize=1000`, a report with
`GET /reports/{id}?page=N&pageSize=1000` (Smartsheet gives at most 10 000 report rows a request
and states no maximum for sheets; 1000 is BIcraft's choice), page by page until `totalRowCount`
rows came, an empty page arrives or the query's row limit is reached. A page shorter than asked
before the last row is an error, never a silent gap. A sheet's cells name their column by
`columnId`, a report's by `virtualColumnId` (its columns' `virtualId`). Columns are in the
answer's order, named by `title` (made unique as above). No `level` is asked, so multi-contact
and multi-picklist columns come as text (the API's level 0).

| Column `type` (`systemColumnType`) | M type | Value |
|---|---|---|
| `TEXT_NUMBER` | `any` | text, or a number when the API gives a number, a logical for a boolean |
| `TEXT_NUMBER` (`AUTO_NUMBER`) | text | the value as text |
| `DATE` | date | `YYYY-MM-DD` |
| `ABSTRACT_DATETIME` | datetime | `YYYY-MM-DD` or `YYYY-MM-DDThh:mm:ss[.fff]` |
| `DATETIME` (created and modified dates) | datetimezone | ISO 8601 with `Z` or `±hh:mm` |
| `CHECKBOX` | logical | `true` or `false`; a cell never ticked has no value and reads `false` |
| `CONTACT_LIST`, `MULTI_CONTACT_LIST`, `PICKLIST`, `MULTI_PICKLIST`, `DURATION`, `PREDECESSOR`, any other | text | the `value` (a contact's email address), a number written as the answer's `displayValue` |

A cell without a value is null (a checkbox: `false`). A value the column's type cannot read (a date
that is no calendar day) is an error naming the column, never a guessed value. Row filters run in
the evaluator over the rows read; the column selection and a row limit are taken here.

## Sign-in, limits and errors

- Desktop signs in with OAuth through Smartsheet's app registration, which BIcraft cannot share:
  that sign-in is not available. BIcraft takes a Smartsheet API access token instead,
  `source.credentials {kind: smartsheet, token}` (held in memory for the session, never written,
  journaled or returned) or `BICRAFT_SMARTSHEET_TOKEN`, sent as `Authorization: Bearer` to the
  region's API host only. One token serves the session: the data source is `Smartsheet`.
- The API allows 300 requests a minute per token and answers past it with HTTP 429 and
  `errorCode` 4003. Such an answer is retried within the connector's bounds (the `Retry-After`
  header's wait when one comes, else a backoff), then reported as a data source error naming the
  limit. 401 (`errorCode` 1001, 1002, 1003) and 403 (1004, 4008) are credentials errors; 404
  (1006, 1114) a data source error; 5xx a network error. Error messages carry the API's `message`
  and `errorCode`, clipped, never the token.
- Every answer is read under the client's size cap; listings stop at 10 000 items and 1000 pages,
  a table at the query's row limit, a JSON answer that is not the documented shape is an error.

## Not done

- A real Smartsheet account; Desktop's OAuth sign-in (a pasted token instead).
- `SmartsheetGlobal.Query` (Learn names it without its parameters).
- The Navigator, column types and contact columns compared with Desktop's; multi-contact and
  multi-picklist values as lists (the API's `level`).
