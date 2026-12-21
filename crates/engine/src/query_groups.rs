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
    tree_order(m, out)
}

/// The annotation in which a query group keeps its place among its sibling groups.
pub(crate) const GROUP_ORDER: &str = "PBI_QueryGroupOrder";

/// A listed group's `PBI_QueryGroupOrder`, when it has one.
fn order_of(g: &Value) -> Option<u64> {
    let a = g
        .get("annotations")?
        .as_array()?
        .iter()
        .find(|a| a.get("name").and_then(Value::as_str) == Some(GROUP_ORDER))?;
    match a.get("value")? {
        Value::String(t) => t.trim().parse().ok(),
        v => v.as_u64(),
    }
}

/// The parent of a nested group's folder (`Parent\Child`), none at the top level.
fn parent_of(folder: &str) -> Option<&str> {
    folder.rsplit_once(SEP).map(|(p, _)| p)
}

/// `groups` as a tree: each group followed by its subgroups, siblings by their
/// `PBI_QueryGroupOrder` (those without one after, in model order).
fn tree_order(m: &SemanticModel, groups: Vec<Value>) -> Vec<Value> {
    use std::collections::HashMap;
    let listed: HashMap<String, u64> = m
        .extra
        .get("queryGroups")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_GROUPS)
        .filter_map(|g| Some((folder_of(g)?.to_ascii_lowercase(), order_of(g)?)))
        .collect();
    let keys: Vec<String> = groups
        .iter()
        .map(|g| folder_of(g).unwrap_or_default().to_ascii_lowercase())
        .collect();
    let mut children: HashMap<Option<&str>, Vec<usize>> = HashMap::new();
    for (i, k) in keys.iter().enumerate() {
        // a group whose parent is not listed is shown at the top level
        let parent = parent_of(k).filter(|p| keys.iter().any(|x| x == p));
        children.entry(parent).or_default().push(i);
    }
    for list in children.values_mut() {
        list.sort_by_key(|&i| {
            let order = keys.get(i).and_then(|k| listed.get(k)).copied();
            (order.unwrap_or(u64::MAX), i)
        });
    }
    let mut out = Vec::with_capacity(groups.len());
    let mut stack: Vec<usize> = children.get(&None).into_iter().flatten().rev().copied().collect();
    while let Some(i) = stack.pop() {
        if let Some(g) = groups.get(i) {
            out.push(g.clone());
        }
        if let Some(k) = keys.get(i)
            && let Some(sub) = children.get(&Some(k.as_str()))
        {
            stack.extend(sub.iter().rev().copied());
        }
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
        number_groups(m)?;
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

/// `query_group.order {folder, position}`: the group moves to `position` (0-based, past the end:
/// the last) among the groups of its parent; each of them keeps its place in its
/// `PBI_QueryGroupOrder` annotation.
pub(crate) fn query_group_order(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["folder", "position"])?;
    let folder = str_param(p, "folder")?;
    let position = match p.get("position") {
        None | Some(Value::Null) => return Err("missing parameter `position` (0 is the first)".into()),
        Some(v) => v
            .as_u64()
            .ok_or("parameter `position` must be a whole number from 0")?,
    };
    let m = crate::commands::model(s)?;
    let all: Vec<String> = groups(m)
        .iter()
        .filter_map(folder_of)
        .map(str::to_string)
        .collect();
    let actual = all
        .iter()
        .find(|f| same(f, folder))
        .cloned()
        .ok_or_else(|| format!("no query group named `{folder}`"))?;
    let parent = parent_of(&actual).map(str::to_string);
    let mut siblings: Vec<String> = all
        .into_iter()
        .filter(|f| match (parent_of(f), parent.as_deref()) {
            (None, None) => true,
            (Some(a), Some(b)) => same(a, b),
            _ => false,
        })
        .filter(|f| !same(f, &actual))
        .collect();
    let at = usize::try_from(position)
        .unwrap_or(usize::MAX)
        .min(siblings.len());
    siblings.insert(at, actual.clone());
    apply(s, &Value::Null, |m| {
        for (i, f) in siblings.iter().enumerate() {
            set_group_order(m, f, u64::try_from(i).unwrap_or(u64::MAX))?;
        }
        Ok(Edit::new(json!({"group": actual, "position": at})))
    })
}

/// Writes group `folder`'s place among its siblings in its `PBI_QueryGroupOrder` annotation.
fn set_group_order(m: &mut SemanticModel, folder: &str, place: u64) -> Result<(), String> {
    ensure_group(m, folder)?;
    let g = group_list(m)?
        .iter_mut()
        .find(|g| folder_of(g).is_some_and(|x| same(x, folder)))
        .and_then(Value::as_object_mut)
        .ok_or("internal: query group not listed")?;
    let list = g.entry("annotations").or_insert_with(|| Value::Array(Vec::new()));
    if !list.is_array() {
        *list = Value::Array(Vec::new());
    }
    let list = list.as_array_mut().ok_or("internal: annotations is not a list")?;
    let value = json!(place.to_string());
    match list
        .iter_mut()
        .find(|a| a.get("name").and_then(Value::as_str) == Some(GROUP_ORDER))
    {
        Some(a) => {
            if let Some(o) = a.as_object_mut() {
                o.insert("value".into(), value);
            }
        }
        None => list.push(json!({"name": GROUP_ORDER, "value": value})),
    }
    Ok(())
}

/// Gives each group without a `PBI_QueryGroupOrder` its place among its sibling groups, after
/// those that have one, in the queries list's order: Power BI Desktop 2.161.851.0 numbers every
/// group so when it saves (`Sources` 0, `Shaped` 1 and its subgroup `Shaped\More` 0,
/// `crates/engine/tests/desktop/pq_g67.json`).
fn number_groups(m: &mut SemanticModel) -> Result<(), String> {
    use std::collections::HashMap;
    let listed: HashMap<String, u64> = m
        .extra
        .get("queryGroups")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_GROUPS)
        .filter_map(|g| Some((folder_of(g)?.to_ascii_lowercase(), order_of(g)?)))
        .collect();
    let folders: Vec<String> = groups(m)
        .iter()
        .filter_map(folder_of)
        .map(str::to_string)
        .collect();
    let parent = |f: &str| parent_of(f).map(str::to_ascii_lowercase);
    let mut next: HashMap<Option<String>, u64> = HashMap::new();
    for f in &folders {
        if let Some(o) = listed.get(&f.to_ascii_lowercase()) {
            let n = next.entry(parent(f)).or_insert(0);
            *n = (*n).max(o.saturating_add(1));
        }
    }
    for f in &folders {
        if listed.contains_key(&f.to_ascii_lowercase()) {
            continue;
        }
        let n = next.entry(parent(f)).or_insert(0);
        let place = *n;
        *n = n.saturating_add(1);
        set_group_order(m, f, place)?;
    }
    Ok(())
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
            let new = !has_group(m, g);
            ensure_group(m, g)?;
            if new {
                number_groups(m)?;
            }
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

/// The query group of query `name` (a shared M expression or a table loaded by M), none when
/// it is in no group; `Err` when the model has no such query.
fn group_of(m: &SemanticModel, name: &str) -> Result<Option<String>, String> {
    if let Some(e) = m
        .expressions
        .iter()
        .find(|e| same(&e.name, name) && (e.kind.is_empty() || is_m(&e.kind)))
    {
        return Ok(e
            .extra
            .get("queryGroup")
            .and_then(Value::as_str)
            .map(str::to_string));
    }
    match m
        .tables
        .iter()
        .find(|t| same(&t.name, name) && t.partitions.iter().any(|x| is_m(&x.source_type)))
    {
        Some(t) => Ok(table_group(t).map(str::to_string)),
        None => Err(format!("the model has no Power Query (M) query `{name}`")),
    }
}

fn same_group(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => same(a, b),
        (a, b) => a.is_none() && b.is_none(),
    }
}

/// `query.move {name, to: up | down | place}`: a query moved among the queries of its group (the
/// queries in no group at the top level) in the Power Query editor's queries list; the model's
/// `PBI_QueryOrder` annotation keeps the order (the group's queries take their new order in the
/// places they held in it).
pub(crate) fn query_move(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["name", "to"])?;
    let name = str_param(p, "name")?;
    let m = crate::commands::model(s)?;
    let group = group_of(m, name)?;
    let mut order = crate::mquery::query_order(m);
    let mut slots: Vec<usize> = Vec::new();
    for (i, q) in order.iter().enumerate() {
        if same_group(group_of(m, q)?.as_deref(), group.as_deref()) {
            slots.push(i);
        }
    }
    let mut members: Vec<String> = slots.iter().filter_map(|&i| order.get(i).cloned()).collect();
    let at = members
        .iter()
        .position(|q| same(q, name))
        .ok_or_else(|| format!("query `{name}` is not in the model's query order"))?;
    let to = match p.get("to") {
        Some(Value::String(d)) if d == "up" => at
            .checked_sub(1)
            .ok_or_else(|| format!("query `{name}` is the first of its group"))?,
        Some(Value::String(d)) if d == "down" => at
            .checked_add(1)
            .filter(|t| *t < members.len())
            .ok_or_else(|| format!("query `{name}` is the last of its group"))?,
        Some(Value::Number(n)) => n
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or("`to` must be up, down or a place among the group's queries (0 is the first)")?
            .min(members.len().saturating_sub(1)),
        _ => {
            return Err("`to` must be up, down or a place among the group's queries (0 is the first)".into());
        }
    };
    let q = members.remove(at);
    members.insert(to, q.clone());
    for (slot, member) in slots.iter().zip(members) {
        if let Some(x) = order.get_mut(*slot) {
            *x = member;
        }
    }
    apply(s, &Value::Null, |m| {
        crate::mquery::write_query_order(m, &order)?;
        Ok(Edit::new(json!({"query": q, "group": group, "position": to})))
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

/// Most group operations, moves or load changes one Close & Apply takes.
const MAX_CHANGES: usize = 200;
/// Most names `query.apply`'s `order` lists.
const MAX_ORDERED: usize = 10_000;

/// One query group operation of Close & Apply (`query.apply` `groups`).
pub(crate) enum GroupOp {
    Add(String),
    Rename(String, String),
    Remove(String),
    /// The group and its place among its siblings (`query_group.order`).
    Order(String, u64),
}

/// What the Power Query editor's queries list changed, held until Close & Apply (`query.apply`
/// `groups`, `moves`, `loads`): the groups added, renamed or deleted, the queries moved to a
/// group, Enable load turned on or off. Closing the editor without applying drops them.
#[derive(Default)]
pub(crate) struct Organize {
    pub groups: Vec<GroupOp>,
    /// (query, its group; `None`: out of every group).
    pub moves: Vec<(String, Option<String>)>,
    /// (query, Enable load).
    pub loads: Vec<(String, bool)>,
    /// (query, Include in report refresh).
    pub includes: Vec<(String, bool)>,
    /// The queries in the editor's order (`PBI_QueryOrder`, as `query.move` writes it).
    pub order: Option<Vec<String>>,
    /// (query, its description; `None`: none), as `table.set` and `expression.set` write it.
    pub descriptions: Vec<(String, Option<String>)>,
}

/// List parameter `key` of `p` (absent or null: empty), at most [`MAX_CHANGES`] items.
fn items<'a>(p: &'a Value, key: &str) -> Result<&'a [Value], String> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(a)) if a.len() <= MAX_CHANGES => Ok(a.as_slice()),
        Some(Value::Array(_)) => Err(format!("`{key}` holds at most {MAX_CHANGES} items")),
        Some(_) => Err(format!("parameter `{key}` must be a list")),
    }
}

impl Organize {
    /// Reads `groups: [{op: add|rename|remove|order, folder, new_folder?, position?}]`, `moves: [{name, group:
    /// folder|null}]` and `loads: [{name, load}]`.
    pub(crate) fn of(p: &Value) -> Result<Self, String> {
        let mut out = Organize::default();
        for (i, g) in items(p, "groups")?.iter().enumerate() {
            let at = |e: String| format!("groups[{i}]: {e}");
            allow(g, &["op", "folder", "new_folder", "position"]).map_err(at)?;
            let folder = str_param(g, "folder").map_err(at)?.to_string();
            out.groups.push(match str_param(g, "op").map_err(at)? {
                "add" => GroupOp::Add(folder),
                "rename" => GroupOp::Rename(folder, str_param(g, "new_folder").map_err(at)?.to_string()),
                "remove" => GroupOp::Remove(folder),
                "order" => GroupOp::Order(
                    folder,
                    g.get("position")
                        .and_then(Value::as_u64)
                        .ok_or_else(|| at("`position` (a whole number from 0) is required".into()))?,
                ),
                other => return Err(at(format!("unknown op `{other}` (add, rename, remove or order)"))),
            });
        }
        for (i, m) in items(p, "moves")?.iter().enumerate() {
            let at = |e: String| format!("moves[{i}]: {e}");
            allow(m, &["name", "group"]).map_err(at)?;
            let name = str_param(m, "name").map_err(at)?.to_string();
            let group = match m.get("group") {
                None => return Err(at("missing parameter `group` (a group's folder, or null)".into())),
                Some(Value::Null) => None,
                Some(Value::String(g)) if g.is_empty() => None,
                Some(Value::String(g)) => Some(g.clone()),
                Some(_) => return Err(at("parameter `group` must be a string or null".into())),
            };
            out.moves.push((name, group));
        }
        for (i, l) in items(p, "loads")?.iter().enumerate() {
            let at = |e: String| format!("loads[{i}]: {e}");
            allow(l, &["name", "load"]).map_err(at)?;
            let name = str_param(l, "name").map_err(at)?.to_string();
            let load = opt_bool(l, "load")
                .map_err(at)?
                .ok_or_else(|| at("missing parameter `load` (true or false)".into()))?;
            if out.loads.iter().any(|(n, _)| same(n, &name)) {
                return Err(at(format!("query `{name}` is named twice")));
            }
            out.loads.push((name, load));
        }
        for (i, l) in items(p, "includes")?.iter().enumerate() {
            let at = |e: String| format!("includes[{i}]: {e}");
            allow(l, &["name", "include"]).map_err(at)?;
            let name = str_param(l, "name").map_err(at)?.to_string();
            let include = opt_bool(l, "include")
                .map_err(at)?
                .ok_or_else(|| at("missing parameter `include` (true or false)".into()))?;
            if out.includes.iter().any(|(n, _)| same(n, &name)) {
                return Err(at(format!("query `{name}` is named twice")));
            }
            out.includes.push((name, include));
        }
        match p.get("order") {
            None | Some(Value::Null) => {}
            Some(Value::Array(a)) if a.len() <= MAX_ORDERED => {
                let mut names: Vec<String> = Vec::with_capacity(a.len());
                for (i, n) in a.iter().enumerate() {
                    let n = n
                        .as_str()
                        .ok_or_else(|| format!("order[{i}]: a query's name is expected"))?;
                    if names.iter().any(|x| same(x, n)) {
                        return Err(format!("order[{i}]: query `{n}` is named twice"));
                    }
                    names.push(n.to_string());
                }
                out.order = Some(names);
            }
            Some(Value::Array(_)) => return Err(format!("`order` holds at most {MAX_ORDERED} names")),
            Some(_) => return Err("parameter `order` must be a list of query names".into()),
        }
        for (i, d) in items(p, "descriptions")?.iter().enumerate() {
            let at = |e: String| format!("descriptions[{i}]: {e}");
            allow(d, &["name", "description"]).map_err(at)?;
            let name = str_param(d, "name").map_err(at)?.to_string();
            let description = match d.get("description") {
                None => return Err(at("missing parameter `description` (a text, or null)".into())),
                Some(Value::Null) => None,
                Some(Value::String(t)) => Some(t.clone()),
                Some(_) => return Err(at("parameter `description` must be a string or null".into())),
            };
            if out.descriptions.iter().any(|(n, _)| same(n, &name)) {
                return Err(at(format!("query `{name}` is named twice")));
            }
            out.descriptions.push((name, description));
        }
        Ok(out)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.groups.is_empty()
            && self.moves.is_empty()
            && self.loads.is_empty()
            && self.includes.is_empty()
            && self.order.is_none()
            && self.descriptions.is_empty()
    }

    /// The group operations, in order.
    pub(crate) fn apply_groups(&self, s: &mut Session) -> Result<(), String> {
        for g in &self.groups {
            match g {
                GroupOp::Add(f) => {
                    query_group_add(s, &json!({"folder": f})).map_err(|e| format!("new group `{f}`: {e}"))?
                }
                GroupOp::Rename(f, to) => query_group_rename(s, &json!({"folder": f, "new_folder": to}))
                    .map_err(|e| format!("renaming group `{f}`: {e}"))?,
                GroupOp::Remove(f) => query_group_remove(s, &json!({"folder": f}))
                    .map_err(|e| format!("deleting group `{f}`: {e}"))?,
                GroupOp::Order(f, at) => query_group_order(s, &json!({"folder": f, "position": at}))
                    .map_err(|e| format!("ordering group `{f}`: {e}"))?,
            };
        }
        Ok(())
    }

    /// Enable load, then the moves (a query whose load changed keeps its group).
    pub(crate) fn loads_and_moves(&self, s: &mut Session, p: &Value) -> Result<(), String> {
        for (name, load) in &self.loads {
            let mut call = json!({"name": name, "load": load});
            if let Some(r) = p.get("data_root") {
                call["data_root"] = r.clone();
            }
            query_set_load(s, &call).map_err(|e| format!("Enable load of `{name}`: {e}"))?;
        }
        // after Enable load: a query just loaded can be left out of report refresh
        for (name, include) in &self.includes {
            crate::refresh_scope::query_set_refresh(s, &json!({"name": name, "include": include}))
                .map_err(|e| format!("Include in report refresh of `{name}`: {e}"))?;
        }
        for (name, group) in &self.moves {
            query_set_group(s, &json!({"name": name, "group": group}))
                .map_err(|e| format!("moving `{name}` to a group: {e}"))?;
        }
        Ok(())
    }

    /// The descriptions (`table.set` on a table, `expression.set` on a shared query), then the
    /// order: the queries `order` names first, in its order, then the others as they were.
    pub(crate) fn descriptions_and_order(&self, s: &mut Session) -> Result<(), String> {
        for (name, description) in &self.descriptions {
            let m = crate::commands::model(s)?;
            let table = m
                .tables
                .iter()
                .find(|t| same(&t.name, name))
                .map(|t| t.name.clone());
            let r = match table {
                Some(t) => crate::edit::table_set(s, &json!({"name": t, "description": description})),
                None => {
                    crate::partition::expression_set(s, &json!({"name": name, "description": description}))
                }
            };
            r.map_err(|e| format!("description of `{name}`: {e}"))?;
        }
        if let Some(order) = &self.order {
            let m = crate::commands::model(s)?;
            let current = crate::mquery::query_order(m);
            let mut names: Vec<String> = order
                .iter()
                .filter_map(|n| current.iter().find(|c| same(c, n)).cloned())
                .collect();
            for c in current {
                if !names.iter().any(|n| same(n, &c)) {
                    names.push(c);
                }
            }
            if crate::mquery::query_order(m) != names
                || !m.annotations.iter().any(|a| a.name == crate::mquery::QUERY_ORDER)
            {
                apply(s, &Value::Null, |m| {
                    crate::mquery::write_query_order(m, &names)?;
                    Ok(Edit::new(json!({"order": names.len()})))
                })?;
            }
        }
        Ok(())
    }
}
