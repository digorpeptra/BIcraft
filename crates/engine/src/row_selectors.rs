//! Settings given to one value of a column, in a visual whose points carry several columns (a Sankey's source and
//! destination): Power BI gives a custom visual one identity per row of its categories and applies no entry whose
//! selector names one column alone (seen in Desktop 2.161.851.0, docs/formats/chart-pack.md), so the entry takes the
//! whole row, the first one where the column has the value.
//!
//! Role: convert visual form

use bicraft_report::{FieldRef, Visual};
use bicraft_vertipaq::system::TextStorage;
use serde_json::{Map, Value, json};

use crate::Session;
use crate::refs::field_text;
use crate::visual_props::{Lit, to_lit, value_kind};
use crate::visual_series::{Ctx, SeriesTarget, decode_selector, same_json, same_selector};

/// Most columns of a row's selector: every well of BIcraft's visuals has fewer.
pub(crate) const MAX_CELLS: usize = 16;
/// Most entries of one object that are brought to rows.
const MAX_ENTRIES: usize = 2000;

/// The category columns of a BIcraft visual in the order Power BI lists them, with the place of each among its
/// role's fields; none for another visual, or when one of them is no column of the model.
fn categories(v: &Visual) -> Option<Vec<(String, usize, FieldRef)>> {
    let own = crate::builtin_visuals::find(v.visual_type.as_deref()?)?;
    let caps = own.capabilities();
    let cats = caps.pointer("/dataViewMappings/0/categorical/categories")?;
    let role = |x: &Value| {
        x.pointer("/bind/to")
            .or_else(|| x.pointer("/for/in"))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let roles: Vec<String> = match cats.get("select").and_then(Value::as_array) {
        Some(l) => l.iter().filter_map(role).collect(),
        None => role(cats).into_iter().collect(),
    };
    let mut out = Vec::new();
    for r in roles {
        for (i, f) in v.fields.iter().filter(|f| f.role == r).enumerate() {
            if !matches!(f.field, FieldRef::Column { .. }) {
                return None;
            }
            out.push((r.clone(), i, f.field.clone()));
        }
    }
    (out.len() <= MAX_CELLS).then_some(out)
}

/// Whether the row `cells` gives `field` the value `lit`.
fn has(cells: &[(FieldRef, Lit)], field: &FieldRef, lit: &Lit, keys: &TextStorage) -> bool {
    cells
        .iter()
        .any(|(f, l)| crate::refs::same_field(f, field) && l.same_value(lit, keys))
}

/// The selectors of the entries of `v` that name a whole row where `target` has its value: what a setting given to
/// that value alone was written with.
pub(crate) fn rows_of(v: &Visual, target: &SeriesTarget, ctx: &Ctx<'_>) -> Vec<Value> {
    let SeriesTarget::Value { field, lit } = target else {
        return Vec::new();
    };
    let objects = v.visual_extra.get("objects").and_then(Value::as_object);
    objects
        .into_iter()
        .flat_map(Map::values)
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(|e| e.get("selector"))
        .filter(|s| {
            matches!(decode_selector(s, ctx), Some(SeriesTarget::Row(cells))
                if has(&cells, field, lit, &TextStorage::default()))
        })
        .cloned()
        .collect()
}

/// The entries of `v` that name one value, as `(object, index, target)`.
fn single(v: &Visual, ctx: &Ctx<'_>) -> Vec<(String, usize, SeriesTarget)> {
    let mut out = Vec::new();
    let objects = v.visual_extra.get("objects").and_then(Value::as_object);
    for (object, list) in objects.into_iter().flatten() {
        for (i, e) in list
            .as_array()
            .into_iter()
            .flatten()
            .take(MAX_ENTRIES)
            .enumerate()
        {
            if let Some(t @ SeriesTarget::Value { .. }) =
                e.get("selector").and_then(|s| decode_selector(s, ctx))
            {
                out.push((object.clone(), i, t));
            }
        }
    }
    out
}

/// Gives the entries of visual `name` of page `page` that name one value the selector of a whole row, when the visual
/// is one of BIcraft's and has several category columns. Returns a warning for each value no row has: its entry
/// stays as it is, which BIcraft draws and Power BI does not.
pub(crate) fn complete(s: &mut Session, page: &str, name: &str) -> Vec<String> {
    let Some(v) = s
        .report
        .as_ref()
        .and_then(|r| r.pages.iter().find(|p| p.name == page))
        .and_then(|p| p.visuals.iter().find(|v| v.name == name))
    else {
        return Vec::new();
    };
    if v.visual_type
        .as_deref()
        .and_then(crate::builtin_visuals::find)
        .is_none()
    {
        return Vec::new();
    }
    let ctx = Ctx::new(v, s.model.as_ref());
    let singles = single(v, &ctx);
    if singles.is_empty() {
        return Vec::new();
    }
    let Some(cats) = categories(v).filter(|c| c.len() > 1) else {
        return Vec::new();
    };
    let keys = crate::datasrc::member_keys(s.model.as_ref());
    let data = crate::preview::visual_data(s, page, v);
    let rows = rows(&data, &cats, s.model.as_ref());
    let mut objects = match v.visual_extra.get("objects") {
        Some(Value::Object(o)) => o.clone(),
        _ => return Vec::new(),
    };
    let mut warnings = Vec::new();
    let mut moved: Vec<(String, usize)> = Vec::new();
    for (object, at, target) in singles {
        let SeriesTarget::Value { field, lit } = &target else {
            continue;
        };
        let Some(list) = objects.get_mut(&object).and_then(Value::as_array_mut) else {
            continue;
        };
        let props = match list.get(at).and_then(|e| e.get("properties")) {
            Some(Value::Object(p)) => p.clone(),
            _ => continue,
        };
        let first = rows.iter().find(|r| has(r, field, lit, &keys));
        let mut left = Map::new();
        for (prop, value) in props {
            // a Sankey's property colours the node of one place: the row's own there, and no other
            if !crate::chart_pack::colors_node_of(v, &prop, field) {
                left.insert(prop, value);
                continue;
            }
            // the row that has the setting for this value already, else the first one of the data
            let held = list.iter().position(|e| {
                e.get("properties").and_then(|p| p.get(&prop)).is_some()
                    && matches!(e.get("selector").and_then(|s| decode_selector(s, &ctx)),
                        Some(SeriesTarget::Row(cells)) if has(&cells, field, lit, &keys))
            });
            let to = held.or_else(|| {
                let sel = SeriesTarget::Row(first?.clone()).selector().ok()?;
                let found = list.iter().position(|e| {
                    e.get("selector")
                        .is_some_and(|s| same_json(s, &sel) || same_selector(s, &sel, &keys))
                });
                Some(found.unwrap_or_else(|| {
                    list.push(json!({"properties": {}, "selector": sel}));
                    list.len().saturating_sub(1)
                }))
            });
            match to
                .and_then(|i| list.get_mut(i))
                .and_then(|e| e.get_mut("properties"))
                .and_then(Value::as_object_mut)
            {
                Some(p) => {
                    p.insert(prop, value);
                }
                None => {
                    left.insert(prop, value);
                }
            }
        }
        if left.is_empty() {
            moved.push((object, at));
        } else {
            warnings.push(format!(
                "no row of the visual takes this setting from {}: Power BI gives a setting to a whole row of this visual, and will not \
                 apply it; name the row, one value per column ({})",
                target.label(),
                cats.iter()
                    .map(|(_, _, f)| format!("\"{}=…\"", field_text(f)))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    moved.sort();
    for (object, at) in moved.iter().rev() {
        if let Some(list) = objects.get_mut(object).and_then(Value::as_array_mut)
            && *at < list.len()
        {
            list.remove(*at);
        }
    }
    if !moved.is_empty()
        && let Some(v) = s
            .report
            .as_mut()
            .and_then(|r| r.pages.iter_mut().find(|p| p.name == page))
            .and_then(|p| p.visuals.iter_mut().find(|v| v.name == name))
    {
        v.visual_extra.insert("objects".into(), Value::Object(objects));
        s.report_dirty = true;
    }
    warnings
}

/// [`complete`] on every visual of the report.
pub(crate) fn complete_all(s: &mut Session) -> Vec<String> {
    let names: Vec<(String, String)> = s
        .report
        .iter()
        .flat_map(|r| &r.pages)
        .flat_map(|p| p.visuals.iter().map(|v| (p.name.clone(), v.name.clone())))
        .collect();
    names.iter().flat_map(|(p, v)| complete(s, p, v)).collect()
}

/// The rows of `data` (a visual's `data`), each with the value of every category column.
fn rows(
    data: &Value,
    cats: &[(String, usize, FieldRef)],
    model: Option<&bicraft_model::SemanticModel>,
) -> Vec<Vec<(FieldRef, Lit)>> {
    let columns = data.get("columns").and_then(Value::as_array);
    let place = |role: &str, i: usize| {
        columns?
            .iter()
            .enumerate()
            .filter(|(_, c)| c.get("role").and_then(Value::as_str) == Some(role))
            .nth(i)
            .map(|(at, _)| at)
    };
    let Some(places) = cats
        .iter()
        .map(|(role, i, f)| Some((place(role, *i)?, f, value_kind(model, f))))
        .collect::<Option<Vec<_>>>()
    else {
        return Vec::new();
    };
    data.get("rows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| {
            places
                .iter()
                .map(|(at, f, kind)| Some(((*f).clone(), to_lit(r.get(*at)?, *kind, "a value").ok()?)))
                .collect()
        })
        .collect()
}
