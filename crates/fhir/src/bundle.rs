//! Readers of a FHIR server's JSON answers (HL7 FHIR R4, `json.html`): a search's Bundle
//! (`bundle.html`: `entry[].resource`, `entry[].search.mode`, `link[]` with `relation` `next`),
//! the CapabilityStatement of `GET [base]/metadata` (`capabilitystatement.html`:
//! `rest[].resource[].type` and its `interaction[].code`), and an OperationOutcome error body
//! (`operationoutcome.html`: `issue[].diagnostics` or `details.text`). Each reader takes at most a
//! given number of items and never panics on any input (`tests/fuzz_smoke.rs`).
//!
//! A resource becomes a row ([`rows`]): its top-level elements are the columns, in the order they
//! first appear across the resources, an element a resource lacks null; then `<referenceId>`,
//! `<resourceType>/<id>` (Microsoft Learn, *FHIR relationships*). Objects are records, arrays of
//! objects nested tables (Learn's folding examples filter `[category]` and `[coding]` with
//! `Table.MatchesAnyRows`), other arrays lists, numbers whole numbers when they fit 64 bits (else
//! floating point), at most [`MAX_DEPTH`] levels deep. Every column is untyped (`any`): this is
//! the table of a resource type whose StructureDefinition the server does not serve
//! ([`crate::schema`] builds the typed one).
//!
//! Role: read response

use std::collections::HashSet;
use std::sync::Arc;

use bicraft_data::connect::{
    ConnectError, ConnectErrorKind, Lazy, LazyRows, RemoteColumn, RemoteRows, RemoteType, RemoteValue,
};
use serde_json::{Map, Value};

/// Most levels of objects and arrays a resource may nest.
pub const MAX_DEPTH: usize = 64;
/// Most columns of a table (a resource type's, or a nested one).
pub const MAX_COLUMNS: usize = 4096;
/// Most links of a Bundle.
pub const MAX_LINKS: usize = 64;
/// Most warnings of a server kept for a search.
pub const MAX_WARNED: usize = 10;
/// The column of each resource's reference (Learn, *FHIR relationships*).
pub const REFERENCE_ID: &str = "<referenceId>";

/// One page of a search.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    /// The resources the search matched (`search.mode` `match` or none), in order.
    pub resources: Vec<Map<String, Value>>,
    /// The URL of the `next` link, when the Bundle has one.
    pub next: Option<String>,
    /// What the server warns of about the search (an entry of mode `outcome`, its issues of severity `warning` or
    /// worse): a parameter it did not follow, resources left out.
    pub warned: Vec<String>,
}

fn object(data: &[u8]) -> Result<Map<String, Value>, String> {
    match serde_json::from_slice::<Value>(data) {
        Ok(Value::Object(o)) => Ok(o),
        Ok(_) => Err("the answer is not a JSON object".into()),
        Err(e) => Err(format!("the answer is not JSON: {e}")),
    }
}

fn short(s: &str) -> String {
    s.chars().take(80).collect()
}

fn resource_type(o: &Map<String, Value>) -> &str {
    o.get("resourceType").and_then(Value::as_str).unwrap_or("")
}

/// The first issue's text of an OperationOutcome resource.
fn outcome_text(o: &Map<String, Value>) -> Option<String> {
    issue_text(o.get("issue")?.as_array()?.first()?)
}

/// The texts of the issues of an OperationOutcome that are more than information.
fn warnings(o: &Value) -> impl Iterator<Item = String> {
    let issues = o.get("issue").and_then(Value::as_array);
    let heard = |i: &&Value| {
        let severity = i.get("severity").and_then(Value::as_str);
        matches!(severity, Some("warning" | "error" | "fatal"))
    };
    issues.into_iter().flatten().filter(heard).filter_map(issue_text)
}

/// The text of an issue: its diagnostics, else its details' text, else its code.
fn issue_text(issue: &Value) -> Option<String> {
    let text = issue
        .get("diagnostics")
        .and_then(Value::as_str)
        .or_else(|| issue.get("details")?.get("text")?.as_str())
        .or_else(|| issue.get("code")?.as_str())?;
    Some(text.chars().take(300).collect())
}

/// An OperationOutcome error body's first issue (its diagnostics, else its details' text, else
/// its code), when the body is one.
pub fn read_outcome(data: &[u8]) -> Option<String> {
    let o = object(data).ok()?;
    (resource_type(&o) == "OperationOutcome")
        .then(|| outcome_text(&o))
        .flatten()
}

/// One page of a search: a Bundle, at most `max` resources (more is an error saying `more
/// than`), its `next` link.
pub fn read_bundle(data: &[u8], max: usize) -> Result<Page, String> {
    let o = object(data)?;
    match resource_type(&o) {
        "Bundle" => {}
        "OperationOutcome" => {
            return Err(format!(
                "the server answered with an OperationOutcome: {}",
                outcome_text(&o).unwrap_or_default()
            ));
        }
        other => return Err(format!("the answer is a `{}`, not a Bundle", short(other))),
    }
    let next = match o.get("link") {
        None | Some(Value::Null) => None,
        Some(Value::Array(links)) => {
            if links.len() > MAX_LINKS {
                return Err(format!("the Bundle has more than {MAX_LINKS} links"));
            }
            let mut next = None;
            for l in links {
                if l.get("relation").and_then(Value::as_str) != Some("next") {
                    continue;
                }
                match (l.get("url").and_then(Value::as_str), &next) {
                    (Some(u), None) => next = Some(u.to_string()),
                    (Some(_), Some(_)) => return Err("the Bundle has two `next` links".into()),
                    (None, _) => return Err("the Bundle's `next` link has no url".into()),
                }
            }
            next
        }
        Some(_) => return Err("the Bundle's `link` is not an array".into()),
    };
    let entries = match o.get("entry") {
        None | Some(Value::Null) => &[][..],
        Some(Value::Array(a)) => a.as_slice(),
        Some(_) => return Err("the Bundle's `entry` is not an array".into()),
    };
    let mut resources = Vec::new();
    let mut warned = Vec::new();
    for e in entries {
        let mode = e
            .get("search")
            .and_then(|s| s.get("mode"))
            .and_then(Value::as_str);
        if mode == Some("outcome") {
            let said = e.get("resource").into_iter().flat_map(warnings);
            warned.extend(said.take(MAX_WARNED.saturating_sub(warned.len())));
            continue;
        }
        if mode == Some("include") {
            continue;
        }
        let Some(Value::Object(r)) = e.get("resource") else {
            return Err("an entry of the Bundle has no resource".into());
        };
        if resources.len() >= max {
            return Err(format!("more than {max} resources"));
        }
        resources.push(r.clone());
    }
    Ok(Page {
        resources,
        next,
        warned,
    })
}

/// The resource types a CapabilityStatement says the server searches (`rest` of mode `server`,
/// each `resource` whose interactions include `search-type`, or that lists none), in order,
/// without repeats; at most `max` (more is an error saying `more than`).
pub fn read_types(data: &[u8], max: usize) -> Result<Vec<String>, String> {
    let o = object(data)?;
    if resource_type(&o) != "CapabilityStatement" {
        return Err(format!(
            "the answer of /metadata is a `{}`, not a CapabilityStatement",
            short(resource_type(&o))
        ));
    }
    let mut out: Vec<String> = Vec::new();
    let rests = o
        .get("rest")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    for rest in rests {
        if rest
            .get("mode")
            .and_then(Value::as_str)
            .is_some_and(|m| m != "server")
        {
            continue;
        }
        let resources = rest
            .get("resource")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        for r in resources {
            let Some(ty) = r.get("type").and_then(Value::as_str) else {
                continue;
            };
            let searched = match r.get("interaction").and_then(Value::as_array) {
                Some(i) => i
                    .iter()
                    .any(|x| x.get("code").and_then(Value::as_str) == Some("search-type")),
                None => true,
            };
            if !searched || !crate::is_type_name(ty) || out.iter().any(|t| t == ty) {
                continue;
            }
            if out.len() >= max {
                return Err(format!("more than {max} resource types"));
            }
            out.push(ty.to_string());
        }
    }
    Ok(out)
}

/// A nested table read from an array of elements, held in memory.
#[derive(Debug)]
struct Nested(RemoteRows);

impl LazyRows for Nested {
    fn rows(&self, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        if self.0.rows.len() > max_rows {
            return Err(ConnectError::new(
                ConnectErrorKind::Limit,
                format!("FHIR: a nested table has more than {max_rows} rows"),
            ));
        }
        Ok(self.0.clone())
    }
}

fn column(name: String) -> RemoteColumn {
    RemoteColumn {
        name,
        ty: RemoteType::Any,
        comparable: false,
        padded_text: false,
        binary_collation: None,
    }
}

/// The table of `objects`: their keys as columns in first-seen order, each object one row.
fn table(objects: Vec<Map<String, Value>>, depth: usize) -> Result<RemoteRows, String> {
    let mut names: Vec<String> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for o in &objects {
        for k in o.keys() {
            if seen.insert(k.as_str()) {
                if names.len() >= MAX_COLUMNS {
                    return Err(format!("more than {MAX_COLUMNS} elements"));
                }
                names.push(k.clone());
            }
        }
    }
    let mut rows = Vec::with_capacity(objects.len());
    for mut o in objects {
        let mut row = Vec::with_capacity(names.len());
        for n in &names {
            row.push(match o.remove(n) {
                Some(v) => value_at(v, depth)?,
                None => RemoteValue::Null,
            });
        }
        rows.push(row);
    }
    Ok(RemoteRows {
        columns: names.into_iter().map(column).collect(),
        rows,
    })
}

/// A JSON element as an M value.
pub fn value(v: Value) -> Result<RemoteValue, String> {
    value_at(v, 0)
}

/// A JSON element `depth` levels down a resource, as an M value.
pub(crate) fn value_in(v: Value, depth: usize) -> Result<RemoteValue, String> {
    value_at(v, depth)
}

/// A resource's `<referenceId>`: `<resourceType>/<id>`, null when either is missing.
pub(crate) fn reference(r: &Map<String, Value>) -> RemoteValue {
    match (r.get("resourceType"), r.get("id")) {
        (Some(Value::String(t)), Some(Value::String(id))) => RemoteValue::Text(format!("{t}/{id}")),
        _ => RemoteValue::Null,
    }
}

fn value_at(v: Value, depth: usize) -> Result<RemoteValue, String> {
    Ok(match v {
        Value::Null => RemoteValue::Null,
        Value::Bool(b) => RemoteValue::Logical(b),
        Value::Number(n) => match n.as_i64() {
            Some(i) => RemoteValue::Int(i),
            None => n.as_f64().map_or(RemoteValue::Null, RemoteValue::Double),
        },
        Value::String(s) => RemoteValue::Text(s),
        Value::Array(_) | Value::Object(_) if depth >= MAX_DEPTH => {
            return Err(format!(
                "a resource nests elements more than {MAX_DEPTH} levels deep"
            ));
        }
        Value::Array(a) if !a.is_empty() && a.iter().all(Value::is_object) => {
            let objects = a
                .into_iter()
                .filter_map(|x| match x {
                    Value::Object(o) => Some(o),
                    _ => None,
                })
                .collect();
            RemoteValue::Rows(Lazy(Arc::new(Nested(table(objects, depth.saturating_add(1))?))))
        }
        Value::Array(a) => RemoteValue::List(
            a.into_iter()
                .map(|x| value_at(x, depth.saturating_add(1)))
                .collect::<Result<_, _>>()?,
        ),
        Value::Object(o) => RemoteValue::Record(
            o.into_iter()
                .map(|(k, x)| Ok((k, value_at(x, depth.saturating_add(1))?)))
                .collect::<Result<_, String>>()?,
        ),
    })
}

/// The table of a search's resources: their top-level elements, then [`REFERENCE_ID`].
pub fn rows(resources: Vec<Map<String, Value>>) -> Result<RemoteRows, String> {
    let ids: Vec<RemoteValue> = resources.iter().map(reference).collect();
    let mut t = table(resources, 1)?;
    if t.columns.iter().any(|c| c.name == REFERENCE_ID) {
        return Err(format!("a resource has an element named `{REFERENCE_ID}`"));
    }
    t.columns.push(RemoteColumn {
        ty: RemoteType::Text,
        ..column(REFERENCE_ID.to_string())
    });
    for (row, id) in t.rows.iter_mut().zip(ids) {
        row.push(id);
    }
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bundles_capabilities_and_outcomes() {
        let b = json!({"resourceType": "Bundle", "type": "searchset",
        "link": [{"relation": "self", "url": "s"}, {"relation": "next", "url": "n"}],
        "entry": [
            {"resource": {"resourceType": "Patient", "id": "1"}, "search": {"mode": "match"}},
            {"resource": {"resourceType": "Organization", "id": "o"}, "search": {"mode": "include"}},
            {"resource": {"resourceType": "Patient", "id": "2"}}
        ]})
        .to_string();
        let p = read_bundle(b.as_bytes(), 10).unwrap();
        assert_eq!((p.resources.len(), p.next.as_deref()), (2, Some("n")));
        assert!(read_bundle(b.as_bytes(), 1).unwrap_err().contains("more than"));
        let oo = br#"{"resourceType":"OperationOutcome","issue":[{"severity":"error","code":"invalid","diagnostics":"bad param"}]}"#;
        assert!(read_bundle(oo, 10).unwrap_err().contains("bad param"));
        assert_eq!(read_outcome(oo).as_deref(), Some("bad param"));
        assert_eq!(read_outcome(b"<html>"), None);
        let cs = json!({"resourceType": "CapabilityStatement", "rest": [{"mode": "server", "resource": [
            {"type": "Patient", "interaction": [{"code": "read"}, {"code": "search-type"}]},
            {"type": "Binary", "interaction": [{"code": "read"}]},
            {"type": "Observation"},
            {"type": "Patient"}
        ]}]})
        .to_string();
        assert_eq!(read_types(cs.as_bytes(), 10).unwrap(), ["Patient", "Observation"]);
        assert!(read_types(cs.as_bytes(), 1).is_err());
    }

    #[test]
    fn resources_become_rows_with_nested_values() {
        let p1 = json!({"resourceType": "Patient", "id": "1", "gender": "female",
            "name": [{"family": "Doe", "given": ["Ann", "B"]}], "meta": {"versionId": "2"}});
        let p2 =
            json!({"resourceType": "Patient", "id": "2", "deceasedBoolean": true, "multipleBirthInteger": 2});
        let objs = [p1, p2]
            .into_iter()
            .filter_map(|v| v.as_object().cloned())
            .collect();
        let t = rows(objs).unwrap();
        let names: Vec<&str> = t.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "resourceType",
                "id",
                "gender",
                "name",
                "meta",
                "deceasedBoolean",
                "multipleBirthInteger",
                REFERENCE_ID
            ]
        );
        assert_eq!(t.rows[1][2], RemoteValue::Null);
        assert_eq!(t.rows[1][6], RemoteValue::Int(2));
        assert_eq!(t.rows[0][7], RemoteValue::Text("Patient/1".into()));
        assert!(matches!(&t.rows[0][4], RemoteValue::Record(f) if f.len() == 1));
        let RemoteValue::Rows(name) = &t.rows[0][3] else {
            panic!("{:?}", t.rows[0][3])
        };
        let name = name.0.rows(10).unwrap();
        assert_eq!(name.columns.len(), 2);
        assert_eq!(
            name.rows[0][1],
            RemoteValue::List(vec![
                RemoteValue::Text("Ann".into()),
                RemoteValue::Text("B".into())
            ])
        );
        let mut deep = json!(1);
        for _ in 0..=MAX_DEPTH {
            deep = json!({"x": deep});
        }
        assert!(value(deep).is_err());
    }
}
