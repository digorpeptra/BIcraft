//! The totals and subtotals of a table or a matrix that could not be computed, for want of time or of memory,
//! or because nothing computes them (docs/dev/render.md "A total that is not there").
//!
//! The renderer and the page add up the rows in the place of a total that is not there. That is the total
//! where the value is a sum or a count of rows, over groups that share none, all of them there; anywhere else (an
//! average, a distinct count, a ratio) it is a figure that nothing computes. Each column of such a value names the
//! levels it has no total at, as `data.subtotals` counts them: `total_missing: [[rows, columns], …]`, `[0, 0]`
//! the grand total. What shows the visual writes there that the total was not computed.
//! Role: infer visual measure

use std::collections::HashSet;

use bicraft_report::{FieldBinding, FieldRef, Visual};
use bicraft_vertipaq::CellValue;
use serde_json::{Map, Value, json};

use super::columns::ColumnRows;
use super::filters::{Cond, Item, Operand, Val};
use super::{Ctx, Fail, Grid, Out, Plan, Query, general, is_matrix, limit};

/// The key of a column of a visual's data that names the levels without its total.
pub(crate) const TOTAL_MISSING: &str = "total_missing";

/// The largest sum of rows that a double holds to the unit, and to a tenth of a thousandth.
const WHOLE: f64 = 9_007_199_254_740_992.0;
const FINE: f64 = 1e11;

/// A level of totals: the row fields and the column fields it keeps.
pub(super) type Level = (usize, usize);

/// Says in `o`, the data of `v` whose grouping fields are `is_group`, which values have no total at `levels`, those
/// that were not computed: all but the ones whose rows add up to it, `held` where every one of them is kept apart, else
/// those of `o`, there with none left out unless `part`. Gives whether there are any.
pub(super) fn mark(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    is_group: &[bool],
    o: &mut Map<String, Value>,
    levels: &[Level],
    (part, held): (bool, Option<&ColumnRows>),
) -> bool {
    if levels.is_empty() {
        return false;
    }
    let part = held.is_none() && (part || o.get("truncated").and_then(Value::as_bool) != Some(false));
    let fields: Vec<&FieldRef> = v.fields.iter().map(|b| &b.field).collect();
    let adding = match part {
        true => Vec::new(),
        false => general::adds::adding(ctx, &fields),
    };
    let rows = o.get("rows").and_then(Value::as_array);
    // (a NaN is written as a blank, and the rows add up to no total then)
    let nans = std::mem::take(&mut ctx.st.not_numbers);
    let adds = |i: usize| match (held, rows) {
        _ if nans.contains(&i) => false,
        (Some(held), _) => add_up((0..held.len()).map(|r| match held.out(r, i) {
            Out::Blank | Out::Cell(CellValue::Null) => Some(None),
            x => super::out_num(&x).map(Some),
        })),
        (None, Some(rows)) => add_up(rows.iter().map(|r| match r.get(i) {
            None | Some(Value::Null) => Some(None),
            Some(x) => x.as_f64().map(Some),
        })),
        (None, None) => false,
    };
    let missing: Vec<usize> = (0..fields.len())
        .filter(|i| is_group.get(*i) != Some(&true))
        .filter(|i| adding.get(*i) != Some(&true) || !adds(*i))
        .collect();
    ctx.st.not_numbers = nans;
    let columns = o.get_mut("columns").and_then(Value::as_array_mut);
    for c in columns.into_iter().flatten().enumerate() {
        if missing.contains(&c.0) {
            put(c.1, levels);
        }
    }
    !missing.is_empty()
}

/// Says that the visual calculations of `d` have no total at `levels` either.
pub(super) fn mark_calculations(d: &mut Value, levels: &[Level]) {
    let columns = d.get_mut("columns").and_then(Value::as_array_mut);
    for c in columns.into_iter().flatten().filter(|_| !levels.is_empty()) {
        if c.get("kind").and_then(Value::as_str) == Some("visual_calculation") {
            put(c, levels);
        }
    }
}

/// Most groups a total is filtered by ([`kept`]).
const MAX_KEPT: usize = limit(1_000_000, 50);

/// Why the totals of a visual whose measure filters keep more of them are not computed, or the visual where its rows need them.
pub(super) const MANY_KEPT: &str = "the filters on measures keep more groups than a total is filtered by, or groups that no column tells apart";

/// The groups of `grid`, what the measure filters of `v` leave of it, as a condition on its grouping columns. Power
/// BI's query filters the visual by these groups, its totals too: their total is not that of the groups left out.
pub(super) fn kept(v: &Visual, grid: &Grid) -> Option<Cond> {
    groups_of(v, grid, MAX_KEPT)
}

/// The groups of `grid` as a condition on its grouping columns, `most` of them.
fn groups_of(v: &Visual, grid: &Grid, most: usize) -> Option<Cond> {
    if grid.rows.len() > most || !matches!(grid.total, super::Total::All) {
        return None;
    }
    let mut at: Vec<usize> = Vec::new();
    let mut exprs: Vec<Operand> = Vec::new();
    for (i, b) in v.fields.iter().enumerate() {
        if grid.is_group.get(i) != Some(&true) {
            continue;
        }
        let FieldRef::Column { table, column } = &b.field else {
            return None;
        };
        let (table, column) = (table.clone(), column.clone());
        let by = Operand::Col { table, column };
        if !exprs.contains(&by) {
            exprs.push(by);
            at.push(i);
        }
    }
    let row = |r: &Vec<Out>| at.iter().map(|i| value(r.get(*i)?)).collect::<Option<Vec<Val>>>();
    let rows = grid.rows.iter().map(row).collect::<Option<Vec<_>>>()?;
    (!exprs.is_empty()).then_some(Cond::In { exprs, rows })
}

/// `plan` with the groups that its conditions on measures keep in the place of these, where the rows of `v` alone do not say
/// what they do (Power BI Desktop 2.161.851.0, G1130): in a matrix with columns they are on the groups of its rows, each of which
/// keeps all its cells or none; and what a measure goes back to by `ALLSELECTED` has them, in the rows as in the total.
/// `None`: they are applied to the rows, once evaluated.
pub(super) fn by_groups(ctx: &mut Ctx<'_>, v: &Visual, plan: &Plan) -> Result<Option<Plan>, Fail> {
    kept_groups(ctx, v, plan, false)
}

/// [`by_groups`] of the part of `v` that a click in another visual lights up, whose filters are those of `plan`: the query of a
/// highlight has the filters of the visual, and computes the part under what is lit inside them (docs/dev/interaction-oracle.md,
/// rule 11). So the conditions on measures keep the groups that they keep without it, those of `unlit`.
pub(super) fn by_groups_unlit(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    unlit: &Plan,
    plan: &Plan,
) -> Result<Option<Plan>, Fail> {
    let Some(made) = kept_groups(ctx, v, unlit, true)? else {
        // (one value without a group: it is lit where it is shown)
        return Ok(Some(Plan {
            items: plan.items.clone(),
            values: Vec::new(),
            lines: None,
            ignored: plan.ignored.clone(),
        }));
    };
    let lit = plan.items.iter().filter(|i| !unlit.items.contains(i)).cloned();
    Ok(Some(Plan {
        items: made.items.iter().cloned().chain(lit).collect(),
        ..made
    }))
}

/// The filters of `plan` with the groups that its conditions on measures keep in their place, found without the values of `v`;
/// `None`: where these say which (a matrix with columns).
pub(super) fn groups_alone(ctx: &mut Ctx<'_>, v: &Visual, plan: &Plan) -> Result<Option<Plan>, Fail> {
    if plan.values.is_empty() || across(v) {
        return Ok(None);
    }
    // (in a combo with a legend the values of its columns say which, too)
    let columned = columned(v);
    let mut of = v.clone();
    if !columned {
        of.visual_type = Some("tableEx".into());
    }
    let column = |b: &FieldBinding| matches!(b.field, FieldRef::Column { .. });
    of.fields.retain(|b| column(b) || columned && is_of(b, &["Y"]));
    let kept = kept_groups(ctx, &of, plan, true)?;
    Ok(kept.filter(|p| p.values.is_empty()))
}

/// [`by_groups`], whatever the rows say when `always`.
fn kept_groups(ctx: &mut Ctx<'_>, v: &Visual, plan: &Plan, always: bool) -> Result<Option<Plan>, Fail> {
    // (one value without a group is there or not: no group is left out beside it)
    let grouped = v
        .fields
        .iter()
        .any(|b| matches!(b.field, FieldRef::Column { .. }));
    if plan.values.is_empty() || !grouped {
        return Ok(None);
    }
    let across = across(v);
    let back = general::adds::goes_back(ctx, v);
    if !across && !back && !always {
        return Ok(None);
    }
    if across && hides(v, &plan.values) {
        return by_valued_cells(ctx, v, plan).map(Some);
    }
    let mut of = v.clone();
    if across {
        of.fields.retain(|b| !b.role.eq_ignore_ascii_case("Columns"));
    }
    let mut extra: Vec<FieldRef> = Vec::new();
    for o in plan.values.iter().flat_map(Cond::operands) {
        super::add_extra(&of, &mut extra, super::operand_field(o));
    }
    let q = Query {
        filters: &plan.items,
        extra: &extra,
        conditions: true,
        counted: extra.len(),
    };
    ctx.st.as_columns = super::columns::AsColumns::wanted(false);
    let mut grid = super::grid(ctx, &of, &q)?;
    super::keep_rows(ctx, &of, &extra, &plan.values, &mut grid)?;
    keep_columned(&of, &plan.values, &mut grid);
    let Some(kept) = kept(&of, &grid) else {
        // (a measure that goes back to them would have other figures without them: the visual says why it has none)
        if back || !matches!(grid.total, super::Total::All) {
            return super::unsupported(MANY_KEPT);
        }
        let lines = grid.rows.iter().map(|r| line(&of, &grid.is_group, r)).collect();
        return Ok(Some(Plan {
            items: plan.items.clone(),
            values: plan.values.clone(),
            lines: Some(lines),
            ignored: plan.ignored.clone(),
        }));
    };
    Ok(Some(Plan {
        items: filtered(ctx, &plan.items, kept)?,
        values: Vec::new(),
        lines: None,
        ignored: plan.ignored.clone(),
    }))
}

/// Whether `v` is a matrix with fields in its rows and in its columns.
pub(super) fn across(v: &Visual) -> bool {
    let on = |role: &str| {
        let is = |b: &FieldBinding| {
            b.role.eq_ignore_ascii_case(role) && matches!(b.field, FieldRef::Column { .. })
        };
        v.fields.iter().any(is)
    };
    is_matrix(v) && on("Rows") && on("Columns")
}

/// Whether `v` does not show a value that one of the `conditions` on measures reads.
pub(super) fn hides(v: &Visual, conditions: &[Cond]) -> bool {
    let shown = |f: &FieldRef| v.fields.iter().any(|b| super::same_field(&b.field, f));
    let mut read = conditions.iter().flat_map(Cond::operands);
    read.any(|o| !shown(&super::operand_field(o)))
}

/// Most cells with a value that a measure which filters the rows of a matrix is worked out over.
const MAX_CELLS: usize = 1_000_000;

/// Why a matrix with more of them has no figure: over whole rows it would have others.
const MANY_CELLS: &str = "a filter on a measure that the matrix does not show is worked out over its cells with a value: they are more than 1000000, or no column tells them apart";

/// [`by_groups`] of a matrix with columns filtered by a measure that it does not show (Power BI Desktop 2.161.851.0,
/// G1181): the measure is worked out for each group of the rows over its cells that show a value, those of every field in
/// rows and in columns; the groups that pass then keep all their cells, and the totals are theirs.
fn by_valued_cells(ctx: &mut Ctx<'_>, v: &Visual, plan: &Plan) -> Result<Plan, Fail> {
    ctx.st.as_columns = super::columns::AsColumns::wanted(false);
    let q = Query {
        filters: &plan.items,
        extra: &[],
        conditions: false,
        counted: 0,
    };
    let cells = super::grid(ctx, v, &q)?;
    let Some(valued) = groups_of(v, &cells, MAX_CELLS) else {
        return super::unsupported(MANY_CELLS);
    };
    let items = filtered(ctx, &plan.items, valued)?;
    let mut of = v.clone();
    let grouped = |i: usize| cells.is_group.get(i) == Some(&true);
    let mut at = 0..;
    of.fields
        .retain(|b| at.next().is_some_and(grouped) && !b.role.eq_ignore_ascii_case("Columns"));
    let mut extra: Vec<FieldRef> = Vec::new();
    for o in plan.values.iter().flat_map(Cond::operands) {
        super::add_extra(&of, &mut extra, super::operand_field(o));
    }
    let q = Query {
        filters: &items,
        extra: &extra,
        conditions: true,
        counted: 0,
    };
    let mut grid = super::grid_of(ctx, &of, &q)?;
    // (a group whose measure is blank is a row too: the condition may hold for a blank)
    let mut met: HashSet<String> = grid.rows.iter().map(|r| line(&of, &grid.is_group, r)).collect();
    for r in &cells.rows {
        if met.insert(line(v, &cells.is_group, r)) {
            let of_rows = v.fields.iter().zip(r).enumerate();
            let of_rows =
                of_rows.filter(|(i, (b, _))| grouped(*i) && !b.role.eq_ignore_ascii_case("Columns"));
            let mut row: Vec<Out> = of_rows.map(|(_, (_, x))| x.clone()).collect();
            row.resize(row.len().saturating_add(extra.len()), Out::Blank);
            grid.rows.push(row);
        }
    }
    super::keep_rows(ctx, &of, &extra, &plan.values, &mut grid)?;
    let whole = matches!(grid.total, super::Total::All);
    let groups = kept(&of, &grid);
    if groups.is_none() && !whole {
        return super::unsupported(MANY_KEPT);
    }
    let lines = || grid.rows.iter().map(|r| line(&of, &grid.is_group, r)).collect();
    Ok(Plan {
        lines: groups.is_none().then(lines),
        values: match groups {
            Some(_) => Vec::new(),
            None => plan.values.clone(),
        },
        items: match groups {
            Some(groups) => filtered(ctx, &plan.items, groups)?,
            None => plan.items.clone(),
        },
        ignored: plan.ignored.clone(),
    })
}

/// Which points of a visual a condition on a measure keeps, for a query written for them: what [`by_groups`] and
/// [`keep_columned`] do.
#[derive(Default)]
pub(super) struct KeptBy {
    /// It is on the groups of a matrix's rows, each of which keeps all its cells or none.
    pub(super) lines: bool,
    /// The values one of which is not blank in the cells the measure is worked out over (`lines`), or in the points kept.
    pub(super) valued: Vec<FieldRef>,
}

/// [`KeptBy`] of the `conditions` on measures of `v`, its hierarchy levels as columns.
pub(super) fn kept_by(v: &Visual, conditions: &[Cond]) -> KeptBy {
    let lines = across(v);
    let hidden = !conditions.is_empty() && hides(v, conditions);
    let valued =
        |b: &&FieldBinding| !matches!(b.field, FieldRef::Column { .. }) && (lines || is_of(b, &["Y"]));
    KeptBy {
        lines,
        valued: match hidden && (lines || columned(v)) {
            true => v.fields.iter().filter(valued).map(|b| b.field.clone()).collect(),
            false => Vec::new(),
        },
    }
}

/// Whether `b` is of one of the `roles`.
fn is_of(b: &FieldBinding, roles: &[&str]) -> bool {
    roles.iter().any(|r| b.role.eq_ignore_ascii_case(r))
}

/// Whether `v` is a combo chart with columns and a legend.
pub(super) fn columned(v: &Visual) -> bool {
    let combo = ["lineStackedColumnComboChart", "lineClusteredColumnComboChart"];
    let legend =
        |b: &FieldBinding| is_of(b, &["Series", "Legend"]) && matches!(b.field, FieldRef::Column { .. });
    v.visual_type.as_deref().is_some_and(|t| combo.contains(&t))
        && v.fields.iter().any(legend)
        && v.fields.iter().any(|b| is_of(b, &["Y"]))
}

/// Leaves in `grid`, the rows of a combo chart `v` with a legend that the `conditions` on a measure it does not show filter,
/// those where a measure of its columns has a value: its groups are found with these alone, and its line is of them (Power BI
/// Desktop 2.161.851.0, G1181).
pub(super) fn keep_columned(v: &Visual, conditions: &[Cond], grid: &mut Grid) {
    if !columned(v) || !hides(v, conditions) {
        return;
    }
    let valued = |(b, x): (&FieldBinding, &Out)| {
        is_of(b, &["Y"]) && !matches!(x, Out::Blank | Out::Cell(CellValue::Null))
    };
    grid.rows.retain(|r| v.fields.iter().zip(r).any(valued));
}

/// The key of the groups of the row `r` of a matrix, those in columns left out.
fn line(v: &Visual, is_group: &[bool], r: &[Out]) -> String {
    let of = v.fields.iter().zip(is_group).zip(r);
    let of = of.filter(|((b, group), _)| **group && !b.role.eq_ignore_ascii_case("Columns"));
    super::show::key_of(of.map(|(_, o)| o))
}

/// Leaves in `grid`, the cells of the matrix `v`, those of the rows `lines`.
pub(super) fn keep_lines(v: &Visual, lines: &HashSet<String>, grid: &mut Grid) {
    let is_group = &grid.is_group;
    grid.rows.retain(|r| lines.contains(&line(v, is_group, r)));
}

/// A member of a grouping column as a filter compares it.
fn value(o: &Out) -> Option<Val> {
    Some(match o {
        Out::Blank => Val::Null,
        Out::Num(x) => Val::Num(*x),
        Out::Cell(CellValue::Null) => Val::Null,
        Out::Cell(CellValue::Int(n)) => Val::Whole(*n),
        Out::Cell(CellValue::Real(x)) => Val::Num(*x),
        Out::Cell(CellValue::Decimal(n)) => Val::Num(*n as f64 / 10_000.0),
        Out::Cell(CellValue::DateTime(x)) => Val::Date(*x),
        Out::Cell(CellValue::Bool(b)) => Val::Bool(*b),
        Out::Cell(CellValue::Text(t)) => Val::Text(t.to_string()),
        Out::Large(_) | Out::Wrong(_) => return None,
    })
}

/// `filters` and the groups `kept`; refused where these cannot filter.
pub(super) fn filtered(ctx: &mut Ctx<'_>, filters: &[Item], kept: Cond) -> Result<Vec<Item>, Fail> {
    let kept = Item::Cond(kept);
    general::adds::applies(ctx, &kept)?;
    Ok(filters.iter().cloned().chain([kept]).collect())
}

/// Says that column `c` of a visual's data has no total at `levels`.
pub(super) fn put(c: &mut Value, levels: &[Level]) {
    if let Some(c) = c.as_object_mut() {
        c.insert(TOTAL_MISSING.into(), json!(levels));
    }
}

/// Whether `values` (a blank one is `Some(None)`, one that is no number `None`) are numbers whose sum, in doubles, is as
/// exact as what is shown of it.
fn add_up(values: impl Iterator<Item = Option<Option<f64>>>) -> bool {
    let (mut size, mut whole, mut some) = (0.0f64, true, false);
    for x in values {
        let Some(x) = x else { return false };
        if let Some(n) = x {
            size += n.abs();
            whole &= n.fract() == 0.0;
            some = true;
        }
    }
    some && size < if whole { WHOLE } else { FINE }
}
