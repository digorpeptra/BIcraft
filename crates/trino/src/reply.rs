//! Trino's answers over its client protocol (Trino documentation, *Client protocol*): each page
//! is a JSON document (`QueryResults`) whose `columns` give the result's names and types once
//! known, whose `data` holds rows in that order, whose `nextUri` (when present) is the next page
//! to fetch, and whose `error` reports a failed query. [`Answer`] reads the pages one after the
//! other, as they arrive, handing each row on; nothing beyond one page is held.
//!
//! Every page is bounded ([`MAX_PAGE`] bytes, read by the client), the columns by
//! [`MAX_COLUMNS`], the rows by the caller's cap.
//!
//! Role: parse connector

use bicraft_data::connect::{ConnectError, ConnectErrorKind, RemoteColumn, RemoteRows, RemoteValue};
use serde_json::{Map, Value};

use crate::types;

/// Largest page read (one JSON document).
pub const MAX_PAGE: u64 = 64 << 20;
/// Most columns of an answer.
pub const MAX_COLUMNS: usize = 10_000;

pub(crate) fn protocol(message: impl Into<String>) -> ConnectError {
    bicraft_data::wire::protocol("Starburst", message)
}

/// A limit met on this side, or what the connector does not do: `message` says it whole.
pub(crate) fn stopped(message: impl Into<String>) -> ConnectError {
    bicraft_data::wire::stopped("Starburst", message)
}

/// One page of an answer.
#[derive(Debug, Default)]
pub struct Page {
    /// The next page's address, absent on the last page.
    pub next_uri: Option<String>,
    /// The result's columns (name, Trino type), once the coordinator knows them.
    pub columns: Option<Vec<(String, String)>>,
    /// The rows of this page.
    pub data: Vec<Vec<Value>>,
    /// The query's error: the query failed.
    pub error: Option<ConnectError>,
}

/// The connector error of a `QueryError` object: a catchable `DataSource.Error` naming the
/// error (`Starburst: TABLE_NOT_FOUND: …`).
fn query_error(e: &Map<String, Value>) -> ConnectError {
    let text = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or_default();
    let message: String = text("message").trim().chars().take(400).collect();
    let name: String = text("errorName").chars().take(100).collect();
    let message = if name.is_empty() {
        format!("Starburst: {message}")
    } else {
        format!("Starburst: {name}: {message}")
    };
    ConnectError::new(ConnectErrorKind::DataSource, message)
}

/// The page a JSON document holds.
pub fn page(doc: Value) -> Result<Page, ConnectError> {
    let Value::Object(mut o) = doc else {
        return Err(protocol("a page of the answer is not a JSON object"));
    };
    let mut out = Page::default();
    if let Some(Value::Object(e)) = o.get("error") {
        out.error = Some(query_error(e));
        return Ok(out);
    }
    out.next_uri = match o.remove("nextUri") {
        None | Some(Value::Null) => None,
        Some(Value::String(u)) => Some(u),
        Some(_) => return Err(protocol("`nextUri` is not text")),
    };
    match o.remove("columns") {
        None | Some(Value::Null) => {}
        Some(Value::Array(cols)) => {
            if cols.len() > MAX_COLUMNS {
                return Err(stopped(format!("more than {MAX_COLUMNS} columns")));
            }
            let mut list = Vec::with_capacity(cols.len());
            for c in cols {
                let name = c.get("name").and_then(Value::as_str);
                let ty = c.get("type").and_then(Value::as_str);
                match (name, ty) {
                    (Some(n), Some(t)) => list.push((n.to_string(), t.to_string())),
                    _ => return Err(protocol("a column has no name or type")),
                }
            }
            out.columns = Some(list);
        }
        Some(_) => return Err(protocol("`columns` is not a list")),
    }
    match o.remove("data") {
        None | Some(Value::Null) => {}
        Some(Value::Array(rows)) => {
            for r in rows {
                match r {
                    Value::Array(cells) => out.data.push(cells),
                    _ => return Err(protocol("a row of `data` is not a list")),
                }
            }
        }
        Some(_) => return Err(protocol("`data` is not a list")),
    }
    Ok(out)
}

/// The page held in `bytes`.
pub fn parse(bytes: &[u8]) -> Result<Page, ConnectError> {
    let doc: Value =
        serde_json::from_slice(bytes).map_err(|_| protocol("a page of the answer is not JSON"))?;
    page(doc)
}

/// What receives each row of an answer as it is decoded, with the answer's columns.
pub type RowSink<'a> = dyn FnMut(&[RemoteColumn], Vec<RemoteValue>) -> Result<(), ConnectError> + 'a;

/// The pages of one answer, read in order.
pub struct Answer {
    columns: Option<Vec<RemoteColumn>>,
    kept: usize,
    max_rows: usize,
}

impl Answer {
    /// An answer of at most `max_rows` rows (more is [`ConnectErrorKind::Limit`]).
    pub fn new(max_rows: usize) -> Self {
        Self {
            columns: None,
            kept: 0,
            max_rows,
        }
    }

    /// The answer's columns (none when no page named them).
    pub fn columns(self) -> Vec<RemoteColumn> {
        self.columns.unwrap_or_default()
    }

    /// Reads one page, handing its rows to `row`: the next page's address.
    pub fn page(&mut self, p: Page, row: &mut RowSink<'_>) -> Result<Option<String>, ConnectError> {
        if let Some(e) = p.error {
            return Err(e);
        }
        if let Some(cols) = p.columns {
            let mapped: Vec<RemoteColumn> = cols.iter().map(|(n, t)| types::column(n, t)).collect();
            match &self.columns {
                Some(known) if known.len() != mapped.len() => {
                    return Err(protocol("a page names other columns than the first"));
                }
                Some(_) => {}
                None => self.columns = Some(mapped),
            }
        }
        if p.data.is_empty() {
            return Ok(p.next_uri);
        }
        let Some(columns) = &self.columns else {
            return Err(protocol("rows came before their columns"));
        };
        for cells in p.data {
            if cells.len() != columns.len() {
                return Err(protocol(format!(
                    "row {} has {} values for {} columns",
                    self.kept + 1,
                    cells.len(),
                    columns.len()
                )));
            }
            if self.kept >= self.max_rows {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!("Starburst: the query returned more than {} rows", self.max_rows),
                ));
            }
            self.kept += 1;
            let mut values = Vec::with_capacity(cells.len());
            for (v, c) in cells.iter().zip(columns) {
                values.push(types::value(v, c.ty).map_err(|e| {
                    ConnectError::new(
                        ConnectErrorKind::DataSource,
                        format!("Starburst: column `{}`, row {}: {e}", c.name, self.kept),
                    )
                })?);
            }
            row(columns, values)?;
        }
        Ok(p.next_uri)
    }
}

/// Most pages [`read_answer`] reads.
const MAX_PAGES: usize = 10_000;

/// An answer whose pages are the JSON documents held one after the other in `bytes`, read until
/// one has no `nextUri`, at most `max_rows` rows (the fuzz targets' entry: no network).
pub fn read_answer(bytes: &[u8], max_rows: usize) -> Result<RemoteRows, ConnectError> {
    let mut answer = Answer::new(max_rows);
    let mut rows = Vec::new();
    let mut docs = serde_json::Deserializer::from_slice(bytes).into_iter::<Value>();
    for _ in 0..MAX_PAGES {
        let Some(doc) = docs.next() else {
            return Err(protocol("the answer ends before its last page"));
        };
        let doc = doc.map_err(|_| protocol("a page of the answer is not JSON"))?;
        let next = answer.page(page(doc)?, &mut |_, v| {
            rows.push(v);
            Ok(())
        })?;
        if next.is_none() {
            return Ok(RemoteRows {
                columns: answer.columns(),
                rows,
            });
        }
    }
    Err(stopped(format!("more than {MAX_PAGES} pages")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_and_errors() {
        let ok = br#"{"id":"q1","nextUri":"http://x/v1/statement/q1/1","stats":{"state":"QUEUED"}}
{"id":"q1","nextUri":"http://x/2","columns":[{"name":"id","type":"integer"},{"name":"name","type":"varchar"}],"data":[[1,"a"]]}
{"id":"q1","columns":[{"name":"id","type":"integer"},{"name":"name","type":"varchar"}],"data":[[2,null]]}"#;
        let r = read_answer(ok, 10).unwrap();
        assert_eq!(r.columns.len(), 2);
        assert_eq!(
            r.rows,
            vec![
                vec![RemoteValue::Int(1), RemoteValue::Text("a".into())],
                vec![RemoteValue::Int(2), RemoteValue::Null]
            ]
        );
        assert_eq!(read_answer(ok, 1).unwrap_err().kind, ConnectErrorKind::Limit);
        let failed = br#"{"id":"q","error":{"message":"line 1:15: Table 'a.b.c' does not exist","errorCode":46,"errorName":"TABLE_NOT_FOUND","errorType":"USER_ERROR"}}"#;
        let e = read_answer(failed, 10).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::DataSource);
        assert!(e.message.contains("TABLE_NOT_FOUND"), "{e}");
        for bad in [
            &b""[..],
            b"[]",
            b"{\"nextUri\":1}",
            b"{\"data\":[[1]]}",
            b"{\"columns\":[{\"name\":\"a\"}]}",
            b"{\"columns\":[{\"name\":\"a\",\"type\":\"integer\"}],\"data\":[[1,2]]}",
            b"{\"nextUri\":\"x\"}",
        ] {
            assert!(read_answer(bad, 10).is_err(), "{}", String::from_utf8_lossy(bad));
        }
    }
}
