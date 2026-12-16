//! The answers of Athena's API read into plain values (AWS, *Amazon Athena API Reference*):
//! *ListDataCatalogs* (`DataCatalogsSummary[].CatalogName`), *ListDatabases*
//! (`DatabaseList[].Name`), *ListTableMetadata* (`TableMetadataList[]` with `Name`, `TableType`,
//! `Columns[]` and `PartitionKeys[]`, each `Name` and `Type`), each with its `NextToken`;
//! *StartQueryExecution* (`QueryExecutionId`); *GetQueryExecution* (`QueryExecution.Status`:
//! `State`, `StateChangeReason`, `AthenaError.ErrorMessage`); *GetQueryResults*
//! (`ResultSet.ResultSetMetadata.ColumnInfo[]` with `Name` and `Type`, `ResultSet.Rows[].Data[]`
//! with an optional `VarCharValue`, `NextToken`); and the error body of AWS's JSON 1.1 protocol
//! (`__type`, the type after any `namespace#`, and `message` or `Message`).
//!
//! The readers take untrusted bytes: serde_json's nesting limit, an item cap, a length cap on
//! names and tokens; a body that is not what is expected is an `Err`, never a panic.
//!
//! Role: read response

use serde_json::Value;

/// Most columns of one table or result.
pub const MAX_COLUMNS: usize = 10_000;
/// Longest name, type name or token read (bytes).
const MAX_TEXT: usize = 64 << 10;

/// One page of a listing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Page<T> {
    pub items: Vec<T>,
    /// The `NextToken` of the next page.
    pub next: Option<String>,
}

/// A table of ListTableMetadata.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Table {
    pub name: String,
    /// `TableType` (`EXTERNAL_TABLE`, `VIRTUAL_VIEW`, …), when given.
    pub kind: Option<String>,
    /// The columns then the partition keys, each name and Hive type name.
    pub columns: Vec<(String, String)>,
}

impl Table {
    /// Whether the table is a view (`VIRTUAL_VIEW`).
    pub fn is_view(&self) -> bool {
        self.kind
            .as_deref()
            .is_some_and(|k| k.eq_ignore_ascii_case("VIRTUAL_VIEW"))
    }
}

/// A query's state (`QueryExecution.Status`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Status {
    /// `QUEUED`, `RUNNING`, `SUCCEEDED`, `FAILED` or `CANCELLED`.
    pub state: String,
    /// `StateChangeReason`, else `AthenaError.ErrorMessage`.
    pub reason: Option<String>,
}

/// One page of GetQueryResults.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Results {
    /// `ColumnInfo`: each column's name and type.
    pub columns: Vec<(String, String)>,
    /// The rows' cells (`None`: no `VarCharValue`, a null).
    pub rows: Vec<Vec<Option<String>>>,
    pub next: Option<String>,
}

/// The parts of an error body BIcraft shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ApiError {
    /// The error type without its namespace (`InvalidRequestException`).
    pub kind: String,
    pub message: String,
}

fn json(body: &[u8]) -> Result<Value, String> {
    serde_json::from_slice(body).map_err(|e| format!("the answer is not JSON: {e}"))
}

/// The text `v` holds, when it is a string of at most [`MAX_TEXT`] bytes.
fn text(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str)
        .filter(|s| s.len() <= MAX_TEXT)
        .map(str::to_string)
}

/// The array at `key` (absent: empty), at most `max` items.
fn array<'v>(v: &'v Value, key: &str, max: usize) -> Result<&'v [Value], String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(a)) if a.len() > max => Err(format!("{key} has more than {max} items")),
        Some(Value::Array(a)) => Ok(a),
        Some(_) => Err(format!("{key} is not an array")),
    }
}

fn next(v: &Value) -> Option<String> {
    text(v.get("NextToken")).filter(|t| !t.is_empty())
}

/// Names under `key`, each the item's `field`.
fn names(body: &[u8], key: &str, field: &str, max: usize) -> Result<Page<String>, String> {
    let v = json(body)?;
    let mut items = Vec::new();
    for item in array(&v, key, max)? {
        items.push(text(item.get(field)).ok_or_else(|| format!("an item of {key} has no {field}"))?);
    }
    Ok(Page {
        items,
        next: next(&v),
    })
}

/// A page of ListDataCatalogs: the catalogs' names.
pub fn read_catalogs(body: &[u8], max: usize) -> Result<Page<String>, String> {
    names(body, "DataCatalogsSummary", "CatalogName", max)
}

/// A page of ListDatabases: the databases' names.
pub fn read_databases(body: &[u8], max: usize) -> Result<Page<String>, String> {
    names(body, "DatabaseList", "Name", max)
}

fn columns(v: &Value, key: &str, out: &mut Vec<(String, String)>) -> Result<(), String> {
    for c in array(v, key, MAX_COLUMNS)? {
        if out.len() >= MAX_COLUMNS {
            return Err(format!("a table has more than {MAX_COLUMNS} columns"));
        }
        let name = text(c.get("Name")).ok_or("a column has no Name")?;
        // Athena's API reference makes the type optional in metadata: unknown then
        let ty = text(c.get("Type")).unwrap_or_else(|| "unknown".into());
        out.push((name, ty));
    }
    Ok(())
}

/// A page of ListTableMetadata: the tables, each with its columns and partition keys.
pub fn read_tables(body: &[u8], max: usize) -> Result<Page<Table>, String> {
    let v = json(body)?;
    let mut items = Vec::new();
    for t in array(&v, "TableMetadataList", max)? {
        let mut table = Table {
            name: text(t.get("Name")).ok_or("a table has no Name")?,
            kind: text(t.get("TableType")),
            columns: Vec::new(),
        };
        columns(t, "Columns", &mut table.columns)?;
        columns(t, "PartitionKeys", &mut table.columns)?;
        items.push(table);
    }
    Ok(Page {
        items,
        next: next(&v),
    })
}

/// The `QueryExecutionId` of a StartQueryExecution answer (1 to 128 visible characters).
pub fn read_started(body: &[u8]) -> Result<String, String> {
    let v = json(body)?;
    text(v.get("QueryExecutionId"))
        .filter(|id| (1..=128).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_graphic()))
        .ok_or_else(|| "the answer has no QueryExecutionId".to_string())
}

/// The state of a GetQueryExecution answer.
pub fn read_status(body: &[u8]) -> Result<Status, String> {
    let v = json(body)?;
    let s = v
        .get("QueryExecution")
        .and_then(|q| q.get("Status"))
        .ok_or("the answer has no QueryExecution.Status")?;
    let state = text(s.get("State")).ok_or("the query's status has no State")?;
    let reason = text(s.get("StateChangeReason"))
        .or_else(|| text(s.get("AthenaError").and_then(|e| e.get("ErrorMessage"))))
        .filter(|r| !r.trim().is_empty());
    Ok(Status { state, reason })
}

/// A page of GetQueryResults, at most `max_rows` rows.
pub fn read_results(body: &[u8], max_rows: usize) -> Result<Results, String> {
    let v = json(body)?;
    let set = v.get("ResultSet").ok_or("the answer has no ResultSet")?;
    let mut out = Results {
        next: next(&v),
        ..Results::default()
    };
    if let Some(meta) = set.get("ResultSetMetadata") {
        columns(meta, "ColumnInfo", &mut out.columns)?;
    }
    for r in array(set, "Rows", max_rows)? {
        let data = array(r, "Data", MAX_COLUMNS)?;
        let mut row = Vec::with_capacity(data.len());
        for d in data {
            row.push(match d.get("VarCharValue") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(s.clone()),
                Some(_) => return Err("a VarCharValue is not text".into()),
            });
        }
        out.rows.push(row);
    }
    Ok(out)
}

/// The error of a JSON 1.1 error body (empty parts when the body is not one).
pub fn read_error(body: &[u8]) -> ApiError {
    let Ok(v) = json(body) else {
        return ApiError::default();
    };
    let kind = text(v.get("__type")).unwrap_or_default();
    let kind = kind.rsplit('#').next().unwrap_or(&kind);
    let kind = kind.split(':').next().unwrap_or(kind).trim().to_string();
    let message = text(v.get("message").or_else(|| v.get("Message")))
        .unwrap_or_default()
        .chars()
        .take(1000)
        .collect();
    ApiError { kind, message }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers() {
        let t = read_tables(
            br#"{"TableMetadataList":[{"Name":"orders","TableType":"EXTERNAL_TABLE","Columns":[{"Name":"id","Type":"bigint"}],"PartitionKeys":[{"Name":"dt","Type":"string"}]},{"Name":"v","TableType":"VIRTUAL_VIEW"}],"NextToken":"t2"}"#,
            50,
        )
        .unwrap();
        assert_eq!(
            t.items[0].columns,
            [("id".into(), "bigint".into()), ("dt".into(), "string".into())]
        );
        assert!(t.items[1].is_view() && !t.items[0].is_view());
        assert_eq!(t.next.as_deref(), Some("t2"));
        let r = read_results(
            br#"{"ResultSet":{"Rows":[{"Data":[{"VarCharValue":"id"}]},{"Data":[{}]}],"ResultSetMetadata":{"ColumnInfo":[{"Name":"id","Type":"bigint"}]}}}"#,
            10,
        )
        .unwrap();
        assert_eq!(r.rows, [vec![Some("id".to_string())], vec![None]]);
        assert!(r.next.is_none());
        let s = read_status(
            br#"{"QueryExecution":{"Status":{"State":"FAILED","AthenaError":{"ErrorMessage":"TABLE_NOT_FOUND"}}}}"#,
        )
        .unwrap();
        assert_eq!(
            (s.state.as_str(), s.reason.as_deref()),
            ("FAILED", Some("TABLE_NOT_FOUND"))
        );
        let e = read_error(br#"{"__type":"com.amazonaws.athena#InvalidRequestException:x","Message":"bad"}"#);
        assert_eq!(
            (e.kind.as_str(), e.message.as_str()),
            ("InvalidRequestException", "bad")
        );
        assert!(read_started(br#"{"QueryExecutionId":"a b"}"#).is_err());
        assert!(read_catalogs(br#"{"DataCatalogsSummary":[{},{}]}"#, 1).is_err());
    }
}
