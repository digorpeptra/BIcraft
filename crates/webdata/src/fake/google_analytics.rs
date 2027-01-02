//! A synthetic Google Analytics 4 API for tests (feature `fake-server`): the Admin API's
//! `accountSummaries` list and the Data API's `metadata` and `runReport`, written from Google's
//! public API references over facts made up here.
//! Role: serve connector (test)
//!
//! The Admin API lists two accounts a page whatever `pageSize` asks (so a listing needs
//! `pageToken`); two accounts share a display name. A report groups the synthetic facts by the
//! dimensions asked for (in order of first appearance), sums the metrics, and gives at most
//! [`PAGE_CAP`] rows a page whatever `limit` asks (so a report needs `offset`), over the facts of
//! its first `dateRanges` entry (`YYYY-MM-DD` or `today`). Property [`QUOTA_PROPERTY`] answers
//! every report with Google's `429 RESOURCE_EXHAUSTED`; [`throttling`] answers the first reports
//! so, with or without a `RetryInfo` wait. [`lacking`] adds fields to every report's `metadata`.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};

use super::{FakeHttp, Handler, Reply, Request, start};

/// The Admin API root of the fake, on its server.
pub const ADMIN_PATH: &str = "/admin/v1beta/";
/// The Data API root of the fake, on its server.
pub const DATA_PATH: &str = "/data/v1beta/";
/// The property whose reports exhaust the quota.
pub const QUOTA_PROPERTY: &str = "2003";
/// Most rows of a report page.
pub const PAGE_CAP: usize = 4;
/// The days of the facts (2024-01-01 onwards).
pub const DAYS: u32 = 6;
/// The countries of the facts.
pub const COUNTRIES: &[&str] = &["France", "Japan", "Brazil"];
/// The device categories of the facts.
pub const DEVICES: &[&str] = &["desktop", "mobile"];

/// An account of the fake: (account id, display name, [(property id, display name)]).
pub type FakeAccount = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
);

/// The accounts, in listing order.
pub const ACCOUNTS: &[FakeAccount] = &[
    (
        "1001",
        "Shop",
        &[("2001", "Shop - GA4"), ("2002", "Shop - staging")],
    ),
    ("1002", "Shop", &[(QUOTA_PROPERTY, "Quota property")]),
    ("1003", "Blog", &[("2004", "Blog")]),
];

/// (api name, ui name, category) of the dimensions.
const DIMENSIONS: &[(&str, &str, &str)] = &[
    ("date", "Date", "Time"),
    ("country", "Country", "Geography"),
    ("deviceCategory", "Device category", "Platform / device"),
];

/// (api name, ui name, category, type) of the metrics.
const METRICS: &[(&str, &str, &str, &str)] = &[
    ("activeUsers", "Active users", "User", "TYPE_INTEGER"),
    ("sessions", "Sessions", "Session", "TYPE_INTEGER"),
    ("engagementRate", "Engagement rate", "Session", "TYPE_FLOAT"),
    (
        "purchaseRevenue",
        "Purchase revenue",
        "E-commerce",
        "TYPE_CURRENCY",
    ),
];

/// One fact: its dimension values and its metrics (active users, sessions, engagement rate in
/// thousandths, revenue in cents).
struct Fact {
    dims: [String; 3],
    metrics: [i64; 4],
}

fn facts() -> Vec<Fact> {
    let mut out = Vec::new();
    for day in 0..DAYS {
        for (c, country) in COUNTRIES.iter().enumerate() {
            for (d, device) in DEVICES.iter().enumerate() {
                let users = i64::from(day + 1) * (c as i64 + 1) + d as i64;
                out.push(Fact {
                    dims: [
                        format!("202401{:02}", day + 1),
                        (*country).into(),
                        (*device).into(),
                    ],
                    metrics: [users, 2 * users + 1, 250 + 10 * d as i64, 1250 * users],
                });
            }
        }
    }
    out
}

/// Google's JSON error.
pub fn error(code: u16, status: &str, message: &str) -> Reply {
    Reply::new(
        code,
        "application/json; charset=UTF-8",
        json!({"error": {"code": code, "message": message, "status": status}}).to_string(),
    )
}

fn known_property(id: &str) -> bool {
    ACCOUNTS.iter().any(|(_, _, ps)| ps.iter().any(|(p, _)| *p == id))
}

fn accounts(r: &Request) -> Reply {
    let start = match r.query("pageToken").as_deref() {
        None | Some("") => 0,
        Some("page-2") => 2,
        Some(_) => return error(400, "INVALID_ARGUMENT", "Invalid page token."),
    };
    let page: Vec<Value> = ACCOUNTS
        .iter()
        .skip(start)
        .take(2)
        .map(|(id, name, props)| {
            json!({
                "name": format!("accountSummaries/{id}"),
                "account": format!("accounts/{id}"),
                "displayName": name,
                "propertySummaries": props.iter().map(|(p, n)| json!({
                    "property": format!("properties/{p}"),
                    "displayName": n,
                    "propertyType": "PROPERTY_TYPE_ORDINARY",
                    "parent": format!("accounts/{id}"),
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    let mut body = json!({"accountSummaries": page});
    if start == 0 {
        body["nextPageToken"] = json!("page-2");
    }
    Reply::json(body.to_string())
}

fn metadata(property: &str) -> Reply {
    let body = json!({
        "name": format!("properties/{property}/metadata"),
        "dimensions": DIMENSIONS.iter().map(|(a, u, c)| json!({"apiName": a, "uiName": u, "category": c})).collect::<Vec<_>>(),
        "metrics": METRICS.iter().map(|(a, u, c, t)| json!({"apiName": a, "uiName": u, "category": c, "type": t})).collect::<Vec<_>>(),
    });
    Reply::json(body.to_string())
}

/// A whole number given as a number or a string (the API's int64 fields).
fn int(v: Option<&Value>) -> Option<usize> {
    match v? {
        Value::Number(n) => n.as_u64().and_then(|n| usize::try_from(n).ok()),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

/// A metric's value as the API writes it.
fn metric_text(i: usize, total: i64, count: i64) -> String {
    match i {
        2 => format!("{}", total as f64 / 1000.0 / count.max(1) as f64),
        3 => format!("{}.{:02}", total / 100, total % 100),
        _ => total.to_string(),
    }
}

fn report(property: &str, body: &[u8]) -> Reply {
    if property == QUOTA_PROPERTY {
        return error(
            429,
            "RESOURCE_EXHAUSTED",
            "Exhausted property tokens per hour for a project per property.",
        );
    }
    let Ok(req) = serde_json::from_slice::<Value>(body) else {
        return error(400, "INVALID_ARGUMENT", "Invalid JSON payload received.");
    };
    if req
        .get("dateRanges")
        .and_then(Value::as_array)
        .is_none_or(Vec::is_empty)
    {
        return error(400, "INVALID_ARGUMENT", "A date range is required.");
    }
    // the first range's dates as `YYYYMMDD`, as the facts hold them
    let day = |key: &str| -> Option<String> {
        let t = req.pointer(&format!("/dateRanges/0/{key}"))?.as_str()?;
        if t == "today" {
            return Some("99999999".into());
        }
        let d: String = t.split('-').collect();
        (t.len() == 10 && d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit())).then_some(d)
    };
    let (Some(first), Some(last)) = (day("startDate"), day("endDate")) else {
        return error(400, "INVALID_ARGUMENT", "Invalid date range.");
    };
    let names = |key: &str| -> Vec<String> {
        req.get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|x| x.get("name").and_then(Value::as_str).map(str::to_string))
            .collect()
    };
    let (dims, metrics) = (names("dimensions"), names("metrics"));
    let mut dim_at = Vec::new();
    for d in &dims {
        match DIMENSIONS.iter().position(|(a, _, _)| a == d) {
            Some(i) => dim_at.push(i),
            None => {
                return error(
                    400,
                    "INVALID_ARGUMENT",
                    &format!("Field {d} is not a valid dimension."),
                );
            }
        }
    }
    let mut metric_at = Vec::new();
    for m in &metrics {
        match METRICS.iter().position(|(a, _, _, _)| a == m) {
            Some(i) => metric_at.push(i),
            None => {
                return error(
                    400,
                    "INVALID_ARGUMENT",
                    &format!("Field {m} is not a valid metric."),
                );
            }
        }
    }
    // groups by the dimensions asked for, in order of first appearance: (key, sums, facts)
    let mut groups: Vec<(Vec<String>, [i64; 4], i64)> = Vec::new();
    for f in facts()
        .into_iter()
        .filter(|f| f.dims[0] >= first && f.dims[0] <= last)
    {
        let key: Vec<String> = dim_at
            .iter()
            .map(|i| f.dims.get(*i).cloned().unwrap_or_default())
            .collect();
        let at = match groups.iter().position(|(k, _, _)| *k == key) {
            Some(i) => i,
            None => {
                groups.push((key, [0; 4], 0));
                groups.len() - 1
            }
        };
        if let Some(g) = groups.get_mut(at) {
            for (s, m) in g.1.iter_mut().zip(f.metrics) {
                *s += m;
            }
            g.2 += 1;
        }
    }
    let offset = int(req.get("offset")).unwrap_or(0);
    let limit = int(req.get("limit")).unwrap_or(10_000).min(PAGE_CAP);
    let rows: Vec<Value> = groups
        .iter()
        .skip(offset)
        .take(limit)
        .map(|(key, sums, n)| {
            json!({
                "dimensionValues": key.iter().map(|v| json!({"value": v})).collect::<Vec<_>>(),
                "metricValues": metric_at.iter().map(|i| json!({"value": metric_text(*i, sums.get(*i).copied().unwrap_or(0), *n)})).collect::<Vec<_>>(),
            })
        })
        .collect();
    let mut out = json!({
        "dimensionHeaders": dims.iter().map(|d| json!({"name": d})).collect::<Vec<_>>(),
        "metricHeaders": metric_at.iter().filter_map(|i| METRICS.get(*i)).map(|(a, _, _, t)| json!({"name": a, "type": t})).collect::<Vec<_>>(),
        "metadata": {"currencyCode": "EUR", "timeZone": "Europe/Paris"},
        "kind": "analyticsData#runReport",
    });
    if !rows.is_empty() {
        out["rows"] = json!(rows);
    }
    if !groups.is_empty() {
        out["rowCount"] = json!(groups.len());
    }
    Reply::json(out.to_string())
}

/// The fake's handler: requests must carry `Authorization: Bearer <token>`.
pub fn handler(token: &str) -> Handler {
    let bearer = format!("Bearer {token}");
    Arc::new(move |r: &Request, _: &str| {
        if r.header("authorization") != Some(bearer.as_str()) {
            return error(
                401,
                "UNAUTHENTICATED",
                "Request had invalid authentication credentials.",
            );
        }
        let path = r.path();
        if let Some(rest) = path.strip_prefix(ADMIN_PATH) {
            return match (r.method.as_str(), rest) {
                ("GET", "accountSummaries") => accounts(r),
                _ => error(404, "NOT_FOUND", "Not found."),
            };
        }
        let Some(rest) = path
            .strip_prefix(DATA_PATH)
            .and_then(|p| p.strip_prefix("properties/"))
        else {
            return error(404, "NOT_FOUND", "Not found.");
        };
        if let Some(id) = rest.strip_suffix("/metadata")
            && r.method == "GET"
        {
            return if known_property(id) {
                metadata(id)
            } else {
                error(
                    403,
                    "PERMISSION_DENIED",
                    "User does not have sufficient permissions for this property.",
                )
            };
        }
        if let Some(id) = rest.strip_suffix(":runReport")
            && r.method == "POST"
        {
            return if known_property(id) {
                report(id, &r.body)
            } else {
                error(
                    403,
                    "PERMISSION_DENIED",
                    "User does not have sufficient permissions for this property.",
                )
            };
        }
        error(404, "NOT_FOUND", "Not found.")
    })
}

/// [`handler`], whose first `times` reports answer `429 RESOURCE_EXHAUSTED`, naming the wait
/// `retry_delay` (`"0.3s"`) in a `google.rpc.RetryInfo` detail when given.
pub fn throttling(token: &str, times: usize, retry_delay: Option<&'static str>) -> Handler {
    let inner = handler(token);
    let count = AtomicUsize::new(0);
    Arc::new(move |r: &Request, base: &str| {
        if r.path().ends_with(":runReport") && count.fetch_add(1, Ordering::SeqCst) < times {
            let mut e = json!({"code": 429, "message": "Exhausted concurrent requests per property.", "status": "RESOURCE_EXHAUSTED"});
            if let Some(d) = retry_delay {
                e["details"] =
                    json!([{"@type": "type.googleapis.com/google.rpc.RetryInfo", "retryDelay": d}]);
            }
            return Reply::new(
                429,
                "application/json; charset=UTF-8",
                json!({"error": e}).to_string(),
            );
        }
        inner(r, base)
    })
}

/// [`handler`], whose reports hold the fields of `said` in their `metadata`.
pub fn lacking(token: &str, said: Value) -> Handler {
    let inner = handler(token);
    Arc::new(move |r: &Request, base: &str| {
        let reply = inner(r, base);
        let report = serde_json::from_slice::<Value>(&reply.body).ok();
        let (Some(mut report), true) = (report, r.path().ends_with(":runReport")) else {
            return reply;
        };
        if let (Some(m), Some(more)) = (report["metadata"].as_object_mut(), said.as_object()) {
            m.extend(more.clone());
        }
        Reply::json(report.to_string())
    })
}

/// A server running [`handler`]; its API roots are `url(ADMIN_PATH)` and `url(DATA_PATH)`.
pub fn start_google_analytics(token: &str) -> std::io::Result<FakeHttp> {
    start(handler(token))
}
