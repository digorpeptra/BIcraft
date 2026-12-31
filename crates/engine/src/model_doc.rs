//! `model.document` (G148): a data dictionary of the open model, written as Markdown (one file,
//! or a folder with a file per table), one self-contained HTML file, or an XLSX workbook with a
//! sheet per kind of object.
//!
//! Role: export model html excel
//!
//! What it holds: the model's properties; each table with its description, kind, storage mode,
//! row count when the stored data gives one (`model.storage_stats`) and its source (the
//! partitions' Power Query or DAX); its columns (type, format, description, display folder,
//! hidden, sort-by, data category, a calculated column's DAX), measures (DAX, format string,
//! description, display folder), hierarchies and calculation group; the relationships
//! (cardinality, cross-filter direction, active), roles (permission, row filters; members are
//! counted, never named), perspectives, translations, and the shared queries and parameters.
//! With `include_usage`, each object says where it is used, from the same graph as
//! `model.usage` (`usage::direct_usages`): visuals, filters, bookmarks, row filters, other DAX,
//! relationships, hierarchies, sort-by columns and the rest.
//!
//! The objects come out in the model's order, read through `model.get`'s shapes
//! (`model_get::model_full`). The output depends only on the model, the report and the
//! parameters: no time, file path or user name is written, lines end with `\n`, and the XLSX
//! package has fixed timestamps, so the same model gives the same bytes on every platform.
//! `m_source: "redact"` shows of each query its shape alone, and replaces the connection values recognised
//! in the rest of the model (`redact::redact_model`); `"omit"` leaves the Power Query text out. Long texts are cut
//! ([`MAX_TEXT`], [`XLSX_CELL`]) and an object lists at most [`MAX_USAGES`] usages.

use std::collections::HashMap;
use std::path::PathBuf;

use serde_json::{Value, json};

use crate::Session;
use crate::commands::model;
use crate::export_data::{ViewExport, deliver, out_param, write_file};
use crate::model_doc_render as render;
use crate::params::{allow, opt_bool, opt_str};

/// The formats `format` takes.
pub(crate) const FORMATS: &[&str] = &["markdown", "html", "xlsx"];
/// What `m_source` takes.
pub(crate) const M_SOURCES: &[&str] = &["full", "redact", "omit"];
/// Most characters of one expression or description written (Markdown, HTML).
pub(crate) const MAX_TEXT: usize = 100_000;
/// Most characters of one XLSX cell (the format's limit is 32,767).
pub(crate) const XLSX_CELL: usize = 32_000;
/// Most usages listed for one object (the count says how many there are).
pub(crate) const MAX_USAGES: usize = 100;
/// Most bytes of a whole document.
const MAX_DOC_BYTES: usize = 512 << 20;

/// A partition's source.
pub(crate) struct Source {
    pub name: String,
    /// `m`, `calculated`, … as the model stores it.
    pub source_type: String,
    pub mode: String,
    /// `None`: no text, or left out (`m_source: "omit"`).
    pub text: Option<String>,
}

pub(crate) struct ColumnDoc {
    pub name: String,
    pub kind: String,
    pub data_type: String,
    pub format: String,
    pub folder: String,
    pub hidden: bool,
    pub sort_by: String,
    pub category: String,
    pub description: String,
    pub expression: String,
    pub used_by: Vec<String>,
}

pub(crate) struct MeasureDoc {
    pub name: String,
    pub expression: String,
    pub format: String,
    /// The dynamic format string's DAX.
    pub format_expression: String,
    pub folder: String,
    pub hidden: bool,
    pub description: String,
    pub used_by: Vec<String>,
}

pub(crate) struct HierarchyDoc {
    pub name: String,
    pub levels: Vec<String>,
    pub hidden: bool,
    pub folder: String,
    pub description: String,
}

pub(crate) struct ItemDoc {
    pub name: String,
    pub ordinal: String,
    pub expression: String,
    pub format_expression: String,
    pub description: String,
}

pub(crate) struct CalcGroupDoc {
    pub precedence: String,
    pub description: String,
    pub items: Vec<ItemDoc>,
}

pub(crate) struct TableDoc {
    pub name: String,
    pub kind: String,
    pub description: String,
    pub hidden: bool,
    pub category: String,
    pub storage_mode: String,
    pub rows: Option<u64>,
    pub sources: Vec<Source>,
    pub columns: Vec<ColumnDoc>,
    pub measures: Vec<MeasureDoc>,
    pub hierarchies: Vec<HierarchyDoc>,
    pub calc_group: Option<CalcGroupDoc>,
    pub used_by: Vec<String>,
}

pub(crate) struct RelationshipDoc {
    pub name: String,
    pub from: String,
    pub to: String,
    pub cardinality: String,
    pub direction: String,
    pub active: bool,
}

pub(crate) struct RoleDoc {
    pub name: String,
    pub description: String,
    pub permission: String,
    pub members: usize,
    /// (table, row filter DAX)
    pub filters: Vec<(String, String)>,
}

pub(crate) struct PerspectiveDoc {
    pub name: String,
    pub description: String,
    /// (table, kind of member, member): kind `table` for a whole table.
    pub members: Vec<(String, String, String)>,
}

pub(crate) struct TranslationDoc {
    pub culture: String,
    pub object: String,
    pub property: String,
    pub value: String,
}

pub(crate) struct ExpressionDoc {
    pub name: String,
    pub kind: String,
    pub expression: Option<String>,
    pub description: String,
    pub used_by: Vec<String>,
}

/// The document, before it is written in a format.
pub(crate) struct Doc {
    pub name: String,
    /// (property, value) of the model.
    pub properties: Vec<(String, String)>,
    pub description: String,
    pub tables: Vec<TableDoc>,
    pub relationships: Vec<RelationshipDoc>,
    pub roles: Vec<RoleDoc>,
    pub perspectives: Vec<PerspectiveDoc>,
    /// (culture, number of translations)
    pub cultures: Vec<(String, usize)>,
    pub translations: Vec<TranslationDoc>,
    pub expressions: Vec<ExpressionDoc>,
    pub usage: bool,
    /// Notes the document states (Power Query text left out or redacted, hidden objects left out).
    pub notes: Vec<String>,
}

/// A JSON value as text: strings as they are, numbers and booleans written, null empty.
fn text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "yes" } else { "no" }.into(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

fn field(v: &Value, k: &str) -> String {
    v.get(k).map(text).unwrap_or_default()
}

fn flag(v: &Value, k: &str) -> bool {
    v.get(k).and_then(Value::as_bool).unwrap_or(false)
}

fn list<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v.get(k).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

/// A usage of `model.usage` as one line: its kind, then its other properties in their order
/// (the open file's report label is left out).
fn usage_line(u: &Value) -> String {
    let Some(o) = u.as_object() else {
        return text(u);
    };
    let kind = o.get("kind").map(text).unwrap_or_default();
    let mut parts = Vec::new();
    for (k, v) in o {
        if k == "kind" || (k == "report" && v.as_str() == Some(crate::usage::OPEN_REPORT)) {
            continue;
        }
        if matches!(v, Value::String(_) | Value::Number(_) | Value::Bool(_)) {
            parts.push(format!("{} {}", k.replace('_', " "), text(v)));
        }
    }
    if parts.is_empty() {
        kind
    } else {
        format!("{kind}: {}", parts.join(", "))
    }
}

type UsageKey = (String, String, String);

fn usage_key(kind: &str, table: &str, name: &str) -> UsageKey {
    (kind.to_string(), table.to_lowercase(), name.to_lowercase())
}

/// Every object's usages as lines, by (kind, table, name) lower case; and the warnings.
/// Usage lines by object, and the warnings.
type Usages = (HashMap<UsageKey, Vec<String>>, Vec<String>);

fn usages(s: &Session, p: &Value) -> Result<Usages, String> {
    let (all, warnings) = crate::usage::direct_usages(s, p)?;
    let mut out = HashMap::new();
    for (object, list) in all {
        let kind = field(&object, "kind");
        let name = field(&object, "name");
        let table = match kind.as_str() {
            "table" => name.clone(),
            _ => field(&object, "table"),
        };
        let mut lines: Vec<String> = list.iter().map(usage_line).collect();
        lines.dedup();
        out.insert(usage_key(&kind, &table, &name), lines);
    }
    Ok((out, warnings))
}

/// Row counts by lower-case table name, when the session has stored data.
fn row_counts(s: &Session) -> HashMap<String, u64> {
    let Ok(v) = crate::storage_stats::storage_stats(s, &json!({"columns": false})) else {
        return HashMap::new();
    };
    list(&v, "tables")
        .iter()
        .filter_map(|t| Some((field(t, "name").to_lowercase(), t.get("rows")?.as_u64()?)))
        .collect()
}

/// A translation's object (`{table, column}`, …) as `table Sales › column Amount`.
fn object_path(o: &Value) -> String {
    const ORDER: &[&str] = &[
        "model",
        "table",
        "column",
        "measure",
        "hierarchy",
        "level",
        "perspective",
        "role",
        "expression",
    ];
    let Some(map) = o.as_object() else {
        return text(o);
    };
    let mut parts: Vec<String> = ORDER
        .iter()
        .filter_map(|k| map.get(*k).map(|v| format!("{k} {}", text(v))))
        .collect();
    for (k, v) in map {
        if !ORDER.contains(&k.as_str()) {
            parts.push(format!("{k} {}", text(v)));
        }
    }
    parts.join(" › ")
}

/// What `model.document` was asked for.
pub(crate) struct Options {
    pub usage: bool,
    pub hidden: bool,
    pub m_source: &'static str,
    /// The other reports whose usage is listed (`{reports}`, as `model.usage` takes them).
    pub reports: Value,
}

/// The document of the session's model.
pub(crate) fn build(s: &Session, o: &Options) -> Result<(Doc, Vec<String>), String> {
    let source_model = model(s)?;
    let redacted;
    let m = if o.m_source == "redact" {
        redacted = crate::redact::redact_model(source_model)?;
        &redacted
    } else {
        source_model
    };
    let full = crate::model_get::model_full(m);
    let (used, warnings) = if o.usage {
        usages(s, &o.reports)?
    } else {
        (HashMap::new(), Vec::new())
    };
    let used_by = |kind: &str, table: &str, name: &str| -> Vec<String> {
        used.get(&usage_key(kind, table, name))
            .cloned()
            .unwrap_or_default()
    };
    let rows = row_counts(s);
    let default_mode = match field(&full, "default_mode") {
        d if d.is_empty() => "import".to_string(),
        d => d,
    };
    let keep = |v: &Value| o.hidden || !flag(v, "hidden");

    let mut tables = Vec::new();
    for t in list(&full, "tables").iter().filter(|t| keep(t)) {
        let name = field(t, "name");
        let sources: Vec<Source> = list(t, "partitions")
            .iter()
            .map(|p| {
                let source_type = field(p, "source_type");
                // (a query in the source's own language too)
                let is_m = crate::mquery::is_m(&source_type) || source_type.eq_ignore_ascii_case("query");
                let body = field(p, "expression");
                Source {
                    name: field(p, "name"),
                    mode: match field(p, "mode") {
                        x if x.is_empty() || x == "default" => default_mode.clone(),
                        x => x,
                    },
                    text: (!body.is_empty() && !(is_m && o.m_source == "omit")).then_some(body),
                    source_type,
                }
            })
            .collect();
        let mut modes: Vec<String> = sources.iter().map(|x| x.mode.clone()).collect();
        modes.dedup();
        if modes.is_empty() {
            modes.push(default_mode.clone());
        }
        let columns = list(t, "columns")
            .iter()
            .filter(|c| keep(c))
            .map(|c| {
                let cname = field(c, "name");
                ColumnDoc {
                    kind: field(c, "kind"),
                    data_type: field(c, "data_type"),
                    format: field(c, "format_string"),
                    folder: field(c, "display_folder"),
                    hidden: flag(c, "hidden"),
                    sort_by: field(c, "sort_by_column"),
                    category: field(c, "data_category"),
                    description: field(c, "description"),
                    expression: field(c, "expression"),
                    used_by: used_by("column", &name, &cname),
                    name: cname,
                }
            })
            .collect();
        let measures = list(t, "measures")
            .iter()
            .filter(|x| keep(x))
            .map(|x| {
                let mname = field(x, "name");
                MeasureDoc {
                    expression: field(x, "expression"),
                    format: field(x, "format_string"),
                    format_expression: field(x, "format_string_definition"),
                    folder: field(x, "display_folder"),
                    hidden: flag(x, "hidden"),
                    description: field(x, "description"),
                    used_by: used_by("measure", &name, &mname),
                    name: mname,
                }
            })
            .collect();
        let hierarchies = list(t, "hierarchies")
            .iter()
            .filter(|h| keep(h))
            .map(|h| HierarchyDoc {
                name: field(h, "name"),
                levels: list(h, "levels")
                    .iter()
                    .map(|l| {
                        let (n, c) = (field(l, "name"), field(l, "column"));
                        if c.is_empty() || c == n {
                            n
                        } else {
                            format!("{n} ({c})")
                        }
                    })
                    .collect(),
                hidden: flag(h, "hidden"),
                folder: field(h, "display_folder"),
                description: field(h, "description"),
            })
            .collect();
        let calc_group = t
            .get("calculation_group")
            .filter(|g| !g.is_null())
            .map(|g| CalcGroupDoc {
                precedence: field(g, "precedence"),
                description: field(g, "description"),
                items: list(g, "items")
                    .iter()
                    .map(|i| ItemDoc {
                        name: field(i, "name"),
                        ordinal: field(i, "ordinal"),
                        expression: field(i, "expression"),
                        format_expression: field(i, "format_string_definition"),
                        description: field(i, "description"),
                    })
                    .collect(),
            });
        tables.push(TableDoc {
            kind: field(t, "kind"),
            description: field(t, "description"),
            hidden: flag(t, "hidden"),
            category: field(t, "data_category"),
            storage_mode: modes.join(", "),
            rows: rows.get(&name.to_lowercase()).copied(),
            sources,
            columns,
            measures,
            hierarchies,
            calc_group,
            used_by: used_by("table", &name, &name),
            name,
        });
    }

    let relationships = list(&full, "relationships")
        .iter()
        .map(|r| RelationshipDoc {
            name: field(r, "name"),
            from: field(r, "from"),
            to: field(r, "to"),
            cardinality: format!(
                "{}-to-{}",
                field(r, "from_cardinality"),
                field(r, "to_cardinality")
            ),
            direction: field(r, "cross_filter"),
            active: r.get("is_active").and_then(Value::as_bool).unwrap_or(true),
        })
        .collect();
    let roles = list(&full, "roles")
        .iter()
        .map(|r| RoleDoc {
            name: field(r, "name"),
            description: field(r, "description"),
            permission: field(r, "model_permission"),
            members: list(r, "members").len(),
            filters: list(r, "table_permissions")
                .iter()
                .map(|p| {
                    let mut f = field(p, "filter_expression");
                    if f.is_empty() && field(p, "metadata_permission") == "none" {
                        f = "(table hidden from the role)".into();
                    }
                    (field(p, "table"), f)
                })
                .collect(),
        })
        .collect();
    let perspectives = list(&full, "perspectives")
        .iter()
        .map(|p| {
            let mut members = Vec::new();
            for t in list(p, "tables") {
                let tn = field(t, "name");
                let mut any = false;
                for (k, kind) in [
                    ("columns", "column"),
                    ("measures", "measure"),
                    ("hierarchies", "hierarchy"),
                ] {
                    for x in list(t, k) {
                        any = true;
                        members.push((tn.clone(), kind.to_string(), field(x, "name")));
                    }
                }
                if !any || flag(t, "includeAll") {
                    members.push((tn.clone(), "table".into(), tn.clone()));
                }
            }
            PerspectiveDoc {
                name: field(p, "name"),
                description: field(p, "description"),
                members,
            }
        })
        .collect();
    let tr = crate::translations::translation_list_of(m, None);
    let cultures = list(&tr, "cultures")
        .iter()
        .map(|c| {
            (
                field(c, "name"),
                c.get("translations").and_then(Value::as_u64).unwrap_or(0) as usize,
            )
        })
        .collect();
    let translations = list(&tr, "translations")
        .iter()
        .map(|t| TranslationDoc {
            culture: field(t, "culture"),
            object: t.get("object").map(object_path).unwrap_or_default(),
            property: field(t, "property"),
            value: field(t, "value"),
        })
        .collect();
    let expressions = list(&full, "expressions")
        .iter()
        .map(|e| {
            let name = field(e, "name");
            let kind = field(e, "kind");
            let body = field(e, "expression");
            let is_m = kind.is_empty() || kind.eq_ignore_ascii_case("m");
            ExpressionDoc {
                expression: (!body.is_empty() && !(is_m && o.m_source == "omit")).then_some(body),
                description: field(e, "description"),
                used_by: used_by("expression", "", &name),
                kind: if kind.is_empty() { "m".into() } else { kind },
                name,
            }
        })
        .collect();

    let mut properties = Vec::new();
    for (k, label) in [
        ("culture", "Culture"),
        ("compatibility_level", "Compatibility level"),
        ("default_mode", "Default storage mode"),
        ("discourage_implicit_measures", "Discourage implicit measures"),
        ("source_query_culture", "Source query culture"),
    ] {
        let v = field(&full, k);
        if !v.is_empty() {
            properties.push((label.to_string(), v));
        }
    }
    let mut notes = Vec::new();
    match o.m_source {
        "omit" => notes.push("Power Query (M) text is left out.".to_string()),
        "redact" => notes.push(
            "Of the Power Query (M) text only the shape is shown: its functions and the names of the model's objects. Its other texts, numbers and names are replaced, its comments left out. Formulas, descriptions and names are as their author wrote them, but for the connection strings, credentials, servers, databases, paths and URLs recognised in them."
                .to_string(),
        ),
        _ => {}
    }
    if !o.hidden {
        notes.push("Hidden tables, columns, measures and hierarchies are left out.".into());
    }
    Ok((
        Doc {
            name: doc_name(s, field(&full, "name")),
            description: field(&full, "description"),
            properties,
            tables,
            relationships,
            roles,
            perspectives,
            cultures,
            translations,
            expressions,
            usage: o.usage,
            notes,
        },
        warnings,
    ))
}

/// The document's name: the model's, else the open file's stem (a PBIX gives its model no
/// name), else empty (no name is written).
fn doc_name(s: &Session, model_name: String) -> String {
    if !model_name.trim().is_empty() {
        return model_name;
    }
    match &s.source {
        Some(
            crate::Source::Package { path, .. }
            | crate::Source::Project { path, .. }
            | crate::Source::Bim { path },
        ) => path
            .file_stem()
            .and_then(|x| x.to_str())
            .unwrap_or_default()
            .to_string(),
        None => String::new(),
    }
}

fn counts(d: &Doc) -> Value {
    let sum = |f: fn(&TableDoc) -> usize| d.tables.iter().map(f).fold(0usize, usize::saturating_add);
    json!({
        "tables": d.tables.len(),
        "columns": sum(|t| t.columns.len()),
        "measures": sum(|t| t.measures.len()),
        "hierarchies": sum(|t| t.hierarchies.len()),
        "calculation_groups": d.tables.iter().filter(|t| t.calc_group.is_some()).count(),
        "relationships": d.relationships.len(),
        "roles": d.roles.len(),
        "perspectives": d.perspectives.len(),
        "translations": d.translations.len(),
        "expressions": d.expressions.len(),
    })
}

/// `model.document {format?, out?, split?, include_usage?, include_hidden?, m_source?, reports?}`.
pub(crate) fn model_document(s: &Session, p: &Value) -> Result<Value, String> {
    match make(s, p)? {
        Made::Folder(result) => Ok(result),
        Made::File(e, out) => deliver(e, out.as_deref()),
    }
}

/// `model.document` as one file, nothing written (a viewer's export, [`Session::export_view`]).
pub(crate) fn document_on(s: &Session, p: &Value) -> Result<ViewExport, String> {
    match make(s, p)? {
        Made::File(e, None) => Ok(e),
        _ => Err("a view's export is one file that comes back to the viewer: no `out`, no `split`".into()),
    }
}

/// What [`make`] made: a folder written (`split`), or a file to deliver to `out`.
enum Made {
    Folder(Value),
    File(ViewExport, Option<PathBuf>),
}

fn make(s: &Session, p: &Value) -> Result<Made, String> {
    allow(
        p,
        &[
            "format",
            "out",
            "split",
            "include_usage",
            "include_hidden",
            "m_source",
            "reports",
        ],
    )?;
    let out = out_param(p, "file or folder")?;
    let format = match opt_str(p, "format")? {
        Some(f) => FORMATS
            .iter()
            .find(|x| x.eq_ignore_ascii_case(f.trim()))
            .copied()
            .ok_or_else(|| format!("`format` must be one of {}, not `{f}`", FORMATS.join(", ")))?,
        None => match out
            .as_ref()
            .and_then(|o| o.extension())
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("html" | "htm") => "html",
            Some("xlsx") => "xlsx",
            _ => "markdown",
        },
    };
    let split = opt_bool(p, "split")?.unwrap_or(false);
    if split && format != "markdown" {
        return Err("`split` (a folder of files) is for the markdown format only".into());
    }
    if split && out.is_none() {
        return Err("`split` writes a folder: give `out`, the folder to write".into());
    }
    let m_source = match opt_str(p, "m_source")? {
        None => "full",
        Some(x) => M_SOURCES
            .iter()
            .find(|v| v.eq_ignore_ascii_case(x.trim()))
            .copied()
            .ok_or_else(|| format!("`m_source` must be one of {}, not `{x}`", M_SOURCES.join(", ")))?,
    };
    let o = Options {
        usage: opt_bool(p, "include_usage")?.unwrap_or(true),
        hidden: opt_bool(p, "include_hidden")?.unwrap_or(true),
        m_source,
        reports: json!({"reports": p.get("reports")}),
    };
    if !o.usage && p.get("reports").is_some_and(|r| !r.is_null()) {
        return Err("`reports` lists where objects are used: it needs `include_usage`".into());
    }
    let (doc, warnings) = build(s, &o)?;
    let mut result = json!({
        "format": format,
        "split": split,
        "include_usage": o.usage,
        "include_hidden": o.hidden,
        "m_source": m_source,
        "counts": counts(&doc),
        "warnings": warnings,
    });
    if split {
        let dir: PathBuf = out.ok_or("`split` needs `out`")?;
        let files = render::markdown_folder(&doc);
        let total = files
            .iter()
            .map(|(_, b)| b.len())
            .fold(0usize, usize::saturating_add);
        if total > MAX_DOC_BYTES {
            return Err(format!(
                "the document is {total} bytes, more than {MAX_DOC_BYTES}"
            ));
        }
        let mut names = Vec::new();
        let _ends = crate::server_limits::all_of_it()?;
        for (rel, body) in &files {
            write_file(&dir.join(rel), body.as_bytes())?;
            names.push(rel.clone());
        }
        result["path"] = json!(dir.display().to_string());
        result["files"] = json!(names);
        result["bytes"] = json!(total);
        return Ok(Made::Folder(result));
    }
    let (bytes, ext) = match format {
        "html" => (render::html(&doc).into_bytes(), "html"),
        "xlsx" => (render::xlsx(&doc)?, "xlsx"),
        _ => (render::markdown(&doc).into_bytes(), "md"),
    };
    if bytes.len() > MAX_DOC_BYTES {
        return Err(format!(
            "the document is {} bytes, more than {MAX_DOC_BYTES}",
            bytes.len()
        ));
    }
    result["bytes"] = json!(bytes.len());
    Ok(Made::File(
        ViewExport {
            result,
            name: format!("model-documentation.{ext}"),
            bytes,
        },
        out,
    ))
}
