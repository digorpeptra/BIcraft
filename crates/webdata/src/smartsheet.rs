//! `SmartsheetGlobal.Contents(region)`: the workspaces, folders, sheets and reports a Smartsheet
//! access token reaches, each sheet and report a table, through Smartsheet's REST API 2.0.
//! Role: load connector
//!
//! Microsoft Learn's *Smartsheet* connector page documents the function (a `region`, `"US"` or
//! `"EU"`, and an optional options record with no documented field) and says it returns a nested
//! table of sheets, reports, folders and workspaces; `SmartsheetGlobal.Query` is named there
//! without its parameters, so it is refused. The Navigator is BIcraft's own shape over the API's
//! lists (docs/formats/smartsheet.md):
//!
//! - the root lists the workspaces (`GET /workspaces`, `maxItems`/`lastKey` pages), then a
//!   `Sheets` folder (`GET /sheets`, `page`/`pageSize` pages) and a `Reports` folder
//!   (`GET /reports`);
//! - a workspace or folder lists its folders, sheets and reports (`GET …/{id}/children`);
//! - a sheet (`GET /sheets/{id}`) or report (`GET /reports/{id}`) is a table read page by page
//!   ([`ROW_PAGE`] rows), its columns typed by their Smartsheet column type ([`column_type`]).
//!
//! The requests carry the session's Smartsheet access token as a bearer header, sent only to the
//! two API roots. A `429` (the API's rate limit, `errorCode` 4003) is retried within the
//! settings' bounds, then named. Every read is bounded in pages, items, rows and bytes.

use std::collections::HashMap;
use std::sync::Arc;

use bicraft_data::connect::{
    Arg, ConnectError, ConnectErrorKind, Connector, NavEntry, Pred, RemoteColumn, RemoteQuery, RemoteRows,
    RemoteType, RemoteValue, Source, ticks_below,
};
use bicraft_data::retry::{Retry, Throttle};
use serde_json::Value;

use crate::Settings;
use crate::auth::Credential;
use crate::google_sheets::{TokenProvider, api_root};
use crate::http::{Client, Request, clip, encode, net, source, unsupported};

/// The M function this connector runs.
pub const FUNCTION: &str = "SmartsheetGlobal.Contents";
/// The function Learn names without documenting its parameters: refused.
pub const QUERY_FUNCTION: &str = "SmartsheetGlobal.Query";
/// The one Smartsheet source of a session (one token serves every call).
pub const SOURCE: &str = "Smartsheet";
/// The US region's API root (Smartsheet API reference, *Introduction*).
pub const US_ROOT: &str = "https://api.smartsheet.com/2.0/";
/// The EU region's API root.
pub const EU_ROOT: &str = "https://api.smartsheet.eu/2.0/";
/// Items asked for per page of a list (the API's default and least `maxItems`).
pub const LIST_PAGE: u32 = 100;
/// Rows asked for per page of a sheet or report.
pub const ROW_PAGE: u64 = 1000;
/// The root's folder of every sheet, and of every report (their `Id`).
pub const SHEETS_ID: &str = "sheets";
pub const REPORTS_ID: &str = "reports";
/// Most pages of one list.
const MAX_LIST_PAGES: usize = 1000;
/// Most items of one list.
const MAX_ITEMS: usize = 10_000;
/// Most columns of one sheet or report.
const MAX_COLUMNS: usize = 2000;
/// Longest name or column title taken.
const MAX_NAME: usize = 4096;
/// Longest id taken (an unsigned 64-bit number).
const MAX_ID: usize = 20;

/// A region of `SmartsheetGlobal.Contents`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Region {
    Us,
    Eu,
}

impl Region {
    /// The region's name as M writes it.
    pub fn name(self) -> &'static str {
        match self {
            Region::Us => "US",
            Region::Eu => "EU",
        }
    }

    /// The region's API root.
    pub fn default_root(self) -> &'static str {
        match self {
            Region::Us => US_ROOT,
            Region::Eu => EU_ROOT,
        }
    }
}

/// The region a call names: `"US"` or `"EU"` (Learn's allowed values; case and spaces ignored).
pub fn region(text: &str) -> Result<Region, ConnectError> {
    match text.trim().to_ascii_uppercase().as_str() {
        "US" => Ok(Region::Us),
        "EU" => Ok(Region::Eu),
        _ => Err(unsupported(format!(
            "{FUNCTION}: the region must be \"US\" or \"EU\", not \"{}\" (the connector offers no \
             other region)",
            clip(text)
        ))),
    }
}

/// The region of a call's arguments: `(region)` or `(region, options)`, the options `null` or an
/// empty record (Learn documents no option).
pub fn call_region(args: &[Arg]) -> Result<Region, ConnectError> {
    let (r, options) = match args {
        [r] => (r, None),
        [r, o] => (r, Some(o)),
        _ => {
            return Err(unsupported(format!(
                "{FUNCTION} takes a region and an optional options record ({} arguments given)",
                args.len()
            )));
        }
    };
    match options {
        None | Some(Arg::Null) => {}
        Some(Arg::Record(fields)) => {
            if let Some((name, _)) = fields.first() {
                return Err(unsupported(format!(
                    "{FUNCTION}: the option `{}` is not supported (Learn documents none)",
                    clip(name)
                )));
            }
        }
        Some(_) => return Err(unsupported(format!("{FUNCTION}: the options must be a record"))),
    }
    match r {
        Arg::Text(t) => region(t),
        _ => Err(unsupported(format!(
            "{FUNCTION}: the region must be text, \"US\" or \"EU\""
        ))),
    }
}

/// What a navigation row is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    Workspace,
    Folder,
    Sheet,
    Report,
}

impl ItemKind {
    /// The navigation table's `Kind`.
    pub fn name(self) -> &'static str {
        match self {
            ItemKind::Workspace => "Workspace",
            ItemKind::Folder => "Folder",
            ItemKind::Sheet => "Sheet",
            ItemKind::Report => "Report",
        }
    }

    fn leaf(self) -> bool {
        matches!(self, ItemKind::Sheet | ItemKind::Report)
    }
}

/// A workspace, folder, sheet or report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// The Smartsheet id, as decimal text (or [`SHEETS_ID`], [`REPORTS_ID`]).
    pub id: String,
    pub name: String,
    pub kind: ItemKind,
}

/// A JSON answer, or why it is not one.
fn json_of(body: &[u8], what: &str) -> Result<Value, String> {
    serde_json::from_slice(body).map_err(|e| format!("{what} is not JSON ({e})"))
}

/// An id: a whole number, or text of digits.
fn id_of(v: Option<&Value>) -> Option<String> {
    let s = match v? {
        Value::Number(n) => n.as_u64()?.to_string(),
        Value::String(s) => s.clone(),
        _ => return None,
    };
    (!s.is_empty() && s.len() <= MAX_ID && s.bytes().all(|b| b.is_ascii_digit())).then_some(s)
}

/// A bounded text field.
fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| s.len() <= MAX_NAME)
}

/// The items of a list answer's `data`, each of `kind`, or of its `resourceType` when `kind` is
/// `None` (a children list: dashboards, templates and unknown kinds are left out).
fn items(v: &Value, kind: Option<ItemKind>, what: &str) -> Result<Vec<Item>, String> {
    let mut out = Vec::new();
    let data = match v.get("data") {
        None | Some(Value::Null) => return Ok(out),
        Some(Value::Array(a)) => a,
        Some(_) => return Err(format!("{what}: `data` is not a list")),
    };
    for d in data {
        let kind = match kind {
            Some(k) => k,
            None => match d.get("resourceType").and_then(Value::as_str) {
                Some("folder") => ItemKind::Folder,
                Some("sheet") => ItemKind::Sheet,
                Some("report") => ItemKind::Report,
                _ => continue,
            },
        };
        let id = id_of(d.get("id")).ok_or_else(|| format!("{what} names an item without a numeric id"))?;
        if out.len() >= MAX_ITEMS {
            return Err(format!("{what} holds more than {MAX_ITEMS} items on a page"));
        }
        out.push(Item {
            id,
            name: text(d, "name").unwrap_or("").to_string(),
            kind,
        });
    }
    Ok(out)
}

/// A page of a list with `page` and `pageSize` (`GET /sheets`, `GET /reports`): its items, all of
/// `kind`, and the number of pages (`totalPages`; none: this page is the last).
pub fn parse_page_list(body: &[u8], kind: ItemKind) -> Result<(Vec<Item>, u64), String> {
    let v = json_of(body, "the list")?;
    let list = items(&v, Some(kind), "the list")?;
    let pages = match v.get("totalPages") {
        None | Some(Value::Null) => 0,
        Some(p) => p.as_u64().ok_or("the list's totalPages is not a whole number")?,
    };
    Ok((list, pages))
}

/// A page of a list with `maxItems` and `lastKey` (`GET /workspaces`: all of `kind`; a children
/// list: `None`, each by its `resourceType`): its items and the next page's key.
pub fn parse_key_list(body: &[u8], kind: Option<ItemKind>) -> Result<(Vec<Item>, Option<String>), String> {
    let v = json_of(body, "the list")?;
    let list = items(&v, kind, "the list")?;
    let next = text(&v, "lastKey")
        .filter(|k| !k.is_empty() && k.len() <= 1024)
        .map(str::to_string);
    Ok((list, next))
}

/// A column of a sheet or report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    /// The id cells name it by (`id`, a report's `virtualId`).
    pub id: String,
    pub title: String,
    /// The Smartsheet column type (`TEXT_NUMBER`, …).
    pub kind: String,
    pub ty: RemoteType,
}

/// The M type of a column of Smartsheet type `kind` (and system column type `system`).
pub fn column_type(kind: &str, system: &str) -> RemoteType {
    match (kind, system) {
        ("TEXT_NUMBER", "AUTO_NUMBER") => RemoteType::Text,
        ("TEXT_NUMBER", _) => RemoteType::Any,
        ("DATE", _) => RemoteType::Date,
        ("ABSTRACT_DATETIME", _) => RemoteType::DateTime,
        ("DATETIME", _) => RemoteType::DateTimeZone,
        ("CHECKBOX", _) => RemoteType::Logical,
        _ => RemoteType::Text,
    }
}

/// `n` digits of `s` from `at`.
fn digits(s: &str, at: usize, n: usize) -> Option<u32> {
    let d = s.get(at..at.checked_add(n)?)?;
    if d.bytes().all(|b| b.is_ascii_digit()) {
        d.parse().ok()
    } else {
        None
    }
}

/// A date and time read from ISO 8601: `YYYY-MM-DD[Thh:mm[:ss[.fff…]]][Z|±hh:mm]`, as (year,
/// month, day, milliseconds of the day, offset in minutes when one is written).
pub fn parse_iso(s: &str) -> Option<(i32, u8, u8, u32, Option<i16>)> {
    if s.len() > 64 || s.get(4..5)? != "-" || s.get(7..8)? != "-" {
        return None;
    }
    let (y, m, d) = (digits(s, 0, 4)?, digits(s, 5, 2)?, digits(s, 8, 2)?);
    let year = i32::try_from(y).ok()?;
    let days = bicraft_locale::calendar::days_in_month(i64::from(year), i64::from(m));
    if !(1..=12).contains(&m) || d < 1 || i64::from(d) > days {
        return None;
    }
    let (month, day) = (u8::try_from(m).ok()?, u8::try_from(d).ok()?);
    let rest = s.get(10..)?;
    if rest.is_empty() {
        return Some((year, month, day, 0, None));
    }
    let time = rest.strip_prefix('T')?;
    let hour = digits(time, 0, 2).filter(|h| *h < 24)?;
    if time.get(2..3)? != ":" {
        return None;
    }
    let minute = digits(time, 3, 2).filter(|m| *m < 60)?;
    let mut at = 5;
    let mut second = 0;
    let mut millis = 0;
    if time.get(5..6) == Some(":") {
        second = digits(time, 6, 2).filter(|s| *s < 60)?;
        at = 8;
        if time.get(8..9) == Some(".") {
            let frac: &str = time.get(9..)?;
            let n = frac.bytes().take_while(u8::is_ascii_digit).count();
            if n == 0 {
                return None;
            }
            let ms = frac.get(..n.min(3))?;
            millis = ms.parse::<u32>().ok()? * 10u32.pow(3u32.saturating_sub(u32::try_from(ms.len()).ok()?));
            at = 9usize.checked_add(n)?;
        }
    }
    let zone = time.get(at..)?;
    let offset = match zone {
        "" => None,
        "Z" | "z" => Some(0),
        z => {
            let sign = match z.get(..1)? {
                "+" => 1,
                "-" => -1,
                _ => return None,
            };
            if z.len() != 6 || z.get(3..4)? != ":" {
                return None;
            }
            let (h, mi) = (
                digits(z, 1, 2).filter(|h| *h < 24)?,
                digits(z, 4, 2).filter(|m| *m < 60)?,
            );
            Some(sign * i16::try_from(h * 60 + mi).ok()?)
        }
    };
    let ms = ((hour * 60 + minute) * 60 + second) * 1000 + millis;
    Some((year, month, day, ms, offset))
}

/// The value of a cell (`value`, `displayValue`) in a column of type `ty` named `column`: null
/// without a value (a checkbox: false); a value the type cannot read is an error.
pub fn cell_value(
    ty: RemoteType,
    value: Option<&Value>,
    display: Option<&str>,
    column: &str,
) -> Result<RemoteValue, String> {
    let bad = |v: &Value| {
        let shown = match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        format!(
            "Smartsheet returned `{}` in the {} column `{}`",
            clip(&shown),
            match ty {
                RemoteType::Date => "date",
                RemoteType::DateTime | RemoteType::DateTimeZone => "date and time",
                RemoteType::Logical => "checkbox",
                _ => "text",
            },
            clip(column)
        )
    };
    let v = match value {
        None | Some(Value::Null) => {
            return Ok(if ty == RemoteType::Logical {
                RemoteValue::Logical(false)
            } else {
                RemoteValue::Null
            });
        }
        Some(v) => v,
    };
    match ty {
        RemoteType::Logical => match v {
            Value::Bool(b) => Ok(RemoteValue::Logical(*b)),
            _ => Err(bad(v)),
        },
        RemoteType::Date => match v.as_str().and_then(parse_iso) {
            Some((year, month, day, 0, None)) => Ok(RemoteValue::Date { year, month, day }),
            _ => Err(bad(v)),
        },
        RemoteType::DateTime => match v.as_str().and_then(parse_iso) {
            Some((year, month, day, millis, _)) => Ok(RemoteValue::DateTime {
                year,
                month,
                day,
                millis,
            }
            .finer(ticks_below(v.as_str().unwrap_or_default()))),
            None => Err(bad(v)),
        },
        RemoteType::DateTimeZone => match v.as_str().and_then(parse_iso) {
            // the API gives dates and times in UTC
            Some((year, month, day, millis, offset)) => Ok(RemoteValue::DateTimeZone {
                year,
                month,
                day,
                millis,
                offset_minutes: offset.unwrap_or(0),
            }
            .finer(ticks_below(v.as_str().unwrap_or_default()))),
            None => Err(bad(v)),
        },
        RemoteType::Any => match v {
            Value::String(s) => Ok(RemoteValue::Text(s.clone())),
            Value::Bool(b) => Ok(RemoteValue::Logical(*b)),
            Value::Number(n) => match n.as_f64() {
                Some(x) if x.is_finite() => Ok(RemoteValue::Double(x)),
                _ => Err(bad(v)),
            },
            _ => Err(bad(v)),
        },
        _ => match v {
            Value::String(s) => Ok(RemoteValue::Text(s.clone())),
            Value::Bool(b) => Ok(RemoteValue::Text(b.to_string())),
            Value::Number(n) => Ok(RemoteValue::Text(
                display.map_or_else(|| n.to_string(), str::to_string),
            )),
            _ => Err(bad(v)),
        },
    }
}

/// A page of a sheet (`report` false) or report: its columns, rows and `totalRowCount`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TablePage {
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<RemoteValue>>,
    pub total_rows: u64,
}

/// Titles made unique: a repeated or empty title gets its column id.
fn unique_titles(columns: &mut [Column]) {
    let titles: Vec<String> = columns.iter().map(|c| c.title.clone()).collect();
    for c in columns.iter_mut() {
        if c.title.is_empty() {
            c.title.clone_from(&c.id);
        } else if titles.iter().filter(|t| **t == c.title).count() > 1 {
            c.title = format!("{} ({})", c.title, c.id);
        }
    }
}

/// A page of `GET /sheets/{id}` (`report` false) or `GET /reports/{id}` (`report` true).
pub fn parse_table(body: &[u8], report: bool) -> Result<TablePage, String> {
    let what = if report { "the report" } else { "the sheet" };
    let v = json_of(body, what)?;
    let (id_key, cell_key) = if report {
        ("virtualId", "virtualColumnId")
    } else {
        ("id", "columnId")
    };
    let mut columns = Vec::new();
    for c in v.get("columns").and_then(Value::as_array).into_iter().flatten() {
        let id =
            id_of(c.get(id_key)).ok_or_else(|| format!("{what} has a column without a numeric {id_key}"))?;
        if columns.len() >= MAX_COLUMNS {
            return Err(format!("{what} has more than {MAX_COLUMNS} columns"));
        }
        let kind = text(c, "type").unwrap_or("").to_string();
        let ty = column_type(&kind, text(c, "systemColumnType").unwrap_or(""));
        columns.push(Column {
            id,
            title: text(c, "title").unwrap_or("").to_string(),
            kind,
            ty,
        });
    }
    unique_titles(&mut columns);
    let at: HashMap<&str, usize> = columns
        .iter()
        .enumerate()
        .map(|(i, c)| (c.id.as_str(), i))
        .collect();
    let mut rows = Vec::new();
    for r in v.get("rows").and_then(Value::as_array).into_iter().flatten() {
        let mut cells: Vec<Option<&Value>> = vec![None; columns.len()];
        for cell in r.get("cells").and_then(Value::as_array).into_iter().flatten() {
            if let Some(i) = id_of(cell.get(cell_key)).and_then(|id| at.get(id.as_str()).copied())
                && let Some(slot) = cells.get_mut(i)
            {
                *slot = Some(cell);
            }
        }
        let mut row = Vec::with_capacity(columns.len());
        for (c, cell) in columns.iter().zip(cells) {
            let value = cell.and_then(|x| x.get("value"));
            let display = cell.and_then(|x| x.get("displayValue")).and_then(Value::as_str);
            row.push(cell_value(c.ty, value, display, &c.title)?);
        }
        rows.push(row);
    }
    let total_rows = match v.get("totalRowCount") {
        None | Some(Value::Null) => rows.len() as u64,
        Some(n) => n
            .as_u64()
            .ok_or_else(|| format!("{what}'s totalRowCount is not a whole number"))?,
    };
    Ok(TablePage {
        columns,
        rows,
        total_rows,
    })
}

/// Whether an answer is the API's rate limit (HTTP 429, or `errorCode` 4003).
pub fn throttled(status: u16, body: &[u8]) -> bool {
    status == 429
        || serde_json::from_slice::<Value>(body)
            .ok()
            .and_then(|v| v.get("errorCode").and_then(Value::as_u64))
            == Some(4003)
}

/// The error of an answer other than 200, from its status and the API's JSON error (`errorCode`,
/// `message`); `what` names the request.
pub fn answer_error(what: &str, status: u16, body: &[u8]) -> ConnectError {
    let json: Option<Value> = serde_json::from_slice(body).ok();
    let code = json
        .as_ref()
        .and_then(|j| j.get("errorCode"))
        .and_then(Value::as_u64);
    let message = json
        .as_ref()
        .and_then(|j| j.get("message"))
        .and_then(Value::as_str)
        .map(clip)
        .unwrap_or_default();
    let said = match (code, message.is_empty()) {
        (None, true) => format!("HTTP {status}"),
        (None, false) => format!("HTTP {status}: {message}"),
        (Some(c), true) => format!("HTTP {status}, error {c}"),
        (Some(c), false) => format!("HTTP {status}, error {c}: {message}"),
    };
    if throttled(status, body) {
        return source(format!(
            "{FUNCTION}: {what}: Smartsheet's rate limit was reached ({said}); the API takes 300 \
             requests a minute per token: wait a minute and refresh again"
        ));
    }
    match status {
        401 => ConnectError::new(
            ConnectErrorKind::Credentials,
            format!(
                "{FUNCTION}: Smartsheet refused the access token ({said}); give a new one \
                 (source.credentials {{kind: smartsheet}})"
            ),
        ),
        403 => ConnectError::new(
            ConnectErrorKind::Credentials,
            format!("{FUNCTION}: {what}: the token's account may not read it ({said})"),
        ),
        500..=599 => net(format!("{FUNCTION}: {what}: Smartsheet answered {said}")),
        _ => source(format!("{FUNCTION}: {what}: Smartsheet answered {said}")),
    }
}

/// The client sending the token to the API roots only.
struct Api {
    client: Client,
    us: String,
    eu: String,
    retry: Retry,
}

impl Api {
    fn root(&self, region: Region) -> &str {
        match region {
            Region::Us => &self.us,
            Region::Eu => &self.eu,
        }
    }

    /// GETs `url`; a throttled answer is retried within the settings' bounds.
    fn get(&self, url: String, what: &str) -> Result<Vec<u8>, ConnectError> {
        let r = Request {
            url,
            ..Request::default()
        };
        let max = usize::try_from(self.client.settings().max_response_bytes).unwrap_or(usize::MAX);
        let mut throttle = Throttle::new(self.retry);
        loop {
            let resp = self.client.send(&r, max, false)?;
            if resp.status == 200 {
                return Ok(resp.body.to_vec());
            }
            let limited = throttled(resp.status, &resp.body);
            if limited && throttle.wait(resp.retry_after) {
                continue;
            }
            let mut e = answer_error(what, resp.status, &resp.body);
            let said = throttle.said();
            if limited && !said.is_empty() {
                e.message = format!("{} ({said})", e.message);
            }
            return Err(e);
        }
    }

    /// Every item of a `page`/`pageSize` list at `path` (`sheets`, `reports`).
    fn page_list(&self, region: Region, path: &str, kind: ItemKind) -> Result<Vec<Item>, ConnectError> {
        let what = format!("listing the {path}");
        let mut out: Vec<Item> = Vec::new();
        for page in 1..=MAX_LIST_PAGES {
            let url = format!("{}{path}?page={page}&pageSize={LIST_PAGE}", self.root(region));
            let body = self.get(url, &what)?;
            let (got, pages) =
                parse_page_list(&body, kind).map_err(|e| source(format!("{FUNCTION}: {e}")))?;
            if out.len().saturating_add(got.len()) > MAX_ITEMS {
                return Err(limit(format!("{FUNCTION}: {what}: more than {MAX_ITEMS} items")));
            }
            let empty = got.is_empty();
            out.extend(got);
            if empty || page as u64 >= pages {
                return Ok(out);
            }
        }
        Err(limit(format!(
            "{FUNCTION}: {what} runs over more than {MAX_LIST_PAGES} pages"
        )))
    }

    /// Every item of a `maxItems`/`lastKey` list at `path` (`workspaces`, `…/children`).
    fn key_list(
        &self,
        region: Region,
        path: &str,
        kind: Option<ItemKind>,
        what: &str,
    ) -> Result<Vec<Item>, ConnectError> {
        let mut out: Vec<Item> = Vec::new();
        let mut key: Option<String> = None;
        for _ in 0..MAX_LIST_PAGES {
            let mut url = format!("{}{path}?maxItems={LIST_PAGE}", self.root(region));
            if let Some(k) = &key {
                url.push_str(&format!("&lastKey={}", encode(k)));
            }
            let body = self.get(url, what)?;
            let (got, next) = parse_key_list(&body, kind).map_err(|e| source(format!("{FUNCTION}: {e}")))?;
            if out.len().saturating_add(got.len()) > MAX_ITEMS {
                return Err(limit(format!("{FUNCTION}: {what}: more than {MAX_ITEMS} items")));
            }
            out.extend(got);
            match next {
                Some(n) if key.as_deref() != Some(n.as_str()) => key = Some(n),
                _ => return Ok(out),
            }
        }
        Err(limit(format!(
            "{FUNCTION}: {what} runs over more than {MAX_LIST_PAGES} pages"
        )))
    }

    /// The rows of sheet or report `id` (at most `wanted`, and `max_rows`: more is a limit
    /// error), page by page with one page size.
    fn table(
        &self,
        region: Region,
        item: &Item,
        wanted: Option<u64>,
        max_rows: usize,
    ) -> Result<TablePage, ConnectError> {
        let report = item.kind == ItemKind::Report;
        let (path, what) = if report {
            ("reports", format!("report {}", item.id))
        } else {
            ("sheets", format!("sheet {}", item.id))
        };
        let wanted = wanted.unwrap_or(u64::MAX);
        let size = wanted.clamp(1, ROW_PAGE);
        let mut out = TablePage::default();
        let mut page: u64 = 1;
        loop {
            let url = format!(
                "{}{path}/{}?page={page}&pageSize={size}",
                self.root(region),
                item.id
            );
            let body = self.get(url, &what)?;
            let got = parse_table(&body, report).map_err(|e| source(format!("{FUNCTION}: {e}")))?;
            if page == 1 {
                out.columns = got.columns;
                out.total_rows = got.total_rows;
            } else if got.columns != out.columns {
                return Err(source(format!(
                    "{FUNCTION}: the pages of {what} have different columns"
                )));
            }
            let n = got.rows.len();
            let room = wanted.saturating_sub(out.rows.len() as u64);
            let take = usize::try_from(room).unwrap_or(usize::MAX).min(n);
            if out.rows.len().saturating_add(take) > max_rows {
                return Err(limit(format!(
                    "{FUNCTION}: {what} holds more than {max_rows} rows"
                )));
            }
            out.rows.extend(got.rows.into_iter().take(take));
            let read = out.rows.len() as u64;
            if n == 0 || read >= wanted || (page.saturating_mul(size)) >= out.total_rows {
                return Ok(out);
            }
            if (n as u64) < size {
                return Err(source(format!(
                    "{FUNCTION}: page {page} of {what} gave {n} rows of {size} before its last row \
                     ({} rows in all)",
                    out.total_rows
                )));
            }
            page = page.saturating_add(1);
        }
    }
}

fn limit(m: String) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Limit, m)
}

/// `SmartsheetGlobal.Contents` (`allow_connectors: ["smartsheet"]`).
pub struct SmartsheetConnector {
    api: Arc<Api>,
}

impl SmartsheetConnector {
    /// A connector whose US and EU requests go to `us_root` and `eu_root` ([`api_root`] checks
    /// them; [`US_ROOT`], [`EU_ROOT`] by default) with the token `token` gives; the token is sent
    /// to no other URL.
    pub fn new(
        settings: Settings,
        us_root: &str,
        eu_root: &str,
        token: TokenProvider,
    ) -> Result<Self, String> {
        let us = api_root(us_root)?;
        let eu = api_root(eu_root)?;
        let scopes = [us.clone(), eu.clone()];
        let lookup: crate::auth::Lookup = Arc::new(move |url: &str| {
            scopes
                .iter()
                .any(|s| url.starts_with(s.as_str()))
                .then(|| match token() {
                    Ok(token) => Credential::Bearer { token },
                    Err(reason) => Credential::Unavailable { reason },
                })
        });
        Ok(Self {
            api: Arc::new(Api {
                retry: settings.retry,
                client: Client::with_credentials(settings, Some(lookup)),
                us,
                eu,
            }),
        })
    }

    /// The items of a container: the root (`container` empty), then by ids (a workspace, then
    /// its folders; or [`SHEETS_ID`], [`REPORTS_ID`]).
    pub fn list(&self, region: Region, container: &[String]) -> Result<Vec<Item>, ConnectError> {
        let Some(last) = container.last() else {
            return root(&self.api, region);
        };
        let kind = match container {
            [only] if only == SHEETS_ID || only == REPORTS_ID => ItemKind::Folder,
            [_] => ItemKind::Workspace,
            _ => ItemKind::Folder,
        };
        for id in container {
            let folder = container.len() == 1 && (id == SHEETS_ID || id == REPORTS_ID);
            if !folder && id_of(Some(&Value::String(id.clone()))).is_none() {
                return Err(unsupported(format!(
                    "{FUNCTION}: `{}` is not a Smartsheet id",
                    clip(id)
                )));
            }
        }
        children(
            &self.api,
            region,
            &Item {
                id: last.clone(),
                name: String::new(),
                kind,
            },
        )
    }
}

/// The root: the workspaces, then the `Sheets` and `Reports` folders.
fn root(api: &Api, region: Region) -> Result<Vec<Item>, ConnectError> {
    let mut out = api.key_list(
        region,
        "workspaces",
        Some(ItemKind::Workspace),
        "listing the workspaces",
    )?;
    out.push(Item {
        id: SHEETS_ID.into(),
        name: "Sheets".into(),
        kind: ItemKind::Folder,
    });
    out.push(Item {
        id: REPORTS_ID.into(),
        name: "Reports".into(),
        kind: ItemKind::Folder,
    });
    Ok(out)
}

/// The items of a workspace or folder (or of the root's `Sheets` and `Reports` folders).
fn children(api: &Api, region: Region, of: &Item) -> Result<Vec<Item>, ConnectError> {
    match (of.kind, of.id.as_str()) {
        (ItemKind::Folder, SHEETS_ID) => api.page_list(region, "sheets", ItemKind::Sheet),
        (ItemKind::Folder, REPORTS_ID) => api.page_list(region, "reports", ItemKind::Report),
        (ItemKind::Workspace, id) => api.key_list(
            region,
            &format!("workspaces/{id}/children"),
            None,
            &format!("listing workspace {id}"),
        ),
        (ItemKind::Folder, id) => api.key_list(
            region,
            &format!("folders/{id}/children"),
            None,
            &format!("listing folder {id}"),
        ),
        _ => Err(unsupported(format!(
            "{FUNCTION}: a sheet or report is a table, not a folder"
        ))),
    }
}

impl Connector for SmartsheetConnector {
    fn name(&self) -> &'static str {
        "smartsheet"
    }

    fn handles(&self, function: &str) -> bool {
        function == FUNCTION || function == QUERY_FUNCTION
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        if function == QUERY_FUNCTION {
            return Err(unsupported(format!(
                "{QUERY_FUNCTION} is not supported: Microsoft Learn names it without documenting its \
                 parameters; use {FUNCTION}(region) and pick a sheet or report"
            )));
        }
        let region = call_region(args)?;
        Ok(Box::new(SmartsheetSource {
            api: Arc::clone(&self.api),
            region,
            listings: HashMap::new(),
            tables: HashMap::new(),
        }))
    }
}

/// Names made unique within a listing: a repeated or empty name gets its id.
fn unique_names(items: &[Item]) -> Vec<String> {
    items
        .iter()
        .map(|i| {
            if i.name.is_empty() {
                i.id.clone()
            } else if items.iter().filter(|x| x.name == i.name).count() > 1 {
                format!("{} ({})", i.name, i.id)
            } else {
                i.name.clone()
            }
        })
        .collect()
}

/// One `SmartsheetGlobal.Contents` call: the listings and table columns read so far, by path.
struct SmartsheetSource {
    api: Arc<Api>,
    region: Region,
    listings: HashMap<Vec<String>, Vec<(String, Item)>>,
    tables: HashMap<Vec<String>, Vec<Column>>,
}

impl SmartsheetSource {
    /// The listing of the container at `path` (names from the root), named.
    fn listing(&mut self, path: &[String]) -> Result<&[(String, Item)], ConnectError> {
        if !self.listings.contains_key(path) {
            let items = if path.is_empty() {
                root(&self.api, self.region)?
            } else {
                let of = self.item(path)?;
                if of.kind.leaf() {
                    return Err(unsupported(format!(
                        "{FUNCTION}: `{}` is a {}, a table, not a folder",
                        clip(&of.name),
                        of.kind.name().to_ascii_lowercase()
                    )));
                }
                children(&self.api, self.region, &of)?
            };
            let named = unique_names(&items).into_iter().zip(items).collect();
            self.listings.insert(path.to_vec(), named);
        }
        Ok(self.listings.get(path).map(Vec::as_slice).unwrap_or_default())
    }

    /// The item at `path` (not empty).
    fn item(&mut self, path: &[String]) -> Result<Item, ConnectError> {
        let Some((name, parent)) = path.split_last() else {
            return Err(unsupported(format!(
                "{FUNCTION}: the call itself is a navigation table"
            )));
        };
        self.listing(parent)?
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, i)| i.clone())
            .ok_or_else(|| source(format!("{FUNCTION}: no item `{}` here", clip(name))))
    }

    /// The sheet or report at `path`.
    fn table_item(&mut self, path: &[String]) -> Result<Item, ConnectError> {
        let item = self.item(path)?;
        if !item.kind.leaf() {
            return Err(unsupported(format!(
                "{FUNCTION}: `{}` is a {}, not a sheet or report",
                clip(&item.name),
                item.kind.name().to_ascii_lowercase()
            )));
        }
        Ok(item)
    }
}

fn remote_column(c: &Column) -> RemoteColumn {
    RemoteColumn {
        name: c.title.clone(),
        ty: c.ty,
        comparable: false,
        padded_text: false,
        binary_collation: None,
    }
}

impl Source for SmartsheetSource {
    fn lookup(&mut self, _: &[String], _: &str, _: Option<&str>) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        Ok(self
            .listing(path)?
            .iter()
            .map(|(name, i)| NavEntry {
                name: name.clone(),
                kind: i.kind.name().into(),
                leaf: i.kind.leaf(),
                fields: vec![("Id".into(), i.id.clone())],
            })
            .collect())
    }

    fn fields(&self, _: &[String]) -> &'static [&'static str] {
        &["Id"]
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        if !self.tables.contains_key(path) {
            let item = self.table_item(path)?;
            let page = self.api.table(self.region, &item, Some(0), 0)?;
            self.tables.insert(path.to_vec(), page.columns);
        }
        Ok(self
            .tables
            .get(path)
            .into_iter()
            .flatten()
            .map(remote_column)
            .collect())
    }

    fn folds_filter(&self, _: &Pred) -> bool {
        false
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        if !q.filter.is_empty() || !q.sort.is_empty() || q.group.is_some() || !q.joins.is_empty() {
            return Err(unsupported(format!(
                "{FUNCTION}: a filter, sort, grouping or join runs in the evaluator, not at Smartsheet"
            )));
        }
        let item = self.table_item(&q.table)?;
        let page = self.api.table(self.region, &item, q.limit, max_rows)?;
        let all: Vec<RemoteColumn> = page.columns.iter().map(remote_column).collect();
        let at: Vec<usize> = match &q.columns {
            None => (0..all.len()).collect(),
            Some(names) => names
                .iter()
                .map(|n| {
                    all.iter().position(|c| c.name == *n).ok_or_else(|| {
                        source(format!("{FUNCTION}: {} has no column `{}`", item.name, clip(n)))
                    })
                })
                .collect::<Result<_, _>>()?,
        };
        let columns = at.iter().filter_map(|i| all.get(*i).cloned()).collect();
        let rows = page
            .rows
            .into_iter()
            .map(|r| {
                at.iter()
                    .map(|i| r.get(*i).cloned().unwrap_or(RemoteValue::Null))
                    .collect()
            })
            .collect();
        self.tables.insert(q.table.clone(), page.columns);
        Ok(RemoteRows { columns, rows })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_and_options() {
        assert_eq!(call_region(&[Arg::Text(" eu ".into())]).unwrap(), Region::Eu);
        assert_eq!(
            call_region(&[Arg::Text("US".into()), Arg::Record(vec![])]).unwrap(),
            Region::Us
        );
        assert_eq!(Region::Eu.default_root(), "https://api.smartsheet.eu/2.0/");
        for bad in [
            vec![Arg::Text("AU".into())],
            vec![Arg::Text("Gov".into())],
            vec![Arg::Number(1.0)],
            vec![],
            vec![
                Arg::Text("US".into()),
                Arg::Record(vec![("Timeout".into(), Arg::Null)]),
            ],
        ] {
            assert_eq!(
                call_region(&bad).unwrap_err().kind,
                ConnectErrorKind::Unsupported,
                "{bad:?}"
            );
        }
    }

    #[test]
    fn iso_dates_and_times() {
        assert_eq!(parse_iso("2024-02-29"), Some((2024, 2, 29, 0, None)));
        assert_eq!(
            parse_iso("2024-02-29T13:05:07.25Z"),
            Some((2024, 2, 29, ((13 * 60 + 5) * 60 + 7) * 1000 + 250, Some(0)))
        );
        assert_eq!(
            parse_iso("2024-01-01T08:00:00-05:30"),
            Some((2024, 1, 1, 8 * 3_600_000, Some(-330)))
        );
        for bad in [
            "2023-02-29",
            "2024-13-01",
            "2024-1-01",
            "2024-01-01T25:00:00",
            "2024-01-01T10:00:00+5",
            "2024-01-01X",
            "",
            "2024-01-01T10:00:00.Z",
        ] {
            assert_eq!(parse_iso(bad), None, "{bad}");
        }
    }

    #[test]
    fn answers_map_to_their_error_kinds() {
        let limit = br#"{"errorCode":4003,"message":"Rate limit exceeded.","refId":"x"}"#;
        let e = answer_error("x", 429, limit);
        assert_eq!(e.kind, ConnectErrorKind::DataSource);
        assert!(
            e.message.contains("rate limit") && e.message.contains("4003"),
            "{e:?}"
        );
        assert_eq!(answer_error("x", 401, b"").kind, ConnectErrorKind::Credentials);
        assert_eq!(answer_error("x", 403, b"{}").kind, ConnectErrorKind::Credentials);
        assert_eq!(answer_error("x", 404, b"nope").kind, ConnectErrorKind::DataSource);
        assert_eq!(answer_error("x", 503, b"").kind, ConnectErrorKind::Network);
    }
}
