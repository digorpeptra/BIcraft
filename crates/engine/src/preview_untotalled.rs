//! The totals and subtotals of a table or a matrix that could not be computed, for want of time or of memory,
//! or because nothing computes them (docs/drawing-limits.md "What was cut short").
//!
//! The renderer and the page add up the rows in the place of a total that is not there. That is the total
//! where the value is a sum or a count of rows, over groups that share none, all of them there; anywhere else (an
//! average, a distinct count, a ratio) it is a figure that nothing computes. Each column of such a value names the
//! levels it has no total at, as `data.subtotals` counts them: `total_missing: [[rows, columns], …]`, `[0, 0]`
//! the grand total. What shows the visual writes there that the total was not computed.
//! Role: infer visual measure

use bicraft_report::{FieldRef, Visual};
use bicraft_vertipaq::CellValue;
use serde_json::{Map, Value, json};

use super::filters::{Cond, Item, Operand, Val};
use super::{Ctx, Fail, Grid, Out, general, limit};

/// The key of a column of a visual's data that names the levels without its total.
pub(crate) const TOTAL_MISSING: &str = "total_missing";

/// The largest sum of rows that a double holds to the unit, and to a tenth of a thousandth.
const WHOLE: f64 = 9_007_199_254_740_992.0;
const FINE: f64 = 1e11;

/// A level of totals: the row fields and the column fields it keeps.
pub(super) type Level = (usize, usize);

/// Says in `o`, the data of `v` whose grouping fields are `is_group`, which values have no total at `levels`, those
/// that were not computed: all but the ones whose rows, there with none left out unless `part`, add up to it. Gives
/// whether there are any.
pub(super) fn mark(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    is_group: &[bool],
    o: &mut Map<String, Value>,
    levels: &[Level],
    part: bool,
) -> bool {
    if levels.is_empty() {
        return false;
    }
    let part = part || o.get("truncated").and_then(Value::as_bool) != Some(false);
    let fields: Vec<&FieldRef> = v.fields.iter().map(|b| &b.field).collect();
    let adding = match part {
        true => Vec::new(),
        false => general::adds::adding(ctx, &fields),
    };
    let rows = o.get("rows").and_then(Value::as_array);
    let missing: Vec<usize> = (0..fields.len())
        .filter(|i| is_group.get(*i) != Some(&true))
        .filter(|i| adding.get(*i) != Some(&true) || !rows.is_some_and(|r| adds_up(r, *i)))
        .collect();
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
const MAX_KEPT: usize = limit(100_000, 50);

/// Why the totals of a visual whose measure filters keep more of them are not computed.
pub(super) const MANY_KEPT: &str = "the filters on measures keep more groups than a total is filtered by, or groups that no column tells apart";

/// The groups of `grid`, what the measure filters of `v` leave of it, as a condition on its grouping columns. Power
/// BI's query filters the visual by these groups, its totals too: their total is not that of the groups left out.
pub(super) fn kept(v: &Visual, grid: &Grid) -> Option<Cond> {
    if grid.rows.len() > MAX_KEPT || !matches!(grid.total, super::Total::All) {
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

/// Whether the values of `rows` at `i` are numbers whose sum, in doubles, is as exact as what is shown of it.
fn adds_up(rows: &[Value], i: usize) -> bool {
    let (mut size, mut whole, mut some) = (0.0f64, true, false);
    for x in rows.iter().map(|r| r.get(i).unwrap_or(&Value::Null)) {
        match x {
            Value::Null => {}
            Value::Number(n) => {
                let Some(n) = n.as_f64() else { return false };
                size += n.abs();
                whole &= n.fract() == 0.0;
                some = true;
            }
            _ => return false,
        }
    }
    some && size < if whole { WHOLE } else { FINE }
}
