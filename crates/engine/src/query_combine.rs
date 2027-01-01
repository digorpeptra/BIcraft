//! `query.combine_files`: the files of a query's column of binaries (a folder's `Content`) read the
//! same way and put one after the other, as the Power Query editor's Combine files does (Microsoft
//! Learn, "Combine files overview", "Combine CSV files"): an example file, a query that reads it
//! (Transform Sample File), a function made from that query and tied to it (Transform File), the
//! function called for each file, and what it gives expanded.
//!
//! Role: merge table m-expression query
//!
//! Only the example is read, the columns of the other files ([`other_columns`], within limits) and the
//! first rows of the files combined to find the columns' types: nothing is loaded, and nothing in the model changes until `query.apply` takes the queries.

use bicraft_data::m::navigate::{Listed, NavItem, database_file};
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
/// Most files whose columns are compared with the example's, and most bytes of them: each is read.
pub(crate) const COMPARED_FILES: usize = 200;
const COMPARED_BYTES: u64 = 32 << 20;
/// Most files compared when each is a request to a server.
const COMPARED_FAR: usize = 10;
/// Longest the comparison may take, in milliseconds.
const COMPARED_MS: u64 = 10_000;
/// Most columns told one by one.
const TOLD_COLUMNS: usize = 10;
/// The column of the function's tables, before they are expanded.
const TABLES: &str = "Transform File";
/// The column that says which file a row is from.
const SOURCE_NAME: &str = "Source.Name";

/// A file of the list.
struct File {
    name: String,
    folder: Option<String>,
    hidden: bool,
    /// Its size, when the list gives it.
    bytes: Option<u64>,
}

impl File {
    /// How a call names it: its folder and its name.
    fn path(&self) -> String {
        format!("{}{}", self.folder.as_deref().unwrap_or_default(), self.name)
    }
}

/// What the function is given of a file of the list, `row` being the list's row (nothing inside `each`): its bytes,
/// or its path for a database, which a driver reads where it is.
fn given(row: &str, column: &str, by_path: bool) -> String {
    match by_path {
        true => format!("{row}[Folder Path] & {row}[Name]"),
        false => format!("{row}{}", bicraft_data::m::transform::field(column)),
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
         #table(type table [Name = text, Folder = text, Hidden = logical, Size = Int64.Type], \
         List.Transform(Table.ToRecords(__named), \
         each {{[Name], [Folder Path], [Attributes]?[Hidden]? = true, [Attributes]?[Size]?}}))"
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
    let [names, folders, hidden, sizes] = ev.data.columns() else {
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
            bytes: match sizes.values.get(i) {
                Some(CellValue::Int(n)) => u64::try_from(*n).ok(),
                _ => None,
            },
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

/// What the files hold beside the example's columns ([`other_columns`]).
#[derive(Default)]
struct Others {
    /// A column the example lacks, and the files that have it.
    more: Vec<(String, Vec<String>)>,
    /// A column of the example, and the files that lack it.
    fewer: Vec<(String, Vec<String>)>,
    /// How many files were compared with the example.
    compared: usize,
    /// How many were not: more than are read for this.
    left: usize,
}

impl Others {
    fn add(to: &mut Vec<(String, Vec<String>)>, column: &str, file: &str) {
        match to.iter_mut().find(|(c, _)| c == column) {
            Some((_, files)) => files.push(file.to_string()),
            None => to.push((column.to_string(), vec![file.to_string()])),
        }
    }

    /// What is said of them; `kept`: the columns the example lacks are kept.
    fn warnings(&self, kept: bool) -> Vec<Value> {
        let first = |files: &[String]| {
            let others = files.len().saturating_sub(1);
            (files.first().cloned().unwrap_or_default(), others)
        };
        let mut out = Vec::new();
        let more = if kept { &[][..] } else { self.more.as_slice() };
        for (column, files) in more.iter().take(TOLD_COLUMNS) {
            let message = match first(files) {
                (file, 0) => format!(
                    "the column `{column}` of `{file}` is left out: the example file does not have it"
                ),
                (file, n) => format!(
                    "the column `{column}` of `{file}` and {n} more is left out: the example file does not have it"
                ),
            };
            out.push(json!({"kind": "left_out", "column": column, "files": files, "message": message}));
        }
        for (column, files) in self.fewer.iter().take(TOLD_COLUMNS) {
            let message = match first(files) {
                (file, 0) => {
                    format!("the column `{column}` is blank for the rows of `{file}`, which does not have it")
                }
                (file, n) => format!(
                    "the column `{column}` is blank for the rows of `{file}` and {n} more, which does not have it"
                ),
            };
            out.push(json!({"kind": "blank", "column": column, "files": files, "message": message}));
        }
        let untold = more.len().saturating_sub(TOLD_COLUMNS) + self.fewer.len().saturating_sub(TOLD_COLUMNS);
        if untold > 0 {
            out.push(json!({"kind": "left_out", "message": format!("{untold} more columns are not in every file")}));
        }
        if self.left > 0 {
            out.push(json!({"kind": "not_compared", "message": format!(
                "the columns of {} more files were not compared with the example's: a column only they have is \
                 left out", self.left)}));
        }
        out
    }
}

/// The columns of the files of `list` beside those of the example, `all[at]`: what `called`, the function, gives
/// for each. A file that cannot be read has none to compare; the files past the limits are counted.
fn other_columns(
    s: &Session,
    p: &Value,
    (list, column, called, by_path): (&str, &str, &str, bool),
    (all, at): (&[File], usize),
    drafts: &[Value],
) -> Result<Others, String> {
    let shown: Vec<(usize, &File)> = all.iter().enumerate().filter(|(_, f)| !f.hidden).collect();
    let far = shown
        .iter()
        .any(|(_, f)| f.folder.as_deref().is_some_and(|d| d.contains("://")));
    let most = if far { COMPARED_FAR } else { COMPARED_FILES };
    let mut out = Others::default();
    let mut read = 0u64;
    let mut places = vec![at];
    for (i, f) in shown.iter().filter(|(i, _)| *i != at) {
        // (a file whose size is not known counts as one of a megabyte)
        let bytes = read.saturating_add(f.bytes.unwrap_or(1 << 20));
        if places.len() > most || bytes > COMPARED_BYTES {
            out.left = out.left.saturating_add(1);
            continue;
        }
        read = bytes;
        places.push(*i);
    }
    if places.len() < 2 {
        return Ok(out);
    }
    let numbers: Vec<String> = places.iter().map(ToString::to_string).collect();
    let columns = match by_path {
        true => "\"Folder Path\", \"Name\"".to_string(),
        false => text_literal(column),
    };
    let given = given("r", column, by_path);
    let m = format!(
        "let\n    __files =\n{list},\n    __first = List.Buffer(Table.ToRecords(Table.SelectColumns(Table.FirstN(__files, \
         {MAX_FILES}), {{{}}}))),\n    __of = (i) => let r = __first{{i}}, n = try Table.ColumnNames({called}({given})) \
         otherwise {{}} in List.Transform(n, each {{i, _}})\nin\n    \
         #table(type table [File = Int64.Type, Column = text], List.Combine(List.Transform({{{}}}, __of)))",
        columns,
        numbers.join(", ")
    );
    let mut c = call(p, &m, drafts);
    let asked = p.get("timeout_ms").and_then(Value::as_u64).unwrap_or(COMPARED_MS);
    c["timeout_ms"] = json!(asked.min(COMPARED_MS));
    let ev = crate::query_preview::evaluate(s, &c, None, false)?;
    let [files, columns] = ev.data.columns() else {
        return Err("internal: the files' columns were not listed".into());
    };
    let mut held: Vec<(usize, Vec<&str>)> = Vec::new();
    for pair in files.values.iter().zip(&columns.values) {
        let (CellValue::Int(i), CellValue::Text(c)) = pair else {
            continue;
        };
        let Ok(i) = usize::try_from(*i) else { continue };
        match held.last_mut() {
            Some((last, columns)) if *last == i => columns.push(c),
            _ => held.push((i, vec![c])),
        }
    }
    let Some(example) = held.iter().find(|(i, _)| *i == at).map(|(_, c)| c.clone()) else {
        return Ok(out);
    };
    for (i, columns) in held.iter().filter(|(i, _)| *i != at) {
        let path = all.get(*i).map(File::path).unwrap_or_default();
        out.compared = out.compared.saturating_add(1);
        for c in columns.iter().filter(|c| !example.contains(*c)) {
            Others::add(&mut out.more, c, &path);
        }
        for c in example.iter().filter(|c| !columns.contains(*c)) {
            Others::add(&mut out.fewer, c, &path);
        }
    }
    Ok(out)
}

/// The columns kept beside the example's, as they are named in their files and in the query: a model has no two
/// columns whose names differ by their case only.
fn kept_names(example: &Value, more: &[(String, Vec<String>)], source: &str) -> (Vec<String>, Vec<String>) {
    let columns = example["columns"].as_array().into_iter().flatten();
    let mut taken: Vec<String> = columns
        .filter_map(|c| c["name"].as_str())
        .chain([source])
        .map(str::to_lowercase)
        .collect();
    let mut new = Vec::with_capacity(more.len());
    for (column, _) in more {
        let mut name = column.clone();
        let mut n = 1u32;
        while taken.contains(&name.to_lowercase()) {
            name = format!("{column}.{n}");
            n = n.saturating_add(1);
        }
        taken.push(name.to_lowercase());
        new.push(name);
    }
    (more.iter().map(|(c, _)| c.clone()).collect(), new)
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
            "all_columns",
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
    let every = opt_bool(p, "all_columns")?.unwrap_or(false);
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
    let by_path = database_file(&file.name);
    if by_path && file.folder.as_deref().is_none_or(|d| d.contains("://")) {
        return Err(format!(
            "`{}` is a database, which is read from a file on this machine only: download the files, then combine \
             their folder",
            file.name
        ));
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
        &given(&format!("{}{{{place}}}", ident(&after)), column, by_path),
        &limits(),
    )?;
    let sample_ref = ident(&names.sample);
    let parameter = match by_path {
        true => {
            format!("{sample_ref} meta [IsParameterQuery=true, Type=\"Text\", IsParameterQueryRequired=true]")
        }
        false => format!(
            "{sample_ref} meta [IsParameterQuery=true, BinaryIdentifier={sample_ref}, Type=\"Binary\", \
             IsParameterQueryRequired=true]"
        ),
    };
    let query = |name: &str, m: &str| json!({"name": name, "expression": m});
    drafts.push(query(&names.sample, &sample));
    drafts.push(query(&names.parameter, &parameter));

    // what it holds, and the item read in every file
    let read = ident(&names.parameter);
    let c = call(p, &read, &drafts);
    let listed = match by_path {
        true => crate::query_preview::database_items(s, &c, &file.path(), &nav),
        false => crate::query_preview::binary_items(s, &c, &file.name, &nav),
    };
    let listed = listed.map_err(|e| format!("the example file `{}`: {e}", file.name))?;
    let item = chosen(&listed, opt_str(p, "item")?, &file.name)?;
    let transform = &item.m;
    let shown = {
        let mut c = call(p, transform, &drafts);
        c["limit"] = json!(EXAMPLE_ROWS);
        crate::query_preview::query_preview(s, &c)
            .map_err(|e| format!("the example file `{}`: {e}", file.name))?
    };
    let function = crate::query_function::function_text(
        &[format!("{read} as {}", if by_path { "text" } else { "binary" })],
        transform,
    );
    drafts.push(query(&names.transform, transform));
    drafts.push(query(&names.function, &function));

    // the function called for each file
    let called = ident(&names.function);
    let content = given("", column, by_path);
    let [hidden, invoke, rename, keep, errors, expand] = step_names(french);
    let mut warnings: Vec<Value> = Vec::new();
    let others = match other_columns(s, p, (&list, column, &called, by_path), (&all, at), &drafts) {
        Ok(o) => o,
        Err(e) if s.is_cancelled() => return Err(e),
        Err(e) => {
            warnings.push(json!({"kind": "not_compared", "message": format!(
                "the columns of the other files were not compared with the example's: {e}")}));
            Others::default()
        }
    };
    warnings.extend(others.warnings(every));
    let own = |c: &str| {
        shown["columns"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|x| x["name"] == c)
            || (every && others.more.iter().any(|(x, _)| x == c))
    };
    let mut source_name = SOURCE_NAME.to_string();
    while own(&source_name) {
        source_name.push_str(".1");
    }
    // the columns the tables are expanded to: the example's, then those kept of the others
    let mut columns = format!("Table.ColumnNames({called}({sample_ref}))");
    if every && !others.more.is_empty() {
        let (more, new) = kept_names(&shown, &others.more, &source_name);
        let of = |names: &[String]| {
            let names: Vec<String> = names.iter().map(|c| text_literal(c)).collect();
            format!("{columns} & {{{}}}", names.join(", "))
        };
        columns = match more == new {
            true => of(&more),
            false => format!("{}, {}", of(&more), of(&new)),
        };
    }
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
        format!("Table.ExpandTableColumn({p}, \"{TABLES}\", {columns})")
    })?;

    // the types, from the first rows of the files put together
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
    v["other_columns"] = others.more.iter().map(|(c, _)| c.as_str()).collect();
    v["files_compared"] = json!(others.compared);
    v["warnings"] = json!(warnings);
    Ok(v)
}
