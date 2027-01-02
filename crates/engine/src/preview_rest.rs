//! The groups of a pie, a donut, a funnel, a treemap, a ribbon chart or a waterfall past those it is given, as one part
//! (G1404). Its parts are read as shares of a whole: left out without a figure, the first thousand of five thousand customers
//! were a hundred percent, and a waterfall's Total that of the first thousand. The value of the others is asked of the engine, over every group but those given: the sum
//! of theirs is wrong for a distinct count, an average or a ratio.
//!
//! `data.rest` is `{rows, axis, adds, data}`: how many rows it stands for (null when they are not counted), the column it
//! leaves out when it has a row for each member of the legend (a ribbon chart's, one category more; null: one row for them
//! all), which of its columns are sums that its rows add up to, and its rows, a cell per visual field, null under those left out. A visual whose
//! rest could not be computed has none, and says "First rows only" as before.
//! Role: evaluate visual measure

use bicraft_report::{FieldRef, Visual};
use serde_json::{Map, Value, json};

use super::filters::{Cond, Item};
use super::{Ctx, Fail, Out, Query, columns, general, grid, matrix, members_given, out_json};

/// The key of a visual's data that has its rest.
pub(crate) const REST: &str = "rest";

/// The roles of the fields that the parts of such a visual are of.
const PARTS: [&str; 5] = ["Category", "Group", "Legend", "Series", "Details"];

fn is(a: &str, names: &[&str]) -> bool {
    names.iter().any(|n| a.eq_ignore_ascii_case(n))
}

/// Whether `v` draws the parts of a whole, and the groups it is not given as one of them.
fn has_rest(v: &Visual) -> bool {
    // (a waterfall with a breakdown is read in windows: its breakdown is no part)
    let kinds = [
        "pieChart",
        "donutChart",
        "funnel",
        "treemap",
        "ribbonChart",
        "waterfallChart",
    ];
    v.visual_type.as_deref().is_some_and(|t| is(t, &kinds))
        && v.fields.iter().all(|b| b.show_as.is_none())
        && v.fields
            .iter()
            .all(|b| !matches!(b.field, FieldRef::Column { .. }) || is(&b.role, &PARTS))
}

/// The field whose members a ribbon chart `v` has on its axis, when a legend splits them.
fn axis(v: &Visual, is_group: &[bool]) -> Option<usize> {
    let ribbon = v.visual_type.as_deref().is_some_and(|t| is(t, &["ribbonChart"]));
    let of = |roles: &[&str]| {
        let mut fields = v.fields.iter().enumerate();
        fields.position(|(i, b)| is_group.get(i) == Some(&true) && is(&b.role, roles))
    };
    of(&["Series", "Legend"]).filter(|_| ribbon)?;
    of(&["Category"])
}

/// Puts in `o`, the data of `v` whose first rows are given, the others as one part under the visual's `filters`.
pub(super) fn put(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    is_group: &[bool],
    filters: &[Item],
    o: &mut Map<String, Value>,
) -> Result<(), Fail> {
    if !has_rest(v) || o.get("truncated").and_then(Value::as_bool) != Some(true) {
        return Ok(());
    }
    let by_series = axis(v, is_group);
    // (a category some of whose series are given would be drawn lower than it is: it is one of the others)
    if let (Some(at), Some(rows)) = (by_series, o.get_mut("rows").and_then(Value::as_array_mut)) {
        let member = |r: &Value| r.get(at).map(Value::to_string);
        let last = rows.last().and_then(member);
        let whole = rows.iter().rposition(|r| member(r) != last);
        if let Some(whole) = whole {
            rows.truncate(whole.saturating_add(1));
        }
    }
    let grouped = |i: &usize| is_group.get(*i) == Some(&true);
    let given: Vec<(usize, FieldRef)> = (0..v.fields.len())
        .filter(grouped)
        .filter(|i| by_series.is_none_or(|at| at == *i))
        .filter_map(|i| Some((i, v.fields.get(i)?.field.clone())))
        .collect();
    let Some(given) =
        members_given(o, given).filter(|c| matches!(c, Cond::In { rows, .. } if !rows.is_empty()))
    else {
        return Ok(());
    };
    let but: Vec<Item> = filters
        .iter()
        .cloned()
        .chain([Item::Cond(Cond::Not(Box::new(given)))])
        .collect();
    let rows = match by_series {
        None => vec![general::totals(ctx, v, &but)?],
        Some(at) => {
            let keep: Vec<bool> = (0..v.fields.len()).map(|i| i != at).collect();
            let q = Query {
                filters: &but,
                extra: &[],
                conditions: false,
            };
            ctx.st.as_columns = columns::AsColumns::wanted(false);
            let mut rows = grid(ctx, &matrix::with_fields(v, &keep), &q)?.rows;
            for r in &mut rows {
                r.insert(at.min(r.len()), Out::Blank);
            }
            rows
        }
    };
    let fields: Vec<&FieldRef> = v.fields.iter().map(|b| &b.field).collect();
    let adds = general::adds::adding(ctx, &fields);
    let shown = o.get("rows").and_then(Value::as_array).map_or(0, Vec::len) as u64;
    let all = o.get("total_rows").and_then(Value::as_u64);
    let data: Vec<Value> = rows.iter().map(|r| r.iter().map(out_json).collect()).collect();
    let rest = json!({
        "rows": all.map(|n| n.saturating_sub(shown)),
        "axis": by_series,
        "adds": adds,
        "data": data,
    });
    o.insert(REST.into(), rest);
    Ok(())
}

/// The lit part of the rest that the data `d` has, a row for each of its rows: of the rows `h` of the same visual under the
/// selection, those that `given` does not hold. `None`: it has no rest, or none that is known.
pub(crate) fn lit(d: &Value, h: &Value, given: &dyn Fn(&Value) -> bool) -> Option<Result<Value, String>> {
    let rest = d.get(REST)?;
    let not_known = || Some(Err("the lit part of the other groups is not known".to_string()));
    if h.get("truncated").and_then(Value::as_bool) != Some(false) {
        return not_known();
    }
    let rows = h.get("rows").and_then(Value::as_array)?;
    let others: Vec<&Value> = rows.iter().filter(|r| !given(r)).collect();
    let adds = rest.get("adds").and_then(Value::as_array)?;
    let group: Vec<bool> = d
        .get("columns")?
        .as_array()?
        .iter()
        .map(|c| c.get("kind").and_then(Value::as_str) == Some("column"))
        .collect();
    let axis = rest
        .get("axis")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok());
    let mut out = Vec::new();
    for row in rest.get("data").and_then(Value::as_array)? {
        // (of a ribbon chart, those of its member of the legend)
        let of_row = |r: &&&Value| {
            let same = |(i, g): (usize, &bool)| !*g || axis == Some(i) || row.get(i) == r.get(i);
            axis.is_none() || group.iter().enumerate().all(same)
        };
        let of: Vec<&&Value> = others.iter().filter(of_row).collect();
        let mut cells = Vec::with_capacity(group.len());
        for (i, grouped) in group.iter().enumerate() {
            let values: Vec<f64> = of.iter().filter_map(|r| r.get(i)?.as_f64()).collect();
            cells.push(match values.as_slice() {
                _ if *grouped => Value::Null,
                [] => Value::Null,
                [one] if of.len() == 1 => json!(one),
                _ if adds.get(i).and_then(Value::as_bool) == Some(true) => json!(values.iter().sum::<f64>()),
                _ => return not_known(),
            });
        }
        out.push(Value::Array(cells));
    }
    Some(Ok(Value::Array(out)))
}
