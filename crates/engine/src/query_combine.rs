//! `query.combine_files`: the files of a query's column of binaries (a folder's `Content`) read the
//! same way and put one after the other, as the Power Query editor's Combine files does (Microsoft
//! Learn, "Combine files overview", "Combine CSV files"): an example file, a query that reads it
//! (Transform Sample File), a function made from that query and tied to it (Transform File), the
//! function called for each file, and what it gives expanded.
//!
//! Role: merge table m-expression query
//!
//! Only the example is read, and the first rows of the files combined to find the columns' types:
//! nothing is loaded, and nothing in the model changes until `query.apply` takes the queries.

use bicraft_data::m::navigate::{Listed, NavItem};
use bicraft_data::m::steps;
use bicraft_data::m::transform::{ident, text as text_literal};
use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str};
use crate::query_steps::{answer, is_taken, limits, query_text, taken_names};

/// Most files listed to choose the example among.
const MAX_FILES: usize = 1_000;
/// Rows of the example shown.
const EXAMPLE_ROWS: usize = 20;
/// The column of the function's tables, before they are expanded.
const TABLES: &str = "Transform File";
/// The column that says which file a row is from.
const SOURCE_NAME: &str = "Source.Name";

/// A file of the list.
struct File {
    name: String,
    folder: Option<String>,
    hidden: bool,
}

impl File {
    /// How a call names it: its folder and its name.
    fn path(&self) -> String {
        format!("{}{}", self.folder.as_deref().unwrap_or_default(), self.name)
    }
}

/// `p`'s keys that say how queries are evaluated.
const CONTEXT: [&str; 3] = ["data_root", "allow_connectors", "timeout_ms"];

/// The call `{expression: m, queries: drafts, …}` of another query command, evaluated as `p` is.
fn call(p: &Value, m: &str, drafts: &[Value]) -> Value {
    let mut c = json!({"expression": m, "queries": drafts});
    for k in CONTEXT {
        if let Some(v) = p.get(k) {
            c[k] = v.clone();
        }
    }
    c
}

/// The files the column `column` of `list` (M text) holds, in their order.
fn files(s: &Session, p: &Value, list: &str, column: &str, drafts: &[Value]) -> Result<Vec<File>, String> {
    let col = text_literal(column);
    let m = format!(
        "let\n    __files =\n{list},\n    __first = Table.FirstN(__files, {MAX_FILES}),\n    \
         __binary = Table.HasColumns(__first, {col}) and \
         List.MatchesAll(Table.Column(Table.FirstN(__first, 1), {col}), each _ is binary),\n    \
         __named = if not __binary then error \"no files\" else Table.SelectColumns(__first, \
         {{\"Name\", \"Folder Path\", \"Attributes\"}}, MissingField.UseNull)\nin\n    \
         #table(type table [Name = text, Folder = text, Hidden = logical], \
         List.Transform(Table.ToRecords(__named), \
         each {{[Name], [Folder Path], [Attributes]?[Hidden]? = true}}))"
    );
    let ev = crate::query_preview::evaluate(s, &call(p, &m, drafts), None, false).map_err(|e| {
        if e.contains("no files") {
            format!(
                "the query has no column `{column}` of files (binary values) at this step: Combine files \
                 reads the list a folder gives, with its Content column"
            )
        } else {
            e
        }
    })?;
    let [names, folders, hidden] = ev.data.columns() else {
        return Err("internal: the files were not listed".into());
    };
    let text = |v: Option<&CellValue>| match v {
        Some(CellValue::Text(t)) => Some(t.clone()),
        _ => None,
    };
    Ok((0..names.values.len())
        .map(|i| File {
            name: text(names.values.get(i)).unwrap_or_default(),
            folder: text(folders.values.get(i)),
            hidden: matches!(hidden.values.get(i), Some(CellValue::Bool(true))),
        })
        .collect())
}

/// The example among `files`: the one `wanted` names (its folder and name, or its name), else the
/// first that is not hidden.
fn example(files: &[File], wanted: Option<&str>) -> Result<usize, String> {
    match wanted {
        Some(w) => files
            .iter()
            .position(|f| f.path() == w)
            .or_else(|| files.iter().position(|f| f.name == w))
            .ok_or_else(|| format!("the query lists no file `{w}`")),
        None => files
            .iter()
            .position(|f| !f.hidden)
            .ok_or_else(|| "the query lists no file: there is nothing to combine".into()),
    }
}

/// The item of the example to read in each file: the one named, else the first that is read.
fn chosen<'i>(listed: &'i Listed, wanted: Option<&str>, file: &str) -> Result<&'i NavItem, String> {
    let items = &listed.items;
    let item = match wanted {
        Some(w) => items
            .iter()
            .find(|i| i.name == w)
            .ok_or_else(|| format!("`{file}` has no item `{w}`"))?,
        None => items
            .iter()
            .find(|i| i.error.is_none() && !i.hidden)
            .or_else(|| items.first())
            .ok_or_else(|| format!("`{file}` holds nothing to read"))?,
    };
    match &item.error {
        Some(e) => Err(format!("`{}` of `{file}` cannot be read: {e}", item.name)),
        None => Ok(item),
    }
}

/// The names of the four queries made: the public ones, with the same number after them when one is
/// taken.
struct Names {
    parameter: String,
    sample: String,
    transform: String,
    function: String,
}

impl Names {
    fn free(taken: &[String]) -> Result<Names, String> {
        (1..=10_000u32)
            .map(|n| {
                let of = |name: &str| match n {
                    1 => name.to_string(),
                    n => format!("{name} ({n})"),
                };
                Names {
                    parameter: format!("Parameter{n}"),
                    sample: of("Sample File"),
                    transform: of("Transform Sample File"),
                    function: of("Transform File"),
                }
            })
            .find(|n| {
                [&n.parameter, &n.sample, &n.transform, &n.function]
                    .iter()
                    .all(|x| !is_taken(taken, x))
            })
            .ok_or_else(|| "no free query name".into())
    }
}

/// The names of the steps added, in English or in BIcraft's own French.
fn step_names(french: bool) -> [&'static str; 6] {
    if french {
        [
            "Fichiers masqués filtrés",
            "Fonction personnalisée appelée",
            "Colonnes renommées",
            "Autres colonnes supprimées",
            "Erreurs supprimées",
            "Colonne de tables développée",
        ]
    } else {
        [
            "Filtered Hidden Files",
            "Invoke Custom Function",
            "Renamed Columns",
            "Removed Other Columns",
            "Removed Errors",
            "Expanded Table Column",
        ]
    }
}

/// A query being written: its text and its last step added.
struct Steps {
    text: String,
    at: String,
}

impl Steps {
    /// Adds the step `named` whose M is `m` of the step before it.
    fn add(&mut self, named: &str, m: impl FnOnce(&str) -> String) -> Result<(), String> {
        let name = steps::steps(&self.text, &limits())?.free_name(&format!("{named}1"));
        let expression = m(&ident(&self.at));
        self.text = steps::insert_step(&self.text, Some(&self.at), &name, &expression, &limits())?;
        self.at = name;
        Ok(())
    }
}

/// `query.combine_files`; see the module docs.
pub(crate) fn query_combine_files(s: &Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "name",
            "partition",
            "expression",
            "of",
            "after",
            "column",
            "file",
            "item",
            "skip_errors",
            "delimiter",
            "encoding",
            "culture",
            "detect_types",
            "names",
            "queries",
            "ui_language",
            "data_root",
            "allow_connectors",
            "timeout_ms",
        ],
    )?;
    let (_, name, text) = query_text(s, p)?;
    let of = opt_str(p, "of")?.unwrap_or(&name).to_string();
    let column = opt_str(p, "column")?.unwrap_or("Content");
    let skip = opt_bool(p, "skip_errors")?.unwrap_or(false);
    let types = opt_bool(p, "detect_types")?.unwrap_or(true);
    let french = opt_str(p, "ui_language")?.is_some_and(|t| {
        t.split(['-', '_'])
            .next()
            .is_some_and(|t| t.eq_ignore_ascii_case("fr"))
    });
    let mut nav = crate::get_data::nav_options(p)?;
    // the types are those of the files put together, found below
    nav.no_types = true;

    let st = steps::steps(&text, &limits())?;
    let after = match opt_str(p, "after")? {
        Some(a) => st
            .steps
            .get(st.find(a).ok_or_else(|| format!("the query has no step `{a}`"))?),
        None => st.last(),
    }
    .ok_or("the query has no steps")?
    .name
    .clone();
    let list = steps::at_step(&text, &after, &limits())?;
    let mut drafts: Vec<Value> = match p.get("queries") {
        None | Some(Value::Null) => Vec::new(),
        Some(v) => v.as_array().cloned().ok_or("`queries` must be a list")?,
    };

    // the example file
    let all = files(s, p, &list, column, &drafts)?;
    let at = example(&all, opt_str(p, "file")?)?;
    let file = all.get(at).ok_or("internal: file index out of range")?;
    if file.name.is_empty() {
        return Err(
            "the query has no column `Name` with the files' names: their extension says how they are read"
                .into(),
        );
    }
    let mut taken = taken_names(s, p)?;
    taken.push(of.clone());
    let names = Names::free(&taken)?;
    let place = match (at, &file.folder) {
        (0, _) => "0".to_string(),
        (_, Some(folder)) => format!(
            "[#\"Folder Path\"={},Name={}]",
            text_literal(folder),
            text_literal(&file.name)
        ),
        (_, None) => format!("[Name={}]", text_literal(&file.name)),
    };
    let sample = steps::insert_step(
        &list,
        Some(&after),
        &st.free_name("Navigation1"),
        &format!(
            "{}{{{place}}}{}",
            ident(&after),
            bicraft_data::m::transform::field(column)
        ),
        &limits(),
    )?;
    let sample_ref = ident(&names.sample);
    let parameter = format!(
        "{sample_ref} meta [IsParameterQuery=true, BinaryIdentifier={sample_ref}, Type=\"Binary\", \
         IsParameterQueryRequired=true]"
    );
    let query = |name: &str, m: &str| json!({"name": name, "expression": m});
    drafts.push(query(&names.sample, &sample));
    drafts.push(query(&names.parameter, &parameter));

    // what it holds, and the item read in every file
    let read = ident(&names.parameter);
    let listed = crate::query_preview::binary_items(s, &call(p, &read, &drafts), &file.name, &nav)
        .map_err(|e| format!("the example file `{}`: {e}", file.name))?;
    let item = chosen(&listed, opt_str(p, "item")?, &file.name)?;
    let transform = &item.m;
    let shown = {
        let mut c = call(p, transform, &drafts);
        c["limit"] = json!(EXAMPLE_ROWS);
        crate::query_preview::query_preview(s, &c)
            .map_err(|e| format!("the example file `{}`: {e}", file.name))?
    };
    let function = crate::query_function::function_text(&[format!("{read} as binary")], transform);
    drafts.push(query(&names.transform, transform));
    drafts.push(query(&names.function, &function));

    // the function called for each file
    let own = |c: &str| {
        shown["columns"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|x| x["name"] == c)
    };
    let mut source_name = SOURCE_NAME.to_string();
    while own(&source_name) {
        source_name.push_str(".1");
    }
    let called = ident(&names.function);
    let content = bicraft_data::m::transform::field(column);
    let [hidden, invoke, rename, keep, errors, expand] = step_names(french);
    let mut out = Steps { text, at: after };
    out.add(hidden, |p| {
        format!("Table.SelectRows({p}, each [Attributes]?[Hidden]? <> true)")
    })?;
    out.add(invoke, |p| {
        format!("Table.AddColumn({p}, \"{TABLES}\", each {called}({content}))")
    })?;
    out.add(rename, |p| {
        format!(
            "Table.RenameColumns({p}, {{\"Name\", {}}})",
            text_literal(&source_name)
        )
    })?;
    out.add(keep, |p| {
        format!(
            "Table.SelectColumns({p}, {{{}, \"{TABLES}\"}})",
            text_literal(&source_name)
        )
    })?;
    if skip {
        out.add(errors, |p| {
            format!("Table.RemoveRowsWithErrors({p}, {{\"{TABLES}\"}})")
        })?;
    }
    out.add(expand, |p| {
        format!("Table.ExpandTableColumn({p}, \"{TABLES}\", Table.ColumnNames({called}({sample_ref})))")
    })?;

    // the types, from the first rows of the files put together
    let mut warnings: Vec<Value> = Vec::new();
    if types {
        let so_far = steps::at_step(&out.text, &out.at, &limits())?;
        match crate::query_detect::query_detect_types(s, &call(p, &so_far, &drafts)) {
            Ok(v) => {
                if !v["change_type"].is_null() {
                    let t = crate::query_steps::with_step(
                        &out.text,
                        &out.at,
                        &v["change_type"],
                        opt_str(p, "ui_language")?,
                    )?;
                    (out.text, out.at) = t;
                }
                warnings.extend(v["warnings"].as_array().into_iter().flatten().cloned());
            }
            Err(e) => warnings.push(json!({"kind": "not_combined", "message": e})),
        }
    }

    // where the editor puts them: a group for the query, the ones not meant to be changed below it
    let group = format!("Transform File from {}", of.replace('\\', " "));
    let helpers = format!("{group}\\Helper Queries");
    let made = [
        (&names.parameter, parameter.as_str(), &helpers),
        (&names.sample, &sample, &helpers),
        (&names.function, &function, &helpers),
        (&names.transform, transform, &group),
    ];
    let mut queries: Vec<Value> = made
        .iter()
        .map(|(n, m, g)| json!({"name": n, "expression": m, "group": g, "load": false}))
        .collect();
    if let Some(f) = queries.get_mut(2) {
        f["function_of"] = json!(names.transform);
    }
    let mut v = answer(s, &of, out.text, Some(&out.at))?;
    v["queries"] = json!(queries);
    v["column"] = json!(column);
    v["file"] = json!(file.path());
    v["files"] = all.iter().filter(|f| !f.hidden).map(File::path).collect();
    v["items"] = listed
        .items
        .iter()
        .map(|i| json!({"name": i.name, "kind": i.kind, "error": i.error}))
        .collect();
    v["item"] = json!(item.name);
    v["example"] =
        json!({"columns": shown["columns"], "rows": shown["rows"], "truncated": shown["truncated"]});
    v["warnings"] = json!(warnings);
    Ok(v)
}
