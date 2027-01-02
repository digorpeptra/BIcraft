//! The Kusto REST API's answers (Microsoft Learn, *Query V2 HTTP response* and *Query/management
//! HTTP response*): a query's v2 answer, a JSON array of frames (`DataSetHeader`, one
//! `DataTable` per table, or `TableHeader`, `TableFragment`, `TableProgress` and
//! `TableCompletion` when progressive, then `DataSetCompletion`), read frame by frame and row by
//! row as it arrives, so a large answer is never held whole; a management command's v1 answer
//! (`Tables` of `Columns` and `Rows`), small and read whole; and the errors (an `error` object
//! with an HTTP error status, `OneApiErrors` in `DataSetCompletion` when `HasErrors`, or an error
//! object among the rows when a query fails after its first rows).
//!
//! Only the first `PrimaryResult` table is the answer; every other table (query properties,
//! completion information, later results of a multi-statement query) is skipped. The rows are
//! bounded by the caller's cap, the columns by [`MAX_COLUMNS`], the frames by [`MAX_FRAMES`];
//! the whole body by the client's byte cap and deadline. An answer that ends before its
//! `DataSetCompletion` frame is an error, never a short result.
//!
//! Role: parse connector

use std::io::Read;

use bicraft_data::connect::{ConnectError, ConnectErrorKind, RemoteColumn, RemoteRows, RemoteValue};
use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, de::value::MapAccessDeserializer};
use serde_json::Value;

use crate::types;

/// Most columns of an answer.
pub const MAX_COLUMNS: usize = 10_000;
/// Most frames of a v2 answer.
pub const MAX_FRAMES: usize = 1_000_000;

/// The product name every message starts with.
pub const PRODUCT: &str = "Azure Data Explorer";

fn protocol(message: impl Into<String>) -> ConnectError {
    bicraft_data::wire::protocol(PRODUCT, message)
}

/// A limit met on this side, or what the connector does not do: `message` says it whole.
fn stopped(message: impl Into<String>) -> ConnectError {
    bicraft_data::wire::stopped(PRODUCT, message)
}

/// The `code` and message of an error object (`{"error": {…}}` or the inner object), the
/// message `@message` when there is one (the reason), else `message`.
fn error_parts(v: &Value) -> Option<(String, String)> {
    let e = v.get("error").unwrap_or(v);
    let code = e.get("code").and_then(Value::as_str);
    let message = e
        .get("@message")
        .and_then(Value::as_str)
        .or_else(|| e.get("message").and_then(Value::as_str));
    match (code, message) {
        (None, None) => None,
        (c, m) => Some((c.unwrap_or("").to_string(), m.unwrap_or("").to_string())),
    }
}

/// An error object of the service as a connector error: a refused token a credentials error,
/// a result past the service's truncation limits a data source error that says so, any other a
/// catchable `DataSource.Error` naming its code.
pub fn error_of(v: &Value, status: Option<u16>) -> ConnectError {
    let (code, message) = error_parts(v).unwrap_or_default();
    let message: String = message.trim().chars().take(400).collect();
    let refused = matches!(status, Some(401 | 403))
        || code.eq_ignore_ascii_case("Unauthorized")
        || code.eq_ignore_ascii_case("Forbidden");
    if refused {
        return ConnectError::new(
            ConnectErrorKind::Credentials,
            format!(
                "{PRODUCT} refused the access token ({code}: {message}); sign in again \
                 (source.sign_in {{kind: kusto}}) or enter a new token (source.credentials), \
                 else set BICRAFT_KUSTO_TOKEN"
            ),
        );
    }
    let mut text = if code.is_empty() {
        format!("{PRODUCT}: {message}")
    } else {
        format!("{PRODUCT}: {code}: {message}")
    };
    if v.to_string().contains("E_QUERY_RESULT_SET_TOO_LARGE") {
        text.push_str(
            " (the result passed the service's truncation limits, 500,000 rows or 64 MB by \
             default: the MaxRows, MaxSize or NoTruncate option raises them)",
        );
    }
    ConnectError::new(ConnectErrorKind::DataSource, text)
}

/// The body of an HTTP error status as a connector error.
pub fn server_error(body: &str, status: u16) -> ConnectError {
    match serde_json::from_str::<Value>(body) {
        Ok(v) if error_parts(&v).is_some() => error_of(&v, Some(status)),
        _ if matches!(status, 401 | 403) => error_of(&Value::Null, Some(status)),
        _ => protocol(format!(
            "HTTP {status}: {}",
            body.trim().chars().take(300).collect::<String>()
        )),
    }
}

/// A JSON or read error of the body: the deadline, the byte cap, the connection or the syntax.
fn json_error(e: &serde_json::Error) -> ConnectError {
    let text = e.to_string();
    let lower = text.to_ascii_lowercase();
    if e.is_io() && (lower.contains("timeout") || lower.contains("timed out")) {
        stopped("the query did not finish within its command timeout")
    } else if e.is_io() && lower.contains("limit") {
        ConnectError::new(
            ConnectErrorKind::Limit,
            format!("{PRODUCT}: the answer is larger than the connector reads"),
        )
    } else if e.is_io() {
        protocol(format!("reading the answer failed: {text}"))
    } else if e.is_eof() {
        protocol("the answer ended before its last frame")
    } else {
        protocol(format!("the answer is not the REST API's JSON ({text})"))
    }
}

/// What receives each row of an answer as it is decoded, with the answer's columns.
pub type RowSink<'a> = dyn FnMut(&[RemoteColumn], Vec<RemoteValue>) -> Result<(), ConnectError> + 'a;

/// A column of an answer's `Columns`.
#[derive(Deserialize)]
struct ColumnDef {
    #[serde(rename = "ColumnName")]
    name: String,
    #[serde(rename = "ColumnType", default)]
    kql_type: String,
    #[serde(rename = "DataType", default)]
    data_type: String,
}

fn columns_of(defs: Vec<ColumnDef>) -> Result<Vec<RemoteColumn>, ConnectError> {
    if defs.len() > MAX_COLUMNS {
        return Err(stopped(format!("more than {MAX_COLUMNS} columns")));
    }
    Ok(defs
        .iter()
        .map(|d| types::column(&d.name, &d.kql_type, &d.data_type))
        .collect())
}

/// The rows of an answer, as they are read.
struct State<'r, 'a> {
    max_rows: usize,
    sink: &'r mut RowSink<'a>,
    /// The primary result's columns, once known.
    columns: Option<Vec<RemoteColumn>>,
    /// The id of the progressive primary table, between its header and completion.
    primary_id: Option<i64>,
    /// The primary result was read (later `PrimaryResult` tables are skipped).
    primary_done: bool,
    kept: usize,
    header: bool,
    completed: bool,
    frames: usize,
    /// Why the read stopped (the serde error only carries it out).
    stop: Option<ConnectError>,
}

impl State<'_, '_> {
    fn fail<E: de::Error>(&mut self, e: ConnectError) -> E {
        self.stop = Some(e);
        E::custom("stopped")
    }

    /// One row of the primary result: its cells, or the error object the service writes there.
    fn row(&mut self, row: Value) -> Result<(), ConnectError> {
        let cells = match row {
            Value::Array(a) => a,
            other => return Err(error_of(&first_error(&other), None)),
        };
        let State {
            columns,
            sink,
            kept,
            max_rows,
            ..
        } = self;
        let columns = columns
            .as_deref()
            .ok_or_else(|| protocol("rows came before their columns"))?;
        if cells.len() != columns.len() {
            return Err(protocol(format!(
                "row {} has {} values for {} columns",
                *kept + 1,
                cells.len(),
                columns.len()
            )));
        }
        if *kept >= *max_rows {
            return Err(ConnectError::new(
                ConnectErrorKind::Limit,
                format!("{PRODUCT}: the query returned more than {max_rows} rows"),
            ));
        }
        *kept += 1;
        let mut values = Vec::with_capacity(cells.len());
        for (v, c) in cells.iter().zip(columns.iter()) {
            values.push(types::value(v, c.ty).map_err(|e| {
                ConnectError::new(
                    ConnectErrorKind::DataSource,
                    format!("{PRODUCT}: column `{}`, row {}: {e}", c.name, *kept),
                )
            })?);
        }
        sink(columns, values)
    }
}

/// The first error of `OneApiErrors` (an array of `{"error": {…}}`), or the value itself.
fn first_error(v: &Value) -> Value {
    let list = v.get("OneApiErrors").unwrap_or(v);
    match list {
        Value::Array(a) => a.first().cloned().unwrap_or(Value::Null),
        other => other.clone(),
    }
}

/// The rows of the primary result, handed to the state one by one.
struct RowsSeed<'s, 'r, 'a>(&'s mut State<'r, 'a>);

impl<'de> DeserializeSeed<'de> for RowsSeed<'_, '_, '_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_seq(self)
    }
}

impl<'de> Visitor<'de> for RowsSeed<'_, '_, '_> {
    type Value = ();

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("an array of rows")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        while let Some(row) = seq.next_element::<Value>()? {
            if let Err(e) = self.0.row(row) {
                return Err(self.0.fail(e));
            }
        }
        Ok(())
    }
}

/// Where the `Rows` of a frame go.
enum Target {
    Stream,
    Buffer,
    Skip,
}

/// One frame.
struct FrameSeed<'s, 'r, 'a>(&'s mut State<'r, 'a>);

impl<'de> DeserializeSeed<'de> for FrameSeed<'_, '_, '_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for FrameSeed<'_, '_, '_> {
    type Value = ();

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a frame object")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<(), M::Error> {
        let st = self.0;
        let mut frame: Option<String> = None;
        let mut kind: Option<String> = None;
        let mut id: Option<i64> = None;
        let mut columns: Option<Vec<RemoteColumn>> = None;
        let mut pending: Vec<Value> = Vec::new();
        let mut streamed = false;
        let mut has_errors = false;
        let mut cancelled = false;
        let mut errors: Option<Value> = None;
        let mut version: Option<String> = None;
        let mut fragment: Option<String> = None;
        while let Some(key) = map.next_key::<String>()? {
            match key.as_str() {
                "FrameType" => frame = Some(map.next_value()?),
                "TableKind" => kind = Some(map.next_value()?),
                "TableId" => id = Some(map.next_value()?),
                "Version" => version = Some(map.next_value()?),
                "TableFragmentType" => fragment = Some(map.next_value()?),
                "HasErrors" => has_errors = map.next_value()?,
                "Cancelled" => cancelled = map.next_value()?,
                "OneApiErrors" => errors = Some(map.next_value()?),
                "Columns" => match columns_of(map.next_value::<Vec<ColumnDef>>()?) {
                    Ok(c) => columns = Some(c),
                    Err(e) => return Err(st.fail(e)),
                },
                "Rows" => {
                    let target = match frame.as_deref() {
                        Some("DataTable") => match (kind.as_deref(), &columns) {
                            (Some("PrimaryResult"), Some(_)) if !st.primary_done => Target::Stream,
                            (Some("PrimaryResult"), None) if !st.primary_done => Target::Buffer,
                            (None, _) => Target::Buffer,
                            _ => Target::Skip,
                        },
                        Some("TableFragment") => match id {
                            _ if fragment.as_deref() == Some("DataReplace") => Target::Buffer,
                            Some(i) if Some(i) == st.primary_id => Target::Stream,
                            Some(_) => Target::Skip,
                            None => Target::Buffer,
                        },
                        None => Target::Buffer,
                        Some(_) => Target::Skip,
                    };
                    match target {
                        Target::Stream => {
                            if frame.as_deref() == Some("DataTable") {
                                st.columns = columns.clone();
                            }
                            map.next_value_seed(RowsSeed(&mut *st))?;
                            streamed = true;
                        }
                        Target::Buffer => pending = map.next_value()?,
                        Target::Skip => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        st.frames = st.frames.saturating_add(1);
        if st.frames > MAX_FRAMES {
            return Err(st.fail(stopped(format!("more than {MAX_FRAMES} frames"))));
        }
        let r = finish_frame(
            st,
            Frame {
                frame: frame.as_deref().unwrap_or(""),
                kind: kind.as_deref(),
                id,
                columns,
                pending,
                streamed,
                has_errors,
                cancelled,
                errors,
                version: version.as_deref(),
                fragment: fragment.as_deref(),
            },
        );
        r.map_err(|e| st.fail(e))
    }
}

/// What one frame held.
struct Frame<'f> {
    frame: &'f str,
    kind: Option<&'f str>,
    id: Option<i64>,
    columns: Option<Vec<RemoteColumn>>,
    pending: Vec<Value>,
    streamed: bool,
    has_errors: bool,
    cancelled: bool,
    errors: Option<Value>,
    version: Option<&'f str>,
    fragment: Option<&'f str>,
}

fn finish_frame(st: &mut State<'_, '_>, f: Frame<'_>) -> Result<(), ConnectError> {
    if f.frame == "DataSetHeader" {
        if st.header {
            return Err(protocol("the answer has two DataSetHeader frames"));
        }
        if !f.version.is_some_and(|v| v.starts_with("v2")) {
            return Err(protocol("the answer is not a v2 data set"));
        }
        st.header = true;
        return Ok(());
    }
    if !st.header {
        return Err(protocol("the answer does not start with a DataSetHeader frame"));
    }
    if st.completed {
        return Err(protocol("a frame follows the DataSetCompletion frame"));
    }
    let primary = f.kind == Some("PrimaryResult");
    match f.frame {
        "DataTable" if primary && !st.primary_done => {
            if !f.streamed {
                st.columns = Some(
                    f.columns
                        .ok_or_else(|| protocol("the primary result has no columns"))?,
                );
                for r in f.pending {
                    st.row(r)?;
                }
            }
            st.primary_done = true;
        }
        "TableHeader" if primary && !st.primary_done && st.primary_id.is_none() => {
            st.primary_id = Some(f.id.ok_or_else(|| protocol("a table header has no TableId"))?);
            st.columns = Some(
                f.columns
                    .ok_or_else(|| protocol("the primary result has no columns"))?,
            );
        }
        "TableFragment" if f.id.is_some() && f.id == st.primary_id => {
            if f.fragment == Some("DataReplace") {
                return Err(stopped(
                    "a progressive answer replaced its rows (DataReplace), which the connector does not read",
                ));
            }
            if !f.streamed {
                for r in f.pending {
                    st.row(r)?;
                }
            }
        }
        "TableCompletion" if f.id.is_some() && f.id == st.primary_id => {
            if let Some(e) = f.errors.as_ref().filter(|e| !first_error(e).is_null()) {
                return Err(error_of(&first_error(e), None));
            }
            st.primary_id = None;
            st.primary_done = true;
        }
        "DataSetCompletion" => {
            if f.has_errors || f.cancelled {
                let e = f.errors.as_ref().map(first_error).unwrap_or(Value::Null);
                if e.is_null() {
                    return Err(ConnectError::new(
                        ConnectErrorKind::DataSource,
                        format!(
                            "{PRODUCT}: the query {}",
                            if f.cancelled { "was cancelled" } else { "failed" }
                        ),
                    ));
                }
                return Err(error_of(&e, None));
            }
            st.completed = true;
        }
        _ => {}
    }
    Ok(())
}

/// The whole answer: its frames.
struct FramesSeed<'s, 'r, 'a>(&'s mut State<'r, 'a>);

impl<'de> DeserializeSeed<'de> for FramesSeed<'_, '_, '_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for FramesSeed<'_, '_, '_> {
    type Value = ();

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("an array of frames")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        let st = self.0;
        while seq.next_element_seed(FrameSeed(&mut *st))?.is_some() {}
        Ok(())
    }

    /// An error object in place of the frames.
    fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<(), M::Error> {
        let v = Value::deserialize(MapAccessDeserializer::new(map))?;
        Err(self.0.fail(error_of(&v, None)))
    }
}

/// Reads a v2 answer from `r`, handing each row of its primary result to `row` as it is
/// decoded: the result's columns. More than `max_rows` rows is [`ConnectErrorKind::Limit`].
pub fn read(
    r: &mut dyn Read,
    max_rows: usize,
    row: &mut RowSink<'_>,
) -> Result<Vec<RemoteColumn>, ConnectError> {
    let mut st = State {
        max_rows,
        sink: row,
        columns: None,
        primary_id: None,
        primary_done: false,
        kept: 0,
        header: false,
        completed: false,
        frames: 0,
        stop: None,
    };
    let mut de = serde_json::Deserializer::from_reader(r);
    let res = FramesSeed(&mut st).deserialize(&mut de);
    if let Some(e) = st.stop.take() {
        return Err(e);
    }
    res.map_err(|e| json_error(&e))?;
    if !st.completed {
        return Err(protocol("the answer ended before its DataSetCompletion frame"));
    }
    st.columns
        .ok_or_else(|| protocol("the answer has no primary result"))
}

/// A whole v2 answer held in `bytes`, at most `max_rows` rows (the fuzz target's entry).
pub fn read_answer(bytes: &[u8], max_rows: usize) -> Result<RemoteRows, ConnectError> {
    let mut rows = Vec::new();
    let mut r = bytes;
    let columns = read(&mut r, max_rows, &mut |_, v| {
        rows.push(v);
        Ok(())
    })?;
    Ok(RemoteRows { columns, rows })
}

/// A management command's v1 answer held in `bytes`: its first table, at most `max_rows` rows.
pub fn read_v1(bytes: &[u8], max_rows: usize) -> Result<RemoteRows, ConnectError> {
    let v: Value = serde_json::from_slice(bytes).map_err(|e| json_error(&e))?;
    if error_parts(&v).is_some() && v.get("Tables").is_none() {
        return Err(error_of(&v, None));
    }
    let table = v
        .get("Tables")
        .and_then(Value::as_array)
        .and_then(|t| t.first())
        .ok_or_else(|| protocol("the answer has no table"))?;
    let defs: Vec<ColumnDef> =
        serde_json::from_value(table.get("Columns").cloned().unwrap_or(Value::Null))
            .map_err(|_| protocol("the answer's columns are not a list of named columns"))?;
    let columns = columns_of(defs)?;
    let mut rows = Vec::new();
    let mut sink = |_: &[RemoteColumn], r: Vec<RemoteValue>| {
        rows.push(r);
        Ok(())
    };
    let mut st = State {
        max_rows,
        sink: &mut sink,
        columns: Some(columns),
        primary_id: None,
        primary_done: false,
        kept: 0,
        header: true,
        completed: true,
        frames: 0,
        stop: None,
    };
    for r in table.get("Rows").and_then(Value::as_array).into_iter().flatten() {
        st.row(r.clone())?;
    }
    let columns = st.columns.take().unwrap_or_default();
    Ok(RemoteRows { columns, rows })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = r#"{"FrameType":"DataSetHeader","IsProgressive":false,"Version":"v2.0"}"#;
    const DONE: &str = r#"{"FrameType":"DataSetCompletion","HasErrors":false,"Cancelled":false}"#;
    const COLS: &str =
        r#"[{"ColumnName":"id","ColumnType":"long"},{"ColumnName":"s","ColumnType":"string"}]"#;

    fn table(kind: &str, rows: &str) -> String {
        format!(
            r#"{{"FrameType":"DataTable","TableId":1,"TableKind":"{kind}","TableName":"T","Columns":{COLS},"Rows":{rows}}}"#
        )
    }

    #[test]
    fn frames_and_errors() {
        let ok = format!(
            "[{HEAD},{},{},{},{DONE}]",
            table("QueryProperties", "[[1,\"x\"]]"),
            table("PrimaryResult", "[[1,\"a\"],[2,\"\"]]"),
            table("QueryCompletionInformation", "[]")
        );
        let r = read_answer(ok.as_bytes(), 10).unwrap();
        assert_eq!(
            r.rows,
            vec![
                vec![RemoteValue::Int(1), RemoteValue::Text("a".into())],
                vec![RemoteValue::Int(2), RemoteValue::Text(String::new())]
            ]
        );
        assert_eq!(
            read_answer(ok.as_bytes(), 1).unwrap_err().kind,
            ConnectErrorKind::Limit
        );
        // rows before their columns are kept until the frame ends
        let late = format!(
            r#"[{HEAD},{{"Rows":[[3,"z"]],"FrameType":"DataTable","TableKind":"PrimaryResult","Columns":{COLS}}},{DONE}]"#
        );
        assert_eq!(read_answer(late.as_bytes(), 10).unwrap().rows.len(), 1);
        let progressive = format!(
            r#"[{HEAD},{{"FrameType":"TableHeader","TableId":0,"TableKind":"PrimaryResult","Columns":{COLS}}},{{"FrameType":"TableFragment","TableFragmentType":"DataAppend","TableId":0,"Rows":[[1,"a"]]}},{{"FrameType":"TableProgress","TableId":0,"TableProgress":50}},{{"FrameType":"TableFragment","TableFragmentType":"DataAppend","TableId":0,"Rows":[[2,"b"]]}},{{"FrameType":"TableCompletion","TableId":0,"RowCount":2}},{DONE}]"#
        );
        assert_eq!(read_answer(progressive.as_bytes(), 10).unwrap().rows.len(), 2);
        let partial = format!(
            r#"[{HEAD},{},{{"FrameType":"DataSetCompletion","HasErrors":true,"Cancelled":false,"OneApiErrors":[{{"error":{{"code":"LimitsExceeded","message":"Request is invalid and cannot be executed.","@message":"Query result set has exceeded the internal record count limit (E_QUERY_RESULT_SET_TOO_LARGE)."}}}}]}}]"#,
            table("PrimaryResult", "[[1,\"a\"]]")
        );
        let e = read_answer(partial.as_bytes(), 10).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::DataSource);
        assert!(
            e.message.contains("LimitsExceeded") && e.message.contains("MaxRows"),
            "{e}"
        );
        let in_rows = format!(
            "[{HEAD},{},{DONE}]",
            table(
                "PrimaryResult",
                r#"[[1,"a"],{"OneApiErrors":[{"error":{"code":"Internal","message":"boom"}}]}]"#
            )
        );
        let e = read_answer(in_rows.as_bytes(), 10).unwrap_err();
        assert!(e.message.contains("Internal: boom"), "{e}");
        for bad in [
            String::new(),
            "[]".to_string(),
            format!("[{HEAD}]"),
            format!("[{},{DONE}]", table("PrimaryResult", "[]")),
            format!("[{HEAD},{DONE}]"),
            format!("[{HEAD},{},{DONE}", table("PrimaryResult", "[[1,\"a\"]]")),
            format!("[{HEAD},{},{DONE}]", table("PrimaryResult", "[[1]]")),
            format!("[{HEAD},{},{DONE}]", table("PrimaryResult", "[[\"x\",\"a\"]]")),
            r#"{"error":{"code":"BadRequest","message":"Syntax error"}}"#.to_string(),
        ] {
            assert!(read_answer(bad.as_bytes(), 10).is_err(), "{bad}");
        }
    }

    #[test]
    fn v1_tables_and_status_errors() {
        let v1 = br#"{"Tables":[{"TableName":"Table_0","Columns":[{"ColumnName":"DatabaseName","DataType":"String","ColumnType":"string"},{"ColumnName":"IsCurrent","DataType":"Boolean","ColumnType":"bool"}],"Rows":[["Samples",false],["Logs",true]]}]}"#;
        let r = read_v1(v1, 10).unwrap();
        assert_eq!(r.rows.len(), 2);
        assert_eq!(r.rows[1][1], RemoteValue::Logical(true));
        assert_eq!(read_v1(v1, 1).unwrap_err().kind, ConnectErrorKind::Limit);
        assert_eq!(
            server_error(r#"{"error":{"code":"Unauthorized","message":"x"}}"#, 401).kind,
            ConnectErrorKind::Credentials
        );
        assert_eq!(server_error("", 403).kind, ConnectErrorKind::Credentials);
        let e = server_error(
            r#"{"error":{"code":"General_BadRequest","message":"Request is invalid","@message":"Semantic error: 'T' could not be resolved."}}"#,
            400,
        );
        assert_eq!(e.kind, ConnectErrorKind::DataSource);
        assert!(e.message.contains("could not be resolved"), "{e}");
        assert_eq!(server_error("bad gateway", 502).kind, ConnectErrorKind::Network);
    }
}
