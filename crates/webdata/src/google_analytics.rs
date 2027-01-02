//! `GoogleAnalytics.Accounts([Implementation = "2.0"])`: Google Analytics 4 accounts, properties
//! and reports through Google's Analytics Admin API and Analytics Data API.
//! Role: load connector
//!
//! Microsoft Learn documents the function (one optional options record) and its connector page
//! the Navigator: the accounts the credential reaches, then their properties, whose dimensions and
//! measures a query picks with `Cube.Transform` (`Cube.AddAndExpandDimensionColumn`,
//! `Cube.AddMeasureColumn`). `Implementation = "2.0"` (the default) reads Google Analytics 4
//! through the Data API; `"1.0"`, Universal Analytics, is refused: Google retired it.
//!
//! - The accounts and their properties come from the Admin API's `accountSummaries` list, page
//!   by page through `nextPageToken` ([`ACCOUNT_PAGE_SIZE`] a page). The navigation table is
//!   keyed by `Id` (the account or property number); `Name` is the display name, made unique.
//! - A property is a cube ([`Source::folds_cube`]): the evaluator folds the cube steps into one
//!   view, which runs as `properties/<id>:runReport` with the view's dimensions and metrics over
//!   [`FIRST_DATE`]..`today`, page by page through `offset` and `limit` until `rowCount`; the
//!   names are checked first against the property's `metadata`. A dimension is text (`date`:
//!   a date; `dateHour`, `dateHourMinute`: a date and time); a metric is typed by the type the
//!   answer's `metricHeaders` give (`TYPE_INTEGER`: a whole number, `TYPE_CURRENCY`: a decimal,
//!   any other a double).
//! - The `date` column is the one the evaluator may filter at the source: a `Table.SelectRows`
//!   comparing it with dates (`=`, `<`, `<=`, `>`, `>=`, `and`, `List.Contains`) narrows the
//!   report's `dateRanges` ([`date_range`]), and the filter is then applied to the report's rows
//!   here, exactly; a relative date test of it (`Date.IsInPreviousNDays`, …) reaches here as the
//!   comparisons with the days it keeps under the evaluation's clock. Any other filter runs in the
//!   evaluator over the rows.
//! - A `429` or `RESOURCE_EXHAUSTED` answer (an exhausted quota) is retried within the
//!   settings' bounds ([`Settings::retry`]), after the wait Google's `RetryInfo` names, else
//!   after a backoff (Google's guidance for these errors); past them it is a catchable
//!   `DataSource.Error` naming the quota and the wait; a refused token is a credentials error.
//!
//! The requests carry the session's Google access token (for the `analytics.readonly` scope,
//! [`SCOPE`]) as a bearer header, sent only to the two API roots. Every read is bounded in
//! pages, rows, bytes and time. See docs/formats/google-analytics.md.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_data::connect::{
    Arg, CmpOp, ConnectError, ConnectErrorKind, Connector, CubeColumn, CubeQuery, Literal, NavEntry, Pred,
    RemoteColumn, RemoteQuery, RemoteRows, RemoteType, RemoteValue, Source,
};
use bicraft_data::retry::{Retry, Throttle};
use serde_json::{Value, json};

use crate::Settings;
use crate::auth::Credential;
use crate::google_sheets::{TokenProvider, api_root};
use crate::http::{Client, Request, clip, encode, net, source, unsupported};

/// The M function this connector runs.
pub const FUNCTION: &str = "GoogleAnalytics.Accounts";
/// The one Google Analytics source of a session (the function names no account).
pub const SOURCE: &str = "GoogleAnalytics";
/// The root of Google's Analytics Admin API.
pub const DEFAULT_ADMIN_ROOT: &str = "https://analyticsadmin.googleapis.com/v1beta/";
/// The root of Google's Analytics Data API.
pub const DEFAULT_DATA_ROOT: &str = "https://analyticsdata.googleapis.com/v1beta/";
/// The OAuth 2.0 scope every request needs (the Admin and Data API references).
pub const SCOPE: &str = "https://www.googleapis.com/auth/analytics.readonly";
/// The first day a report asks for: the earliest date the Data API takes.
pub const FIRST_DATE: &str = "2015-08-14";
/// Accounts asked for per page (the largest `pageSize` `accountSummaries.list` takes).
pub const ACCOUNT_PAGE_SIZE: u32 = 200;
/// Rows asked for per report page (the Data API gives at most 250 000 a request).
pub const REPORT_PAGE_ROWS: u64 = 100_000;
/// Most pages of the account listing.
const MAX_LIST_PAGES: usize = 100;
/// Most pages of one report.
const MAX_REPORT_PAGES: usize = 10_000;
/// Most accounts, and most properties of one account.
const MAX_ITEMS: usize = 10_000;
/// Most dimensions and metrics a property's metadata may list.
const MAX_FIELDS: usize = 20_000;
/// Most dimensions and metrics of one view.
const MAX_VIEW_FIELDS: usize = 64;
/// Longest a report may take, all its pages together.
const MAX_REPORT_TIME: Duration = Duration::from_secs(30 * 60);
/// Longest account or property id taken.
const MAX_ID: usize = 64;
/// Most reasons of one kind told for a report.
const MAX_LACKS: usize = 10;
/// Longest name, field name or category taken.
const MAX_NAME: usize = 1024;

/// An account and its properties (`accountSummaries`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    /// The account number (`accounts/<id>`).
    pub id: String,
    pub display_name: String,
    pub properties: Vec<Property>,
}

/// A property of an account (`propertySummaries`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Property {
    /// The property number (`properties/<id>`).
    pub id: String,
    pub display_name: String,
}

/// A dimension or metric of a property (`metadata`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// The name requests use (`apiName`).
    pub api_name: String,
    /// The name Google's interface shows (`uiName`).
    pub ui_name: String,
    /// Google's grouping of the field (`category`), the Navigator's display folder.
    pub category: String,
    /// A metric's type (`TYPE_INTEGER`, …); empty for a dimension.
    pub kind: String,
}

/// A property's dimensions and metrics.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Metadata {
    pub dimensions: Vec<Field>,
    pub metrics: Vec<Field>,
}

/// A page of a report: its columns (dimensions, then metrics) and rows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReportPage {
    pub columns: Vec<RemoteColumn>,
    pub rows: Vec<Vec<RemoteValue>>,
    /// The rows of the whole report (`rowCount`).
    pub row_count: u64,
    /// What the report gathers, samples or leaves out, as its `metadata` says (`ResponseMetaData`).
    pub lacks: Vec<Lack>,
}

/// What a report says that it does not give as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lack {
    /// Rows gathered under `(other)` (`dataLossFromOtherRow`).
    Other,
    /// Made from some of the events (`samplingMetadatas`): those read, and all.
    Sample(Option<(u64, u64)>),
    /// Small groups may be left out (`subjectToThresholding`).
    Small,
    /// Days that are not wholly served (`dataTruncationReasons`), in Google's words.
    Days(String),
    /// A metric that this account may not read (`schemaRestrictionResponse`).
    Metric(String),
}

impl Lack {
    /// In words for the reader, of the report of `property`.
    fn said(&self, property: &str) -> String {
        match self {
            Self::Other => format!(
                "Google Analytics gathers rows of the report of property {property} under `(other)`: choose fewer \
                 dimensions or fewer days to have them apart"
            ),
            Self::Sample(Some((read, all))) => format!(
                "Google Analytics made the report of property {property} from a sample, {read} of {all} events: ask \
                 for fewer days to have them all"
            ),
            Self::Sample(None) => format!(
                "Google Analytics made the report of property {property} from a sample of its events: ask for fewer \
                 days to have them all"
            ),
            Self::Small => format!(
                "Google Analytics may leave out of the report of property {property} the rows of too few users: \
                 choose fewer dimensions or more days to have them counted"
            ),
            Self::Days(why) => format!(
                "Google Analytics does not give every day of the report of property {property}: {}",
                clip(why)
            ),
            Self::Metric(name) => format!(
                "Google Analytics restricts the metric `{}` of property {property} for this account: its values may \
                 be missing from the report",
                clip(name)
            ),
        }
    }
}

/// A whole number the API writes as a number or as a text (its int64 fields).
fn whole(v: Option<&Value>) -> Option<u64> {
    match v? {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

/// What the report `v` says that it lacks (the Data API's *ResponseMetaData*).
fn lacks(v: &Value) -> Vec<Lack> {
    let Some(m) = v.get("metadata") else {
        return Vec::new();
    };
    let yes = |key: &str| m.get(key).and_then(Value::as_bool) == Some(true);
    let each = |from: Option<&Value>| from.and_then(Value::as_array).cloned().unwrap_or_default();
    let mut out = Vec::new();
    if yes("dataLossFromOtherRow") {
        out.push(Lack::Other);
    }
    // (one for each range of dates: a report here asks for one)
    if let Some(s) = each(m.get("samplingMetadatas")).first() {
        let counts = whole(s.get("samplesReadCount")).zip(whole(s.get("samplingSpaceSize")));
        out.push(Lack::Sample(counts));
    }
    if yes("subjectToThresholding") {
        out.push(Lack::Small);
    }
    for t in each(m.get("dataTruncationReasons")).iter().take(MAX_LACKS) {
        let why = ["dataTruncationMessage", "dataTruncationType"];
        let why = why.iter().find_map(|k| text(t, k).filter(|w| !w.is_empty()));
        out.push(Lack::Days(why.unwrap_or("no reason given").to_string()));
    }
    let restricted = m
        .get("schemaRestrictionResponse")
        .and_then(|r| r.get("activeMetricRestrictions"));
    for r in each(restricted).iter().take(MAX_LACKS) {
        out.extend(text(r, "metricName").map(|n| Lack::Metric(n.to_string())));
    }
    out
}

/// A JSON answer, or why it is not one.
fn json_of(body: &[u8], what: &str) -> Result<Value, String> {
    serde_json::from_slice(body).map_err(|e| format!("{what} is not JSON ({e})"))
}

/// A bounded text field.
fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| s.len() <= MAX_NAME)
}

/// The number of `prefix<digits>`.
fn id_of(name: &str, prefix: &str) -> Option<String> {
    name.strip_prefix(prefix)
        .filter(|id| !id.is_empty() && id.len() <= MAX_ID && id.bytes().all(|b| b.is_ascii_digit()))
        .map(str::to_string)
}

/// A page of `accountSummaries.list`: its accounts and the next page's token.
pub fn parse_accounts(body: &[u8]) -> Result<(Vec<Account>, Option<String>), String> {
    let v = json_of(body, "the account list")?;
    let mut out = Vec::new();
    for a in v
        .get("accountSummaries")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(id) = text(a, "account").and_then(|n| id_of(n, "accounts/")) else {
            return Err("the account list names an account without an `accounts/<number>` id".into());
        };
        let mut properties = Vec::new();
        for p in a
            .get("propertySummaries")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(pid) = text(p, "property").and_then(|n| id_of(n, "properties/")) else {
                return Err("the account list names a property without a `properties/<number>` id".into());
            };
            if properties.len() >= MAX_ITEMS {
                return Err(format!("account {id} lists more than {MAX_ITEMS} properties"));
            }
            properties.push(Property {
                id: pid,
                display_name: text(p, "displayName").unwrap_or("").to_string(),
            });
        }
        if out.len() >= MAX_ITEMS {
            return Err(format!(
                "the account list holds more than {MAX_ITEMS} accounts on a page"
            ));
        }
        out.push(Account {
            id,
            display_name: text(a, "displayName").unwrap_or("").to_string(),
            properties,
        });
    }
    let next = text(&v, "nextPageToken")
        .filter(|t| !t.is_empty())
        .map(str::to_string);
    Ok((out, next))
}

/// A property's `metadata` answer.
pub fn parse_metadata(body: &[u8]) -> Result<Metadata, String> {
    let v = json_of(body, "the property's metadata")?;
    let fields = |key: &str, metric: bool| -> Result<Vec<Field>, String> {
        let mut out = Vec::new();
        for f in v.get(key).and_then(Value::as_array).into_iter().flatten() {
            let Some(api) = text(f, "apiName").filter(|a| !a.is_empty()) else {
                return Err(format!(
                    "the property's metadata lists a {key} entry without an apiName"
                ));
            };
            if out.len() >= MAX_FIELDS {
                return Err(format!(
                    "the property's metadata lists more than {MAX_FIELDS} {key}"
                ));
            }
            out.push(Field {
                api_name: api.to_string(),
                ui_name: text(f, "uiName")
                    .filter(|u| !u.is_empty())
                    .unwrap_or(api)
                    .to_string(),
                category: text(f, "category").unwrap_or("").to_string(),
                kind: if metric {
                    text(f, "type").unwrap_or("").to_string()
                } else {
                    String::new()
                },
            });
        }
        Ok(out)
    };
    Ok(Metadata {
        dimensions: fields("dimensions", false)?,
        metrics: fields("metrics", true)?,
    })
}

/// The type of a dimension's column: `date` a date, `dateHour` and `dateHourMinute` a date and
/// time, any other text (the Data API's values are text).
pub fn dimension_type(api_name: &str) -> RemoteType {
    match api_name {
        "date" => RemoteType::Date,
        "dateHour" | "dateHourMinute" => RemoteType::DateTime,
        _ => RemoteType::Text,
    }
}

/// The type of a metric's column from its Data API type.
pub fn metric_type(kind: &str) -> RemoteType {
    match kind {
        "TYPE_INTEGER" => RemoteType::Int64,
        "TYPE_CURRENCY" => RemoteType::Decimal,
        _ => RemoteType::Double,
    }
}

/// A column; the date dimension's compares as M does (its filters fold, [`date_range`]).
fn column(name: &str, ty: RemoteType) -> RemoteColumn {
    RemoteColumn {
        name: name.to_string(),
        ty,
        comparable: ty == RemoteType::Date,
        padded_text: false,
        binary_collation: None,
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

/// A dimension value: `YYYYMMDD`, `YYYYMMDDHH` and `YYYYMMDDHHMM` for the date dimensions (any
/// other value, `(other)` or `(not set)`, is null), text for the others.
fn dimension_value(ty: RemoteType, value: &str) -> RemoteValue {
    let date = |len: usize| -> Option<(i32, u8, u8)> {
        if value.len() != len {
            return None;
        }
        let (y, m, d) = (digits(value, 0, 4)?, digits(value, 4, 2)?, digits(value, 6, 2)?);
        ((1..=12).contains(&m) && (1..=31).contains(&d))
            .then(|| {
                Some((
                    i32::try_from(y).ok()?,
                    u8::try_from(m).ok()?,
                    u8::try_from(d).ok()?,
                ))
            })
            .flatten()
    };
    match ty {
        RemoteType::Date => date(8).map_or(RemoteValue::Null, |(year, month, day)| RemoteValue::Date {
            year,
            month,
            day,
        }),
        RemoteType::DateTime => {
            let len = value.len();
            let parsed = (|| {
                let (year, month, day) = date(len)?;
                let hour = digits(value, 8, 2).filter(|h| *h < 24)?;
                let minute = match len {
                    10 => 0,
                    12 => digits(value, 10, 2).filter(|m| *m < 60)?,
                    _ => return None,
                };
                Some(RemoteValue::DateTime {
                    year,
                    month,
                    day,
                    millis: (hour * 60 + minute) * 60_000,
                })
            })();
            parsed.unwrap_or(RemoteValue::Null)
        }
        _ => RemoteValue::Text(value.to_string()),
    }
}

/// A metric value of type `ty`.
fn metric_value(ty: RemoteType, name: &str, value: &str) -> Result<RemoteValue, String> {
    let bad = || {
        format!(
            "Google Analytics returned `{}` for the metric {name}",
            clip(value)
        )
    };
    let v = value.trim();
    match ty {
        RemoteType::Int64 => v.parse::<i64>().map(RemoteValue::Int).map_err(|_| bad()),
        RemoteType::Decimal => match v.parse::<f64>() {
            Ok(x) if x.is_finite() && v.len() <= 64 => Ok(RemoteValue::Decimal(v.to_string())),
            _ => Err(bad()),
        },
        _ => match v.parse::<f64>() {
            Ok(x) if x.is_finite() => Ok(RemoteValue::Double(x)),
            _ => Err(bad()),
        },
    }
}

/// A page of `runReport` asked for `dimensions` then `metrics` (API names, in that order): the
/// headers must name them in order.
pub fn parse_report(body: &[u8], dimensions: &[&str], metrics: &[&str]) -> Result<ReportPage, String> {
    let v = json_of(body, "the report")?;
    let names = |key: &str| -> Vec<&Value> {
        v.get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .collect()
    };
    let dim_headers = names("dimensionHeaders");
    let metric_headers = names("metricHeaders");
    let same = |headers: &[&Value], want: &[&str]| {
        headers.len() == want.len()
            && headers
                .iter()
                .zip(want)
                .all(|(h, w)| h.get("name").and_then(Value::as_str) == Some(*w))
    };
    if !same(&dim_headers, dimensions) || !same(&metric_headers, metrics) {
        return Err("the report's headers are not the dimensions and metrics asked for".into());
    }
    let mut columns: Vec<RemoteColumn> = dimensions.iter().map(|d| column(d, dimension_type(d))).collect();
    for (h, m) in metric_headers.iter().zip(metrics) {
        columns.push(column(m, metric_type(text(h, "type").unwrap_or(""))));
    }
    let mut rows = Vec::new();
    for r in v.get("rows").and_then(Value::as_array).into_iter().flatten() {
        let values = |key: &str| -> Vec<&str> {
            r.get(key)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|x| x.get("value").and_then(Value::as_str).unwrap_or(""))
                .collect()
        };
        let (dv, mv) = (values("dimensionValues"), values("metricValues"));
        if dv.len() != dimensions.len() || mv.len() != metrics.len() {
            return Err("a row of the report does not hold one value per dimension and metric".into());
        }
        let mut row = Vec::with_capacity(columns.len());
        for (c, value) in columns.iter().zip(&dv) {
            row.push(dimension_value(c.ty, value));
        }
        for (c, value) in columns.iter().skip(dimensions.len()).zip(&mv) {
            row.push(metric_value(c.ty, &c.name, value)?);
        }
        rows.push(row);
    }
    let row_count = match v.get("rowCount") {
        None | Some(Value::Null) => 0,
        Some(Value::Number(n)) => n.as_u64().ok_or("the report's rowCount is not a whole number")?,
        Some(Value::String(s)) => s
            .parse()
            .map_err(|_| "the report's rowCount is not a whole number")?,
        Some(_) => return Err("the report's rowCount is not a whole number".into()),
    };
    Ok(ReportPage {
        columns,
        rows,
        row_count,
        lacks: lacks(&v),
    })
}

/// The error of an answer other than 200, from its status and Google's JSON error
/// (`error.message`, `error.status`); `what` names the request.
pub fn answer_error(what: &str, status: u16, body: &[u8]) -> ConnectError {
    let json: Option<Value> = serde_json::from_slice(body).ok();
    let error = json.as_ref().and_then(|j| j.get("error"));
    let message = error
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
        .map(clip)
        .unwrap_or_default();
    let code = error
        .and_then(|e| e.get("status"))
        .and_then(Value::as_str)
        .filter(|s| s.len() <= 64 && s.bytes().all(|b| b.is_ascii_uppercase() || b == b'_'))
        .unwrap_or("");
    let said = match (code.is_empty(), message.is_empty()) {
        (true, true) => format!("HTTP {status}"),
        (true, false) => format!("HTTP {status}: {message}"),
        (false, true) => format!("HTTP {status} {code}"),
        (false, false) => format!("HTTP {status} {code}: {message}"),
    };
    if status == 429 || code == "RESOURCE_EXHAUSTED" {
        return source(format!(
            "{FUNCTION}: {what}: the Google Analytics quota is exhausted ({said}); wait until it refills \
             (Google Analytics Data API quotas), or ask for fewer dimensions, metrics or rows"
        ));
    }
    match (status, code) {
        (401, _) | (_, "UNAUTHENTICATED") => ConnectError::new(
            ConnectErrorKind::Credentials,
            format!(
                "{FUNCTION}: Google refused the access token ({said}); give a new one \
                 (source.credentials {{kind: googleanalytics}})"
            ),
        ),
        (403, _) | (_, "PERMISSION_DENIED") => ConnectError::new(
            ConnectErrorKind::Credentials,
            format!(
                "{FUNCTION}: {what}: the Google account may not read it, or the token lacks the \
                 analytics.readonly scope ({said})"
            ),
        ),
        (500..=599, _) => net(format!("{FUNCTION}: {what}: Google answered {said}")),
        _ => source(format!("{FUNCTION}: {what}: Google answered {said}")),
    }
}

/// Whether an answer is an exhausted quota (HTTP 429 or `RESOURCE_EXHAUSTED`), and then the wait
/// its `google.rpc.RetryInfo` detail names (`retryDelay`, seconds as `"1.5s"`), if any.
pub fn quota_wait(status: u16, body: &[u8]) -> Option<Option<Duration>> {
    let json: Option<Value> = serde_json::from_slice(body).ok();
    let error = json.as_ref().and_then(|j| j.get("error"));
    let exhausted = error.and_then(|e| e.get("status")).and_then(Value::as_str) == Some("RESOURCE_EXHAUSTED");
    if status != 429 && !exhausted {
        return None;
    }
    let wait = error
        .and_then(|e| e.get("details"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|d| {
            d.get("@type")
                .and_then(Value::as_str)
                .is_some_and(|t| t.ends_with("google.rpc.RetryInfo"))
        })
        .find_map(|d| d.get("retryDelay").and_then(Value::as_str))
        .and_then(|t| t.strip_suffix('s'))
        .and_then(|t| t.parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s >= 0.0 && *s < 1e9)
        .map(Duration::from_secs_f64);
    Some(wait)
}

/// A day as `(year, month, day)`.
pub type Day = (i32, u8, u8);
/// The first and last days of a range (inclusive; `None`: unbounded).
pub type DayRange = (Option<Day>, Option<Day>);

/// A date literal as `(year, month, day)`.
fn date_of(v: &Literal) -> Option<Day> {
    match v {
        Literal::Date { year, month, day } => Some((*year, *month, *day)),
        _ => None,
    }
}

/// The first and last dates (inclusive, `None`: unbounded) a report must cover for `filter` to
/// find its rows, from the conditions on the view's date columns `dates` that every kept row
/// meets (each one's date compared with `=`, `<`, `<=`, `>`, `>=`, or `List.Contains`, joined by
/// `and`); a strict bound is kept inclusive, the filter applied to the rows afterwards drops it.
pub fn date_range(filter: &[Pred], dates: &[&str]) -> DayRange {
    fn narrow(p: &Pred, dates: &[&str], lo: &mut Option<Day>, hi: &mut Option<Day>) {
        let mut at_least = |d: Day| *lo = Some(lo.map_or(d, |l| l.max(d)));
        let mut at_most = |d: Day| *hi = Some(hi.map_or(d, |h| h.min(d)));
        match p {
            Pred::And(v) => {
                for q in v {
                    narrow(q, dates, lo, hi);
                }
            }
            Pred::Compare { column, op, value } if dates.contains(&column.as_str()) => {
                let Some(d) = date_of(value) else {
                    return;
                };
                match op {
                    CmpOp::Eq => {
                        at_least(d);
                        at_most(d);
                    }
                    CmpOp::Gt | CmpOp::Ge => at_least(d),
                    CmpOp::Lt | CmpOp::Le => at_most(d),
                    CmpOp::Ne => {}
                }
            }
            Pred::In { column, values } if dates.contains(&column.as_str()) => {
                let ds: Option<Vec<Day>> = values.iter().map(date_of).collect();
                if let Some(ds) = ds
                    && let (Some(first), Some(last)) = (ds.iter().min(), ds.iter().max())
                {
                    at_least(*first);
                    at_most(*last);
                }
            }
            _ => {}
        }
    }
    let (mut lo, mut hi) = (None, None);
    for p in filter {
        narrow(p, dates, &mut lo, &mut hi);
    }
    (lo, hi)
}

/// The `dateRanges` entry of a report over `range`, from [`FIRST_DATE`] at the earliest; `None`
/// when no date of the range can hold data.
fn report_dates(range: DayRange) -> Option<(String, String)> {
    let first = (2015, 8, 14);
    let text = |(y, m, d): Day| format!("{y:04}-{m:02}-{d:02}");
    let start = range.0.map_or(first, |l| l.max(first));
    let end = match range.1 {
        None => None,
        Some(h) if h.0 > 9999 => None,
        Some(h) if h < start => return None,
        Some(h) => Some(h),
    };
    Some((text(start), end.map_or_else(|| "today".to_string(), text)))
}

/// The options record of a call: `Implementation` `"2.0"` (or none) only.
pub fn check_options(args: &[Arg]) -> Result<(), ConnectError> {
    let fields = match args {
        [] | [Arg::Null] => return Ok(()),
        [Arg::Record(fields)] => fields,
        [_] => return Err(unsupported(format!("{FUNCTION}: the options must be a record"))),
        _ => {
            return Err(unsupported(format!(
                "{FUNCTION} takes one optional options record ({} arguments given)",
                args.len()
            )));
        }
    };
    for (name, value) in fields {
        match (name.as_str(), value) {
            ("Implementation", Arg::Null) => {}
            ("Implementation", Arg::Text(t)) if t.trim() == "2.0" => {}
            ("Implementation", Arg::Text(t)) if t.trim() == "1.0" => {
                return Err(unsupported(format!(
                    "{FUNCTION}: Implementation \"1.0\" reads Universal Analytics, which Google retired: \
                     its properties no longer process data and its API is shut down; use \
                     Implementation = \"2.0\" (Google Analytics 4)"
                )));
            }
            ("Implementation", other) => {
                return Err(unsupported(format!(
                    "{FUNCTION}: Implementation must be \"2.0\" (Google Analytics 4), not {}",
                    match other {
                        Arg::Text(t) => format!("\"{}\"", clip(t)),
                        _ => "a value of another type".to_string(),
                    }
                )));
            }
            (other, _) => {
                return Err(unsupported(format!(
                    "{FUNCTION}: the option `{}` is not supported (Implementation only)",
                    clip(other)
                )));
            }
        }
    }
    Ok(())
}

/// The two API roots and the client sending the token to them only.
struct Api {
    client: Client,
    admin: String,
    data: String,
    retry: Retry,
}

impl Api {
    fn get(&self, url: String, what: &str) -> Result<Vec<u8>, ConnectError> {
        let r = Request {
            url,
            ..Request::default()
        };
        self.send(&r, what)
    }

    /// Sends `r`; an exhausted quota is retried within the settings' bounds.
    fn send(&self, r: &Request, what: &str) -> Result<Vec<u8>, ConnectError> {
        let max = usize::try_from(self.client.settings().max_response_bytes).unwrap_or(usize::MAX);
        let mut throttle = Throttle::new(self.retry);
        loop {
            let resp = self.client.send(r, max, false)?;
            if resp.status == 200 {
                return Ok(resp.body.to_vec());
            }
            let quota = quota_wait(resp.status, &resp.body);
            if let Some(wait) = quota
                && throttle.wait(wait)
            {
                continue;
            }
            let mut e = answer_error(what, resp.status, &resp.body);
            let said = throttle.said();
            if quota.is_some() && !said.is_empty() {
                e.message = format!("{} ({said})", e.message);
            }
            return Err(e);
        }
    }

    /// Every account and its properties, page by page.
    fn accounts(&self) -> Result<Vec<Account>, ConnectError> {
        let mut out: Vec<Account> = Vec::new();
        let mut token: Option<String> = None;
        for _ in 0..MAX_LIST_PAGES {
            let mut url = format!("{}accountSummaries?pageSize={ACCOUNT_PAGE_SIZE}", self.admin);
            if let Some(t) = &token {
                url.push_str(&format!("&pageToken={}", encode(t)));
            }
            let body = self.get(url, "listing the accounts")?;
            let (page, next) = parse_accounts(&body).map_err(|e| source(format!("{FUNCTION}: {e}")))?;
            if out.len().saturating_add(page.len()) > MAX_ITEMS {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!("{FUNCTION}: the credential reaches more than {MAX_ITEMS} accounts"),
                ));
            }
            out.extend(page);
            match next {
                Some(n) if token.as_deref() != Some(n.as_str()) => token = Some(n),
                _ => return Ok(out),
            }
        }
        Err(ConnectError::new(
            ConnectErrorKind::Limit,
            format!("{FUNCTION}: the account list runs over more than {MAX_LIST_PAGES} pages"),
        ))
    }

    fn metadata(&self, property: &str) -> Result<Metadata, ConnectError> {
        let what = format!("property {property}'s dimensions and metrics");
        let body = self.get(format!("{}properties/{property}/metadata", self.data), &what)?;
        parse_metadata(&body).map_err(|e| source(format!("{FUNCTION}: {e}")))
    }

    /// The report of `dimensions` and `metrics` over `dates` (first and last, as `dateRanges`
    /// takes them), at most `limit` rows (and `max_rows`: more is a limit error).
    fn report(
        &self,
        property: &str,
        (dimensions, metrics): (&[&str], &[&str]),
        dates: &(String, String),
        limit: Option<u64>,
        max_rows: usize,
    ) -> Result<ReportPage, ConnectError> {
        let what = format!("the report of property {property}");
        let started = Instant::now();
        let wanted = limit.unwrap_or(u64::MAX);
        let mut out = ReportPage::default();
        let mut offset: u64 = 0;
        for page in 0..MAX_REPORT_PAGES {
            if page > 0 && started.elapsed() > MAX_REPORT_TIME {
                return Err(net(format!(
                    "{FUNCTION}: {what} took more than {} minutes",
                    MAX_REPORT_TIME.as_secs() / 60
                )));
            }
            let ask = REPORT_PAGE_ROWS.min(wanted.saturating_sub(offset));
            if ask == 0 {
                break;
            }
            let body = json!({
                "dimensions": dimensions.iter().map(|d| json!({"name": d})).collect::<Vec<_>>(),
                "metrics": metrics.iter().map(|m| json!({"name": m})).collect::<Vec<_>>(),
                "dateRanges": [{"startDate": dates.0, "endDate": dates.1}],
                "offset": offset.to_string(),
                "limit": ask.to_string(),
            });
            let r = Request {
                url: format!("{}properties/{property}:runReport", self.data),
                headers: vec![("Content-Type".into(), "application/json".into())],
                body: Some(body.to_string().into_bytes()),
                ..Request::default()
            };
            let answer = self.send(&r, &what)?;
            let got =
                parse_report(&answer, dimensions, metrics).map_err(|e| source(format!("{FUNCTION}: {e}")))?;
            if page == 0 {
                out.columns = got.columns;
                out.row_count = got.row_count;
            } else if got.columns != out.columns {
                return Err(source(format!(
                    "{FUNCTION}: the pages of {what} have different columns"
                )));
            }
            for l in got.lacks {
                if !out.lacks.contains(&l) {
                    out.lacks.push(l);
                }
            }
            let n = got.rows.len();
            if out.rows.len().saturating_add(n) > max_rows {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!("{FUNCTION}: {what} holds more than {max_rows} rows"),
                ));
            }
            out.rows.extend(
                got.rows
                    .into_iter()
                    .take(usize::try_from(ask).unwrap_or(usize::MAX)),
            );
            offset = offset.saturating_add(n as u64);
            if n == 0 || offset >= out.row_count {
                break;
            }
            if page.saturating_add(1) == MAX_REPORT_PAGES {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!("{FUNCTION}: {what} runs over more than {MAX_REPORT_PAGES} pages"),
                ));
            }
        }
        Ok(out)
    }
}

/// `GoogleAnalytics.Accounts` (`allow_connectors: ["googleanalytics"]`).
pub struct GoogleAnalyticsConnector {
    api: Arc<Api>,
}

impl GoogleAnalyticsConnector {
    /// A connector whose requests go to `admin_root` and `data_root` ([`api_root`] checks them)
    /// with the token `token` gives; the token is sent to no other URL.
    pub fn new(
        settings: Settings,
        admin_root: &str,
        data_root: &str,
        token: TokenProvider,
    ) -> Result<Self, String> {
        let admin = api_root(admin_root)?;
        let data = api_root(data_root)?;
        let scopes = [admin.clone(), data.clone()];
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
                admin,
                data,
            }),
        })
    }

    /// Every account the credential reaches, with its properties.
    pub fn accounts(&self) -> Result<Vec<Account>, ConnectError> {
        self.api.accounts()
    }

    /// The dimensions and metrics of property `id`.
    pub fn metadata(&self, id: &str) -> Result<Metadata, ConnectError> {
        if id_of(id, "").is_none() {
            return Err(unsupported(format!(
                "{FUNCTION}: `{}` is not a property number",
                clip(id)
            )));
        }
        self.api.metadata(id)
    }
}

impl Connector for GoogleAnalyticsConnector {
    fn name(&self) -> &'static str {
        "googleanalytics"
    }

    fn handles(&self, function: &str) -> bool {
        function == FUNCTION
    }

    fn open(&self, _: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        check_options(args)?;
        Ok(Box::new(AnalyticsSource {
            api: Arc::clone(&self.api),
            accounts: None,
            metadata: HashMap::new(),
            cut: Vec::new(),
        }))
    }
}

/// Names made unique within a listing: a repeated or empty display name gets its id.
fn unique_names<'a>(items: impl Iterator<Item = (&'a str, &'a str)> + Clone) -> Vec<String> {
    let all: Vec<(&str, &str)> = items.collect();
    all.iter()
        .map(|(id, name)| {
            let repeated = all.iter().filter(|(_, n)| n == name).count() > 1;
            if name.is_empty() {
                (*id).to_string()
            } else if repeated {
                format!("{name} ({id})")
            } else {
                (*name).to_string()
            }
        })
        .collect()
}

/// One `GoogleAnalytics.Accounts` call: its accounts (listed once) and the metadata read.
struct AnalyticsSource {
    api: Arc<Api>,
    accounts: Option<Vec<Account>>,
    metadata: HashMap<String, Metadata>,
    /// What the last report lacks ([`Source::cut`]).
    cut: Vec<String>,
}

impl AnalyticsSource {
    fn accounts(&mut self) -> Result<&[Account], ConnectError> {
        if self.accounts.is_none() {
            self.accounts = Some(self.api.accounts()?);
        }
        Ok(self.accounts.as_deref().unwrap_or_default())
    }

    /// The account a navigation name names, and its index.
    fn account(&mut self, name: &str) -> Result<&Account, ConnectError> {
        let accounts = self.accounts()?;
        let names = unique_names(accounts.iter().map(|a| (a.id.as_str(), a.display_name.as_str())));
        names
            .iter()
            .position(|n| n == name)
            .and_then(|i| accounts.get(i))
            .ok_or_else(|| source(format!("{FUNCTION}: no account `{}`", clip(name))))
    }

    /// The property number of a navigation path (account, property).
    fn property(&mut self, path: &[String]) -> Result<String, ConnectError> {
        let [account, property] = path else {
            return Err(unsupported(format!(
                "{FUNCTION}: a property is two levels down (account, property)"
            )));
        };
        let a = self.account(account)?;
        let names = unique_names(
            a.properties
                .iter()
                .map(|p| (p.id.as_str(), p.display_name.as_str())),
        );
        names
            .iter()
            .position(|n| n == property)
            .and_then(|i| a.properties.get(i))
            .map(|p| p.id.clone())
            .ok_or_else(|| {
                source(format!(
                    "{FUNCTION}: account {} has no property `{}`",
                    a.id,
                    clip(property)
                ))
            })
    }

    fn metadata(&mut self, property: &str) -> Result<&Metadata, ConnectError> {
        if !self.metadata.contains_key(property) {
            let m = self.api.metadata(property)?;
            self.metadata.insert(property.to_string(), m);
        }
        self.metadata
            .get(property)
            .ok_or_else(|| source(format!("{FUNCTION}: property {property} has no metadata")))
    }
}

impl Source for AnalyticsSource {
    fn lookup(&mut self, _: &[String], _: &str, _: Option<&str>) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        let entry = |name: String, id: &str, leaf: bool| NavEntry {
            name,
            kind: if leaf { "Cube" } else { "Folder" }.into(),
            leaf,
            fields: vec![("Id".into(), id.to_string())],
        };
        match path {
            [] => {
                let accounts = self.accounts()?;
                let names = unique_names(accounts.iter().map(|a| (a.id.as_str(), a.display_name.as_str())));
                Ok(accounts
                    .iter()
                    .zip(names)
                    .map(|(a, n)| entry(n, &a.id, false))
                    .collect())
            }
            [account] => {
                let a = self.account(account)?;
                let names = unique_names(
                    a.properties
                        .iter()
                        .map(|p| (p.id.as_str(), p.display_name.as_str())),
                );
                Ok(a.properties
                    .iter()
                    .zip(names)
                    .map(|(p, n)| entry(n, &p.id, true))
                    .collect())
            }
            _ => Err(unsupported(format!(
                "{FUNCTION}: a property is a cube, not a navigation table"
            ))),
        }
    }

    fn fields(&self, _: &[String]) -> &'static [&'static str] {
        &["Id"]
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        let property = self.property(path)?;
        let m = self.metadata(&property)?;
        Ok(m.dimensions
            .iter()
            .map(|d| column(&d.api_name, dimension_type(&d.api_name)))
            .chain(
                m.metrics
                    .iter()
                    .map(|x| column(&x.api_name, metric_type(&x.kind))),
            )
            .collect())
    }

    fn fetch(&mut self, _: &RemoteQuery, _: usize) -> Result<RemoteRows, ConnectError> {
        Err(unsupported(format!(
            "{FUNCTION}: a property is a cube: choose its dimensions and measures with Cube.Transform"
        )))
    }

    fn cut(&mut self) -> Vec<String> {
        self.cut.clone()
    }

    fn folds_cube(&self) -> bool {
        true
    }

    fn fetch_cube(&mut self, q: &CubeQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        self.cut.clear();
        let property = self.property(&q.table)?;
        if q.columns.is_empty() {
            return Ok(RemoteRows::default());
        }
        if q.columns.len() > MAX_VIEW_FIELDS {
            return Err(unsupported(format!(
                "{FUNCTION}: a view of more than {MAX_VIEW_FIELDS} dimensions and measures"
            )));
        }
        let meta = self.metadata(&property)?;
        let mut dimensions: Vec<&str> = Vec::new();
        let mut metrics: Vec<&str> = Vec::new();
        for c in &q.columns {
            match c {
                CubeColumn::Dimension {
                    dimension, attribute, ..
                } => {
                    if attribute != dimension {
                        return Err(source(format!(
                            "{FUNCTION}: a Google Analytics dimension has one attribute, itself: `{}` is not \
                             an attribute of `{}`",
                            clip(attribute),
                            clip(dimension)
                        )));
                    }
                    if !meta.dimensions.iter().any(|d| d.api_name == *dimension) {
                        return Err(source(format!(
                            "{FUNCTION}: property {property} has no dimension `{}` (dimensions are named by \
                             their API names)",
                            clip(dimension)
                        )));
                    }
                    if !dimensions.contains(&dimension.as_str()) {
                        dimensions.push(dimension);
                    }
                }
                CubeColumn::Measure { measure, .. } => {
                    if !meta.metrics.iter().any(|m| m.api_name == *measure) {
                        return Err(source(format!(
                            "{FUNCTION}: property {property} has no measure `{}` (measures are named by their \
                             API names)",
                            clip(measure)
                        )));
                    }
                    if !metrics.contains(&measure.as_str()) {
                        metrics.push(measure);
                    }
                }
            }
        }
        // each column's type by the metadata, for a view read without a request (a limit of 0: the
        // columns only)
        let typed: Vec<RemoteType> = q
            .columns
            .iter()
            .map(|c| match c {
                CubeColumn::Dimension { dimension, .. } => dimension_type(dimension),
                CubeColumn::Measure { measure, .. } => meta
                    .metrics
                    .iter()
                    .find(|m| m.api_name == *measure)
                    .map_or(RemoteType::Any, |m| metric_type(&m.kind)),
            })
            .collect();
        // the report's dates narrowed by the filter on the view's date columns; with a filter, the
        // rows are filtered here and the limit taken after it
        let dates: Vec<&str> = q
            .columns
            .iter()
            .filter(|c| matches!(c, CubeColumn::Dimension { dimension, .. } if dimension == "date"))
            .map(CubeColumn::name)
            .collect();
        let page = match report_dates(date_range(&q.filter, &dates)) {
            Some(range) => {
                let limit = if q.filter.is_empty() { q.limit } else { None };
                self.api
                    .report(&property, (&dimensions, &metrics), &range, limit, max_rows)?
            }
            None => ReportPage::default(),
        };
        self.cut = page.lacks.iter().map(|l| l.said(&property)).collect();
        // the view's columns, in its order, from the report's dimensions then metrics
        let at: Vec<usize> = q
            .columns
            .iter()
            .map(|c| match c {
                CubeColumn::Dimension { dimension, .. } => dimensions.iter().position(|d| d == dimension),
                CubeColumn::Measure { measure, .. } => metrics
                    .iter()
                    .position(|m| m == measure)
                    .map(|i| i.saturating_add(dimensions.len())),
            })
            .collect::<Option<_>>()
            .ok_or_else(|| source(format!("{FUNCTION}: the report lacks a column of the view")))?;
        let columns = q
            .columns
            .iter()
            .zip(at.iter().zip(&typed))
            .map(|(c, (i, ty))| column(c.name(), page.columns.get(*i).map_or(*ty, |x| x.ty)))
            .collect();
        let mut rows: Vec<Vec<RemoteValue>> = Vec::new();
        let names: Vec<&str> = q.columns.iter().map(CubeColumn::name).collect();
        for r in page.rows {
            let row: Vec<RemoteValue> = at
                .iter()
                .map(|i| r.get(*i).cloned().unwrap_or(RemoteValue::Null))
                .collect();
            let cell = |name: &str| {
                names
                    .iter()
                    .position(|n| *n == name)
                    .and_then(|i| row.get(i).cloned())
            };
            let mut keep = true;
            for p in &q.filter {
                keep &= p.holds(&cell).ok_or_else(|| {
                    unsupported(format!(
                        "{FUNCTION}: a filter of the view this connector cannot apply"
                    ))
                })?;
            }
            if keep && q.limit.is_none_or(|l| (rows.len() as u64) < l) {
                rows.push(row);
            }
        }
        Ok(RemoteRows { columns, rows })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_take_implementation_two_only() {
        let rec = |v: Arg| vec![Arg::Record(vec![("Implementation".into(), v)])];
        assert!(check_options(&[]).is_ok());
        assert!(check_options(&[Arg::Null]).is_ok());
        assert!(check_options(&rec(Arg::Text("2.0".into()))).is_ok());
        let ua = check_options(&rec(Arg::Text("1.0".into()))).unwrap_err();
        assert!(ua.message.contains("Universal Analytics"), "{ua:?}");
        for bad in [
            rec(Arg::Text("3.0".into())),
            rec(Arg::Number(2.0)),
            vec![Arg::Record(vec![("Timeout".into(), Arg::Null)])],
            vec![Arg::Text("x".into())],
            vec![Arg::Null, Arg::Null],
        ] {
            assert_eq!(
                check_options(&bad).unwrap_err().kind,
                ConnectErrorKind::Unsupported,
                "{bad:?}"
            );
        }
    }

    #[test]
    fn dates_parse_and_other_values_are_null() {
        assert_eq!(
            dimension_value(RemoteType::Date, "20240229"),
            RemoteValue::Date {
                year: 2024,
                month: 2,
                day: 29
            }
        );
        assert_eq!(
            dimension_value(RemoteType::DateTime, "202402291305"),
            RemoteValue::DateTime {
                year: 2024,
                month: 2,
                day: 29,
                millis: (13 * 60 + 5) * 60_000
            }
        );
        for bad in ["(other)", "2024022", "20241301", "2024+229", ""] {
            assert_eq!(dimension_value(RemoteType::Date, bad), RemoteValue::Null, "{bad}");
        }
        assert_eq!(
            dimension_value(RemoteType::DateTime, "2024022925"),
            RemoteValue::Null
        );
        assert_eq!(
            dimension_value(RemoteType::Text, "(not set)"),
            RemoteValue::Text("(not set)".into())
        );
    }

    #[test]
    fn answers_map_to_their_error_kinds() {
        let quota = br#"{"error":{"code":429,"message":"Exhausted property tokens per hour.","status":"RESOURCE_EXHAUSTED"}}"#;
        let e = answer_error("x", 429, quota);
        assert_eq!(e.kind, ConnectErrorKind::DataSource);
        assert!(e.message.contains("quota"), "{e:?}");
        assert_eq!(answer_error("x", 401, b"").kind, ConnectErrorKind::Credentials);
        assert_eq!(answer_error("x", 403, b"{}").kind, ConnectErrorKind::Credentials);
        assert_eq!(
            answer_error("x", 400, b"not json").kind,
            ConnectErrorKind::DataSource
        );
        assert_eq!(answer_error("x", 503, b"").kind, ConnectErrorKind::Network);
    }

    #[test]
    fn repeated_names_get_their_ids() {
        let names = unique_names([("1", "Shop"), ("2", "Shop"), ("3", ""), ("4", "Blog")].into_iter());
        assert_eq!(names, ["Shop (1)", "Shop (2)", "3", "Blog"]);
    }
}
