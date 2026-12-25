//! The blank item of a slicer: the member of a dimension that rows of a related table fall under
//! when their key matches none of its rows. Power BI Desktop lists a slicer's items with
//! `CALCULATETABLE(VALUES(column), KEEPFILTERS(…))` (docs/interaction-oracle.md, rule 3), and
//! `VALUES` holds that member, so the slicer offers "(Blank)" and selecting it keeps those rows. A
//! DirectQuery source is asked for the distinct keys of the relationships, not for the related rows.
//!
//! Role: find slicer

use bicraft_report::{FieldRef, Visual};

use super::store::Miss;
use super::{Ctx, Fail, Grid, Item, Out, Total, dq, general};

/// Adds to `grid`, the items of slicer `v` under `filters`, the blank member of its table when they
/// leave it and no row of the table is blank already. Slicers over several tables keep the items their
/// rows hold. `Err`: why the related keys could not be compared (a DirectQuery source that does not
/// tell them).
pub(super) fn add_blank_member(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    grid: &mut Grid,
    filters: &[Item],
) -> Result<(), String> {
    if grid.rows.iter().any(|r| r.iter().all(|c| *c == Out::Blank)) {
        return Ok(());
    }
    // the first rows only: blanks sort first, so they hold the blank item of the table's own rows
    let descending = super::sort_spec(v, &super::projections(v))
        .first()
        .is_some_and(|(_, d)| *d);
    if descending && grid.total != Total::All {
        return Ok(());
    }
    let Some(table) = one_table(ctx, v) else {
        return Ok(());
    };
    if !matches!(general::blank_member_passes(ctx, filters, &table), Ok(true)) {
        return Ok(());
    }
    match has_blank_member(ctx, &table) {
        Ok(true) => {}
        Ok(false) => return Ok(()),
        Err(Fail::Unsupported(r) | Fail::Miss(Miss::Error(r))) => return Err(r),
        Err(Fail::Miss(_)) => return Ok(()),
        Err(f @ Fail::Dax(_)) => return Err(f.reason()),
    }
    let blank = vec![Out::Blank; v.fields.len()];
    match descending {
        true => grid.rows.push(blank),
        false => grid.rows.insert(0, blank),
    }
    grid.total = match grid.total {
        Total::Counted(n) => Total::Counted(n.saturating_add(1)),
        Total::Over(n) => Total::Over(n.saturating_add(1)),
        t => t,
    };
    Ok(())
}

/// [`general::has_blank_member`] in the session's model: the copy a visual is answered over from a source's
/// groups leaves out the relationships of the tables it does not read (`preview_dq_others.rs`).
fn has_blank_member(ctx: &mut Ctx<'_>, table: &str) -> Result<bool, Fail> {
    let Some(model) = ctx.st.dq_model.as_ref().and(ctx.s.model.as_ref()) else {
        return general::has_blank_member(ctx, table);
    };
    let mut st = dq::isolated(ctx.st);
    st.dq_model = None;
    let mut own = Ctx {
        s: ctx.s,
        st: &mut st,
        model,
        limits: ctx.limits,
    };
    general::has_blank_member(&mut own, table)
}

/// Whether [`add_blank_member`] may add an item to `v`: its rows are then kept as rows.
pub(super) fn may_add(ctx: &Ctx<'_>, v: &Visual) -> bool {
    one_table(ctx, v).is_some()
}

/// The table of every field of slicer `v`, when rows of another table may match none of its own.
fn one_table(ctx: &Ctx<'_>, v: &Visual) -> Option<String> {
    if !super::filters::is_slicer(v) {
        return None;
    }
    let mut table: Option<&str> = None;
    for b in &v.fields {
        let FieldRef::Column { table: t, .. } = &b.field else {
            return None;
        };
        if table.is_some_and(|x| !x.eq_ignore_ascii_case(t)) {
            return None;
        }
        table = Some(t);
    }
    let table = table?;
    // (the copy a visual is answered over lacks some relationships: [`has_blank_member`])
    let model = match ctx.st.dq_model {
        Some(_) => ctx.s.model.as_ref().unwrap_or(ctx.model),
        None => ctx.model,
    };
    let mut ends = model
        .relationships
        .iter()
        .flat_map(|r| [&r.to_table, &r.from_table]);
    ends.any(|t| t.eq_ignore_ascii_case(table))
        .then(|| table.to_string())
}
