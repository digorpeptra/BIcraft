# SharePoint connectors, web credentials and privacy levels (as implemented)

Status: implemented 2026-11-20 (M11 lot 11). `SharePoint.Files`, `SharePoint.Contents` and
`SharePoint.Tables` in BIcraft's Power Query evaluator over the SharePoint REST API
(`crates/webdata/src/sharepoint.rs`); credentials per URL for `Web.Contents`, `OData.Feed` and
SharePoint (`crates/webdata/src/auth.rs`, `source.credentials {kind: "web"}`); privacy levels per
data source, saved with the model and enforced by the privacy firewall since 2026-12-01
(`source.privacy`, `source.firewall`, `source.settings`, `crates/engine/src/source_settings.rs`;
[data-sources.md](data-sources.md), *Privacy levels and the firewall*). Opt-in like the other connectors: SharePoint runs only
for `allow_connectors: ["sharepoint"]`.

**Sources.** Public documentation only: the Power Query M reference on Microsoft Learn
(`SharePoint.Files`, `SharePoint.Contents`, `SharePoint.Tables`, `Web.Contents` and its
`ApiKeyName` option), the Power Query connector articles *SharePoint folder*, *SharePoint list*
and *SharePoint Online list* (the site URL, the API version and view mode options, the
`Implementation = "2.0"` option), *Authentication in desktop apps* (the authentication kinds, the
level a credential applies to, Data source settings, Edit Permissions, Clear Permissions), the
Power BI article *Power BI Desktop privacy levels* and the Power Query article *Behind the scenes
of the Data Privacy Firewall* (the four levels and what they mean), and the SharePoint REST API
reference on Microsoft Learn (`_api/web/lists`, `RootFolder`, `GetFolderByServerRelativeUrl`,
`GetFileByServerRelativeUrl(…)/$value`, `items`, `DefaultView/ViewFields`, the
`odata=nometadata` JSON format and its next links, the list `fields` collection with
`InternalName`, `TypeAsString` and `LookupField`, and lookup fields selected with `$expand`). The tests run against an in-process HTTP
server of our own (`crates/webdata/src/fake.rs`, `start_sharepoint`); no Desktop capture and no
real SharePoint site were used, and the M shapes were not compared with a file Desktop saved.

## SharePoint functions

| Function | Answer |
|---|---|
| `SharePoint.Files(url, [ApiVersion])` | one row per file of every document library of the site, folders flattened |
| `SharePoint.Contents(url, [ApiVersion])` | the site's document libraries and root folders as a navigation table; a folder's `Content` is its own table, read when used |
| `SharePoint.Tables(url, [ApiVersion, Implementation, ViewMode, DisableAppendNoteColumns])` | the site's lists that are not hidden: `Id`, `Title`, `Items` (the list's items, read when used) |

File rows have Learn's columns: `Content` (binary, downloaded only when read, capped like a
`Web.Contents` body), `Name`, `Extension`, `Date accessed` (null), `Date modified`,
`Date created`, `Attributes` (a record with `Size`, `Directory`, …) and `Folder Path` (the
absolute URL of the folder, ending with `/`).

Options as Learn lists them: `ApiVersion` 14, 15 or `"Auto"` (accepted; BIcraft calls the
version 15 `_api` endpoints in every case), `Implementation` `"2.0"` or null, `ViewMode`
`"All"` or `"Default"` (only with `Implementation = "2.0"`; `"Default"` keeps the columns of the
list's default view through `DefaultView/ViewFields`), `DisableAppendNoteColumns` (accepted, no
effect). API version 14 with implementation 2.0 is refused, as Learn says it is not supported. A
site URL with a query or a fragment is refused (Learn: the root site address, without a page or
query).

### Requests

Every request asks for `Accept: application/json;odata=nometadata`. Collections are read from
`value` (v3 JSON light) or `d.results` (verbose JSON), and paged by `odata.nextLink`,
`@odata.nextLink` or `__next`, followed only on the site's origin, up to the connector's page
limit (10 000) and the evaluation's row cap. Folders are read with
`RootFolder?$expand=Folders,Files` and `GetFolderByServerRelativeUrl('…')?$expand=Folders,Files`;
document libraries are the lists with `BaseTemplate` 101 that are not hidden; list items with
`lists(guid'…')/items?$top=5000`.

### Lookup and person columns (2026-12-01, G69)

With `ViewMode = "Default"`, a list's items are read as its default view shows them: the view's
columns (`DefaultView/ViewFields`) are looked up in the list's field definitions
(`fields?$select=InternalName,TypeAsString,LookupField`), and a column of type `Lookup`,
`LookupMulti`, `User` or `UserMulti` is requested as the field it displays (`Owner/Title`, with
the column in `$expand`, on every page) and loaded as that text: its `LookupField`, else `Title`
(a person's display name); several items (a multiple-value column) joined with `; `; null when it
points to none. This reading of "the values the view shows" is ours (the SharePoint list
connector article on Learn names the view mode, not the shape of these values); not compared
with Desktop. With `ViewMode = "All"` and without implementation 2.0 such a column stays as the
service returns it (a record when the item carries one), to select away or expand. Nested folders deeper than 64 levels and JSON values nested
deeper than 16 levels stop the read with an error.

### Navigator

Get data › SharePoint folder lists the site (`Combine` and `Load` items, like a local folder,
[data-sources.md](data-sources.md) *Navigator*); its query is
`SharePoint.Files("<site>", [ApiVersion = 15])`. Get data › SharePoint list lists the site's
lists by `Title`, each with
`Source = SharePoint.Tables("<site>", [Implementation = "2.0", ViewMode = "All"]),
#"<id>" = Source{[Id="<id>"]}[Items]`.

### Errors

| Case | Error |
|---|---|
| 401, 403, 407 | `Error::Connector` (credentials): set a bearer token for the site with `source.credentials` |
| another status outside 200–299 | catchable `DataSource.Error` `SharePoint: <url> answered <status> <reason>: <message>` |
| not JSON, not a collection, a next link to another site | `Error::Connector` |
| more items, pages, rows, columns or nesting than the caps | `Error::Connector` (limit) |

## Web credentials

`source.credentials {kind: "web", url, authentication, …}` keeps a credential for an http(s)
URL in the session's memory only: never in a file, the recovery journal, an answer, the UI's
sent history or a log. Learn's kinds:

| `authentication` | Sent |
|---|---|
| `anonymous` | nothing |
| `basic` (`user`, `password`) | `Authorization: Basic …` |
| `key` (`key`, `header?`) | Web API: the key as the query parameter named by `Web.Contents`'s `ApiKeyName`, or in the header `header` |
| `bearer` / `organizational` (`token`) | `Authorization: Bearer <token>` (an access token obtained elsewhere; or sign in with `source.sign_in`, [sign-in.md](../dev/sign-in.md)) |

`windows` is refused. As Learn describes the level a credential applies to, the URL given is a
prefix: a request uses the credential of the longest stored prefix that covers its URL (same
scheme, host and port, whole path segments). Redirects are followed by BIcraft itself (at most
the client's limit): each hop looks up its own credential, and `Authorization` and `Cookie`
headers are dropped when a hop changes origin. `Web.Contents` with `ApiKeyName` and no key
credential for its URL is a credentials error before anything is sent. Error texts never contain
the secret (the URL with a key is scrubbed).

## Privacy levels

`source.privacy {kind, source, level}` sets one of Learn's four levels for a data source:
`none`, `public`, `organizational`, `private` (`clear: true` forgets it); a URL's level covers the
URLs below it. `source.settings` lists the model's data sources (the literal URL, server or path
arguments of its connector calls), each with its kind, the functions that use it, the kind of
credential stored (never the secret), its own level and the level that applies, plus the stored
credentials and levels of sources the model no longer uses, `firewall` (whether it runs) and
`ignore_privacy_levels` (`source.firewall`, the per-file option, once the user confirmed it).

Privacy levels are the user's: the session keeps them, never the file (the desktop app keeps them
in its settings). The firewall refuses, before anything is sent, a request that may carry the data
of a source without a level to another source, an organizational source's data to a public
source or one without a level, or a private source's data to any other source: how, and the
errors, in [data-sources.md](data-sources.md), *Privacy levels and the firewall*.

## Not implemented

Kerberos (a Windows account signs in by NTLM, [sign-in.md](../dev/sign-in.md)), the version 14 (`_vti_bin/ListData.svc`)
endpoints, list item columns that are records (lookups, people) in the `All` view mode loaded
into a model table (they can be previewed, selected away or expanded; the `Default` view mode
reads them as their display texts, above). See docs/gaps.md, G69.
