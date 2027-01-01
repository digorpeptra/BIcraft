//! ClickHouse's answers over HTTP: the rows of the `JSONCompactEachRowWithNamesAndTypes` format
//! (ClickHouse documentation, *Formats*: a JSON array of the column names, one of their type
//! names, then one JSON array per row, each on its own line) read line by line as they arrive,
//! and the error texts (`Code: 60. DB::Exception: …`), which come instead of the answer with an
//! HTTP error status, or in the middle of the rows when the query fails after the first ones.
//!
//! Every line is bounded ([`MAX_LINE`]), the rows by the caller's cap, the columns by
//! [`MAX_COLUMNS`]; the whole body by the client's byte cap and deadline.
//!
//! Role: parse connector

use std::io::BufRead;

use bicraft_data::connect::{ConnectError, ConnectErrorKind, RemoteColumn, RemoteRows, RemoteValue};
use serde_json::Value;

use crate::types;

/// Longest line read (one row's JSON).
pub const MAX_LINE: usize = 64 << 20;
/// Most columns of an answer.
pub const MAX_COLUMNS: usize = 10_000;

fn protocol(message: impl Into<String>) -> ConnectError {
    bicraft_data::wire::protocol("ClickHouse", message)
}

/// A limit met on this side, or what the connector does not do: `message` says it whole.
fn stopped(message: impl Into<String>) -> ConnectError {
    bicraft_data::wire::stopped("ClickHouse", message)
}

/// The error code of a ClickHouse error text (`Code: 60. DB::Exception: …`).
pub fn error_code(text: &str) -> Option<u32> {
    let rest = text.trim_start().strip_prefix("Code:")?.trim_start();
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// The error codes of a refused sign-in: `UNKNOWN_USER` (192), `WRONG_PASSWORD` (193),
/// `REQUIRED_PASSWORD` (194), `AUTHENTICATION_FAILED` (516).
fn is_sign_in(code: u32) -> bool {
    matches!(code, 192..=194 | 516)
}

/// A ClickHouse error text as a connector error: a refused sign-in a credentials error, any
/// other error a catchable `DataSource.Error` naming the code.
pub fn server_error(text: &str, status: Option<u16>) -> ConnectError {
    let message: String = text.trim().chars().take(400).collect();
    let code = error_code(&message);
    if code.is_some_and(is_sign_in) || matches!(status, Some(401 | 403)) {
        return ConnectError::new(
            ConnectErrorKind::Credentials,
            format!(
                "ClickHouse refused the user name or password ({message}); check the credentials \
                 entered for this server (source.credentials), else BICRAFT_CLICKHOUSE_USER and \
                 BICRAFT_CLICKHOUSE_PASSWORD"
            ),
        );
    }
    match code {
        Some(_) => ConnectError::new(ConnectErrorKind::DataSource, format!("ClickHouse: {message}")),
        None => protocol(match status {
            Some(s) => format!("HTTP {s}: {message}"),
            None => message,
        }),
    }
}

/// Reads one line (without its end) into `buf`; false at the end of the input. A line longer
/// than [`MAX_LINE`] is an error.
fn line(r: &mut dyn BufRead, buf: &mut Vec<u8>) -> Result<bool, ConnectError> {
    buf.clear();
    loop {
        let chunk = match r.fill_buf() {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(io_error(&e)),
        };
        if chunk.is_empty() {
            return Ok(!buf.is_empty());
        }
        let (take, done) = match chunk.iter().position(|b| *b == b'\n') {
            Some(i) => (i + 1, true),
            None => (chunk.len(), false),
        };
        if buf.len().saturating_add(take) > MAX_LINE {
            return Err(ConnectError::new(
                ConnectErrorKind::Limit,
                format!(
                    "ClickHouse: a row of the answer is longer than {} MiB",
                    MAX_LINE >> 20
                ),
            ));
        }
        buf.extend_from_slice(chunk.get(..take).unwrap_or_default());
        r.consume(take);
        if done {
            if buf.last() == Some(&b'\n') {
                buf.pop();
            }
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
            return Ok(true);
        }
    }
}

/// A read error of the body: the deadline, the byte cap or the connection.
fn io_error(e: &std::io::Error) -> ConnectError {
    let text = e.to_string();
    let lower = text.to_ascii_lowercase();
    if lower.contains("timeout") || lower.contains("timed out") {
        stopped("the query did not finish within its CommandTimeout")
    } else if lower.contains("limit") {
        ConnectError::new(
            ConnectErrorKind::Limit,
            "ClickHouse: the answer is larger than the connector reads",
        )
    } else {
        protocol(format!("reading the answer failed: {text}"))
    }
}

/// The JSON array of a line, or the error the line reports instead.
fn array(buf: &[u8], what: &str) -> Result<Vec<Value>, ConnectError> {
    match serde_json::from_slice::<Value>(buf) {
        Ok(Value::Array(a)) => Ok(a),
        _ => {
            let text = String::from_utf8_lossy(buf);
            if text.contains("DB::Exception") || error_code(&text).is_some() || text.contains("__exception__")
            {
                let msg = text.trim().trim_start_matches("__exception__").trim();
                Err(server_error(msg, None))
            } else {
                Err(protocol(format!("{what} is not a JSON array")))
            }
        }
    }
}

/// The texts of a header line.
fn texts(buf: &[u8], what: &str) -> Result<Vec<String>, ConnectError> {
    let a = array(buf, what)?;
    if a.len() > MAX_COLUMNS {
        return Err(stopped(format!("more than {MAX_COLUMNS} columns")));
    }
    a.into_iter()
        .map(|v| match v {
            Value::String(s) => Ok(s),
            _ => Err(protocol(format!("{what} holds a value that is not text"))),
        })
        .collect()
}

/// What receives each row of an answer as it is decoded, with the answer's columns.
pub type RowSink<'a> = dyn FnMut(&[RemoteColumn], Vec<RemoteValue>) -> Result<(), ConnectError> + 'a;

/// Reads an answer from `r`, handing each row to `row` as it is decoded: its columns (an empty
/// answer with no header has none). More than `max_rows` rows is [`ConnectErrorKind::Limit`].
pub fn read(
    r: &mut dyn BufRead,
    max_rows: usize,
    row: &mut RowSink<'_>,
) -> Result<Vec<RemoteColumn>, ConnectError> {
    let mut buf = Vec::new();
    if !line(r, &mut buf)? {
        return Err(protocol("the answer is empty (no column names)"));
    }
    let names = texts(&buf, "the line of column names")?;
    if !line(r, &mut buf)? {
        return Err(protocol("the answer has no line of column types"));
    }
    let type_names = texts(&buf, "the line of column types")?;
    if type_names.len() != names.len() {
        return Err(protocol("the answer names more columns than it types, or fewer"));
    }
    let columns: Vec<RemoteColumn> = names
        .iter()
        .zip(&type_names)
        .map(|(n, t)| types::column(n, t))
        .collect();
    let mut kept = 0usize;
    while line(r, &mut buf)? {
        if buf.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let cells = array(&buf, "a row")?;
        if cells.len() != columns.len() {
            return Err(protocol(format!(
                "row {} has {} values for {} columns",
                kept + 1,
                cells.len(),
                columns.len()
            )));
        }
        if kept >= max_rows {
            return Err(ConnectError::new(
                ConnectErrorKind::Limit,
                format!("ClickHouse: the query returned more than {max_rows} rows"),
            ));
        }
        kept += 1;
        let mut values = Vec::with_capacity(cells.len());
        for (v, c) in cells.iter().zip(&columns) {
            values.push(types::value(v, c.ty).map_err(|e| {
                ConnectError::new(
                    ConnectErrorKind::DataSource,
                    format!("ClickHouse: column `{}`, row {kept}: {e}", c.name),
                )
            })?);
        }
        row(&columns, values)?;
    }
    Ok(columns)
}

/// A whole answer held in `bytes`, at most `max_rows` rows (the fuzz targets' entry).
pub fn read_answer(bytes: &[u8], max_rows: usize) -> Result<RemoteRows, ConnectError> {
    let mut rows = Vec::new();
    let mut r = bytes;
    let columns = read(&mut r, max_rows, &mut |_, v| {
        rows.push(v);
        Ok(())
    })?;
    Ok(RemoteRows { columns, rows })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_and_errors() {
        let ok = b"[\"id\",\"name\"]\n[\"Int32\",\"Nullable(String)\"]\n[1,\"a\"]\n[2,null]\n";
        let r = read_answer(ok, 10).unwrap();
        assert_eq!(r.columns.len(), 2);
        assert_eq!(
            r.rows,
            vec![
                vec![RemoteValue::Int(1), RemoteValue::Text("a".into())],
                vec![RemoteValue::Int(2), RemoteValue::Null]
            ]
        );
        let e = read_answer(ok, 1).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Limit);
        let mid = b"[\"x\"]\n[\"UInt8\"]\n[1]\nCode: 395. DB::Exception: Value passed to 'throwIf' function is non-zero. (FUNCTION_THROW_IF_VALUE_IS_NON_ZERO)\n";
        let e = read_answer(mid, 10).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::DataSource);
        assert!(e.message.contains("395"), "{e}");
        for bad in [
            &b""[..],
            b"[1]\n[\"Int8\"]\n",
            b"[\"a\"]\n",
            b"[\"a\"]\n[\"Int8\"]\n[1,2]\n",
            b"{}\n",
        ] {
            assert!(read_answer(bad, 10).is_err(), "{}", String::from_utf8_lossy(bad));
        }
        assert_eq!(
            server_error(
                "Code: 516. DB::Exception: x: Authentication failed. (AUTHENTICATION_FAILED)",
                Some(516)
            )
            .kind,
            ConnectErrorKind::Credentials
        );
        assert_eq!(
            server_error(
                "Code: 60. DB::Exception: Unknown table. (UNKNOWN_TABLE)",
                Some(404)
            )
            .kind,
            ConnectErrorKind::DataSource
        );
        assert_eq!(
            server_error("bad gateway", Some(502)).kind,
            ConnectErrorKind::Network
        );
    }
}
