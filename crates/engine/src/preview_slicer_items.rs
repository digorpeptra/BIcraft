//! The blank item of a slicer: the member of a dimension that rows of a related table fall under
//! when their key matches none of its rows. Power BI Desktop lists a slicer's items with
//! `CALCULATETABLE(VALUES(column), KEEPFILTERS(…))` (docs/dev/interaction-oracle.md, rule 3), and
//! `VALUES` holds that member, so the slicer offers "(Blank)" and selecting it keeps those rows. A
//! DirectQuery source is asked for the distinct keys of the relationships, not for the related rows.
//!
//! Role: find slicer

use bicraft_report::{FieldRef, Visual};

use super::store::Miss;
use super::{Ctx, Fail, Grid, Item, Out, Total, dq, general};

/// Adds to `grid`, the items of slicer `v` under `filters`, the blank member of its table when they
/// leave it and no row of the table is blank already. That of a slicer over several tables is the one
/// of the table that leads to the others; without one, they keep the items their rows hold. `Err`: why
/// that is not known (a question refused, a DirectQuery source that does not tell the related keys).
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
    let tables = tables_of(ctx, v);
    let Some(table) = general::leading_table(ctx, &tables).map(str::to_string) else {
        return Ok(());
    };
    let passes = general::blank_member_passes(ctx, filters, &table);
    if !told(passes)? || !told(has_blank_member(ctx, &table))? {
        return Ok(());
    }
    let blank = vec![Out::Blank; v.fields.len()];
    // sorted downwards it is the last item: the first rows alone do not tell whether the table has one
    // of its own, nor hold it
    let last = match (descending, grid.total) {
        (true, Total::All) => true,
        (true, Total::Counted(n)) => {
            let [_] = tables.as_slice() else {
                return Ok(());
            };
            let columns: Vec<&str> = v.fields.iter().filter_map(|b| column_of(&b.field)).collect();
            if told(general::has_own_blank(ctx, filters, &table, &columns))? {
                return Ok(());
            }
            grid.rows.len() >= n
        }
        // (more than the rows counted, with it as without)
        (true, _) => return Ok(()),
        (false, _) => false,
    };
    match descending {
        true if last => grid.rows.push(blank),
        true => {}
        false => grid.rows.insert(0, blank),
    }
    grid.total = match grid.total {
        Total::Counted(n) => Total::Counted(n.saturating_add(1)),
        Total::Over(n) => Total::Over(n.saturating_add(1)),
        t => t,
    };
    Ok(())
}

/// What a question about the blank item answers; `Err`: why it has no answer, but where there is no data.
fn told(answer: Result<bool, Fail>) -> Result<bool, String> {
    match answer {
        Ok(yes) => Ok(yes),
        Err(Fail::Miss(Miss::Unavailable(_))) => Ok(false),
        Err(f) => Err(f.reason()),
    }
}

/// [`general::has_blank_member`] in the session's model, as the caller's roles leave it: the copy a visual is answered over from a source's
/// groups leaves out the relationships of the tables it does not read (`preview_dq_others.rs`).
fn has_blank_member(ctx: &mut Ctx<'_>, table: &str) -> Result<bool, Fail> {
    let seen = ctx.st.dq_seen.clone();
    let whole = seen.as_deref().or(ctx.s.model.as_ref());
    let Some(model) = ctx.st.dq_model.as_ref().and(whole) else {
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
    !tables_of(ctx, v).is_empty()
}

fn column_of(f: &FieldRef) -> Option<&str> {
    match f {
        FieldRef::Column { column, .. } => Some(column),
        _ => None,
    }
}

/// The tables of the fields of slicer `v`, when rows of another table may match none of theirs; none
/// otherwise.
fn tables_of<'v>(ctx: &Ctx<'_>, v: &'v Visual) -> Vec<&'v str> {
    if !super::filters::is_slicer(v) {
        return Vec::new();
    }
    let mut tables: Vec<&str> = Vec::new();
    for b in &v.fields {
        let FieldRef::Column { table: t, .. } = &b.field else {
            return Vec::new();
        };
        if !tables.iter().any(|x| x.eq_ignore_ascii_case(t)) {
            tables.push(t);
        }
    }
    // (the copy a visual is answered over lacks some relationships: [`has_blank_member`])
    let model = match ctx.st.dq_model {
        Some(_) => (ctx.st.dq_seen.as_deref())
            .or(ctx.s.model.as_ref())
            .unwrap_or(ctx.model),
        None => ctx.model,
    };
    let mut ends = model
        .relationships
        .iter()
        .flat_map(|r| [&r.to_table, &r.from_table]);
    match ends.any(|e| tables.iter().any(|t| t.eq_ignore_ascii_case(e))) {
        true => tables,
        false => Vec::new(),
    }
}
