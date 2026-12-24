//! Renaming a table, column or measure from an editor: one workspace edit over the project's
//! files. The engine's rename (`table.rename`, `column.rename`, `measure.rename`) runs on a copy
//! of the model first, so a name it refuses is refused here with its message. The edit then
//! rewrites what that rename rewrites, where the files write it: every DAX reference (the DAX
//! rename's own replacements, in the TMDL files' expressions and the open `.dax` files), the
//! object's declaration, and the TMDL entries that name it (`ref table`, relationships' columns,
//! `sortByColumn`, hierarchy levels, row filters' tables, perspectives). The TMDL files so edited
//! are read back and must give the model the engine's rename gives (names, DAX, relationships,
//! sort-by columns); when they do not, the rename is refused rather than half done.
//! Role: edit measure column table tmdl (cli)

use std::collections::BTreeMap;
use std::ops::Range;

use bicraft_dax::Span;
use bicraft_dax::deps::ObjectRef;
use bicraft_dax::rename::Renamer;
use bicraft_engine::Session;
use bicraft_model::SemanticModel;
use serde_json::{Value, json};

use crate::embedded::{self, Code};
use crate::position::{self, Pos, range};
use crate::project::Project;
use crate::refs::{dax_file_edits, file_uri};

/// One replacement in a text: its bytes and the new text.
pub type Replace = (Range<usize>, String);
/// A replacement between two places of a file.
pub type PlacedEdit = (Pos, Pos, String);

/// The engine's rename of `target` to `new_name`, on a copy of `model`: the renamed model, or the
/// engine's refusal.
fn engine_rename(model: &SemanticModel, target: &ObjectRef, new_name: &str) -> Result<SemanticModel, String> {
    let (id, params) = match target {
        ObjectRef::Table { name } => ("table.rename", json!({"name": name, "new_name": new_name})),
        ObjectRef::Column { table, name } => (
            "column.rename",
            json!({"table": table, "name": name, "new_name": new_name}),
        ),
        ObjectRef::Measure { table, name } => (
            "measure.rename",
            json!({"table": table, "name": name, "new_name": new_name}),
        ),
        ObjectRef::RowFilter { .. } => return Err("a row filter has no name to rename".to_string()),
    };
    engine_run(model, id, &params)
}

/// Runs the engine command `id` on a copy of `model`: the model it leaves, or its refusal.
pub fn engine_run(model: &SemanticModel, id: &str, params: &Value) -> Result<SemanticModel, String> {
    let mut s = Session::new();
    s.model = Some(model.clone());
    s.execute(id, params)?;
    s.model.ok_or_else(|| format!("`{id}` left no model"))
}

/// The bytes of the name written after an entry's keyword on its line (`measure 'A b' = …`,
/// `ref table Sales`); `None` when the line does not start that way.
pub fn declared_name(line: &str) -> Option<Range<usize>> {
    let lead = line.len().saturating_sub(line.trim_start().len());
    let mut at = lead;
    let word_end = |from: usize| -> usize {
        line.get(from..).map_or(from, |s| {
            from.saturating_add(
                s.find(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .unwrap_or(s.len()),
            )
        })
    };
    let skip_space = |from: usize| -> usize {
        line.get(from..).map_or(from, |s| {
            from.saturating_add(s.len().saturating_sub(s.trim_start().len()))
        })
    };
    let first = word_end(at);
    if line.get(at..first).is_some_and(|w| w.eq_ignore_ascii_case("ref")) {
        at = skip_space(first);
    }
    at = skip_space(word_end(at));
    let rest = line.get(at..)?;
    let len = name_len(rest)?;
    Some(at..at.saturating_add(len))
}

/// The length of the name `s` starts with: `'…'` (with `''`) or a run up to white space, `=`,
/// `:` or `.`.
fn name_len(s: &str) -> Option<usize> {
    if let Some(inner) = s.strip_prefix('\'') {
        let mut i = 0usize;
        let b = inner.as_bytes();
        while let Some(&c) = b.get(i) {
            if c == b'\'' {
                if b.get(i.saturating_add(1)) == Some(&b'\'') {
                    i = i.saturating_add(2);
                    continue;
                }
                return Some(i.saturating_add(2));
            }
            i = i.saturating_add(1);
        }
        return None;
    }
    let n = s
        .find(|c: char| c.is_whitespace() || matches!(c, '=' | ':' | '.'))
        .unwrap_or(s.len());
    (n > 0).then_some(n)
}

/// A name as written, unquoted.
fn unquote(s: &str) -> String {
    match s.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')) {
        Some(inner) => inner.replace("''", "'"),
        None => s.to_string(),
    }
}

/// The parts of a property's dotted value on its line (`fromColumn: Sales.'Unit Price'`): each
/// part's bytes in the line and its unquoted name.
fn value_parts(line: &str) -> Vec<(Range<usize>, String)> {
    let Some(colon) = line.find(':') else {
        return Vec::new();
    };
    let mut at = colon.saturating_add(1);
    at = at.saturating_add(
        line.get(at..)
            .map_or(0, |s| s.len().saturating_sub(s.trim_start().len())),
    );
    let mut out = Vec::new();
    while let Some(rest) = line.get(at..) {
        let Some(len) = name_len(rest) else { break };
        let end = at.saturating_add(len);
        out.push((at..end, unquote(line.get(at..end).unwrap_or(""))));
        if line.get(end..end.saturating_add(1)) != Some(".") {
            break;
        }
        at = end.saturating_add(1);
    }
    out
}

/// The replacements in one TMDL file for the entries that name `target`, outside DAX.
fn entry_edits(file: &str, text: &str, target: &ObjectRef, new_name: &str) -> Vec<Replace> {
    let Ok(doc) = bicraft_tmdl::parse(file, text) else {
        return Vec::new();
    };
    let new = bicraft_tmdl::quote_name(new_name);
    let eq = |a: Option<&str>, b: &str| a.is_some_and(|a| a.eq_ignore_ascii_case(b));
    let mut out = Vec::new();
    // (entry, its table, the name of the perspective table or hierarchy level it is in, its parent's kind)
    let mut stack: Vec<(usize, Option<String>, Option<String>, String)> = doc
        .roots
        .iter()
        .rev()
        .map(|&r| (r, None, None, String::new()))
        .collect();
    while let Some((id, table, holder, parent)) = stack.pop() {
        let Some(n) = doc.node(id) else { continue };
        let table_here = if n.kind == "table" && !n.is_ref {
            n.name.clone()
        } else {
            table.clone()
        };
        let holder_here = if n.kind == "perspectivetable" {
            n.name.clone()
        } else {
            holder.clone()
        };
        for &c in n.children.iter().rev() {
            stack.push((c, table_here.clone(), holder_here.clone(), n.kind.clone()));
        }
        let line_index = n.line.saturating_sub(1);
        let start = position::line_start(text, line_index);
        let line = position::line_text(text, line_index);
        let name = n.name.as_deref();
        // the entry's own name
        let names_it = match target {
            ObjectRef::Table { name: t } => {
                matches!(n.kind.as_str(), "table" | "tablepermission" | "perspectivetable") && eq(name, t)
            }
            ObjectRef::Column { table: t, name: c } => {
                (n.kind == "column" && !n.is_ref && eq(table.as_deref(), t) && eq(name, c))
                    || (n.kind == "perspectivecolumn" && eq(holder.as_deref(), t) && eq(name, c))
            }
            ObjectRef::Measure { table: t, name: m } => {
                (n.kind == "measure" && eq(table.as_deref(), t) && eq(name, m))
                    || (n.kind == "perspectivemeasure" && eq(holder.as_deref(), t) && eq(name, m))
            }
            ObjectRef::RowFilter { .. } => false,
        };
        if names_it
            && let Some(r) = declared_name(line)
            && eq(
                line.get(r.clone()).map(unquote).as_deref(),
                name.unwrap_or_default(),
            )
        {
            out.push((
                start.saturating_add(r.start)..start.saturating_add(r.end),
                new.clone(),
            ));
            continue;
        }
        // a property naming it
        let parts = match n.kind.as_str() {
            "fromcolumn" | "tocolumn" if parent == "relationship" => value_parts(line),
            "sortbycolumn" | "column" if n.name.is_none() => value_parts(line),
            _ => continue,
        };
        let edit = match (target, parts.as_slice()) {
            (ObjectRef::Table { name: t }, [(r, x), _]) if eq(Some(x), t) => Some(r.clone()),
            (ObjectRef::Column { table: t, name: c }, [(_, xt), (r, x)]) => {
                (eq(Some(xt), t) && eq(Some(x), c)).then(|| r.clone())
            }
            // a column of the entry's own table: sortByColumn, a hierarchy level's column
            (ObjectRef::Column { table: t, name: c }, [(r, x)])
                if (n.kind == "sortbycolumn" || parent == "level")
                    && eq(table.as_deref(), t)
                    && eq(Some(x), c) =>
            {
                Some(r.clone())
            }
            _ => None,
        };
        if let Some(r) = edit {
            out.push((
                start.saturating_add(r.start)..start.saturating_add(r.end),
                new.clone(),
            ));
        }
    }
    out
}

/// The DAX replacements in one TMDL file: where each starts and ends in the file, and its text.
fn dax_edits(
    renamer: &Renamer,
    file: &str,
    text: &str,
    target: &ObjectRef,
    new_name: &str,
) -> Vec<PlacedEdit> {
    let mut out = Vec::new();
    for e in embedded::find(text, file) {
        if e.code != Code::Dax {
            continue;
        }
        let Some((edits, _)) = renamer.edits(&e.text, e.site(), target, new_name) else {
            continue;
        };
        for (span, new) in edits {
            out.push((e.file_pos(text, span.start), e.file_pos(text, span.end), new));
        }
    }
    out
}

/// Applies replacements (any order; overlapping ones after the first dropped) to a text.
fn apply(text: &str, mut edits: Vec<Replace>) -> String {
    edits.sort_by_key(|(r, _)| r.start);
    let mut out = String::with_capacity(text.len());
    let mut at = 0usize;
    for (r, new) in edits {
        if r.start < at || r.end < r.start {
            continue;
        }
        out.push_str(text.get(at..r.start).unwrap_or_default());
        out.push_str(&new);
        at = r.end;
    }
    out.push_str(text.get(at..).unwrap_or_default());
    out
}

/// What an edit of the TMDL files must leave as the engine leaves it: the tables' names, their
/// columns' and measures' names and DAX, sort-by columns, calculated tables' DAX, relationships
/// (and whether each is active), row filters and user-defined functions.
pub fn summary(m: &SemanticModel) -> Vec<String> {
    let mut out = Vec::new();
    for t in &m.tables {
        out.push(format!("table {}", t.name));
        for c in &t.columns {
            out.push(format!(
                "column {}[{}] = {:?} sort {:?}",
                t.name, c.name, c.expression, c.sort_by_column
            ));
        }
        for x in &t.measures {
            out.push(format!("measure {}[{}] = {}", t.name, x.name, x.expression));
        }
        if let Some(e) = bicraft_dax::deps::calculated_table_expression(t) {
            out.push(format!("calculated {} = {e}", t.name));
        }
    }
    for r in &m.relationships {
        out.push(format!(
            "relationship {}.{} -> {}.{} active {}",
            r.from_table, r.from_column, r.to_table, r.to_column, r.is_active
        ));
    }
    for r in &m.roles {
        for p in &r.table_permissions {
            out.push(format!(
                "filter {} {} = {:?}",
                r.name, p.table, p.filter_expression
            ));
        }
    }
    for name in bicraft_dax::udf::model_function_names(m) {
        let text = bicraft_dax::udf::model_function(m, &name).map(|f| f.1);
        out.push(format!("function {name} = {}", text.unwrap_or_default()));
    }
    out.sort();
    out
}

/// The project's model, or why nothing in it can be renamed.
pub fn model_of(project: &Project) -> Result<&SemanticModel, String> {
    project
        .session
        .model
        .as_ref()
        .ok_or_else(|| "the model could not be read, so nothing can be renamed".to_string())
}

/// What a rename replaces in each text.
pub struct Edits<'a> {
    /// In the DAX of a TMDL file (its name, its text): places in the file.
    pub dax: &'a dyn Fn(&str, &str) -> Vec<PlacedEdit>,
    /// In a TMDL file's own entries.
    pub entries: &'a dyn Fn(&str, &str) -> Vec<Replace>,
    /// In the text of an open `.dax` file.
    pub query: &'a dyn Fn(&str) -> Vec<(Span, String)>,
}

/// The workspace edit that renames `target` to `new_name` across the project's TMDL files and
/// `open`, its open `.dax` files (URI, text); the engine's refusal, or why the files cannot follow.
pub fn rename(
    project: &Project,
    target: &ObjectRef,
    new_name: &str,
    open: &[(String, String)],
) -> Result<Value, String> {
    let model = model_of(project)?;
    let renamed = engine_rename(model, target, new_name)?;
    let renamer = Renamer::new(model);
    let edits = Edits {
        dax: &|file, text| dax_edits(&renamer, file, text, target, new_name),
        entries: &|file, text| entry_edits(file, text, target, new_name),
        query: &|text| dax_file_edits(model, &renamer, text, target, new_name),
    };
    workspace_edit(project, &renamed, &edits, open)
}

/// The workspace edit that makes `edits` in the project's TMDL files and in `open`, its open
/// `.dax` files (URI, text), once the files so edited read as `renamed`, the model as the engine's
/// rename leaves it.
pub fn workspace_edit(
    project: &Project,
    renamed: &SemanticModel,
    edits: &Edits,
    open: &[(String, String)],
) -> Result<Value, String> {
    let def = project
        .definition()
        .ok_or_else(|| "renaming needs a model saved as TMDL files (a `definition/` folder)".to_string())?;
    let mut changes: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut edited = Vec::new();
    for (file, text) in &project.docs {
        let mut replaces: Vec<Replace> = Vec::new();
        let mut text_edits = Vec::new();
        for (start, end, new) in (edits.dax)(file, text) {
            text_edits.push(json!({"range": range(start, end), "newText": new}));
            // back to the file's bytes, for reading the edited files
            let a = position::offset(text, start);
            let b = position::offset(text, end);
            replaces.push((a..b, new));
        }
        for (r, new) in (edits.entries)(file, text) {
            text_edits.push(json!({
                "range": range(position::position(text, r.start), position::position(text, r.end)),
                "newText": new,
            }));
            replaces.push((r, new));
        }
        edited.push((file.clone(), apply(text, replaces)));
        if !text_edits.is_empty() {
            changes.insert(file_uri(def, file), text_edits);
        }
    }
    // the files so edited must read as the engine's rename leaves the model
    let reread = bicraft_tmdl::read_documents(&edited)
        .map_err(|e| format!("the renamed TMDL files would not read: {e}; rename it in BIcraft instead"))?;
    if summary(&reread) != summary(renamed) {
        return Err(
            "the TMDL files name this object where this server cannot rewrite it; rename it in BIcraft, \
             which rewrites the whole model"
                .to_string(),
        );
    }
    for (uri, text) in open {
        let text_edits: Vec<Value> = (edits.query)(text)
            .into_iter()
            .map(|(span, new)| {
                let at = |b: usize| position::position(text, b);
                json!({"range": range(at(span.start), at(span.end)), "newText": new})
            })
            .collect();
        if !text_edits.is_empty() {
            changes.entry(uri.clone()).or_default().extend(text_edits);
        }
    }
    Ok(json!({"changes": changes}))
}
