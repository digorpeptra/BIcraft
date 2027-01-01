//! Showing other fields in visuals whose look is kept (docs/inspiration.md "Take a visual"):
//! `visual.replace_fields {page, visual | visuals, fields: [{from, to}]}`, and the same `fields`
//! at `visual.paste`, so that a chart copied from another report shows this model's fields.
//!
//! A replaced field keeps its place in its role, and the formatting, sorts and analytics lines
//! that name it follow, as `report.rebind` makes them follow for a whole report. What a field
//! carries that belongs to its own values does not follow: the filters on it (they list values
//! of the old field), what a slicer on it has selected, and the name given to it in the visual.
//! `to: null` takes the field out. The state of the visuals in the report's bookmarks is changed the
//! same way, and the visual calculations follow the names of the fields they compute with.
//!
//! What is replaced is a column, a measure, a level of a hierarchy (`Shop[Places].[Town]`), a group
//! or a visual calculation (`[Running total]`). The replacement goes through names no model has (one
//! for each pair), so that two fields can be exchanged. A measure the model does not have can come
//! along instead, with its formula ([`crate::measure_clip`]).
//!
//! Role: edit field visual

use std::sync::Arc;

use bicraft_model::{DataType, SemanticModel};
use bicraft_report::{FieldRef, NamedDocument, Page, Report, Resource, Visual, query};
use serde_json::{Map, Value, json};

use crate::Session;
use crate::measure_clip::{self, Chosen, Definitions};
use crate::params::{allow, opt_bool, opt_str, str_param};
use crate::refs::{ModelChange, ParsedField, SiteKind, apply_change, field_text, find_refs, parse_field};
use crate::report::{page_index, parts, visual_index};
use crate::report_fix::{
    FieldName, level_text, model_level, parse_level, refers, strip_bookmark, strip_filters, strip_formatting,
    strip_sort,
};

/// Most pairs one call takes.
const MAX_PAIRS: usize = 200;
/// Most visuals one call changes.
const MAX_VISUALS: usize = 500;
/// Most values an answer names.
const MAX_VALUES: usize = 50;
/// Deepest JSON nesting followed.
const MAX_DEPTH: usize = 128;

/// A field the visuals show or refer to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Used {
    pub measure: bool,
    /// Empty for a visual calculation.
    pub table: String,
    /// The column, the measure, the level or the calculation.
    pub name: String,
    /// The hierarchy of a level.
    pub hierarchy: Option<String>,
    /// A visual calculation.
    pub calculation: bool,
    /// The roles it is in (none: a filter, a sort or the formatting names it).
    pub roles: Vec<String>,
    /// It is in a role as a column that groups, not only aggregated.
    pub groups: bool,
}

impl Used {
    /// A column, or the group column of a group.
    pub(crate) fn is_column(&self) -> bool {
        !self.measure && !self.calculation && self.hierarchy.is_none()
    }

    fn kind(&self) -> &'static str {
        match self {
            _ if self.calculation => "visual_calculation",
            _ if self.measure => "measure",
            _ if self.hierarchy.is_some() => "hierarchy_level",
            _ => "column",
        }
    }

    fn same(&self, o: &Used) -> bool {
        let eq = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        self.kind() == o.kind()
            && eq(&self.table, &o.table)
            && eq(&self.name, &o.name)
            && eq(
                self.hierarchy.as_deref().unwrap_or(""),
                o.hierarchy.as_deref().unwrap_or(""),
            )
    }

    /// As commands write it: `Sales[Region]`, `[Total sales]`, `Shop[Places].[Town]`.
    pub(crate) fn text(&self) -> String {
        if let Some(h) = &self.hierarchy {
            level_text(&(self.table.clone(), h.clone(), self.name.clone()))
        } else if self.measure || self.calculation {
            crate::edit::dax_measure(&self.name)
        } else {
            crate::edit::dax_column(&self.table, &self.name)
        }
    }
}

/// The fields of `visuals`, in the order of their roles, then those that only their sorts, filters
/// and formatting name.
pub(crate) fn used(visuals: &[Visual]) -> Vec<Used> {
    let mut out: Vec<Used> = Vec::new();
    let mut add = |new: Used, role: Option<&str>| {
        let u = match out.iter().position(|u| u.same(&new)) {
            Some(i) => out.get_mut(i),
            None => {
                out.push(Used {
                    groups: false,
                    ..new.clone()
                });
                out.last_mut()
            }
        };
        let Some(u) = u else { return };
        u.groups |= new.groups;
        if let Some(r) = role
            && !u.roles.iter().any(|x| x == r)
        {
            u.roles.push(r.to_string());
        }
    };
    let field = |measure: bool, table: &str, name: &str, groups: bool| Used {
        measure,
        table: table.to_string(),
        name: name.to_string(),
        hierarchy: None,
        calculation: false,
        roles: Vec::new(),
        groups,
    };
    for b in visuals.iter().flat_map(|v| &v.fields) {
        let role = Some(b.role.as_str());
        match &b.field {
            FieldRef::Column { table, column } => add(field(false, table, column, true), role),
            FieldRef::Aggregation { table, column, .. } => add(field(false, table, column, false), role),
            FieldRef::Measure { table, measure } => add(field(true, table, measure, false), role),
            FieldRef::Other { raw } => {
                if let Some(c) = query::visual_calc(&b.field) {
                    let calculation = true;
                    add(
                        Used {
                            calculation,
                            ..field(false, "", &c.name, false)
                        },
                        role,
                    );
                } else if let Some((t, h, l)) = query::hierarchy_level(raw) {
                    let hierarchy = Some(h);
                    add(
                        Used {
                            hierarchy,
                            ..field(false, &t, &l, true)
                        },
                        role,
                    );
                } else if let Some((t, c)) = query::group_ref(raw) {
                    add(field(false, &t, &c, true), role);
                } else {
                    find_refs(raw, &mut |s| {
                        if s.kind != SiteKind::Table && !s.extension {
                            let measure = s.kind == SiteKind::Measure;
                            add(field(measure, s.entity, s.property, false), role);
                        }
                    });
                }
            }
        }
    }
    for v in visuals {
        let docs = v.visual_extra.values().chain(v.filter_config.as_ref());
        for d in docs {
            find_refs(d, &mut |s| {
                if s.kind != SiteKind::Table && !s.extension {
                    add(
                        field(s.kind == SiteKind::Measure, s.entity, s.property, false),
                        None,
                    );
                }
            });
        }
    }
    out
}

/// The type of column `table[name]` as commands write types (`date`, `text`, `number`…).
pub(crate) fn type_name(m: &SemanticModel, table: &str, name: &str) -> Option<&'static str> {
    let c = m.table(table)?.column(name)?;
    Some(match c.data_type {
        DataType::DateTime => "date",
        DataType::String => "text",
        DataType::Boolean => "boolean",
        DataType::Int64 | DataType::Double | DataType::Decimal => "number",
        _ => return None,
    })
}

/// What a clip says of its fields (`clip.fields`), for the report it is pasted in, whose model
/// does not have them: `[{field, kind, type?, roles}]`.
pub(crate) fn describe(m: Option<&SemanticModel>, visuals: &[Visual]) -> Value {
    Value::Array(
        used(visuals)
            .iter()
            .map(|u| {
                let mut o = json!({
                    "field": u.text(),
                    "kind": u.kind(),
                    "roles": u.roles,
                });
                if let Some(t) = m
                    .filter(|_| u.is_column())
                    .and_then(|m| type_name(m, &u.table, &u.name))
                {
                    o["type"] = json!(t);
                }
                o
            })
            .collect(),
    )
}

/// Whether the model has the field.
fn known(m: &SemanticModel, u: &Used) -> bool {
    if u.calculation {
        return true;
    }
    if let Some(h) = &u.hierarchy {
        return model_level(m, &(u.table.clone(), h.clone(), u.name.clone())).is_some();
    }
    let Some(t) = m.table(&u.table) else {
        return false;
    };
    if u.measure {
        t.measure(&u.name).is_some()
    } else {
        t.column(&u.name).is_some()
    }
}

/// The only field of the model with the same name and kind, as commands write it.
fn namesake(m: &SemanticModel, u: &Used) -> Option<String> {
    if u.measure {
        return m.measure(&u.name).map(|(_, x)| crate::edit::dax_measure(&x.name));
    }
    let mut hits = m.tables.iter().filter_map(|t| {
        t.column(&u.name)
            .map(|c| crate::edit::dax_column(&t.name, &c.name))
    });
    let one = hits.next()?;
    hits.next().is_none().then_some(one)
}

/// The fields `visuals` show that `m` does not have, to choose others for them:
/// `[{field, kind, type?, roles, suggestion, definition?, needs?}]`. The types come from the clip's
/// own list; `definition` says that the measure can come along, `needs` which columns its formula
/// names that `m` does not have.
pub(crate) fn missing(
    m: &SemanticModel,
    visuals: &[Visual],
    described: Option<&Value>,
    definitions: &Definitions,
) -> Vec<Value> {
    let typed = |text: &str| {
        described?
            .as_array()?
            .iter()
            .find(|d| d.get("field").and_then(Value::as_str) == Some(text))?
            .get("type")?
            .as_str()
            .filter(|t| ["date", "text", "boolean", "number"].contains(t))
    };
    used(visuals)
        .iter()
        .filter(|u| !u.roles.is_empty() && !known(m, u))
        .map(|u| {
            let text = u.text();
            let mut o = json!({
                "field": text,
                "kind": u.kind(),
                "type": typed(&text),
                "roles": u.roles,
                "suggestion": namesake(m, u),
            });
            if u.measure
                && definitions.defines(&u.name)
                && let Ok((columns, _)) =
                    measure_clip::lacking(definitions, m, std::slice::from_ref(&u.name), &[])
            {
                o["definition"] = json!(true);
                let need = |c: &Used| {
                    json!({
                        "field": c.text(),
                        "type": measure_clip::type_of(definitions, c),
                        "suggestion": namesake(m, c),
                    })
                };
                o["needs"] = columns.iter().map(need).collect();
            }
            o
        })
        .collect()
}

/// One replacement, checked: a field the visuals show (or the formulas of the measures that come
/// along name), and what takes its place; `None`: the field is taken out.
type Pair = Chosen;

/// `fields`: `[{from, to}]`, each `from` a field the visuals show (or one of `also`) and `to` one of
/// the model's, or null.
fn pairs(m: &SemanticModel, visuals: &[Visual], also: &[Used], fields: &Value) -> Result<Vec<Pair>, String> {
    let list = fields.as_array().ok_or(
        "`fields` must be a list of {from, to}: a field the visual shows, and the one to show instead",
    )?;
    if list.len() > MAX_PAIRS {
        return Err(format!("`fields` lists more than {MAX_PAIRS} fields"));
    }
    let mut have = used(visuals);
    for u in also {
        if !have.iter().any(|h| h.same(u)) {
            have.push(u.clone());
        }
    }
    let mut out: Vec<Pair> = Vec::with_capacity(list.len());
    for (i, item) in list.iter().enumerate() {
        let at = |e: String| format!("fields[{i}]: {e}");
        if !item.is_object() {
            return Err(at("must be {from, to}".into()));
        }
        allow(item, &["from", "to"]).map_err(at)?;
        let text = str_param(item, "from").map_err(at)?;
        let from = named(&have, text)
            .map_err(at)?
            .ok_or_else(|| {
                let shown: Vec<String> = have.iter().map(Used::text).collect();
                at(format!(
                    "the visuals do not show {text} (they show: {})",
                    shown.join(", ")
                ))
            })?
            .clone();
        if out.iter().any(|(f, _)| f.same(&from)) {
            return Err(at(format!("{text} is listed twice")));
        }
        let to = match item.get("to") {
            None => {
                return Err(at(
                    "missing parameter `to` (a field, or null to take it out)".into()
                ));
            }
            Some(Value::Null) => None,
            Some(Value::String(to)) => Some(target(m, &from, to).map_err(at)?),
            Some(_) => return Err(at("`to` must be a field, or null to take it out".into())),
        };
        out.push((from, to));
    }
    Ok(out)
}

/// The field of `have` that `text` names; `[Name]` is a measure, else a visual calculation.
fn named<'u>(have: &'u [Used], text: &str) -> Result<Option<&'u Used>, String> {
    let eq = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    if let Some((t, h, l)) = parse_level(text) {
        let hit = |u: &&Used| {
            u.hierarchy.as_deref().is_some_and(|x| eq(x, &h)) && eq(&u.table, &t) && eq(&u.name, &l)
        };
        return Ok(have.iter().find(hit));
    }
    Ok(match parse_field(text)? {
        ParsedField::Measure(name) => {
            let of = |measure: bool| {
                have.iter()
                    .find(|u| eq(&u.name, &name) && if measure { u.measure } else { u.calculation })
            };
            of(true).or_else(|| of(false))
        }
        ParsedField::Qualified { table, name }
        | ParsedField::Aggregation {
            table, column: name, ..
        } => have
            .iter()
            .find(|u| u.hierarchy.is_none() && eq(&u.name, &name) && eq(&u.table, &table)),
    })
}

/// The field of the model `text` names, as it can stand where `from` is.
fn target(m: &SemanticModel, from: &Used, text: &str) -> Result<FieldRef, String> {
    let Some(level) = parse_level(text) else {
        return fitting(m, from, crate::refs::resolve_field(Some(m), text)?.field);
    };
    let (t, h, l) =
        model_level(m, &level).ok_or_else(|| format!("the model has no hierarchy level {text}"))?;
    if !from.groups {
        return Err(format!(
            "{} is a value of the visual: replace it by a measure or a column, not by a hierarchy level",
            from.text()
        ));
    }
    Ok(FieldRef::Other {
        raw: query::hierarchy_level_json(&t, &h, &l),
    })
}

/// `to` as it can stand where `from` is: a column takes the place of a column that groups; a
/// value (a measure, an aggregated column) is replaced by a value, a column alone being added
/// up when it holds numbers and counted otherwise.
fn fitting(m: &SemanticModel, from: &Used, to: FieldRef) -> Result<FieldRef, String> {
    match &to {
        FieldRef::Measure { .. } | FieldRef::Aggregation { .. } if from.groups => Err(format!(
            "{} groups the visual's data: replace it by a column, not by {}",
            from.text(),
            field_text(&to)
        )),
        FieldRef::Column { table, column } if from.measure || from.calculation => {
            let numeric = m.table(table).and_then(|t| t.column(column)).is_some_and(|c| {
                matches!(
                    c.data_type,
                    DataType::Int64 | DataType::Double | DataType::Decimal
                )
            });
            Ok(FieldRef::Aggregation {
                table: table.clone(),
                column: column.clone(),
                function: if numeric { "Sum" } else { "CountNonNull" }.into(),
            })
        }
        _ => Ok(to),
    }
}

/// How a field is written where it is replaced whole.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Measure,
    /// A column with the aggregation around it.
    Aggregated,
    /// A column that groups.
    Column,
}

/// Replaces in `v` each node `hit` recognises by `new`.
fn replace_nodes(v: &mut Value, hit: &dyn Fn(&Value) -> bool, new: &Value, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    if hit(v) {
        v.clone_from(new);
        return;
    }
    let inside = |x: &mut Value| replace_nodes(x, hit, new, depth.saturating_add(1));
    match v {
        Value::Array(a) => a.iter_mut().for_each(inside),
        Value::Object(o) => o.values_mut().for_each(inside),
        _ => {}
    }
}

/// Whether `x` names `table[name]` with its table in place (not through an alias).
fn names_field(x: Option<&Value>, table: &str, name: &str) -> bool {
    x.is_some_and(|x| {
        let text = |at: &str| x.pointer(at).and_then(Value::as_str);
        text("/Property").is_some_and(|p| p.eq_ignore_ascii_case(name))
            && text("/Expression/SourceRef/Entity").is_some_and(|e| e.eq_ignore_ascii_case(table))
    })
}

/// Replaces in `v` each reference to the field held under the name `held` (see [`swap`]), written as
/// `shape`, by `new`.
fn replace_held(v: &mut Value, shape: Shape, held: &str, new: &Value) {
    let hit = |x: &Value| {
        let at = match shape {
            Shape::Measure => x.get("Measure"),
            Shape::Aggregated => x.pointer("/Aggregation/Expression/Column"),
            Shape::Column => x.get("Column"),
        };
        names_field(at, HELD, held)
    };
    replace_nodes(v, &hit, new, 0);
}

/// The stored projections that now show `new` take its own names.
fn name_projections(v: &mut Visual, new: &FieldRef, json: &Value) {
    let Some(states) = v
        .visual_extra
        .get_mut("query")
        .and_then(|q| q.get_mut("queryState"))
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    for p in states
        .values_mut()
        .filter_map(|r| r.get_mut("projections"))
        .filter_map(Value::as_array_mut)
        .flatten()
    {
        if p.get("field") == Some(json)
            && let Some(o) = p.as_object_mut()
        {
            if let Some(r) = query::default_query_ref(new) {
                o.insert("queryRef".into(), json!(r));
            }
            o.insert("nativeQueryRef".into(), json!(query::default_native_name(new)));
        }
    }
}

/// The table of the names no model has, under which the replaced fields are held (see [`swap`]).
const HELD: &str = "\u{1}";

/// What a replacement changes: visuals, their phone documents and their state in bookmarks.
pub(crate) struct Shown {
    pub visuals: Vec<Visual>,
    pub phone: Vec<Option<Value>>,
    /// For each bookmark that holds some of the visuals: their containers, by visual.
    pub states: Vec<Map<String, Value>>,
}

impl Shown {
    fn report(self) -> Result<Report, String> {
        let mut resources = Vec::new();
        for (v, d) in self.visuals.iter().zip(&self.phone) {
            if let Some(d) = d {
                resources.push(Resource {
                    path: phone_path(&v.name),
                    bytes: serde_json::to_vec(d).map_err(|e| e.to_string())?,
                });
            }
        }
        let bookmark = |(i, c): (usize, Map<String, Value>)| NamedDocument {
            name: i.to_string(),
            document: Arc::new(json!({
                "explorationState": {"sections": {PAGE: {"visualContainers": c}}}
            })),
        };
        Ok(Report {
            pages: vec![Page {
                name: PAGE.into(),
                visuals: self.visuals,
                ..Page::default()
            }],
            resources,
            bookmarks: self.states.into_iter().enumerate().map(bookmark).collect(),
            ..Report::default()
        })
    }

    fn of(mut r: Report) -> Shown {
        let phone = visuals(&r)
            .map(|v| {
                let res = r.resources.iter().find(|x| x.path == phone_path(&v.name))?;
                serde_json::from_slice(&res.bytes).ok()
            })
            .collect();
        let states = r
            .bookmarks
            .iter_mut()
            .map(|b| containers(b).cloned().unwrap_or_default())
            .collect();
        Shown {
            visuals: r.pages.pop().map(|g| g.visuals).unwrap_or_default(),
            phone,
            states,
        }
    }
}

const PAGE: &str = "p";

/// A stored projection: its visual, its role and its place there.
type At = (usize, String, usize);

/// The stored projections of the field held under the name `held`.
fn held_projections(r: &Report, held: &str) -> Vec<At> {
    let mut out = Vec::new();
    for (i, v) in visuals(r).enumerate() {
        let roles = v
            .visual_extra
            .get("query")
            .and_then(|q| q.get("queryState"))
            .and_then(Value::as_object);
        for (role, state) in roles.into_iter().flatten() {
            let list = state.get("projections").and_then(Value::as_array);
            for (k, p) in list.into_iter().flatten().enumerate() {
                let mut hit = false;
                if let Some(f) = p.get("field") {
                    find_refs(f, &mut |s| hit |= s.entity == HELD && s.property == held);
                }
                if hit {
                    out.push((i, role.clone(), k));
                }
            }
        }
    }
    out
}

/// Those projections take the name of the field they show now, by which visual calculations compute
/// with it.
fn name_again(r: &mut Report, at: &[At]) {
    for (i, role, k) in at {
        let p = visuals_mut(r)
            .nth(*i)
            .and_then(|v| v.visual_extra.get_mut("query"))
            .and_then(|q| {
                q.get_mut("queryState")?
                    .get_mut(role)?
                    .get_mut("projections")?
                    .get_mut(*k)
            });
        if let Some(p) = p
            && let field = query::field_ref(p.get("field"))
            && !matches!(field, FieldRef::Other { .. })
            && let Some(o) = p.as_object_mut()
        {
            o.insert("nativeQueryRef".into(), json!(query::default_native_name(&field)));
        }
    }
}

fn phone_path(visual: &str) -> String {
    format!("definition/pages/{PAGE}/visuals/{visual}/mobile.json")
}

fn containers(b: &mut NamedDocument) -> Option<&mut Map<String, Value>> {
    Arc::make_mut(&mut b.document)
        .get_mut("explorationState")?
        .get_mut("sections")?
        .get_mut(PAGE)?
        .get_mut("visualContainers")?
        .as_object_mut()
}

fn visuals(r: &Report) -> impl Iterator<Item = &Visual> {
    r.pages.iter().flat_map(|g| &g.visuals)
}

fn visuals_mut(r: &mut Report) -> impl Iterator<Item = &mut Visual> {
    r.pages.iter_mut().flat_map(|g| &mut g.visuals)
}

/// The filter a slicer keeps of its selection (`general.filter` of `objects`), when it names `f`, goes:
/// it lists values of the old field. How many went.
fn strip_selection(objects: Option<&mut Value>, f: &FieldName) -> usize {
    let Some(entries) = objects
        .and_then(|o| o.get_mut("general"))
        .and_then(Value::as_array_mut)
    else {
        return 0;
    };
    let mut n = 0usize;
    entries.retain_mut(|e| {
        let Some(p) = e.get_mut("properties").and_then(Value::as_object_mut) else {
            return true;
        };
        if p.get("filter").is_some_and(|x| refers(x, f)) {
            p.shift_remove("filter");
            n = n.saturating_add(1);
            return !p.is_empty();
        }
        true
    });
    n
}

/// The same in the state bookmarks keep: the filters on the field, a slicer's selection, and the data
/// points selected when the field groups them.
fn strip_state(r: &mut Report, f: &FieldName, groups: bool) -> usize {
    let mut n = 0usize;
    for c in r.bookmarks.iter_mut().filter_map(containers) {
        for state in c.values_mut() {
            if let Some(filters) = state.get_mut("filters") {
                n = n.saturating_add(strip_bookmark(filters, f).removed);
            }
            n = n.saturating_add(strip_selection(
                state.pointer_mut("/singleVisual/objects/merge"),
                f,
            ));
            if groups
                && let Some(o) = state.as_object_mut()
                && o.shift_remove("highlight").is_some()
            {
                n = n.saturating_add(1);
            }
        }
    }
    n
}

/// The values of the column `f` that the formatting of `v` names (`selector` of a colour set for one
/// value), as they are written.
fn formatted_values(v: &Visual, f: &FieldName, out: &mut Vec<String>) {
    fn walk(v: &Value, f: &FieldName, inside: bool, depth: usize, out: &mut Vec<String>) {
        if depth > MAX_DEPTH || out.len() >= MAX_VALUES {
            return;
        }
        if inside
            && let Some(c) = v.get("Comparison")
            && c.get("Left").is_some_and(|l| refers(l, f))
            && let Some(x) = c.pointer("/Right/Literal/Value").and_then(Value::as_str)
        {
            let x = match x.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')) {
                Some(text) => text.replace("''", "'"),
                None => x.trim_end_matches(['L', 'D', 'M']).to_string(),
            };
            if !out.contains(&x) {
                out.push(x);
            }
            return;
        }
        let depth = depth.saturating_add(1);
        match v {
            Value::Array(a) => a.iter().for_each(|x| walk(x, f, inside, depth, out)),
            Value::Object(o) => o
                .iter()
                .for_each(|(k, x)| walk(x, f, inside || k == "selector", depth, out)),
            _ => {}
        }
    }
    if let Some(o) = v.visual_extra.get("objects") {
        walk(o, f, false, 0, out);
    }
}

/// Holds under the name `held` what is replaced whole: a level, a group's field, a visual calculation.
fn hold_whole(r: &mut Report, from: &Used, held: &str) {
    let eq = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let hit = |x: &Value| {
        if from.calculation {
            let name = x.pointer("/NativeVisualCalculation/Name").and_then(Value::as_str);
            return name.is_some_and(|n| eq(n, &from.name));
        }
        match &from.hierarchy {
            Some(h) => query::hierarchy_level(x)
                .is_some_and(|(t, h2, l)| eq(&t, &from.table) && eq(&h2, h) && eq(&l, &from.name)),
            None => query::group_ref(x).is_some_and(|(t, c)| eq(&t, &from.table) && eq(&c, &from.name)),
        }
    };
    let (table, name) = (HELD.to_string(), held.to_string());
    let to = if from.calculation {
        FieldRef::Measure { table, measure: name }
    } else {
        FieldRef::Column { table, column: name }
    };
    let new = query::field_json(&to);
    let before = crate::refs::snapshot_query_refs(r);
    for v in visuals_mut(r) {
        for b in &mut v.fields {
            if matches!(&b.field, FieldRef::Other { raw } if hit(raw)) {
                b.field = to.clone();
            }
        }
        for x in v.visual_extra.values_mut().chain(v.extra.values_mut()) {
            replace_nodes(x, &hit, &new, 0);
        }
        name_projections(v, &to, &new);
    }
    for c in r.bookmarks.iter_mut().filter_map(containers) {
        c.values_mut().for_each(|x| replace_nodes(x, &hit, &new, 0));
    }
    crate::refs::follow_query_refs(r, &before);
}

/// `expression` with the names `to` gives in place of those it computes with.
fn with_names(expression: &str, to: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(expression.len());
    let mut at = 0usize;
    for t in bicraft_dax::tokenize(expression) {
        if let bicraft_dax::TokenKind::Bracket(name) = &t.kind
            && let Some(new) = to(name)
            && let Some(before) = expression.get(at..t.span.start)
        {
            out.push_str(before);
            out.push_str(&crate::edit::dax_measure(&new));
            at = t.span.end;
        }
    }
    out.push_str(expression.get(at..).unwrap_or_default());
    out
}

/// The visual calculations of `v` follow the names of its fields, which were `names` when its fields
/// were `fields`.
fn follow_names(v: &mut Visual, fields: &[FieldRef], names: &[Vec<String>]) {
    let now = crate::visual_calcs::field_names(v);
    let mut map: Vec<(&String, &String)> = Vec::new();
    for (((old, new), was), b) in names.iter().zip(&now).zip(fields).zip(&v.fields) {
        if *was != b.field
            && let Some(new) = new.first()
        {
            map.extend(old.iter().map(|o| (o, new)));
        }
    }
    if map.is_empty() {
        return;
    }
    let to = |n: &str| {
        let hit = map.iter().find(|(o, _)| o.eq_ignore_ascii_case(n));
        hit.map(|(_, new)| (*new).clone())
    };
    for b in &mut v.fields {
        let Some(c) = query::visual_calc(&b.field) else {
            continue;
        };
        let expression = with_names(&c.expression, &to);
        let old = query::field_json(&b.field);
        if expression != c.expression
            && let FieldRef::Other { raw } = &mut b.field
            && let Some(e) = raw.pointer_mut("/NativeVisualCalculation/Expression")
        {
            *e = json!(expression);
            if let Some(q) = v.visual_extra.get_mut("query") {
                replace_nodes(q, &|x| *x == old, raw, 0);
            }
        }
    }
}

/// The calculations of `v` that compute with one of `names`.
fn computing_with(v: &Visual, names: &[String]) -> Vec<String> {
    let uses = |e: &str| {
        bicraft_dax::tokenize(e).iter().any(|t| {
            matches!(&t.kind, bicraft_dax::TokenKind::Bracket(n)
                if names.iter().any(|x| x.eq_ignore_ascii_case(n)))
        })
    };
    v.fields
        .iter()
        .filter_map(|b| query::visual_calc(&b.field))
        .filter(|c| uses(&c.expression))
        .map(|c| c.name)
        .collect()
}

/// `shown` with the fields of `pairs` replaced, and what was done: `[{from, to, filters_removed?,
/// values?, calculations?}]`. Nothing is changed on an error.
pub(crate) fn swap(shown: Shown, pairs: &[Pair]) -> Result<(Shown, Vec<Value>), String> {
    // a report of these visuals alone, so that nothing else follows the change
    let mut r = shown.report()?;
    let fields: Vec<Vec<FieldRef>> = visuals(&r)
        .map(|v| v.fields.iter().map(|b| b.field.clone()).collect())
        .collect();
    let names: Vec<Vec<Vec<String>>> = visuals(&r).map(crate::visual_calcs::field_names).collect();
    let mut done = Vec::with_capacity(pairs.len());
    // first out of the way of each other: names no model has
    for (i, (from, to)) in pairs.iter().enumerate() {
        let (mut filters, mut values) = (0usize, Vec::new());
        if !from.calculation {
            let name = FieldName {
                table: Some(from.table.clone()),
                name: from.hierarchy.clone().unwrap_or_else(|| from.name.clone()),
                level: from.hierarchy.as_ref().map(|_| from.name.clone()),
            };
            for v in visuals_mut(&mut r) {
                filters = filters
                    .saturating_add(strip_filters(&mut v.filter_config, &name).removed)
                    .saturating_add(strip_selection(v.visual_extra.get_mut("objects"), &name));
                if to.is_some() {
                    formatted_values(v, &name, &mut values);
                }
            }
            filters = filters.saturating_add(strip_state(&mut r, &name, from.groups));
        }
        let held = i.to_string();
        hold_whole(&mut r, from, &held);
        if from.hierarchy.is_none() && !from.calculation {
            rebound(&mut r, from.measure, &from.table, &from.name, HELD, &held);
        }
        let mut o = json!({"from": from.text(), "to": to.as_ref().map(field_text)});
        if filters > 0 {
            o["filters_removed"] = json!(filters);
        }
        if !values.is_empty() {
            o["values"] = json!(values);
        }
        done.push(o);
    }
    for (i, (from, to)) in pairs.iter().enumerate() {
        let Some(to) = to else { continue };
        let held = i.to_string();
        for b in visuals_mut(&mut r).flat_map(|v| &mut v.fields) {
            if held_by(&b.field, &held) {
                b.display_name = None;
            }
        }
        let value = from.measure || from.calculation;
        let renamed = held_projections(&r, &held);
        match to {
            FieldRef::Column { table, column } => rebound(&mut r, false, HELD, &held, table, column),
            FieldRef::Measure { table, measure } if value => {
                rebound(&mut r, true, HELD, &held, table, measure);
            }
            to => replace_whole(&mut r, value, &held, to),
        }
        name_again(&mut r, &renamed);
    }
    for ((v, fields), names) in visuals_mut(&mut r).zip(&fields).zip(&names) {
        follow_names(v, fields, names);
    }
    // what is taken out last: until then each field is at its place
    for (i, (_, to)) in pairs.iter().enumerate() {
        if to.is_some() {
            continue;
        }
        let held = i.to_string();
        let mut broken: Vec<String> = Vec::new();
        for (v, names) in visuals(&r).zip(&names) {
            let gone = v.fields.iter().zip(names);
            let gone: Vec<String> = gone
                .filter(|(b, _)| held_by(&b.field, &held))
                .flat_map(|(_, n)| n.clone())
                .collect();
            broken.extend(computing_with(v, &gone));
        }
        if !broken.is_empty()
            && let Some(o) = done.get_mut(i)
        {
            o["calculations"] = json!(broken);
        }
        take_out(&mut r, &held);
    }
    let mut left = false;
    for b in visuals(&r).flat_map(|v| &v.fields) {
        find_refs(&query::field_json(&b.field), &mut |s| left |= s.entity == HELD);
    }
    if left {
        return Err("a field the visual both groups by and adds up is replaced by a column only".into());
    }
    Ok((Shown::of(r), done))
}

/// Writes `to` in place of the field held under the name `held`, another kind of field than it was.
fn replace_whole(r: &mut Report, value: bool, held: &str, to: &FieldRef) {
    let shape = match to {
        _ if value => Shape::Measure,
        FieldRef::Other { .. } => Shape::Column,
        _ => Shape::Aggregated,
    };
    let before = crate::refs::snapshot_query_refs(r);
    let new = query::field_json(to);
    for v in visuals_mut(r) {
        for b in &mut v.fields {
            match &mut b.field {
                FieldRef::Other { raw } => replace_held(raw, shape, held, &new),
                // (an added up column is no place for a level)
                FieldRef::Aggregation { .. } if shape == Shape::Column => {}
                f if held_by(f, held) => *f = to.clone(),
                _ => {}
            }
        }
        for x in v.visual_extra.values_mut().chain(v.extra.values_mut()) {
            replace_held(x, shape, held, &new);
        }
        name_projections(v, to, &new);
    }
    for c in r.bookmarks.iter_mut().filter_map(containers) {
        c.values_mut().for_each(|x| replace_held(x, shape, held, &new));
    }
    crate::refs::follow_query_refs(r, &before);
    // what named it through an alias has nothing to name any more
    let left = held_name(held);
    for v in visuals_mut(r) {
        strip_sort(&mut v.visual_extra, &left);
        strip_formatting(&mut v.visual_extra, &left);
    }
    strip_held_states(r, &left);
}

fn held_name(held: &str) -> FieldName {
    FieldName {
        table: Some(HELD.into()),
        name: held.into(),
        level: None,
    }
}

fn strip_held_states(r: &mut Report, f: &FieldName) {
    for state in r.bookmarks.iter_mut().filter_map(containers) {
        for x in state.values_mut() {
            strip_bookmark(x, f);
        }
    }
}

/// Whether `f` is the field held under the name `held` (see [`swap`]).
fn held_by(f: &FieldRef, held: &str) -> bool {
    match f {
        FieldRef::Column { table, column } | FieldRef::Aggregation { table, column, .. } => {
            table == HELD && column == held
        }
        FieldRef::Measure { table, measure } => table == HELD && measure == held,
        FieldRef::Other { .. } => false,
    }
}

fn rebound(r: &mut Report, measure: bool, table: &str, name: &str, to_table: &str, to_name: &str) {
    apply_change(
        r,
        &ModelChange::Rebound {
            measure,
            table: table.into(),
            name: name.into(),
            to_table: to_table.into(),
            to_name: to_name.into(),
        },
        true,
    );
}

/// Takes the field held under the name `held` out of the visuals: its places, and the sorts and
/// formatting that name it.
fn take_out(r: &mut Report, held: &str) {
    let name = held_name(held);
    strip_held_states(r, &name);
    for v in r.pages.iter_mut().flat_map(|g| &mut g.visuals) {
        v.fields.retain(|b| match &b.field {
            FieldRef::Other { raw } => {
                let mut hit = false;
                find_refs(raw, &mut |s| hit |= s.entity == HELD && s.property == held);
                !hit
            }
            f => !held_by(f, held),
        });
        strip_sort(&mut v.visual_extra, &name);
        strip_formatting(&mut v.visual_extra, &name);
        // the stored query is written again from the fields left
        let query = query::regenerate(v.visual_extra.get("query"), &v.fields);
        match query {
            Some(q) => {
                v.visual_extra.insert("query".into(), q);
            }
            None => {
                v.visual_extra.shift_remove("query");
            }
        }
    }
}

/// What a caller chose for the fields of `visuals`: `fields`, and `bring` (`true`: each measure the model
/// lacks and `definitions` holds; or a list of them), with `bring_to` the table they go to. The
/// measures are made in the session's model. Returns the replacements and the measures made.
pub(crate) fn choose(
    s: &mut Session,
    visuals: &[Visual],
    definitions: &Definitions,
    p: &Value,
) -> Result<(Vec<Pair>, Vec<Value>), String> {
    let (fields, bring) = (given(p, "fields"), given(p, "bring"));
    if fields.is_none() && bring.is_none() {
        return Ok((Vec::new(), Vec::new()));
    }
    let m = s
        .model
        .as_ref()
        .ok_or("no model is open: there are no fields to choose")?;
    let have = used(visuals);
    let names: Vec<String> = match bring {
        None | Some(Value::Bool(false)) => Vec::new(),
        Some(Value::Bool(true)) => have
            .iter()
            .filter(|u| u.measure && !known(m, u) && definitions.defines(&u.name))
            .map(|u| u.name.clone())
            .collect(),
        Some(Value::Array(list)) if list.len() <= MAX_PAIRS => list
            .iter()
            .map(|x| match x.as_str().map(parse_field) {
                Some(Ok(ParsedField::Measure(n))) => Ok(n),
                _ => Err(format!("`bring` lists measures ([Total sales]), not {x}")),
            })
            .collect::<Result<_, _>>()?,
        Some(_) => return Err("`bring` is true, or a list of measures ([Total sales])".into()),
    };
    let also = if names.is_empty() {
        Vec::new()
    } else {
        definitions.columns()
    };
    let mut pairs = match fields {
        Some(f) => pairs(m, visuals, &also, f)?,
        None => Vec::new(),
    };
    if names.is_empty() {
        return Ok((pairs, Vec::new()));
    }
    if let Some((u, _)) = pairs
        .iter()
        .find(|(u, _)| u.measure && names.iter().any(|n| n.eq_ignore_ascii_case(&u.name)))
    {
        return Err(format!("{} is both in `bring` and in `fields`", u.text()));
    }
    let brought = measure_clip::bring(s, definitions, &names, &pairs, opt_str(p, "bring_to")?)?;
    // the visuals name the table a measure is in
    for u in have.into_iter().filter(|u| u.measure) {
        let Some((t, x)) = s.model.as_ref().and_then(|m| m.measure(&u.name)) else {
            continue;
        };
        if names.iter().any(|n| n.eq_ignore_ascii_case(&u.name)) && !t.name.eq_ignore_ascii_case(&u.table) {
            let (table, measure) = (t.name.clone(), x.name.clone());
            pairs.push((u, Some(FieldRef::Measure { table, measure })));
        }
    }
    Ok((pairs, brought))
}

/// A parameter that is given and not null.
fn given<'p>(p: &'p Value, k: &str) -> Option<&'p Value> {
    p.get(k).filter(|v| !v.is_null())
}

/// `visual.replace_fields {page, visual | visuals, fields: [{from, to}], bring?, bring_to?,
/// definitions?, with_paste?}`.
pub(crate) fn visual_replace_fields(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "page",
            "visual",
            "visuals",
            "fields",
            "bring",
            "bring_to",
            "definitions",
            "with_paste",
        ],
    )?;
    let key = str_param(p, "page")?;
    let names = crate::canvas_edit::listed_names(p, MAX_VISUALS)?;
    let filled = |k: &str| match given(p, k) {
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Bool(b)) => *b,
        x => x.is_some(),
    };
    if !filled("fields") && !filled("bring") {
        return Err("`fields` must list at least one {from, to}".into());
    }
    let definitions = Definitions::parse(p.get("definitions"))?;
    let with_paste = opt_bool(p, "with_paste")?.unwrap_or(false);
    let (model, r) = parts(s)?;
    model.ok_or("no model is open: there are no fields to choose")?;
    let pi = page_index(r, key)?;
    let page = r.pages.get(pi).ok_or("internal: page index out of range")?;
    let mut at = Vec::with_capacity(names.len());
    for n in &names {
        let i = visual_index(page, n)?;
        if !at.contains(&i) {
            at.push(i);
        }
    }
    let picked: Vec<Visual> = at.iter().filter_map(|&i| page.visuals.get(i).cloned()).collect();
    let page_name = page.name.clone();
    let docs = crate::visual_extras::clip_mobile_docs(r, &page_name, picked.iter().map(|v| v.name.as_str()));
    let phone: Vec<Option<Value>> = picked.iter().map(|v| docs.get(&v.name).cloned()).collect();
    let states = states_of(r, &page_name, &picked);
    let before = given(p, "bring").map(|_| (s.model.clone(), s.dirty));
    let (pairs, brought) = choose(s, &picked, &definitions, p)?;
    let shown = Shown {
        visuals: picked,
        phone,
        states: states.iter().map(|(_, c)| c.clone()).collect(),
    };
    let (new, done) = match swap(shown, &pairs) {
        Ok(x) => x,
        Err(e) => {
            if let Some(b) = before {
                (s.model, s.dirty) = b;
            }
            return Err(e);
        }
    };
    let (model, r) = parts(s)?;
    let m = model.ok_or("no model is open: there are no fields to choose")?;
    let left = missing(m, &new.visuals, None, &definitions);
    let changed: Vec<String> = new.visuals.iter().map(|v| v.name.clone()).collect();
    for (v, d) in new.visuals.iter().zip(new.phone) {
        let path = format!("definition/pages/{page_name}/visuals/{}/mobile.json", v.name);
        if let Some(d) = d
            && let Some(res) = r
                .resources
                .iter_mut()
                .find(|x| x.path.replace('\\', "/").eq_ignore_ascii_case(&path))
            && serde_json::from_slice::<Value>(&res.bytes).ok().as_ref() != Some(&d)
        {
            res.bytes = serde_json::to_vec_pretty(&d).map_err(|e| e.to_string())?;
        }
    }
    let mut bookmarks = 0usize;
    for ((i, old), state) in states.into_iter().zip(new.states) {
        if old == state {
            continue;
        }
        bookmarks = bookmarks.saturating_add(1);
        if let Some(held) = r
            .bookmarks
            .get_mut(i)
            .and_then(|b| Arc::make_mut(&mut b.document).pointer_mut(SECTIONS))
            .and_then(|x| {
                x.get_mut(&page_name)?
                    .get_mut("visualContainers")?
                    .as_object_mut()
            })
        {
            for (name, c) in state {
                held.insert(name, c);
            }
        }
    }
    if let Some(page) = r.pages.get_mut(pi) {
        for (i, v) in at.into_iter().zip(new.visuals) {
            if let Some(slot) = page.visuals.get_mut(i) {
                *slot = v;
            }
        }
    }
    s.report_dirty = true;
    if with_paste {
        crate::history::join_paste(s);
    }
    let mut out = json!({"page": page_name, "visuals": changed, "replaced": done, "missing": left});
    if bookmarks > 0 {
        out["bookmarks"] = json!(bookmarks);
    }
    if !brought.is_empty() {
        out["brought"] = Value::Array(brought);
    }
    Ok(out)
}

const SECTIONS: &str = "/explorationState/sections";

/// The state each bookmark of the report keeps of `picked` on the page: the bookmark's place, and its
/// containers.
fn states_of(r: &Report, page: &str, picked: &[Visual]) -> Vec<(usize, Map<String, Value>)> {
    let of = |b: &NamedDocument| -> Option<Map<String, Value>> {
        let all = b
            .document
            .pointer(SECTIONS)?
            .get(page)?
            .get("visualContainers")?
            .as_object()?;
        let ours: Map<String, Value> = picked
            .iter()
            .filter_map(|v| Some((v.name.clone(), all.get(&v.name)?.clone())))
            .collect();
        (!ours.is_empty()).then_some(ours)
    };
    r.bookmarks
        .iter()
        .enumerate()
        .filter_map(|(i, b)| Some((i, of(b)?)))
        .collect()
}
