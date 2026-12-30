//! The format of each value a visual shows (`data.formats`, [`super`]): a measure's dynamic
//! format string and the format string expression of the calculation item applied, evaluated in
//! the filter context of the value's own cell, total or subtotal.
//! Role: evaluate format-string
//!
//! Power BI's page on dynamic format strings
//! (learn.microsoft.com/power-bi/create-reports/desktop-dynamic-format-strings) and the one on
//! calculation groups (learn.microsoft.com/analysis-services/tabular-models/calculation-groups)
//! describe both. The values are evaluated first, by whichever path answers the visual, and are
//! left as they are; only the rows given (a window's, the snapshot's) are formatted:
//!
//! - an expression that reads nothing but `SELECTEDMEASURE()` and constants (`IF(SELECTEDMEASURE()
//!   < 1000000, …)`) is evaluated on the value shown, once per different value: no data is read;
//! - any other one, and every one under a calculation group whose items set formats, is evaluated
//!   in the cell's filter context ([`Engine::format_of`]).
//!
//! Each column also has its format in the visual's own filter context (`total`): that of its total
//! row, and what the renderer writes on an axis when the values' formats agree with it.
//!
//! A format that cannot be evaluated leaves its value in the measure's static format, and
//! `data.formats_reason` says why. A visual whose measures have no such format costs a look at
//! the model's measures.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use bicraft_dax::ast::Expr;
use bicraft_model::SemanticModel;
use bicraft_report::{FieldRef, Visual};
use serde_json::{Map, Value, json};

use super::super::filters::{self, Applied, Operand};
use super::super::{Ctx, PreviewLimits, State, cell_json, field_params, matrix, normalized, out_json, plan};
use super::batch::callers::Item;
use super::{ColId, Combos, Engine, Env, FCtx, Fail, MeasureDef, Scope, V, currency, storage};
use crate::Session;

/// Longest format string kept, in characters (what the renderer reads of one).
const MAX_FORMAT: usize = 200;
/// Deepest format string expression looked into for what it reads.
const MAX_DEPTH: usize = 64;

/// Whether measure `m` has a dynamic format string.
fn has_definition(m: &bicraft_model::Measure) -> bool {
    m.extra.contains_key(crate::model_props::FORMAT_STRING_DEFINITION)
}

fn find_measure<'m>(model: &'m SemanticModel, table: &str, name: &str) -> Option<&'m bicraft_model::Measure> {
    let named = |t: &'m bicraft_model::Table| t.measures.iter().find(|m| m.name.eq_ignore_ascii_case(name));
    model
        .tables
        .iter()
        .filter(|t| t.name.eq_ignore_ascii_case(table))
        .find_map(named)
        .or_else(|| model.tables.iter().find_map(named))
}

/// Whether a calculation group formats the measures while nothing is selected in it.
fn formats_unfiltered(model: &SemanticModel) -> bool {
    model.tables.iter().any(|t| {
        t.extra
            .get("calculationGroup")
            .and_then(|g| g.get("noSelectionExpression"))
            .is_some_and(|x| x.get(crate::model_props::FORMAT_STRING_DEFINITION).is_some())
    })
}

/// The calculation group tables of `model` one of whose items, or whose expression for several,
/// sets a format.
fn formatting_groups(model: &SemanticModel) -> Vec<&str> {
    model
        .tables
        .iter()
        .filter(|t| {
            let Some(g) = t.extra.get("calculationGroup") else {
                return false;
            };
            let sets = |i: &Value| i.get(crate::model_props::FORMAT_STRING_DEFINITION).is_some();
            g.get("calculationItems")
                .and_then(Value::as_array)
                .is_some_and(|items| items.iter().any(sets))
                || g.get("multipleOrEmptySelectionExpression").is_some_and(sets)
        })
        .map(|t| t.name.as_str())
        .collect()
}

/// Whether `v`, or a filter on it, reads a column of one of the tables `names`.
fn reads_table(v: &Visual, applied: &Applied, names: &[&str]) -> bool {
    let named = |t: &str| names.iter().any(|n| n.eq_ignore_ascii_case(t));
    v.fields
        .iter()
        .any(|b| matches!(&b.field, FieldRef::Column { table, .. } if named(table)))
        || applied.items.iter().any(|it| match it {
            filters::Item::Cond(c) => c
                .operands()
                .into_iter()
                .any(|o| matches!(o, Operand::Col { table, .. } if named(table))),
            filters::Item::TopN(t) => named(&t.table),
        })
}

/// The format string expression of definition `d`, the model's functions it calls expanded.
pub(in super::super) fn definition_text(model: &SemanticModel, d: &Value) -> Option<String> {
    let text = super::calc::expression_text(d.get("expression")?)?;
    Some(crate::udf::expand_calls(model, &text).into_owned())
}

/// Whether format string expression `text` reads nothing but the measure's value ([`by_value`]).
pub(in super::super) fn reads_value_only(text: &str) -> bool {
    let (e, _) = bicraft_dax::parse_expression(text);
    e.is_some_and(|e| by_value(&e, &mut Vec::new(), 0))
}

/// Whether `e` gives the same answer wherever `SELECTEDMEASURE()` has the same value: it reads
/// that value, constants and its own variables through pure functions only.
fn by_value(e: &Expr, vars: &mut Vec<String>, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    let d = depth.saturating_add(1);
    match e {
        Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => true,
        Expr::Name { name, .. } => vars.iter().any(|v| v.eq_ignore_ascii_case(name)),
        Expr::Unary { operand, .. } => by_value(operand, vars, d),
        Expr::Binary { lhs, rhs, .. } => by_value(lhs, vars, d) && by_value(rhs, vars, d),
        Expr::Chain { operands, .. } => operands.iter().all(|x| by_value(x, vars, d)),
        Expr::Var { bindings, body, .. } => {
            let before = vars.len();
            let mut pure = true;
            for b in bindings {
                pure = pure && by_value(&b.value, vars, d);
                vars.push(b.name.clone());
            }
            let pure = pure && by_value(body, vars, d);
            vars.truncate(before);
            pure
        }
        Expr::Call { name, args, .. } => {
            let up = name.to_ascii_uppercase();
            match up.as_str() {
                "SELECTEDMEASURE" | "SELECTEDMEASURENAME" => args.iter().flatten().next().is_none(),
                _ => {
                    storage::pure_function(&up, args.len())
                        && args.iter().flatten().all(|a| by_value(a, vars, d))
                }
            }
        }
        Expr::Column { .. } | Expr::TableCtor { .. } | Expr::Tuple { .. } => false,
    }
}

/// Format string `f` as every reader of one here takes it: its quoted text between double quotes
/// ([`literal_quotes`]) and its scaling commas before the decimal point (`0.0,,` as `0,,.0`).
fn readable(f: &str) -> String {
    let f: String = literal_quotes(f).chars().take(MAX_FORMAT).collect();
    bicraft_render::scale_commas(&f)
}

/// Power BI's page writes literal text between single quotes in a format string (`'5.0 s'`):
/// the same text between double quotes, as every reader of a format string here takes it. A
/// quote without its pair, and one inside double quotes or after a backslash, is kept.
fn literal_quotes(f: &str) -> String {
    if !f.contains('\'') {
        return f.to_string();
    }
    let chars: Vec<char> = f.chars().collect();
    let mut out = String::with_capacity(f.len());
    let (mut i, mut quoted) = (0usize, false);
    while let Some(&c) = chars.get(i) {
        i = i.saturating_add(1);
        match c {
            '\\' if !quoted => {
                out.push(c);
                if let Some(&n) = chars.get(i) {
                    out.push(n);
                    i = i.saturating_add(1);
                }
                continue;
            }
            '"' => quoted = !quoted,
            '\'' if !quoted => {
                let rest = chars.get(i..).unwrap_or_default();
                if let Some(end) = rest.iter().position(|x| *x == '\'')
                    && let Some(text) = rest.get(..end)
                    && !text.contains(&'"')
                {
                    out.push('"');
                    out.extend(text);
                    out.push('"');
                    i = i.saturating_add(end).saturating_add(1);
                    continue;
                }
            }
            _ => {}
        }
        out.push(c);
    }
    out
}

/// The different format strings of a visual, each written once.
#[derive(Default)]
struct Texts {
    list: Vec<String>,
    at: HashMap<String, usize>,
}

impl Texts {
    fn index(&mut self, f: String) -> usize {
        if let Some(i) = self.at.get(&f) {
            return *i;
        }
        let i = self.list.len();
        self.list.push(f.clone());
        self.at.insert(f, i);
        i
    }
}

/// A measure of the visual whose values have formats to evaluate.
struct Wanted {
    /// Its place among the data's columns.
    at: usize,
    def: Rc<MeasureDef>,
    /// The expression evaluated on the value alone ([`by_value`]).
    alone: Option<Expr>,
    /// The formats evaluated on a value, by the value as JSON.
    known: HashMap<String, Option<usize>>,
    /// The same, as the plan by blocks gave them.
    of_values: HashMap<String, Result<V, Fail>>,
    /// Those the plan by blocks gave: of the rows of each part, and in the visual's own filter context.
    planned: HashMap<(usize, usize), Result<V, Fail>>,
    whole: Option<Result<V, Fail>>,
}

/// Whether the value `x` is one that a format writes.
fn formatted(x: &Value) -> bool {
    match x {
        Value::Number(_) | Value::Bool(_) => true,
        Value::String(t) => super::super::filters::parse_as_of(t).is_ok(),
        _ => false,
    }
}

/// The name of the value a format is evaluated on, in the plan by blocks.
const SELECTED: &str = "\u{1}selected";

/// `e` with the column [`SELECTED`] in the place of `SELECTEDMEASURE()`, and `name` in that of its name.
fn on_value(e: &mut Expr, name: &str, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    let d = depth.saturating_add(1);
    if let Expr::Call { name: up, span, .. } = e {
        let span = *span;
        if up.eq_ignore_ascii_case("SELECTEDMEASURE") {
            *e = Expr::Column {
                table: None,
                table_span: None,
                name: SELECTED.to_string(),
                variation: None,
                span,
            };
            return;
        }
        if up.eq_ignore_ascii_case("SELECTEDMEASURENAME") {
            *e = Expr::Str {
                value: name.to_string(),
                span,
            };
            return;
        }
    }
    match e {
        Expr::Unary { operand, .. } => on_value(operand, name, d),
        Expr::Binary { lhs, rhs, .. } => {
            on_value(lhs, name, d);
            on_value(rhs, name, d);
        }
        Expr::Chain { operands: es, .. }
        | Expr::TableCtor { rows: es, .. }
        | Expr::Tuple { items: es, .. } => {
            es.iter_mut().for_each(|x| on_value(x, name, d));
        }
        Expr::Var { bindings, body, .. } => {
            bindings.iter_mut().for_each(|b| on_value(&mut b.value, name, d));
            on_value(body, name, d);
        }
        Expr::Call { args, .. } => args.iter_mut().flatten().for_each(|x| on_value(x, name, d)),
        _ => {}
    }
}

/// Asks the plan by blocks for every format at once: for each part, those of its cells; for each measure whose format
/// is evaluated on its value alone, those of its different values. What it leaves is evaluated one by one.
fn plan_formats(
    eng: &mut Engine<'_, '_>,
    base: &FCtx,
    parts: &[Part<'_>],
    wanted: &mut [Wanted],
    codes: &mut Codes,
) {
    if !super::batch::on() {
        return;
    }
    let value = |w: &Wanted, row: &Value| row.get(w.at).filter(|x| formatted(x)).cloned();
    for w in wanted.iter_mut().filter(|w| w.alone.is_some()) {
        let mut met: Vec<(String, V)> = Vec::new();
        let mut there: HashSet<String> = HashSet::new();
        for x in parts.iter().flat_map(|p| &p.rows).filter_map(|row| value(w, row)) {
            let v = match &x {
                Value::Number(n) => n.as_f64().map(V::Num),
                Value::Bool(b) => Some(V::Bool(*b)),
                _ => None,
            };
            if let Some(v) = v
                && there.insert(x.to_string())
            {
                met.push((x.to_string(), v));
            }
        }
        let Some(mut e) = w.alone.clone().filter(|_| !met.is_empty()) else {
            continue;
        };
        on_value(&mut e, &w.def.name, 0);
        let (keys, of): (Vec<String>, Vec<V>) = met.into_iter().unzip();
        if let Some(Ok(made)) = eng.values_by_plan(&e, SELECTED, of) {
            let made = made.into_iter().map(|v| v.map_err(|e| Fail::clone(&e)));
            w.of_values = keys.into_iter().zip(made).collect();
        }
    }
    // (a text that writes a date is formatted in its cell)
    let in_cell = |w: &Wanted, row: &Value| match value(w, row) {
        Some(Value::String(_)) => true,
        Some(_) => w.alone.is_none(),
        None => false,
    };
    for (k, p) in parts.iter().enumerate() {
        let of: Vec<usize> = (0..wanted.len())
            .filter(|i| {
                wanted
                    .get(*i)
                    .is_some_and(|w| p.rows.iter().any(|r| in_cell(w, r)))
            })
            .collect();
        let items: Vec<Item> = (of.iter())
            .filter_map(|i| Some(Item::Format(Rc::clone(&wanted.get(*i)?.def))))
            .collect();
        if items.is_empty() {
            continue;
        }
        let (mut cells, mut rows) = (Combos::new(p.kept.len()), Vec::new());
        for (r, row) in p.rows.iter().enumerate() {
            if !wanted.iter().any(|w| in_cell(w, row)) {
                continue;
            }
            let own = p
                .kept
                .iter()
                .map(|(i, c)| codes.of(eng, *c, row.get(*i).unwrap_or(&Value::Null)));
            // (one whose values are not found is told so where its format is asked for)
            if let Ok(own) = own.collect::<Result<Vec<u32>, Fail>>() {
                cells.push(&own);
                rows.push(r);
            }
        }
        let groups: Vec<ColId> = p.kept.iter().map(|(_, c)| *c).collect();
        let Some(Ok(made)) = eng.cells_by_plan(&items, base, &groups, &cells) else {
            continue;
        };
        for (i, made) in of.into_iter().zip(made) {
            if let Some(w) = wanted.get_mut(i) {
                let made = made.into_iter().map(|v| v.map_err(|e| Fail::clone(&e)));
                w.planned.extend(rows.iter().map(|r| (k, *r)).zip(made));
            }
        }
    }
    // the format of an axis, where no part is of the visual's own filter context
    if parts.iter().any(|p| p.kept.is_empty()) {
        return;
    }
    let mut one = Combos::new(0);
    one.push(&[]);
    let items: Vec<Item> = wanted.iter().map(|w| Item::Format(Rc::clone(&w.def))).collect();
    if let Some(Ok(made)) = eng.cells_by_plan(&items, base, &[], &one) {
        for (w, made) in wanted.iter_mut().zip(made) {
            w.whole = made.into_iter().next().map(|v| v.map_err(|e| Fail::clone(&e)));
        }
    }
}

/// The rows of one part of the data and the grouping fields that place each: (field, column).
struct Part<'d> {
    rows: Vec<&'d Value>,
    kept: Vec<(usize, ColId)>,
}

/// Adds `formats` (and `formats_reason`) to the data `d` of visual `v`, evaluated under
/// `applied`. The columns of `d` line up with `v`'s fields.
pub(in super::super) fn add(
    s: &Session,
    st: &mut State,
    v: &Visual,
    applied: &Applied,
    limits: &PreviewLimits,
    d: &mut Value,
) {
    // read with the values, from the groups a DirectQuery source sent
    if let Some(o) = d.as_object_mut()
        && o.remove(super::super::dq::FORMATS_DONE).is_some()
    {
        return;
    }
    let over = st.dq_model.clone();
    let Some(model) = over.as_deref().or(s.model.as_ref()) else {
        return;
    };
    let measures = |v: &Visual| {
        v.fields.iter().any(|b| {
            matches!(&b.field, FieldRef::Measure { table, measure }
                if find_measure(model, table, measure).is_some_and(has_definition))
        })
    };
    if d.get("status").and_then(Value::as_str) != Some("ok") {
        return;
    }
    // a field parameter's binding becomes the fields its slicer chooses, a hierarchy's level its
    // column, as they were when the values were evaluated
    let expanded = field_params::expand(model, v, applied);
    let (v, applied) = expanded.as_ref().map_or((v, applied), |(v, a)| (v, a));
    let groups = formatting_groups(model);
    let unfiltered = formats_unfiltered(model);
    if !measures(v) && groups.is_empty() && !unfiltered {
        return;
    }
    let normal = normalized(model, v);
    let v = normal.as_ref().unwrap_or(v);
    let in_group = unfiltered || (!groups.is_empty() && reads_table(v, applied, &groups));
    if !measures(v) && !in_group {
        return;
    }
    let mut ctx = Ctx { s, st, model, limits };
    let mut why: Vec<String> = Vec::new();
    if v.visual_type
        .as_deref()
        .is_some_and(|t| bicraft_visuals::visual(t).is_none() && crate::builtin_visuals::find(t).is_none())
    {
        why.push("a custom visual draws its values in the measure's static format".into());
    }
    let formats = evaluate(&mut ctx, v, applied, in_group, d, &mut why);
    let Some(o) = d.as_object_mut() else {
        return;
    };
    if let Some(f) = formats {
        o.insert("formats".into(), f);
    }
    why.dedup();
    if !why.is_empty() {
        let text: String = why.join("; ").chars().take(1000).collect();
        o.insert("formats_reason".into(), json!(text));
    }
}

/// `data.formats` of `d`; `None` when no value has a format of its own.
fn evaluate(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    applied: &Applied,
    in_group: bool,
    d: &Value,
    why: &mut Vec<String>,
) -> Option<Value> {
    let columns = d.get("columns").and_then(Value::as_array)?;
    if columns.len() != v.fields.len() {
        why.push("the data's columns could not be matched to the visual's fields".into());
        return None;
    }
    let mut eng = Engine::of_visual(ctx);
    let mut wanted = Vec::new();
    for (at, (b, c)) in v.fields.iter().zip(columns).enumerate() {
        let FieldRef::Measure { table, measure } = &b.field else {
            continue;
        };
        // a percentage of the totals, and the visual's own format for the field, keep theirs
        if b.show_as.is_some() || c.get("visual_format") == Some(&json!(true)) {
            continue;
        }
        let defined = find_measure(eng.model, table, measure).is_some_and(has_definition);
        if !defined && !in_group {
            continue;
        }
        let Some(def) = eng
            .measure_def(Some(table), measure)
            .or_else(|| eng.measure_def(None, measure))
        else {
            continue;
        };
        if defined && def.format_expr.is_none() {
            why.push(format!(
                "the format string expression of [{measure}] does not parse"
            ));
            continue;
        }
        let alone = def
            .format_expr
            .clone()
            .filter(|e| !in_group && by_value(e, &mut Vec::new(), 0));
        wanted.push(Wanted {
            at,
            def,
            alone,
            known: HashMap::new(),
            of_values: HashMap::new(),
            planned: HashMap::new(),
            whole: None,
        });
    }
    if wanted.is_empty() {
        return None;
    }
    let tree = d.get("decomp");
    let parts = match tree {
        Some(t) => tree_parts(&eng, v, d, t),
        None => parts(&eng, v, d),
    };
    // the part whose first row is in the visual's own filter context: a total's, a card's
    let whole = parts.iter().position(|p| p.kept.is_empty());
    // the visual's filters, for the formats that read their cell's context
    let by_context = wanted.iter().any(|w| w.alone.is_none());
    let base = if !by_context && whole.is_some() {
        FCtx::default()
    } else {
        match eng.outer_ctx(&plan(applied).items) {
            Ok(fc) => fc,
            Err(e) => {
                why.push(e.reason());
                return None;
            }
        }
    };
    let mut texts = Texts::default();
    let mut codes = Codes::default();
    let mut out: Vec<Value> = Vec::new();
    plan_formats(&mut eng, &base, &parts, &mut wanted, &mut codes);
    for w in &mut wanted {
        let mut cells: Vec<Vec<Option<usize>>> = Vec::new();
        let mut failed = None;
        'parts: for (k, p) in parts.iter().enumerate() {
            let mut list = Vec::with_capacity(p.rows.len());
            for (r, row) in p.rows.iter().enumerate() {
                match w.format(&mut eng, &base, (p, k, r), row, &mut codes, &mut texts) {
                    Ok(f) => list.push(f),
                    Err(e) => {
                        failed = Some(e.reason());
                        break 'parts;
                    }
                }
            }
            cells.push(list);
        }
        if let Some(r) = failed {
            why.push(format!("the format of [{}]: {r}", w.def.name));
            continue;
        }
        if cells.iter().flatten().all(Option::is_none) {
            continue;
        }
        let total = match whole {
            Some(k) => cells.get(k).and_then(|t| t.first().copied().flatten()),
            None => match w.in_whole(&mut eng, &base) {
                Ok(f) => f.map(|t| texts.index(t)),
                Err(e) => {
                    why.push(format!("the format of [{}]'s axis: {}", w.def.name, e.reason()));
                    None
                }
            },
        };
        // a tree's root and levels are all rows
        if tree.is_some() {
            cells = vec![cells.concat()];
        }
        let mut cells = cells.into_iter();
        let mut o = Map::new();
        o.insert("c".into(), json!(w.at));
        o.insert("rows".into(), json!(cells.next().unwrap_or_default()));
        o.insert("total".into(), json!(total));
        if d.get("totals").is_some_and(Value::is_array) {
            cells.next();
        }
        let levels: Vec<_> = cells.collect();
        if !levels.is_empty() {
            o.insert("subtotals".into(), json!(levels));
        }
        out.push(Value::Object(o));
    }
    (!out.is_empty()).then(|| json!({"texts": texts.list, "columns": out}))
}

/// The parts of a decomposition tree's rows, as `preview_decomp.rs` writes them: the root, then each
/// level's members under the path selected above them, with the columns of the levels down to it.
fn tree_parts<'d>(eng: &Engine<'_, '_>, v: &Visual, d: &'d Value, tree: &'d Value) -> Vec<Part<'d>> {
    let list = |x: Option<&'d Value>| x.and_then(Value::as_array).into_iter().flatten();
    let mut rows = list(d.get("rows"));
    let mut out = vec![Part {
        rows: rows.next().into_iter().collect(),
        kept: Vec::new(),
    }];
    let mut kept = Vec::new();
    for l in list(tree.get("levels")) {
        let column = l
            .get("column")
            .and_then(Value::as_u64)
            .and_then(|c| usize::try_from(c).ok());
        if let Some(i) = column
            && let Some(FieldRef::Column { table, column }) = v.fields.get(i).map(|b| &b.field)
            && let Some(c) = eng.col_id(table, column)
        {
            kept.push((i, c));
        }
        out.push(Part {
            rows: rows.by_ref().take(list(l.get("nodes")).count()).collect(),
            kept: kept.clone(),
        });
    }
    out
}

/// The parts of `d`: its rows, its total row (when it has one), then its subtotal levels.
fn parts<'d>(eng: &Engine<'_, '_>, v: &Visual, d: &'d Value) -> Vec<Part<'d>> {
    let list = |x: Option<&'d Value>| -> Vec<&'d Value> {
        x.and_then(Value::as_array).into_iter().flatten().collect()
    };
    let column = |i: usize| match v.fields.get(i).map(|b| &b.field) {
        Some(FieldRef::Column { table, column }) => eng.col_id(table, column).map(|c| (i, c)),
        _ => None,
    };
    let is_group: Vec<bool> = v
        .fields
        .iter()
        .map(|b| matches!(b.field, FieldRef::Column { .. }))
        .collect();
    let mut out = vec![Part {
        rows: list(d.get("rows")),
        kept: (0..v.fields.len()).filter_map(column).collect(),
    }];
    if let Some(t) = d.get("totals").filter(|t| t.is_array()) {
        out.push(Part {
            rows: vec![t],
            kept: Vec::new(),
        });
    }
    // a matrix's levels keep its first row and column fields, a Gantt's its first categories
    let gantt = v.visual_type.as_deref() == Some("ganttChart");
    let rows = matrix::group_fields(v, &is_group, if gantt { "Category" } else { "Rows" });
    let cols = matrix::group_fields(v, &is_group, "Columns");
    // a chart's keeps what its line, its column or its number is asked by
    let wider = super::super::wider::kept(eng.ctx, v, &is_group);
    for l in list(d.get("subtotals")) {
        let n = |k: &str| {
            l.get(k)
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(0)
        };
        out.push(Part {
            rows: list(l.get("data")),
            kept: match &wider {
                Some(kept) => kept.iter().copied().filter_map(column).collect(),
                None => rows
                    .iter()
                    .take(n("rows"))
                    .chain(cols.iter().take(n("columns")))
                    .copied()
                    .filter_map(column)
                    .collect(),
            },
        });
    }
    out
}

/// The stored code of each grouping value met, by column and the value as JSON.
#[derive(Default)]
struct Codes(HashMap<(ColId, String), u32>);

impl Codes {
    fn of(&mut self, eng: &mut Engine<'_, '_>, c: ColId, x: &Value) -> Result<u32, Fail> {
        let key = (c, x.to_string());
        if let Some(code) = self.0.get(&key) {
            return Ok(*code);
        }
        let mut forms = Vec::new();
        match x {
            Value::Null => forms.push(V::Blank),
            Value::Bool(b) => forms.push(V::Bool(*b)),
            Value::Number(n) => {
                if let Some(x) = n.as_f64() {
                    forms.push(V::Num(x));
                    forms.extend(currency::from_f64(x).map(V::Cur));
                }
            }
            Value::String(t) => {
                forms.push(V::Text(t.clone()));
                forms.extend(super::super::filters::parse_as_of(t).ok().map(V::Date));
            }
            Value::Array(_) | Value::Object(_) => {}
        }
        for f in forms {
            if let Some(code) = eng.code_of(c, &f)?
                && out_json(&eng.value_of_code(c, code)?.out()) == *x
            {
                self.0.insert(key, code);
                return Ok(code);
            }
        }
        // a value written shorter than it is stored (a time's fraction of a second)
        let d = eng.col(c)?;
        eng.tick(d.values.len())?;
        let found = d.values.cells().position(|y| cell_json(&y) == *x);
        match found.and_then(|i| u32::try_from(i).ok()) {
            Some(code) => {
                self.0.insert(key, code);
                Ok(code)
            }
            None => super::unsupported("a row's values were not found in the model"),
        }
    }
}

impl Wanted {
    /// The format of this measure's value in `row` of part `p`: its place in `texts`; `None` for
    /// a blank, a text, or a value whose format is the measure's static one.
    fn format(
        &mut self,
        eng: &mut Engine<'_, '_>,
        base: &FCtx,
        (p, part, at): (&Part<'_>, usize, usize),
        row: &Value,
        codes: &mut Codes,
        texts: &mut Texts,
    ) -> Result<Option<usize>, Fail> {
        let x = row.get(self.at).unwrap_or(&Value::Null);
        if !formatted(x) {
            return Ok(None);
        }
        if let Some(f) = self.planned.remove(&(part, at)) {
            return Ok(self.text(f?)?.map(|t| texts.index(t)));
        }
        if let (Some(e), Some(def)) = (&self.alone, self.standing_for(x)) {
            let key = x.to_string();
            if let Some(f) = self.known.get(&key) {
                return Ok(*f);
            }
            if let Some(f) = self.of_values.remove(&key) {
                let f = self.text(f?)?.map(|t| texts.index(t));
                self.known.insert(key, f);
                return Ok(f);
            }
            // no calculation item applies: SELECTEDMEASURE() is the value
            let env = Env::new();
            let fc = FCtx {
                applied: super::calc::Spent::every(eng.groups.len()),
                ..FCtx::default()
            };
            let scope = Scope {
                fc: &fc,
                rc: &[],
                env: &env,
                depth: 0,
                mdepth: 0,
            };
            eng.tick(1)?;
            let f = eng.with_selected(&def, e, &fc, &scope)?;
            let f = self.text(f)?.map(|t| texts.index(t));
            self.known.insert(key, f);
            Ok(f)
        } else {
            let mut fc = base.child();
            for (i, c) in &p.kept {
                let code = codes.of(eng, *c, row.get(*i).unwrap_or(&Value::Null))?;
                fc.filters.push(eng.codes_filter(*c, &[code])?);
            }
            Ok(self.in_context(eng, &fc)?.map(|t| texts.index(t)))
        }
    }

    /// The format of this measure in the visual's own filter context, `base`.
    fn in_whole(&mut self, eng: &mut Engine<'_, '_>, base: &FCtx) -> Result<Option<String>, Fail> {
        match self.whole.take() {
            Some(f) => self.text(f?),
            None => self.in_context(eng, base),
        }
    }

    /// The format of this measure in the filter context `fc`.
    fn in_context(&self, eng: &mut Engine<'_, '_>, fc: &FCtx) -> Result<Option<String>, Fail> {
        let env = Env::new();
        let scope = Scope {
            fc,
            rc: &[],
            env: &env,
            depth: 0,
            mdepth: 0,
        };
        eng.tick(1)?;
        let f = eng.format_of(&self.def, fc, &scope)?;
        self.text(f)
    }

    /// This measure with the number or truth value `x` as its expression.
    fn standing_for(&self, x: &Value) -> Option<Rc<MeasureDef>> {
        let text = match x {
            Value::Number(n) => format!("({})", n.as_f64()?),
            Value::Bool(true) => "TRUE()".to_string(),
            Value::Bool(false) => "FALSE()".to_string(),
            _ => return None,
        };
        let (e, _) = bicraft_dax::parse_expression(&text);
        Some(Rc::new(MeasureDef {
            name: self.def.name.clone(),
            expr: Some(e?),
            in_model: false,
            format: None,
            format_expr: None,
            active: std::cell::Cell::new(0),
            told: std::cell::Cell::new(None),
        }))
    }

    /// The format string `f`, `None` when it is blank or the measure's static one.
    fn text(&self, f: V) -> Result<Option<String>, Fail> {
        match f {
            V::Blank => Ok(None),
            V::Text(t) => {
                Ok(Some(readable(&t))
                    .filter(|t: &String| !t.is_empty() && self.def.format.as_ref() != Some(t)))
            }
            _ => super::unsupported("its expression gives no text"),
        }
    }
}
