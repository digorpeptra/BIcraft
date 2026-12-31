//! Showing other fields in visuals whose look is kept (docs/dev/templates.md "Take a visual"):
//! `visual.replace_fields {page, visual | visuals, fields: [{from, to}]}`, and the same `fields`
//! at `visual.paste`, so that a chart copied from another report shows this model's fields.
//!
//! A replaced field keeps its place in its role, and the formatting, sorts and analytics lines
//! that name it follow, as `report.rebind` makes them follow for a whole report. What a field
//! carries that belongs to its own values does not follow: the filters on it (they list values
//! of the old field) and the name given to it in the visual. `to: null` takes the field out.
//!
//! The replacement goes through names no model has (one for each pair), so that two fields can be
//! exchanged.
//!
//! Role: edit field visual

use bicraft_model::{DataType, SemanticModel};
use bicraft_report::{FieldRef, Page, Report, Resource, Visual, query};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, str_param};
use crate::refs::{ModelChange, ParsedField, SiteKind, apply_change, field_text, find_refs, parse_field};
use crate::report::{page_index, parts, visual_index};
use crate::report_fix::{FieldName, strip_filters, strip_formatting, strip_sort};

/// Most pairs one call takes.
const MAX_PAIRS: usize = 200;
/// Most visuals one call changes.
const MAX_VISUALS: usize = 500;
/// Deepest JSON nesting followed.
const MAX_DEPTH: usize = 128;

/// A field the visuals show or refer to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Used {
    pub measure: bool,
    pub table: String,
    pub name: String,
    /// The roles it is in (none: a filter, a sort or the formatting names it).
    pub roles: Vec<String>,
    /// It is in a role as a column that groups, not only aggregated.
    pub groups: bool,
}

impl Used {
    /// As commands write it: `Sales[Region]`, `[Total sales]`.
    pub(crate) fn text(&self) -> String {
        if self.measure {
            crate::edit::dax_measure(&self.name)
        } else {
            crate::edit::dax_column(&self.table, &self.name)
        }
    }
}

/// The columns and measures of `visuals`, in the order of their roles, then those that only their
/// sorts, filters and formatting name.
pub(crate) fn used(visuals: &[Visual]) -> Vec<Used> {
    let mut out: Vec<Used> = Vec::new();
    let mut add = |measure: bool, table: &str, name: &str, role: Option<&str>, groups: bool| {
        let at = out.iter().position(|u| {
            u.measure == measure && u.table.eq_ignore_ascii_case(table) && u.name.eq_ignore_ascii_case(name)
        });
        let u = match at.and_then(|i| out.get_mut(i)) {
            Some(u) => u,
            None => {
                out.push(Used {
                    measure,
                    table: table.to_string(),
                    name: name.to_string(),
                    roles: Vec::new(),
                    groups: false,
                });
                let Some(u) = out.last_mut() else { return };
                u
            }
        };
        u.groups |= groups;
        if let Some(r) = role
            && !u.roles.iter().any(|x| x == r)
        {
            u.roles.push(r.to_string());
        }
    };
    for b in visuals.iter().flat_map(|v| &v.fields) {
        let role = Some(b.role.as_str());
        match &b.field {
            FieldRef::Column { table, column } => add(false, table, column, role, true),
            FieldRef::Aggregation { table, column, .. } => add(false, table, column, role, false),
            FieldRef::Measure { table, measure } => add(true, table, measure, role, false),
            FieldRef::Other { raw } => find_refs(raw, &mut |s| {
                if s.kind != SiteKind::Table && !s.extension {
                    add(s.kind == SiteKind::Measure, s.entity, s.property, role, false);
                }
            }),
        }
    }
    for v in visuals {
        let docs = v.visual_extra.values().chain(v.filter_config.as_ref());
        for d in docs {
            find_refs(d, &mut |s| {
                if s.kind != SiteKind::Table && !s.extension {
                    add(s.kind == SiteKind::Measure, s.entity, s.property, None, false);
                }
            });
        }
    }
    out
}

/// The type of column `table[name]` as commands write types (`date`, `text`, `number`…).
fn type_of(m: &SemanticModel, u: &Used) -> Option<&'static str> {
    let c = m.table(&u.table)?.column(&u.name)?;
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
                    "kind": if u.measure { "measure" } else { "column" },
                    "roles": u.roles,
                });
                if let Some(t) = m.filter(|_| !u.measure).and_then(|m| type_of(m, u)) {
                    o["type"] = json!(t);
                }
                o
            })
            .collect(),
    )
}

/// Whether the model has the field.
fn known(m: &SemanticModel, u: &Used) -> bool {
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
/// `[{field, kind, type?, roles, suggestion}]`. The types come from the clip's own list.
pub(crate) fn missing(m: &SemanticModel, visuals: &[Visual], described: Option<&Value>) -> Vec<Value> {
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
            json!({
                "field": text,
                "kind": if u.measure { "measure" } else { "column" },
                "type": typed(&text),
                "roles": u.roles,
                "suggestion": namesake(m, u),
            })
        })
        .collect()
}

/// One replacement, checked.
struct Pair {
    from: Used,
    /// `None`: the field is taken out.
    to: Option<FieldRef>,
}

/// `fields`: `[{from, to}]`, each `from` a field the visuals show and `to` one of the model's, or
/// null.
fn pairs(m: &SemanticModel, visuals: &[Visual], fields: &Value) -> Result<Vec<Pair>, String> {
    let list = fields.as_array().ok_or(
        "`fields` must be a list of {from, to}: a field the visual shows, and the one to show instead",
    )?;
    if list.len() > MAX_PAIRS {
        return Err(format!("`fields` lists more than {MAX_PAIRS} fields"));
    }
    let have = used(visuals);
    let mut out: Vec<Pair> = Vec::with_capacity(list.len());
    for (i, item) in list.iter().enumerate() {
        let at = |e: String| format!("fields[{i}]: {e}");
        if !item.is_object() {
            return Err(at("must be {from, to}".into()));
        }
        allow(item, &["from", "to"]).map_err(at)?;
        let text = str_param(item, "from").map_err(at)?;
        let (table, name) = match parse_field(text).map_err(at)? {
            ParsedField::Measure(name) => (None, name),
            ParsedField::Qualified { table, name } => (Some(table), name),
            ParsedField::Aggregation { table, column, .. } => (Some(table), column),
        };
        let from = have
            .iter()
            .find(|u| {
                u.name.eq_ignore_ascii_case(&name)
                    && match &table {
                        Some(t) => u.table.eq_ignore_ascii_case(t),
                        None => u.measure,
                    }
            })
            .ok_or_else(|| {
                let shown: Vec<String> = have.iter().map(Used::text).collect();
                at(format!(
                    "the visuals do not show {text} (they show: {})",
                    shown.join(", ")
                ))
            })?
            .clone();
        if out
            .iter()
            .any(|p| p.from.measure == from.measure && p.from.text() == from.text())
        {
            return Err(at(format!("{text} is listed twice")));
        }
        let to = match item.get("to") {
            None => {
                return Err(at(
                    "missing parameter `to` (a field, or null to take it out)".into()
                ));
            }
            Some(Value::Null) => None,
            Some(Value::String(to)) => {
                let to = crate::refs::resolve_field(Some(m), to).map_err(at)?.field;
                Some(fitting(m, &from, to).map_err(at)?)
            }
            Some(_) => return Err(at("`to` must be a field, or null to take it out".into())),
        };
        out.push(Pair { from, to });
    }
    Ok(out)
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
        FieldRef::Column { table, column } if from.measure => {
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

/// Replaces in `v` each reference to the value `table[name]` (a measure, or a column with the
/// aggregation around it) by `new`, where it names its table itself (not through an alias).
fn replace_value(v: &mut Value, measure: bool, table: &str, name: &str, new: &Value, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    let names = |x: Option<&Value>| {
        x.is_some_and(|x| {
            let text = |at: &str| x.pointer(at).and_then(Value::as_str);
            text("/Property").is_some_and(|p| p.eq_ignore_ascii_case(name))
                && text("/Expression/SourceRef/Entity").is_some_and(|e| e.eq_ignore_ascii_case(table))
        })
    };
    let hit = if measure {
        names(v.get("Measure"))
    } else {
        names(v.pointer("/Aggregation/Expression/Column"))
    };
    if hit {
        *v = new.clone();
        return;
    }
    match v {
        Value::Array(a) => a
            .iter_mut()
            .for_each(|x| replace_value(x, measure, table, name, new, depth.saturating_add(1))),
        Value::Object(o) => o
            .values_mut()
            .for_each(|x| replace_value(x, measure, table, name, new, depth.saturating_add(1))),
        _ => {}
    }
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

/// Visuals with the fields of `fields` (`[{from, to}]`) replaced, their phone documents, and what
/// was done: `[{from, to, filters_removed?}]`. Nothing is changed on an error.
#[allow(clippy::type_complexity)]
pub(crate) fn swap(
    m: &SemanticModel,
    visuals: Vec<Visual>,
    phone: Vec<Option<Value>>,
    fields: &Value,
) -> Result<(Vec<Visual>, Vec<Option<Value>>, Vec<Value>), String> {
    let pairs = pairs(m, &visuals, fields)?;
    // a report of these visuals alone, so that nothing else follows the change
    const PAGE: &str = "p";
    let path = |v: &str| format!("definition/pages/{PAGE}/visuals/{v}/mobile.json");
    let mut resources = Vec::new();
    for (v, d) in visuals.iter().zip(&phone) {
        if let Some(d) = d {
            resources.push(Resource {
                path: path(&v.name),
                bytes: serde_json::to_vec(d).map_err(|e| e.to_string())?,
            });
        }
    }
    let mut r = Report {
        pages: vec![Page {
            name: PAGE.into(),
            visuals,
            ..Page::default()
        }],
        resources,
        ..Report::default()
    };
    let mut done = Vec::with_capacity(pairs.len());
    // first out of the way of each other: names no model has
    for (i, p) in pairs.iter().enumerate() {
        let mut filters = 0usize;
        let name = FieldName {
            table: Some(p.from.table.clone()),
            name: p.from.name.clone(),
            level: None,
        };
        for v in r.pages.iter_mut().flat_map(|g| &mut g.visuals) {
            filters = filters.saturating_add(strip_filters(&mut v.filter_config, &name).removed);
        }
        rebound(
            &mut r,
            p.from.measure,
            &p.from.table,
            &p.from.name,
            "\u{1}",
            &i.to_string(),
        );
        let mut o = json!({"from": p.from.text(), "to": p.to.as_ref().map(field_text)});
        if filters > 0 {
            o["filters_removed"] = json!(filters);
        }
        done.push(o);
    }
    for (i, p) in pairs.iter().enumerate() {
        let held = i.to_string();
        for b in r
            .pages
            .iter_mut()
            .flat_map(|g| &mut g.visuals)
            .flat_map(|v| &mut v.fields)
        {
            if held_by(&b.field, &held) {
                b.display_name = None;
            }
        }
        match &p.to {
            None => take_out(&mut r, &held),
            Some(FieldRef::Column { table, column }) => rebound(&mut r, false, "\u{1}", &held, table, column),
            Some(FieldRef::Measure { table, measure }) if p.from.measure => {
                rebound(&mut r, true, "\u{1}", &held, table, measure);
            }
            Some(to) => {
                let before = crate::refs::snapshot_query_refs(&r);
                let new = query::field_json(to);
                for v in r.pages.iter_mut().flat_map(|g| &mut g.visuals) {
                    for b in &mut v.fields {
                        match &mut b.field {
                            FieldRef::Other { raw } => {
                                replace_value(raw, p.from.measure, "\u{1}", &held, &new, 0);
                            }
                            f if held_by(f, &held) => *f = to.clone(),
                            _ => {}
                        }
                    }
                    for x in v.visual_extra.values_mut().chain(v.extra.values_mut()) {
                        replace_value(x, p.from.measure, "\u{1}", &held, &new, 0);
                    }
                    name_projections(v, to, &new);
                }
                crate::refs::follow_query_refs(&mut r, &before);
                // what named it through an alias has nothing to name any more
                let left = FieldName {
                    table: Some("\u{1}".into()),
                    name: held,
                    level: None,
                };
                for v in r.pages.iter_mut().flat_map(|g| &mut g.visuals) {
                    strip_sort(&mut v.visual_extra, &left);
                    strip_formatting(&mut v.visual_extra, &left);
                }
            }
        }
    }
    let phone = r
        .pages
        .iter()
        .flat_map(|g| &g.visuals)
        .map(|v| {
            let res = r.resources.iter().find(|x| x.path == path(&v.name))?;
            serde_json::from_slice(&res.bytes).ok()
        })
        .collect();
    let visuals = r.pages.pop().map(|g| g.visuals).unwrap_or_default();
    Ok((visuals, phone, done))
}

/// Whether `f` is the field held under the name `held` (see [`swap`]).
fn held_by(f: &FieldRef, held: &str) -> bool {
    match f {
        FieldRef::Column { table, column } | FieldRef::Aggregation { table, column, .. } => {
            table == "\u{1}" && column == held
        }
        FieldRef::Measure { table, measure } => table == "\u{1}" && measure == held,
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
    let name = FieldName {
        table: Some("\u{1}".into()),
        name: held.into(),
        level: None,
    };
    for v in r.pages.iter_mut().flat_map(|g| &mut g.visuals) {
        v.fields.retain(|b| match &b.field {
            FieldRef::Other { raw } => {
                let mut hit = false;
                find_refs(raw, &mut |s| hit |= s.entity == "\u{1}" && s.property == held);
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

/// `visual.replace_fields {page, visual | visuals, fields: [{from, to}]}`.
pub(crate) fn visual_replace_fields(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["page", "visual", "visuals", "fields"])?;
    let key = str_param(p, "page")?;
    let names = crate::canvas_edit::listed_names(p, MAX_VISUALS)?;
    let fields = p
        .get("fields")
        .filter(|f| f.as_array().is_some_and(|a| !a.is_empty()))
        .ok_or("`fields` must list at least one {from, to}")?;
    let (model, r) = parts(s)?;
    let m = model.ok_or("no model is open: there are no fields to choose")?;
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
    let phone = picked.iter().map(|v| docs.get(&v.name).cloned()).collect();
    let (new, phone, done) = swap(m, picked, phone, fields)?;
    let left = missing(m, &new, None);
    let changed: Vec<String> = new.iter().map(|v| v.name.clone()).collect();
    for (v, d) in new.iter().zip(phone) {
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
    if let Some(page) = r.pages.get_mut(pi) {
        for (i, v) in at.into_iter().zip(new) {
            if let Some(slot) = page.visuals.get_mut(i) {
                *slot = v;
            }
        }
    }
    s.report_dirty = true;
    Ok(json!({"page": page_name, "visuals": changed, "replaced": done, "missing": left}))
}
