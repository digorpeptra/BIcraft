//! `query.export_template`: the model's Power Query project as a Power Query template (`.pqt`),
//! the file Power Query's Export template writes (Microsoft Learn, "Power Query template": the
//! script and its metadata, no connection and no credential).
//!
//! Role: export m-expression (desktop-compatible)
//!
//! The parts and what their layout rests on are in docs/formats/import-sources.md: the section
//! document is the M language's own, the queries' metadata has the fields Learn describes for a
//! Dataflow's `queryMetadata.json`. No template Power Query wrote was compared.

use std::path::{Path, PathBuf};

use bicraft_model::SemanticModel;
use serde_json::{Map, Value, json};

use crate::Session;
use crate::mquery::is_m;
use crate::params::{allow, opt_bool, opt_str, str_param};

const CONTENT_TYPES: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"json\" ContentType=\"application/json\" /><Default Extension=\"pq\" ContentType=\"application/x-ms-m\" /></Types>";

/// Writes a new file through a temporary sibling and a rename; an existing one only with
/// `overwrite`.
pub(crate) fn write_new_file(path: &Path, bytes: &[u8], overwrite: bool) -> Result<(), String> {
    if path.is_dir() {
        return Err(format!("{} is a folder", path.display()));
    }
    if path.exists() && !overwrite {
        return Err(format!(
            "{} exists (pass overwrite: true to replace it)",
            path.display()
        ));
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| format!("{}: not a file path", path.display()))?;
    let tmp = path.with_file_name(format!("{name}.bicraft-tmp"));
    std::fs::write(&tmp, bytes)
        .and_then(|()| std::fs::rename(&tmp, path))
        .map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("{}: {e}", path.display())
        })
}

/// A query name as a section member (`Sales`, `#"My query"`).
fn member_name(name: &str) -> String {
    if name.contains("#(") || name.chars().any(char::is_control) {
        // the quoted identifier takes the escapes of a text literal
        return format!("#{}", bicraft_data::m::sources::text_literal(name));
    }
    bicraft_data::m::identifier(name)
}

/// One query of the project.
struct Query<'a> {
    name: &'a str,
    m: &'a str,
    description: Option<&'a str>,
    group: Option<&'a str>,
    hidden: bool,
    load: bool,
}

/// The model's M queries; `skipped` gets the tables that hold more than one M partition (a
/// template's query is one expression).
fn queries<'a>(m: &'a SemanticModel, skipped: &mut Vec<String>) -> Vec<Query<'a>> {
    let mut out = Vec::new();
    for t in &m.tables {
        let mut parts = t.partitions.iter().filter(|p| is_m(&p.source_type));
        let Some((p, e)) = parts.next().and_then(|p| Some((p, p.expression.as_deref()?))) else {
            continue;
        };
        if parts.next().is_some() {
            skipped.push(t.name.clone());
        }
        out.push(Query {
            name: &t.name,
            m: e,
            description: t.description.as_deref(),
            group: p.extra.get("queryGroup").and_then(Value::as_str),
            hidden: t.is_hidden,
            load: true,
        });
    }
    for e in m.expressions.iter().filter(|e| is_m(&e.kind)) {
        out.push(Query {
            name: &e.name,
            m: &e.expression,
            description: e.description.as_deref(),
            group: e.extra.get("queryGroup").and_then(Value::as_str),
            hidden: false,
            load: false,
        });
    }
    out
}

/// The template's bytes, how many queries it holds and what was left out.
pub(crate) fn template_bytes(
    m: &SemanticModel,
    name: &str,
    description: &str,
) -> Result<(Vec<u8>, usize, Vec<String>), String> {
    let mut partitioned = Vec::new();
    let list = queries(m, &mut partitioned);
    if list.is_empty() {
        return Err("the model has no Power Query (M) query to export".into());
    }
    let mut doc = String::from("section Section1;\r\n");
    let mut meta = Map::new();
    // the groups by path, each with an id its subgroups and queries name
    let groups = crate::query_groups::groups(m);
    let mut ids: Vec<(String, String)> = Vec::new();
    for g in &groups {
        if let Some(f) = g.get("folder").and_then(Value::as_str) {
            ids.push((f.to_lowercase(), crate::edit::new_guid()));
        }
    }
    let id_of = |folder: &str| {
        let f = folder.to_lowercase();
        ids.iter().find(|(k, _)| *k == f).map(|(_, id)| id.clone())
    };
    for q in &list {
        doc.push_str("\r\n");
        if let Some(d) = q.description.filter(|d| !d.is_empty()) {
            doc.push_str(&format!(
                "[Description = {}]\r\n",
                bicraft_data::m::sources::text_literal(d)
            ));
        }
        doc.push_str(&format!("shared {} = {};\r\n", member_name(q.name), q.m.trim()));
        let mut entry = Map::new();
        entry.insert("queryId".into(), json!(crate::edit::new_guid()));
        entry.insert("queryName".into(), json!(q.name));
        if let Some(id) = q.group.and_then(id_of) {
            entry.insert("queryGroupId".into(), json!(id));
        }
        entry.insert("isHidden".into(), json!(q.hidden));
        entry.insert("loadEnabled".into(), json!(q.load));
        meta.insert(q.name.to_string(), Value::Object(entry));
    }
    // what is written reads back as the same queries: M with a stray `;` would split
    let limits = bicraft_data::Limits::default();
    let (_, members) = bicraft_data::m::scan::section_members(&doc, &limits)
        .map_err(|e| format!("a query's M does not read, so no template can hold it: {e}"))?;
    let same = members.len() == list.len()
        && members
            .iter()
            .zip(&list)
            .all(|(a, b)| a.name == b.name && a.expression == b.m.trim());
    if !same {
        return Err("a query's M does not stand as one section member (a `;` outside text?)".into());
    }
    let query_groups: Vec<Value> = groups
        .iter()
        .enumerate()
        .filter_map(|(i, g)| {
            let folder = g.get("folder").and_then(Value::as_str)?;
            let (parent, leaf) = match folder.rsplit_once('\\') {
                Some((p, l)) => (id_of(p), l),
                None => (None, folder),
            };
            Some(
                json!({"id": id_of(folder), "name": leaf, "description": g.get("description"),
                "parentId": parent, "order": i}),
            )
        })
        .collect();
    let metadata = json!({
        "name": name,
        "documentLocale": m.culture.as_deref().unwrap_or("en-US"),
        "queryGroups": query_groups,
        "queriesMetadata": meta,
        "fastCombine": m.extra.get("dataAccessOptions").and_then(|o| o.get("fastCombine"))
            .and_then(Value::as_bool).unwrap_or(false),
    });
    let about = json!({"Name": name, "Description": description, "Version": "1.0.0.0"});
    let text = |v: &Value| serde_json::to_string_pretty(v).map_err(|e| e.to_string());
    let mut pkg = bicraft_opc::Package::default();
    pkg.put("[Content_Types].xml", CONTENT_TYPES.as_bytes().to_vec(), false);
    pkg.put("Metadata.json", text(&about)?.into_bytes(), false);
    pkg.put("MashupDocument.pq", doc.into_bytes(), false);
    pkg.put("MashupMetadata.json", text(&metadata)?.into_bytes(), false);
    let bytes = pkg.to_bytes().map_err(|e| e.to_string())?;
    let mut notes: Vec<String> = partitioned
        .iter()
        .take(20)
        .map(|t| format!("table `{t}` has several partitions: the template holds the first one's query"))
        .collect();
    notes.push(
        "written from the public descriptions of the format; not compared with a template Power Query wrote"
            .into(),
    );
    Ok((bytes, list.len(), notes))
}

/// `query.export_template {path, name?, description?, overwrite?}`.
pub(crate) fn export_template(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["path", "name", "description", "overwrite"])?;
    let path = PathBuf::from(str_param(p, "path")?);
    if !path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pqt"))
    {
        return Err("`path` must be a .pqt file".into());
    }
    let overwrite = opt_bool(p, "overwrite")?.unwrap_or(false);
    let m = crate::commands::model(s)?;
    let name = match opt_str(p, "name")?.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => n.to_string(),
        None => path
            .file_stem()
            .and_then(|n| n.to_str())
            .unwrap_or("Template")
            .to_string(),
    };
    let description = opt_str(p, "description")?.unwrap_or_default();
    let (bytes, queries, notes) = template_bytes(m, &name, description)?;
    write_new_file(&path, &bytes, overwrite)?;
    Ok(json!({
        "path": path.display().to_string(),
        "bytes": bytes.len(),
        "name": name,
        "queries": queries,
        "notes": notes,
    }))
}
