//! `MicrosoftGraphCalendar.Contents([options])`, Power Query's Microsoft Outlook Calendar
//! connector: the signed-in user's calendars and events read from Microsoft Graph's REST API
//! (`https://graph.microsoft.com/v1.0/`), with a Microsoft Entra ID organizational account only
//! (any other credential is refused before a request is sent).
//!
//! - `HierarchicalNavigation` (default true): a navigation table with one row per calendar
//!   (`GET /me/calendars`), `Name` its name and `Data` its events
//!   (`GET /me/calendars/{id}/events`); false: the call is the events table (`GET /me/events`).
//! - `ColumnView` (`"Basic"`, the default, or `"All"`): fourteen of the event's properties
//!   ([`BASIC`], BIcraft's choice: Learn does not list them) or all 42 ([`EVENT`]), named and
//!   typed as Graph's *event* resource type gives them: complex types as records, collections as
//!   lists, `DateTimeOffset` as `datetimezone`.
//! - Every request sends `$select`; the first `$top`; pages follow `@odata.nextLink` as written,
//!   on Graph's origin only, within the page cap of [`crate::Settings`], and stop at a row
//!   limit. A 429 or 503 is retried after its `Retry-After` within [`crate::Settings::retry`].
//!
//! See docs/formats/outlook.md.
//! Role: connect connector

use std::sync::Arc;

use bicraft_data::connect::{
    Arg, ConnectError, ConnectErrorKind, NavEntry, RemoteColumn, RemoteQuery, RemoteRows, RemoteType,
    RemoteValue, Source,
};
use bicraft_data::retry::Throttle;
use serde_json::Value;

use crate::dynamics::require_entra;
use crate::http::{self, Client, Request, net, source, unsupported};

/// `MicrosoftGraphCalendar.Contents`.
pub const FUNCTION: &str = "MicrosoftGraphCalendar.Contents";
/// Microsoft Graph's v1.0 REST root.
pub const GRAPH_ROOT: &str = "https://graph.microsoft.com/v1.0/";
/// The URL a Graph token is stored and signed in for (`source.sign_in {kind: odata, url}`).
pub const SIGN_IN_URL: &str = "https://graph.microsoft.com/";
/// `$top` of the first page (a smaller row limit is sent instead).
const PAGE_TOP: u64 = 100;
/// Most calendars listed.
const MAX_CALENDARS: usize = 10_000;
/// Most levels of nested objects and arrays in one value.
const MAX_DEPTH: usize = 32;
/// Longest calendar id or name read.
const MAX_ID: usize = 4096;

/// The JSON shape of an event property.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// String and the enumerations Graph writes as strings.
    Text,
    Bool,
    Int32,
    /// `DateTimeOffset`.
    Instant,
    /// A complex type: a JSON object.
    Object,
    /// A collection: a JSON array.
    Array,
}

/// The properties of Graph's *event* resource type (v1.0), in the resource page's order.
pub const EVENT: [(&str, Shape); 42] = [
    ("allowNewTimeProposals", Shape::Bool),
    ("attendees", Shape::Array),
    ("body", Shape::Object),
    ("bodyPreview", Shape::Text),
    ("cancelledOccurrences", Shape::Array),
    ("categories", Shape::Array),
    ("changeKey", Shape::Text),
    ("createdDateTime", Shape::Instant),
    ("end", Shape::Object),
    ("hasAttachments", Shape::Bool),
    ("hideAttendees", Shape::Bool),
    ("iCalUId", Shape::Text),
    ("id", Shape::Text),
    ("importance", Shape::Text),
    ("isAllDay", Shape::Bool),
    ("isCancelled", Shape::Bool),
    ("isDraft", Shape::Bool),
    ("isOnlineMeeting", Shape::Bool),
    ("isOrganizer", Shape::Bool),
    ("isReminderOn", Shape::Bool),
    ("lastModifiedDateTime", Shape::Instant),
    ("location", Shape::Object),
    ("locations", Shape::Array),
    ("onlineMeeting", Shape::Object),
    ("onlineMeetingProvider", Shape::Text),
    ("onlineMeetingUrl", Shape::Text),
    ("organizer", Shape::Object),
    ("originalEndTimeZone", Shape::Text),
    ("originalStart", Shape::Instant),
    ("originalStartTimeZone", Shape::Text),
    ("recurrence", Shape::Object),
    ("reminderMinutesBeforeStart", Shape::Int32),
    ("responseRequested", Shape::Bool),
    ("responseStatus", Shape::Object),
    ("sensitivity", Shape::Text),
    ("seriesMasterId", Shape::Text),
    ("showAs", Shape::Text),
    ("start", Shape::Object),
    ("subject", Shape::Text),
    ("transactionId", Shape::Text),
    ("type", Shape::Text),
    ("webLink", Shape::Text),
];

/// The event properties of `ColumnView = "Basic"`: BIcraft's choice (Learn lists none).
pub const BASIC: [&str; 14] = [
    "categories",
    "end",
    "id",
    "importance",
    "isAllDay",
    "isCancelled",
    "location",
    "organizer",
    "sensitivity",
    "showAs",
    "start",
    "subject",
    "type",
    "webLink",
];

fn remote_type(s: Shape) -> RemoteType {
    match s {
        Shape::Text => RemoteType::Text,
        Shape::Bool => RemoteType::Logical,
        Shape::Int32 => RemoteType::Int32,
        Shape::Instant => RemoteType::DateTimeZone,
        Shape::Object => RemoteType::Record,
        Shape::Array => RemoteType::Any,
    }
}

/// The checked options of a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// `HierarchicalNavigation`: calendars, then their events; false: the events table.
    pub hierarchical: bool,
    /// `ColumnView = "All"`: every event property; false: [`BASIC`].
    pub all_columns: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            hierarchical: true,
            all_columns: false,
        }
    }
}

/// Checks a `MicrosoftGraphCalendar.Contents` call's arguments.
pub fn options(args: &[Arg]) -> Result<Options, ConnectError> {
    let mut out = Options::default();
    if args.len() > 1 {
        return Err(unsupported(format!(
            "{FUNCTION} takes one argument, an options record"
        )));
    }
    match args.first() {
        None | Some(Arg::Null) => {}
        Some(Arg::Record(fields)) => {
            for (name, v) in fields {
                match (name.as_str(), v) {
                    (_, Arg::Null) => {}
                    ("HierarchicalNavigation", Arg::Logical(b)) => out.hierarchical = *b,
                    ("HierarchicalNavigation", _) => {
                        return Err(unsupported(format!(
                            "{FUNCTION}: `HierarchicalNavigation` must be true, false or null"
                        )));
                    }
                    ("ColumnView", Arg::Text(t)) if t == "Basic" || t == "All" => {
                        out.all_columns = t == "All"
                    }
                    ("ColumnView", _) => {
                        return Err(unsupported(format!(
                            "{FUNCTION}: `ColumnView` must be \"Basic\", \"All\" or null"
                        )));
                    }
                    (other, _) => {
                        return Err(unsupported(format!(
                            "{FUNCTION}: the option `{}` is not supported (it takes HierarchicalNavigation and ColumnView)",
                            http::clip(other)
                        )));
                    }
                }
            }
        }
        Some(_) => return Err(unsupported(format!("{FUNCTION}: the options must be a record"))),
    }
    Ok(out)
}

/// The event properties a view reads, with their shapes.
fn view(all: bool) -> Vec<(&'static str, Shape)> {
    EVENT
        .iter()
        .filter(|(n, _)| all || BASIC.contains(n))
        .map(|(n, s)| (*n, *s))
        .collect()
}

fn column(name: &str, s: Shape) -> RemoteColumn {
    RemoteColumn {
        name: name.to_string(),
        ty: remote_type(s),
        comparable: false,
        padded_text: false,
        binary_collation: None,
    }
}

/// `text` percent-encoded as one path segment.
fn segment(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'=') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A JSON value of a complex property or collection as an M value: objects as records, arrays
/// as lists, at most [`MAX_DEPTH`] levels deep.
fn nested(v: &Value, depth: usize) -> Result<RemoteValue, String> {
    if depth > MAX_DEPTH {
        return Err(format!("a value is nested more than {MAX_DEPTH} levels deep"));
    }
    Ok(match v {
        Value::Null => RemoteValue::Null,
        Value::Bool(b) => RemoteValue::Logical(*b),
        Value::Number(n) => match n.as_i64() {
            Some(i) => RemoteValue::Int(i),
            None => n.as_f64().map_or(RemoteValue::Null, RemoteValue::Double),
        },
        Value::String(s) => RemoteValue::Text(s.clone()),
        Value::Array(a) => RemoteValue::List(
            a.iter()
                .map(|x| nested(x, depth + 1))
                .collect::<Result<Vec<_>, _>>()?,
        ),
        Value::Object(o) => RemoteValue::Record(
            o.iter()
                .map(|(k, x)| Ok((k.clone(), nested(x, depth + 1)?)))
                .collect::<Result<Vec<_>, String>>()?,
        ),
    })
}

/// One property value as a value of its shape (`None`: it does not read as one).
fn cell(v: &Value, s: Shape) -> Result<Option<RemoteValue>, String> {
    if v.is_null() {
        return Ok(Some(RemoteValue::Null));
    }
    Ok(match s {
        Shape::Text => crate::odata::value(v, RemoteType::Text),
        Shape::Bool => crate::odata::value(v, RemoteType::Logical),
        Shape::Int32 => crate::odata::value(v, RemoteType::Int32),
        Shape::Instant => crate::odata::value(v, RemoteType::DateTimeZone),
        Shape::Object if v.is_object() => Some(nested(v, 0)?),
        Shape::Array if v.is_array() => Some(nested(v, 0)?),
        Shape::Object | Shape::Array => None,
    })
}

/// One event as a row of `columns` (a missing property is null).
fn event_row(e: &Value, columns: &[(&str, Shape)]) -> Result<Vec<RemoteValue>, ConnectError> {
    let Some(obj) = e.as_object() else {
        return Err(net(format!("{FUNCTION}: an event is not a JSON object")));
    };
    columns
        .iter()
        .map(|(name, s)| {
            let v = obj.get(*name).unwrap_or(&Value::Null);
            match cell(v, *s) {
                Ok(Some(x)) => Ok(x),
                Ok(None) => Err(net(format!(
                    "{FUNCTION}: the value `{}` of the event property `{name}` does not read as its type",
                    http::clip(&v.to_string())
                ))),
                Err(why) => Err(net(format!("{FUNCTION}: the event property `{name}`: {why}"))),
            }
        })
        .collect()
}

/// The rows of one page of events (a response body) and its next link (the reader the fuzz
/// smoke test exercises), every property of [`EVENT`] read.
pub fn page_rows(body: &[u8]) -> Result<(Vec<Vec<RemoteValue>>, Option<String>), ConnectError> {
    let page = parse(body)?;
    let cols = view(true);
    let rows = items(&page)?
        .iter()
        .map(|e| event_row(e, &cols))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((rows, next_link(&page)?))
}

/// Calendars, each its name and id.
pub type Calendars = Vec<(String, String)>;

/// The calendars of one page of `/me/calendars` and its next link (the reader the fuzz smoke
/// test exercises).
pub fn calendar_page(body: &[u8]) -> Result<(Calendars, Option<String>), ConnectError> {
    let page = parse(body)?;
    Ok((calendars_of(items(&page)?)?, next_link(&page)?))
}

/// The calendars (name, id) of a page's items.
fn calendars_of(list: &[Value]) -> Result<Calendars, ConnectError> {
    let mut out = Vec::new();
    for c in list {
        let (Some(id), Some(name)) = (
            c.get("id").and_then(Value::as_str),
            c.get("name").and_then(Value::as_str),
        ) else {
            return Err(net(format!("{FUNCTION}: a calendar has no text `id` and `name`")));
        };
        if id.is_empty() || id.len() > MAX_ID || name.len() > MAX_ID {
            return Err(net(format!(
                "{FUNCTION}: a calendar's id is empty or its id or name is longer than {MAX_ID} bytes"
            )));
        }
        out.push((name.to_string(), id.to_string()));
    }
    Ok(out)
}

fn parse(body: &[u8]) -> Result<Value, ConnectError> {
    let body = body.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(body);
    serde_json::from_slice(body)
        .map_err(|e| net(format!("{FUNCTION}: Microsoft Graph's answer is not JSON: {e}")))
}

fn items(page: &Value) -> Result<&Vec<Value>, ConnectError> {
    page.get("value").and_then(Value::as_array).ok_or_else(|| {
        net(format!(
            "{FUNCTION}: Microsoft Graph's answer holds no `value` list"
        ))
    })
}

fn next_link(page: &Value) -> Result<Option<String>, ConnectError> {
    match page.get("@odata.nextLink") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if !s.is_empty() && s.len() <= http::MAX_URL => Ok(Some(s.clone())),
        Some(_) => Err(net(format!(
            "{FUNCTION}: Microsoft Graph's `@odata.nextLink` is not a URL"
        ))),
    }
}

/// Graph's error message (`error.message`), clipped.
fn graph_message(body: &[u8]) -> Option<String> {
    let v: Value = serde_json::from_slice(body).ok()?;
    v.pointer("/error/message")
        .and_then(Value::as_str)
        .map(http::clip)
}

/// One `MicrosoftGraphCalendar.Contents` call.
pub struct Calendar {
    client: Arc<Client>,
    /// Graph's REST root, ending with `/`.
    root: String,
    opts: Options,
    /// The calendars (name, id), read once.
    calendars: Option<Calendars>,
}

impl Calendar {
    /// `root`: Graph's REST root ([`GRAPH_ROOT`]).
    pub fn new(client: Arc<Client>, root: &str, opts: Options) -> Self {
        Self {
            client,
            root: format!("{}/", root.trim().trim_end_matches('/')),
            opts,
            calendars: None,
        }
    }

    /// GETs `url`, retrying a throttled answer within the settings' bounds.
    fn get(&self, url: &str) -> Result<Value, ConnectError> {
        http::check_url(url)?;
        if http::origin(url) != http::origin(&self.root) {
            return Err(net(format!(
                "{FUNCTION}: Microsoft Graph pointed to another host ({})",
                http::clip(url)
            )));
        }
        require_entra(&self.client, url, FUNCTION, SIGN_IN_URL)?;
        let r = Request {
            url: url.to_string(),
            headers: vec![("Accept".into(), "application/json".into())],
            ..Request::default()
        };
        let max = usize::try_from(self.client.settings().max_response_bytes).unwrap_or(usize::MAX);
        let mut throttle = Throttle::new(self.client.settings().retry);
        loop {
            let resp = self.client.send(&r, max, false)?;
            if (200..300).contains(&resp.status) {
                return parse(&resp.body);
            }
            let throttled = matches!(resp.status, 429 | 503);
            if throttled && throttle.wait(resp.retry_after) {
                continue;
            }
            let message = graph_message(&resp.body)
                .map(|m| format!(": {m}"))
                .unwrap_or_default();
            let mut text = format!(
                "{FUNCTION}: Microsoft Graph answered {} {} for {}{message}",
                resp.status,
                resp.reason,
                http::clip(url)
            );
            let said = throttle.said();
            if throttled && !said.is_empty() {
                text = format!("{text} ({said})");
            }
            return Err(match resp.status {
                401 | 403 => ConnectError::new(
                    ConnectErrorKind::Credentials,
                    format!(
                        "{text}. Sign in with source.sign_in {{kind: odata, url: \"{SIGN_IN_URL}\"}} with an account that \
                         may read its calendars (Calendars.Read)"
                    ),
                ),
                429 | 503 => net(text),
                _ => source(text),
            });
        }
    }

    /// Calls `each` with the items of `first` and the pages its `@odata.nextLink` leads to,
    /// until it returns false or no page follows.
    fn pages(
        &self,
        first: String,
        mut each: impl FnMut(&[Value]) -> Result<bool, ConnectError>,
    ) -> Result<(), ConnectError> {
        let mut url = first;
        let mut pages = 0usize;
        loop {
            pages = pages.saturating_add(1);
            let page = self.get(&url)?;
            if !each(items(&page)?)? {
                return Ok(());
            }
            let Some(next) = next_link(&page)? else {
                return Ok(());
            };
            if next == url {
                return Err(net(format!(
                    "{FUNCTION}: Microsoft Graph's next page is the same page"
                )));
            }
            if pages >= self.client.settings().max_pages {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!("{FUNCTION}: the answer runs over more than {pages} pages"),
                ));
            }
            url = next;
        }
    }

    fn calendars(&mut self) -> Result<&[(String, String)], ConnectError> {
        if self.calendars.is_none() {
            let mut out: Calendars = Vec::new();
            let first = format!("{}me/calendars?$select=id,name", self.root);
            self.pages(first, |list| {
                let page = calendars_of(list)?;
                if out.len().saturating_add(page.len()) > MAX_CALENDARS {
                    return Err(ConnectError::new(
                        ConnectErrorKind::Limit,
                        format!("{FUNCTION}: the account has more than {MAX_CALENDARS} calendars"),
                    ));
                }
                out.extend(page);
                Ok(true)
            })?;
            self.calendars = Some(out);
        }
        Ok(self.calendars.as_deref().unwrap_or_default())
    }

    /// The events URL of the table at `path`.
    fn events_url(&mut self, path: &[String]) -> Result<String, ConnectError> {
        match (self.opts.hierarchical, path) {
            (false, []) => Ok(format!("{}me/events", self.root)),
            (true, [name]) => {
                let found: Vec<&(String, String)> =
                    self.calendars()?.iter().filter(|(n, _)| n == name).collect();
                match found.as_slice() {
                    [(_, id)] => {
                        let id = segment(id);
                        Ok(format!("{}me/calendars/{id}/events", self.root))
                    }
                    [] => Err(source(format!(
                        "{FUNCTION}: there is no calendar `{}`",
                        http::clip(name)
                    ))),
                    _ => Err(source(format!(
                        "{FUNCTION}: more than one calendar is named `{}`",
                        http::clip(name)
                    ))),
                }
            }
            _ => Err(source(format!("{FUNCTION}: {} is not a table", path.join(" › ")))),
        }
    }

    /// The columns a query reads, or `None` when it names a column the view does not have.
    fn wanted(&self, q: &RemoteQuery) -> Option<Vec<(&'static str, Shape)>> {
        let all = view(self.opts.all_columns);
        match &q.columns {
            None => Some(all),
            Some(names) => names
                .iter()
                .map(|n| all.iter().find(|(c, _)| c == n).copied())
                .collect(),
        }
    }

    /// The first URL of a query's rows.
    fn first_url(&mut self, q: &RemoteQuery, cols: &[(&str, Shape)]) -> Result<String, ConnectError> {
        let base = self.events_url(&q.table)?;
        let select: Vec<&str> = cols.iter().map(|(n, _)| *n).collect();
        let top = q.limit.map_or(PAGE_TOP, |l| l.clamp(1, PAGE_TOP));
        Ok(http::with_query(
            &base,
            &[
                ("$select".into(), select.join(",")),
                ("$top".into(), top.to_string()),
            ],
        ))
    }
}

impl Source for Calendar {
    fn lookup(&mut self, _: &[String], _: &str, _: Option<&str>) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        if !self.opts.hierarchical || !path.is_empty() {
            return Err(source(format!(
                "{FUNCTION}: nothing to list at {}",
                path.join(" › ")
            )));
        }
        Ok(self
            .calendars()?
            .iter()
            .map(|(name, _)| NavEntry {
                name: name.clone(),
                kind: "Table".into(),
                leaf: true,
                fields: Vec::new(),
            })
            .collect())
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        match (self.opts.hierarchical, path.len()) {
            (false, 0) | (true, 1) => Ok(view(self.opts.all_columns)
                .into_iter()
                .map(|(n, s)| column(n, s))
                .collect()),
            _ => Err(source(format!("{FUNCTION}: {} is not a table", path.join(" › ")))),
        }
    }

    fn root_is_table(&self) -> bool {
        !self.opts.hierarchical
    }

    fn root_folds(&self) -> bool {
        !self.opts.hierarchical
    }

    fn native(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        let Some(cols) = self.wanted(q) else {
            return Ok(None);
        };
        Ok(Some(self.first_url(q, &cols)?))
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let cols = self.wanted(q).unwrap_or_default();
        let columns: Vec<RemoteColumn> = cols.iter().map(|(n, s)| column(n, *s)).collect();
        if cols.is_empty() || q.limit == Some(0) {
            // a column the view does not have (the evaluator says which), or no rows asked for
            return Ok(RemoteRows {
                columns,
                rows: Vec::new(),
            });
        }
        let first = self.first_url(q, &cols)?;
        let limit = q
            .limit
            .and_then(|l| usize::try_from(l).ok())
            .unwrap_or(usize::MAX);
        let mut rows = Vec::new();
        self.pages(first, |list| {
            for e in list {
                if rows.len() >= limit {
                    return Ok(false);
                }
                if rows.len() >= max_rows {
                    return Err(ConnectError::new(
                        ConnectErrorKind::Limit,
                        format!("{FUNCTION}: the events table has more than {max_rows} rows"),
                    ));
                }
                rows.push(event_row(e, &cols)?);
            }
            Ok(rows.len() < limit)
        })?;
        Ok(RemoteRows { columns, rows })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments() {
        assert_eq!(options(&[]).unwrap(), Options::default());
        let o = options(&[Arg::Record(vec![
            ("HierarchicalNavigation".into(), Arg::Logical(false)),
            ("ColumnView".into(), Arg::Text("All".into())),
        ])])
        .unwrap();
        assert!(!o.hierarchical && o.all_columns);
        for bad in [
            Arg::Record(vec![("ColumnView".into(), Arg::Text("all".into()))]),
            Arg::Record(vec![("HierarchicalNavigation".into(), Arg::Number(1.0))]),
            Arg::Record(vec![("Top".into(), Arg::Number(1.0))]),
            Arg::Text("x".into()),
        ] {
            assert!(options(&[bad]).is_err());
        }
        assert!(options(&[Arg::Null, Arg::Null]).is_err());
    }

    #[test]
    fn basic_is_a_subset_of_the_event_in_order() {
        let all: Vec<&str> = EVENT.iter().map(|(n, _)| *n).collect();
        let basic: Vec<&str> = view(false).into_iter().map(|(n, _)| n).collect();
        assert_eq!(basic, BASIC);
        assert!(basic.iter().all(|b| all.contains(b)));
    }

    #[test]
    fn ids_are_one_segment() {
        assert_eq!(segment("AAMk/ab+c=="), "AAMk%2Fab%2Bc==");
    }

    #[test]
    fn hostile_values() {
        let mut deep = Value::Null;
        for _ in 0..40 {
            deep = Value::Array(vec![deep]);
        }
        let e = serde_json::json!({ "attendees": deep });
        assert!(event_row(&e, &[("attendees", Shape::Array)]).is_err());
        let e = serde_json::json!({ "isAllDay": "yes", "start": [1] });
        assert!(event_row(&e, &[("isAllDay", Shape::Bool)]).is_err());
        assert!(event_row(&e, &[("start", Shape::Object)]).is_err());
        assert!(event_row(&serde_json::json!([1]), &[]).is_err());
        assert!(page_rows(b"{\"value\": 3}").is_err());
        assert!(calendar_page(b"{\"value\": [{\"id\": 3}]}").is_err());
        assert!(page_rows(b"{\"value\": [], \"@odata.nextLink\": 4}").is_err());
    }
}
