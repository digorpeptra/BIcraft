//! The HiveServer2 `TCLIService` messages BIcraft sends and the parts of the replies it reads,
//! with the field ids and enum values of Apache Hive's `TCLIService.thrift` (read as a
//! specification): `OpenSession`, `ExecuteStatement`, `GetOperationStatus`,
//! `GetResultSetMetadata`, `FetchResults`, `GetSchemas`, `GetTables`, `CancelOperation`,
//! `CloseOperation` and `CloseSession`. Handles (`TSessionHandle`, `TOperationHandle`) are
//! sent back as the server gave them. See docs/formats/hiveserver2.md.
//!
//! Role: write connector

use crate::thrift::{Fields, Val, ty};

/// `TProtocolVersion`: V1 is 0; the version asked for is V10.
pub const PROTOCOL_V6: i32 = 5;
pub const PROTOCOL_V10: i32 = 9;

/// `TStatusCode`.
pub mod status {
    pub const SUCCESS: i32 = 0;
    pub const SUCCESS_WITH_INFO: i32 = 1;
    pub const STILL_EXECUTING: i32 = 2;
    pub const ERROR: i32 = 3;
    pub const INVALID_HANDLE: i32 = 4;
}

/// `TOperationState`.
pub mod state {
    pub const INITIALIZED: i32 = 0;
    pub const RUNNING: i32 = 1;
    pub const FINISHED: i32 = 2;
    pub const CANCELED: i32 = 3;
    pub const CLOSED: i32 = 4;
    pub const ERROR: i32 = 5;
    pub const UNKNOWN: i32 = 6;
    pub const PENDING: i32 = 7;
    pub const TIMEDOUT: i32 = 8;
}

/// The method names.
pub mod method {
    pub const OPEN_SESSION: &str = "OpenSession";
    pub const CLOSE_SESSION: &str = "CloseSession";
    pub const EXECUTE_STATEMENT: &str = "ExecuteStatement";
    pub const GET_SCHEMAS: &str = "GetSchemas";
    pub const GET_TABLES: &str = "GetTables";
    pub const GET_OPERATION_STATUS: &str = "GetOperationStatus";
    pub const CANCEL_OPERATION: &str = "CancelOperation";
    pub const CLOSE_OPERATION: &str = "CloseOperation";
    pub const GET_RESULT_SET_METADATA: &str = "GetResultSetMetadata";
    pub const FETCH_RESULTS: &str = "FetchResults";
}

/// `TOpenSessionReq`: the protocol version, the user and password when given, the
/// configuration.
pub fn open_session(user: Option<&str>, password: Option<&str>, configuration: &[(&str, &str)]) -> Fields {
    let mut f = Fields::new().with(1, Val::I32(PROTOCOL_V10));
    if let Some(u) = user {
        f = f.with(2, Val::text(u));
    }
    if let Some(p) = password {
        f = f.with(3, Val::text(p));
    }
    if !configuration.is_empty() {
        f = f.with(
            4,
            Val::Map(
                ty::STRING,
                ty::STRING,
                configuration
                    .iter()
                    .map(|(k, v)| (Val::text(k), Val::text(v)))
                    .collect(),
            ),
        );
    }
    f
}

/// `TExecuteStatementReq`, run asynchronously (`runAsync = true`).
pub fn execute(session: &Fields, statement: &str) -> Fields {
    Fields::new()
        .with(1, Val::Struct(session.clone()))
        .with(2, Val::text(statement))
        .with(4, Val::Bool(true))
}

/// `TGetSchemasReq` of every schema.
pub fn get_schemas(session: &Fields) -> Fields {
    Fields::new().with(1, Val::Struct(session.clone()))
}

/// `TGetTablesReq` of the tables of `schema` (a pattern: `%` for all).
pub fn get_tables(session: &Fields, schema: &str) -> Fields {
    Fields::new()
        .with(1, Val::Struct(session.clone()))
        .with(3, Val::text(schema))
        .with(4, Val::text("%"))
}

/// A request holding only an operation handle (`GetOperationStatus`, `GetResultSetMetadata`,
/// `CancelOperation`, `CloseOperation`).
pub fn on_operation(op: &Fields) -> Fields {
    Fields::new().with(1, Val::Struct(op.clone()))
}

/// `TFetchResultsReq`: `FETCH_NEXT`, at most `max_rows`.
pub fn fetch(op: &Fields, max_rows: i64) -> Fields {
    Fields::new()
        .with(1, Val::Struct(op.clone()))
        .with(2, Val::I32(0))
        .with(3, Val::I64(max_rows))
}

/// `TCloseSessionReq`.
pub fn close_session(session: &Fields) -> Fields {
    Fields::new().with(1, Val::Struct(session.clone()))
}

/// A reply's `TStatus` (field 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub code: i32,
    pub sql_state: String,
    pub error_code: i32,
    pub message: String,
}

impl Status {
    /// Whether the call failed.
    pub fn failed(&self) -> bool {
        matches!(self.code, status::ERROR | status::INVALID_HANDLE)
    }
}

/// The `TStatus` of a reply struct; a reply without one is malformed.
pub fn status_of(reply: &Fields) -> Result<Status, String> {
    let s = reply.strct(1).ok_or("a reply without its status")?;
    Ok(Status {
        code: s.i32(1).ok_or("a status without its code")?,
        sql_state: s.text(3).unwrap_or_default(),
        error_code: s.i32(4).unwrap_or(0),
        message: s.text(5).unwrap_or_default(),
    })
}

/// A column of `GetResultSetMetadata` (`TColumnDesc`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnDesc {
    pub name: String,
    /// The `TTypeId` of a primitive entry; `None` for a complex type (array, map, …).
    pub type_id: Option<i32>,
    /// The `precision` and `scale` qualifiers (decimals).
    pub precision: Option<i32>,
    pub scale: Option<i32>,
}

/// The columns of a `TGetResultSetMetadataResp` (field 2, `TTableSchema`).
pub fn schema_of(reply: &Fields) -> Result<Vec<ColumnDesc>, String> {
    let schema = reply.strct(2).ok_or("result-set metadata without its schema")?;
    let cols = schema.structs(1).ok_or("a schema without its columns")?;
    cols.iter()
        .map(|c| {
            let name = c.text(1).ok_or("a column without its name")?;
            let entries = c
                .strct(2)
                .and_then(|d| d.structs(1))
                .ok_or("a column without its type")?;
            let entry = entries.first().ok_or("a column type without entries")?;
            let (mut type_id, mut precision, mut scale) = (None, None, None);
            if let Some(p) = entry.strct(1) {
                type_id = Some(p.i32(1).ok_or("a primitive type without its id")?);
                if let Some(Val::Map(_, _, q)) = p.strct(2).and_then(|q| q.get(1)) {
                    for (k, v) in q {
                        let (Val::Bin(k), Val::Struct(v)) = (k, v) else {
                            continue;
                        };
                        match k.as_slice() {
                            b"precision" => precision = v.i32(1),
                            b"scale" => scale = v.i32(1),
                            _ => {}
                        }
                    }
                }
            }
            Ok(ColumnDesc {
                name,
                type_id,
                precision,
                scale,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_carry_the_idl_field_ids() {
        let s = Fields::new().with(1, Val::Struct(Fields::new()));
        let r = open_session(Some("u"), Some("p"), &[("k", "v")]);
        assert_eq!(r.i32(1), Some(PROTOCOL_V10));
        assert_eq!(
            (r.text(2).as_deref(), r.text(3).as_deref()),
            (Some("u"), Some("p"))
        );
        assert!(matches!(r.get(4), Some(Val::Map(ty::STRING, ty::STRING, m)) if m.len() == 1));
        let e = execute(&s, "SELECT 1");
        assert_eq!((e.text(2).as_deref(), e.bool(4)), (Some("SELECT 1"), Some(true)));
        let f = fetch(&s, 10);
        assert_eq!((f.i32(2), f.get(3)), (Some(0), Some(&Val::I64(10))));
        assert_eq!(get_tables(&s, "db").text(3).as_deref(), Some("db"));
        let bad = Fields::new().with(
            1,
            Val::Struct(
                Fields::new()
                    .with(1, Val::I32(status::ERROR))
                    .with(3, Val::text("42S02"))
                    .with(4, Val::I32(10001))
                    .with(5, Val::text("no table")),
            ),
        );
        let st = status_of(&bad).unwrap();
        assert!(st.failed() && st.error_code == 10001 && st.sql_state == "42S02");
        assert!(status_of(&Fields::new()).is_err());
    }
}
