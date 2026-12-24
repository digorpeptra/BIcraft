//! Power BI data source files (`.pbids`): the M query a connection starts, and the connection a
//! model's source call is written as (`source.export_pbids`).
//!
//! Role: convert connector (desktop-compatible)
//!
//! The layout and the protocols come from Microsoft Learn, "Data sources in Power BI Desktop"
//! (*Use PBIDS files to get data*), which refers to the Azure Data Catalog "Data source
//! reference specification" for the other protocols and their address fields
//! (docs/formats/import-sources.md). What a connection holds beyond them is listed to the
//! caller (`unread.rs`), never dropped in silence.

use serde_json::{Map, Value, json};
use std::path::PathBuf;

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};
use crate::unread::Unread;

/// Protocols whose query is one function over the address's text fields, in order: the
/// function, then each field and whether it is required.
type Simple = (&'static str, &'static str, &'static [(&'static str, bool)]);
const SIMPLE: &[Simple] = &[
    ("folder", "Folder.Files", &[("path", true)]),
    ("odata", "OData.Feed", &[("url", true)]),
    ("http", "Web.Contents", &[("url", true)]),
    ("webhdfs", "Hdfs.Files", &[("url", true)]),
    ("mysql", "MySQL.Database", &[("server", true), ("database", true)]),
    (
        "postgresql",
        "PostgreSQL.Database",
        &[("server", true), ("database", true)],
    ),
    ("db2", "DB2.Database", &[("server", true), ("database", true)]),
    (
        "sybase",
        "Sybase.Database",
        &[("server", true), ("database", true)],
    ),
    ("oracle", "Oracle.Database", &[("server", true)]),
    ("teradata", "Teradata.Database", &[("server", true)]),
    ("sap-hana-sql", "SapHana.Database", &[("server", true)]),
    (
        "sap-bw-olap",
        "SapBusinessWarehouse.Cubes",
        &[("server", true), ("systemNumber", true), ("clientId", true)],
    ),
    ("salesforce-com", "Salesforce.Data", &[("loginServer", false)]),
    (
        "document-db",
        "DocumentDB.Contents",
        &[("url", true), ("database", false), ("collection", false)],
    ),
];

/// Every protocol read, for the message that refuses another.
const PROTOCOLS: &str = "tds, analysis-services, folder, file, odata, http, sharepoint-list, \
                         powerbi-dataflows, mysql, postgresql, oracle, db2, sybase, teradata, \
                         sap-hana-sql, sap-bw-olap, salesforce-com, document-db, webhdfs, \
                         azure-blobs, azure-tables";

/// An M text literal.
pub(crate) fn lit(s: &str) -> String {
    bicraft_data::m::sources::text_literal(s)
}

/// The JSON of a data source file. The published examples hold a comma after the last field of
/// an object, which JSON does not allow and Desktop reads: when the text is not JSON, it is read
/// again without the commas before a closing bracket.
pub(crate) fn parse(text: &str) -> Result<Value, String> {
    let text = text.trim_start_matches('\u{feff}');
    let strict = match serde_json::from_str(text) {
        Ok(v) => return Ok(v),
        Err(e) => e,
    };
    let mut out = String::with_capacity(text.len());
    let (mut quoted, mut escaped) = (false, false);
    for (i, c) in text.char_indices() {
        if quoted {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => quoted = false,
                _ => {}
            }
        } else if c == '"' {
            quoted = true;
        } else if c == ',' {
            let rest = text.get(i.saturating_add(1)..).unwrap_or_default();
            // whitespace is looked over at most this far, so a run of commas stays linear
            let next = rest.chars().take(4096).find(|c| !c.is_whitespace());
            if matches!(next, Some('}' | ']')) {
                continue;
            }
        }
        out.push(c);
    }
    serde_json::from_str(&out).map_err(|_| format!("the .pbids file: {strict}"))
}

/// The M query of one connection's `details`; `at` names it in `unread`.
pub(crate) fn query(details: &Value, i: usize, at: &str, unread: &mut Unread) -> Result<String, String> {
    let n = i.saturating_add(1);
    let protocol = details
        .get("protocol")
        .and_then(Value::as_str)
        .ok_or(format!("connection {n}: no `details.protocol`"))?;
    let empty = Map::new();
    let address = details
        .get("address")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let field = |k: &str| address.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
    let need = |k: &str| field(k).ok_or(format!("connection {n} ({protocol}): no `address.{k}`"));
    let native = details
        .get("query")
        .and_then(Value::as_str)
        .filter(|q| !q.trim().is_empty());
    let lower = protocol.to_ascii_lowercase();
    // the address fields the query uses
    let mut used: Vec<&str> = Vec::new();
    let mut query_used = false;
    let mut m = match lower.as_str() {
        "tds" => {
            let server = need("server")?;
            used.extend(["server", "database"]);
            match (field("database"), native) {
                (Some(db), Some(q)) => {
                    query_used = true;
                    format!("Sql.Database({}, {}, [Query = {}])", lit(server), lit(db), lit(q))
                }
                (Some(db), None) => format!("Sql.Database({}, {})", lit(server), lit(db)),
                (None, _) => format!("Sql.Databases({})", lit(server)),
            }
        }
        "analysis-services" => {
            let server = need("server")?;
            used.extend(["server", "database"]);
            match field("database") {
                Some(db) => format!("AnalysisServices.Database({}, {})", lit(server), lit(db)),
                None => format!("AnalysisServices.Databases({})", lit(server)),
            }
        }
        "file" => {
            used.push("path");
            crate::readers::file_query(need("path")?)
        }
        "sharepoint-list" => {
            used.push("url");
            format!("SharePoint.Tables({}, [ApiVersion = 15])", lit(need("url")?))
        }
        "azure-blobs" | "azure-tables" => {
            let account = need("account")?;
            used.extend(["account", "domain"]);
            let place = match field("domain") {
                Some(d) if !account.contains("://") => format!("https://{account}.{d}"),
                _ => account.to_string(),
            };
            if lower == "azure-blobs" {
                match field("container") {
                    Some(c) => {
                        used.push("container");
                        format!(
                            "let\n    Source = AzureStorage.Blobs({}),\n    Container = Source{{[Name = {}]}}[Data]\nin\n    Container",
                            lit(&place),
                            lit(c)
                        )
                    }
                    None => format!("AzureStorage.Blobs({})", lit(&place)),
                }
            } else {
                format!("AzureStorage.Tables({})", lit(&place))
            }
        }
        "powerbi-dataflows" => {
            let mut steps = vec!["Source = PowerBI.Dataflows(null)".to_string()];
            let mut last = "Source";
            for (key, id, step) in [
                ("workspace", "workspaceId", "Workspace"),
                ("dataflow", "dataflowId", "Dataflow"),
                ("entity", "entity", "Entity"),
            ] {
                let value = if key == "workspace" {
                    Some(need(key)?)
                } else {
                    field(key)
                };
                // an entity is named inside a dataflow: without it, the entity is not used
                let Some(value) = value else { break };
                used.push(key);
                steps.push(format!("{step} = {last}{{[{id} = {}]}}[Data]", lit(value)));
                last = step;
            }
            format!("let\n    {}\nin\n    {last}", steps.join(",\n    "))
        }
        other => {
            let Some((_, function, fields)) = SIMPLE.iter().find(|(p, _, _)| *p == other) else {
                return Err(format!(
                    "connection {n}: protocol `{protocol}` is not read ({PROTOCOLS})"
                ));
            };
            let mut args = Vec::new();
            for (k, required) in *fields {
                let value = if *required { Some(need(k)?) } else { field(k) };
                let Some(value) = value else { break };
                used.push(k);
                args.push(lit(value));
            }
            format!("{function}({})", args.join(", "))
        }
    };
    // a table named by its schema and object, as the source reference specification has them
    if matches!(lower.as_str(), "tds" | "postgresql" | "oracle" | "db2" | "sybase")
        && !query_used
        && (field("database").is_some() || lower == "oracle")
        && let (Some(schema), Some(object)) = (field("schema"), field("object"))
    {
        used.extend(["schema", "object"]);
        m = format!(
            "let\n    Source = {m},\n    Item = Source{{[Schema = {}, Item = {}]}}[Data]\nin\n    Item",
            lit(schema),
            lit(object)
        );
    }
    unread.object(&format!("{at}.address"), address, &used);
    let known: &[&str] = if query_used {
        &["protocol", "address", "query"]
    } else {
        &["protocol", "address"]
    };
    if let Some(d) = details.as_object() {
        unread.object(at, d, known);
    }
    Ok(m)
}

// ---------------------------------------------------------------------------------------------
// source.export_pbids
// ---------------------------------------------------------------------------------------------

/// The protocol a source function is written as.
fn protocol_of(function: &str) -> Option<&'static str> {
    Some(match function {
        "Sql.Database" | "Sql.Databases" => "tds",
        "AnalysisServices.Database" | "AnalysisServices.Databases" => "analysis-services",
        "Folder.Files" | "Folder.Contents" => "folder",
        "File.Contents" => "file",
        "SharePoint.Tables" => "sharepoint-list",
        "Web.Contents" => "http",
        other => SIMPLE.iter().find(|(_, f, _)| *f == other).map(|(p, _, _)| *p)?,
    })
}

/// A source call (as `sources.list` gives it) as a connection's `details`; `None` for a function
/// without a protocol, an error for an argument without a fixed value.
fn details_of(call: &Value) -> Option<Result<Value, String>> {
    let function = call.get("function").and_then(Value::as_str)?;
    let protocol = protocol_of(function)?;
    let mut address = Map::new();
    let args = call.get("arguments").and_then(Value::as_array)?;
    if args.is_empty() {
        return Some(Err(format!("{function} names no source")));
    }
    for a in args {
        let role = a.get("role").and_then(Value::as_str).unwrap_or_default();
        let key = if role == "folder" { "path" } else { role };
        let Some(value) = a.get("value").and_then(Value::as_str).filter(|v| !v.is_empty()) else {
            return Some(Err(format!(
                "the {role} of {function} is computed: a .pbids names a fixed one"
            )));
        };
        address.insert(key.to_string(), json!(value));
    }
    Some(Ok(json!({"protocol": protocol, "address": address})))
}

/// `source.export_pbids {path, query?, mode?, overwrite?}`: the connection of a query of the
/// model as a data source file. It holds no credential: the format has no place for one.
pub(crate) fn export(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["path", "query", "mode", "overwrite"])?;
    let path = PathBuf::from(str_param(p, "path")?);
    if !path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pbids"))
    {
        return Err("`path` must be a .pbids file".into());
    }
    let overwrite = opt_bool(p, "overwrite")?.unwrap_or(false);
    let only = opt_str(p, "query")?;
    let mode = match opt_str(p, "mode")? {
        None => None,
        Some(m) if m.eq_ignore_ascii_case("import") => Some("Import"),
        Some(m) if m.eq_ignore_ascii_case("directquery") => Some("DirectQuery"),
        Some(m) => {
            return Err(format!("`mode` must be Import or DirectQuery, not `{m}`"));
        }
    };
    let listed = crate::sources::sources_list(s, &json!({}))?;
    let mut found: Vec<(String, Value)> = Vec::new();
    let mut refused: Vec<String> = Vec::new();
    let mut named = false;
    for call in listed
        .get("sources")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let object = call.get("object");
        let name = ["table", "name"]
            .iter()
            .find_map(|k| object?.get(*k)?.as_str())
            .unwrap_or_default();
        if only.is_some_and(|o| !o.eq_ignore_ascii_case(name)) {
            continue;
        }
        named = true;
        match details_of(call) {
            Some(Ok(d)) if !found.iter().any(|(_, x)| *x == d) => found.push((name.to_string(), d)),
            Some(Err(e)) => refused.push(e),
            _ => {}
        }
    }
    if let Some(o) = only
        && !named
    {
        return Err(format!(
            "the model has no query named `{o}` that reads a data source"
        ));
    }
    let details = match found.as_slice() {
        [(_, d)] => d.clone(),
        [] => {
            return Err(match refused.first() {
                Some(e) => e.clone(),
                None => format!("no source here can be written as a .pbids (protocols: {PROTOCOLS})"),
            });
        }
        many => {
            let names: Vec<&str> = many.iter().map(|(n, _)| n.as_str()).take(20).collect();
            return Err(format!(
                "a .pbids file holds one data source and there are {}: pass `query`, a query that reads one ({})",
                many.len(),
                names.join(", ")
            ));
        }
    };
    let mut connection = Map::new();
    connection.insert("details".into(), details.clone());
    connection.insert("options".into(), json!({}));
    if let Some(m) = mode {
        connection.insert("mode".into(), json!(m));
    }
    let doc = json!({"version": "0.1", "connections": [connection]});
    let text = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?;
    crate::m_export::write_new_file(&path, text.as_bytes(), overwrite)?;
    let mut notes = Vec::new();
    if mode.is_none() {
        notes.push("no `mode`: Power BI Desktop asks for Import or DirectQuery".to_string());
    }
    Ok(json!({
        "path": path.display().to_string(),
        "bytes": text.len(),
        "protocol": details.get("protocol"),
        "mode": mode,
        "notes": notes,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commas_before_a_closing_bracket_are_read_and_text_is_kept() {
        let v = parse(r#"{"a": ["x,]", "\",}",], "b": {"c": 1, } , }"#).unwrap();
        assert_eq!(v, json!({"a": ["x,]", "\",}"], "b": {"c": 1}}));
        assert!(parse(r#"{"a": 1,, }"#).is_err());
        assert!(parse(&",".repeat(200_000)).is_err());
    }
}
