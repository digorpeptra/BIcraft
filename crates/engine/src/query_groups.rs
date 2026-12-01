//! Query groups and Enable load of the Power Query editor (gap G67):
//!
//! - `query_group.add`, `query_group.rename`, `query_group.remove`: the model's query groups
//!   (TMSL `model.queryGroups[]` `{folder, description}`, TMDL `queryGroup`, the `QueryGroup`
//!   rows of a PBIX's metadata; docs/formats/metadata-sqlitedb.md, docs/formats/tmdl.md). A
//!   nested group's folder is its path, `Parent\Child`. Removing a group moves its queries and
//!   subgroups up to its parent (none at the top level): no query is deleted;
//! - `query.set_group`: a query moved into a group or out of every group: a shared expression's
//!   `queryGroup`, or the `queryGroup` of each M partition of a table;
//! - `query.set_load`: Enable load. A model's loaded query is a table with an M partition, a
//!   query that is not loaded a shared M expression (TMSL `expressions`, kind `m`), so turning
//!   load off makes the table's query a shared expression and turning it on loads the shared
//!   expression into a new import table (its rows run by bicraft's M evaluator).
//!
//! Each is one edit (one undo step), applied to the model at once.

use bicraft_model::SemanticModel;
use serde_json::{Map, Value, json};

use crate::Session;
use crate::edit::{Edit, apply, check_name};
use crate::mquery::is_m;
use crate::params::{allow, opt_bool, opt_str, str_param};

/// Most query groups a model keeps.
const MAX_GROUPS: usize = 10_000;
/// The separator of a nested group's path.
const SEP: char = '\\';

/// The model's `queryGroups` list (created when absent).
fn group_list(m: &mut SemanticModel) -> Result<&mut Vec<Value>, String> {
    let v = m
        .extra
        .entry("queryGroups")
        .or_insert_with(|| Value::Array(Vec::new()));
    if !v.is_array() {
        *v = Value::Array(Vec::new());
    }
    v.as_array_mut()
        .ok_or_else(|| "internal: queryGroups is not a list".to_string())
}

fn folder_of(g: &Value) -> Option<&str> {
    g.get("folder").and_then(Value::as_str)
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The group of table `t`: its first M partition's `queryGroup`.
pub(crate) fn table_group(t: &bicraft_model::Table) -> Option<&str> {
    t.partitions
        .iter()
        .find(|p| is_m(&p.source_type))
        .and_then(|p| p.extra.get("queryGroup"))
        .and_then(Value::as_str)
}

/// The model's query groups `[{folder, description}]`: those it lists, then any a query names
/// that it does not list, in model order.
pub(crate) fn groups(m: &SemanticModel) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut push = |folder: &str, description: Option<&Value>| {
        if seen.iter().any(|s| same(s, folder)) {
            return;
        }
        seen.push(folder.to_string());
        out.push(json!({"folder": folder, "description": description.cloned().unwrap_or(Value::Null)}));
    };
    for g in m
        .extra
        .get("queryGroups")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_GROUPS)
    {
        if let Some(f) = folder_of(g) {
            push(f, g.get("description"));
        }
    }
    let named = m
        .expressions
        .iter()
        .filter_map(|e| e.extra.get("queryGroup").and_then(Value::as_str))
        .chain(m.tables.iter().filter_map(table_group));
    for f in named.take(MAX_GROUPS) {
        push(f, None);
    }
    out
}

/// Whether the model has group `folder` (listed or named by a query).
fn has_group(m: &SemanticModel, folder: &str) -> bool {
    groups(m)
        .iter()
        .any(|g| folder_of(g).is_some_and(|f| same(f, folder)))
}

/// Lists `folder` and its parents in `queryGroups` when they are not listed yet.
fn ensure_group(m: &mut SemanticModel, folder: &str) -> Result<(), String> {
    let mut path = String::new();
    for (i, part) in folder.split(SEP).enumerate() {
        if i > 0 {
            path.push(SEP);
        }
        path.push_str(part);
        let list = group_list(m)?;
        if !list.iter().any(|g| folder_of(g).is_some_and(|f| same(f, &path))) {
            if list.len() >= MAX_GROUPS {
                return Err(format!("the model has {MAX_GROUPS} query groups already"));
            }
            list.push(json!({"folder": path}));
        }
    }
    Ok(())
}

/// A group's folder checked: not empty, no empty level.
fn check_folder(folder: &str) -> Result<(), String> {
    check_name("query group", folder)?;
    if folder.split(SEP).any(|p| p.trim().is_empty() || p.trim() != p) {
        return Err(format!(
            "query group `{folder}`: each level of a nested group (`Parent\\Child`) needs a name \
             without spaces around it"
        ));
    }
    Ok(())
}

/// The folder `f` becomes when group `from` becomes `to` (`None`: out of every group);
/// `None` when `f` is neither `from` nor under it.
fn moved(f: &str, from: &str, to: Option<&str>) -> Option<Option<String>> {
    if same(f, from) {
        return Some(to.map(str::to_string));
    }
    let head = f.get(..from.len())?;
    let rest = f.get(from.len()..)?;
    if !same(head, from) || !rest.starts_with(SEP) {
        return None;
    }
    let rest = rest.get(1..).unwrap_or_default();
    Some(Some(match to {
        Some(t) => format!("{t}{SEP}{rest}"),
        None => rest.to_string(),
    }))
}

/// Moves every group and query under `from` to `to`; returns the queries moved.
fn move_all(m: &mut SemanticModel, from: &str, to: Option<&str>) -> Result<Vec<String>, String> {
    let mut queries = Vec::new();
    for e in &mut m.expressions {
        let Some(f) = e.extra.get("queryGroup").and_then(Value::as_str) else {
            continue;
        };
        if let Some(n) = moved(f, from, to) {
            match n {
                Some(n) => e.extra.insert("queryGroup".into(), json!(n)),
                None => e.extra.remove("queryGroup"),
            };
            queries.push(e.name.clone());
        }
    }
    for t in &mut m.tables {
        let mut hit = false;
        for p in &mut t.partitions {
            let Some(f) = p.extra.get("queryGroup").and_then(Value::as_str) else {
                continue;
            };
            if let Some(n) = moved(f, from, to) {
                match n {
                    Some(n) => p.extra.insert("queryGroup".into(), json!(n)),
                    None => p.extra.remove("queryGroup"),
                };
                hit = true;
            }
        }
        if hit {
            queries.push(t.name.clone());
        }
    }
    // the listed groups: renamed in place, or dropped (and their subgroups moved up)
    let list = group_list(m)?;
    let mut kept: Vec<Value> = Vec::with_capacity(list.len());
    for mut g in std::mem::take(list) {
        let Some(f) = folder_of(&g).map(str::to_string) else {
            kept.push(g);
            continue;
        };
        match moved(&f, from, to) {
            None => kept.push(g),
            Some(None) => {}
            Some(Some(n)) => {
                if kept.iter().any(|k| folder_of(k).is_some_and(|x| same(x, &n))) {
                    continue;
                }
                if let Some(o) = g.as_object_mut() {
                    o.insert("folder".into(), json!(n));
                }
                kept.push(g);
            }
        }
    }
    *list = kept;
    Ok(queries)
}

/// Whether a table's partition is in group `folder` or under it (a PBIX with data cannot
/// change partitions in place).
fn touches_partitions(m: &SemanticModel, folder: &str) -> bool {
    m.tables.iter().any(|t| {
        t.partitions.iter().any(|p| {
            p.extra
                .get("queryGroup")
                .and_then(Value::as_str)
                .is_some_and(|f| moved(f, folder, None).is_some())
        })
    })
}

fn refuse_partitions_on_pbix(s: &Session, what: &str) -> Result<(), String> {
    crate::partition::refuse_on_pbix(
        s,
        &format!("{what} (a table's query group is kept on its partition)"),
    )
}

/// `query_group.add {folder, description?}`.
pub(crate) fn query_group_add(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["folder", "description"])?;
    let folder = str_param(p, "folder")?;
    check_folder(folder)?;
    let description = opt_str(p, "description")?.map(str::to_string);
    if has_group(crate::commands::model(s)?, folder) {
        return Err(format!("a query group named `{folder}` already exists"));
    }
    apply(s, &Value::Null, |m| {
        ensure_group(m, folder)?;
        if let Some(d) = &description
            && let Some(g) = group_list(m)?
                .iter_mut()
                .find(|g| folder_of(g).is_some_and(|f| same(f, folder)))
                .and_then(Value::as_object_mut)
        {
            g.insert("description".into(), json!(d));
        }
        Ok(Edit::new(json!({"group": folder})))
    })
}

/// `query_group.rename {folder, new_folder}`: the queries and subgroups follow.
pub(crate) fn query_group_rename(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["folder", "new_folder"])?;
    let folder = str_param(p, "folder")?;
    let new_folder = str_param(p, "new_folder")?;
    check_folder(new_folder)?;
    let m = crate::commands::model(s)?;
    if !has_group(m, folder) {
        return Err(format!("no query group named `{folder}`"));
    }
    if !same(folder, new_folder) && has_group(m, new_folder) {
        return Err(format!("a query group named `{new_folder}` already exists"));
    }
    if moved(new_folder, folder, None).is_some() && !same(folder, new_folder) {
        return Err(format!("query group `{folder}` cannot move under itself"));
    }
    if touches_partitions(m, folder) {
        refuse_partitions_on_pbix(s, "renaming a table's query group")?;
    }
    apply(s, &Value::Null, |m| {
        // listed first, so a group only queries named keeps its place
        ensure_group(m, folder)?;
        let queries = move_all(m, folder, Some(new_folder))?;
        ensure_group(m, new_folder)?;
        Ok(Edit::new(
            json!({"group": new_folder, "renamed": folder, "queries": queries}),
        ))
    })
}

/// `query_group.remove {folder}`: the group goes; its queries and subgroups move to its parent.
pub(crate) fn query_group_remove(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["folder"])?;
    let folder = str_param(p, "folder")?;
    let m = crate::commands::model(s)?;
    if !has_group(m, folder) {
        return Err(format!("no query group named `{folder}`"));
    }
    if touches_partitions(m, folder) {
        refuse_partitions_on_pbix(s, "removing a table's query group")?;
    }
    let parent = folder.rsplit_once(SEP).map(|(p, _)| p.to_string());
    apply(s, &Value::Null, |m| {
        let queries = move_all(m, folder, parent.as_deref())?;
        if let Some(pa) = &parent {
            ensure_group(m, pa)?;
        }
        Ok(Edit::new(
            json!({"removed": folder, "moved_to": parent, "queries": queries}),
        ))
    })
}

/// `query.set_group {name, group}`: a query (shared expression or table loaded by M) moved into
/// group `group` (created when new), or out of every group (`null` or "").
pub(crate) fn query_set_group(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["name", "group"])?;
    let name = str_param(p, "name")?;
    let group = match p.get("group") {
        None => return Err("missing parameter `group` (a group's folder, or null)".into()),
        Some(Value::Null) => None,
        Some(Value::String(g)) if g.is_empty() => None,
        Some(Value::String(g)) => Some(g.as_str()),
        Some(_) => return Err("parameter `group` must be a string or null".into()),
    };
    if let Some(g) = group {
        check_folder(g)?;
    }
    let m = crate::commands::model(s)?;
    let table = if let Some(e) = m.expressions.iter().find(|e| same(&e.name, name)) {
        if !(e.kind.is_empty() || is_m(&e.kind)) {
            return Err(format!("query `{}` is not Power Query (M)", e.name));
        }
        false
    } else if let Some(t) = m.tables.iter().find(|t| same(&t.name, name)) {
        if !t.partitions.iter().any(|x| is_m(&x.source_type)) {
            return Err(format!(
                "table `{}` is not loaded by a Power Query (M) query",
                t.name
            ));
        }
        true
    } else {
        return Err(format!("the model has no query `{name}`"));
    };
    if table {
        refuse_partitions_on_pbix(s, "moving a table's query to a group")?;
    }
    // a group named in another case is that group
    let group = group.map(|g| {
        groups(m)
            .iter()
            .filter_map(folder_of)
            .find(|f| same(f, g))
            .map_or_else(|| g.to_string(), str::to_string)
    });
    apply(s, &Value::Null, |m| {
        if let Some(g) = &group {
            ensure_group(m, g)?;
        }
        let set = |x: &mut Map<String, Value>| match &group {
            Some(g) => {
                x.insert("queryGroup".into(), json!(g));
            }
            None => {
                x.remove("queryGroup");
            }
        };
        let actual = if table {
            let t = m
                .tables
                .iter_mut()
                .find(|t| same(&t.name, name))
                .ok_or("internal: table not found")?;
            for part in t.partitions.iter_mut().filter(|x| is_m(&x.source_type)) {
                set(&mut part.extra);
            }
            t.name.clone()
        } else {
            let e = m
                .expressions
                .iter_mut()
                .find(|e| same(&e.name, name))
                .ok_or("internal: query not found")?;
            set(&mut e.extra);
            e.name.clone()
        };
        Ok(Edit::new(json!({"query": actual, "group": group})))
    })
}

/// `query.set_load {name, load, data_root?}`: Enable load on or off.
pub(crate) fn query_set_load(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["name", "load", "data_root"])?;
    let name = str_param(p, "name")?;
    let load = opt_bool(p, "load")?.ok_or("missing parameter `load` (true or false)")?;
    crate::partition::refuse_on_pbix(s, "turning a query's load on or off")?;
    let saved = crate::model_props::Saved::take(s);
    let root = s.data_root.clone();
    let r = if load {
        load_on(s, p, name)
    } else {
        load_off(s, name)
    };
    match r {
        Ok(v) => Ok(v),
        Err(e) => {
            saved.restore(s);
            s.data_root = root;
            Err(e)
        }
    }
}

/// A table's query becomes a shared expression: the table goes, refused while anything in the
/// model or report reads it or it holds model objects of its own.
fn load_off(s: &mut Session, name: &str) -> Result<Value, String> {
    let m = crate::commands::model(s)?;
    if m.expressions.iter().any(|e| same(&e.name, name)) {
        return Ok(json!({"query": name, "load": false, "changed": false}));
    }
    let t = m
        .tables
        .iter()
        .find(|t| same(&t.name, name))
        .ok_or_else(|| format!("the model has no query `{name}`"))?;
    let actual = t.name.clone();
    let [part] = t.partitions.as_slice() else {
        return Err(format!(
            "table `{actual}` has {} partitions: only a table of one M partition becomes a query \
             that is not loaded",
            t.partitions.len()
        ));
    };
    if !is_m(&part.source_type) {
        return Err(format!(
            "table `{actual}` is not loaded by a Power Query (M) query"
        ));
    }
    let m_text = part
        .expression
        .clone()
        .ok_or_else(|| format!("table `{actual}` has no query"))?;
    let group = part
        .extra
        .get("queryGroup")
        .and_then(Value::as_str)
        .map(str::to_string);
    let mut own: Vec<String> = Vec::new();
    own.extend(t.measures.iter().map(|x| format!("measure [{}]", x.name)));
    own.extend(
        t.columns
            .iter()
            .filter(|c| c.expression.is_some())
            .map(|c| format!("calculated column [{}]", c.name)),
    );
    own.extend(
        t.extra
            .get("hierarchies")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|h| h.get("name").and_then(Value::as_str))
            .map(|h| format!("hierarchy `{h}`")),
    );
    own.extend(
        m.relationships
            .iter()
            .filter(|r| same(&r.from_table, &actual) || same(&r.to_table, &actual))
            .map(|r| format!("relationship `{}`", r.name)),
    );
    if !own.is_empty() {
        return Err(format!(
            "table `{actual}` has {}: remove or move them before turning its load off",
            own.join(", ")
        ));
    }
    // refused while DAX or the report reads the table (nothing changed then)
    let removed = crate::model_props::table_remove(s, &json!({"name": actual}))?;
    let mut call = json!({"name": actual, "expression": m_text, "force": true});
    if let Some(g) = &group {
        call["query_group"] = json!(g);
    }
    crate::partition::expression_add(s, &call)?;
    Ok(json!({"query": actual, "load": false, "changed": true,
        "removed_row_filters_from_roles": removed.get("removed_row_filters_from_roles").cloned().unwrap_or(Value::Null)}))
}

/// A shared expression is loaded into a new import table of the same name.
fn load_on(s: &mut Session, p: &Value, name: &str) -> Result<Value, String> {
    let m = crate::commands::model(s)?;
    if let Some(t) = m.tables.iter().find(|t| same(&t.name, name)) {
        if t.partitions.iter().any(|x| is_m(&x.source_type)) {
            return Ok(json!({"query": t.name, "load": true, "changed": false}));
        }
        return Err(format!(
            "table `{}` is not loaded by a Power Query (M) query",
            t.name
        ));
    }
    let e = m
        .expressions
        .iter()
        .find(|e| same(&e.name, name))
        .ok_or_else(|| format!("the model has no query `{name}`"))?;
    if !(e.kind.is_empty() || is_m(&e.kind)) {
        return Err(format!("query `{}` is not Power Query (M)", e.name));
    }
    let compact: String = e.expression.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.contains("IsParameterQuery=true") {
        return Err(format!(
            "query `{}` is a parameter: a parameter is not loaded",
            e.name
        ));
    }
    let actual = e.name.clone();
    let text = e.expression.clone();
    let group = e
        .extra
        .get("queryGroup")
        .and_then(Value::as_str)
        .map(str::to_string);
    crate::partition::expression_remove(s, &json!({"name": actual, "force": true}))?;
    let mut call = json!({"name": actual, "m": text});
    if let Some(r) = p.get("data_root") {
        call["data_root"] = r.clone();
    }
    let v = crate::pbix_struct::import(s, &call, false, false)
        .map_err(|err| format!("query `{actual}` does not load: {err}"))?;
    if let Some(g) = &group
        && let Some(part) = s
            .model
            .as_mut()
            .and_then(|m| m.tables.iter_mut().find(|t| t.name == actual))
            .and_then(|t| t.partitions.iter_mut().find(|x| is_m(&x.source_type)))
    {
        part.extra.insert("queryGroup".into(), json!(g));
    }
    Ok(
        json!({"query": actual, "load": true, "changed": true, "rows": v["rows"],
        "columns": v["columns"], "warnings": v["warnings"]}),
    )
}
