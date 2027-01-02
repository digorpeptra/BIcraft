//! The part of a visual that a click in another visual lights up, where the groups it shows are not all of the click.
//!
//! Power BI's query of a highlighted visual has two values for each group, `[M]` and `CALCULATE([M], KEEPFILTERS(<the
//! click>))` (docs/dev/interaction-oracle.md, rule 11): the click is no filter of the visual, so it leaves out no group, and a
//! total of every sale, a constant or `[M] + 0` has a value of its own in a group that the click is not of. The visual is
//! evaluated here so, each of its values a measure of a copy of the model. Where a group outside the click has nothing to
//! show, and where the click is on no column of the tables it is grouped by, the visual under the click as a
//! filter says the same and is read as any other.
//! Role: evaluate visual measure

use std::sync::Arc;

use bicraft_model::{Measure, NameCase, SemanticModel};
use bicraft_report::{FieldRef, Visual};
use serde_json::Value;

use super::filters::{Applied, Cond, Item, Operand};
use super::{
    Ctx, PreviewLimits, State, compute_values, decomp, dq, field_params, general, normalized, records,
};
use super::{sparks, untotalled, viscalc};
use crate::Session;

/// What the names of the measures of the lit parts begin with.
const NAME: &str = "bicraft_lit_";

/// The data of the lit part of `v` under `applied`, each of its values under the click; `None`: the click may be one more
/// filter of it, or it is of a kind that is not evaluated so.
pub(super) fn compute(
    s: &Session,
    st: &mut State,
    v: &Visual,
    applied: &Applied,
    limits: &PreviewLimits,
) -> Option<Value> {
    if applied.lit.is_empty() {
        return None;
    }
    let over = st.dq_model.clone();
    let model = over.as_deref().or(s.model.as_ref())?;
    let normal = normalized(model, v);
    let v = normal.as_ref().unwrap_or(v);
    let click: Vec<&Cond> = applied
        .items
        .get(applied.lit.clone())?
        .iter()
        .map(|i| match i {
            Item::Cond(c) => Some(c),
            Item::TopN(_) => None,
        })
        .collect::<Option<_>>()?;
    // (calculations read the other values of the visual, a field parameter stands for other fields, a calculation item may ask
    // the name of the measure)
    let items = |t: &bicraft_model::Table| t.extra.get("calculationGroup").is_some();
    let other = model.tables.iter().any(items)
        || viscalc::split(v).is_some()
        || sparks::split(v).is_some()
        || v.fields.iter().any(|b| b.show_as.is_some())
        || field_params::expand(model, v, applied).is_some();
    // (a tree filters each of its levels by a measure on its own: as without the click)
    let filtered = || {
        applied.items.iter().any(
            |i| matches!(i, Item::Cond(c) if c.operands().iter().any(|o| !matches!(o, Operand::Col { .. }))),
        )
    };
    let tree = v.visual_type.as_deref() == Some("decompositionTreeVisual") && filtered();
    if other
        || !(tree || leaves_groups_out(s, st, model, v, &click, limits))
            && !made_one(s, st, model, (v, applied), &click, limits)
    {
        return None;
    }
    let mut under = applied.unlit();
    let mut root = None;
    if filtered() {
        // (the groups are those where the visual shows a value, lit or not: the values lit do not say which)
        let unlit = super::plan(&under);
        let mut ctx = Ctx { s, st, model, limits };
        let grouped = tree.then(|| decomp::grouped(v));
        let of = grouped.as_ref().unwrap_or(v);
        let kept = untotalled::by_groups_unlit(&mut ctx, of, &unlit, &unlit).ok()??;
        if tree {
            root = kept.values.is_empty().then_some(kept.items);
        } else if kept.values.is_empty() {
            under.items = kept.items;
        } else if untotalled::columned(v) {
            return None;
        }
    }
    let set: Vec<String> = click.into_iter().map(records::listed).collect::<Option<_>>()?;
    let set = format!("KEEPFILTERS({})", set.join("), KEEPFILTERS("));
    let mut copy = model.clone();
    let mut lit = v.clone();
    for (i, b) in lit.fields.iter_mut().enumerate() {
        let Some(of) = value_of(&b.field) else { continue };
        let (home, mut measure) = own(model, &b.field)?;
        measure.name = format!("{NAME}{i}");
        measure.expression = format!("CALCULATE({}, {set})", records::by_expr(&of).ok()?);
        b.field = FieldRef::Measure {
            table: home.clone(),
            measure: measure.name.clone(),
        };
        let table = copy.tables.iter_mut().find(|t| t.name.same_name(&home))?;
        table.measures.push(measure);
    }
    // (its order is that of the values lit, which are others: its rows are found by their groups)
    lit.visual_extra.remove("query");
    let mut own = dq::isolated(st);
    own.dq_measures = st.dq_model.is_none() || st.dq_measures;
    own.dq_model = Some(Arc::new(copy));
    own.dq_formats = st.dq_formats;
    own.lit = true;
    own.lit_root = root;
    own.whole = std::mem::take(&mut st.whole);
    own.trace = st.trace.take();
    let d = compute_values(s, &mut own, &lit, &under, limits);
    st.trace = own.trace.take();
    st.every = own.every.take();
    Some(d)
}

/// Whether a group of `v` outside the `click` may show a value under it: one of its columns is of a table that the click is on,
/// and some value does not need the rows that the click leaves.
fn leaves_groups_out(
    s: &Session,
    st: &mut State,
    model: &SemanticModel,
    v: &Visual,
    click: &[&Cond],
    limits: &PreviewLimits,
) -> bool {
    let clicked: Vec<FieldRef> = click
        .iter()
        .flat_map(|c| c.operands())
        .map(super::operand_field)
        .collect();
    let table = |f: &FieldRef| match f {
        FieldRef::Column { table, .. } => Some(table.to_lowercase()),
        _ => None,
    };
    let on: Vec<String> = clicked.iter().filter_map(table).collect();
    let grouped = v.fields.iter().filter_map(|b| table(&b.field));
    let meets = grouped.into_iter().any(|t| on.contains(&t));
    let values = v.fields.iter().any(|b| value_of(&b.field).is_some());
    let mut ctx = Ctx { s, st, model, limits };
    // (a measure that reads the members of a column again puts one in the place of the pairs clicked: what these leave out may
    // have a value then)
    let pairs = click.iter().any(|c| c.operands().len() > 1);
    meets && values && !general::adds::blank_outside(&mut ctx, v, &clicked, pairs)
}

/// Whether the `click`, as a filter of the visual `v`, would be one with another of its filters ([`general::adds::made_one`]).
fn made_one(
    s: &Session,
    st: &mut State,
    model: &SemanticModel,
    (v, applied): (&Visual, &Applied),
    click: &[&Cond],
    limits: &PreviewLimits,
) -> bool {
    let fields = |c: &Cond| {
        c.operands()
            .into_iter()
            .map(super::operand_field)
            .collect::<Vec<_>>()
    };
    let clicked: Vec<FieldRef> = click.iter().flat_map(|c| fields(c)).collect();
    let pairs = click.iter().any(|c| c.operands().len() > 1);
    let of = |(i, item): (usize, &Item)| match item {
        Item::Cond(c) if !applied.lit.contains(&i) => fields(c),
        _ => Vec::new(),
    };
    let others: Vec<FieldRef> = applied.items.iter().enumerate().flat_map(of).collect();
    let mut ctx = Ctx { s, st, model, limits };
    general::adds::made_one(&mut ctx, v, (&clicked, pairs), &others)
}

/// The measure or the aggregation `f`; `None`: a column.
fn value_of(f: &FieldRef) -> Option<Operand> {
    match f {
        FieldRef::Measure { table, measure } => Some(Operand::Measure {
            table: table.clone(),
            name: measure.clone(),
        }),
        FieldRef::Aggregation {
            table,
            column,
            function,
        } => Some(Operand::Agg {
            table: table.clone(),
            column: column.clone(),
            function: function.clone(),
        }),
        _ => None,
    }
}

/// The measure that `f` is, or a new one for an aggregation, and the table it is of.
fn own(model: &SemanticModel, f: &FieldRef) -> Option<(String, Measure)> {
    match f {
        FieldRef::Measure { table, measure } => {
            let of = |t: &&bicraft_model::Table| t.measures.iter().any(|m| m.name.same_name(measure));
            let named = model.tables.iter().find(|t| t.name.same_name(table)).filter(of);
            let home = named.or_else(|| model.tables.iter().find(of))?;
            let m = home.measures.iter().find(|m| m.name.same_name(measure))?;
            Some((home.name.clone(), m.clone()))
        }
        FieldRef::Aggregation { table, .. } => {
            let home = model.tables.iter().find(|t| t.name.same_name(table))?;
            Some((home.name.clone(), Measure::default()))
        }
        _ => None,
    }
}
