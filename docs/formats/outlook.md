# Microsoft Outlook Calendar connector (`crates/webdata`, `outlook.rs`)

Status: implemented 2026-12-17 (G21). **It has not been tried against a real Microsoft 365
mailbox or compared with Power BI.** No tenant was available. The connector is implemented from
the sources below and tested only against the scripted HTTP server of
`crates/webdata/src/fake.rs` (`fake::outlook`).

It runs `MicrosoftGraphCalendar.Contents([options])`, the function of Power Query's *Microsoft
Outlook Calendar* connector, in BIcraft's Power Query evaluator. It reads Microsoft Graph's REST
API over the OData connector's HTTP client and runs for `allow_connectors: ["odata"]` (CLI
`--allow-connector odata`), like `Cds.Entities`, Business Central and `IntuneV2.Contents`
([dynamics.md](dynamics.md), [intune.md](intune.md)).

**Sources.** Microsoft Learn: *Microsoft Outlook Calendar* (Power Query connector page
`microsoft-graph-calendar`, updated 2026-12-03); *Microsoft Outlook Mail* (`microsoft-exchange-graph`,
updated 2026-10-14); Microsoft Graph v1.0 REST reference: *event resource type*, *calendar
resource type*, *dateTimeTimeZone resource type*, *List events* (`user-list-events`,
`calendar-list-events`), *List calendars* (`user-list-calendars`), *Paging Microsoft Graph data
in your app*, *Microsoft Graph throttling guidance*, *Microsoft Graph error responses and
resource types* (all read 2026-12-17). No code read.

- Learn (connector page): entry point `MicrosoftGraphCalendar.Contents`, data source kind
  `MicrosoftGraphCalendar`, Preview, Microsoft Entra ID only, Power BI (semantic models) and
  Power Query Online. It "returns a navigation table over the signed-in user's Calendars
  collection". No required parameter; one optional record, `options`:
  - `HierarchicalNavigation` (logical, default true): true gives a hierarchical navigation table
    over the Calendars collection; false gives the flat Events collection;
  - `ColumnView` (text, `"Basic"`, `"All"` or null, default `"Basic"`): `Basic` gives the default
    set of columns, `All` every available column.
  The page shows no Navigator, no column list, no date window and no row limit.
- Learn (*Microsoft Outlook Mail*): entry point `MicrosoftGraphMail.Contents`, Preview, Power BI
  Desktop only, organizational account, Import; it browses mail folders and reads messages and
  attachments, and its models cannot refresh in the Power BI service. The page gives no
  parameter, Navigator shape or columns.
- Graph (*List calendars*): `GET /me/calendars`; least-privileged delegated permission
  `Calendars.ReadBasic`. A `calendar` has `id` and `name` (String), among 15 properties.
- Graph (*List events*): `GET /me/events` and `GET /me/calendars/{id}/events`, delegated
  `Calendars.ReadBasic`, `Calendars.Read` or `Calendars.ReadWrite`; OData query options
  (`$select` in the examples). The list holds single-instance meetings and series masters, not
  occurrences (those come from `calendarView`). Without `Prefer: outlook.timezone`, the
  `start` and `end` times are in UTC.
- Graph (*event resource type*): 42 properties, in this order and with these types:
  `allowNewTimeProposals` Boolean, `attendees` attendee collection, `body` itemBody,
  `bodyPreview` String, `cancelledOccurrences` String collection, `categories` String collection,
  `changeKey` String, `createdDateTime` DateTimeOffset, `end` dateTimeTimeZone, `hasAttachments`
  Boolean, `hideAttendees` Boolean, `iCalUId` String, `id` String, `importance` String,
  `isAllDay` Boolean, `isCancelled` Boolean, `isDraft` Boolean, `isOnlineMeeting` Boolean,
  `isOrganizer` Boolean, `isReminderOn` Boolean, `lastModifiedDateTime` DateTimeOffset,
  `location` location, `locations` location collection, `onlineMeeting` onlineMeetingInfo,
  `onlineMeetingProvider` onlineMeetingProviderType, `onlineMeetingUrl` String, `organizer`
  recipient, `originalEndTimeZone` String, `originalStart` DateTimeOffset,
  `originalStartTimeZone` String, `recurrence` patternedRecurrence,
  `reminderMinutesBeforeStart` Int32, `responseRequested` Boolean, `responseStatus`
  responseStatus, `sensitivity` String, `seriesMasterId` String, `showAs` String, `start`
  dateTimeTimeZone, `subject` String, `transactionId` String, `type` String, `webLink` String.
  `dateTimeTimeZone` is `dateTime` (String, `2017-08-29T04:00:00.0000000`) and `timeZone`
  (String).
- Graph (paging): a response with more results carries `@odata.nextLink`, a URL to request as it
  is until no response carries one; a page may hold zero results.
- Graph (throttling and errors): a throttled request is answered **429**, with `Retry-After` in
  seconds; wait that long and retry, with an exponential backoff when no wait is named. **503**
  may also name a `Retry-After`. Errors are `{"error": {"code", "message", …}}`.

## What BIcraft does

- **Arguments.** Nothing, `null` or one record. `HierarchicalNavigation` must be true, false or
  null; `ColumnView` `"Basic"`, `"All"` or null; another field, another value or a second
  argument is refused by name before any request.
- **Sign-in.** Microsoft Entra ID only: the credential for Graph's URL must be a bearer token,
  from `source.sign_in {kind: odata, url: "https://graph.microsoft.com/"}` (BIcraft's own
  sign-in; its default scope for that URL is `https://graph.microsoft.com/.default`, which asks
  for the delegated permissions the application is granted, such as `Calendars.Read`) or a pasted
  organizational token (`source.credentials {kind: web, url: "https://graph.microsoft.com/",
  authentication: bearer | organizational, token}`). Another credential is refused before a
  request is sent, naming the kind found. A token never appears in an error.
- **Navigation** (`HierarchicalNavigation` true). One row per calendar of `GET
  /me/calendars?$select=id,name` (every page): `Name` the calendar's name, `Data` its events
  (`GET /me/calendars/{id}/events`, the id percent-encoded), `Kind` `"Table"`; navigated
  `Source{[Name="Calendar"]}[Data]`. Two calendars of the same name are both listed, so a
  lookup by that name fails as any ambiguous key does in M. Learn shows no Navigator: this shape
  is BIcraft's reading of "a hierarchical navigation table over the Calendars collection", not
  compared with Desktop. With `HierarchicalNavigation = false` the call itself is the events
  table (`GET /me/events`).
- **Columns.** Named as Graph names the event's properties, in the resource page's order.
  `ColumnView = "All"` gives the 42 properties; `"Basic"` (the default) gives fourteen of them:
  `categories`, `end`, `id`, `importance`, `isAllDay`, `isCancelled`, `location`, `organizer`,
  `sensitivity`, `showAs`, `start`, `subject`, `type`, `webLink`. **Learn does not list the
  Basic columns: this set is BIcraft's choice**, to compare with Desktop. Types follow the
  resource page: String and the enumerations as text, Boolean as logical, Int32 as a whole
  number, DateTimeOffset as `datetimezone`; a complex type (`start`, `end`, `location`,
  `organizer`, `body`, …) is a record of its JSON fields, a collection a list, nested objects
  records and arrays lists (at most 32 levels deep); `start` and `end` stay records of
  `dateTime` and `timeZone` text, as Graph gives them. A value of the wrong JSON type is an error
  naming the property.
- **Rows.** Every request sends `$select` with the columns read (a `Table.SelectColumns` after
  the call reads fewer) and the first sends `$top` (100, or the row limit when smaller, as a
  preview's); the rows follow `@odata.nextLink` as Graph writes it, on Graph's origin only,
  within the OData connector's page cap, and stop as soon as a row limit is reached. A row past
  the caller's row cap is a limit error. Nothing else folds: filters and sorts are applied by
  BIcraft once the rows are read.
- **Throttling.** A 429 or 503 is retried after its `Retry-After` (whole seconds), else after a
  backoff from one second doubling, within the bounds of `Settings::retry` (5 retries, 10 s a
  wait, 30 s in all); a longer wait or more retries give the error, saying how many retries were
  made and the wait Graph asked for. A 401 or 403 is a credentials error with Graph's message.
- **Privacy and settings.** One web source for every call, `https://graph.microsoft.com/` (the
  call names no URL), privacy kind `web`; Data source settings lists it under that URL.
- **CLI and MCP.** `source.navigate {kind: outlook_calendar, hierarchical?: bool, column_view?:
  "Basic" | "All"}` answers the calendars (or the one events table) with their queries; preview
  and load with `allow_connectors: ["odata"]`.

## Left

A real mailbox (the scopes BIcraft's sign-in application is granted for Graph, Graph's page sizes
and throttling seen); Desktop's Navigator and its Basic columns compared (names, order, types,
whether `start` and `end` become date-times); loading a table: Get data's *Microsoft Outlook
Calendar* entry (2026-12-17, G58) lists and previews the calendars, but the model takes no record
column, so Load names them until they are expanded; `MicrosoftGraphMail.Contents`
(Microsoft Outlook Mail), whose page names the function but no parameter, Navigator or column.
