//! A slicer of several fields (Year, then Month): the items a reader opens, and the members chosen at any
//! level.
//! Role: interact hierarchy filter
//!
//! A choice is a list of paths, each the values of an item, top level first; a path given under another one is
//! left out of it (`[[2024], [2024, "Jan"]]` is 2024 without January). The rule and the drawing are in
//! `bicraft_render::slicer_levels`. The filter it makes says the same: the paths of a depth are an `In` over
//! the columns down to it, those left out of them a `Not` beside it, the depths joined by `Or`, so an item that
//! a refresh brings under a chosen year is chosen too. What Power BI Desktop writes for a parent ticked in part
//! was not observed (G29).
//!
//! The items open are the reader's, kept beside the other reader's states (`Interactions::opened`): the saved
//! `expansionStates` of the slicer first, then what the reader opened or closed.

use std::collections::HashSet;

use bicraft_locale::collation::TextIdentity;
use bicraft_model::{DataType, SemanticModel};
use bicraft_render::slicer_levels::{self, MAX_LEVELS, PathKey, path_key};
use bicraft_report::{FieldRef, Report, Visual};
use bicraft_vertipaq::system::TextStorage;
use serde_json::{Map, Value, json};

use super::drill::same_path;
use super::{Interactions, SlicerState, and_all, cleared, col_expr, data_type, literal, value_literal};
use crate::preview::filters;

/// The key under which the data report's slicer carries the items its reader opened and closed
/// (`[{path, open}]`). Never saved: only the derived reports have it.
const OPENED: &str = "bicraft.slicer_open";
/// Most items of one slicer whose state the reader set.
const MAX_OPENED: usize = 500;

/// One level of a slicer: its column.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Level {
    pub table: String,
    pub column: String,
    ty: DataType,
}

/// The levels of slicer `v`, top first: its fields when all are columns (a hierarchy's levels read as theirs),
/// at most [`MAX_LEVELS`]. Empty for a slicer of one field, whose choice is a list of values.
pub(super) fn of(v: &Visual, model: Option<&SemanticModel>) -> Vec<Level> {
    if v.fields.len() < 2 || !filters::is_slicer(v) {
        return Vec::new();
    }
    let drilled = crate::preview::at_drill_level(v);
    let v = drilled.as_ref().unwrap_or(v);
    let normal = model.and_then(|m| crate::preview::normalized(m, v));
    let fields = normal.as_ref().unwrap_or(v).fields.iter().take(MAX_LEVELS);
    let level = |f: &FieldRef| match f {
        FieldRef::Column { table, column } => Some(Level {
            table: table.clone(),
            column: column.clone(),
            ty: data_type(model, table, column),
        }),
        _ => None,
    };
    let levels: Option<Vec<Level>> = fields.map(|b| level(&b.field)).collect();
    levels.filter(|l| l.len() > 1).unwrap_or_default()
}

/// The values of a path as an action gives it: a list, or a value alone (an item of the first level).
fn path_of(x: &Value, levels: &[Level]) -> Result<Vec<Value>, String> {
    let path = match x {
        Value::Array(a) => a.clone(),
        other => vec![other.clone()],
    };
    if path.is_empty() || path.len() > levels.len() || path.iter().any(|x| x.is_array() || x.is_object()) {
        return Err(format!(
            "an item of this slicer is named by 1 to {} values, top level first",
            levels.len()
        ));
    }
    Ok(path
        .into_iter()
        .zip(levels)
        .map(|(x, l)| super::whole_value(x, l.ty))
        .collect())
}

/// Which texts are one item, in the model's language.
pub(crate) fn identity(model: Option<&SemanticModel>) -> TextIdentity {
    TextIdentity::for_culture(model.and_then(|m| m.culture.as_deref()))
}

/// `slicer_toggle` and `slicer_set` on a slicer of several fields; `None`: another action.
pub(super) fn action(
    action: &str,
    p: &Value,
    v: &Visual,
    levels: &[Level],
    current: &SlicerState,
    (keys, same): (&TextStorage, TextIdentity),
) -> Option<Result<SlicerState, String>> {
    match action {
        "slicer_toggle" => Some(toggle(p, v, levels, current, (keys, same))),
        "slicer_set" => Some(set(p, levels, same)),
        _ => None,
    }
}

fn set(p: &Value, levels: &[Level], same: TextIdentity) -> Result<SlicerState, String> {
    let given = p
        .get("values")
        .and_then(Value::as_array)
        .ok_or("`values` must be an array")?;
    if given.len() > super::MAX_VALUES {
        return Err(too_many());
    }
    let mut paths: Vec<Vec<Value>> = Vec::with_capacity(given.len());
    let mut seen = HashSet::new();
    for x in given {
        let path = path_of(x, levels)?;
        // (a path twice would be told as one left out of itself)
        if seen.insert(path_key(same, &path)) {
            paths.push(path);
        }
    }
    let inverted = p.get("inverted").and_then(Value::as_bool).unwrap_or(false);
    state(paths, inverted, levels, same)
}

fn too_many() -> String {
    format!("a slicer selection holds at most {} values", super::MAX_VALUES)
}

fn toggle(
    p: &Value,
    v: &Visual,
    levels: &[Level],
    current: &SlicerState,
    (keys, same): (&TextStorage, TextIdentity),
) -> Result<SlicerState, String> {
    let given = p
        .get("path")
        .or_else(|| p.get("value"))
        .ok_or("`path` (the item's values, top level first) is required")?;
    let mut path = path_of(given, levels)?;
    let (single, ctrl_needed) = super::selection_options(v);
    let adds = p.get("ctrl").and_then(Value::as_bool).unwrap_or(false) || !ctrl_needed;
    let paths: Vec<Vec<Value>> = current
        .values
        .iter()
        .map(|x| path_of(x, levels))
        .collect::<Result<_, _>>()?;
    if single {
        return state(vec![path], false, levels, same);
    }
    if !adds {
        // a plain click: that item alone, or nothing when it was the only one chosen
        let alone = !current.inverted && paths.len() == 1;
        if alone && paths.iter().all(|q| same_path(q, &path, keys)) {
            return Ok(cleared());
        }
        return state(vec![path], false, levels, same);
    }
    // the item above it that the click leaves whole, as the drawing tells it
    if let Some(k) = p.get("whole").and_then(Value::as_u64) {
        path.truncate(usize::try_from(k).unwrap_or(usize::MAX).max(1));
    }
    let was = p.get("on").and_then(Value::as_bool);
    let (paths, inverted) = slicer_levels::turned(&current.values, current.inverted, &path, was, same);
    if paths.len() > super::MAX_VALUES {
        return Err(too_many());
    }
    let paths = paths
        .iter()
        .map(|x| path_of(x, levels))
        .collect::<Result<_, _>>()?;
    state(paths, inverted, levels, same)
}

/// The state of the choice `paths`, its filter made.
pub(super) fn state(
    paths: Vec<Vec<Value>>,
    inverted: bool,
    levels: &[Level],
    same: TextIdentity,
) -> Result<SlicerState, String> {
    if paths.is_empty() {
        return Ok(cleared());
    }
    let mut tables: Vec<&str> = Vec::new();
    for l in levels {
        if !tables.contains(&l.table.as_str()) {
            tables.push(&l.table);
        }
    }
    let alias = |t: &str| format!("t{}", tables.iter().position(|x| *x == t).unwrap_or(0));
    let members = |depth: usize, list: &[&Vec<Value>]| {
        let exprs: Vec<Value> = levels
            .iter()
            .take(depth)
            .map(|l| col_expr(&alias(&l.table), &l.column))
            .collect();
        let row = |p: &&Vec<Value>| -> Value {
            let cells = p
                .iter()
                .zip(levels)
                .map(|(x, l)| literal(&value_literal(x, l.ty)));
            cells.collect()
        };
        let rows: Vec<Value> = list.iter().map(row).collect();
        json!({"In": {"Expressions": exprs, "Values": rows}})
    };
    let all: Vec<&Vec<Value>> = paths.iter().collect();
    let mut cond = chosen(&all, 0, levels.len(), &members, same);
    if inverted {
        cond = json!({"Not": {"Expression": cond}});
    }
    let from: Vec<(String, &str)> = tables.iter().map(|t| (alias(t), *t)).collect();
    let from: Vec<(&str, &str)> = from.iter().map(|(a, t)| (a.as_str(), *t)).collect();
    Ok(SlicerState {
        filter: Some(super::where_filter(&from, vec![cond])),
        data: Vec::new(),
        values: paths.into_iter().map(Value::Array).collect(),
        inverted,
        search: None,
    })
}

/// The condition of the paths `list`: those under no other one by depth, without the paths under them.
fn chosen(
    list: &[&Vec<Value>],
    above: usize,
    levels: usize,
    members: &dyn Fn(usize, &[&Vec<Value>]) -> Value,
    same: TextIdentity,
) -> Value {
    let mut parts: Vec<Value> = Vec::new();
    let mut rest: Vec<&Vec<Value>> = list.to_vec();
    for depth in above.saturating_add(1)..=levels {
        let (here, deeper): (Vec<&Vec<Value>>, Vec<&Vec<Value>>) =
            rest.iter().copied().partition(|p| p.len() == depth);
        if here.is_empty() {
            continue;
        }
        let heads: HashSet<PathKey> = here.iter().map(|p| path_key(same, p)).collect();
        let (inside, outside): (Vec<&Vec<Value>>, Vec<&Vec<Value>>) = deeper
            .into_iter()
            .partition(|p| heads.contains(&path_key(same, p.get(..depth).unwrap_or_default())));
        let mut part = members(depth, &here);
        if !inside.is_empty() {
            let out = chosen(&inside, depth, levels, members, same);
            part = and_all(vec![part, json!({"Not": {"Expression": out}})]);
        }
        parts.push(part);
        rest = outside;
    }
    let mut parts = parts.into_iter();
    let first = parts.next().unwrap_or(Value::Null);
    parts.fold(first, |a, b| json!({"Or": {"Left": a, "Right": b}}))
}

// ---------------------------------------------------------------------------------------------
// The items open

/// `slicer_open {page, visual, path, open}`: the reader opens or closes an item of a slicer of several fields.
pub(super) fn open(
    next: &mut Interactions,
    r: &Report,
    model: Option<&SemanticModel>,
    p: &Value,
) -> Result<(), String> {
    let (page, v) = super::find_visual(r, p)?;
    let levels = of(v, model);
    if levels.is_empty() {
        return Err(format!("visual `{}` is not a slicer of several fields", v.name));
    }
    let path = path_of(
        p.get("path")
            .ok_or("`path` (the item's values, top level first) is required")?,
        &levels,
    )?;
    if path.len() >= levels.len() {
        return Err("the item is at the lowest level of the slicer".into());
    }
    let open = p
        .get("open")
        .and_then(Value::as_bool)
        .ok_or("`open` (true or false) is required")?;
    let keys = crate::datasrc::member_keys(model);
    let list = next
        .opened
        .entry((page.name.clone(), v.name.clone()))
        .or_default();
    let at = list.iter().position(|(q, _)| same_path(q, &path, &keys));
    let room = list.len() < MAX_OPENED;
    match at.and_then(|i| list.get_mut(i)) {
        Some(e) => e.1 = open,
        None if room => list.push((path, open)),
        None => {
            return Err(format!(
                "at most {MAX_OPENED} items of one slicer are opened or closed one by one"
            ));
        }
    }
    Ok(())
}

/// The data report's slicers take the items their reader opened and closed.
pub(super) fn apply_opened(view: &Interactions, data: &mut Report) {
    for ((pg, vn), list) in &view.opened {
        if let Some(v) = super::reader::visual_named(data, pg, vn) {
            let rows = list
                .iter()
                .map(|(path, open)| json!({"path": path, "open": open}));
            v.visual_extra.insert(OPENED.into(), rows.collect());
        }
    }
}

/// The items the reader opened and closed (`view.interactions`' `slicers_open`).
pub(super) fn opened_json(view: &Interactions) -> Value {
    let mut all: Vec<_> = view.opened.iter().collect();
    all.sort_by(|a, b| a.0.cmp(b.0));
    all.into_iter()
        .map(|((page, visual), list)| {
            let items: Vec<Value> = list
                .iter()
                .map(|(path, open)| json!({"path": path, "open": open}))
                .collect();
            json!({"page": page, "visual": visual, "items": items})
        })
        .collect()
}

/// Which items of slicer `v` are open (`slicer.open` of the snapshot: `{levels, toggled}`), when one may be.
pub(crate) fn open_json(v: &Visual) -> Option<Value> {
    if v.fields.len() < 2 || !filters::is_slicer(v) {
        return None;
    }
    let role = v.fields.first().map_or("Values", |b| b.role.as_str());
    let saved = v
        .visual_extra
        .get("expansionStates")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .and_then(|_| crate::preview::matrix_expansion(v, role, v.fields.len().min(MAX_LEVELS)));
    let (levels, mut toggled) = saved.unwrap_or_default();
    let keys = TextStorage::default();
    for e in v
        .visual_extra
        .get(OPENED)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let (Some(path), Some(open)) = (
            e.get("path").and_then(Value::as_array),
            e.get("open").and_then(Value::as_bool),
        ) else {
            continue;
        };
        let by_level = path
            .len()
            .checked_sub(1)
            .and_then(|l| levels.get(l))
            .copied()
            .unwrap_or(false);
        toggled.retain(|q| !same_path(q, path, &keys));
        if by_level != open {
            toggled.push(path.clone());
        }
    }
    if toggled.is_empty() && !levels.contains(&true) {
        return None;
    }
    let mut o = Map::new();
    o.insert("levels".into(), json!(levels));
    o.insert("toggled".into(), json!(toggled));
    Some(Value::Object(o))
}
