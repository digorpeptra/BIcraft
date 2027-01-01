//! What a reader's view keeps between two visits (docs/dev/interface.md, "What a reader's view keeps between visits"):
//! the page, the slicers and the filter cards the reader changed, as JSON a server stores for that
//! reader and gives back to a later view of the same report.
//!
//! Role: write session report filter slicer
//!
//! Only differences from the report's own state are written ([`Session::kept_state`]), and each
//! is checked against the report as it is now when it comes back ([`Session::restore_kept`]), on
//! its own: a page, a slicer or a card that is gone, a slicer that shows another field, a field
//! the model no longer has or whose type changed, a card the author has since locked or hidden
//! is dropped, the rest applies. So a kept state never lifts a filter the author put out of the
//! readers' reach. A relative date slicer keeps its words ("last 7 days"), not its dates.
//! A report whose author does not let readers save their filters (`report.settings
//! {persistent_filters: false}`) keeps nothing, and gives nothing back.
//! Selections, drills, sorts, bookmarks' visibility, focus and View as end with the visit.

use bicraft_model::SemanticModel;
use bicraft_report::{FieldRef, Page, Report, Visual};
use serde_json::{Value, json};

use super::bookmark::Scope;
use super::{
    Interactions, MAX_VALUES, RANGE_PROPS, RELATIVE_PROPS, SlicerState, data_type, literal_text,
    selection_options, slicer_action, stored_state,
};
use crate::Session;
use crate::filter_edit;
use crate::preview::filters;

/// Most slicers and filter cards kept for a report.
const MAX_KEPT: usize = 1_000;
/// Longest kept state, as JSON: a longer one is not kept.
const MAX_KEPT_BYTES: usize = 256 * 1024;

impl Session {
    /// Whether the open report lets a reader find their page, slicers and filters again on their next visit.
    pub fn keeps_reader_state(&self) -> bool {
        self.report
            .as_ref()
            .is_some_and(crate::report_settings::keeps_reader_state)
    }

    /// What of `view` differs from the report's own page, slicers and filters, to give back to
    /// [`Session::restore_kept`] on the reader's next visit; `None` when nothing does, or when it
    /// is too long to keep.
    pub fn kept_state(&self, view: &Interactions) -> Option<Value> {
        let r = self
            .report
            .as_ref()
            .filter(|r| crate::report_settings::keeps_reader_state(r))?;
        let model = self.model.as_ref();
        let page = view
            .page
            .as_deref()
            .filter(|p| r.active_page.as_deref() != Some(*p) && kept_page(r, p));
        let mut slicers: Vec<(&(String, String), Value)> = view
            .applied
            .iter()
            .filter_map(|(key, st)| {
                let v = visual(r, &key.0, &key.1)?;
                Some((key, slicer_json(&key.0, v, st, model)?))
            })
            .collect();
        slicers.sort_by_key(|(k, _)| *k);
        let mut scopes: Vec<&Scope> = view.filters.keys().collect();
        scopes.sort();
        let mut cards = Vec::new();
        for scope in scopes {
            let Some((stored, known)) = scope_filters(r, scope) else {
                continue;
            };
            let Some(cfg) = view.filters.get(scope) else {
                continue;
            };
            for (field, card) in filter_edit::reader_changes(stored, cfg, &known) {
                let mut j = scope.json();
                j["card"] = card;
                j["type"] = json!(field_type(model, &field));
                cards.push(j);
            }
        }
        if page.is_none() && slicers.is_empty() && cards.is_empty() {
            return None;
        }
        let kept = json!({
            "version": 1,
            "page": page,
            "slicers": slicers.into_iter().take(MAX_KEPT).map(|(_, j)| j).collect::<Vec<_>>(),
            "filters": cards.into_iter().take(MAX_KEPT).collect::<Vec<_>>(),
        });
        (kept.to_string().len() <= MAX_KEPT_BYTES).then_some(kept)
    }

    /// Puts what [`Session::kept_state`] wrote back into `view`, each part only where the report
    /// still has its place for it (see the module). True when something was put back.
    pub fn restore_kept(&self, view: &mut Interactions, kept: &Value) -> bool {
        let Some(r) = self.report.as_ref() else {
            return false;
        };
        if !crate::report_settings::keeps_reader_state(r)
            || kept.get("version").and_then(Value::as_u64) != Some(1)
        {
            return false;
        }
        let model = self.model.as_ref();
        let list = |k: &str| {
            let items = kept.get(k).and_then(Value::as_array);
            items.into_iter().flatten().take(MAX_KEPT)
        };
        let mut changed = false;
        if let Some(p) = kept.get("page").and_then(Value::as_str)
            && r.active_page.as_deref() != Some(p)
            && kept_page(r, p)
        {
            view.page = Some(p.to_string());
            changed = true;
        }
        let today = filters::clock(self).floor();
        for j in list("slicers") {
            if let Some((key, st)) = slicer_from(r, j, model, today) {
                view.applied.insert(key, st);
                changed = true;
            }
        }
        let types = crate::report_settings::allow_change_filter_types(r);
        for j in list("filters") {
            let Some(scope) = scope_from(j) else { continue };
            let Some((stored, known)) = scope_filters(r, &scope) else {
                continue;
            };
            let Some(card) = j.get("card").filter(|c| resolves(model, c)) else {
                continue;
            };
            let same_type = |f: &FieldRef| {
                let was = j.get("type").and_then(Value::as_str);
                was == field_type(model, f).as_deref()
            };
            let mut cfg = view
                .filters
                .get(&scope)
                .cloned()
                .unwrap_or_else(|| stored.clone());
            if filter_edit::put_reader_card(&mut cfg, stored, &known, card, types, same_type) {
                view.filters.insert(scope, cfg);
                changed = true;
            }
        }
        if changed {
            view.seq = view.seq.saturating_add(1);
        }
        changed
    }
}

fn text<'a>(j: &'a Value, k: &str) -> Option<&'a str> {
    j.get(k).and_then(Value::as_str)
}

fn visual<'a>(r: &'a Report, page: &str, name: &str) -> Option<&'a Visual> {
    let p = r.pages.iter().find(|p| p.name == page)?;
    p.visuals.iter().find(|v| v.name == name)
}

/// A page a reader comes back to: not one hidden from the tabs, nor a drillthrough or tooltip
/// page, which show nothing without the point they were opened from.
fn kept_page(r: &Report, name: &str) -> bool {
    let shown = |p: &Page| p.visibility.is_none() && super::drill::page_kind(p).is_none();
    r.pages.iter().any(|p| p.name == name && shown(p))
}

/// The data type of the column a field reads, as its literals are written.
fn field_type(model: Option<&SemanticModel>, f: &FieldRef) -> Option<String> {
    match f {
        FieldRef::Column { table, column } | FieldRef::Aggregation { table, column, .. } => {
            Some(format!("{:?}", data_type(model, table, column)))
        }
        _ => None,
    }
}

/// Whether every model object `v` names is in the model.
fn resolves(model: Option<&SemanticModel>, v: &Value) -> bool {
    let Some(m) = model else { return false };
    let mut ok = true;
    crate::refs::find_refs(v, &mut |s| {
        ok &= s.extension || crate::refs::check_site(m, s.kind, s.entity, s.property).is_none();
    });
    ok
}

/// The report's own `filterConfig` at `scope`, and the fields a visual binds (each counts as a
/// card, as the Filters pane lists it).
fn scope_filters<'a>(r: &'a Report, scope: &Scope) -> Option<(&'a Option<Value>, Vec<FieldRef>)> {
    match scope {
        Scope::Report => Some((&r.filter_config, Vec::new())),
        Scope::Page(p) => {
            let p = r.pages.iter().find(|x| &x.name == p)?;
            Some((&p.filter_config, Vec::new()))
        }
        Scope::Visual(p, v) => {
            let v = visual(r, p, v)?;
            Some((&v.filter_config, crate::visual_props::known_fields(v)))
        }
    }
}

/// [`Scope::json`] read back.
fn scope_from(j: &Value) -> Option<Scope> {
    let own = |k: &str| text(j, k).map(str::to_string);
    match text(j, "scope")? {
        "report" => Some(Scope::Report),
        "page" => Some(Scope::Page(own("page")?)),
        "visual" => Some(Scope::Visual(own("page")?, own("visual")?)),
        _ => None,
    }
}

/// The `relativeRange`, `relativeDuration` and `relativePeriod` of a slicer's state.
fn relative_of(st: &SlicerState) -> Option<Value> {
    let prop = |name: &str| {
        let v = st.data.iter().find(|(k, _)| k == name)?.1.as_ref();
        literal_text(v)
    };
    let duration = prop("relativeDuration")?;
    let duration: f64 = duration.trim_end_matches(['L', 'D']).parse().ok()?;
    Some(json!({"range": prop("relativeRange")?, "duration": duration, "period": prop("relativePeriod")?}))
}

/// A slicer's applied state as it is kept: `None` when it is the one the report stores.
fn slicer_json(page: &str, v: &Visual, st: &SlicerState, model: Option<&SemanticModel>) -> Option<Value> {
    let (table, column) = super::first_field(v, &super::levels::of(v, model))?;
    let stored = stored_state(v);
    let same = stored.filter == st.filter && stored.values == st.values && stored.inverted == st.inverted;
    if same && st.data.iter().all(|(_, x)| x.is_none()) {
        return None;
    }
    let mut j = json!({"page": page, "visual": v.name, "table": table, "column": column,
                       "type": format!("{:?}", data_type(model, &table, &column))});
    if let Some(rel) = relative_of(st) {
        j["relative"] = rel;
    } else if !st.values.is_empty() {
        j["values"] = json!(st.values);
        j["inverted"] = json!(st.inverted);
    } else {
        j["filter"] = json!(st.filter);
        j["data"] = json!(st.data);
    }
    Some(j)
}

/// A kept slicer, when the report still has that slicer on that field.
fn slicer_from(
    r: &Report,
    j: &Value,
    model: Option<&SemanticModel>,
    today: f64,
) -> Option<((String, String), SlicerState)> {
    let (page, name) = (text(j, "page")?, text(j, "visual")?);
    let v = visual(r, page, name).filter(|v| filters::is_slicer(v))?;
    let levels = super::levels::of(v, model);
    let field = super::first_field(v, &levels)?;
    let (table, column) = &field;
    let there = model?.table(table)?.column(column).is_some();
    let ty = format!("{:?}", data_type(model, table, column));
    if !there
        || text(j, "table") != Some(table.as_str())
        || text(j, "column") != Some(column.as_str())
        || text(j, "type") != Some(ty.as_str())
    {
        return None;
    }
    let act = |action: &str, p: &Value| {
        slicer_action(
            action,
            p,
            v,
            (&field, &levels),
            SlicerState::default(),
            model,
            today,
        )
        .ok()
    };
    let st = if let Some(rel) = j.get("relative") {
        act("slicer_relative", rel)?
    } else if let Some(values) = j.get("values").and_then(Value::as_array) {
        let (single, _) = selection_options(v);
        if values.len() > MAX_VALUES || (single && values.len() != 1) {
            return None;
        }
        act("slicer_set", j)?
    } else {
        let filter = j.get("filter").filter(|f| !f.is_null()).cloned();
        if filter.as_ref().is_some_and(|f| !resolves(model, f)) {
            return None;
        }
        let data: Vec<(String, Option<Value>)> = serde_json::from_value(j.get("data")?.clone()).ok()?;
        let ours = |k: &str| RANGE_PROPS.contains(&k) || RELATIVE_PROPS.contains(&k);
        if !data.iter().all(|(k, _)| ours(k)) {
            return None;
        }
        SlicerState {
            filter,
            data,
            ..SlicerState::default()
        }
    };
    Some(((page.to_string(), name.to_string()), st))
}
