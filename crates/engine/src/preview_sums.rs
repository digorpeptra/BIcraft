//! Whether the rows of one of BIcraft's own visuals add up to their total (G117, G1180). A custom visual
//! gets its rows and no wider group, in Power BI as here, so what it draws of several rows (a total, the
//! width of a column, a share) is their sum: not the measure's value for an average, a distinct count or a
//! ratio. A column whose rows were seen not to add up says `not_adding: true`; a visual that adds them
//! says so under its drawing (`Cuts::sums` of the renderer).
//! Role: check visual measure

use bicraft_report::{FieldRef, Visual};
use serde_json::{Map, Value, json};

use super::{Ctx, Item, general, out_json};

/// The key of a column whose rows do not add up to its total.
const NOT_ADDING: &str = "not_adding";
/// How far, of the size of what is added, a sum of doubles may be from the total.
const CLOSE: f64 = 1e-9;

/// Marks the columns of the data `o` of `v`, a visual of BIcraft's whose fields that group are `is_group`,
/// that do not add up to their total under the visual's `filters`. Nothing is said of rows that are a part
/// (their visual says that it has the first ones only), nor of a total that cannot be computed.
pub(super) fn mark(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    is_group: &[bool],
    filters: &[Item],
    o: &mut Map<String, Value>,
) {
    let own = v.visual_type.as_deref().and_then(crate::builtin_visuals::find);
    if own.is_none() || o.get("truncated").and_then(Value::as_bool) != Some(false) {
        return;
    }
    let rows = o.get("rows").and_then(Value::as_array);
    let Some(rows) = rows.filter(|r| r.len() > 1) else {
        return;
    };
    let fields: Vec<&FieldRef> = v.fields.iter().map(|b| &b.field).collect();
    let adding = general::adds::adding(ctx, &fields);
    // (what each column's rows add up to; a text or a date is not added)
    let asked: Vec<(usize, Sum)> = (0..fields.len())
        .filter(|i| is_group.get(*i) != Some(&true) && adding.get(*i) != Some(&true))
        .filter_map(|i| Some((i, Sum::of(rows, i)?)))
        .collect();
    if asked.is_empty() {
        return;
    }
    let of: Vec<FieldRef> = asked
        .iter()
        .filter_map(|(i, _)| fields.get(*i).map(|f| (*f).clone()))
        .collect();
    let Ok(totals) = general::values_in(ctx, &of, filters) else {
        return;
    };
    let columns = o.get_mut("columns").and_then(Value::as_array_mut);
    let Some(columns) = columns else { return };
    for ((i, sum), total) in asked.iter().zip(&totals) {
        if !sum.is(&out_json(total))
            && let Some(c) = columns.get_mut(*i).and_then(Value::as_object_mut)
        {
            c.insert(NOT_ADDING.into(), json!(true));
        }
    }
}

/// The sum of a column's rows, and the size of what was added.
struct Sum {
    sum: f64,
    size: f64,
}

impl Sum {
    fn of(rows: &[Value], i: usize) -> Option<Sum> {
        let mut out = Sum { sum: 0.0, size: 0.0 };
        for x in rows.iter().filter_map(|r| r.get(i)).filter(|x| !x.is_null()) {
            let x = x.as_f64().filter(|x| x.is_finite())?;
            out.sum += x;
            out.size += x.abs();
        }
        Some(out)
    }

    /// Whether `total` is this sum.
    fn is(&self, total: &Value) -> bool {
        let total = if total.is_null() {
            Some(0.0)
        } else {
            total.as_f64()
        };
        total.is_some_and(|t| (t - self.sum).abs() <= CLOSE * self.size.max(t.abs()))
    }
}
