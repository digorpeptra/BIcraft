//! The commands of Exasol's WebSocket API (its public documentation, `exasol/websocket-api`,
//! MIT: `login`, `execute`, `fetch`, `closeResultSet`, `disconnect`) as JSON text messages, and
//! the replies they get: `{"status": "ok", "responseData": …}` or `{"status": "error",
//! "exception": {"text", "sqlCode"}}`. A result set holds its columns (`name`, `dataType`), its
//! row count, the rows of this message, column by column (`data`: one array per column), and a
//! handle when more rows are fetched with `fetch`.
//!
//! Role: parse connector

use bicraft_data::connect::{ConnectError, ConnectErrorKind};

use crate::json::{self, Json, num, obj, text};
use crate::types::DataType;

/// The product in messages.
pub const PRODUCT: &str = "Exasol";
/// The protocol version asked for (Exasol 7.1 and later speak version 3); the server answers
/// the version it speaks, 1 to 3.
pub const PROTOCOL_VERSION: i64 = 3;
/// The client name sent at sign-in.
pub const CLIENT_NAME: &str = "BIcraft";

/// A protocol error: the connection is not reused.
pub fn protocol(message: impl Into<String>) -> ConnectError {
    bicraft_data::wire::protocol(PRODUCT, message)
}

pub fn io_error(e: &std::io::Error) -> ConnectError {
    bicraft_data::wire::io_error(PRODUCT, e)
}

/// The first message: `{"command": "login", "protocolVersion": 3}`.
pub fn login() -> String {
    obj(vec![
        ("command", text("login")),
        ("protocolVersion", num(PROTOCOL_VERSION)),
    ])
    .to_text()
}

/// The second message: the user, the encrypted password (Base64) and the session's attributes:
/// auto-commit on, the statement timeout in seconds (`queryTimeout`, 0: none).
pub fn credentials(user: &str, password_b64: &str, query_timeout_s: u64) -> String {
    obj(vec![
        ("username", text(user)),
        ("password", text(password_b64)),
        ("useCompression", Json::Bool(false)),
        ("clientName", text(CLIENT_NAME)),
        ("driverName", text(CLIENT_NAME)),
        ("clientOs", text(std::env::consts::OS)),
        ("clientVersion", text(env!("CARGO_PKG_VERSION"))),
        ("clientRuntime", text("Rust")),
        (
            "attributes",
            obj(vec![
                ("autocommit", Json::Bool(true)),
                (
                    "queryTimeout",
                    Json::Num(query_timeout_s.min(i32::MAX as u64).to_string()),
                ),
            ]),
        ),
    ])
    .to_text()
}

/// `{"command": "execute", "sqlText": sql}`.
pub fn execute(sql: &str) -> String {
    obj(vec![("command", text("execute")), ("sqlText", text(sql))]).to_text()
}

/// `{"command": "fetch", "resultSetHandle", "startPosition", "numBytes"}`.
pub fn fetch(handle: i64, start: u64, num_bytes: u64) -> String {
    obj(vec![
        ("command", text("fetch")),
        ("resultSetHandle", num(handle)),
        ("startPosition", Json::Num(start.to_string())),
        ("numBytes", Json::Num(num_bytes.to_string())),
    ])
    .to_text()
}

/// `{"command": "closeResultSet", "resultSetHandles": [handle]}`.
pub fn close_result_set(handle: i64) -> String {
    obj(vec![
        ("command", text("closeResultSet")),
        ("resultSetHandles", Json::Arr(vec![num(handle)])),
    ])
    .to_text()
}

/// `{"command": "abortQuery"}`: stops the statement that runs; it has no answer of its own.
pub fn abort_query() -> String {
    obj(vec![("command", text("abortQuery"))]).to_text()
}

/// `{"command": "disconnect"}`.
pub fn disconnect() -> String {
    obj(vec![("command", text("disconnect"))]).to_text()
}

/// An error the server answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerError {
    pub text: String,
    /// Five characters, `00000` when unknown.
    pub sql_code: String,
}

/// What a reply says.
#[derive(Debug)]
pub enum Reply {
    /// `responseData` (`Null` when there is none).
    Ok(Json),
    Error(ServerError),
}

fn clip(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Reads a reply message.
pub fn reply(message: &str) -> Result<Reply, String> {
    let v = json::parse(message)?;
    match v.get("status").and_then(Json::as_str) {
        Some("ok") => Ok(Reply::Ok(v.get("responseData").cloned().unwrap_or(Json::Null))),
        Some("error") => {
            let e = v.get("exception");
            let text = e
                .and_then(|e| e.get("text"))
                .and_then(Json::as_str)
                .unwrap_or("the server reported an error without its text");
            let sql_code = e
                .and_then(|e| e.get("sqlCode"))
                .and_then(Json::as_str)
                .unwrap_or("00000");
            Ok(Reply::Error(ServerError {
                text: clip(text, 2000),
                sql_code: clip(sql_code, 5),
            }))
        }
        _ => Err("a reply without its status".into()),
    }
}

/// A server error as the M error Power Query shows (`DataSource.Error`, "Exasol: SQL error
/// 42000: …"); a refused sign-in (`08004`, class `28`) is a credentials error.
pub fn sql_error(e: &ServerError) -> ConnectError {
    let kind = if e.sql_code == "08004" || e.sql_code.starts_with("28") {
        ConnectErrorKind::Credentials
    } else {
        ConnectErrorKind::DataSource
    };
    ConnectError::new(kind, format!("{PRODUCT}: SQL error {}: {}", e.sql_code, e.text))
}

/// The public key of the `login` reply: modulus and exponent, hexadecimal.
pub fn public_key(data: &Json) -> Result<(String, String), String> {
    let m = data.get("publicKeyModulus").and_then(Json::as_str);
    let e = data.get("publicKeyExponent").and_then(Json::as_str);
    match (m, e) {
        (Some(m), Some(e)) => Ok((m.to_string(), e.to_string())),
        _ => Err("the login answer has no public key (publicKeyModulus, publicKeyExponent)".into()),
    }
}

/// A column of a result set.
#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub name: String,
    pub ty: DataType,
}

/// The head of a result set and the rows of its first message.
#[derive(Debug, Clone, PartialEq)]
pub struct ResultSet {
    pub columns: Vec<Column>,
    /// All its rows.
    pub num_rows: u64,
    /// More rows are fetched with this handle.
    pub handle: Option<i64>,
    /// This message's rows, column by column.
    pub data: Vec<Vec<Json>>,
}

fn count(v: Option<&Json>, what: &str) -> Result<u64, String> {
    v.and_then(|n| match n {
        Json::Num(t) => t.parse::<u64>().ok(),
        _ => None,
    })
    .ok_or_else(|| format!("a result set without its {what}"))
}

/// The values of `data` (one array per column): `columns` arrays of `rows` values each.
pub fn columns_of(data: Option<&Json>, columns: usize, rows: u64) -> Result<Vec<Vec<Json>>, String> {
    let rows = usize::try_from(rows).map_err(|_| "too many rows in a message".to_string())?;
    if rows == 0 {
        return match data {
            None | Some(Json::Null) => Ok(vec![Vec::new(); columns]),
            Some(Json::Arr(a)) if a.iter().all(|c| c.as_array().is_some_and(<[Json]>::is_empty)) => {
                Ok(vec![Vec::new(); columns])
            }
            Some(_) => Err("rows in a message that announces none".into()),
        };
    }
    let Some(Json::Arr(cols)) = data else {
        return Err("a message's rows are not an array of columns".into());
    };
    if cols.len() != columns {
        return Err(format!(
            "a message holds {} columns of rows where the result has {columns}",
            cols.len()
        ));
    }
    cols.iter()
        .map(|c| match c {
            Json::Arr(v) if v.len() == rows => Ok(v.clone()),
            _ => Err(format!("a column of a message does not hold its {rows} rows")),
        })
        .collect()
}

/// The result of an `execute` reply's `responseData`: its single result set (a row count or
/// several results are refused).
pub fn result_set(data: &Json) -> Result<ResultSet, String> {
    let results = data
        .get("results")
        .and_then(Json::as_array)
        .ok_or("an execute answer without its results")?;
    let [r] = results else {
        return Err(format!(
            "an execute answer of {} results (expected one)",
            results.len()
        ));
    };
    match r.get("resultType").and_then(Json::as_str) {
        Some("resultSet") => {}
        Some("rowCount") => return Err("the statement returned no rows".into()),
        _ => return Err("a result of an unknown type".into()),
    }
    let rs = r.get("resultSet").ok_or("a result without its result set")?;
    let cols = rs
        .get("columns")
        .and_then(Json::as_array)
        .ok_or("a result set without its columns")?;
    let columns: Vec<Column> = cols
        .iter()
        .map(|c| {
            let name = c
                .get("name")
                .and_then(Json::as_str)
                .ok_or("a column without its name")?;
            let ty = DataType::parse(c.get("dataType").ok_or("a column without its data type")?)?;
            Ok(Column {
                name: name.to_string(),
                ty,
            })
        })
        .collect::<Result<_, String>>()?;
    if columns.is_empty() {
        // rows of no columns would take no bytes: a count of them could be any size
        return Err("a result set without columns".into());
    }
    if count(rs.get("numColumns"), "column count")? != columns.len() as u64 {
        return Err("a result set whose column count does not match its columns".into());
    }
    let num_rows = count(rs.get("numRows"), "row count")?;
    let in_message = match rs.get("numRowsInMessage") {
        None => 0,
        v => count(v, "rows in the message")?,
    };
    if in_message > num_rows {
        return Err("a message with more rows than its result set".into());
    }
    let handle = match rs.get("resultSetHandle") {
        None | Some(Json::Null) => None,
        Some(h) => Some(h.as_i64().ok_or("a result set handle that is not a number")?),
    };
    if handle.is_none() && in_message < num_rows {
        return Err("a result set without its handle whose rows are not all in the answer".into());
    }
    let data = columns_of(rs.get("data"), columns.len(), in_message)?;
    Ok(ResultSet {
        columns,
        num_rows,
        handle,
        data,
    })
}

/// The rows of a `fetch` reply's `responseData`: their count and values, column by column.
pub fn fetched(data: &Json, columns: usize) -> Result<(u64, Vec<Vec<Json>>), String> {
    let n = count(data.get("numRows"), "row count")?;
    Ok((n, columns_of(data.get("data"), columns, n)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_and_result_sets_are_read() {
        let ok = r#"{"status":"ok","responseData":{"numResults":1,"results":[{"resultType":"resultSet",
            "resultSet":{"numColumns":2,"numRows":3,"numRowsInMessage":2,"resultSetHandle":7,
            "columns":[{"name":"A","dataType":{"type":"DECIMAL","precision":18,"scale":0}},
                       {"name":"B","dataType":{"type":"VARCHAR","size":10,"characterSet":"UTF8"}}],
            "data":[[1,2],["x",null]]}}]}}"#;
        let Reply::Ok(data) = reply(ok).unwrap() else {
            panic!("not ok")
        };
        let rs = result_set(&data).unwrap();
        assert_eq!((rs.num_rows, rs.handle), (3, Some(7)));
        assert_eq!(rs.data[1], [Json::Str("x".into()), Json::Null]);
        let Reply::Error(e) =
            reply(r#"{"status":"error","exception":{"text":"no","sqlCode":"42000"}}"#).unwrap()
        else {
            panic!("not an error")
        };
        assert_eq!(sql_error(&e).message, "Exasol: SQL error 42000: no");
        assert_eq!(
            sql_error(&ServerError {
                text: "x".into(),
                sql_code: "08004".into()
            })
            .kind,
            ConnectErrorKind::Credentials
        );
        assert!(reply("{}").is_err());
        let bad = |rs: &str| {
            let t = format!(r#"{{"results":[{{"resultType":"resultSet","resultSet":{rs}}}]}}"#);
            result_set(&json::parse(&t).unwrap())
        };
        let col = r#""columns":[{"name":"A","dataType":{"type":"BOOLEAN"}}]"#;
        assert!(
            bad(&format!(
                r#"{{"numColumns":1,"numRows":1,"numRowsInMessage":1,{col},"data":[[true]]}}"#
            ))
            .is_ok()
        );
        for wrong in [
            // more rows than announced, rows missing, a handle missing, no columns
            format!(r#"{{"numColumns":1,"numRows":1,"numRowsInMessage":1,{col},"data":[[true,false]]}}"#),
            format!(r#"{{"numColumns":1,"numRows":2,"numRowsInMessage":2,{col},"data":[[true]]}}"#),
            format!(r#"{{"numColumns":1,"numRows":5,"numRowsInMessage":1,{col},"data":[[true]]}}"#),
            r#"{"numColumns":0,"numRows":5,"columns":[]}"#.to_string(),
            format!(r#"{{"numColumns":2,"numRows":0,{col}}}"#),
            format!(r#"{{"numColumns":1,"numRows":1,"numRowsInMessage":2,{col},"data":[[true,true]]}}"#),
        ] {
            assert!(bad(&wrong).is_err(), "{wrong}");
        }
        assert!(login().contains("\"protocolVersion\":3"));
        assert!(credentials("u\"", "PW", 600).contains("\"username\":\"u\\\"\""));
    }
}
