//! What a redacted copy leaves out whole, whatever it says (`file.redact`): the queries, the comments of the
//! formulas, the descriptions, the notes of tools, the settings of the data sources. A search for what a
//! secret looks like finds one form after another; these are not searched, they are not there.
//!
//! Role: remove query (desktop-compatible)
//!
//! A query becomes a small one that gives the same columns and types: an empty table, or the rows that the
//! query itself wrote when the file has them nowhere else. The stored rows stay as they are.

use std::collections::{BTreeMap, HashMap};

use bicraft_model::{SemanticModel, Table};
use serde_json::{Value, json};

use crate::redact_known::{ANNOTATIONS, Known, is_culture, is_guid};

/// Most cells of a table written in its query.
const MAX_CELLS: usize = 200_000;
/// Most queries read with the others of the file, for the rows they write.
const MAX_WITH_OTHERS: usize = 200;
/// Deepest object read.
const MAX_DEPTH: usize = 200;
/// A shared query of the copy.
pub(crate) const NO_QUERY: &str = "null";
/// The types a parameter may say it has.
const PARAMETER_TYPES: &[&str] = &[
    "Any",
    "Any Value",
    "Binary",
    "Currency",
    "Date",
    "DateTime",
    "DateTimeZone",
    "Date/Time",
    "Date/Time/Timezone",
    "Decimal",
    "Duration",
    "Logical",
    "Number",
    "Percentage",
    "Text",
    "Time",
    "True/False",
];

/// How many of each thing the copy leaves out: a code of [`REMOVED`] and the number.
pub(crate) type Removed = BTreeMap<&'static str, usize>;

/// What the copy leaves out: its code in the answer, and its words.
pub(crate) const REMOVED: &[(&str, &str)] = &[
    (
        "queries",
        "the text of the Power Query queries and parameters: each gives the same columns and types, and does not refresh",
    ),
    ("comments", "the comments of the formulas"),
    ("descriptions", "the descriptions"),
    (
        "annotations",
        "the annotations and extended properties that Power BI does not write itself",
    ),
    ("source_settings", "the settings of the data sources"),
    ("synonyms", "the synonyms and terms of Q&A"),
    ("tags", "the lineage tags that are no identifier"),
    (
        "pictures",
        "the pictures of the report: each is a plain one of its size",
    ),
    (
        "texts",
        "the texts that the report shows: each is a plain one of its length",
    ),
    ("parts", "the parts and files that a copy does not need"),
];

pub(crate) fn count(removed: &mut Removed, code: &'static str) {
    let n = removed.entry(code).or_insert(0);
    *n = n.saturating_add(1);
}

/// The query of a parameter: no value, its type kept.
fn parameter(kind: Option<&str>) -> String {
    let kind = PARAMETER_TYPES
        .iter()
        .find(|t| Some(**t) == kind)
        .unwrap_or(&"Any");
    format!("null meta [IsParameterQuery=true, Type=\"{kind}\", IsParameterQueryRequired=false]")
}

/// Whether `m` is a query as [`queries`] writes the shared ones.
pub(crate) fn is_no_query(m: &str) -> bool {
    m == NO_QUERY || PARAMETER_TYPES.iter().any(|t| parameter(Some(t)) == m)
}

/// The query that gives the columns of `t` and no row.
pub(crate) fn empty(t: &Table) -> String {
    let mut own = t.clone();
    own.columns.retain(|c| !c.is_row_number());
    crate::pbix_new::empty_table_query(&own)
}

/// The rows the query of `t` writes itself, read with what `m` says, as a query; `None`: it reads them
/// elsewhere, or they are too many.
fn own_rows(m: &SemanticModel, t: &Table) -> Option<String> {
    let [p] = t.partitions.as_slice() else { return None };
    let text = p.expression.as_deref()?;
    let ld = crate::pbix_struct::Load::files(None);
    let options = ld.untraced(m, &t.name, text);
    let data = bicraft_data::m::load_m_with(text, &options).ok()?;
    let columns: Vec<_> = t
        .columns
        .iter()
        .filter(|c| c.expression.is_none() && !c.is_row_number())
        .cloned()
        .collect();
    let data = bicraft_data::conform(data, &columns).ok()?;
    if data.row_count() == 0 || data.row_count().checked_mul(columns.len())? > MAX_CELLS {
        return None;
    }
    // (by the names the model's columns read)
    let sources: HashMap<&str, &String> = columns
        .iter()
        .filter_map(|c| Some((c.name.as_str(), c.source_column.as_ref()?)))
        .collect();
    let named = data
        .into_columns()
        .into_iter()
        .map(|mut c| {
            if let Some(source) = sources.get(c.name.as_str()) {
                c.name = (*source).clone();
            }
            c
        })
        .collect();
    let data = bicraft_data::TableData::new(named).ok()?;
    crate::pbix_struct::m_literal(&data).ok()
}

/// Every query of `m` replaced by one that gives the same columns and types. `stored`: the tables whose
/// rows the file keeps by itself; the others keep the rows that their query wrote.
pub(crate) fn queries(m: &mut SemanticModel, stored: &dyn Fn(&str) -> bool, removed: &mut Removed) {
    let before = m.clone();
    // most queries that write their rows name no other: each reading with them copies them all
    let mut alone = before.clone();
    alone.tables.clear();
    alone.expressions.clear();
    let mut left = MAX_WITH_OTHERS;
    for (t, old) in m.tables.iter_mut().zip(&before.tables) {
        let empty = empty(old);
        let direct = crate::storage_mode::is_direct_query(&before, old);
        for p in &mut t.partitions {
            if crate::mquery::is_m(&p.source_type) {
                let mut own = None;
                if !direct && !stored(&old.name) {
                    own = own_rows(&alone, old);
                    if own.is_none() && left > 0 {
                        left = left.saturating_sub(1);
                        own = own_rows(&before, old);
                    }
                }
                p.expression = Some(own.unwrap_or_else(|| empty.clone()));
                count(removed, "queries");
            } else if p.source_type.eq_ignore_ascii_case("query") {
                // the older form: a text for the source itself
                p.expression = p.expression.as_ref().map(|_| "SELECT 1".to_string());
                if let Some(q) = p.source_extra.get_mut("query") {
                    *q = json!("SELECT 1");
                }
                count(removed, "queries");
            }
        }
        let _ = crate::refresh_policy::each_text::<()>(t, |k, text| {
            *text = if k == crate::refresh_policy::POLLING {
                NO_QUERY.into()
            } else {
                empty.clone()
            };
            count(removed, "queries");
            Ok(())
        });
    }
    for e in &mut m.expressions {
        let info = bicraft_data::m::sources::parameter_info(&e.expression);
        e.expression = info.map_or_else(|| NO_QUERY.into(), |i| parameter(i.declared_type.as_deref()));
        count(removed, "queries");
    }
}

/// A formula without its comments; `None`: it has none.
pub(crate) fn formula(dax: &str) -> Option<String> {
    let toks = bicraft_daxlang::lex(dax);
    let mut out = String::with_capacity(dax.len());
    let mut at = 0usize;
    for t in toks.iter().filter(|t| t.class == bicraft_daxlang::Class::Comment) {
        out.push_str(dax.get(at..t.range.start)?);
        // (two words stay two, and the lines the lines)
        let lines = dax.get(t.range.clone())?.matches('\n').count();
        out.push_str(&if lines == 0 {
            " ".to_string()
        } else {
            "\n".repeat(lines)
        });
        at = t.range.end;
    }
    if at == 0 {
        return None;
    }
    out.push_str(dax.get(at..)?);
    Some(out.trim_end().to_string())
}

/// Whether property `k` holds a formula.
pub(crate) fn is_formula(k: &str) -> bool {
    k == "expression" || k.ends_with("Expression") || k == "filter_expression"
}

/// Whether property `k` describes something to a reader.
pub(crate) fn is_description(k: &str) -> bool {
    k == "description" || k.ends_with("Description")
}

/// The text of a formula, whole or in lines.
pub(crate) fn formula_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Array(a) if a.iter().all(Value::is_string) => {
            Some(a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"))
        }
        _ => None,
    }
}

/// The model `v` (as the engine writes it in JSON) without comments, descriptions and tools' notes.
pub(crate) fn model(v: &mut Value, known: &Known, removed: &mut Removed) {
    strip(v, "", known, removed, 0);
}

fn strip(v: &mut Value, key: &str, known: &Known, removed: &mut Removed, depth: usize) {
    if depth > MAX_DEPTH {
        *v = Value::Null;
        return;
    }
    match v {
        Value::Array(a) => a
            .iter_mut()
            .for_each(|x| strip(x, key, known, removed, depth + 1)),
        Value::Object(o) => {
            // (the M is replaced before; these say what language a text is in)
            let is_m = ["kind", "source_type", "type"]
                .iter()
                .any(|k| o.get(*k).and_then(Value::as_str).is_some_and(crate::mquery::is_m));
            o.retain(|k, x| kept(k, x, key, known, removed));
            for (k, x) in o.iter_mut() {
                if is_formula(k) && !is_m {
                    if let Some(new) = formula_text(x).and_then(|s| formula(&s)) {
                        *x = json!(new);
                        count(removed, "comments");
                    }
                    if formula_text(x).is_some() {
                        continue;
                    }
                }
                if k == "dataSources" {
                    settings(x, "", known, removed, 0);
                    continue;
                }
                strip(x, k, known, removed, depth + 1);
            }
        }
        _ => {}
    }
}

/// Whether property `k` of an object under `key` stays; what stays of a list of notes is left in it.
fn kept(k: &str, x: &mut Value, key: &str, known: &Known, removed: &mut Removed) -> bool {
    if is_description(k) && !(x.is_null() || x.as_str() == Some("")) {
        // (a translation of one is named after it)
        count(removed, "descriptions");
        return false;
    }
    match k {
        "annotations" | "extendedProperties" => {
            if let Value::Array(all) = x {
                all.retain(|a| {
                    let name = a.get("name").and_then(Value::as_str).unwrap_or_default();
                    let stays = known.annotation(name, a.get("value").unwrap_or(&Value::Null));
                    if !stays {
                        count(removed, "annotations");
                    }
                    stays
                });
                return !all.is_empty() || k == "annotations";
            }
            false
        }
        // (M too: what is written after `meta`)
        "mAttributes" => {
            count(removed, "queries");
            false
        }
        "linguisticMetadata" => {
            count(removed, "synonyms");
            false
        }
        "lineage_tag" | "lineageTag" | "sourceLineageTag" => {
            // (a source's tag may be the name of its object)
            let stays = x.is_null() || x.as_str().is_some_and(|s| is_guid(s) || known.is_name(s));
            if !stays {
                count(removed, "tags");
            }
            stays
        }
        "culture" if key.is_empty() => x.is_null() || x.as_str().is_some_and(is_culture),
        _ => true,
    }
}

/// The data sources with every text that says anything replaced.
fn settings(v: &mut Value, key: &str, known: &Known, removed: &mut Removed, depth: usize) {
    if depth > MAX_DEPTH {
        *v = Value::Null;
        return;
    }
    match v {
        Value::String(s) => {
            if key != "name" && !known.harmless(s) {
                *s = "removed".into();
                count(removed, "source_settings");
            }
        }
        Value::Number(n) if !matches!(key, "maxConnections" | "timeout") => {
            if *n != 0.into() {
                *v = json!(0);
                count(removed, "source_settings");
            }
        }
        Value::Array(a) => a
            .iter_mut()
            .for_each(|x| settings(x, key, known, removed, depth + 1)),
        Value::Object(o) => {
            let old = std::mem::take(o);
            for (k, mut x) in old {
                if is_description(&k) {
                    count(removed, "descriptions");
                    continue;
                }
                settings(&mut x, &k, known, removed, depth + 1);
                if known.is_word(&k) || SETTINGS.contains(&k.as_str()) {
                    o.insert(k, x);
                } else {
                    count(removed, "source_settings");
                }
            }
        }
        _ => {}
    }
}

/// The names of the settings of a data source kept without what they say.
const SETTINGS: &[&str] = &[
    "protocol",
    "server",
    "database",
    "address",
    "credential",
    "AuthenticationKind",
    "PrivacySetting",
    "Username",
    "EncryptConnection",
    "Password",
    "account",
    "password",
    "timeout",
    "options",
    "url",
    "path",
    "schema",
    "object",
    "isolation",
    "contextExpression",
];
/// A document of the report, its shape kept: what an annotation or a description says goes.
pub(crate) fn document(v: &mut Value, known: &Known, removed: &mut Removed, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    match v {
        Value::Array(a) => a.iter_mut().for_each(|x| document(x, known, removed, depth + 1)),
        Value::Object(o) => {
            for (k, x) in o.iter_mut() {
                match (k.as_str(), &mut *x) {
                    ("annotations", Value::Array(all)) => {
                        for (i, a) in all.iter_mut().enumerate() {
                            note(a, i, known, removed);
                        }
                    }
                    (k, Value::String(s)) if is_description(k) && !s.is_empty() => {
                        s.clear();
                        count(removed, "descriptions");
                    }
                    ("expression" | "Expression", Value::String(s)) => {
                        if let Some(new) = formula(s) {
                            *s = new;
                            count(removed, "comments");
                        }
                    }
                    (_, Value::String(s)) => {
                        // (the older form keeps documents as texts)
                        if let Some(old) = crate::redact::nested_json(s) {
                            let mut new = old.clone();
                            document(&mut new, known, removed, depth + 1);
                            if new != old {
                                *s = crate::redact_patch::json(s, &old, &new)
                                    .unwrap_or_else(|| new.to_string());
                            }
                        }
                    }
                    (_, x) => document(x, known, removed, depth + 1),
                }
            }
        }
        _ => {}
    }
}

/// An annotation of the report: gone but for its shape, unless Power BI wrote it.
fn note(a: &mut Value, i: usize, known: &Known, removed: &mut Removed) {
    let name = a
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if known.annotation(&name, a.get("value").unwrap_or(&Value::Null)) {
        return;
    }
    count(removed, "annotations");
    let plain = ANNOTATIONS.contains(&name.as_str());
    blank(a, 0);
    if let Some(n) = a.get_mut("name").filter(|_| !plain) {
        *n = json!(format!("annotation_{}", i.saturating_add(1)));
    } else if let Some(n) = a.get_mut("name") {
        *n = json!(name);
    }
}

/// `v` with every string empty and every number 0.
fn blank(v: &mut Value, depth: usize) {
    match v {
        Value::String(s) => s.clear(),
        Value::Number(_) => *v = json!(0),
        Value::Array(a) if depth < MAX_DEPTH => a.iter_mut().for_each(|x| blank(x, depth + 1)),
        Value::Object(o) if depth < MAX_DEPTH => o.values_mut().for_each(|x| blank(x, depth + 1)),
        Value::Array(_) | Value::Object(_) => *v = Value::Null,
        _ => {}
    }
}

/// A `DataMashup` that says nothing of the queries but their names: `section` is its document. `bindings`: how
/// long its permission bindings were. They are sealed for the machine that wrote them, so that zeros
/// say to another one what they said.
pub(crate) fn mashup(section: &str, bindings: usize) -> Result<Vec<u8>, String> {
    use bicraft_pbix::mashup::{DataMashup, MashupMetadata};
    let zip = |parts: &[(&str, &str)]| {
        let mut p = bicraft_opc::Package::default();
        for (n, t) in parts {
            p.put(n, t.as_bytes().to_vec(), false);
        }
        p.to_bytes().map_err(|e| e.to_string())
    };
    const XML: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>";
    let types = format!(
        "{XML}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"xml\" ContentType=\"text/xml\" /><Default Extension=\"m\" ContentType=\"application/x-ms-m\" /></Types>"
    );
    let package = format!(
        "{XML}<Package xmlns=\"http://schemas.microsoft.com/DataMashup\"><Version>2.0.0.0</Version><MinVersion>1.0.0.0</MinVersion><Culture>en-US</Culture></Package>"
    );
    let metadata = MashupMetadata {
        xml: format!("{XML}<LocalPackageMetadataFile><Items /></LocalPackageMetadataFile>").into_bytes(),
        content: zip(&[("[Content_Types].xml", types.as_str())])?,
        tail: Vec::new(),
    };
    DataMashup {
        package: zip(&[
            ("[Content_Types].xml", types.as_str()),
            ("Config/Package.xml", package.as_str()),
            ("Formulas/Section1.m", section),
        ])?,
        permissions: format!("{XML}<PermissionList />").into_bytes(),
        metadata: metadata.to_bytes().map_err(|e| e.to_string())?,
        bindings: vec![0; bindings],
        tail: Vec::new(),
    }
    .to_bytes()
    .map_err(|e| e.to_string())
}

/// The section document of the copy: the queries of `docs`, each as the model `m` has it.
pub(crate) fn section(docs: &[String], m: Option<&SemanticModel>) -> String {
    let limits = bicraft_data::Limits::default();
    let mut out = String::from("section Section1;\r\n");
    let tables = m.iter().flat_map(|m| &m.tables);
    let tables: HashMap<&str, &Table> = tables.map(|t| (t.name.as_str(), t)).collect();
    let shared = m.iter().flat_map(|m| &m.expressions);
    let shared: HashMap<&str, &str> = shared.map(|e| (e.name.as_str(), e.expression.as_str())).collect();
    for d in docs {
        let members = bicraft_data::m::scan::section_members(d.trim_start_matches('\u{feff}'), &limits);
        for member in members.map(|(_, all)| all).unwrap_or_default() {
            // (a name that no object of the model has goes too)
            let text = match (tables.get(member.name.as_str()), shared.get(member.name.as_str())) {
                (Some(t), _) => empty(t),
                (None, Some(e)) => (*e).to_string(),
                (None, None) => continue,
            };
            let name = bicraft_mlang::quoted_identifier(&member.name);
            out.push_str(&format!("\r\nshared {name} = {text};\r\n"));
        }
    }
    out
}

/// Notes `n` parts left out.
pub(crate) fn parts(removed: &mut Removed, n: usize) {
    if n > 0 {
        removed.insert("parts", n);
    }
}
