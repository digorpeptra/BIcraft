//! The BigQuery REST API's answers (Google's BigQuery REST reference, v2): the pages of a
//! query's result as `jobs.query` and `jobs.getQueryResults` return them (`jobComplete`,
//! `jobReference`, `schema`, `rows` of `{"f": [{"v": …}]}`, `pageToken`), the listings of
//! `projects.list`, `datasets.list` and `tables.list` (`nextPageToken`), and the error object
//! every method returns with an HTTP error status (`{"error": {"code", "message", "status",
//! "errors": [{"reason", …}]}}`).
//!
//! Nothing here touches the network: the client ([`crate::client`]) hands each response's bytes
//! over, already bounded in size, and [`read_answer`] replays a series of them for hostile-input
//! tests.
//!
//! Role: parse connector

use bicraft_data::connect::{ConnectError, ConnectErrorKind, RemoteColumn, RemoteRows, RemoteValue};
use serde_json::Value;

use crate::types::{self, Field};

/// Longest page token, job id or location accepted from the API.
pub const MAX_TOKEN: usize = 4096;
/// Most columns of an answer.
pub const MAX_COLUMNS: usize = 10_000;

pub(crate) fn protocol(message: impl Into<String>) -> ConnectError {
    bicraft_data::wire::protocol("BigQuery", message)
}

/// A limit met on this side, or what the connector does not do: `message` says it whole.
pub(crate) fn stopped(message: impl Into<String>) -> ConnectError {
    bicraft_data::wire::stopped("BigQuery", message)
}

/// A response's JSON object.
pub fn json(bytes: &[u8]) -> Result<Value, ConnectError> {
    match serde_json::from_slice::<Value>(bytes) {
        Ok(v @ Value::Object(_)) => Ok(v),
        _ => Err(protocol("a response is not a JSON object")),
    }
}

/// The error of a response with HTTP status `status`: a refused token (401, or 403 for want of
/// permission) a credentials error, a bad query or a missing table (400, 404) a catchable
/// `DataSource.Error` with the API's message, anything else a network error.
pub fn api_error(status: u16, bytes: &[u8]) -> ConnectError {
    let v: Option<Value> = serde_json::from_slice(bytes).ok();
    let e = v.as_ref().and_then(|v| v.get("error"));
    let message: String = e
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .chars()
        .take(400)
        .collect();
    let reason = e
        .and_then(|e| e.pointer("/errors/0/reason"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let shown = if message.is_empty() {
        format!("HTTP {status}")
    } else {
        message.clone()
    };
    match (status, reason) {
        (401, _) | (403, "accessDenied" | "forbidden" | "") => ConnectError::new(
            ConnectErrorKind::Credentials,
            format!(
                "BigQuery refused the access token (HTTP {status}: {shown}); enter a valid token in Get data \
                 › Google BigQuery (source.credentials), else set {}",
                crate::TOKEN_ENV
            ),
        ),
        (400 | 404 | 409, _) | (403, _) => {
            ConnectError::new(ConnectErrorKind::DataSource, format!("BigQuery: {shown}"))
        }
        _ => protocol(format!("HTTP {status}: {shown}")),
    }
}

/// A text the API names (a job id, a location, a page token): bounded, without control
/// characters.
fn token_text(v: Option<&Value>, what: &str) -> Result<Option<String>, ConnectError> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.is_empty() => Ok(None),
        Some(Value::String(s)) if s.len() <= MAX_TOKEN && !s.chars().any(char::is_control) => {
            Ok(Some(s.clone()))
        }
        Some(_) => Err(protocol(format!("the response's {what} is not a short text"))),
    }
}

/// The job a query runs as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub project: String,
    pub id: String,
    pub location: Option<String>,
}

/// One response of `jobs.query` or `jobs.getQueryResults`.
#[derive(Debug, Clone)]
pub struct Page {
    pub complete: bool,
    pub job: Option<Job>,
    pub schema: Option<Vec<Field>>,
    /// Each row's cells (`f`).
    pub rows: Vec<Value>,
    pub page_token: Option<String>,
}

/// A query response.
pub fn page(mut v: Value) -> Result<Page, ConnectError> {
    let complete = match v.get("jobComplete") {
        Some(Value::Bool(b)) => *b,
        // `jobs.getQueryResults` with rows always has it; an answer without it is complete
        None => true,
        Some(_) => return Err(protocol("jobComplete is not a logical")),
    };
    let job = match v.get("jobReference") {
        None | Some(Value::Null) => None,
        Some(r) => {
            let id = token_text(r.get("jobId"), "job id")?.ok_or_else(|| protocol("a job has no id"))?;
            let project = token_text(r.get("projectId"), "project")?.unwrap_or_default();
            let location = token_text(r.get("location"), "location")?;
            Some(Job {
                project,
                id,
                location,
            })
        }
    };
    let schema = match v.get("schema") {
        None | Some(Value::Null) => None,
        Some(s) => {
            let fields = types::fields(s).map_err(protocol)?;
            if fields.len() > MAX_COLUMNS {
                return Err(stopped(format!("more than {MAX_COLUMNS} columns")));
            }
            Some(fields)
        }
    };
    let page_token = token_text(v.get("pageToken"), "page token")?;
    let rows = match v.get_mut("rows").map(Value::take) {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(rows)) => rows,
        Some(_) => return Err(protocol("the rows are not a list")),
    };
    Ok(Page {
        complete,
        job,
        schema,
        rows,
        page_token,
    })
}

/// What receives each row of an answer as it is decoded, with the answer's columns.
pub type RowSink<'a> = dyn FnMut(&[RemoteColumn], Vec<RemoteValue>) -> Result<(), ConnectError> + 'a;

/// The rows of a query read page after page.
#[derive(Debug, Default)]
pub struct Answer {
    fields: Option<Vec<Field>>,
    columns: Vec<RemoteColumn>,
    kept: usize,
}

impl Answer {
    /// The answer's columns (none before the first complete page).
    pub fn columns(self) -> Vec<RemoteColumn> {
        self.columns
    }

    /// Decodes the rows of a complete page and hands them to `row`; more than `max_rows` rows
    /// in all is [`ConnectErrorKind::Limit`].
    pub fn take(&mut self, page: Page, max_rows: usize, row: &mut RowSink<'_>) -> Result<(), ConnectError> {
        if self.fields.is_none() {
            let fields = page
                .schema
                .ok_or_else(|| protocol("the result of a complete query has no schema"))?;
            self.columns = fields.iter().map(types::column).collect();
            self.fields = Some(fields);
        }
        let fields = self.fields.as_deref().unwrap_or_default();
        for r in &page.rows {
            let Some(Value::Array(cells)) = r.get("f") else {
                return Err(protocol("a row has no list of cells"));
            };
            if cells.len() != fields.len() {
                return Err(protocol(format!(
                    "row {} has {} values for {} columns",
                    self.kept.saturating_add(1),
                    cells.len(),
                    fields.len()
                )));
            }
            if self.kept >= max_rows {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!("BigQuery: the query returned more than {max_rows} rows"),
                ));
            }
            self.kept += 1;
            let mut values = Vec::with_capacity(cells.len());
            for ((cell, f), c) in cells.iter().zip(fields).zip(&self.columns) {
                let v = cell.get("v").unwrap_or(&Value::Null);
                values.push(types::value(v, f, c.ty).map_err(|e| {
                    ConnectError::new(
                        ConnectErrorKind::DataSource,
                        format!("BigQuery: column `{}`, row {}: {e}", c.name, self.kept),
                    )
                })?);
            }
            row(&self.columns, values)?;
        }
        Ok(())
    }
}

/// One page of a listing: the items of `key` (`projects`, `datasets`, `tables`) and the next
/// page's token.
pub fn listing(v: &Value, key: &str) -> Result<(Vec<Value>, Option<String>), ConnectError> {
    let items = match v.get(key) {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a.clone(),
        Some(_) => return Err(protocol(format!("the {key} are not a list"))),
    };
    Ok((items, token_text(v.get("nextPageToken"), "page token")?))
}

/// The name in a listed item at `pointer` (`/projectReference/projectId`, …).
pub fn item_name(item: &Value, pointer: &str) -> Option<String> {
    item.pointer(pointer)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 1024 && !s.chars().any(char::is_control))
        .map(str::to_string)
}

/// Reads a query's answer from response bodies, as the client reads it but with no network:
/// `bodies[0]` is the `jobs.query` response, each further body the next `jobs.getQueryResults`
/// response (a poll while the job is not complete, then each page while one is named); at most
/// `max_rows` rows. For hostile-input tests (the `bigquery_answers` fuzz target and the crate's
/// smoke test).
pub fn read_answer(bodies: &[&[u8]], max_rows: usize) -> Result<RemoteRows, ConnectError> {
    let mut answer = Answer::default();
    let mut rows = Vec::new();
    let mut sink = |_: &[RemoteColumn], r: Vec<RemoteValue>| {
        rows.push(r);
        Ok(())
    };
    let mut next = bodies.iter();
    let mut body = || {
        next.next()
            .copied()
            .ok_or_else(|| protocol("the answer ends early"))
    };
    let mut p = page(json(body()?)?)?;
    loop {
        if p.complete {
            let token = p.page_token.take();
            answer.take(p, max_rows, &mut sink)?;
            if token.is_none() {
                break;
            }
        }
        p = page(json(body()?)?)?;
    }
    Ok(RemoteRows {
        columns: answer.columns(),
        rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pages_errors_and_listings() {
        let first = json!({
            "jobComplete": false,
            "jobReference": {"projectId": "p", "jobId": "job_1", "location": "EU"}
        });
        let second = json!({
            "jobComplete": true,
            "schema": {"fields": [{"name": "id", "type": "INTEGER"}, {"name": "s", "type": "STRING"}]},
            "rows": [{"f": [{"v": "1"}, {"v": "a"}]}],
            "pageToken": "t2"
        });
        let third = json!({"jobComplete": true, "rows": [{"f": [{"v": "2"}, {"v": null}]}]});
        let b: Vec<Vec<u8>> = [first, second, third]
            .iter()
            .map(|v| v.to_string().into_bytes())
            .collect();
        let bodies: Vec<&[u8]> = b.iter().map(Vec::as_slice).collect();
        let r = read_answer(&bodies, 10).unwrap();
        assert_eq!(r.columns.len(), 2);
        assert_eq!(
            r.rows,
            vec![
                vec![RemoteValue::Int(1), RemoteValue::Text("a".into())],
                vec![RemoteValue::Int(2), RemoteValue::Null]
            ]
        );
        assert_eq!(read_answer(&bodies, 1).unwrap_err().kind, ConnectErrorKind::Limit);
        assert!(read_answer(&bodies[..2], 10).is_err());
        for bad in [
            json!({"jobComplete": true}),
            json!({"jobComplete": true, "schema": {"fields": [{"name": "a", "type": "INT64"}]}, "rows": [{"f": []}]}),
            json!({"jobComplete": "yes"}),
            json!({"jobComplete": true, "schema": {"fields": []}, "rows": {}}),
            json!({"jobReference": {"jobId": "a\nb"}}),
        ] {
            let b = bad.to_string();
            assert!(read_answer(&[b.as_bytes()], 10).is_err(), "{bad}");
        }
        let denied = json!({"error": {"code": 403, "message": "Access Denied: Project p", "errors": [{"reason": "accessDenied"}]}});
        let e = api_error(403, denied.to_string().as_bytes());
        assert_eq!(e.kind, ConnectErrorKind::Credentials);
        assert!(e.message.contains("Access Denied"), "{e}");
        let missing = json!({"error": {"code": 404, "message": "Not found: Table p:d.t", "errors": [{"reason": "notFound"}]}});
        assert_eq!(
            api_error(404, missing.to_string().as_bytes()).kind,
            ConnectErrorKind::DataSource
        );
        assert_eq!(api_error(503, b"<html>").kind, ConnectErrorKind::Network);
        assert_eq!(api_error(401, b"").kind, ConnectErrorKind::Credentials);
        let (items, next) = listing(
            &json!({"projects": [{"projectReference": {"projectId": "a"}}], "nextPageToken": "n"}),
            "projects",
        )
        .unwrap();
        assert_eq!(
            item_name(&items[0], "/projectReference/projectId").as_deref(),
            Some("a")
        );
        assert_eq!(next.as_deref(), Some("n"));
    }
}
