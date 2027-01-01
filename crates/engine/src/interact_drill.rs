//! The reader's drill, matrix expansion, drillthrough and report-page tooltips
//! (`docs/dev/interface.md`, "The state of a drill, a drillthrough and a page tooltip"). Like the rest of the
//! interaction state, nothing here reaches the files on its own: the state is applied to the
//! derived reports of [`Interactions::effective`] with the fields Power BI Desktop writes when it
//! saves a drilled visual (the projections' `active` flags, `filterConfig` containers with
//! `howCreated: "Drill"`, a matrix's `expansionStates`, the drillthrough page's
//! `howCreated: "Drillthrough"` filters given a value), so the evaluator reads them as it reads a
//! saved file. `view.keep_drill` writes the drill state into the report on request.
//!
//! Desktop's behaviour as Microsoft Learn documents it (read 2026-11-06), checked against Power
//! BI Desktop 2.160.1151.0 (2026-12-01) and 2.161.851.0 (2026-12-17: drill mode, the header icons,
//! a matrix's expansion and the saved state; `docs/formats/drill-desktop.md`):
//! - *Drill up* goes one level up; *drill mode* (the ↓ toggle) makes a click on a data point drill
//!   into it; *go to the next level* replaces the level by the next one for every point;
//!   *expand all down one level* keeps the level and adds the next one under it. Drilling does not
//!   filter the other visuals unless the designer turns "Drilling filters other visuals" on (read
//!   from the drilled visual's `drillFilterOtherVisuals`). Without drill mode a click selects.
//! - A matrix's members expand and collapse one by one (+/−, "Expand / Collapse > Selection"), a
//!   whole level ("Entire level") or everything ("All").
//! - *Drillthrough*: a right click on a data point of a visual that contains a drillthrough field
//!   of a page opens that page filtered on the point's value; "Keep all filters" (on unless
//!   `pageBinding.acceptsFilterContext` is `None`) also passes the source visual's filters; the
//!   page's Back button returns. A drillthrough field "used as category" takes the point's value
//!   of that column; one "summarized" (`pageBinding.parameters[].asAggregation`, or a measure)
//!   offers the page on a visual that shows the field summarized (`Sum(Sales[Amount])`, the
//!   measure) and carries the point's grouping values (BIcraft's reading: Learn says when the page
//!   is offered, not which filters a summarized field passes). A page whose binding says
//!   `referenceScope: CrossReport` is a target of other reports (`interact_cross.rs`), not of its
//!   own.
//! - *Report-page tooltips*: a visual's tooltip page (`visualTooltip` `type: Canvas`, or "Auto": a
//!   tooltip page whose tooltip fields the visual uses) is shown on hover, filtered by the hovered
//!   point (a line chart's legend value excluded) and the source visual's filters.

use std::collections::HashMap;

use bicraft_model::{DataType, SemanticModel};
use bicraft_report::{FieldRef, Page, Report, Visual};
use bicraft_vertipaq::system::TextStorage;
use serde_json::{Map, Value, json};

use super::{Interactions, Pv, data_type, in_filter, interaction_type, literal_text, unquote, value_literal};

/// Name prefix of the drill filters written into the drilled visual (data report only).
const DRILL: &str = "bicraft-drill";
/// Name prefix of the drill filters added to the other visuals.
const DRILL_OTHER: &str = "bicraft-drill-from";
/// Name prefix of the filters a drillthrough or a tooltip carries to its page.
const CARRIED: &str = "bicraft-carried";
/// Most levels of one drill hierarchy.
const MAX_LEVELS: usize = 16;
/// Most member paths a matrix's expansion holds.
const MAX_TOGGLED: usize = 2000;
/// Most filters carried to a drillthrough or tooltip page.
const MAX_CARRIED: usize = 256;

/// One level of a drill hierarchy: the model column behind it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Level {
    pub table: String,
    pub column: String,
    pub name: String,
    pub ty: DataType,
    /// The projection's `queryRef` (a matrix's `expansionStates` names its levels by it).
    pub query_ref: String,
}

/// A visual's drill hierarchy: the first drill role (`drilldown.roles`) with two or more column
/// fields, or the role asked for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Hier {
    /// The role as the query names it (`Category`, `Rows`…).
    pub role: String,
    pub levels: Vec<Level>,
    pub matrix: bool,
}

/// A matrix's expansion over its displayed levels: per level whether its members are expanded,
/// and the member paths (top displayed level first) that are the exceptions.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct MExp {
    pub open: Vec<bool>,
    pub toggled: Vec<Vec<Value>>,
    /// Levels under the last displayed one that the saved state lists too, collapsed: those that Collapse > All
    /// hid (Desktop 2.161.851.0).
    pub hidden: usize,
}

/// The drill state of one visual.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Drill {
    pub hier: Hier,
    /// First and last displayed levels (`bottom > top`: expanded).
    pub top: usize,
    pub bottom: usize,
    /// The values drilled into, by level (levels above `top`).
    pub path: Vec<(usize, Value)>,
    /// Levels drilled into that are no longer shown above the displayed ones: Desktop
    /// 2.161.851.0 keeps a drilled level shown (a chart's outer axis label, a matrix's expanded
    /// parent row) until *Show next level* hides it, its filter kept
    /// (docs/formats/drill-desktop.md).
    pub hidden: Vec<usize>,
    /// Drill mode: a click on a point drills into it.
    pub mode: bool,
    /// A matrix's expansion as the reader set it (`None`: the saved one).
    pub exp: Option<MExp>,
}

/// A drillthrough page's filters, set by the last drillthrough to it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Through {
    pub source: (String, String),
    /// The page's drillthrough containers (by name) and their filter.
    pub values: Vec<(String, Value)>,
    /// The point's grouping values a summarized drillthrough field carries.
    pub point: Vec<Value>,
    /// The source visual's filters ("Keep all filters").
    pub context: Vec<Value>,
    /// A cross-report drillthrough: the source report (as the handoff names it) and page, where
    /// Back returns.
    pub from: Option<(String, String)>,
}

/// What a drillthrough carries: the drillthrough containers' values (by name) and the point's
/// grouping values a summarized field passes.
pub(crate) type Carried = (Vec<(String, Value)>, Vec<Value>);

/// One drillthrough or tooltip field of a page: its filter container, the column (or measure),
/// and whether it is "summarized" (`asAggregation`; always for a measure).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PageField {
    pub name: String,
    pub table: String,
    /// The column, or the measure's name.
    pub column: String,
    pub agg: bool,
    pub measure: bool,
}

/// The report-page tooltip being shown.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Tip {
    pub page: String,
    pub visual: String,
    pub point: Value,
    /// Every point of a mark that stands for several (null: `point` alone).
    pub points: Value,
    pub target: String,
    pub filters: Vec<Value>,
}

// ---------------------------------------------------------------------------------------------
// Hierarchies

/// The projections of `role` in the visual's query.
fn projections<'a>(v: &'a Visual, role: &str) -> Option<&'a Vec<Value>> {
    v.visual_extra
        .get("query")?
        .get("queryState")?
        .as_object()?
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(role))?
        .1
        .get("projections")?
        .as_array()
}

/// The visual's drill hierarchy (`role`: that role only).
pub(crate) fn hierarchy(model: Option<&SemanticModel>, v: &Visual, role: Option<&str>) -> Option<Hier> {
    let ty = v.visual_type.as_deref()?;
    if matches!(ty, "tableEx" | "table" | "decompositionTreeVisual") || crate::preview::filters::is_slicer(v)
    {
        return None;
    }
    let matrix = crate::preview::is_matrix(v);
    let vt = bicraft_visuals::visual(if matrix { "pivotTable" } else { ty })?;
    let normal = model.and_then(|m| crate::preview::normalized(m, v));
    let fv = normal.as_ref().unwrap_or(v);
    // (a visual just made has no query yet)
    let written = match fv.visual_extra.contains_key("query") {
        true => None,
        false => bicraft_report::query::regenerate(None, &fv.fields).map(|q| {
            let mut own = fv.clone();
            own.visual_extra.insert("query".into(), q);
            own
        }),
    };
    let fv = written.as_ref().unwrap_or(fv);
    for r in vt.data_roles.iter().filter(|r| r.drill) {
        if role.is_some_and(|w| !w.eq_ignore_ascii_case(&r.name)) {
            continue;
        }
        let bound: Vec<&bicraft_report::FieldBinding> = fv
            .fields
            .iter()
            .filter(|b| b.role.eq_ignore_ascii_case(&r.name))
            .take(MAX_LEVELS + 1)
            .collect();
        if bound.len() < 2 || bound.len() > MAX_LEVELS {
            continue;
        }
        let Some(ps) = projections(fv, &r.name) else {
            continue;
        };
        if ps.len() != bound.len() {
            continue;
        }
        let mut levels = Vec::new();
        for (b, p) in bound.iter().zip(ps) {
            let FieldRef::Column { table, column } = &b.field else {
                break;
            };
            levels.push(Level {
                table: table.clone(),
                column: column.clone(),
                name: b.display_name.clone().unwrap_or_else(|| column.clone()),
                ty: data_type(model, table, column),
                query_ref: p
                    .get("queryRef")
                    .and_then(Value::as_str)
                    .map_or_else(|| format!("{table}.{column}"), str::to_string),
            });
        }
        if levels.len() != bound.len() {
            continue;
        }
        let role_name = bound.first().map_or_else(|| r.name.clone(), |b| b.role.clone());
        return Some(Hier {
            role: role_name,
            levels,
            matrix,
        });
    }
    None
}

/// The value of a semantic-query literal (`'Bikes'`, `12L`, `datetime'…'`, `true`).
fn literal_value(s: &str) -> Value {
    if let Some(t) = s.strip_prefix("datetime'").and_then(|t| t.strip_suffix('\'')) {
        return json!(t.strip_suffix("T00:00:00").unwrap_or(t));
    }
    if let Some(t) = s.strip_prefix('\'').and_then(|t| t.strip_suffix('\'')) {
        return json!(t.replace("''", "'"));
    }
    match s {
        "null" => return Value::Null,
        "true" => return json!(true),
        "false" => return json!(false),
        _ => {}
    }
    s.strip_suffix(['L', 'D', 'M'])
        .and_then(|t| t.parse::<f64>().ok())
        .and_then(serde_json::Number::from_f64)
        .map_or_else(|| json!(s), Value::Number)
}

/// The drill state the file stores: the displayed levels from the `active` flags, the values
/// drilled into from the `Drill` filters.
pub(crate) fn stored(v: &Visual, hier: &Hier) -> Drill {
    let n = hier.levels.len();
    let flags: Vec<Option<bool>> = projections(v, &hier.role)
        .map(|ps| {
            ps.iter()
                .map(|p| p.get("active").and_then(Value::as_bool))
                .collect()
        })
        .unwrap_or_default();
    let active: Vec<usize> = flags
        .iter()
        .enumerate()
        .filter(|(_, f)| **f == Some(true))
        .map(|(i, _)| i)
        .collect();
    let (top, bottom) = match (active.first(), active.last()) {
        (Some(a), Some(b)) => (*a, *b),
        // none: the top one, as Desktop shows such a file
        _ => (0, 0),
    };
    let mut path = Vec::new();
    for f in v
        .filter_config
        .as_ref()
        .and_then(|c| c.get("filters"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|f| f.get("howCreated").and_then(Value::as_str) == Some("Drill"))
    {
        let Some((table, column)) = drill_column(f) else {
            continue;
        };
        let Some(level) = hier
            .levels
            .iter()
            .position(|l| l.table.eq_ignore_ascii_case(&table) && l.column.eq_ignore_ascii_case(&column))
        else {
            continue;
        };
        let value = f
            .pointer("/filter/Where/0/Condition/In/Values/0/0/Literal/Value")
            .and_then(Value::as_str)
            .map(literal_value);
        // Desktop keeps a level drilled into marked active above the shown one (2.160)
        if let Some(value) = value
            && level < bottom
            && !path.iter().any(|(l, _)| *l == level)
        {
            path.push((level, value));
        }
    }
    path.sort_by_key(|(l, _)| *l);
    let top = path.last().map_or(top, |(l, _)| top.max(l.saturating_add(1)));
    let bottom = bottom.max(top);
    // a level drilled into and not marked active is hidden (Desktop after Show next level)
    let hidden = path
        .iter()
        .map(|(l, _)| *l)
        .filter(|l| flags.iter().any(Option::is_some) && flags.get(*l).copied().flatten() != Some(true))
        .collect();
    Drill {
        hier: hier.clone(),
        top: top.min(n.saturating_sub(1)),
        bottom: bottom.clamp(top, n.saturating_sub(1)),
        path,
        hidden,
        mode: false,
        exp: None,
    }
}

/// The column a saved drill filter is on: its field's, or, for a field Desktop 2.161.851.0 names
/// as a hierarchy level, the column its condition tests.
fn drill_column(f: &Value) -> Option<(String, String)> {
    if let FieldRef::Column { table, column } = bicraft_report::query::field_ref(f.get("field")) {
        return Some((table, column));
    }
    let body = f.get("filter")?;
    let column = body.pointer("/Where/0/Condition/In/Expressions/0/Column")?;
    let source = column.pointer("/Expression/SourceRef/Source")?.as_str()?;
    let table = body
        .get("From")?
        .as_array()?
        .iter()
        .find(|x| x.get("Name").and_then(Value::as_str) == Some(source))?
        .get("Entity")?
        .as_str()?;
    Some((table.to_string(), column.get("Property")?.as_str()?.to_string()))
}

/// The reader's drill of role `role` among a visual's (`None`: the one in drill mode, else the
/// first).
pub(crate) fn pick<'a>(ds: &'a [Drill], role: Option<&str>) -> Option<&'a Drill> {
    match role {
        Some(r) => ds.iter().find(|d| d.hier.role.eq_ignore_ascii_case(r)),
        None => ds.iter().find(|d| d.mode).or_else(|| ds.first()),
    }
}

/// Sets the reader's drill of `d`'s role; drill mode is on for one role at most (Desktop's
/// header drills the role "Drill on" names).
pub(crate) fn put(ds: &mut Vec<Drill>, d: Drill) {
    if d.mode {
        for x in ds.iter_mut() {
            x.mode = false;
        }
    }
    match ds
        .iter_mut()
        .find(|x| x.hier.role.eq_ignore_ascii_case(&d.hier.role))
    {
        Some(x) => *x = d,
        None => ds.push(d),
    }
}

/// The levels drilled into that stay shown above the displayed ones, top first.
pub(crate) fn parents(d: &Drill) -> Vec<usize> {
    d.path
        .iter()
        .map(|(l, _)| *l)
        .filter(|l| *l < d.top && !d.hidden.contains(l))
        .collect()
}

/// Whether *Show next level* is offered: Desktop 2.161.851.0 greys it at the lowest level and
/// while levels are expanded (docs/formats/drill-desktop.md).
pub(crate) fn can_next(d: &Drill) -> bool {
    d.bottom.saturating_add(1) < d.hier.levels.len() && d.bottom == d.top
}

/// Whether *Expand all down one level* is offered: not at the lowest level, and only when every
/// level above the displayed ones was drilled into (Desktop greys it after *Show next level*
/// skipped one).
pub(crate) fn can_expand(d: &Drill) -> bool {
    d.bottom.saturating_add(1) < d.hier.levels.len()
        && (0..d.top).all(|l| d.path.iter().any(|(p, _)| *p == l))
}

// ---------------------------------------------------------------------------------------------
// Applying the state to a visual

fn drill_filter(l: &Level, value: &Value) -> Option<Value> {
    in_filter(
        &l.table,
        std::slice::from_ref(&l.column),
        &[vec![value.clone()]],
        &[l.ty],
        false,
    )
    .ok()
}

/// The `filters` of a page's or a visual's `filterConfig`, created when missing.
fn filters_mut(config: &mut Option<Value>) -> Option<&mut Vec<Value>> {
    let config = config.get_or_insert_with(|| json!({"filters": []}));
    if !config.is_object() {
        *config = json!({"filters": []});
    }
    let o = config.as_object_mut()?;
    if !o.get("filters").is_some_and(Value::is_array) {
        o.insert("filters".into(), json!([]));
    }
    o.get_mut("filters")?.as_array_mut()
}

/// The drill containers of `d` (Desktop's `howCreated: "Drill"` shape).
fn drill_containers(d: &Drill, prefix: &str) -> Vec<Value> {
    d.path
        .iter()
        .filter_map(|(lv, value)| {
            let l = d.hier.levels.get(*lv)?;
            let filter = drill_filter(l, value)?;
            Some(json!({
                "name": format!("{prefix}-{lv}"),
                "field": bicraft_report::query::field_json(&FieldRef::Column {
                    table: l.table.clone(),
                    column: l.column.clone(),
                }),
                "type": "Categorical",
                "filter": filter,
                "howCreated": "Drill",
            }))
        })
        .collect()
}

/// A literal of level `l`'s column.
fn level_literal(l: Option<&Level>, x: &Value) -> Value {
    json!({"Literal": {"Value": value_literal(x, l.map_or(DataType::Unknown, |l| l.ty))}})
}

/// The `expansionStates` entry of a matrix's expansion over its displayed levels.
/// The levels the parents drilled into show above the displayed ones are listed first, expanded,
/// and the toggled members' paths start with their values (Desktop 2.161.851.0); every level but
/// the last names its column in `identityKeys`, as Desktop writes it.
fn expansion_json(d: &Drill, e: &MExp) -> Value {
    let above = parents(d);
    let prefix: Vec<Value> = above
        .iter()
        .filter_map(|l| d.path.iter().find(|(p, _)| p == l).map(|(_, x)| x.clone()))
        .collect();
    let shown: Vec<&Level> = above
        .iter()
        .filter_map(|l| d.hier.levels.get(*l))
        .chain(
            d.hier.levels.iter().skip(d.top).take(
                d.bottom
                    .saturating_sub(d.top)
                    .saturating_add(1)
                    .saturating_add(e.hidden),
            ),
        )
        .collect();
    let k = above.len();
    let last = shown.len().saturating_sub(1);
    let levels: Vec<Value> = shown
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let mut o = Map::new();
            o.insert("queryRefs".into(), json!([l.query_ref]));
            let open = match i.checked_sub(k) {
                None => true,
                Some(j) => e.open.get(j).copied().unwrap_or(false),
            };
            if !open {
                o.insert("isCollapsed".into(), json!(true));
            }
            if i < last {
                o.insert(
                    "identityKeys".into(),
                    json!([bicraft_report::query::field_json(&FieldRef::Column {
                        table: l.table.clone(),
                        column: l.column.clone(),
                    })]),
                );
            }
            o.insert("isPinned".into(), json!(true));
            Value::Object(o)
        })
        .collect();
    // the toggled members as a tree, parents before children
    let mut root: Vec<Value> = Vec::new();
    let mut paths: Vec<Vec<Value>> = e
        .toggled
        .iter()
        .map(|p| prefix.iter().chain(p).cloned().collect())
        .collect();
    paths.sort_by_key(Vec::len);
    for p in paths.iter().take(MAX_TOGGLED) {
        let mut list = &mut root;
        for (depth, x) in p.iter().enumerate() {
            let lit = level_literal(shown.get(depth).copied(), x);
            let at = list
                .iter()
                .position(|n| n.pointer("/identityValues/0") == Some(&lit));
            let i = match at {
                Some(i) => i,
                None => {
                    list.push(json!({"identityValues": [lit], "children": []}));
                    list.len().saturating_sub(1)
                }
            };
            let Some(node) = list.get_mut(i).and_then(Value::as_object_mut) else {
                break;
            };
            if depth + 1 == p.len() {
                node.insert("isToggled".into(), json!(true));
            }
            if !node.get("children").is_some_and(Value::is_array) {
                node.insert("children".into(), json!([]));
            }
            let Some(kids) = node.get_mut("children").and_then(Value::as_array_mut) else {
                break;
            };
            list = kids;
        }
    }
    fn prune(list: &mut [Value]) {
        for n in list.iter_mut() {
            if let Some(o) = n.as_object_mut() {
                if let Some(k) = o.get_mut("children").and_then(Value::as_array_mut) {
                    prune(k);
                }
                if o.get("children")
                    .and_then(Value::as_array)
                    .is_some_and(Vec::is_empty)
                {
                    o.remove("children");
                }
            }
        }
    }
    prune(&mut root);
    // Desktop writes an empty root without `children`
    let root = if root.is_empty() {
        json!({})
    } else {
        json!({"children": root})
    };
    json!({"roles": [d.hier.role], "levels": levels, "root": root})
}

/// `v` with drill state `d`: the role's `active` flags, its `Drill` filters, a matrix's
/// expansion.
pub(crate) fn apply(v: &mut Visual, d: &Drill) {
    // a visual whose query an edit left behind (or that has none yet) gets it rebuilt first, as
    // the evaluator would read it
    let raw = v.visual_extra.get("query");
    if bicraft_report::query::derive(raw) != v.fields
        && let Some(q) = bicraft_report::query::regenerate(raw, &v.fields)
    {
        v.visual_extra.insert("query".into(), q);
    }
    if let Some(ps) = v
        .visual_extra
        .get_mut("query")
        .and_then(|q| q.get_mut("queryState"))
        .and_then(Value::as_object_mut)
        .and_then(|s| {
            s.iter_mut()
                .find(|(k, _)| k.eq_ignore_ascii_case(&d.hier.role))
                .map(|(_, r)| r)
        })
        .and_then(|r| r.get_mut("projections"))
        .and_then(Value::as_array_mut)
    {
        // the levels drilled into stay active (a chart's outer axis labels, a matrix's expanded
        // parent rows) until Show next level hides them, as Desktop saves them (2.160, 2.161)
        let shown_parents = parents(d);
        for (k, p) in ps.iter_mut().enumerate() {
            let drilled = shown_parents.contains(&k);
            if let Some(o) = p.as_object_mut() {
                o.insert("active".into(), json!(drilled || (k >= d.top && k <= d.bottom)));
            }
        }
    }
    if let Some(list) = filters_mut(&mut v.filter_config) {
        // the drill filters of this hierarchy's levels (a matrix's other axis keeps its own)
        let ours = |f: &Value| {
            f.get("howCreated").and_then(Value::as_str) == Some("Drill")
                && drill_column(f).is_none_or(|(t, c)| {
                    d.hier
                        .levels
                        .iter()
                        .any(|l| l.table.eq_ignore_ascii_case(&t) && l.column.eq_ignore_ascii_case(&c))
                })
        };
        list.retain(|f| !ours(f));
        let named = |f: &Value, n: &str| f.get("name").and_then(Value::as_str) == Some(n);
        for (i, mut f) in drill_containers(d, DRILL).into_iter().enumerate() {
            // (the matrix's other axis is drilled too: a filter's name is the only one of the visual)
            let name = f.get("name").and_then(Value::as_str).unwrap_or_default();
            if list.iter().any(|x| named(x, name)) {
                f["name"] = json!(format!("{DRILL}-{}-{i}", d.hier.role));
            }
            list.push(f);
        }
    }
    if d.hier.matrix {
        // a matrix drilled into shows the member it drilled into as an expanded parent row
        let fresh = (!parents(d).is_empty()).then(|| MExp {
            open: vec![false; d.bottom.saturating_sub(d.top).saturating_add(1)],
            ..MExp::default()
        });
        let entry = d.exp.as_ref().or(fresh.as_ref()).map(|e| expansion_json(d, e));
        let states = v
            .visual_extra
            .entry("expansionStates".to_string())
            .or_insert_with(|| json!([]));
        if !states.is_array() {
            *states = json!([]);
        }
        if let Some(list) = states.as_array_mut() {
            let role = d.hier.role.clone();
            let mine = |e: &Value| {
                e.get("roles").and_then(Value::as_array).is_some_and(|r| {
                    r.iter()
                        .any(|x| x.as_str().is_some_and(|s| s.eq_ignore_ascii_case(&role)))
                })
            };
            match entry {
                Some(e) => {
                    list.retain(|x| !mine(x));
                    list.push(e);
                }
                // levels moved (drill down, next level): the saved expansion no longer applies
                None if d.bottom == d.top => list.retain(|x| !mine(x)),
                None => {}
            }
        }
    }
}

/// Applies every drill, drillthrough and tooltip state onto the data report `r`.
pub(crate) fn apply_all(st: &Interactions, r: &mut Report) {
    // the visual's own `drillFilterOtherVisuals`: Desktop 2.160.1151.0 keeps the drill of a
    // visual without it to that visual, whatever the report's "Drilling filters other visuals"
    // (docs/formats/drill-desktop.md)
    for page in &mut r.pages {
        let mut others: Vec<(String, Vec<Value>)> = Vec::new();
        for v in &mut page.visuals {
            let Some(ds) = st.drills.get(&(page.name.clone(), v.name.clone())) else {
                continue;
            };
            for d in ds {
                apply(v, d);
                let filters_others = v
                    .visual_extra
                    .get("drillFilterOtherVisuals")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if filters_others && !d.path.is_empty() {
                    others.push((
                        v.name.clone(),
                        drill_containers(d, &format!("{DRILL_OTHER}-{}-{}", v.name, d.hier.role)),
                    ));
                }
            }
        }
        for (source, containers) in others {
            let names: Vec<String> = page
                .visuals
                .iter()
                .filter(|t| {
                    t.name != source
                        && !t.fields.is_empty()
                        && interaction_type(page, &source, &t.name) != Some("NoFilter")
                })
                .map(|t| t.name.clone())
                .collect();
            for t in page.visuals.iter_mut().filter(|t| names.contains(&t.name)) {
                if let Some(list) = filters_mut(&mut t.filter_config) {
                    list.extend(containers.iter().cloned());
                }
            }
        }
    }
    for page in &mut r.pages {
        if let Some(t) = st.through.get(&page.name) {
            set_page_values(page, &t.values);
            add_page_filters(page, &t.point, "point");
            add_page_filters(page, &t.context, "through");
        }
        if let Some(tip) = st.tip.as_ref().filter(|t| t.target == page.name) {
            add_page_filters(page, &tip.filters, "tooltip");
        }
    }
}

fn set_page_values(page: &mut Page, values: &[(String, Value)]) {
    let Some(list) = filters_mut(&mut page.filter_config) else {
        return;
    };
    for f in list.iter_mut() {
        let name = f
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if let Some((_, filter)) = values.iter().find(|(n, _)| *n == name)
            && let Some(o) = f.as_object_mut()
        {
            o.insert("filter".into(), filter.clone());
        }
    }
}

fn add_page_filters(page: &mut Page, filters: &[Value], kind: &str) {
    let Some(list) = filters_mut(&mut page.filter_config) else {
        return;
    };
    for (i, f) in filters.iter().enumerate() {
        list.push(json!({"name": format!("{CARRIED}-{kind}-{i}"), "filter": f}));
    }
}

// ---------------------------------------------------------------------------------------------
// Pages: drillthrough and tooltips

#[cfg(test)]
thread_local! {
    /// How many times a page's kind was read on this thread.
    pub(crate) static KINDS_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) fn page_kind(p: &Page) -> Option<&str> {
    #[cfg(test)]
    KINDS_READ.with(|n| n.set(n.get() + 1));
    p.extra.get("type").and_then(Value::as_str)
}

/// A drillthrough or tooltip page's fields.
pub(crate) fn page_fields(p: &Page) -> Vec<PageField> {
    let params: Vec<&Value> = p
        .extra
        .get("pageBinding")
        .and_then(|b| b.get("parameters"))
        .and_then(Value::as_array)
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    p.filter_config
        .as_ref()
        .and_then(|c| c.get("filters"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|f| f.get("howCreated").and_then(Value::as_str) == Some("Drillthrough"))
        .filter_map(|f| {
            let name = f.get("name").and_then(Value::as_str)?.to_string();
            let (table, column, measure) = match bicraft_report::query::field_ref(f.get("field")) {
                FieldRef::Column { table, column } => (table, column, false),
                FieldRef::Measure { table, measure } => (table, measure, true),
                _ => return None,
            };
            let agg = measure
                || params.iter().any(|x| {
                    x.get("boundFilter").and_then(Value::as_str) == Some(name.as_str())
                        && x.get("asAggregation").and_then(Value::as_bool) == Some(true)
                });
            Some(PageField {
                name,
                table,
                column,
                agg,
                measure,
            })
        })
        .take(64)
        .collect()
}

/// Whether visual field `b` is page field `f` as the page uses it: a column as a category, a
/// summarized column aggregated, a measure. `exact`: names compared as written (cross-report
/// drillthrough matches fields by name), else ignoring ASCII case as the model does.
fn field_matches(f: &PageField, b: &FieldRef, exact: bool) -> bool {
    let eq = |a: &str, b: &str| if exact { a == b } else { a.eq_ignore_ascii_case(b) };
    match b {
        FieldRef::Column { table, column } => !f.agg && eq(table, &f.table) && eq(column, &f.column),
        FieldRef::Aggregation { table, column, .. } => {
            f.agg && !f.measure && eq(table, &f.table) && eq(column, &f.column)
        }
        FieldRef::Measure { table, measure } => f.measure && eq(table, &f.table) && eq(measure, &f.column),
        _ => false,
    }
}

/// The data columns of `shown` (the visual at its drill level) whose values a point carries to
/// a page with `fields`: the columns used as categories, and every grouping column when the
/// visual shows a summarized field of the page. Empty: the page is not offered.
pub(crate) fn feeding_columns(fields: &[PageField], shown: &Visual, exact: bool) -> Vec<usize> {
    let mut cols: Vec<usize> = Vec::new();
    for f in fields {
        let summarized = f.agg && shown.fields.iter().any(|b| field_matches(f, &b.field, exact));
        cols.extend(
            shown
                .fields
                .iter()
                .enumerate()
                .filter(|(_, b)| {
                    if f.agg {
                        summarized && matches!(b.field, FieldRef::Column { .. })
                    } else {
                        field_matches(f, &b.field, exact)
                    }
                })
                .map(|(i, _)| i),
        );
    }
    cols.sort_unstable();
    cols.dedup();
    cols
}

/// What a drillthrough from `point` of `shown` carries to a page with `fields`: the values of
/// the fields used as categories (by container name) and, when the visual shows a summarized
/// field of the page, the point's other grouping values. An error when the point feeds none.
pub(crate) fn through_filters(
    fields: &[PageField],
    point: &[Pv],
    shown: &Visual,
    exact: bool,
) -> Result<Carried, String> {
    let eq = |a: &str, b: &str| if exact { a == b } else { a.eq_ignore_ascii_case(b) };
    let mut values = Vec::new();
    let mut used: Vec<usize> = Vec::new();
    for f in fields.iter().filter(|f| !f.agg) {
        if let Some(x) = point
            .iter()
            .find(|x| eq(&x.table, &f.table) && eq(&x.column, &f.column))
        {
            let filter = in_filter(
                &x.table,
                std::slice::from_ref(&x.column),
                &[vec![x.value.clone()]],
                &[x.ty],
                false,
            )?;
            values.push((f.name.clone(), filter));
            used.push(x.c);
        }
    }
    let summarized = fields
        .iter()
        .filter(|f| f.agg)
        .any(|f| shown.fields.iter().any(|b| field_matches(f, &b.field, exact)));
    let carried = if summarized {
        point_filters(point, &used)
    } else {
        Vec::new()
    };
    if values.is_empty() && carried.is_empty() {
        return Err("the point holds none of the page's drillthrough fields".into());
    }
    Ok((values, carried))
}

pub(crate) fn cross_report(p: &Page) -> bool {
    p.extra
        .get("pageBinding")
        .and_then(|b| b.get("referenceScope"))
        .and_then(Value::as_str)
        == Some("CrossReport")
}

pub(crate) fn keep_all(p: &Page) -> bool {
    p.extra
        .get("pageBinding")
        .and_then(|b| b.get("acceptsFilterContext"))
        .and_then(Value::as_str)
        != Some("None")
}

/// The pages of a report its visuals lead to, read once for all of them: a snapshot asks for every
/// visual, and reading every page for each grew with the square of the report.
pub(crate) struct Destinations<'a> {
    report: &'a Report,
    drillthrough: Vec<(&'a Page, Vec<PageField>)>,
    tooltip: Vec<(&'a Page, Vec<PageField>)>,
}

impl<'a> Destinations<'a> {
    pub(crate) fn of(report: &'a Report) -> Self {
        let of_kind = |kind: &str| {
            let pages = report.pages.iter().filter(|p| page_kind(p) == Some(kind));
            pages.map(|p| (p, page_fields(p))).collect()
        };
        Self {
            report,
            drillthrough: of_kind("Drillthrough"),
            tooltip: of_kind("Tooltip"),
        }
    }

    /// Whether the report has a drillthrough page.
    pub(crate) fn drills(&self) -> bool {
        !self.drillthrough.is_empty()
    }

    /// The drillthrough pages a visual can reach: `(page, columns of the point that feed it)`.
    pub(crate) fn drillthrough_targets(&self, shown: &Visual) -> Vec<(&'a Page, Vec<usize>)> {
        self.drillthrough
            .iter()
            .filter_map(|(p, fields)| {
                let cols = feeding_columns(fields, shown, false);
                (!cols.is_empty()).then_some((*p, cols))
            })
            .collect()
    }

    /// The tooltip page of a visual: the one its `visualTooltip` names, else ("Auto") the first
    /// tooltip page one of whose tooltip fields the visual uses (a column as a column, a summarized
    /// field as a summarized one); `None` with tooltips off or the default tooltip.
    pub(crate) fn tooltip_page(&self, v: &Visual) -> Option<&'a Page> {
        let props = v
            .visual_extra
            .get("visualContainerObjects")
            .and_then(|o| o.get("visualTooltip"))
            .and_then(Value::as_array)
            .and_then(|l| l.iter().find(|e| e.get("selector").is_none_or(Value::is_null)))
            .and_then(|e| e.get("properties"));
        let lit = |k: &str| props.and_then(|p| literal_text(p.get(k))).map(|s| unquote(&s));
        if lit("show").as_deref() == Some("false") {
            return None;
        }
        if lit("type").as_deref() == Some("Canvas")
            && let Some(section) = lit("section")
        {
            let pages = &self.report.pages;
            return pages
                .iter()
                .find(|p| p.name == section)
                .or_else(|| pages.iter().find(|p| p.display_name == section))
                .filter(|p| page_kind(p) == Some("Tooltip"));
        }
        if lit("type").is_some() {
            return None;
        }
        self.tooltip
            .iter()
            .find(|(_, fields)| {
                fields
                    .iter()
                    .any(|f| !f.measure && v.fields.iter().any(|b| field_matches(f, &b.field, false)))
            })
            .map(|(p, _)| *p)
    }
}

/// The filters acting on visual `visual` of `page` in the data report `r`: the page's, the
/// visual's own (drill and cross-filter included) and the selections of the slicers that reach
/// it (report filters apply to every page and are not carried).
pub(crate) fn context(r: &Report, page: &str, visual: &str) -> Vec<Value> {
    let Some(p) = r.pages.iter().find(|p| p.name == page) else {
        return Vec::new();
    };
    let of = |c: Option<&Value>| -> Vec<Value> {
        c.and_then(|c| c.get("filters"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|f| f.get("filter").cloned())
            .collect()
    };
    let mut out = of(p.filter_config.as_ref());
    if let Some(v) = p.visuals.iter().find(|v| v.name == visual) {
        out.extend(of(v.filter_config.as_ref()));
    }
    for s in p
        .visuals
        .iter()
        .filter(|s| s.name != visual && crate::preview::filters::is_slicer(s))
    {
        if interaction_type(p, &s.name, visual) == Some("NoFilter") {
            continue;
        }
        if let Some(f) = crate::preview::filters::slicer_filter(s) {
            out.push(f.clone());
        }
    }
    out.truncate(MAX_CARRIED);
    out
}

/// One filter per grouping value of a point (`skip`: data columns left out).
pub(crate) fn point_filters(point: &[Pv], skip: &[usize]) -> Vec<Value> {
    point
        .iter()
        .filter(|x| !skip.contains(&x.c))
        .filter_map(|x| {
            in_filter(
                &x.table,
                std::slice::from_ref(&x.column),
                &[vec![x.value.clone()]],
                &[x.ty],
                false,
            )
            .ok()
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Actions

/// The displayed field index of hierarchy level `level` in `shown` (the visual at its drill
/// level), from the level's column.
fn shown_index(shown: &Visual, d: &Drill, level: usize) -> Option<usize> {
    let l = d.hier.levels.get(level)?;
    shown.fields.iter().position(|b| {
        b.role.eq_ignore_ascii_case(&d.hier.role)
            && matches!(&b.field, FieldRef::Column { table, column }
                if table.eq_ignore_ascii_case(&l.table) && column.eq_ignore_ascii_case(&l.column))
    })
}

/// "Drill down" on a point: the displayed levels' values become drill filters and the next
/// level is shown.
pub(crate) fn down(d: &mut Drill, shown: &Visual, point: &[Pv]) -> Result<(), String> {
    let n = d.hier.levels.len();
    if d.bottom.saturating_add(1) >= n {
        return Err("the visual is at the lowest level of its hierarchy".into());
    }
    let mut got = Vec::new();
    for lv in d.top..=d.bottom {
        let Some(i) = shown_index(shown, d, lv) else {
            continue;
        };
        if let Some(x) = point.iter().find(|x| x.c == i) {
            got.push((lv, x.value.clone()));
        }
    }
    if got.is_empty() {
        return Err("the point holds no value of the hierarchy's displayed level".into());
    }
    d.path.retain(|(l, _)| *l < d.top);
    let top = d.top;
    d.hidden.retain(|l| *l < top);
    d.path.extend(got);
    d.top = d.bottom.saturating_add(1);
    d.bottom = d.top;
    d.exp = None;
    Ok(())
}

/// "Drill up": the last expansion, else the last level drilled into, is undone.
pub(crate) fn up(d: &mut Drill) -> Result<(), String> {
    if d.bottom > d.top {
        d.bottom -= 1;
        if let Some(e) = d.exp.as_mut() {
            let shown = d.bottom - d.top + 1;
            e.open.truncate(shown);
            if let Some(last) = e.open.last_mut() {
                *last = false;
            }
            e.toggled.retain(|p| p.len() < shown);
        }
        return Ok(());
    }
    if d.top == 0 {
        return Err("the visual is at the top level of its hierarchy".into());
    }
    d.top -= 1;
    d.bottom = d.top;
    let top = d.top;
    d.path.retain(|(l, _)| *l < top);
    d.hidden.retain(|l| *l < top);
    d.exp = None;
    Ok(())
}

/// "Go to the next level": every point moves down one level; the levels drilled into keep their
/// filter but are no longer shown (Desktop 2.161.851.0). Refused while levels are expanded, as
/// Desktop greys it.
pub(crate) fn next(d: &mut Drill) -> Result<(), String> {
    if d.bottom.saturating_add(1) >= d.hier.levels.len() {
        return Err("the visual is at the lowest level of its hierarchy".into());
    }
    if !can_next(d) {
        return Err("Show next level is not available while levels are expanded; drill up first".into());
    }
    d.hidden = d.path.iter().map(|(l, _)| *l).collect();
    d.top = d.bottom.saturating_add(1);
    d.bottom = d.top;
    d.exp = None;
    Ok(())
}

/// "Expand all down one level": the next level is added under the displayed ones.
pub(crate) fn expand_all(d: &mut Drill) -> Result<(), String> {
    if d.bottom.saturating_add(1) >= d.hier.levels.len() {
        return Err("the visual is at the lowest level of its hierarchy".into());
    }
    if !can_expand(d) {
        return Err(
            "Expand all down one level is not available after Show next level skipped a level; drill up first"
                .into(),
        );
    }
    d.bottom += 1;
    if d.hier.matrix {
        let shown = d.bottom - d.top + 1;
        d.exp = Some(MExp {
            open: (0..shown).map(|i| i + 1 < shown).collect(),
            ..MExp::default()
        });
    }
    Ok(())
}

/// The matrix expansion currently shown, from the state or the saved `expansionStates`.
pub(crate) fn current_exp(d: &Drill, shown: &Visual) -> MExp {
    if let Some(e) = &d.exp {
        return e.clone();
    }
    let n = d.bottom - d.top + 1;
    // the saved expansion lists the parent rows a drill keeps shown first
    let k = if d.hier.matrix { parents(d).len() } else { 0 };
    match crate::preview::matrix_expansion(shown, &d.hier.role, n.saturating_add(k)) {
        Some((open, toggled)) if open.len() == n.saturating_add(k) => MExp {
            open: open.into_iter().skip(k).collect(),
            toggled: toggled
                .into_iter()
                .filter(|p| p.len() > k)
                .map(|p| p.into_iter().skip(k).collect())
                .collect(),
            hidden: 0,
        },
        _ => MExp {
            open: vec![false; n],
            ..MExp::default()
        },
    }
}

/// Whether the member at `path` (relative depth `path.len()`) is expanded under `e`.
fn is_open(e: &MExp, path: &[Value], keys: &TextStorage) -> bool {
    let d = path.len();
    let base = d >= 1 && e.open.get(d - 1).copied().unwrap_or(false);
    base ^ e.toggled.iter().any(|p| same_path(p, path, keys))
}

pub(super) fn same_path(a: &[Value], b: &[Value], keys: &TextStorage) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| super::same_value(x, y, keys))
}

/// A matrix's expand / collapse: a member (`path`, top displayed level first), an entire level
/// (`level`, 0 = the top displayed one) or everything (`all`).
pub(crate) fn matrix(
    d: &mut Drill,
    shown: &Visual,
    expand: bool,
    p: &Value,
    keys: &TextStorage,
) -> Result<(), String> {
    if !d.hier.matrix {
        return Err("expand and collapse apply to matrices; use drill_expand on other visuals".into());
    }
    let n = d.hier.levels.len();
    let mut e = current_exp(d, shown);
    let shown_n = |d: &Drill| d.bottom - d.top + 1;
    // one more level becomes visible (collapsed) when the deepest shown one is expanded
    let grow = |d: &mut Drill, e: &mut MExp| -> bool {
        if d.bottom.saturating_add(1) >= n {
            return false;
        }
        d.bottom += 1;
        e.open.resize(d.bottom - d.top + 1, false);
        e.hidden = e.hidden.saturating_sub(1);
        true
    };
    e.open.resize(shown_n(d), false);
    // the parent rows a drill keeps shown above the displayed levels (their values, top first)
    let above: Vec<Value> = parents(d)
        .iter()
        .filter_map(|l| d.path.iter().find(|(p, _)| p == l).map(|(_, x)| x.clone()))
        .collect();
    if let Some(path) = p.get("path").filter(|x| !x.is_null()) {
        let mut path: Vec<Value> = path
            .as_array()
            .ok_or("`path` must be the member's values, top level first")?
            .iter()
            .take(MAX_LEVELS)
            .cloned()
            .collect();
        if path.is_empty() || path.iter().any(|x| x.is_array() || x.is_object()) {
            return Err("`path` must hold 1 or more values (numbers, text, booleans, null)".into());
        }
        // a long identifier comes as its digits from a page of JavaScript
        let from = if path.len() > above.len() && !above.is_empty() {
            0
        } else {
            d.top
        };
        for (x, l) in path.iter_mut().zip(d.hier.levels.iter().skip(from)) {
            *x = super::whole_value(x.take(), l.ty);
        }
        // a path from the rows shown starts with the parent rows' values
        if !above.is_empty() {
            let k = above.len();
            if path.len() > k && path.get(..k).is_some_and(|h| same_path(h, &above, keys)) {
                path.drain(..k);
            } else if above.get(..path.len()).is_some_and(|h| same_path(&path, h, keys)) {
                return Err("the member is a level drilled into: drill up to collapse it".into());
            }
        }
        if path.len() > shown_n(d) {
            return Err("`path` is deeper than the levels shown".into());
        }
        if expand && path.len() == shown_n(d) && !grow(d, &mut e) {
            return Err("the member is at the lowest level of the hierarchy".into());
        }
        // the members above it as the saved paths spell them: one node each in `expansionStates`
        for k in (1..path.len()).rev() {
            let known = e
                .toggled
                .iter()
                .filter_map(|q| q.get(..k))
                .find(|q| path.get(..k).is_some_and(|h| same_path(q, h, keys)))
                .map(<[Value]>::to_vec);
            if let Some(known) = known {
                path.splice(..k, known);
                break;
            }
        }
        if is_open(&e, &path, keys) != expand {
            match e.toggled.iter().position(|q| same_path(q, &path, keys)) {
                Some(i) => {
                    e.toggled.remove(i);
                }
                None if e.toggled.len() < MAX_TOGGLED => e.toggled.push(path),
                None => return Err(format!("at most {MAX_TOGGLED} members are expanded one by one")),
            }
        }
    } else if let Some(level) = p.get("level").filter(|x| !x.is_null()) {
        let level = level
            .as_u64()
            .and_then(|x| usize::try_from(x).ok())
            .ok_or("`level` must be a level index (0: the top level shown)")?;
        // the parent rows a drill keeps shown count as levels shown
        let level = level
            .checked_sub(above.len())
            .ok_or("the level is a level drilled into: drill up to collapse it")?;
        if level >= shown_n(d) {
            return Err("`level` is beyond the levels shown".into());
        }
        if expand && level + 1 == shown_n(d) && !grow(d, &mut e) {
            return Err("the level is the lowest of the hierarchy".into());
        }
        if let Some(o) = e.open.get_mut(level) {
            *o = expand;
        }
        e.toggled.retain(|q| q.len() != level + 1);
    } else if p.get("all").and_then(Value::as_bool) == Some(true) {
        if expand {
            while grow(d, &mut e) {}
        } else {
            // Collapse > All leaves the levels under the top one inactive, listed all the same
            // (Desktop 2.161.851.0)
            e.hidden = e.hidden.saturating_add(d.bottom - d.top);
            d.bottom = d.top;
        }
        let k = shown_n(d);
        e.open = (0..k).map(|i| expand && i + 1 < k).collect();
        e.toggled.clear();
    } else {
        return Err("give `path` (a member), `level` (an entire level) or `all: true`".into());
    }
    // the deepest level shown never expands
    if let Some(last) = e.open.last_mut() {
        *last = false;
    }
    d.exp = Some(e);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Snapshot

/// The `drill` object of a visual in the snapshot.
pub(crate) fn drill_json(d: &Drill, stored_mode: bool) -> Value {
    let n = d.hier.levels.len();
    let exp = d
        .exp
        .as_ref()
        .map(|e| json!({"open": e.open, "toggled": e.toggled}));
    json!({
        "role": d.hier.role,
        "levels": d.hier.levels.iter().map(|l| l.name.clone()).collect::<Vec<_>>(),
        "top": d.top,
        "bottom": d.bottom,
        "mode": d.mode || stored_mode,
        "can_up": d.bottom > d.top || d.top > 0,
        "can_down": d.bottom + 1 < n,
        "can_next": can_next(d),
        "can_expand": can_expand(d),
        "path": d.path.iter().map(|(l, v)| json!({"level": l, "value": v})).collect::<Vec<_>>(),
        "hidden": d.hidden,
        "matrix": d.hier.matrix,
        "expansion": exp,
    })
}

/// The drill roles of a visual that has several (a matrix's Rows and Columns), each with what
/// its header icons can do: the reader's state for the role it drills, the saved one for the
/// others (Desktop's header "Drill on" choice). Empty with one role.
pub(crate) fn roles_json(model: Option<&SemanticModel>, v: &Visual, state: &[Drill]) -> Vec<Value> {
    let Some(vt) = v.visual_type.as_deref().and_then(bicraft_visuals::visual) else {
        return Vec::new();
    };
    let out: Vec<Value> = vt
        .data_roles
        .iter()
        .filter(|r| r.drill)
        .filter_map(|r| {
            let h = hierarchy(model, v, Some(&r.name))?;
            let d = pick(state, Some(&h.role))
                .cloned()
                .unwrap_or_else(|| stored(v, &h));
            let n = d.hier.levels.len();
            Some(json!({
                "role": d.hier.role,
                "can_up": d.bottom > d.top || d.top > 0,
                "can_down": d.bottom + 1 < n,
                "can_next": can_next(&d),
                "can_expand": can_expand(&d),
                "mode": d.mode,
            }))
        })
        .collect();
    if out.len() > 1 { out } else { Vec::new() }
}

/// The tooltip state as JSON.
pub(crate) fn tip_json(t: &Tip) -> Value {
    let mut o = json!({"page": t.page, "visual": t.visual, "point": t.point, "target": t.target});
    if !t.points.is_null() {
        o["points"] = t.points.clone();
    }
    o
}

/// Values compared for state equality (`HashMap`s of plain data).
pub(crate) fn same(a: &Interactions, b: &Interactions) -> bool {
    a.drills == b.drills && a.through == b.through && a.tip == b.tip
}

/// Every drill state as JSON (`view.interactions`).
pub(crate) fn drills_json(m: &HashMap<(String, String), Vec<Drill>>) -> Vec<Value> {
    let mut out: Vec<Value> = m
        .iter()
        .flat_map(|((p, v), ds)| {
            ds.iter()
                .map(move |d| json!({"page": p, "visual": v, "drill": drill_json(d, false)}))
        })
        .collect();
    out.sort_by_key(|x| x.to_string());
    out
}

/// The drillthrough states as JSON.
pub(crate) fn through_json(m: &HashMap<String, Through>) -> Vec<Value> {
    let mut out: Vec<Value> = m
        .iter()
        .map(|(p, t)| {
            json!({"page": p, "source": {"page": t.source.0, "visual": t.source.1},
                   "values": t.values.iter().map(|(n, f)| json!({"name": n, "filter": f})).collect::<Vec<_>>(),
                   "point_filters": t.point.len(),
                   "kept_filters": t.context.len(),
                   "from_report": t.from.as_ref().map(|(r, p)| json!({"report": r, "page": p}))})
        })
        .collect();
    out.sort_by_key(|x| x.to_string());
    out
}

// ---------------------------------------------------------------------------------------------
// Bookmarks (G55)
//
// A bookmark captures a drilled visual's state in its container (public PBIR schema `bookmark`
// 2.1.0): `singleVisual.activeProjections` (the displayed levels' fields, by role: the
// `ProjectionState` "updated projections that are used by the visual"), a matrix's
// `singleVisual.expansionStates` when the reader expanded or collapsed members, and the values
// drilled into as `filters.byExpr` entries `{name, type: "Categorical", expression: <column>,
// filter, howCreated: 2}` (2 being `Drill` in the filter schema's `howCreated` order; the
// bookmark schema numbers it without naming it). Desktop 2.160.1151.0 saves a chart drilled
// into a value this way, the level drilled into listed in `activeProjections` with the shown
// one (docs/formats/pbir.md, "Bookmarks").
//
// The drill mode (a click drills into the point) is not part of a bookmark: Desktop saves none
// and applying one leaves the mode as it was, on or off (checked 2.160.1151.0, 2026-12-01).

/// The `howCreated` number of a drill filter in a bookmark (`Auto`, `User`, `Drill`… in order).
const BOOKMARK_DRILL: u64 = 2;

/// What a bookmark container holds of a visual's drill state.
pub(crate) struct Captured {
    /// `singleVisual.activeProjections`.
    pub active: Value,
    /// `singleVisual.expansionStates` (a matrix the reader expanded or collapsed).
    pub expansion: Option<Value>,
    /// `filters.byExpr` entries: the values drilled into.
    pub filters: Vec<Value>,
}

/// The drill state of visual `v` of `page` the session shows, as a bookmark holds it, both axes of a
/// matrix (`None`: not drilled by the reader).
pub(crate) fn capture(view: &Interactions, page: &str, v: &Visual) -> Option<Captured> {
    let ds = view.drills.get(&(page.to_string(), v.name.clone()))?;
    if ds.is_empty() {
        return None;
    }
    let mut shown = v.clone();
    for d in ds {
        apply(&mut shown, d);
    }
    let mut active = Map::new();
    let mut names: Vec<String> = Vec::new();
    for d in ds {
        let fields: Vec<Value> = projections(&shown, &d.hier.role)?
            .iter()
            .filter(|p| p.get("active").and_then(Value::as_bool) == Some(true))
            .filter_map(|p| p.get("field").cloned())
            .collect();
        active.insert(d.hier.role.clone(), Value::Array(fields));
    }
    let expansion = if ds.iter().any(|d| d.hier.matrix && d.exp.is_some()) {
        shown.visual_extra.get("expansionStates").cloned()
    } else {
        None
    };
    let drilled = ds.iter().flat_map(|d| {
        drill_containers(d, DRILL)
            .into_iter()
            .map(|f| (d.hier.role.clone(), f))
    });
    let filters = drilled
        .map(|(role, f)| {
            let mut name = f
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if names.contains(&name) {
                name = format!("{DRILL}-{role}-{}", names.len());
            }
            names.push(name.clone());
            json!({"name": name, "type": "Categorical", "expression": f.get("field"),
                   "filter": f.get("filter"), "howCreated": BOOKMARK_DRILL})
        })
        .collect();
    Some(Captured {
        active: Value::Object(active),
        expansion,
        filters,
    })
}

/// The drill state bookmark container `c` holds for `v` (hierarchy `hier`), `None` when it holds
/// none or the stored state.
fn from_container(v: &Visual, hier: &Hier, c: &Value) -> Option<Drill> {
    let active = c
        .pointer("/singleVisual/activeProjections")
        .and_then(Value::as_object);
    let expansion = c
        .pointer("/singleVisual/expansionStates")
        .filter(|x| x.is_array());
    let drilled: Vec<&Value> = c
        .pointer("/filters/byExpr")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_LEVELS)
        .filter(|f| f.get("howCreated").and_then(Value::as_u64) == Some(BOOKMARK_DRILL))
        .collect();
    if active.is_none() && expansion.is_none() && drilled.is_empty() {
        return None;
    }
    let mut shown = v.clone();
    let raw = shown.visual_extra.get("query");
    if bicraft_report::query::derive(raw) != shown.fields
        && let Some(q) = bicraft_report::query::regenerate(raw, &shown.fields)
    {
        shown.visual_extra.insert("query".into(), q);
    }
    // the displayed levels
    let list = active
        .and_then(|a| a.iter().find(|(k, _)| k.eq_ignore_ascii_case(&hier.role)))
        .and_then(|(_, l)| l.as_array());
    if let Some(list) = list {
        let want: Vec<FieldRef> = list
            .iter()
            .take(MAX_LEVELS)
            .map(|f| bicraft_report::query::field_ref(Some(f)))
            .collect();
        if let Some(ps) = shown
            .visual_extra
            .get_mut("query")
            .and_then(|q| q.get_mut("queryState"))
            .and_then(Value::as_object_mut)
            .and_then(|s| {
                s.iter_mut()
                    .find(|(k, _)| k.eq_ignore_ascii_case(&hier.role))
                    .map(|(_, r)| r)
            })
            .and_then(|r| r.get_mut("projections"))
            .and_then(Value::as_array_mut)
        {
            for p in ps.iter_mut() {
                let f = bicraft_report::query::field_ref(p.get("field"));
                let on = want.iter().any(|w| crate::refs::same_field(w, &f));
                if let Some(o) = p.as_object_mut() {
                    o.insert("active".into(), json!(on));
                }
            }
        }
    }
    // the values drilled into
    if let Some(fl) = filters_mut(&mut shown.filter_config) {
        fl.retain(|f| f.get("howCreated").and_then(Value::as_str) != Some("Drill"));
        for (i, f) in drilled.iter().enumerate() {
            fl.push(json!({
                "name": f.get("name").and_then(Value::as_str).map_or_else(|| format!("{DRILL}-{i}"), str::to_string),
                "field": f.get("expression"),
                "type": "Categorical",
                "filter": f.get("filter"),
                "howCreated": "Drill",
            }));
        }
    }
    let mut d = stored(&shown, hier);
    if hier.matrix
        && let Some(e) = expansion
    {
        shown.visual_extra.insert("expansionStates".into(), e.clone());
        let n = d.bottom.saturating_sub(d.top).saturating_add(1);
        let mine = crate::preview::matrix_expansion(&shown, &hier.role, n);
        if mine.is_some() && mine != crate::preview::matrix_expansion(v, &hier.role, n) {
            d.exp = mine.map(|(open, toggled)| MExp {
                open,
                toggled,
                hidden: 0,
            });
        }
    }
    (d != stored(v, hier)).then_some(d)
}

/// Restores the drill states a bookmark's containers hold on `page` into `view`, for
/// `visuals`; a visual whose container holds none goes back to its stored state. True when the
/// view changed.
pub(crate) fn restore<'a>(
    view: &mut Interactions,
    model: Option<&SemanticModel>,
    page: &Page,
    containers: Option<&Map<String, Value>>,
    visuals: impl Iterator<Item = &'a Visual>,
) -> bool {
    let mut changed = false;
    for v in visuals {
        let key = (page.name.clone(), v.name.clone());
        let c = containers.and_then(|m| m.get(&v.name));
        let mut hiers: Vec<Hier> = Vec::new();
        let roles = c
            .and_then(|c| c.pointer("/singleVisual/activeProjections"))
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|a| a.keys().map(String::as_str))
            .take(MAX_LEVELS)
            .filter_map(|r| hierarchy(model, v, Some(r)));
        for h in roles {
            if !hiers.iter().any(|x| x.role.eq_ignore_ascii_case(&h.role)) {
                hiers.push(h);
            }
        }
        if hiers.is_empty() {
            hiers.extend(hierarchy(model, v, None));
        }
        let mut want: Vec<Drill> = hiers.iter().filter_map(|h| from_container(v, h, c?)).collect();
        let before = view.drills.get(&key).cloned();
        // the drill mode stays as it was (Desktop's bookmarks do not hold it), on the axis it was on
        let on = before.iter().flatten().find(|d| d.mode).map(|d| &d.hier.role);
        if let Some(role) = on {
            let same = |d: &Drill| d.hier.role.eq_ignore_ascii_case(role);
            if !want.iter().any(same)
                && let Some(h) = hierarchy(model, v, Some(role))
            {
                want.push(stored(v, &h));
            }
            want.iter_mut().for_each(|d| d.mode = same(d));
        }
        if want.is_empty() {
            view.drills.remove(&key);
        } else {
            view.drills.insert(key.clone(), want);
        }
        changed |= view.drills.get(&key) != before.as_ref();
    }
    changed
}

#[cfg(test)]
mod destinations_tests {
    use serde_json::json;

    use super::KINDS_READ;
    use crate::Session;

    /// A snapshot reads what kind each page is once, not once per visual: with every page read for
    /// every visual, twice the pages cost four times the work.
    #[test]
    fn a_snapshot_reads_the_pages_kinds_in_proportion_to_the_pages() {
        let read = |pages: usize| {
            let names: Vec<String> = (0..pages).map(|p| format!("P{p}")).collect();
            let mut s = Session::new();
            let mut run = |id: &str, p| s.execute(id, &p).unwrap();
            run("model.new", json!({"name": "M"}));
            run("table.add", json!({"name": "T"}));
            run(
                "column.add",
                json!({"table": "T", "name": "C", "data_type": "string"}),
            );
            run("report.new", json!({"pages": names}));
            for n in &names {
                for _ in 0..3 {
                    run(
                        "visual.add",
                        json!({"page": n, "visual_type": "tableEx", "x": 0, "y": 0, "width": 9, "height": 9,
                            "fields": [{"role": "Values", "field": "T[C]"}]}),
                    );
                }
            }
            run(
                "page.set_type",
                json!({"page": "P1", "type": "drillthrough", "fields": ["T[C]"]}),
            );
            run(
                "page.set_type",
                json!({"page": "P2", "type": "tooltip", "fields": ["T[C]"]}),
            );
            let before = KINDS_READ.with(std::cell::Cell::get);
            let snap = s.snapshot();
            let led = &snap["report"]["pages"][0]["visuals"][0]["interaction"];
            assert_eq!(led["drillthrough"][0]["label"], json!("P1"), "{led}");
            assert_eq!(led["tooltip_page"], snap["report"]["pages"][2]["name"]);
            KINDS_READ.with(std::cell::Cell::get) - before
        };
        let (small, large) = (read(5), read(20));
        assert!(
            large <= 5 * small,
            "{small} kinds read, then {large} for four times the pages"
        );
    }
}
