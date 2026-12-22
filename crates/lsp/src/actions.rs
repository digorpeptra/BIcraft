//! Quick fixes in a TMDL file: the fixes `model.analyze` offers for its findings (its model
//! rules), as code actions on the entry the finding is about. Each fix is an engine command; it
//! is offered when its change can be written in the file: removing a column's `sortByColumn` (a
//! sort-by cycle, `column.set` with `sort_by_column: null`) and making a relationship inactive (two
//! active relationships between the same tables, `relationship.set` with `active: false`). The
//! file so edited is read back with the project's other files and must give what the engine's
//! command gives, else the fix is not offered.
//! Role: edit column relationship tmdl (cli)

use serde_json::{Value, json};

use crate::features::Doc;
use crate::outline::last_line;
use crate::position::{self, Pos, range};
use crate::project::Project;
use crate::rename::{engine_run, summary};

/// One edit of a text: from `start` to `end`, the new text.
struct Change {
    start: Pos,
    end: Pos,
    text: String,
}

fn text_of<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or_default()
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The entry of `doc` the fix's params name, with its first and last lines (1-based): a column of
/// a table, or a relationship.
fn entry_of(
    doc: &bicraft_tmdl::Document,
    text: &str,
    command: &str,
    params: &Value,
) -> Option<(usize, usize, usize)> {
    let named = |n: &bicraft_tmdl::Node, kind: &str, name: &str| {
        n.kind == kind && !n.is_ref && n.name.as_deref().is_some_and(|x| same(x, name))
    };
    let id = match command {
        "column.set" => {
            let table = doc.roots.iter().copied().find(|&r| {
                doc.node(r)
                    .is_some_and(|n| named(n, "table", text_of(params, "table")))
            })?;
            doc.node(table)?.children.iter().copied().find(|&c| {
                doc.node(c)
                    .is_some_and(|n| named(n, "column", text_of(params, "name")))
            })?
        }
        "relationship.set" => doc.roots.iter().copied().find(|&r| {
            doc.node(r)
                .is_some_and(|n| named(n, "relationship", text_of(params, "name")))
        })?,
        _ => return None,
    };
    let n = doc.node(id)?;
    Some((id, n.line, last_line(doc, text, id)))
}

/// The edit of the file that does what the fix's command does, when this module can write it.
fn change_for(
    doc: &bicraft_tmdl::Document,
    text: &str,
    id: usize,
    command: &str,
    params: &Value,
) -> Option<Change> {
    let n = doc.node(id)?;
    let child = |kind: &str| {
        n.children
            .iter()
            .filter_map(|&c| doc.node(c))
            .find(|c| c.kind == kind)
    };
    let whole_line = |line: usize| Change {
        start: Pos { line, character: 0 },
        end: Pos {
            line: line.saturating_add(1),
            character: 0,
        },
        text: String::new(),
    };
    match command {
        "column.set" if params.get("sort_by_column").is_some_and(Value::is_null) => {
            Some(whole_line(child("sortbycolumn")?.line.saturating_sub(1)))
        }
        "relationship.set" if params.get("active") == Some(&json!(false)) => {
            if let Some(c) = child("isactive") {
                // the value after the property's name
                let line = c.line.saturating_sub(1);
                let l = position::line_text(text, line);
                let lead = l.len().saturating_sub(l.trim_start().len());
                return Some(Change {
                    start: position::char_in_line(text, line, l.get(..lead).map_or(0, |s| s.chars().count())),
                    end: position::line_end(text, line),
                    text: "isActive: false".to_string(),
                });
            }
            // a new property, indented as the entry's first property (else one tab deeper)
            let decl = position::line_text(text, n.line.saturating_sub(1));
            let indent = match n.children.first().and_then(|&c| doc.node(c)) {
                Some(c) => {
                    let l = position::line_text(text, c.line.saturating_sub(1));
                    l.get(..l.len().saturating_sub(l.trim_start().len()))
                        .unwrap_or("\t")
                        .to_string()
                }
                None => format!(
                    "{}\t",
                    decl.get(..decl.len().saturating_sub(decl.trim_start().len()))
                        .unwrap_or("")
                ),
            };
            let at = Pos {
                line: n.line,
                character: 0,
            };
            Some(Change {
                start: at,
                end: at,
                text: format!("{indent}isActive: false\n"),
            })
        }
        _ => None,
    }
}

/// `text` with `c` applied.
fn applied(text: &str, c: &Change) -> String {
    let a = position::offset(text, c.start);
    let b = position::offset(text, c.end);
    let mut out = String::with_capacity(text.len());
    out.push_str(text.get(..a).unwrap_or_default());
    out.push_str(&c.text);
    out.push_str(text.get(b.max(a)..).unwrap_or_default());
    out
}

/// What a fix does, for its title.
fn what(command: &str) -> &'static str {
    match command {
        "column.set" => "remove the sort-by column",
        _ => "make the relationship inactive",
    }
}

/// The quick fixes for the lines `from..=to` (0-based) of a TMDL document, as code actions whose
/// edits apply to `uri`.
pub fn code_actions(doc: &Doc, project: &Project, from: usize, to: usize, uri: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let (Some(file), Some(model)) = (doc.file, project.session.model.as_ref()) else {
        return out;
    };
    let Ok(tree) = bicraft_tmdl::parse(file, doc.text) else {
        return out;
    };
    let params = json!({"default_rules": false, "report_rules": false, "model_rules": true});
    let Ok(v) = project.session.execute_shared("model.analyze", &params, None) else {
        return out;
    };
    for f in v.get("findings").and_then(Value::as_array).into_iter().flatten() {
        let Some(fix) = f.get("fix") else { continue };
        let command = text_of(fix, "command");
        let fix_params = fix.get("params").cloned().unwrap_or(Value::Null);
        let Some((id, first, last)) = entry_of(&tree, doc.text, command, &fix_params) else {
            continue;
        };
        // the cursor's lines meet the entry's
        if to.saturating_add(1) < first || from.saturating_add(1) > last {
            continue;
        }
        let Some(change) = change_for(&tree, doc.text, id, command, &fix_params) else {
            continue;
        };
        // the edited file, read with the others, gives what the engine's command gives
        let Ok(fixed) = engine_run(model, command, &fix_params) else {
            continue;
        };
        let edited = applied(doc.text, &change);
        let docs: Vec<(String, String)> = project
            .docs
            .iter()
            .map(|(f, t)| (f.clone(), if f == file { edited.clone() } else { t.clone() }))
            .collect();
        match bicraft_tmdl::read_documents(&docs) {
            Ok(m) if summary(&m) == summary(&fixed) => {}
            _ => continue,
        }
        let edit = json!({"range": range(change.start, change.end), "newText": change.text});
        out.push(json!({
            "title": format!("{}: {}", text_of(f, "rule_name"), what(command)),
            "kind": "quickfix",
            "isPreferred": true,
            "edit": {"changes": {uri: [edit]}},
        }));
    }
    out
}
