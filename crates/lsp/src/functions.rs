//! The user-defined functions a document can call: the model's (its `functions`) and those a
//! query's `DEFINE FUNCTION`s declare, which hide the model's of the same name in that query.
//! Their signature and doc comment for completion, hover and signature help; the places a
//! function is declared and called; the edit that renames it. A call is found by its name before
//! `(`, outside strings and comments, as the engine's `function.references` finds it. The model's
//! functions are renamed by the engine's `function.rename` on a copy of the model first.
//! Role: find dax-expression (cli)

use bicraft_dax::{Severity, Span, TokenKind, tokenize, udf, udf_names};
use bicraft_daxlang as dax;
use bicraft_model::SemanticModel;
use serde_json::{Value, json};

use crate::embedded::{self, Code};
use crate::features::{Doc, Lang};
use crate::position::{self, Pos, range};
use crate::project::{Kind, Project};
use crate::refs::{Found, file_uri};
use crate::rename::{self, Edits, Replace};
use crate::server::path_uri;

/// The functions `doc` can call beside DAX's own: its query's, then the model's.
pub fn callable(doc: &Doc, model: Option<&SemanticModel>) -> Vec<dax::Func> {
    let mut out = match doc.lang {
        Lang::Dax => dax::defined_functions(doc.text),
        _ => Vec::new(),
    };
    let stored = model
        .and_then(|m| m.extra.get("functions"))
        .and_then(Value::as_array);
    for f in stored.into_iter().flatten() {
        let Some(name) = f.get("name").and_then(Value::as_str) else {
            continue;
        };
        if out.iter().any(|o| o.name.eq_ignore_ascii_case(name)) {
            continue;
        }
        let text = |k: &str| f.get(k).and_then(udf::expression_text).unwrap_or_default();
        out.push(dax::user_function(
            name,
            &text("expression"),
            &text("description"),
        ));
    }
    out
}

/// Where the query `text` declares the function `name` (`FUNCTION Name =`).
pub fn declared_in_query(text: &str, name: &str) -> Vec<Span> {
    tokenize(text)
        .windows(3)
        .filter_map(|w| match w {
            [f, n, eq] => match (&f.kind, &n.kind, &eq.kind) {
                (TokenKind::Ident(f), TokenKind::Ident(found), TokenKind::Op("="))
                    if f.eq_ignore_ascii_case("FUNCTION") && found.eq_ignore_ascii_case(name) =>
                {
                    Some(n.span)
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn at(text: &str, s: Span) -> (Pos, Pos) {
    (position::position(text, s.start), position::position(text, s.end))
}

/// The calls of `name`, a function the query `text` (the document `uri`) defines, with its
/// declaration when `declaration` asks.
pub fn query_references(uri: &str, text: &str, name: &str, declaration: bool) -> Vec<Found> {
    let mut spans = udf_names::call_spans(text, name);
    if declaration {
        spans.extend(declared_in_query(text, name));
    }
    spans.sort_by_key(|s| s.start);
    spans
        .into_iter()
        .map(|s| {
            let (start, end) = at(text, s);
            Found {
                uri: uri.to_string(),
                start,
                end,
            }
        })
        .collect()
}

/// The calls of the model's function `name` in the project's DAX: its TMDL files and `open`, the
/// project's open `.dax` files (URI, text) but those that define a function of that name
/// themselves; with `declaration`, its declaration's line too. In order of file and position.
pub fn references(project: &Project, name: &str, open: &[(String, String)], declaration: bool) -> Vec<Found> {
    let mut out = Vec::new();
    if let Some(def) = project.definition() {
        for (file, text) in &project.docs {
            let uri = file_uri(def, file);
            for (start, end) in calls_in_tmdl(file, text, name) {
                out.push(Found {
                    uri: uri.clone(),
                    start,
                    end,
                });
            }
        }
    }
    for (uri, text) in open {
        if declared_in_query(text, name).is_empty() {
            out.extend(query_references(uri, text, name, false));
        }
    }
    if declaration
        && let Some(place) = project.find(Kind::Function, None, name)
        && let Some(path) = project.place_path(place)
    {
        let line = place.line.saturating_sub(1);
        out.push(Found {
            uri: path_uri(&path),
            start: Pos {
                line,
                character: place.start,
            },
            end: Pos {
                line,
                character: place.end,
            },
        });
    }
    out.sort_by(|a, b| (&a.uri, a.start).cmp(&(&b.uri, b.start)));
    out
}

/// Where the DAX of a TMDL file calls `name`.
fn calls_in_tmdl(file: &str, text: &str, name: &str) -> Vec<(Pos, Pos)> {
    embedded::find(text, file)
        .iter()
        .filter(|e| e.code == Code::Dax)
        .flat_map(|e| {
            udf_names::call_spans(&e.text, name)
                .into_iter()
                .map(|s| (e.file_pos(text, s.start), e.file_pos(text, s.end)))
        })
        .collect()
}

/// The replacements of the name where a TMDL file declares the function (or `ref`s it).
fn declarations_in_tmdl(file: &str, text: &str, name: &str, new_name: &str) -> Vec<Replace> {
    let Ok(doc) = bicraft_tmdl::parse(file, text) else {
        return Vec::new();
    };
    let declares = |r: usize| {
        let n = doc.node(r)?;
        let named = n.name.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(name));
        if n.kind != "function" || !named {
            return None;
        }
        let line = n.line.saturating_sub(1);
        let mut name_at = rename::declared_name(position::line_text(text, line))?;
        // a name with periods written without quotes
        let rest = position::line_text(text, line).get(name_at.end..)?;
        if rest.starts_with('.') {
            let more = rest
                .find(|c: char| c.is_whitespace() || c == '=')
                .unwrap_or(rest.len());
            name_at.end = name_at.end.saturating_add(more);
        }
        let start = position::line_start(text, line);
        let r = start.saturating_add(name_at.start)..start.saturating_add(name_at.end);
        Some((r, bicraft_tmdl::quote_name(new_name)))
    };
    doc.roots.iter().filter_map(|&r| declares(r)).collect()
}

/// The workspace edit that renames the model's function `name` to `new_name` across the project's
/// TMDL files and `open`, its open `.dax` files; the engine's refusal, or why the files cannot
/// follow.
pub fn rename(
    project: &Project,
    name: &str,
    new_name: &str,
    open: &[(String, String)],
) -> Result<Value, String> {
    let model = rename::model_of(project)?;
    // a query that defines `name` calls its own; one that defines `new_name` would take the calls
    let calls = |text: &str| match declared_in_query(text, name).is_empty() {
        true => udf_names::call_spans(text, name),
        false => Vec::new(),
    };
    if open
        .iter()
        .any(|(_, t)| !declared_in_query(t, new_name).is_empty() && !calls(t).is_empty())
    {
        return Err(format!(
            "an open query that calls `{name}` defines a function `{new_name}` of its own"
        ));
    }
    let renamed = rename::engine_run(
        model,
        "function.rename",
        &json!({"name": name, "new_name": new_name}),
    )?;
    let edits = Edits {
        dax: &|file, text| {
            calls_in_tmdl(file, text, name)
                .into_iter()
                .map(|(a, b)| (a, b, new_name.to_string()))
                .collect()
        },
        entries: &|file, text| declarations_in_tmdl(file, text, name, new_name),
        query: &|text| {
            calls(text)
                .into_iter()
                .map(|s| (s, new_name.to_string()))
                .collect()
        },
    };
    rename::workspace_edit(project, &renamed, &edits, open)
}

/// The edit that renames `name`, a function the query `text` (the document `uri`) defines, in that
/// query; why `new_name` cannot name it.
pub fn rename_in_query(uri: &str, text: &str, name: &str, new_name: &str) -> Result<Value, String> {
    let checked = udf::validate_function(new_name, "() => 1", None);
    if let Some(d) = checked.diagnostics.iter().find(|d| d.severity == Severity::Error) {
        return Err(format!("`{new_name}` cannot name a function: {}", d.message));
    }
    if !new_name.eq_ignore_ascii_case(name) {
        if !declared_in_query(text, new_name).is_empty() {
            return Err(format!("the query already defines a function `{new_name}`"));
        }
        if !udf_names::call_spans(text, new_name).is_empty() {
            return Err(format!(
                "the query calls the model's function `{new_name}`, which this name would hide"
            ));
        }
    }
    let edits: Vec<Value> = query_references(uri, text, name, true)
        .iter()
        .map(|f| json!({"range": range(f.start, f.end), "newText": new_name}))
        .collect();
    Ok(json!({"changes": {uri: edits}}))
}
