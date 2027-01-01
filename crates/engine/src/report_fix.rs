//! The fix commands of the report rules (`report_lint.rs`), for the places no existing command
//! repairs on its own:
//!
//! - `report.rebind {from, to}`: every reference the report makes to a column or measure the
//!   model lacks is pointed at another one (visual roles, sorts, filters, drillthrough and tooltip
//!   bindings, formatting, bookmarks, properties), with the queryRefs and the formatting selectors
//!   that name it, as `column.rename` with `update_report` rewrites the report; or to a hierarchy
//!   level (`Table[Hierarchy].[Level]`), pointed at another level.
//! - `report.remove_reference {field, place, page?, visual?, bookmark?}`: what refers to a field
//!   at one place goes: a drillthrough or tooltip page's field (its filter card and binding
//!   parameter), conditional formatting (the formatted properties, or the whole entry when its
//!   selector names the field), a bookmark's state (each entry of its lists that names it), a
//!   visual's sort, the filter cards of a visual, a page or the report, any other saved list of
//!   properties (a matrix's expanded rows); or what refers to nothing at all: formatting keyed to a
//!   queryRef no field has (`selector`), interactions with a visual that is not on the page
//!   (`interaction`).
//! - `visual.fix_query_refs {page, visual}`: projections whose `queryRef` names another field
//!   take the field's own, and the selectors, bookmarks and phone layout naming them follow.
//! - `parameter.fix_field {name, field, to?}`: a field parameter's `NAMEOF` of a field is pointed
//!   at `to`, or its row goes.
//!
//! Each is one command, so one undo step; each refuses (changing nothing) when it would not
//! remove the reference it is asked about.

use std::sync::Arc;

use bicraft_dax::ast::Expr;
use bicraft_report::{FieldRef, Report, Visual, query};
use serde_json::{Map, Value, json};

use crate::Session;
use crate::edit::{Edit, apply};
use crate::params::{allow, opt_bool, opt_str, str_param};
use crate::refs::{ModelChange, ParsedField, SiteKind, apply_change, field_text, find_refs, parse_field};
use crate::report::{page_index, parts, visual_index};

/// Deepest JSON nesting the strip walks descend into.
const MAX_DEPTH: usize = 256;

/// A column, measure or hierarchy level as a fix names it (it may be missing from the model):
/// `table` is `None` for `[Measure]`, which matches the measure on any table.
#[derive(Debug, Clone)]
pub(crate) struct FieldName {
    pub table: Option<String>,
    /// The column or measure, or the hierarchy of a level.
    pub name: String,
    /// The level, of `Table[Hierarchy].[Level]`.
    pub level: Option<String>,
}

/// A hierarchy level: table, hierarchy, level.
pub(crate) type Level = (String, String, String);

/// `Table[Hierarchy].[Level]` (a `]` in a name doubled); `None` for any other text.
pub(crate) fn parse_level(text: &str) -> Option<Level> {
    let s = text.trim();
    let level = s.strip_suffix(']')?;
    s.match_indices("].[").find_map(|(at, _)| {
        let name = level.get(at.checked_add(3)?..)?;
        if name.is_empty() || name.replace("]]", "").contains(']') {
            return None;
        }
        match parse_field(s.get(..=at)?).ok()? {
            ParsedField::Qualified { table, name: h } => Some((table, h, name.replace("]]", "]"))),
            _ => None,
        }
    })
}

/// A hierarchy level as [`parse_level`] reads it.
pub(crate) fn level_text((table, hierarchy, level): &Level) -> String {
    format!("{}.[{}]", dax_field(table, hierarchy), level.replace(']', "]]"))
}

fn same_level(a: &Level, b: &Level) -> bool {
    a.0.eq_ignore_ascii_case(&b.0) && a.1.eq_ignore_ascii_case(&b.1) && a.2.eq_ignore_ascii_case(&b.2)
}

/// The names of the hierarchies of table `t`, each with its levels' names.
pub(crate) fn hierarchies(t: &bicraft_model::Table) -> Vec<(&str, Vec<&str>)> {
    fn list(v: Option<&Value>) -> &[Value] {
        v.and_then(Value::as_array).map_or(&[], Vec::as_slice)
    }
    fn name(v: &Value) -> Option<&str> {
        v.get("name").and_then(Value::as_str)
    }
    list(t.extra.get("hierarchies"))
        .iter()
        .filter_map(|h| Some((name(h)?, list(h.get("levels")).iter().filter_map(name).collect())))
        .collect()
}

/// The level of the model `l` names, as the model spells it.
pub(crate) fn model_level(m: &bicraft_model::SemanticModel, l: &Level) -> Option<Level> {
    let t = m.table(&l.0)?;
    hierarchies(t).into_iter().find_map(|(h, levels)| {
        let level = levels.iter().find(|x| x.eq_ignore_ascii_case(&l.2))?;
        h.eq_ignore_ascii_case(&l.1)
            .then(|| (t.name.clone(), h.to_string(), (*level).to_string()))
    })
}

impl FieldName {
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        if let Some((table, name, level)) = parse_level(text) {
            return Ok(Self {
                table: Some(table),
                name,
                level: Some(level),
            });
        }
        Ok(match parse_field(text)? {
            ParsedField::Qualified { table, name } => Self {
                table: Some(table),
                name,
                level: None,
            },
            ParsedField::Measure(name) => Self {
                table: None,
                name,
                level: None,
            },
            ParsedField::Aggregation { table, column, .. } => Self {
                table: Some(table),
                name: column,
                level: None,
            },
        })
    }

    fn matches(&self, table: &str, name: &str) -> bool {
        name.eq_ignore_ascii_case(&self.name)
            && self
                .table
                .as_deref()
                .is_none_or(|t| t.eq_ignore_ascii_case(table))
    }
}

/// Whether `v` holds a reference to `f`.
pub(crate) fn refers(v: &Value, f: &FieldName) -> bool {
    let mut hit = false;
    if let Some(level) = &f.level {
        crate::usage_report::level_refs(v, &mut |t, h, l| {
            hit |= f.matches(t, h) && l.eq_ignore_ascii_case(level);
        });
        return hit;
    }
    find_refs(v, &mut |s| {
        if s.kind != SiteKind::Table && !s.extension && f.matches(s.entity, s.property) {
            hit = true;
        }
    });
    hit
}

/// What a strip did: references removed, references it could not remove.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Strip {
    pub removed: usize,
    pub remaining: usize,
}

impl Strip {
    /// Removed something and left nothing behind.
    pub(crate) fn clean(&self) -> bool {
        self.removed > 0 && self.remaining == 0
    }
}

// ---------------------------------------------------------------------------------------------
// Drillthrough and tooltip page fields
// ---------------------------------------------------------------------------------------------

fn is_drill_filter(f: &Value) -> bool {
    f.get("howCreated")
        .and_then(Value::as_str)
        .is_some_and(|h| h.eq_ignore_ascii_case("drillthrough"))
}

/// Removes the page's drillthrough filter cards on `f` and the binding parameters that name `f`
/// or are bound to a removed card.
pub(crate) fn strip_drill(
    filter_config: &mut Option<Value>,
    extra: &mut Map<String, Value>,
    f: &FieldName,
) -> Strip {
    let mut out = Strip::default();
    let mut removed_names: Vec<String> = Vec::new();
    let mut emptied = false;
    if let Some(Value::Array(filters)) = filter_config.as_mut().and_then(|c| c.get_mut("filters")) {
        let before = filters.len();
        filters.retain(|x| {
            let hit = is_drill_filter(x) && refers(x, f);
            if hit && let Some(n) = x.get("name").and_then(Value::as_str) {
                removed_names.push(n.to_string());
            }
            !hit
        });
        out.removed = out.removed.saturating_add(before.saturating_sub(filters.len()));
        emptied = before > 0 && filters.is_empty();
        out.remaining = out.remaining.saturating_add(
            filters
                .iter()
                .filter(|x| is_drill_filter(x) && refers(x, f))
                .count(),
        );
    }
    if emptied && let Some(Value::Object(c)) = filter_config.as_mut() {
        c.shift_remove("filters");
        if c.is_empty() {
            *filter_config = None;
        }
    }
    if let Some(binding) = extra.get_mut("pageBinding") {
        if let Some(Value::Array(params)) = binding.get_mut("parameters") {
            let before = params.len();
            params.retain(|x| {
                let bound = x
                    .get("boundFilter")
                    .and_then(Value::as_str)
                    .is_some_and(|b| removed_names.iter().any(|n| n == b));
                !(bound || refers(x, f))
            });
            out.removed = out.removed.saturating_add(before.saturating_sub(params.len()));
        }
        if refers(binding, f) {
            out.remaining = out.remaining.saturating_add(1);
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Conditional formatting
// ---------------------------------------------------------------------------------------------

/// In one `objects` map: entries whose selector names `f` go; else their properties naming `f`
/// go, and the entry with them when none is left. Objects left without entries go.
fn strip_objects(objects: &mut Map<String, Value>, f: &FieldName, out: &mut Strip) {
    let mut emptied: Vec<String> = Vec::new();
    for (key, entries) in objects.iter_mut() {
        let Some(list) = entries.as_array_mut() else {
            // (no list of entries: nothing reads it as formatting, and it goes whole)
            if refers(entries, f) {
                out.removed = out.removed.saturating_add(1);
                emptied.push(key.clone());
            }
            continue;
        };
        let before = list.len();
        let mut removed = 0usize;
        list.retain_mut(|e| {
            if e.get("selector").is_some_and(|s| refers(s, f)) {
                removed = removed.saturating_add(1);
                return false;
            }
            let Some(Value::Object(props)) = e.get_mut("properties") else {
                return true;
            };
            let n = props.len();
            props.retain(|_, v| !refers(v, f));
            let gone = n.saturating_sub(props.len());
            removed = removed.saturating_add(gone);
            !(gone > 0 && props.is_empty())
        });
        out.removed = out.removed.saturating_add(removed);
        out.remaining = out
            .remaining
            .saturating_add(list.iter().filter(|e| refers(e, f)).count());
        if before > 0 && list.is_empty() {
            emptied.push(key.clone());
        }
    }
    for k in emptied {
        objects.shift_remove(&k);
    }
}

/// Every `objects` / `visualContainerObjects` map under `map` (at any depth), stripped of `f`.
/// A formatting key left empty goes.
pub(crate) fn strip_formatting(map: &mut Map<String, Value>, f: &FieldName) -> Strip {
    let mut out = Strip::default();
    strip_formatting_in(map, f, 0, &mut out);
    out
}

fn strip_formatting_in(map: &mut Map<String, Value>, f: &FieldName, depth: usize, out: &mut Strip) {
    if depth > MAX_DEPTH {
        return;
    }
    let mut emptied: Vec<String> = Vec::new();
    for (k, v) in map.iter_mut() {
        if k == "objects" || k == "visualContainerObjects" {
            if let Value::Object(objects) = v {
                let had = !objects.is_empty();
                strip_objects(objects, f, out);
                if had && objects.is_empty() {
                    emptied.push(k.clone());
                }
            }
            continue;
        }
        match v {
            Value::Object(m) => strip_formatting_in(m, f, depth.saturating_add(1), out),
            Value::Array(items) => {
                for item in items {
                    if let Value::Object(m) = item {
                        strip_formatting_in(m, f, depth.saturating_add(1), out);
                    }
                }
            }
            _ => {}
        }
    }
    for k in emptied {
        map.shift_remove(&k);
    }
}

// ---------------------------------------------------------------------------------------------
// Bookmarks
// ---------------------------------------------------------------------------------------------

/// Removes each element of the outermost lists of `doc` that names `f` (a filter, a sort, a
/// formatting entry of the bookmark's state), and each filter card of a `byName` map naming it.
pub(crate) fn strip_bookmark(doc: &mut Value, f: &FieldName) -> Strip {
    let mut out = Strip::default();
    strip_lists(doc, f, 0, &mut out);
    if refers(doc, f) {
        out.remaining = out.remaining.saturating_add(1);
    }
    out
}

fn strip_lists(v: &mut Value, f: &FieldName, depth: usize, out: &mut Strip) {
    if depth > MAX_DEPTH {
        return;
    }
    match v {
        Value::Array(items) => {
            let before = items.len();
            items.retain(|x| !refers(x, f));
            out.removed = out.removed.saturating_add(before.saturating_sub(items.len()));
        }
        Value::Object(m) => {
            // a PBIR bookmark keeps its filter cards keyed by name (`filters.byName`); a card's
            // query names its field through the `From` alias, so the card goes whole
            if let Some(Value::Object(cards)) = m.get_mut("byName") {
                let before = cards.len();
                cards.retain(|_, x| !refers(x, f));
                out.removed = out.removed.saturating_add(before.saturating_sub(cards.len()));
            }
            for x in m.values_mut() {
                strip_lists(x, f, depth.saturating_add(1), out);
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------------------------
// Sorts, filter cards, other saved lists, stale selectors, dangling interactions
// ---------------------------------------------------------------------------------------------

/// Removes the visual's sorts on `f`; without any left the visual has its default sort again.
pub(crate) fn strip_sort(visual_extra: &mut Map<String, Value>, f: &FieldName) -> Strip {
    let mut out = Strip::default();
    let Some(Value::Object(query)) = visual_extra.get_mut("query") else {
        return out;
    };
    let Some(def) = query.get_mut("sortDefinition") else {
        return out;
    };
    let mut emptied = false;
    if let Some(Value::Array(sorts)) = def.get_mut("sort") {
        let before = sorts.len();
        sorts.retain(|x| !refers(x, f));
        out.removed = before.saturating_sub(sorts.len());
        emptied = out.removed > 0 && sorts.is_empty();
    }
    if emptied {
        query.shift_remove("sortDefinition");
    } else if refers(def, f) {
        out.remaining = 1;
    }
    out
}

/// Removes the filter cards naming `f` (a drillthrough page's own cards are its fields:
/// [`strip_drill`]).
pub(crate) fn strip_filters(filter_config: &mut Option<Value>, f: &FieldName) -> Strip {
    let mut out = Strip::default();
    let Some(Value::Object(config)) = filter_config.as_mut() else {
        return out;
    };
    let mut emptied = false;
    if let Some(Value::Array(cards)) = config.get_mut("filters") {
        let before = cards.len();
        cards.retain(|x| is_drill_filter(x) || !refers(x, f));
        out.removed = before.saturating_sub(cards.len());
        emptied = out.removed > 0 && cards.is_empty();
    }
    if emptied {
        config.shift_remove("filters");
        if config.is_empty() {
            *filter_config = None;
        }
    }
    out
}

/// The parts of a page, a visual or the report that have a place of their own.
const PLACED: &[&str] = &[
    "query",
    "objects",
    "visualContainerObjects",
    "filterConfig",
    "filters",
    "prototypeQuery",
    "pageBinding",
    "visualInteractions",
];

/// The keys of an expression that names a field: what holds one goes whole, not a part of it.
const EXPRESSION: &[&str] = &[
    "expr",
    "field",
    "Column",
    "Measure",
    "Aggregation",
    "HierarchyLevel",
    "Hierarchy",
    "GroupRef",
    "Expression",
    "SourceRef",
];

/// Removes from `v`, which is no list, the smallest members that name `f`, the others kept. Returns whether `v`
/// is itself what names it, or has nothing left: it is to go too.
fn strip_members(v: &mut Value, f: &FieldName, depth: usize, out: &mut Strip) -> bool {
    let Value::Object(m) = v else {
        out.removed = out.removed.saturating_add(1);
        return true;
    };
    if depth > MAX_DEPTH || m.keys().any(|k| EXPRESSION.contains(&k.as_str())) {
        out.removed = out.removed.saturating_add(1);
        return true;
    }
    m.retain(|_, x| !refers(x, f) || !strip_members(x, f, depth.saturating_add(1), out));
    m.is_empty()
}

/// Removes, from any other property kept as it was read, the entries of its lists naming `f` (a
/// matrix's expanded rows, `expansionStates`); a property left an empty list goes.
pub(crate) fn strip_properties(map: &mut Map<String, Value>, f: &FieldName) -> Strip {
    let mut out = Strip::default();
    let mut emptied: Vec<String> = Vec::new();
    for (k, v) in map.iter_mut().filter(|(k, _)| !PLACED.contains(&k.as_str())) {
        let before = out.removed;
        strip_lists(v, f, 0, &mut out);
        let left_empty = refers(v, f) && strip_members(v, f, 0, &mut out);
        if left_empty || (out.removed > before && v.as_array().is_some_and(Vec::is_empty)) {
            emptied.push(k.clone());
        }
    }
    for k in emptied {
        map.shift_remove(&k);
    }
    out
}

impl Strip {
    fn add(&mut self, other: Strip) {
        self.removed = self.removed.saturating_add(other.removed);
        self.remaining = self.remaining.saturating_add(other.remaining);
    }
}

/// A copy of `v` with `f` gone from its sorts, filter cards or other properties, and what went.
pub(crate) fn strip_visual(v: &Visual, place: &str, f: &FieldName) -> (Visual, Strip) {
    let mut next = v.clone();
    let st = match place {
        "sort" => strip_sort(&mut next.visual_extra, f),
        "filter" => strip_filters(&mut next.filter_config, f),
        _ => {
            let mut st = strip_properties(&mut next.visual_extra, f);
            st.add(strip_properties(&mut next.extra, f));
            st
        }
    };
    (next, st)
}

/// Whether some field of `v` has the queryRef `name`.
pub(crate) fn has_query_ref(v: &Visual, name: &str) -> bool {
    query::effective(v)
        .as_ref()
        .and_then(|q| q.get("queryState"))
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(Map::values)
        .filter_map(|state| state.get("projections").and_then(Value::as_array))
        .flatten()
        .any(|p| p.get("queryRef").and_then(Value::as_str) == Some(name))
}

/// Removes the visual's formatting entries keyed (`selector.metadata`) to the queryRef `name`.
fn strip_selector(visual_extra: &mut Map<String, Value>, name: &str) -> usize {
    let Some(Value::Object(objects)) = visual_extra.get_mut("objects") else {
        return 0;
    };
    let mut removed = 0usize;
    objects.retain(|_, entries| {
        let Some(list) = entries.as_array_mut() else {
            return true;
        };
        let before = list.len();
        list.retain(|e| e.pointer("/selector/metadata").and_then(Value::as_str) != Some(name));
        let gone = before.saturating_sub(list.len());
        removed = removed.saturating_add(gone);
        gone == 0 || !list.is_empty()
    });
    if removed > 0 && objects.is_empty() {
        visual_extra.shift_remove("objects");
    }
    removed
}

/// `report.remove_reference {place: "selector", page, visual, query_ref}`.
fn remove_selector(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["place", "page", "visual", "query_ref"])?;
    let name = str_param(p, "query_ref")?;
    let (page_key, visual_key) = (str_param(p, "page")?, str_param(p, "visual")?);
    let (_, r) = parts(s)?;
    let pi = page_index(r, page_key)?;
    let page = r.pages.get_mut(pi).ok_or("internal: page index out of range")?;
    let vi = visual_index(page, visual_key)?;
    let v = page
        .visuals
        .get_mut(vi)
        .ok_or("internal: visual index out of range")?;
    if has_query_ref(v, name) {
        return Err(format!(
            "a field of visual `{}` has the queryRef `{name}`: its formatting applies",
            v.name
        ));
    }
    let removed = strip_selector(&mut v.visual_extra, name);
    if removed == 0 {
        return Err(format!(
            "no formatting of visual `{}` is keyed to the queryRef `{name}`",
            v.name
        ));
    }
    let at = json!({"page": page.display_name, "visual": visual_key});
    s.report_dirty = true;
    Ok(json!({"query_ref": name, "place": "selector", "at": at, "removed": removed}))
}

/// `report.remove_reference {place: "interaction", page, visual}`: `visual` is not on the page.
fn remove_interactions(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["place", "page", "visual"])?;
    let (page_key, name) = (str_param(p, "page")?, str_param(p, "visual")?);
    let (_, r) = parts(s)?;
    let pi = page_index(r, page_key)?;
    let page = r.pages.get_mut(pi).ok_or("internal: page index out of range")?;
    if page.visuals.iter().any(|v| v.name == name) {
        return Err(format!(
            "visual `{name}` is on page `{}`: its interactions apply",
            page.display_name
        ));
    }
    let mut removed = 0usize;
    let mut emptied = false;
    if let Some(Value::Array(list)) = page.extra.get_mut("visualInteractions") {
        let before = list.len();
        list.retain(|e| {
            !["source", "target"]
                .iter()
                .any(|end| e.get(end).and_then(Value::as_str) == Some(name))
        });
        removed = before.saturating_sub(list.len());
        emptied = removed > 0 && list.is_empty();
    }
    if removed == 0 {
        return Err(format!(
            "no interaction of page `{}` names the visual `{name}`",
            page.display_name
        ));
    }
    if emptied {
        page.extra.shift_remove("visualInteractions");
    }
    let at = json!({"page": page.display_name});
    s.report_dirty = true;
    Ok(json!({"visual": name, "place": "interaction", "at": at, "removed": removed}))
}

/// `report.remove_reference {place, field?, page?, visual?, bookmark?, query_ref?}`.
pub(crate) fn report_remove_reference(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["field", "place", "page", "visual", "bookmark", "query_ref"])?;
    let place = str_param(p, "place")?.to_ascii_lowercase();
    match place.as_str() {
        "selector" => return remove_selector(s, p),
        "interaction" => return remove_interactions(s, p),
        _ => {}
    }
    allow(p, &["field", "place", "page", "visual", "bookmark"])?;
    let text = str_param(p, "field")?;
    let f = FieldName::parse(text)?;
    let page_key = opt_str(p, "page")?;
    let visual_key = opt_str(p, "visual")?;
    let bookmark_key = opt_str(p, "bookmark")?;
    let (_, r) = parts(s)?;
    let mut at = Map::new();
    let strip = match place.as_str() {
        "drillthrough" => {
            if visual_key.is_some() || bookmark_key.is_some() {
                return Err("place drillthrough takes a page, not a visual or a bookmark".into());
            }
            let key = page_key.ok_or("place drillthrough needs `page`")?;
            let pi = page_index(r, key)?;
            let page = r.pages.get_mut(pi).ok_or("internal: page index out of range")?;
            at.insert("page".into(), json!(page.display_name));
            let (mut config, mut extra) = (page.filter_config.clone(), page.extra.clone());
            let st = strip_drill(&mut config, &mut extra, &f);
            if st.clean() {
                (page.filter_config, page.extra) = (config, extra);
            }
            st
        }
        "formatting" => {
            if bookmark_key.is_some() {
                return Err(
                    "place formatting takes a page and a visual, a page, or neither (the report)".into(),
                );
            }
            match (page_key, visual_key) {
                (None, Some(_)) => return Err("`visual` needs `page`".into()),
                (None, None) => {
                    let mut extra = r.extra.clone();
                    let st = strip_formatting(&mut extra, &f);
                    if st.clean() {
                        r.extra = extra;
                    }
                    st
                }
                (Some(pk), None) => {
                    let pi = page_index(r, pk)?;
                    let page = r.pages.get_mut(pi).ok_or("internal: page index out of range")?;
                    at.insert("page".into(), json!(page.display_name));
                    let mut extra = page.extra.clone();
                    let st = strip_formatting(&mut extra, &f);
                    if st.clean() {
                        page.extra = extra;
                    }
                    st
                }
                (Some(pk), Some(vk)) => {
                    let pi = page_index(r, pk)?;
                    let page = r.pages.get_mut(pi).ok_or("internal: page index out of range")?;
                    at.insert("page".into(), json!(page.display_name));
                    let vi = visual_index(page, vk)?;
                    let v = page
                        .visuals
                        .get_mut(vi)
                        .ok_or("internal: visual index out of range")?;
                    at.insert("visual".into(), json!(v.name));
                    let (mut a, mut b) = (v.visual_extra.clone(), v.extra.clone());
                    let mut st = strip_formatting(&mut a, &f);
                    let st2 = strip_formatting(&mut b, &f);
                    st.removed = st.removed.saturating_add(st2.removed);
                    st.remaining = st.remaining.saturating_add(st2.remaining);
                    if st.clean() {
                        (v.visual_extra, v.extra) = (a, b);
                    }
                    st
                }
            }
        }
        "bookmark" => {
            if page_key.is_some() || visual_key.is_some() {
                return Err("place bookmark takes a bookmark, not a page or a visual".into());
            }
            let key = bookmark_key.ok_or("place bookmark needs `bookmark`")?;
            let i = crate::bookmarks::bookmark_index(r, key)?;
            let b = r
                .bookmarks
                .get_mut(i)
                .ok_or("internal: bookmark index out of range")?;
            at.insert("bookmark".into(), json!(b.name));
            let mut doc = Value::clone(&b.document);
            let st = strip_bookmark(&mut doc, &f);
            if st.clean() {
                b.document = Arc::new(doc);
            }
            st
        }
        "sort" | "filter" | "property" => {
            if bookmark_key.is_some() {
                return Err(format!("place {place} takes no bookmark"));
            }
            match (page_key, visual_key) {
                (None, Some(_)) => return Err("`visual` needs `page`".into()),
                (_, None) if place == "sort" => {
                    return Err("place sort needs `page` and `visual`".into());
                }
                (None, None) if place == "filter" => {
                    let mut config = r.filter_config.clone();
                    let st = strip_filters(&mut config, &f);
                    if st.clean() {
                        r.filter_config = config;
                    }
                    st
                }
                (None, None) => {
                    let (mut a, mut b) = (r.extra.clone(), r.pages_extra.clone());
                    let mut st = strip_properties(&mut a, &f);
                    st.add(strip_properties(&mut b, &f));
                    if st.clean() {
                        (r.extra, r.pages_extra) = (a, b);
                    }
                    st
                }
                (Some(pk), None) => {
                    let pi = page_index(r, pk)?;
                    let page = r.pages.get_mut(pi).ok_or("internal: page index out of range")?;
                    at.insert("page".into(), json!(page.display_name));
                    let (mut config, mut extra) = (page.filter_config.clone(), page.extra.clone());
                    let st = if place == "filter" {
                        strip_filters(&mut config, &f)
                    } else {
                        strip_properties(&mut extra, &f)
                    };
                    if st.clean() {
                        (page.filter_config, page.extra) = (config, extra);
                    }
                    st
                }
                (Some(pk), Some(vk)) => {
                    let pi = page_index(r, pk)?;
                    let page = r.pages.get_mut(pi).ok_or("internal: page index out of range")?;
                    at.insert("page".into(), json!(page.display_name));
                    let vi = visual_index(page, vk)?;
                    let v = page
                        .visuals
                        .get_mut(vi)
                        .ok_or("internal: visual index out of range")?;
                    at.insert("visual".into(), json!(v.name));
                    let st = strip_visual(v, &place, &f);
                    if st.1.clean() {
                        *v = st.0;
                    }
                    st.1
                }
            }
        }
        other => {
            return Err(format!(
                "place `{other}` must be drillthrough (a page's drillthrough or tooltip fields), \
                 formatting, bookmark, sort, filter, property, selector or interaction"
            ));
        }
    };
    if strip.removed == 0 {
        return Err(format!("nothing at that place refers to {text}"));
    }
    if strip.remaining > 0 {
        return Err(format!(
            "{} reference(s) to {text} at that place are not in a part that can be removed alone; \
             nothing was changed (re-bind it with report.rebind, or edit it)",
            strip.remaining
        ));
    }
    s.report_dirty = true;
    Ok(json!({"field": text, "place": place, "at": at, "removed": strip.removed}))
}

// ---------------------------------------------------------------------------------------------
// report.rebind
// ---------------------------------------------------------------------------------------------

/// Points every hierarchy level of `v` that is `from` at `to`: how many were, and how many name
/// their table through a query alias while `to` is on another table (left as they are).
fn rebind_levels(
    v: &mut Value,
    scope: &mut Vec<(String, String)>,
    from: &Level,
    to: &Level,
    depth: usize,
) -> (usize, usize) {
    let mut out = (0usize, 0usize);
    if depth > MAX_DEPTH {
        return out;
    }
    let mut add = |x: (usize, usize)| {
        out = (out.0.saturating_add(x.0), out.1.saturating_add(x.1));
    };
    match v {
        Value::Array(items) => {
            for item in items {
                add(rebind_levels(item, scope, from, to, depth.saturating_add(1)));
            }
        }
        Value::Object(o) => {
            let before = scope.len();
            for item in o.get("From").and_then(Value::as_array).into_iter().flatten() {
                let s = |k: &str| item.get(k).and_then(Value::as_str).map(str::to_string);
                if let (Some(name), Some(entity)) = (s("Name"), s("Entity")) {
                    scope.push((name, entity));
                }
            }
            if let Some(level) = o.get_mut("HierarchyLevel") {
                add(rebind_level(level, scope, from, to));
            }
            for x in o.values_mut() {
                add(rebind_levels(x, scope, from, to, depth.saturating_add(1)));
            }
            scope.truncate(before);
        }
        _ => {}
    }
    out
}

/// The levels `from` of `doc` whose table a query's alias names, pointed at `to`, a level of another table, with an
/// alias of their own. Returns how many.
fn leave_alias(doc: &mut Value, from: &Level, to: &Level) -> usize {
    crate::query_alias::split(doc, &from.0, &to.0, &mut |o, old, new| {
        let Some(v) = o.get_mut("HierarchyLevel") else {
            return false;
        };
        let is = |at: &str, name: &str| {
            let t = v.pointer(at).and_then(Value::as_str);
            t.is_some_and(|t| t.eq_ignore_ascii_case(name))
        };
        if !is("/Expression/Hierarchy/Hierarchy", &from.1)
            || !is("/Level", &from.2)
            || !crate::query_alias::repoint(v.pointer_mut("/Expression/Hierarchy/Expression"), old, new)
        {
            return false;
        }
        for (at, name) in [("/Expression/Hierarchy/Hierarchy", &to.1), ("/Level", &to.2)] {
            if let Some(x) = v.pointer_mut(at) {
                *x = json!(name);
            }
        }
        true
    })
}

/// [`rebind_levels`] on the value of one `HierarchyLevel`.
fn rebind_level(v: &mut Value, scope: &[(String, String)], from: &Level, to: &Level) -> (usize, usize) {
    let text = |v: &Value, at: &str| v.pointer(at).and_then(Value::as_str).map(str::to_string);
    const SOURCE: &str = "/Expression/Hierarchy/Expression/SourceRef";
    let direct = text(v, &format!("{SOURCE}/Entity"));
    let table = direct.clone().or_else(|| {
        let alias = text(v, &format!("{SOURCE}/Source"))?;
        scope
            .iter()
            .rev()
            .find(|(n, _)| *n == alias)
            .map(|(_, e)| e.clone())
    });
    let found = table
        .zip(text(v, "/Expression/Hierarchy/Hierarchy"))
        .zip(text(v, "/Level"))
        .map(|((t, h), l)| (t, h, l));
    if !found.is_some_and(|f| same_level(&f, from)) {
        return (0, 0);
    }
    if direct.is_none() && !from.0.eq_ignore_ascii_case(&to.0) {
        return (0, 1);
    }
    let mut set = |at: &str, name: &str| {
        if let Some(x) = v.pointer_mut(at) {
            *x = json!(name);
        }
    };
    if direct.is_some() {
        set(&format!("{SOURCE}/Entity"), &to.0);
    }
    set("/Expression/Hierarchy/Hierarchy", &to.1);
    set("/Level", &to.2);
    (1, 0)
}

/// The table the report's references give the measure `name`, which must be one.
fn measure_table(r: &Report, name: &str) -> Result<String, String> {
    let mut tables: Vec<String> = Vec::new();
    for (_, doc) in crate::refs::raw_documents_ref(r) {
        crate::refs::find_refs(doc, &mut |site| {
            if site.kind == crate::refs::SiteKind::Measure
                && site.property.eq_ignore_ascii_case(name)
                && !tables.iter().any(|t| t.eq_ignore_ascii_case(site.entity))
            {
                tables.push(site.entity.to_string());
            }
        });
    }
    match tables.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(format!("the report has no measure reference to [{name}]")),
        many => Err(format!(
            "[{name}] is a measure of several tables in the report: name one of {}",
            many.iter()
                .map(|t| crate::edit::dax_column(t, name))
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// `report.rebind` of a hierarchy level the model lacks to another level.
fn rebind_hierarchy_level(s: &mut Session, from: &Level, to_text: &str) -> Result<Value, String> {
    let (model, r) = parts(s)?;
    let model = model.ok_or("report.rebind needs the report's model (none is open)")?;
    let from_text = level_text(from);
    if model_level(model, from).is_some() {
        return Err(format!("{from_text} is in the model: nothing to re-bind"));
    }
    let to = parse_level(to_text)
        .and_then(|l| model_level(model, &l))
        .ok_or_else(|| {
            format!(
                "`to` must be a hierarchy level of the model, as Table[Hierarchy].[Level], not `{to_text}`"
            )
        })?;
    let mut next = r.clone();
    let before = crate::refs::snapshot_query_refs(&next);
    // a stored queryRef is the level's own name (`Sales.Geo.Region`): it follows, unless taken
    let name = |l: &Level| format!("{}.{}.{}", l.0, l.1, l.2);
    let (old_ref, new_ref) = (name(from), name(&to));
    for v in next.pages.iter_mut().flat_map(|p| p.visuals.iter_mut()) {
        if has_query_ref(v, &new_ref) {
            continue;
        }
        let states = v
            .visual_extra
            .get_mut("query")
            .and_then(|q| q.get_mut("queryState"))
            .and_then(Value::as_object_mut);
        for state in states.into_iter().flat_map(Map::values_mut) {
            let projections = state.get_mut("projections").and_then(Value::as_array_mut);
            for p in projections.into_iter().flatten() {
                if let Some(Value::String(q)) = p.get_mut("queryRef")
                    && q.eq_ignore_ascii_case(&old_ref)
                {
                    q.clone_from(&new_ref);
                }
            }
        }
    }
    let (mut count, mut aliased) = (0usize, 0usize);
    for (_, doc) in crate::refs::raw_documents(&mut next) {
        let moved = match from.0.eq_ignore_ascii_case(&to.0) {
            true => 0,
            false => leave_alias(doc, from, &to),
        };
        let (n, a) = rebind_levels(doc, &mut Vec::new(), from, &to, 0);
        count = count.saturating_add(n).saturating_add(moved);
        aliased = aliased.saturating_add(a);
    }
    if aliased > 0 {
        return Err(format!(
            "nothing was changed: {aliased} reference(s) to {from_text} go through a query alias of its table"
        ));
    }
    if count == 0 {
        return Err(format!("the report has no reference to {from_text}"));
    }
    let followed = crate::refs::follow_query_refs(&mut next, &before);
    *r = next;
    s.report_dirty = true;
    Ok(
        json!({"from": from_text, "to": level_text(&to), "kind": "hierarchy level",
              "reference_count": count, "query_refs_updated": followed}),
    )
}

/// `report.rebind {from, to, replace?}`.
pub(crate) fn report_rebind(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["from", "to", "replace"])?;
    let replace = opt_bool(p, "replace")?.unwrap_or(false);
    let from_text = str_param(p, "from")?;
    let to_text = str_param(p, "to")?;
    if let Some(from) = parse_level(from_text) {
        return rebind_hierarchy_level(s, &from, to_text);
    }
    let (table, name) = match parse_field(from_text)? {
        ParsedField::Qualified { table, name } => (table, name),
        // as report.validate names a measure: the table the report's references give it
        ParsedField::Measure(name) => {
            let (_, r) = parts(s)?;
            (measure_table(r, &name)?, name)
        }
        _ => {
            return Err(format!(
                "`from` must name the field as Table[Name], not `{from_text}`"
            ));
        }
    };
    let (model, r) = parts(s)?;
    let model = model.ok_or("report.rebind needs the report's model (none is open)")?;
    let to = crate::refs::resolve_field(Some(model), to_text)?.field;
    let (measure, to_table, to_name) = match &to {
        FieldRef::Column { table, column } => (false, table.clone(), column.clone()),
        FieldRef::Measure { table, measure } => (true, table.clone(), measure.clone()),
        _ => return Err(format!("`to` must be a column or a measure, not `{to_text}`")),
    };
    let present = if measure {
        model.measure(&name).is_some()
    } else {
        model.table(&table).is_some_and(|t| t.column(&name).is_some())
    };
    if present && !replace {
        return Err(format!(
            "{from_text} is in the model: report.rebind re-points references the model cannot \
             resolve; to show {to_text} in its place everywhere in the report, pass \"replace\": true; to \
             give the field another name, rename it with update_report"
        ));
    }
    let change = ModelChange::Rebound {
        measure,
        table,
        name,
        to_table,
        to_name,
    };
    let mut next = r.clone();
    let (effects, _) = apply_change(&mut next, &change, true);
    let count = |k: &str| effects.get(k).and_then(Value::as_u64).unwrap_or(0);
    let found = count("affected_binding_count").saturating_add(count("other_reference_count"));
    let kind = if measure { "measure" } else { "column" };
    if found == 0 {
        return Err(format!(
            "the report has no {kind} reference to {from_text} (`to` is a {kind}, so only {kind} \
             references are re-bound)"
        ));
    }
    if let Some(n) = effects.get("not_updated") {
        return Err(format!("nothing was changed: {}", n.as_str().unwrap_or_default()));
    }
    *r = next;
    s.report_dirty = true;
    let mut out = json!({"from": from_text, "to": field_text(&to), "kind": kind});
    if let (Some(o), Value::Object(e)) = (out.as_object_mut(), effects) {
        for (k, v) in e {
            if k != "hint" && k != "updated" {
                o.insert(k, v);
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Stale queryRefs
// ---------------------------------------------------------------------------------------------

/// A projection whose `queryRef` names another field than the one it projects.
pub(crate) struct StaleRef {
    pub role: String,
    pub index: usize,
    pub query_ref: String,
    /// The field's own queryRef.
    pub expected: String,
    pub field: FieldRef,
    /// Whether `visual.fix_query_refs` renames it (the expected name is free in the visual).
    pub fixable: bool,
}

/// `T.C` inside an aggregation (`Sum(T.C)` → `T.C`), lower-cased.
fn ref_core(r: &str) -> String {
    let r = r.trim();
    let inner = match (r.find('('), r.ends_with(')')) {
        (Some(open), true) if open > 0 => r.get(open + 1..r.len() - 1).unwrap_or(r),
        _ => r,
    };
    inner.to_lowercase()
}

/// The stale projections of `v`'s stored query (case, an aggregation switch and a numeric
/// duplicate suffix are not stale).
pub(crate) fn stale_refs(v: &Visual) -> Vec<StaleRef> {
    let mut out: Vec<StaleRef> = Vec::new();
    let mut all: Vec<String> = Vec::new();
    let states = v
        .visual_extra
        .get("query")
        .and_then(|q| q.get("queryState"))
        .and_then(Value::as_object)
        .into_iter()
        .flatten();
    for (role, state) in states {
        for (index, p) in state
            .get("projections")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            let Some(qr) = p.get("queryRef").and_then(Value::as_str) else {
                continue;
            };
            all.push(qr.to_string());
            let field = query::field_ref(p.get("field"));
            if matches!(field, FieldRef::Other { .. }) {
                continue;
            }
            let Some(expected) = query::default_query_ref(&field) else {
                continue;
            };
            let (got, want) = (ref_core(qr), ref_core(&expected));
            let suffixed = got
                .strip_prefix(&want)
                .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()));
            if got == want || suffixed {
                continue;
            }
            out.push(StaleRef {
                role: role.clone(),
                index,
                query_ref: qr.to_string(),
                expected,
                field,
                fixable: false,
            });
        }
    }
    let wanted: Vec<String> = out.iter().map(|x| x.expected.clone()).collect();
    for x in &mut out {
        let taken = all.contains(&x.expected);
        let shared = wanted.iter().filter(|w| **w == x.expected).count() > 1;
        x.fixable = !taken && !shared;
    }
    out
}

/// `visual.fix_query_refs {page, visual}`.
pub(crate) fn visual_fix_query_refs(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["page", "visual"])?;
    let page_key = str_param(p, "page")?;
    let visual_key = str_param(p, "visual")?;
    let (_, r) = parts(s)?;
    let pi = page_index(r, page_key)?;
    let vi = {
        let page = r.pages.get(pi).ok_or("internal: page index out of range")?;
        visual_index(page, visual_key)?
    };
    let before = crate::refs::snapshot_query_refs(r);
    let v = r
        .pages
        .get_mut(pi)
        .and_then(|pg| pg.visuals.get_mut(vi))
        .ok_or("internal: visual index out of range")?;
    let stale = stale_refs(v);
    if stale.is_empty() {
        return Err(format!("visual `{}` has no stale queryRef", v.name));
    }
    let mut renamed = Vec::new();
    let mut kept = Vec::new();
    for x in &stale {
        let slot = v
            .visual_extra
            .get_mut("query")
            .and_then(|q| q.get_mut("queryState"))
            .and_then(|q| q.get_mut(&x.role))
            .and_then(|q| q.get_mut("projections"))
            .and_then(|q| q.get_mut(x.index))
            .and_then(Value::as_object_mut);
        match slot {
            Some(proj) if x.fixable => {
                proj.insert("queryRef".into(), json!(x.expected));
                renamed.push(json!({"role": x.role, "field": field_text(&x.field),
                                    "from": x.query_ref, "to": x.expected}));
            }
            _ => kept.push(json!({"role": x.role, "query_ref": x.query_ref,
                                  "reason": format!("`{}` is already used in the visual", x.expected)})),
        }
    }
    if renamed.is_empty() {
        return Err(format!(
            "no stale queryRef of visual `{visual_key}` can be renamed: each one's own name is already \
             used by another projection"
        ));
    }
    let followed = crate::refs::follow_query_refs(r, &before);
    s.report_dirty = true;
    Ok(
        json!({"renamed": renamed, "kept": kept, "references_updated": followed.saturating_sub(renamed.len())}),
    )
}

// ---------------------------------------------------------------------------------------------
// Field parameters
// ---------------------------------------------------------------------------------------------

/// The table constructor rows of field parameter `table` and the span of the `NAMEOF` argument
/// naming `f` in each row: `(expression, rows' spans, row index, argument span)`.
fn param_row(
    m: &bicraft_model::SemanticModel,
    table: &str,
    f: &FieldName,
) -> Result<(String, Vec<bicraft_dax::Span>, usize, bicraft_dax::Span), String> {
    let t = m.table(table).ok_or_else(|| crate::not_found::table(m, table))?;
    if !t.columns.iter().any(crate::parameters::is_fields_column) {
        return Err(format!("table `{}` is not a field parameter", t.name));
    }
    let expr = t
        .partitions
        .iter()
        .find(|p| p.source_type.eq_ignore_ascii_case("calculated"))
        .and_then(|p| p.expression.as_deref())
        .ok_or_else(|| format!("field parameter `{}` has no calculated expression", t.name))?;
    let (Some(Expr::TableCtor { rows, .. }), _) = bicraft_dax::parse_expression(expr) else {
        return Err(format!(
            "field parameter `{}` is not a table of tuples {{(\"Label\", NAMEOF(field), order), …}}",
            t.name
        ));
    };
    let spans: Vec<bicraft_dax::Span> = rows.iter().map(Expr::span).collect();
    for (i, row) in rows.iter().enumerate() {
        let Expr::Tuple { items, .. } = row else {
            continue;
        };
        for item in items {
            if let Expr::Call { name, args, .. } = item
                && name.eq_ignore_ascii_case("NAMEOF")
                && let Some(Some(Expr::Column {
                    table: tb,
                    name: n,
                    span,
                    ..
                })) = args.first()
                && n.eq_ignore_ascii_case(&f.name)
                && match (&f.table, tb) {
                    (None, _) => true,
                    (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                    (Some(_), None) => false,
                }
            {
                return Ok((expr.to_string(), spans, i, *span));
            }
        }
    }
    Err(format!("field parameter `{}` does not list that field", t.name))
}

fn dax_field(table: &str, name: &str) -> String {
    format!("'{}'[{}]", table.replace('\'', "''"), name.replace(']', "]]"))
}

/// What running a finding's fix changes in what the report shows or the model computes, in one
/// sentence; `None` when nothing a reader sees changes (a leftover nothing reads goes).
pub(crate) fn fix_changes(fix: &Value) -> Option<String> {
    let command = fix.get("command").and_then(Value::as_str)?;
    let param = |k: &str| fix.pointer(&format!("/params/{k}")).and_then(Value::as_str);
    Some(match (command, param("place")) {
        ("report.rebind", _) => format!(
            "everything in the report that named the missing field shows {} instead",
            param("to")?
        ),
        ("report.remove_reference", Some("drillthrough")) => "the page no longer receives this field".into(),
        ("report.remove_reference", Some("formatting")) => {
            "the formatting this field drives goes back to its default".into()
        }
        ("report.remove_reference", Some("bookmark")) => {
            "the bookmark no longer sets this filter, sort or format".into()
        }
        ("report.remove_reference", Some("sort")) => "the visual takes its default sort".into(),
        ("report.remove_reference", Some("property")) => {
            "the state saved for this field (such as a matrix's expanded rows) goes".into()
        }
        ("report.remove_reference", Some("filter"))
        | ("visual.clear_filters" | "page.clear_filters" | "report.clear_filters", _) => {
            "the filter goes: rows it kept out are counted again".into()
        }
        ("visual.unbind", _) => "the field leaves the visual".into(),
        ("parameter.fix_field", _) => match param("to") {
            Some(to) => format!("the parameter's row shows {to} instead"),
            None => "the row leaves the parameter: readers no longer choose it".into(),
        },
        ("relationship.set", _) => "filters no longer cross this relationship: results that used \
                                    it change, unless a measure asks for it with USERELATIONSHIP"
            .into(),
        ("column.set", _) => "the column sorts by its own values".into(),
        ("measure.set", _) => {
            "the static format string goes: the dynamic one alone formats the measure".into()
        }
        ("page.rename", _) => "readers see the page's new name".into(),
        ("visual.set_position", _) => "the visual moves or takes a size on its page".into(),
        _ => return None,
    })
}

/// `parameter.fix_field {name, field, to?}`.
pub(crate) fn parameter_fix_field(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["name", "field", "to"])?;
    let table = str_param(p, "name")?.to_string();
    let field = str_param(p, "field")?;
    let f = FieldName::parse(field)?;
    let to = opt_str(p, "to")?;
    let model = crate::commands::model(s)?;
    let (expr, spans, row, arg) = param_row(model, &table, &f)?;
    let cut = |sp: bicraft_dax::Span| expr.get(sp.start..sp.end).ok_or("internal: span out of range");
    let (new_expr, action) = match to {
        Some(to) => {
            let target = crate::refs::resolve_field(Some(model), to)?.field;
            let text = match &target {
                FieldRef::Column { table, column } => dax_field(table, column),
                FieldRef::Measure { table, measure } => dax_field(table, measure),
                _ => return Err(format!("`to` must be a column or a measure, not `{to}`")),
            };
            let head = expr.get(..arg.start).ok_or("internal: span out of range")?;
            let tail = expr.get(arg.end..).ok_or("internal: span out of range")?;
            (format!("{head}{text}{tail}"), json!({"rebound": text}))
        }
        None => {
            if spans.len() <= 1 {
                return Err(format!(
                    "{field} is the only field of `{table}`: give `to`, or remove the table (table.remove)"
                ));
            }
            let kept: Vec<&str> = spans
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != row)
                .map(|(_, sp)| cut(*sp))
                .collect::<Result<_, _>>()?;
            (
                format!("{{\n    {}\n}}", kept.join(",\n    ")),
                json!({"removed": row}),
            )
        }
    };
    let expression = new_expr.clone();
    let name = table.clone();
    apply(s, &json!({}), move |m| {
        let t = m
            .table_mut(&name)
            .ok_or_else(|| format!("the model has no table `{name}`"))?;
        let part = t
            .partitions
            .iter_mut()
            .find(|p| p.source_type.eq_ignore_ascii_case("calculated"))
            .ok_or("internal: the calculated partition went")?;
        part.expression = Some(expression.clone());
        let mut edit =
            Edit::new(json!({"table": t.name, "field": field, "expression": expression, "change": action}));
        edit.check(format!("calculated table '{}'", t.name), &expression, None);
        Ok(edit)
    })
}
