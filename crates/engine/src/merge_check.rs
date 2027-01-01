//! What a merge breaks although each side alone was sound (`file.merge`, `docs/dev/diff.md`, "What is
//! checked"): the merged model and report are read, their references resolved with the checks of
//! `model.validate`, `model.analyze` and `report.validate`, and what neither side had already is
//! listed.
//! Role: validate model report relationship

use std::collections::BTreeMap;

use bicraft_diff::{Input, Kind, Options};
use bicraft_model::SemanticModel;
use bicraft_report::Report;
use serde_json::{Map, Value, json};

use crate::Session;

/// Most problems listed.
const MAX_LISTED: usize = 1000;

/// The model and the report of one version.
#[derive(Default, Clone)]
pub(crate) struct Content {
    pub model: Option<SemanticModel>,
    pub report: Option<Report>,
}

/// A problem by what it is about and what it says.
type Problems = BTreeMap<(String, String), Value>;

fn add(out: &mut Problems, severity: &str, object: String, message: &str) {
    let entry = json!({"severity": severity, "object": object, "message": message});
    out.entry((object, message.to_string())).or_insert(entry);
}

fn text<'v>(v: &'v Value, key: &str) -> &'v str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn list<'v>(v: &'v Value, key: &str) -> impl Iterator<Item = &'v Value> {
    v.get(key).and_then(Value::as_array).into_iter().flatten()
}

/// `measure Total in table Sales`, from an entry of `model.validate`.
fn dax_object(v: &Value) -> String {
    let (kind, name, table) = (text(v, "kind"), text(v, "name"), text(v, "table"));
    if table.is_empty() {
        format!("{kind} `{name}`")
    } else {
        format!("{kind} `{name}` of table `{table}`")
    }
}

/// `page "Overview", visual v1, role Y`, from an entry of `report.validate`.
fn report_place(v: &Value) -> String {
    let parts: Vec<String> = ["page", "visual", "part", "role", "field"]
        .iter()
        .filter(|k| v.get(**k).is_some_and(Value::is_string))
        .map(|k| format!("{k} `{}`", text(v, k)))
        .collect();
    if parts.is_empty() {
        "report".to_string()
    } else {
        parts.join(", ")
    }
}

/// The problems of one version, read into a session of its own.
fn problems(session: &Session) -> Problems {
    let mut out = Problems::new();
    if let Some(m) = &session.model {
        for b in crate::tmdl_effects::dangling(m) {
            add(&mut out, "error", "model".into(), &b.message);
        }
        // names that each side could take alone
        for (object, message) in crate::twin_names::problems(m) {
            add(&mut out, "error", object, &message);
        }
        for x in session
            .report
            .iter()
            .flat_map(crate::report_measures::report_measures)
        {
            if crate::report_measures::hidden(m, &x) {
                let message =
                    "the model has a measure or a column of that name, which would be read in its place";
                add(&mut out, "error", format!("report measure `{}`", x.name), message);
            }
        }
        if let Ok(v) = crate::commands::model_validation(session) {
            let none = Value::Null;
            let of_m = v.get("m").unwrap_or(&none);
            for o in list(&v, "objects_with_diagnostics").chain(list(of_m, "objects_with_diagnostics")) {
                for d in list(o, "diagnostics").filter(|d| text(d, "severity") == "error") {
                    add(&mut out, "error", dax_object(o), text(d, "message"));
                }
            }
            for r in v
                .get("relationships")
                .into_iter()
                .flat_map(|r| list(r, "invalid"))
            {
                add(
                    &mut out,
                    "error",
                    format!("relationship {} → {}", text(r, "from"), text(r, "to")),
                    text(r, "message"),
                );
            }
        }
        for f in crate::model_lint::model_findings(session, m).findings {
            // an undefined name in M is `model.validate`'s already
            if text(&f, "category") == crate::model_lint::MODEL && text(&f, "severity") != "info" {
                // Desktop does not open two active relationships between two tables
                let severity = if text(&f, "rule_id") == crate::model_lint::DUPLICATE_ACTIVE {
                    "error"
                } else {
                    text(&f, "severity")
                };
                add(
                    &mut out,
                    severity,
                    text(&f, "object").to_string(),
                    text(&f, "message"),
                );
            }
        }
    }
    if let Some(r) = &session.report {
        if let Ok(v) = crate::report::report_validation(session, false) {
            for i in list(&v, "issues") {
                add(&mut out, text(i, "severity"), report_place(i), text(i, "message"));
            }
        }
        let empty = SemanticModel::default();
        for f in crate::report_lint::findings(session.model.as_ref().unwrap_or(&empty), r) {
            if text(&f, "rule_id") == crate::report_lint::DANGLING_INTERACTION {
                add(&mut out, "warning", "report".into(), text(&f, "message"));
            }
        }
    }
    out
}

pub(crate) fn session(c: Content) -> Session {
    Session {
        model: c.model,
        report: c.report,
        ..Session::new()
    }
}

/// The objects a side renamed or moved: (kind, old id, new id), ids as `file.diff` writes them.
fn renames(base: &Content, side: &Session, by: &'static str) -> Vec<(String, String, &'static str)> {
    if base.model.is_none() || side.model.is_none() {
        return Vec::new();
    }
    let input = |model| Input {
        model,
        ..Input::default()
    };
    let (a, b) = (input(base.model.as_ref()), input(side.model.as_ref()));
    bicraft_diff::diff(&a, &b, &Options::default())
        .changes
        .into_iter()
        .filter(|c| matches!(c.change, Kind::Renamed | Kind::Moved))
        .filter_map(|c| Some((c.from?, c.id, by)))
        .collect()
}

/// The name an id ends with: `Total` of `measure 'Sales'[Total]`, `Sales` of `table 'Sales'`.
fn last_name(id: &str) -> Option<String> {
    if let Some(inner) = id.strip_suffix(']') {
        return Some(
            inner
                .get(inner.rfind('[')?.saturating_add(1)..)?
                .replace("]]", "]"),
        );
    }
    let (_, name) = id.strip_suffix('\'')?.split_once('\'')?;
    Some(name.replace("''", "'"))
}

/// The problems of `merged` that neither `ours` nor `theirs` has, errors first. One about a name
/// a side gave up says what the object is called now (`renamed`).
pub(crate) fn introduced(base: &Content, ours: Content, theirs: Content, merged: Content) -> Vec<Value> {
    let (ours, theirs, merged) = (session(ours), session(theirs), session(merged));
    let mut found = problems(&merged);
    if found.is_empty() {
        return Vec::new();
    }
    for old in [problems(&ours), problems(&theirs)] {
        found.retain(|k, _| !old.contains_key(k));
    }
    if found.is_empty() {
        return Vec::new();
    }
    let mut names = renames(base, &ours, "ours");
    names.extend(renames(base, &theirs, "theirs"));
    let mut out: Vec<Value> = found
        .into_values()
        .map(|mut v| {
            let message = text(&v, "message");
            let renamed: Vec<Value> = names
                .iter()
                .filter(|(from, _, _)| {
                    last_name(from).is_some_and(|n| {
                        [
                            format!("`{n}`"),
                            format!("[{n}]"),
                            format!("`{n}["),
                            format!("'{n}'"),
                        ]
                        .iter()
                        .any(|n| message.contains(n.as_str()))
                    })
                })
                .map(|(from, to, by)| json!({"from": from, "to": to, "by": by}))
                .collect();
            if let (false, Some(o)) = (renamed.is_empty(), v.as_object_mut()) {
                o.insert("renamed".into(), Value::Array(renamed));
            }
            v
        })
        .collect();
    out.sort_by_key(|v| text(v, "severity") != "error");
    let more = out.len().saturating_sub(MAX_LISTED);
    if more > 0 {
        out.truncate(MAX_LISTED);
        let mut last = Map::new();
        last.insert("severity".into(), json!("error"));
        last.insert("object".into(), json!("merge"));
        last.insert(
            "message".into(),
            json!(format!("{more} more problems not listed")),
        );
        out.push(Value::Object(last));
    }
    out
}

/// Whether a list of problems holds an error.
pub(crate) fn has_error(problems: &[Value]) -> bool {
    problems.iter().any(|p| text(p, "severity") == "error")
}
