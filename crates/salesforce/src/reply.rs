//! The answers of Salesforce's REST API and Analytics REST API, as Salesforce's public developer
//! documentation describes them: the OAuth userinfo answer (its `urls`, which name the org's
//! instance), the global describe (`sobjects`), an sObject's describe (`fields`), a SOQL query's
//! pages (`records`, `done`, `nextRecordsUrl`), a report's describe and synchronous run
//! (`reportMetadata.detailColumns`, `reportExtendedMetadata.detailColumnInfo`,
//! `factMap["T!T"].rows[].dataCells[]`), and the error list every resource returns with an HTTP
//! error status (`[{"message", "errorCode"}]`).
//!
//! Nothing here touches the network: the client ([`crate::client`]) hands each response's bytes
//! over, already bounded in size, and [`read_answer`] and [`read_report`] replay them for
//! hostile-input tests.
//!
//! Role: parse connector

use bicraft_data::connect::{
    ConnectError, ConnectErrorKind, RemoteColumn, RemoteRows, RemoteType, RemoteValue,
};
use serde_json::Value;

use crate::types;

/// The product name errors start with.
pub const PRODUCT: &str = "Salesforce";
/// Most columns of an object or a report.
pub const MAX_COLUMNS: usize = 5_000;
/// Longest `nextRecordsUrl` followed.
pub const MAX_NEXT_URL: usize = 2048;

pub(crate) fn protocol(message: impl Into<String>) -> ConnectError {
    bicraft_data::wire::protocol(PRODUCT, message)
}

fn clip(s: &str, n: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(n).collect()
}

/// A response's JSON (an object, or the error list).
pub fn json(bytes: &[u8]) -> Result<Value, ConnectError> {
    match serde_json::from_slice::<Value>(bytes) {
        Ok(v @ (Value::Object(_) | Value::Array(_))) => Ok(v),
        _ => Err(protocol("a response is not a JSON object")),
    }
}

/// The error of a response with HTTP status `status`: a refused token (401) a credentials
/// error, a refused request (400, 403, 404: a bad query, a missing object, API access
/// disabled) a catchable `DataSource.Error` with the API's code and message, anything else a
/// network error.
pub fn api_error(status: u16, bytes: &[u8]) -> ConnectError {
    let v: Option<Value> = serde_json::from_slice(bytes).ok();
    // the REST API's `[{"message", "errorCode"}]`, the OAuth endpoints' `{"error", "error_description"}`
    let first = match &v {
        Some(Value::Array(a)) => a.first(),
        v => v.as_ref(),
    };
    let field = |k: &str| {
        first
            .and_then(|e| e.get(k))
            .and_then(Value::as_str)
            .map(|t| clip(t, 400))
            .unwrap_or_default()
    };
    let (code, message) = match (field("errorCode"), field("message")) {
        (c, m) if !c.is_empty() || !m.is_empty() => (c, m),
        _ => (field("error"), field("error_description")),
    };
    let shown = match (code.is_empty(), message.is_empty()) {
        (false, false) => format!("{code}: {message}"),
        (false, true) => code,
        (true, false) => message,
        (true, true) => format!("HTTP {status}"),
    };
    match status {
        401 => ConnectError::new(
            ConnectErrorKind::Credentials,
            format!(
                "{PRODUCT} refused the access token (HTTP 401: {shown}); sign in again (Data source settings, \
                 source.sign_in {{kind: salesforce}})"
            ),
        ),
        400 | 403 | 404 => ConnectError::new(ConnectErrorKind::DataSource, format!("{PRODUCT}: {shown}")),
        _ => protocol(format!("HTTP {status}: {shown}")),
    }
}

/// Whether `host` (lower case, without port) is a loopback address.
pub(crate) fn is_loopback(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

/// The origin (`https://host[:port]`) of `url`, `None` when it is not an absolute http(s) URL.
/// Plain `http` is accepted only when `loopback_ok` and the host is a loopback address.
pub(crate) fn origin(url: &str, loopback_ok: bool) -> Option<String> {
    let lower = url.trim().to_ascii_lowercase();
    let (scheme, rest) = lower.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = match authority.rfind(':') {
        Some(i) if !authority.ends_with(']') => authority.get(..i)?,
        _ => authority,
    };
    let port_ok = match authority.rfind(':') {
        Some(i) if !authority.ends_with(']') => authority
            .get(i + 1..)
            .is_some_and(|p| !p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit())),
        _ => true,
    };
    if host.is_empty()
        || !port_ok
        || authority.contains('@')
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'[' | b']' | b':'))
    {
        return None;
    }
    let ok = match scheme {
        "https" => true,
        "http" => loopback_ok && is_loopback(host),
        _ => false,
    };
    ok.then(|| format!("{scheme}://{authority}"))
}

/// The org's instance (`https://…my.salesforce.com`) named by the userinfo answer's `urls`
/// (`rest`, else `query`, else `sobjects`, each `<instance>/services/data/v{version}/…`).
pub fn instance(userinfo: &Value, loopback_ok: bool) -> Result<String, ConnectError> {
    let urls = userinfo
        .get("urls")
        .ok_or_else(|| protocol("the userinfo answer names no `urls`"))?;
    let url = ["rest", "query", "sobjects"]
        .iter()
        .find_map(|k| urls.get(*k).and_then(Value::as_str))
        .ok_or_else(|| protocol("the userinfo answer names no REST API URL"))?;
    origin(url, loopback_ok).ok_or_else(|| {
        protocol(format!(
            "the instance URL `{}` is not an https URL",
            clip(url, 200)
        ))
    })
}

/// The account the userinfo answer names, for display.
pub fn account(userinfo: &Value) -> Option<String> {
    ["preferred_username", "email"]
        .iter()
        .find_map(|k| userinfo.get(*k).and_then(Value::as_str))
        .filter(|a| !a.is_empty() && a.len() <= 256)
        .map(|a| clip(a, 256))
}

/// The queryable objects of the global describe, in its order.
pub fn sobjects(v: &Value) -> Result<Vec<String>, ConnectError> {
    let list = v
        .get("sobjects")
        .and_then(Value::as_array)
        .ok_or_else(|| protocol("the global describe has no `sobjects` list"))?;
    Ok(list
        .iter()
        .filter(|o| o.get("queryable").and_then(Value::as_bool) != Some(false))
        .filter_map(|o| o.get("name").and_then(Value::as_str))
        .filter(|n| api_name(n))
        .map(str::to_string)
        .collect())
}

/// Whether `n` is an API name (letters, digits and `_`): what a SOQL statement may name.
pub fn api_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 255
        && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && n.bytes().next().is_some_and(|b| b.is_ascii_alphabetic())
}

/// Whether `id` is a record id (15 or 18 letters and digits, as a report's).
pub fn record_id(id: &str) -> bool {
    matches!(id.len(), 15 | 18) && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// A field of an sObject: its API name and Salesforce type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub ty: String,
}

/// The fields of an sObject's describe, in its order (fields whose name is not an API name are
/// skipped).
pub fn fields(describe: &Value) -> Result<Vec<Field>, ConnectError> {
    let list = describe
        .get("fields")
        .and_then(Value::as_array)
        .ok_or_else(|| protocol("the describe has no `fields` list"))?;
    if list.len() > MAX_COLUMNS {
        return Err(ConnectError::new(
            ConnectErrorKind::Limit,
            format!("{PRODUCT}: the object has more than {MAX_COLUMNS} fields"),
        ));
    }
    Ok(list
        .iter()
        .filter_map(|f| {
            let name = f.get("name").and_then(Value::as_str).filter(|n| api_name(n))?;
            let ty = f.get("type").and_then(Value::as_str).unwrap_or("string");
            Some(Field {
                name: name.to_string(),
                ty: clip(ty, 64),
            })
        })
        .collect())
}

/// One page of a SOQL query's answer.
#[derive(Debug)]
pub struct Page {
    pub records: Vec<Value>,
    /// The path of the next page (`/services/data/vXX.X/query/…`), when the answer is not done.
    pub next: Option<String>,
}

/// A query page: its records and the next page's path, checked to stay on the instance.
pub fn page(v: Value) -> Result<Page, ConnectError> {
    let Value::Object(mut o) = v else {
        return Err(protocol("a query answer is not an object"));
    };
    let records = match o.remove("records") {
        Some(Value::Array(a)) => a,
        None | Some(Value::Null) => Vec::new(),
        Some(_) => return Err(protocol("a query answer's `records` is not a list")),
    };
    let done = o.get("done").and_then(Value::as_bool).unwrap_or(true);
    let next = match o.get("nextRecordsUrl") {
        Some(Value::String(u)) if !done => Some(next_url(u)?),
        None | Some(Value::Null) if !done => {
            return Err(protocol("a query answer is not done and names no next page"));
        }
        _ => None,
    };
    Ok(Page { records, next })
}

/// A `nextRecordsUrl`: a path under `/services/data/` on the same instance, nothing else.
fn next_url(u: &str) -> Result<String, ConnectError> {
    let ok = u.len() <= MAX_NEXT_URL
        && u.starts_with("/services/data/")
        && !u.contains("..")
        && !u.contains("//")
        && u.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'-' | b'_'));
    if ok {
        Ok(u.to_string())
    } else {
        Err(protocol(format!(
            "the next page `{}` is not a query path of the instance",
            clip(u, 120)
        )))
    }
}

/// The value of field `name` of a query record (its key as the API writes it, else the same
/// name in another case).
fn record_field<'a>(rec: &'a Value, name: &str) -> Option<&'a Value> {
    let o = rec.as_object()?;
    o.get(name).or_else(|| {
        o.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v)
    })
}

/// A query record as a row of `columns` (a field the record lacks is null).
pub fn record_row(rec: &Value, columns: &[RemoteColumn]) -> Result<Vec<RemoteValue>, ConnectError> {
    if !rec.is_object() {
        return Err(protocol("a query record is not an object"));
    }
    columns
        .iter()
        .map(|c| {
            types::value(record_field(rec, &c.name).unwrap_or(&Value::Null), c.ty)
                .map_err(|e| protocol(format!("field {}: {e}", c.name)))
        })
        .collect()
}

/// A report's columns (its describe's or its run's metadata): the detail columns' keys and
/// their columns, named by their labels (a repeated label by the column's key). Only tabular
/// reports are read.
pub fn report_columns(v: &Value) -> Result<(Vec<String>, Vec<RemoteColumn>), ConnectError> {
    let meta = v
        .get("reportMetadata")
        .ok_or_else(|| protocol("the report answer has no `reportMetadata`"))?;
    let format = meta
        .get("reportFormat")
        .and_then(Value::as_str)
        .unwrap_or("TABULAR");
    if !format.eq_ignore_ascii_case("TABULAR") {
        return Err(ConnectError::new(
            ConnectErrorKind::Unsupported,
            format!(
                "{PRODUCT}: the report is a {} report; bicraft reads tabular reports only (read its object \
                 with Salesforce Objects instead)",
                clip(&format.to_ascii_lowercase(), 40)
            ),
        ));
    }
    let keys: Vec<String> = meta
        .get("detailColumns")
        .and_then(Value::as_array)
        .ok_or_else(|| protocol("the report has no `detailColumns` list"))?
        .iter()
        .map(|k| k.as_str().map(|s| clip(s, 255)))
        .collect::<Option<_>>()
        .ok_or_else(|| protocol("a detail column is not text"))?;
    if keys.len() > MAX_COLUMNS {
        return Err(ConnectError::new(
            ConnectErrorKind::Limit,
            format!("{PRODUCT}: the report has more than {MAX_COLUMNS} columns"),
        ));
    }
    let info = v.pointer("/reportExtendedMetadata/detailColumnInfo");
    let mut columns: Vec<RemoteColumn> = Vec::with_capacity(keys.len());
    for k in &keys {
        let i = info.and_then(|i| i.get(k.as_str()));
        let label = i
            .and_then(|i| i.get("label"))
            .and_then(Value::as_str)
            .map(|l| clip(l, 255))
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| k.clone());
        let ty = i
            .and_then(|i| i.get("dataType"))
            .and_then(Value::as_str)
            .unwrap_or("string");
        let mut name = label;
        if columns.iter().any(|c| c.name == name) {
            name = k.clone();
        }
        let mut n = 2usize;
        let base = name.clone();
        while columns.iter().any(|c| c.name == name) {
            name = format!("{base} ({n})");
            n = n.saturating_add(1);
        }
        columns.push(types::column(&name, ty));
    }
    Ok((keys, columns))
}

/// The detail rows of a tabular report's run (`factMap["T!T"].rows`), at most `max_rows` (more
/// is [`ConnectErrorKind::Limit`]).
pub fn report_rows(
    v: &Value,
    columns: &[RemoteColumn],
    max_rows: usize,
) -> Result<Vec<Vec<RemoteValue>>, ConnectError> {
    let rows = match v.pointer("/factMap/T!T/rows") {
        Some(Value::Array(a)) => a.as_slice(),
        None | Some(Value::Null) => &[],
        Some(_) => return Err(protocol("the report's `rows` is not a list")),
    };
    if rows.len() > max_rows {
        return Err(ConnectError::new(
            ConnectErrorKind::Limit,
            format!("{PRODUCT}: the report has more than {max_rows} rows"),
        ));
    }
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let cells = r
            .get("dataCells")
            .and_then(Value::as_array)
            .ok_or_else(|| protocol("a report row has no `dataCells` list"))?;
        if cells.len() != columns.len() {
            return Err(protocol(format!(
                "a report row has {} cells for {} columns",
                cells.len(),
                columns.len()
            )));
        }
        let row = cells
            .iter()
            .zip(columns)
            .map(|(cell, c)| {
                let raw = cell.get("value").unwrap_or(&Value::Null);
                // a text cell without a text value (a lookup's id) shows its label
                let raw = match (c.ty, raw) {
                    (RemoteType::Text, Value::String(_) | Value::Null) => raw,
                    (RemoteType::Text, _) => cell.get("label").unwrap_or(raw),
                    _ => raw,
                };
                types::value(raw, c.ty).map_err(|e| protocol(format!("column {}: {e}", c.name)))
            })
            .collect::<Result<Vec<_>, _>>()?;
        out.push(row);
    }
    Ok(out)
}

/// Most rows of a report that the API gives, totals apart (Salesforce's *Reports and Dashboards REST API*, limits).
const REPORT_ROWS: usize = 2000;

/// What the run `v` of the report `name` lacks, `got` rows having come: Salesforce says with `allData` false that it
/// left rows out, and a run that does not say it is judged by its number of rows.
pub(crate) fn report_cut(v: &Value, name: &str, got: usize) -> Option<String> {
    let whole = v.get("allData").and_then(Value::as_bool);
    (!whole.unwrap_or(got < REPORT_ROWS)).then(|| {
        format!(
            "Salesforce gave only the first {got} rows of the report `{}`: filter the report in Salesforce, or read \
             its object with Salesforce Objects, to have them all",
            clip(name, 255)
        )
    })
}

/// Replays an object's read (hostile-input tests): `frames[0]` is the sObject's describe, the
/// next frames the query's pages, read while each names a next one; at most `max_rows` rows.
pub fn read_answer(frames: &[&[u8]], max_rows: usize) -> Result<RemoteRows, ConnectError> {
    let describe = json(frames.first().copied().unwrap_or_default())?;
    let columns: Vec<RemoteColumn> = fields(&describe)?
        .iter()
        .map(|f| types::column(&f.name, &f.ty))
        .collect();
    let mut rows = Vec::new();
    for bytes in frames.iter().skip(1) {
        let p = page(json(bytes)?)?;
        for rec in &p.records {
            if rows.len() >= max_rows {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!("{PRODUCT}: more than {max_rows} rows"),
                ));
            }
            rows.push(record_row(rec, &columns)?);
        }
        if p.next.is_none() {
            break;
        }
    }
    Ok(RemoteRows { columns, rows })
}

/// Replays a report's run (hostile-input tests): its columns and detail rows, at most
/// `max_rows`.
pub fn read_report(bytes: &[u8], max_rows: usize) -> Result<RemoteRows, ConnectError> {
    let v = json(bytes)?;
    let (_, columns) = report_columns(&v)?;
    let rows = report_rows(&v, &columns, max_rows)?;
    Ok(RemoteRows { columns, rows })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn errors_origins_and_next_pages_are_checked() {
        let e = api_error(
            401,
            br#"[{"message":"Session expired or invalid","errorCode":"INVALID_SESSION_ID"}]"#,
        );
        assert_eq!(e.kind, ConnectErrorKind::Credentials);
        assert!(e.message.contains("INVALID_SESSION_ID: Session expired"));
        let e = api_error(
            400,
            br#"[{"message":"No such column","errorCode":"INVALID_FIELD"}]"#,
        );
        assert_eq!(e.kind, ConnectErrorKind::DataSource);
        assert_eq!(api_error(503, b"down").kind, ConnectErrorKind::Network);
        assert_eq!(
            origin("https://Acme.my.salesforce.com/services/data/v{version}/", false).as_deref(),
            Some("https://acme.my.salesforce.com")
        );
        assert!(origin("http://evil.example.com/x", true).is_none());
        assert!(origin("http://127.0.0.1:8080/x", false).is_none());
        assert!(origin("http://127.0.0.1:8080/x", true).is_some());
        assert!(origin("https://u@h/", false).is_none());
        assert!(page(json!({"done": false, "records": [], "nextRecordsUrl": "https://evil/x"})).is_err());
        // a path outside the query API of the instance
        assert!(
            page(json!({"done": false, "records": [], "nextRecordsUrl": "/services/apexrest/x"})).is_err()
        );
        assert!(
            page(json!({"done": false, "records": [], "nextRecordsUrl": "/services/data/../x"})).is_err()
        );
        assert!(page(json!({"done": false, "records": []})).is_err());
        let p = page(
            json!({"done": false, "records": [{}], "nextRecordsUrl": "/services/data/v58.0/query/01g-2000"}),
        )
        .unwrap();
        assert_eq!(p.next.as_deref(), Some("/services/data/v58.0/query/01g-2000"));
    }
}
