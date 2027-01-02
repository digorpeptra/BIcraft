//! An export's first rows of a visual whose measures only the general evaluator computes, past
//! its combinations cap ([`super`], G142): the candidates are found in the visual's order while
//! the grouping tables' rows stream by, a batch at a time, and each is evaluated as
//! [`super::evaluate`] evaluates a candidate, until the rows the export writes are made.
//!
//! Role: evaluate measure row (streaming)
//!
//! - The candidates are the general evaluator's ([`Engine::combos`]): per table of grouping
//!   columns, the existing combinations among the rows the outer filters leave plus its blank
//!   row when visible, crossed between tables. Each is evaluated in the outer filter context
//!   narrowed to its codes ([`candidate_row`]); a row whose values are all blank is dropped, and
//!   another pass reads the next ones (twice as many) when fewer than the rows wanted are made.
//! - In an order of the grouping columns (its saved sort or its columns' order, ties by the other
//!   columns): a combination's place is a number made from its values' ranks, table by table in
//!   that order ([`Walk`]). Values that sort as equal
//!   (a sort-by column with repeated keys, texts differing in case) share a rank, and the
//!   combinations they leave tied keep the general evaluator's order, the one the visual's
//!   stable sort keeps: each table's combinations in the order of their first row (of their
//!   codes, where it lists them so, [`Engine::combos_by_code`]), crossed table by table in the
//!   order of the visual's fields. An order that comes back to a table after another table's
//!   column (a table's column, another table's, then the first table's again) walks that
//!   table's later columns within the values its earlier ones picked: its run of the columns so
//!   far, its rows whose earlier columns have the rank picked ([`Level::prefix`]); only when no
//!   two values of a grouping column tie, since a tie's order would then depend on both runs.
//! - By blocks, grouping columns of several tables are not crossed: the combinations some row of the values holds are
//!   listed, those of the first values of the order's first column before the others, and the first ones in the same order are
//!   evaluated ([`Met`]). Where a row is all that a value needs, how many rows the visual has is a count of these combinations,
//!   and its first rows are made without the others within the caps too ([`first_counted`]).
//! - Sorted by a value, then by the grouping columns, when the row-by-row evaluator computes that
//!   value ([`valued`]): its rows of the grouping columns and that value alone are the groups
//!   whose value is not blank, in the visual's order, so the first ones are evaluated in full; the
//!   groups whose value is blank sort first (ascending) or last (descending), in the order of the
//!   grouping columns, and are found by the walk above, skipping the groups that have a value
//!   when they are all known: descending, when they are fewer than the rows wanted; ascending,
//!   up to [`MAX_COUNTED`] of them (the row-by-row evaluator then keeps every one), so only the
//!   blank ones are evaluated and the rows are counted. The order of the first rows needs every
//!   group's value: a value the row-by-row evaluator cannot compute keeps the refusal, as does a
//!   second sort key that is a value.
//! - The storage engine's caches serve the groups after the first one from the same grouped
//!   scans: the grouping columns' distinct values in a group's context are its codes when one
//!   table's row holds them, recorded instead of scanned ([`Engine::seed_values`]), and a grouped
//!   aggregation with too many groups keeps the filters of the order's leading columns in its
//!   base, since they change slowest ([`Engine::slow`]); a column's distinct values in a
//!   group's context come from one scan grouped by the group's column
//!   ([`Engine::group_values`]). Sorted by a value, the groups evaluated are known before they
//!   are: a grouped scan or a column's grouped distinct values by a grouping column keep those
//!   groups' codes only ([`Engine::wanted`]): at 10 M rows, sorted by 1,000,000 customers'
//!   totals, the scans for 30,000 customers hold 30,000 groups each and stay cached, and those
//!   customers' dates fit one grouped scan.
//! - Bounded: each group's evaluation has the preview's work cap, and the export stops at its
//!   time budget ([`super::super::PreviewLimits::budget`]) with the rows made so far
//!   ([`Total::Stopped`]), which are the first rows of the visual's order.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use bicraft_env::seams::Seam;
use bicraft_model::DataType;
use bicraft_report::{FieldRef, Visual};
use bicraft_scan::pool;

use super::super::columns::AsColumns;
use super::super::rls::short_of_memory;
use super::super::some_ranks::{Column, Ranks, dear};
use super::super::store::Miss;
use super::super::{
    Ctx, Fail, GROUP_BLOCK, Grid, Near, Out, PreviewLimits, Query, Ranked, Reach, Sorter, Total, compare,
    each_once, order_spec, out_num, rank_each, rank_keys,
};
use super::held::Shift;
use super::leading::near::ByRows;
use super::storage::Wanted;
use super::{
    ColId, Combos, Engine, Env, FCtx, Field, Narrowed, Scope, TabId, out_v, planned_columns, row_of, visible,
    visual_fields, visual_time,
};

#[path = "preview_eval_first_moved.rs"]
mod moved;

#[cfg(test)]
thread_local! {
    /// Tests stop the export sooner than its time budget.
    static DEADLINE: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
    /// The visuals whose first rows were made with how many there are ([`first_counted`]) on this thread.
    pub(in crate::preview) static COUNTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The times the combinations of some values of the first column were listed alone on this thread.
    pub(in crate::preview) static BY_VALUES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The times the combinations of further values of the first column were listed on this thread.
    pub(in crate::preview) static FURTHER: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The times candidates were asked under the values of the first column alone on this thread: the rows of the others are not read.
    pub(in crate::preview) static NARROWED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The times the rows of a table were read to find its next combinations in the order of a visual on this thread.
    pub(in crate::preview) static WALKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The visuals of many groups, some of which lack the value that orders them, of which every value was made, on this thread.
    pub(in crate::preview) static EVERY_VALUE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The candidates asked of the plan by blocks on this thread.
    pub(in crate::preview) static ASKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Stops an export's evaluation of its groups after `d` instead of its time budget (tests).
#[cfg(test)]
pub(in crate::preview) fn set_deadline(d: Option<Duration>) {
    DEADLINE.with(|c| c.set(d));
}

/// How long an export evaluates its groups: its time budget (less in tests).
pub(super) fn deadline(budget: Duration) -> Duration {
    #[cfg(test)]
    {
        DEADLINE
            .with(std::cell::Cell::get)
            .unwrap_or_else(|| super::query::time_budget(budget))
    }
    #[cfg(not(test))]
    {
        budget
    }
}

/// How many combinations the first pass reads for `n` rows: a quarter more, for groups whose
/// values are blank (a few in tests, so the tests cross several passes).
#[cfg(not(test))]
pub(super) fn first_batch(n: usize) -> usize {
    n.saturating_add(1).saturating_add(n / 4).max(64)
}
#[cfg(test)]
pub(super) fn first_batch(_n: usize) -> usize {
    4
}

/// Most groups whose value is computed to find the first ones, by blocks: some 50 bytes each.
const MOST_GROUPS: usize = 50_000_000;

/// Rows of a visual for each one wanted, from which the others are not made ([`first_counted`]).
const PAGES: usize = crate::preview::limit(PAGES_NEAR, 1);
/// The same for those of a table's first scroll, after which the whole is made anyway ([`Near`]).
const PAGES_NEAR: usize = 4;

/// Rows behind the values from which the combinations are listed by the first values of the order's first column, and of these
/// at first: a scan of a large table finds them in little more time than fewer.
const LISTED_WHOLE: usize = crate::preview::limit(1 << 18, 24);
const LISTED_FIRST: usize = crate::preview::limit(1 << 16, 6);

/// Rows behind the values that the first combinations are to have, for `n` rows of a visual.
fn rows_at_first(n: usize) -> usize {
    LISTED_FIRST.max(first_batch(n))
}

/// Values of that column up to which the rows of each are counted; past them each is taken to have as many as another.
const COUNTED_VALUES: usize = crate::preview::limit(1 << 20, 16);

/// Most combinations of one table counted ([`Walk::count`]): a key each, about 50 MB.
const MAX_COUNTED: Seam = crate::preview::seam("first::MAX_COUNTED", 2_000_000, 400);

/// The first rows of visual `v` an export writes (`rows_per_visual`), in its order, each its
/// fields' values as [`super::evaluate`] makes them, in the orders the module's rules read;
/// `None` otherwise. `refused`: what the whole visual was refused for.
pub(in crate::preview) fn first_rows(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    q: &Query<'_>,
    refused: &Fail,
) -> Result<Option<Grid>, Fail> {
    let crossed = matches!(refused, Fail::Unsupported(why) if why.ends_with(super::CANDIDATES_CAP));
    rows_in_order(ctx, v, q, (false, crossed))
}

/// [`first_rows`] of a visual whose rows are counted without every value, with how many it has where it is within the caps (past
/// them there are more than those made, as when it is evaluated); `None`: they are not, or are too few for the others to cost anything.
pub(in crate::preview) fn first_counted(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    q: &Query<'_>,
) -> Result<Option<Grid>, Fail> {
    rows_in_order(ctx, v, q, (true, false))
}

/// What the visual `v` is refused for, all its combinations together, where the columns tell that these are too many without a row
/// being read ([`Engine::surely_crossed`]).
pub(in crate::preview) fn refused_at_once(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    q: &Query<'_>,
) -> Result<Option<Fail>, Fail> {
    let mut eng = Engine::of_visual(ctx);
    let (fields, ..) = visual_fields(&mut eng, v, q)?;
    let groups = eng.group_cols.clone();
    let mut base = eng.outer_ctx(q.filters)?;
    eng.visual_without_idle(&mut base, fields.iter().filter_map(Field::item));
    eng.set_groups_aside(&fields, &base)?;
    let items = fields.iter().take(v.fields.len()).filter_map(Field::item);
    if eng.rows_behind(items, &Env::new(), &base, &groups).is_some() {
        return Ok(None);
    }
    let by_table = eng.by_table(&groups)?;
    let most = super::max_column_candidates();
    let crossed = eng.surely_crossed(&base, &groups, &by_table)?;
    Ok((crossed > most).then(|| Fail::Unsupported(format!("more than {most} {}", super::CANDIDATES_CAP))))
}

/// [`first_rows`] of a visual in the order of a value that its rows bound ([`super::leading::near`]), with how many it has where that is
/// known without the others' values. `None`: another visual, or one of few rows.
pub(in crate::preview) fn first_by_value(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    q: &Query<'_>,
) -> Result<Option<Grid>, Fail> {
    let is_column = |b: &bicraft_report::FieldBinding| matches!(b.field, FieldRef::Column { .. });
    let columns: Vec<bool> = v.fields.iter().map(is_column).collect();
    let spec = order_spec(v, &columns);
    let column = |at: Option<&(usize, bool)>| at.is_none_or(|(at, _)| columns.get(*at) != Some(&false));
    if !q.extra.is_empty() || q.conditions || column(spec.first()) || !column(spec.get(1)) {
        return Ok(None);
    }
    let most = super::max_column_candidates();
    {
        let mut eng = Engine::of_visual(ctx);
        let (fields, ..) = visual_fields(&mut eng, v, q)?;
        let groups = eng.group_cols.clone();
        let base = eng.outer_ctx(q.filters)?;
        let items: Vec<_> = fields
            .iter()
            .take(v.fields.len())
            .filter_map(Field::item)
            .collect();
        eng.set_groups_aside(&fields, &base)?;
        if groups.is_empty() || !eng.can_follow(items.iter().copied()) {
            return Ok(None);
        }
        let behind = eng.rows_behind(items.iter().copied(), &Env::new(), &base, &groups);
        // (the error of a row that is not made is to be told)
        if !behind.is_some_and(|t| t.len() == 1)
            || !(eng.of_own_rows(&items)? || eng.fails_nowhere(&items)?)
        {
            return Ok(None);
        }
        let pages = match eng.ctx.st.near {
            Near::No => PAGES,
            _ => PAGES_NEAR,
        };
        if eng.most_groups(&groups)? <= eng.ctx.limits.rows_per_visual.saturating_mul(pages) {
            return Ok(None);
        }
    }
    rows_known(ctx, v, q, (false, false), Some(most))
}

/// [`first_rows`]; `counted`: as [`first_counted`] gives them; `crossed`: there are more combinations than are evaluated at once.
fn rows_in_order(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    q: &Query<'_>,
    how: (bool, bool),
) -> Result<Option<Grid>, Fail> {
    rows_known(ctx, v, q, how, None)
}

/// [`rows_in_order`]; `known`: as [`first_by_value`] gives them and nothing else, counted up to so many.
fn rows_known(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    q: &Query<'_>,
    how: (bool, bool),
    known: Option<usize>,
) -> Result<Option<Grid>, Fail> {
    let mut tied = false;
    let made = rows_told(ctx, v, q, (how, known), (false, &mut tied))?;
    match tied {
        true => rows_told(ctx, v, q, (how, known), (true, &mut tied)),
        false => Ok(made),
    }
}

/// [`rows_known`]; `every`: every value of every group is made ([`of_every_value`]), as is to be asked for where `tied` is set: the rows
/// without the value they are in the order of are looked for among others, two of which tie.
fn rows_told(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    q: &Query<'_>,
    ((counted, crossed), known): ((bool, bool), Option<usize>),
    (every, tied): (bool, &mut bool),
) -> Result<Option<Grid>, Fail> {
    let n = ctx.limits.rows_per_visual;
    let until = deadline(ctx.limits.budget);
    // (the rows before a window: each combination that is counted is one, so that they are passed over, not made)
    let skip = if counted { ctx.limits.offset.min(n) } else { 0 };
    if n == 0 || !q.extra.is_empty() {
        return Ok(None);
    }
    // the visual's order; sorted by a value: that value's groups from the row-by-row evaluator
    let is_column: Vec<bool> = v
        .fields
        .iter()
        .map(|b| matches!(b.field, FieldRef::Column { .. }))
        .collect();
    let spec = order_spec(v, &is_column);
    let column = |i: usize| is_column.get(i).copied().unwrap_or(false);
    if counted && spec.first().is_none_or(|(at, _)| !column(*at)) {
        return Ok(None);
    }
    let values = spec.iter().take_while(|(at, _)| !column(*at)).count();
    let by_value = match spec.split_first() {
        Some((&(at, desc), _)) if !column(at) => {
            // (values, then columns: a value after a column orders the rows of one member)
            if !spec.iter().skip(values).all(|(j, _)| column(*j)) {
                return Ok(None);
            }
            let told = match every {
                true => of_every_value(ctx, v, q)?,
                false => valued(ctx, v, q, &is_column, (&spec, values), known)?,
            };
            match told {
                Some(rows) => Some((at, desc, rows)),
                None => return Ok(None),
            }
        }
        _ => None,
    };
    let mut eng = Engine::of_visual(ctx);
    // (its combinations are listed in that time too; an evaluation begun before the deadline has the preview's to finish)
    eng.max_time = until.saturating_add(visual_time());
    let (fields, columns, group_names) = visual_fields(&mut eng, v, q)?;
    let shown = v.fields.len();
    let groups = eng.group_cols.clone();
    if groups.is_empty() {
        return Ok(None);
    }
    // the visual's order of its grouping columns, each once
    let gspec: Option<Vec<(usize, bool)>> = spec
        .iter()
        .skip(values)
        .map(|(i, desc)| match fields.get(*i) {
            Some(Field::Group(g)) => Some((*g, *desc)),
            _ => None,
        })
        .collect();
    let Some(gspec) = gspec else {
        return Ok(None);
    };
    let order = each_once(&gspec);
    if order.len() != groups.len() {
        return Ok(None);
    }
    let mut base = eng.outer_ctx(q.filters)?;
    eng.visual_without_idle(&mut base, fields.iter().filter_map(Field::item));
    eng.set_groups_aside(&fields, &base)?;
    let valued = fields.iter().take(shown).any(|f| !matches!(f, Field::Group(_)));
    let narrowed = Narrowed::of(valued || q.conditions);
    // columns of several tables: the combinations the values' rows hold, not every crossing
    let mut met = None;
    // (where there is no memory to list some of the combinations of one table, its rows are walked)
    let home = groups
        .iter()
        .map(|g| eng.col_table(*g))
        .collect::<Result<HashSet<_>, _>>()?;
    let walks = !counted && home.len() == 1;
    let (mut rows, mut valued_alone) = (None, None);
    let followed =
        |eng: &mut Engine<'_, '_>| eng.can_follow(fields.iter().take(shown).filter_map(Field::item));
    if by_value.is_none() && valued && followed(&mut eng) {
        let items: Vec<_> = fields.iter().take(shown).filter_map(Field::item).collect();
        // (a window further down says how many rows there are, whatever their number)
        let most = match skip > 0 {
            true => MOST_GROUPS,
            false => super::max_column_candidates(),
        };
        let mut behind = eng.rows_behind(items.iter().copied(), &Env::new(), &base, &groups);
        // (a value that is there without a row: the combinations of one table are those of its own rows)
        let alone = match home.iter().copied().next() {
            Some(t) if behind.is_none() && home.len() == 1 && !eng.has_blank_row(t)? => Some(t),
            _ => None,
        };
        if counted && let Some(t) = alone {
            behind = Some(vec![t]);
        }
        if let Some(behind) = behind.clone() {
            let own = eng.of_own_rows(&items)?;
            let beside = own || eng.same_beside(&items);
            if counted {
                // (values of other rows too are made for the first cells alone, reading every row)
                let known = own || eng.fails_nowhere(&items)?;
                let told = match (known, behind.as_slice()) {
                    (true, [facts]) => eng.shown_cells(&items, *facts, &groups, (&base, most))?,
                    _ => None,
                };
                let kept = told.as_ref().and_then(|(_, kept)| kept.clone());
                rows = told.map(|(all, _)| all);
                let pages = if eng.ctx.st.near == Near::No {
                    PAGES
                } else {
                    PAGES_NEAR
                };
                if rows.is_none_or(|all| all <= n.saturating_sub(skip).saturating_mul(pages)) {
                    return Ok(None);
                }
                rows = rows.filter(|all| *all <= most);
                if skip > 0 && rows.is_none() {
                    return Ok(None);
                }
                valued_alone = kept;
            }
            let mut lists = base.child();
            lists.filters.extend(valued_alone);
            met = or_walked(
                Met::new(
                    &mut eng,
                    (&base, lists),
                    &groups,
                    &order,
                    (behind, beside, (n, walks)),
                ),
                walks,
            )?
            .flatten();
        } else if !counted
            && let Some((facts, shifts, own)) = eng.rows_shifted(items.iter().copied(), &base, &groups)
        {
            // (values of other days than the cell's)
            let moved = moved::Moved::new(&mut eng, &base, &groups, (facts, shifts, own))?;
            let beside = eng.same_beside(&items);
            if let Some(moved) = moved {
                met = Met::new(
                    &mut eng,
                    (&base, base.child()),
                    &groups,
                    &order,
                    (vec![facts], beside, (n, false)),
                )?;
                if let Some(met) = &mut met {
                    met.moved_by(&mut eng, moved)?;
                }
            }
        }
        if let (None, true, Some(t)) = (&met, walks, alone) {
            let bases = (&base, base.child());
            met = or_walked(
                Met::new(&mut eng, bases, &groups, &order, (vec![t], false, (n, true))),
                true,
            )?
            .flatten();
        }
    }
    if counted && met.is_none() {
        return Ok(None);
    }
    let too_long = |eng: &mut Engine<'_, '_>| -> Result<(), Fail> {
        let known = crossed && by_value.is_none() && eng.store.is_some();
        // (what tells it is not of the visual's own work: one that has just enough is shown)
        let (work, most) = (eng.work, std::mem::replace(&mut eng.max_work, u64::MAX));
        let long = match known {
            true => eng.walk_is_too_long((&base, narrowed), &groups, &order, most),
            false => Ok(false),
        };
        (eng.work, eng.max_work) = (work, most);
        match long? {
            true => super::unsupported(format!(
                "more than {} {}",
                super::max_column_candidates(),
                super::CANDIDATES_CAP
            )),
            false => Ok(()),
        }
    };
    let begun = |eng: &mut Engine<'_, '_>| -> Result<Option<Walk>, Fail> {
        too_long(eng)?;
        let under = eng.listed_under(&base, &groups)?;
        let lists = under.as_ref().unwrap_or(&base);
        let mut walk = eng.listing(valued, |eng| {
            Walk::new(eng, lists, &groups, &order, (n, narrowed))
        })?;
        // (measures of other days than the cell's: the rows of those days)
        if let Some(walk) = &mut walk
            && valued
        {
            let shown_values = fields.iter().take(shown).filter_map(Field::item);
            let led = eng.rows_shifted(shown_values, &base, &groups);
            walk.led = led.and_then(|(t, shifts, _)| walk.led_by(eng, (t, shifts), &base, &groups));
        }
        Ok(walk)
    };
    // (by a value that no row lacks, the rows are those of its groups)
    let told = by_value.as_ref().is_some_and(|(.., rows)| rows.valued);
    let mut walk = match met {
        Some(_) => None,
        None if told => None,
        None => begun(&mut eng)?,
    };
    if walk.is_none() && met.is_none() && !told {
        return Ok(None);
    }
    // the groups come in the visual's order: every grouping column but the last changes slower
    // than the next one, so a grouped aggregation keeps their filters in its cached scan's base
    let slow: Vec<ColId> = order
        .iter()
        .take(order.len().saturating_sub(1))
        .filter_map(|(g, _)| groups.get(*g).copied())
        .collect();
    eng.group_values = true;
    let named = |i: usize, e: Fail| super::super::in_field(v, q, i, e);
    let mut made = Made {
        kept: Vec::new(),
        n: n.saturating_sub(skip),
        before: skip,
        passed: 0,
        until,
        stopped: false,
        waiting: Vec::new(),
        at_once: 0,
        under: None,
        fields: &fields,
        shown,
        base: &base,
        groups: &groups,
        there: eng.groups_over_tables(&base, &groups, None)?,
        named: &named,
    };
    if let Some(met) = &mut met
        && !or_walked(met.run(&mut eng, &mut made), walks)?.unwrap_or(false)
    {
        // (more combinations than are listed: they are gone through one after the other)
        made.again();
        walk = match counted {
            true => None,
            false => begun(&mut eng)?,
        };
        if walk.is_none() {
            return Ok(None);
        }
    }
    #[cfg(test)]
    COUNTED.with(|n| n.set(n.get().saturating_add(usize::from(counted))));
    let total = match (by_value, walk) {
        (Some((.., rows)), None) => {
            // (they show nothing else: these are their rows)
            let same = rows.fields.iter().copied().eq(0..shown) && fields.len() == shown;
            let found = match same {
                true => None,
                false => rows.groups_of(&mut eng, n.saturating_add(1), &fields, &groups)?,
            };
            if !same && found.is_none() {
                return Ok(None);
            }
            let first = found.unwrap_or_default();
            if same {
                made.kept = rows.rows.iter().take(n.saturating_add(1)).cloned().collect();
            }
            let items: Vec<_> = fields.iter().take(shown).filter_map(Field::item).collect();
            if eng.same_beside(&items) {
                // (their values are what they are beside a filter on the cells' own)
                let mut under = base.child();
                under
                    .filters
                    .extend(eng.values_met(&groups, first.iter().map(Vec::as_slice))?);
                made.under = Some(under);
            } else {
                eng.wanted = wanted_of(&mut eng, &groups, first.iter())?;
            }
            for cand in &first {
                if !made.take(&mut eng, cand, false, None)? {
                    break;
                }
            }
            made.those_waiting(&mut eng)?;
            eng.wanted = Vec::new();
            match (rows.more, known) {
                (true, Some(most)) => {
                    let facts = eng.rows_behind(items.iter().copied(), &Env::new(), &base, &groups);
                    let Some([facts]) = facts.as_deref() else {
                        return Ok(None);
                    };
                    let told = eng.shown_cells(&items, *facts, &groups, (&base, most))?;
                    let told = match told {
                        None if rows.full => eng.rows_hold(*facts, &base, &groups, most)?,
                        told => told.map(|(all, _)| all),
                    };
                    bicraft_env::timings::mark("first rows by value: counted");
                    match told {
                        Some(all) if all <= most => Total::Counted(all),
                        Some(_) => Total::Over(n),
                        // (the whole says how many there are)
                        None => return Ok(None),
                    }
                }
                (true, None) => Total::Over(n),
                (false, _) => Total::Counted(rows.total),
            }
        }
        (_, None) => match rows {
            Some(all) if skip > 0 => Total::Window { before: skip, all },
            rows => rows.map_or(Total::All, Total::Counted),
        },
        (None, Some(mut walk)) => {
            eng.slow = slow;
            walk.run(&mut eng, &mut |eng, cand, held| made.take(eng, cand, held, None))?;
            made.those_waiting(&mut eng)?;
            Total::All
        }
        (Some((at, desc, rows)), Some(mut walk)) => {
            if !walk.strict() {
                *tied = known.is_none() && !every;
                return Ok(None);
            }
            // the groups whose value is not blank, in the visual's order: the first ones, and every
            // one when the blank ones are walked (up to `MAX_COUNTED`)
            let every = rows.total <= n;
            let read = match desc && !every {
                true => n,
                false if rows.rows.len() <= MAX_COUNTED.get() => rows.rows.len(),
                false => n,
            };
            // (sorted by several values, those whose values are all blank may come between others)
            let read = if values > 1 { rows.rows.len() } else { read };
            let Some(mut a) = rows.groups_of(&mut eng, read, &fields, &groups)? else {
                return Ok(None);
            };
            // when `a` holds every group whose value is not blank, the others are the groups with
            // a blank value, found without evaluating the groups of `a`: an ascending sort's
            // first rows, however many groups have a value
            let complete = a.len() >= rows.total;
            let known: HashSet<Vec<u32>> = match complete {
                true => a.iter().cloned().collect(),
                false => HashSet::new(),
            };
            // the rows before those whose values are all blank, and after them
            let before = match (values, desc) {
                (1, true) => a.len(),
                (1, false) => 0,
                _ => rows.before.min(a.len()),
            };
            if values > 1 && !complete && before < n {
                return Ok(None);
            }
            let mut after = a.split_off(before);
            a.truncate(n);
            after.truncate(n);
            let one = walk.held();
            // the groups of `a` are known before they are evaluated: a grouped scan by a grouping
            // column keeps their groups only (`Wanted`)
            let asked = wanted_of(&mut eng, &groups, a.iter().chain(&after))?;
            let valued_rows =
                |made: &mut Made<'_>, eng: &mut Engine<'_, '_>, rows: &[Vec<u32>]| -> Result<bool, Fail> {
                    eng.wanted = asked.clone();
                    let mut go = Ok(true);
                    for cand in rows {
                        let held = one && cand.iter().any(|c| *c != 0);
                        match made.take(eng, cand, held, None) {
                            Ok(true) => {}
                            other => {
                                go = other;
                                break;
                            }
                        }
                    }
                    let go = go.and_then(|go| Ok(made.those_waiting(eng)? && go));
                    eng.wanted = Vec::new();
                    go
                };
            let blank_rows =
                |made: &mut Made<'_>, eng: &mut Engine<'_, '_>, walk: &mut Walk| -> Result<bool, Fail> {
                    eng.slow = slow.clone();
                    let go = walk.run(
                        eng,
                        &mut |eng, cand, held| match complete && known.contains(cand) {
                            true => Ok(true),
                            false => made.take(eng, cand, held, Some(at)),
                        },
                    );
                    let go = go.and_then(|go| Ok(made.those_waiting(eng)? && go));
                    eng.slow = Vec::new();
                    go
                };
            let mut total = match every {
                true => Total::All,
                false => Total::Over(n),
            };
            if desc && values == 1 {
                // the values, largest first, then the blank ones
                if valued_rows(&mut made, &mut eng, &a)? && every {
                    blank_rows(&mut made, &mut eng, &mut walk)?;
                }
            } else if valued_rows(&mut made, &mut eng, &a)? && (values == 1 || complete) {
                // the blank values (sorted by one alone, before the others): none when every candidate has a value
                let none_blank = !every && walk.count(&mut eng)? == u128::try_from(rows.total).ok();
                if none_blank {
                    total = Total::Counted(rows.total);
                }
                let first = made.kept.len();
                if none_blank || blank_rows(&mut made, &mut eng, &mut walk)? {
                    // every blank one found: they and the groups with a value are all the rows
                    if complete && !made.stopped {
                        let blank = made.kept.len().saturating_sub(first);
                        total = Total::Counted(blank.saturating_add(rows.total));
                    }
                    valued_rows(&mut made, &mut eng, &after)?;
                }
            }
            total
        }
    };
    let total = made.total(total);
    Ok(Some(Grid {
        columns,
        is_group: fields.iter().map(|f| matches!(f, Field::Group(_))).collect(),
        groups: group_names,
        rows: made.kept,
        total,
    }))
}

/// What was made; `None` where there was no memory for it and the combinations can be walked instead (`walks`).
fn or_walked<T>(made: Result<T, Fail>, walks: bool) -> Result<Option<T>, Fail> {
    match made {
        Err(Fail::Miss(Miss::Error(why))) if walks && short_of_memory(&why) => Ok(None),
        made => made.map(Some),
    }
}

/// The rows of a visual sorted by a value: the row-by-row evaluator's rows of its grouping
/// columns and that value, sorted as the visual sorts them (the first ones, [`valued`]);
/// the field of the visual each of their cells is; how many there are.
struct Valued {
    rows: Vec<Vec<Out>>,
    fields: Vec<usize>,
    total: usize,
    /// How many of `rows` come before a row whose values are all blank.
    before: usize,
    /// Every row that the visual shows has a value there: none comes besides these.
    valued: bool,
    /// There are more than `total`, which are the first ones.
    more: bool,
    /// Each group that a row of the facts is in has a value.
    full: bool,
}

impl Valued {
    /// The codes of the grouping columns `groups` in the first `most` of the rows; `None`: a value is none of its column's.
    fn groups_of(
        &self,
        eng: &mut Engine<'_, '_>,
        most: usize,
        fields: &[Field],
        groups: &[ColId],
    ) -> Result<Option<Vec<Vec<u32>>>, Fail> {
        let mut all: Vec<Vec<u32>> = Vec::with_capacity(most.min(self.rows.len()));
        for row in self.rows.iter().take(most) {
            let mut cand = vec![0u32; groups.len()];
            for (p, j) in self.fields.iter().enumerate() {
                if let Some(Field::Group(gi)) = fields.get(*j) {
                    let (Some(c), Some(o)) = (groups.get(*gi), row.get(p)) else {
                        return Ok(None);
                    };
                    let Some(code) = eng.code_of(*c, &out_v(o))? else {
                        return Ok(None);
                    };
                    if let Some(slot) = cand.get_mut(*gi) {
                        *slot = code;
                    }
                }
            }
            all.push(cand);
        }
        Ok(Some(all))
    }
}

/// The values of each of `groups` that the candidates `cands` have: a grouped scan by one of them keeps their groups only.
fn wanted_of<'c>(
    eng: &mut Engine<'_, '_>,
    groups: &[ColId],
    cands: impl Iterator<Item = &'c Vec<u32>> + Clone,
) -> Result<Vec<Wanted>, Fail> {
    let mut asked = Vec::with_capacity(groups.len());
    for (gi, c) in groups.iter().enumerate() {
        let card = eng.col(*c)?.values.len();
        let codes = cands.clone().filter_map(|cand| cand.get(gi).copied());
        asked.extend(Wanted::new(*c, card, codes));
    }
    Ok(asked)
}

/// The rows of visual `v` (its fields: `is_column` when a grouping column) of which a value it is
/// sorted by is not blank, in its order `spec` (`values` of them first, then grouping columns only):
/// the row-by-row evaluator's rows of the grouping columns and these values alone, which are the general
/// evaluator's rows of that visual: the first `rows_per_visual`, or (ascending) up to
/// [`MAX_COUNTED`]. `None` when the row-by-row evaluator cannot compute them or count them.
fn valued(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    q: &Query<'_>,
    is_column: &[bool],
    (spec, values): (&[(usize, bool)], usize),
    known: Option<usize>,
) -> Result<Option<Valued>, Fail> {
    let by = spec.get(..values).unwrap_or_default();
    let keep: Vec<usize> = (0..v.fields.len())
        .filter(|j| by.iter().any(|(at, _)| at == j) || is_column.get(*j).copied().unwrap_or(false))
        .collect();
    let mut one = v.clone();
    one.fields = keep.iter().filter_map(|j| v.fields.get(*j).cloned()).collect();
    match bicraft_report::query::regenerate(v.visual_extra.get("query"), &one.fields) {
        Some(query) => {
            one.visual_extra.insert("query".into(), query);
        }
        None => {
            one.visual_extra.shift_remove("query");
        }
    }
    // the same order over the fields kept
    let is_col: Vec<bool> = keep
        .iter()
        .map(|j| is_column.get(*j).copied().unwrap_or(false))
        .collect();
    let want: Option<Vec<(usize, bool)>> = spec
        .iter()
        .map(|(j, desc)| keep.iter().position(|x| x == j).map(|p| (p, *desc)))
        .collect();
    if want.is_none_or(|w| order_spec(&one, &is_col) != w) {
        return Ok(None);
    }
    let q1 = Query {
        filters: q.filters,
        extra: &[],
        conditions: false,
    };
    let behind = value_of_each(ctx, v, q, values)?;
    if let (Some(alone), [by]) = (behind, by)
        && let Some(first) = near_first(ctx, (&one, &q1), &keep, *by, alone)?
    {
        return Ok(Some(first));
    }
    if known.is_some() {
        return Ok(None);
    }
    let valued = behind == Some(true);
    // ascending, every row (up to `MAX_COUNTED`): the groups whose value is blank, which sort
    // first, are then told apart without evaluating them
    let wide = PreviewLimits {
        rows_per_visual: ctx.limits.rows_per_visual.max(MAX_COUNTED.get()),
        ..*ctx.limits
    };
    let ascending = !valued && by.iter().any(|(_, desc)| !*desc);
    let limits = if ascending { &wide } else { ctx.limits };
    let mut c = Ctx {
        s: ctx.s,
        st: &mut *ctx.st,
        model: ctx.model,
        limits,
    };
    // the value of every group, held as columns in the visual's order
    let as_columns = std::mem::replace(&mut c.st.as_columns, AsColumns::wanted(true));
    let made = super::evaluate_among(&mut c, &one, &q1, Some(MOST_GROUPS));
    let held = c.st.as_columns.take();
    c.st.as_columns = as_columns;
    // the values that order the rows, by their place among the fields kept
    let of = |(at, desc): &(usize, bool)| keep.iter().position(|j| j == at).map(|p| (p, *desc));
    let order: Vec<(usize, bool)> = by.iter().filter_map(of).collect();
    let lang = c.text_order();
    let before = |rows: &[Vec<Out>]| {
        rows.partition_point(|row| {
            let first = order.iter().find_map(|(p, desc)| {
                let o = compare(lang, row.get(*p).unwrap_or(&Out::Blank), &Out::Blank);
                Some(if *desc { o.reverse() } else { o }).filter(|o| o.is_ne())
            });
            first == Some(std::cmp::Ordering::Less)
        })
    };
    let mut g = match made {
        Ok(g) => g,
        Err(Fail::Unsupported(r)) if r == crate::CANCELLED => return Err(Fail::Unsupported(r)),
        Err(_) => return Ok(None),
    };
    // (those without a value there are looked for among the others, which are not all held: every value is made instead)
    if ascending
        && matches!(g.total, Total::Counted(total) if total > limits.rows_per_visual)
        && let Some(whole) = of_every_value(ctx, v, q)?
    {
        return Ok(Some(whole));
    }
    if let (Some(held), Total::Counted(total)) = (held, &g.total) {
        let most = limits.rows_per_visual.min(held.len());
        let rows: Vec<Vec<Out>> = (0..most).map(|i| held.row(i)).collect();
        return Ok(Some(Valued {
            before: before(&rows),
            rows,
            fields: keep,
            total: *total,
            valued,
            more: false,
            full: false,
        }));
    }
    let total = match g.total {
        Total::All => g.rows.len(),
        Total::Counted(k) => k.max(g.rows.len()),
        Total::Over(_) | Total::Stopped(_) | Total::Window { .. } => return Ok(None),
    };
    Sorter::new(ctx, &one, &g.is_group, &g.groups).sort(&mut g.rows);
    Ok(Some(Valued {
        before: before(&g.rows),
        rows: g.rows,
        fields: keep,
        total,
        valued,
        more: false,
        full: false,
    }))
}

/// The first rows of `v` in its order, every value of every group made and held as columns; `None`: they are not.
fn of_every_value(ctx: &mut Ctx<'_>, v: &Visual, q: &Query<'_>) -> Result<Option<Valued>, Fail> {
    let n = ctx.limits.rows_per_visual;
    let as_columns = std::mem::replace(&mut ctx.st.as_columns, AsColumns::wanted(true));
    let made = super::evaluate_among(ctx, v, q, Some(MOST_GROUPS));
    let held = ctx.st.as_columns.take();
    ctx.st.as_columns = as_columns;
    let mut g = match made {
        Ok(g) => g,
        Err(Fail::Unsupported(r)) if r == crate::CANCELLED => return Err(Fail::Unsupported(r)),
        Err(_) => return Ok(None),
    };
    let most = n.saturating_add(1);
    let (rows, total) = match (held, g.total) {
        (Some(held), Total::Counted(total)) => {
            let rows = (0..held.len().min(most)).map(|i| held.row(i)).collect();
            (rows, total)
        }
        // (the first ones of them all, or all where these are few)
        (None, Total::Counted(_) | Total::All) => {
            Sorter::new(ctx, v, &g.is_group, &g.groups).sort(&mut g.rows);
            let total = match g.total {
                Total::Counted(total) => total.max(g.rows.len()),
                _ => g.rows.len(),
            };
            g.rows.truncate(most);
            (g.rows, total)
        }
        _ => return Ok(None),
    };
    if rows.len() < total.min(n) {
        return Ok(None);
    }
    #[cfg(test)]
    EVERY_VALUE.with(|n| n.set(n.get().saturating_add(1)));
    Ok(Some(Valued {
        before: rows.len(),
        rows,
        fields: (0..v.fields.len()).collect(),
        total,
        valued: true,
        more: false,
        full: false,
    }))
}

/// Whether the `values` fields that order the rows of `v` are all the values these show, so that each row has one; `false`: they show
/// others, but each has a row behind it in the one table that makes them all. `None`: a row may have neither.
fn value_of_each(ctx: &mut Ctx<'_>, v: &Visual, q: &Query<'_>, values: usize) -> Result<Option<bool>, Fail> {
    if q.conditions {
        return Ok(None);
    }
    let mut eng = Engine::of_visual(ctx);
    let (fields, ..) = visual_fields(&mut eng, v, q)?;
    let items: Vec<_> = fields
        .iter()
        .take(v.fields.len())
        .filter_map(Field::item)
        .collect();
    if items.len() == values {
        return Ok(Some(true));
    }
    let groups = eng.group_cols.clone();
    let base = eng.outer_ctx(q.filters)?;
    eng.set_groups_aside(&fields, &base)?;
    let behind = eng.rows_behind(items.into_iter(), &Env::new(), &base, &groups);
    Ok(behind.filter(|t| t.len() == 1).map(|_| false))
}

/// The first rows of `one`, a visual by the value at the place `at` of the whole one, made without the others; `None`: they are not
/// told so.
fn near_first(
    ctx: &mut Ctx<'_>,
    (one, q): (&Visual, &Query<'_>),
    keep: &[usize],
    (at, desc): (usize, bool),
    alone: bool,
) -> Result<Option<Valued>, Fail> {
    let n = ctx.limits.rows_per_visual;
    let Some(value) = keep.iter().position(|j| *j == at) else {
        return Ok(None);
    };
    let mut near = ByRows::new(n.saturating_add(1), desc, alone);
    loop {
        let as_columns = std::mem::replace(&mut ctx.st.as_columns, AsColumns::wanted(true));
        let made = super::evaluate_near(ctx, one, q, Some(MOST_GROUPS), Some(&mut near));
        let held = ctx.st.as_columns.take();
        ctx.st.as_columns = as_columns;
        let made = match made {
            Ok(made) => made,
            Err(Fail::Unsupported(r)) if r == crate::CANCELLED => return Err(Fail::Unsupported(r)),
            Err(_) => return Ok(None),
        };
        bicraft_env::timings::mark("first rows by value: values made");
        let most = n.saturating_add(1);
        let rows: Vec<Vec<Out>> = match held {
            Some(held) => (0..held.len().min(most)).map(|i| held.row(i)).collect(),
            // (too few to be held as columns)
            None => {
                let mut rows = made.rows;
                Sorter::new(ctx, one, &made.is_group, &made.groups).sort(&mut rows);
                rows.truncate(most);
                rows
            }
        };
        let last = rows.get(n).and_then(|row| row.get(value)).and_then(out_num);
        if !last.is_some_and(|x| near.holds(x)) {
            near.again(last);
        } else {
            return Ok(Some(Valued {
                full: near.is_full(),
                total: rows.len(),
                before: rows.len(),
                rows,
                fields: keep.to_vec(),
                valued: true,
                more: true,
            }));
        }
    }
}

/// The rows an export makes: the candidates' rows kept until one more than `n`, or until the
/// time budget `until` passes; and what evaluates a candidate (the visual's fields, how many
/// are shown, the outer filter context, the grouping columns).
struct Made<'f> {
    kept: Vec<Vec<Out>>,
    n: usize,
    /// The candidates before the rows wanted, each of which is a row, and how many of them were passed over.
    before: usize,
    passed: usize,
    until: Duration,
    stopped: bool,
    /// The candidates the plan by blocks is to be asked for together, with what [`Made::take`] is told of each, and how
    /// many it is asked for at a time: [`MORE`] times as many each time.
    waiting: Vec<Candidate>,
    at_once: usize,
    /// What those that wait are evaluated in instead of `base`: with a filter that says nothing more of them.
    under: Option<FCtx>,
    fields: &'f [Field],
    shown: usize,
    base: &'f FCtx,
    groups: &'f [ColId],
    /// The candidates that the visual's filters over several tables leave: no other is a row of it.
    there: super::together::GroupsHeld,
    /// The error of a field ([`candidate_row`]).
    named: &'f dyn Fn(usize, Fail) -> Fail,
}

/// A candidate's codes, whether one table's row holds it, and the field whose value has to be blank.
type Candidate = (Vec<u32>, bool, Option<usize>);

/// Candidates asked of the plan by blocks at first.
const AT_ONCE: usize = crate::preview::limit(1024, 3);

/// How many times as many candidates each time: whatever their number, a scan of the rows is most of the time.
const MORE: usize = 8;

impl Made<'_> {
    /// Forgets the rows made: they are to be made from the first one.
    fn again(&mut self) {
        self.kept.clear();
        self.passed = 0;
        self.waiting.clear();
        self.under = None;
        self.at_once = 0;
    }

    /// Takes a candidate (`held`: one table's row holds it), which waits for others: its row is kept unless every shown value
    /// is blank or, with `blank_at`, that field's value is not blank; `false` once the rows wanted are made or the time
    /// budget passed.
    fn take(
        &mut self,
        eng: &mut Engine<'_, '_>,
        cand: &[u32],
        held: bool,
        blank_at: Option<usize>,
    ) -> Result<bool, Fail> {
        if !self.there.all() {
            eng.tick(1)?;
            if !self.there.holds(cand) {
                return Ok(true);
            }
        }
        if self.passed < self.before {
            self.passed = self.passed.saturating_add(1);
            return Ok(true);
        }
        self.waiting.push((cand.to_vec(), held, blank_at));
        let wanted = self.n.saturating_add(1).saturating_sub(self.kept.len());
        match self.waiting.len() < wanted.min(self.at_once.max(AT_ONCE)) {
            true => Ok(true),
            false => self.those_waiting(eng),
        }
    }

    /// Takes the candidates that wait, in their order; `false` as [`Made::take`] says it.
    fn those_waiting(&mut self, eng: &mut Engine<'_, '_>) -> Result<bool, Fail> {
        let waiting = std::mem::take(&mut self.waiting);
        if waiting.is_empty() {
            return Ok(!self.stopped && self.kept.len() <= self.n);
        }
        if !self.kept.is_empty() && eng.start.elapsed() >= self.until {
            self.stopped = true;
            return Ok(false);
        }
        #[cfg(test)]
        {
            ASKED.with(|n| n.set(n.get().saturating_add(waiting.len())));
            NARROWED.with(|n| n.set(n.get().saturating_add(usize::from(self.under.is_some()))));
        }
        self.at_once = waiting.len().saturating_mul(MORE);
        let mut cells = Combos::with_capacity(self.groups.len(), waiting.len());
        waiting.iter().for_each(|(cand, ..)| cells.push(cand));
        // (they have the time of an export, as one after the other)
        let most = std::mem::replace(&mut eng.max_work, u64::MAX);
        let base = self.under.as_ref().unwrap_or(self.base);
        let made = eng.with_groups(|eng| planned_columns(eng, self.fields, base, self.groups, &cells));
        eng.max_work = most;
        let made = match made {
            Some(Ok(made)) => made,
            Some(Err(Fail::Unsupported(_))) if !self.kept.is_empty() && eng.start.elapsed() >= self.until => {
                self.stopped = true;
                return Ok(false);
            }
            Some(Err(e)) => return Err(e),
            // (no field is a value)
            None => {
                for (cand, _, blank_at) in &waiting {
                    let row = row_of(eng, self.fields, self.shown, self.groups, cand, |_, _, _| {
                        super::internal()
                    })?;
                    self.keep(row, *blank_at);
                    if self.kept.len() > self.n {
                        return Ok(false);
                    }
                }
                return Ok(true);
            }
        };
        for (i, (cand, _, blank_at)) in waiting.iter().enumerate() {
            let named = self.named;
            let row = row_of(eng, self.fields, self.shown, self.groups, cand, |_, f, _| {
                made.at(f, i).map_err(|e| named(f, e))
            })?;
            self.keep(row, *blank_at);
            if self.kept.len() > self.n {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Keeps the row of a candidate, unless `blank_at` is a field of it that has a value.
    fn keep(&mut self, row: Option<Vec<Out>>, blank_at: Option<usize>) {
        let there = |row: &Vec<Out>| blank_at.is_none_or(|i| row.get(i).is_none_or(|o| *o == Out::Blank));
        self.kept.extend(row.filter(there));
    }

    /// The grid's total: `done` when neither the rows wanted (unless `done` counts the rows) nor
    /// the time budget stopped it.
    fn total(&self, done: Total) -> Total {
        if self.stopped {
            Total::Stopped(self.until)
        } else if self.kept.len() > self.n && !matches!(done, Total::Counted(_) | Total::Window { .. }) {
            Total::Over(self.n)
        } else {
            done
        }
    }
}

/// The combinations of a visual's columns of several tables that some row of its values holds
/// ([`Engine::held_combos`]), read in the visual's order: at 10 M rows, a day's customers with 2,000 products
/// and 200 stores are 400,000 crossings each, nearly all without a value. Those of the first values of the first column in
/// that order come before all others: they are listed and evaluated alone, then those of more values while rows are lacking.
struct Met<'f> {
    base: &'f FCtx,
    /// The filters that the combinations are listed under: those of the visual, and that of the rows where a value is.
    lists: FCtx,
    groups: &'f [ColId],
    behind: Vec<TabId>,
    /// The values of a combination are what they are beside a filter on its own value of a column ([`Engine::same_beside`]).
    own: bool,
    /// Each column in the visual's order: its place in a combination, whether its values may not tie where the combinations of
    /// some values of the first column are listed alone.
    columns: Vec<(usize, Column, bool)>,
    /// The first of them, the ranks of its values (of its first ones, where all would cost much), and how many rows the values
    /// before each of these ranks have (one more than there are ranks) of `rows`; empty: all are listed at once.
    first: ColId,
    ranks: Ranks,
    before: Vec<u64>,
    rows: usize,
    /// Whether the combinations of some values of the first column may be listed alone.
    alone: bool,
    /// The tables of other columns that a filter of the first one reaches, and the filters their members are listed under:
    /// those of the visual alone, or the values that the first ones leave out would have fewer of them.
    members: Option<(Vec<TabId>, Rc<FCtx>)>,
    /// Where values read other days than the cell's: the members of the days that read each.
    moved: Option<moved::Moved>,
}

/// Combinations listed, and the ranks of their codes: for each column in the visual's order, its place.
struct Placed<'m> {
    cells: Combos,
    ranked: Vec<(usize, Cow<'m, Ranks>)>,
}

/// A combination's rank key, then its place in the list, which orders those that tie.
type Place = (u128, u32);

/// What the combinations of some values of the first column are ([`Met::listed`]).
enum Of<'m> {
    Listed(Placed<'m>),
    /// More than are listed.
    TooMany,
    /// Two values tie in a column where their order is that of all the rows.
    Tied,
}

impl<'f> Met<'f> {
    /// `None` when the ranks do not fit a key; or when the rows of one table can be walked (`walks`), which lists them once,
    /// unless one of its columns is of many texts, not in order yet.
    fn new(
        eng: &mut Engine<'_, '_>,
        (base, lists): (&'f FCtx, FCtx),
        groups: &'f [ColId],
        order: &[(usize, bool)],
        (behind, own, (n, walks)): (Vec<TabId>, bool, (usize, bool)),
    ) -> Result<Option<Met<'f>>, Fail> {
        let mut columns = Vec::with_capacity(order.len());
        let mut span = Some(1u128);
        for (g, desc) in order {
            let Some(c) = groups.get(*g).copied() else {
                return Ok(None);
            };
            let t = eng.col_table(c)?;
            let table = eng.tabs.get(t).map(|x| x.name.clone()).unwrap_or_default();
            let column = eng.cols.get(c).map(|i| i.name.clone()).unwrap_or_default();
            let data = eng.col(c)?;
            let card = u32::try_from(data.values.len()).ok();
            span = span
                .zip(card)
                .and_then(|(s, n)| s.checked_mul(u128::from(n.max(1))));
            columns.push((*g, (table, column, data, *desc), false));
        }
        let first = order.first().and_then(|(g, _)| groups.get(*g)).copied();
        let (Some(first), Some(_), Some((_, column, _))) = (first, span, columns.first()) else {
            return Ok(None);
        };
        let texts = |eng: &Engine<'_, '_>, at: usize, column: &Column| {
            let c = groups.get(at).copied();
            c.is_some_and(|c| eng.col_type(c) == Some(DataType::String)) && dear(eng.ctx, column)
        };
        if walks && !columns.iter().any(|(at, column, _)| texts(eng, *at, column)) {
            return Ok(None);
        }
        let mut rows = 0usize;
        for t in &behind {
            rows = rows.saturating_add(eng.rows(*t)?);
        }
        // (a text of more values than are counted: its first ones, without putting the others in order)
        let some =
            match column.2.values.len() > COUNTED_VALUES && eng.col_type(first) == Some(DataType::String) {
                true => {
                    let wanted = (rows_at_first(n) as u128).saturating_mul(column.2.values.len() as u128);
                    let take = wanted.div_ceil(rows.max(1) as u128).saturating_add(1);
                    Ranks::first(eng.ctx, column, usize::try_from(take).unwrap_or(usize::MAX))
                }
                false => None,
            };
        let Some(ranks) = some.or_else(|| Ranks::all(eng.ctx, column)) else {
            return Ok(None);
        };
        let mut met = Met {
            base,
            lists,
            groups,
            behind,
            own,
            columns,
            first,
            ranks,
            before: Vec::new(),
            rows,
            members: None,
            alone: false,
            moved: None,
        };
        met.alone = met.by_values(eng)?;
        met.before = met.rows_before(eng)?;
        Ok(Some(met))
    }

    /// The combinations are those that the rows have by the days `moved` tells, listed alone by the first values.
    fn moved_by(&mut self, eng: &mut Engine<'_, '_>, moved: moved::Moved) -> Result<(), Fail> {
        self.alone = true;
        // (they come in no order of their own: a tie has no first)
        self.columns.iter_mut().for_each(|(_, _, strict)| *strict = true);
        self.moved = Some(moved);
        self.before = self.rows_before(eng)?;
        Ok(())
    }

    /// Whether the combinations of the first values of the first column can be listed alone: a filter of these that reaches the
    /// table of another column leaves some of its members out, unless they are listed without it ([`Met::members`]).
    fn by_values(&mut self, eng: &mut Engine<'_, '_>) -> Result<bool, Fail> {
        let home = eng.col_table(self.first)?;
        let mut apart = Vec::new();
        for (at, column, strict) in &mut self.columns {
            let Some(g) = self.groups.get(*at) else {
                return Ok(false);
            };
            let t = eng.col_table(*g)?;
            if t == home || !eng.reach(self.base, t)?.get(home).copied().unwrap_or(true) {
                continue;
            }
            // (of the one table whose rows make the values, a row has both; its values of one rank come in the order of their
            // first rows, which are others among those of the first values)
            if self.behind == [t] {
                *strict = true;
                if !dear(eng.ctx, column) && Ranks::all(eng.ctx, column).is_none_or(|r| r.tie()) {
                    return Ok(false);
                }
            } else if !apart.contains(&t) {
                apart.push(t);
            }
        }
        if apart.is_empty() {
            return Ok(true);
        }
        // (each row behind the values has its members of each, one or several: it alone tells which of them the first values have)
        for t in &self.behind {
            if apart.contains(t) || !eng.leads_to(*t, self.base, self.groups)? {
                return Ok(false);
            }
        }
        self.members = Some((apart, Rc::new(self.base.child())));
        Ok(true)
    }

    /// [`Met::before`].
    fn rows_before(&self, eng: &mut Engine<'_, '_>) -> Result<Vec<u64>, Fail> {
        let last = self.ranks.last();
        if !self.alone || self.rows < LISTED_WHOLE || last == 0 {
            return Ok(Vec::new());
        }
        let card = self
            .columns
            .first()
            .map_or(0, |(_, (.., data, _), _)| data.values.len());
        let mut before = vec![0u64; last.saturating_add(2)];
        let read = match &self.moved {
            Some(moved) => moved.rows_of(eng, self.groups, self.first)?,
            None => None,
        };
        if card > COUNTED_VALUES && read.is_none() {
            // (of its first values alone, as many as if they were all)
            let values = match &self.ranks {
                Ranks::All(_) => last.saturating_add(1),
                Ranks::Some { .. } => card,
            };
            let of = |i: usize| (self.rows as u128).saturating_mul(i as u128) / (values as u128);
            (0..)
                .zip(&mut before)
                .for_each(|(i, b)| *b = u64::try_from(of(i)).unwrap_or(u64::MAX));
            return Ok(before);
        }
        let counts = match read {
            Some(read) => Some(read),
            None => eng.rows_behind_codes(&self.behind, self.first, &self.lists)?,
        };
        let Some(counts) = counts else {
            return Ok(Vec::new());
        };
        for (code, n) in counts {
            let at = self.ranks.of(code).map(|r| (r as usize).saturating_add(1));
            if let Some(slot) = at.and_then(|at| before.get_mut(at)) {
                *slot = slot.saturating_add(n);
            }
        }
        let mut all = 0u64;
        for b in &mut before {
            all = all.saturating_add(*b);
            *b = all;
        }
        Ok(before)
    }

    /// The ranks of the first column after `from` whose values have some `rows` rows, one at least; `None`: they have most of
    /// those left, and all are listed at once.
    fn ranks_for(&mut self, eng: &mut Engine<'_, '_>, from: usize, rows: u64) -> Result<Option<usize>, Fail> {
        let short = |met: &Met<'_>| {
            let upto = met.before.get(from).map(|done| done.saturating_add(rows));
            matches!(met.ranks, Ranks::Some { .. })
                && upto.is_none_or(|upto| met.before.last().is_none_or(|b| *b < upto))
        };
        if short(self) {
            // (the first ones were not enough)
            let ranks = match self.columns.first() {
                Some((_, column, _)) => Ranks::all(eng.ctx, column),
                None => None,
            };
            let Some(ranks) = ranks else {
                return super::internal();
            };
            self.ranks = ranks;
            self.before = self.rows_before(eng)?;
        }
        Ok(self.upto(from, rows))
    }

    fn upto(&self, from: usize, rows: u64) -> Option<usize> {
        let (done, last) = (self.before.get(from)?, self.before.last()?);
        let all = match &self.ranks {
            Ranks::All(_) => *last,
            Ranks::Some { .. } => self.rows as u64,
        };
        let upto = done.saturating_add(rows);
        let to = self.before.partition_point(|b| *b < upto);
        let to = to.max(from.saturating_add(1));
        let read = self.before.get(to)?.saturating_sub(*done);
        (read <= all.saturating_sub(*done) / 2).then_some(to)
    }

    /// Hands the combinations to `made` in order until it has its rows; `false`: some values have more than are listed.
    fn run(&mut self, eng: &mut Engine<'_, '_>, made: &mut Made<'_>) -> Result<bool, Fail> {
        let n = made.n.saturating_add(made.before);
        let (mut from, mut rows) = (0usize, rows_at_first(n) as u64);
        if made.before > 0 {
            // (as many are passed over, whatever their number)
            rows = rows.max(n.saturating_add(n / 4) as u64);
        }
        if let Some(moved) = &self.moved
            && moved.place_of(self.groups, self.first).is_none()
        {
            // (each row makes as many combinations as members read its day: the rows of a day are counted so)
            rows = (rows / moved.each().max(1) as u64).max(1);
        }
        loop {
            // (nearly each of them has a value: one reading of the rows for all those wanted)
            made.at_once = usize::MAX;
            let to = self.ranks_for(eng, from, rows)?;
            let mut under = None;
            let mut first = None;
            if from > 0 || to.is_some() {
                let within = |r: u32| r as usize >= from && to.is_none_or(|to| (r as usize) < to);
                let codes: Vec<u32> = self
                    .ranks
                    .each()
                    .filter(|(_, r)| within(*r))
                    .map(|(code, _)| code)
                    .collect();
                eng.tick(self.ranks.span())?;
                if codes.is_empty() {
                    return Ok(true);
                }
                let mut narrowed = self.lists.child();
                narrowed.filters.push(eng.codes_filter(self.first, &codes)?);
                under = Some(narrowed);
                first = Some(codes);
                #[cfg(test)]
                BY_VALUES.with(|n| n.set(n.get().saturating_add(1)));
            }
            let placed = match self.listed(eng, under.as_ref(), first.as_deref())? {
                Of::Listed(placed) => placed,
                Of::TooMany => return Ok(false),
                // (every one at once would tie as well)
                Of::Tied if self.moved.is_some() => return Ok(false),
                Of::Tied => {
                    made.again();
                    self.alone = false;
                    self.before.clear();
                    from = 0;
                    continue;
                }
            };
            made.under = under.filter(|_| self.own);
            let go = placed.run(eng, n, &mut |eng, cand| made.take(eng, cand, false, None))?;
            let go = made.those_waiting(eng)? && go;
            match to {
                Some(to) if go => from = to,
                _ => return Ok(true),
            }
            rows = rows.saturating_mul(4);
            #[cfg(test)]
            FURTHER.with(|n| n.set(n.get().saturating_add(1)));
        }
    }

    /// The combinations under `narrowed`, the values of the first column that are listed alone (their codes: `first`), or all of
    /// them.
    fn listed(
        &self,
        eng: &mut Engine<'_, '_>,
        narrowed: Option<&FCtx>,
        first: Option<&[u32]>,
    ) -> Result<Of<'_>, Fail> {
        if let Some(moved) = &self.moved {
            let first = first.map(|codes| (self.first, codes));
            return match moved.listed(eng, self.groups, first)? {
                Some(cells) if u32::try_from(cells.len()).is_ok() => self.placed(eng, cells, true),
                _ => Ok(Of::TooMany),
            };
        }
        let most = std::mem::replace(&mut eng.max_candidates, MOST_GROUPS);
        eng.members_of = self.members.clone().filter(|_| narrowed.is_some());
        let cells = eng.listing(true, |eng| {
            let fc = narrowed.unwrap_or(&self.lists);
            eng.combos_shown(fc, self.groups, Narrowed::Own, Some(&self.behind))
        });
        eng.members_of = None;
        eng.max_candidates = most;
        let cells = match cells {
            Ok(cells) if u32::try_from(cells.len()).is_ok() => cells,
            Ok(_) => return Ok(Of::TooMany),
            Err(Fail::Unsupported(r)) if r.ends_with(super::CANDIDATES_CAP) => return Ok(Of::TooMany),
            Err(e) => return Err(e),
        };
        self.placed(eng, cells, narrowed.is_some())
    }

    /// `cells` and the ranks of their codes; `some`: they are not all of them, or not in the order of the whole.
    fn placed(&self, eng: &mut Engine<'_, '_>, cells: Combos, some: bool) -> Result<Of<'_>, Fail> {
        let mut ranked = Vec::with_capacity(self.columns.len());
        for (i, (at, column, strict)) in self.columns.iter().enumerate() {
            if i == 0 {
                if self.moved.is_some() && self.ranks.tie() {
                    return Ok(Of::Tied);
                }
                ranked.push((*at, Cow::Borrowed(&self.ranks)));
                continue;
            }
            let width = cells.width.max(1);
            let codes = match dear(eng.ctx, column) {
                true => cells.codes.iter().skip(*at).step_by(width).copied().collect(),
                false => Vec::new(),
            };
            let _held = eng.charge_bytes(
                &|| "the values to put in order".into(),
                codes.len().saturating_mul(16),
            )?;
            let Some(ranks) = Ranks::among(eng.ctx, column, codes) else {
                return super::internal();
            };
            if *strict && some && ranks.tie() {
                return Ok(Of::Tied);
            }
            ranked.push((*at, Cow::Owned(ranks)));
        }
        Ok(Of::Listed(Placed { cells, ranked }))
    }
}

impl Placed<'_> {
    /// Hands the combinations to `f` in order until it returns `false`, those of `n` rows first, then twice as many each time;
    /// `false` then.
    fn run<F>(&self, eng: &mut Engine<'_, '_>, n: usize, f: &mut F) -> Result<bool, Fail>
    where
        F: FnMut(&mut Engine<'_, '_>, &[u32]) -> Result<bool, Fail>,
    {
        let (mut after, mut m) = (None, first_batch(n));
        loop {
            eng.tick(self.cells.len())?;
            let bytes = m.min(self.cells.len()).saturating_mul(size_of::<Place>());
            let _held = eng.charge_bytes(&|| format!("the order of {m} rows"), bytes.saturating_mul(2))?;
            let first = self.first(after, m);
            for (_, i) in &first {
                if !f(eng, self.codes(*i as usize))? {
                    return Ok(false);
                }
            }
            match first.last() {
                Some(last) if first.len() >= m => after = Some(*last),
                _ => return Ok(true),
            }
            m = m.saturating_mul(2);
        }
    }

    /// The codes of combination `i`.
    fn codes(&self, i: usize) -> &[u32] {
        let width = self.cells.width;
        let from = i.saturating_mul(width);
        self.cells
            .codes
            .get(from..from.saturating_add(width))
            .unwrap_or(&[])
    }

    /// The `m` first places after `after`, in order.
    fn first(&self, after: Option<Place>, m: usize) -> Vec<Place> {
        let cut = |found: &mut Vec<Place>| {
            if let Some(last) = m.checked_sub(1).filter(|last| *last < found.len()) {
                found.select_nth_unstable(last);
                found.truncate(m);
            }
        };
        let room = m.saturating_mul(2);
        let mut found: Vec<Place> = Vec::with_capacity(room.min(self.cells.len()));
        let spans: Vec<u128> = self.ranked.iter().map(|(_, r)| r.span() as u128).collect();
        // no place past the greatest of `m` found is one of the first
        let mut most: Option<Place> = None;
        for i in 0..self.cells.len() {
            let codes = self.codes(i);
            let key = self
                .ranked
                .iter()
                .zip(&spans)
                .fold(0u128, |k, ((g, ranks), span)| {
                    let own = codes.get(*g).and_then(|c| ranks.of(*c)).unwrap_or(0);
                    k.saturating_mul(*span).saturating_add(u128::from(own))
                });
            let place = (key, u32::try_from(i).unwrap_or(u32::MAX));
            if after.is_some_and(|a| place <= a) || most.is_some_and(|most| place > most) {
                continue;
            }
            found.push(place);
            if found.len() >= room {
                cut(&mut found);
                most = found.iter().max().copied();
            }
        }
        cut(&mut found);
        found.sort_unstable();
        found
    }
}

/// A run of tied combinations of one table: its rank key and its combinations (first row, or
/// code, where the general evaluator lists them so; key of their codes), in the general
/// evaluator's order.
type Block = (u128, Vec<(u64, u128)>);

/// A row's rank key, its combination's key and its place among tied combinations.
type Offered = (u128, u128, u64);

/// Rows of a table from which those of its first ranks are found before any key is made.
const MANY_ROWS: usize = crate::preview::limit(1 << 18, 256);

/// A run of one table's grouping columns in the visual's order: the table, its columns so far
/// (grouping column, descending), and for a table met before the run before it and how many of
/// the columns are that run's ([`Level::prefix`]).
type Run = (TabId, Vec<(usize, bool)>, Option<(usize, usize)>);

/// The candidates of a visual in its order of its grouping columns: one [`Level`] per run of a
/// table's columns in that order, crossed level by level (a table met again: within the
/// combination its last run picked).
struct Walk {
    levels: Vec<Level>,
    /// The levels in the order the general evaluator crosses the tables (of their first grouping
    /// field): the order of combinations that tie on every column.
    ties: Vec<usize>,
    width: usize,
    n: usize,
    /// The rows of the last level that may have a value, by what the levels before it picked.
    led: Option<Led>,
    /// The memory of its levels' numbered combinations ([`Folded`]).
    _held: Vec<super::mem::Charge>,
}

/// The filters under which a value may read a row of the last level's table: those of the levels before it, as they
/// are and shifted ([`Shift`]). Of a day crossed with every sale, the sales of that day and of the same day a month
/// before are the cells to evaluate: at 30,000 sales, 60 of 30,000 (G1114). A condition on a column of the level
/// (`Sales[Channel] = "Web"`) is met by the rows that have, in its other columns, what a row that meets it has.
struct Led {
    /// Each with the rows told apart by the columns of the level it does not replace; `None`: by the row itself.
    shifts: Vec<(Shift, Option<Classes>)>,
    base: FCtx,
    groups: Vec<ColId>,
}

/// The class of each row: rows of the same values share one. A few others may share it too, which are looked at for
/// nothing: telling them apart takes a table of the values, 0.6 GB for 9 million rows.
struct Classes {
    of: Vec<u32>,
    /// A power of two that the classes are under.
    n: usize,
    _held: super::mem::Charge,
}

/// Classes for each row, at least: with four, under a quarter of the rows to leave out are looked at for nothing.
const CLASSES: usize = 4;

/// Most combinations of the levels before the last one, for each of which its rows are read.
const MOST_LED: u128 = 20_000;

/// One table's combinations of its grouping columns, among the rows that the whole table's candidates come from
/// ([`Engine::narrowed_to`]).
struct Level {
    table: TabId,
    /// The grouping columns (indexes into the visual's), in the visual's order.
    cols: Vec<usize>,
    reaches: Vec<Reach>,
    /// Each column's ranks in the visual's order (tied values share one).
    ranked: Vec<Ranked>,
    /// Each column's number of codes: the radix of a combination's key of codes.
    cards: Vec<u128>,
    /// No two values of a column tie: a rank key is one combination.
    strict: bool,
    /// The general evaluator lists the combinations by code, not by first row.
    by_code: bool,
    /// Columns of too many values for a key: each row's combination, numbered.
    folded: Option<Folded>,
    /// Its rows are those that the filters on its own columns leave: another filter may leave none of a combination's.
    own: bool,
    mask: Option<Arc<Vec<bool>>>,
    rows: usize,
    /// The blank row is a candidate.
    blank: bool,
    /// Every block, when one pass read them all.
    all: Option<Arc<Vec<Block>>>,
    /// A run of a table met before in the order: the level of its last run there and how many of
    /// `cols` are that run's (the first ones); its combinations are walked within the one picked
    /// there.
    prefix: Option<(usize, usize)>,
    /// The last run of its table: it holds all of the table's grouping columns.
    last: bool,
    /// The blocks within several combinations of the run before, one after the other, that one reading gave.
    ahead: Option<Ahead>,
}

/// The blocks of a level ([`Walk::blocks`]) within each combination of its earlier columns from the rank key `from` on, before `to`.
/// At a moment the pressures are the same for every sensor crossed with it, and those of the next moments follow them.
struct Ahead {
    from: u128,
    to: Option<u128>,
    blocks: Vec<Block>,
}

/// Combinations that a reading of a table's rows gives at least, where as many follow.
const AHEAD: usize = crate::preview::limit(1 << 14, 8);

/// The combinations of a table's columns, numbered in the order of a key that 128 bits would not hold: 17 columns of a
/// table of flights take some 150 (G1114).
struct Folded {
    /// The number of each row's ranks, then the blank row's.
    ranks: Vec<u32>,
    /// The number of each row's codes, where values tie, then the blank row's.
    codes: Option<Vec<u32>>,
    /// The first row that has each combination (its codes' number, else its ranks'); past the rows, the blank one.
    first: Vec<u32>,
}

impl Folded {
    /// Of a table of `rows` rows; `None`: too many of them.
    fn of(
        eng: &mut Engine<'_, '_>,
        reaches: &[Reach],
        ranked: &[Ranked],
        strict: bool,
        rows: usize,
    ) -> Result<Option<(Folded, super::mem::Charge)>, Fail> {
        if u32::try_from(rows).is_err() {
            return Ok(None);
        }
        // (a key and its place among the others for each row, then the numbers)
        let bytes = rows.saturating_mul(2 * size_of::<u128>() + 3 * size_of::<u32>());
        let held = eng.charge_bytes(&|| format!("the combinations of {rows} rows"), bytes)?;
        let place = |k: usize, code: u32| {
            let rank = ranked.get(k).and_then(|(ranks, _)| ranks.0.get(code as usize));
            rank.copied().unwrap_or(0)
        };
        let ranks = Folded::numbers(eng, reaches, rows, &place)?;
        let codes = match strict {
            true => None,
            false => Some(Folded::numbers(eng, reaches, rows, &|_, code| code)?),
        };
        let of = codes.as_ref().unwrap_or(&ranks);
        let mut first = vec![0u32; of.iter().max().map_or(0, |m| (*m as usize).saturating_add(1))];
        for (row, n) in of.iter().enumerate().rev() {
            if let Some(first) = first.get_mut(*n as usize) {
                *first = u32::try_from(row).unwrap_or(u32::MAX);
            }
        }
        Ok(Some((Folded { ranks, codes, first }, held)))
    }

    /// Each row's combination of what `place` gives of the codes of the columns `reaches`, as its number in their order, then
    /// the blank row's: a key as long as it holds, then its number in its place where the next column would not fit.
    fn numbers(
        eng: &mut Engine<'_, '_>,
        reaches: &[Reach],
        rows: usize,
        place: &dyn Fn(usize, u32) -> u32,
    ) -> Result<Vec<u32>, Fail> {
        let mut keys = vec![0u128; rows.saturating_add(1)];
        let mut span = 1u128;
        let mut codes = vec![0u32; GROUP_BLOCK.min(rows)];
        let mut buf = Vec::new();
        for (k, reach) in reaches.iter().enumerate() {
            eng.tick(rows)?;
            let card = reach.data.values.len().max(1) as u128;
            span = match span.checked_mul(card) {
                Some(span) => span,
                None => {
                    let (numbers, distinct) = numbered(&keys);
                    (keys.iter_mut().zip(numbers)).for_each(|(key, n)| *key = u128::from(n));
                    (distinct as u128).saturating_mul(card)
                }
            };
            let next = |key: &mut u128, code: u32| {
                *key = key
                    .saturating_mul(card)
                    .saturating_add(u128::from(place(k, code)));
            };
            let (own, blank) = keys.split_at_mut(rows);
            for (b, keys) in own.chunks_mut(GROUP_BLOCK).enumerate() {
                let Some(codes) = codes.get_mut(..keys.len()) else {
                    break;
                };
                reach.fill(b.saturating_mul(GROUP_BLOCK), codes, &mut buf);
                for (key, code) in keys.iter_mut().zip(codes.iter()) {
                    next(key, *code);
                }
            }
            blank.iter_mut().for_each(|key| next(key, 0));
        }
        eng.tick(rows)?;
        Ok(numbered(&keys).0)
    }

    /// The numbers of row `row`, the blank one past the others: its ranks', and its combination's.
    fn keys(&self, row: usize) -> (u128, u128) {
        let of = |v: &Vec<u32>| v.get(row).copied().map_or(0, u128::from);
        let rank = of(&self.ranks);
        (rank, self.codes.as_ref().map_or(rank, of))
    }
}

/// The place of each key among the different ones, and how many these are.
fn numbered(keys: &[u128]) -> (Vec<u32>, usize) {
    let mut sorted = keys.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let place = |key: &u128| {
        let at = sorted.binary_search(key).unwrap_or(0);
        u32::try_from(at).unwrap_or(u32::MAX)
    };
    (keys.iter().map(place).collect(), sorted.len())
}

impl Walk {
    /// The walk over `groups` in `order` (grouping column, descending) under `base`; `None` when
    /// a table's columns are not together in `order` and their ranks do not fit a key.
    fn new(
        eng: &mut Engine<'_, '_>,
        base: &FCtx,
        groups: &[ColId],
        order: &[(usize, bool)],
        (n, narrowed): (usize, Narrowed),
    ) -> Result<Option<Walk>, Fail> {
        // runs of one table's columns; a table met again (an order that interleaves tables) gets
        // a run of its columns so far, walked within the combination its last run picked
        let mut runs: Vec<Run> = Vec::new();
        for (g, desc) in order {
            let Some(c) = groups.get(*g).copied() else {
                return Ok(None);
            };
            let t = eng.col_table(c)?;
            if let Some((lt, cols, _)) = runs.last_mut()
                && *lt == t
            {
                cols.push((*g, *desc));
            } else if let Some(at) = runs.iter().rposition(|(lt, _, _)| *lt == t) {
                let Some((_, before, _)) = runs.get(at) else {
                    return Ok(None);
                };
                let mut cols = before.clone();
                let len = cols.len();
                cols.push((*g, *desc));
                runs.push((t, cols, Some((at, len))));
            } else {
                runs.push((t, vec![(*g, *desc)], None));
            }
        }
        let interleaved = runs.iter().any(|(_, _, p)| p.is_some());
        let mut crossed: Vec<TabId> = Vec::new();
        for c in groups {
            let t = eng.col_table(*c)?;
            if !crossed.contains(&t) {
                crossed.push(t);
            }
        }
        // the combinations that tie are those of each table's last run; the blocks of the others hold one
        let last_of = |t: &TabId| runs.iter().rposition(|(lt, _, _)| lt == t);
        let lasts: Vec<usize> = crossed.iter().filter_map(last_of).collect();
        let others = (0..runs.len()).filter(|i| !lasts.contains(i));
        let ties: Vec<usize> = others.chain(lasts.iter().copied()).collect();
        let lasts: Vec<bool> = (0..runs.len()).map(|i| lasts.contains(&i)).collect();
        let mut held = Vec::new();
        let mut levels = Vec::with_capacity(runs.len());
        for ((t, cols, prefix), last) in runs.into_iter().zip(lasts) {
            let table = eng.tabs.get(t).map(|x| x.name.clone()).unwrap_or_default();
            let mut spec = Vec::with_capacity(cols.len());
            let mut ids = Vec::with_capacity(cols.len());
            for (g, desc) in &cols {
                let Some(c) = groups.get(*g).copied() else {
                    return Ok(None);
                };
                let data = eng.col(c)?;
                let column = eng.cols.get(c).map(|i| i.name.clone()).unwrap_or_default();
                spec.push((table.clone(), column, data, *desc));
                ids.push(c);
            }
            let Some((ranked, strict, fits)) = rank_each(eng.ctx, &spec) else {
                return Ok(None);
            };
            // (a run is walked within the key of the one before it)
            if interleaved && !fits {
                return Ok(None);
            }
            // values that tie, in a run that another of its table follows: it picks their rank alone, a block of one, and the
            // last run, which has every column, gives the combinations of that rank and their order
            let strict = strict || !last;
            // (the members of the whole table, which a filter elsewhere may leave without a row)
            let elsewhere = base.filters.iter().any(|f| f.table != t);
            let own = eng.narrowed_to(base, t, narrowed).filter(|_| elsewhere);
            let within = own.as_ref().unwrap_or(base);
            let by_code = !strict && eng.combos_by_code(within, t, &ids)?;
            let cards = spec
                .iter()
                .map(|(_, _, data, _)| data.values.len().max(1) as u128)
                .collect();
            let reaches: Vec<Reach> = spec
                .into_iter()
                .map(|(_, _, data, _)| Reach {
                    hops: Vec::new(),
                    data,
                })
                .collect();
            let rows = eng.rows(t)?;
            let mask = eng.mask(within, t)?;
            let blank = visible(mask.as_ref(), rows) && eng.has_blank_row(t)?;
            let folded = match fits {
                true => None,
                false => match Folded::of(eng, &reaches, &ranked, strict, rows)? {
                    Some((folded, charge)) => {
                        held.push(charge);
                        Some(folded)
                    }
                    None => return Ok(None),
                },
            };
            levels.push(Level {
                folded,
                table: t,
                cols: cols.into_iter().map(|(g, _)| g).collect(),
                reaches,
                ranked,
                cards,
                strict,
                by_code,
                own: own.is_some(),
                mask,
                rows,
                blank,
                all: None,
                prefix,
                last,
                ahead: None,
            });
        }
        if ties.len() != levels.len() {
            return Ok(None);
        }
        Ok(Some(Walk {
            levels,
            ties,
            width: groups.len(),
            n,
            led: None,
            _held: held,
        }))
    }

    /// Its last level led by the rows of `t`; `None`: that is not its table, or it is not worth it.
    fn led_by(
        &self,
        eng: &mut Engine<'_, '_>,
        (t, shifts): (TabId, Vec<Shift>),
        base: &FCtx,
        groups: &[ColId],
    ) -> Option<Led> {
        let (last, others) = self.levels.split_last()?;
        // (a run that picks ranks alone does not say which combinations these are)
        let own = others.iter().all(|l| l.table != t && l.last);
        let crossed = others.iter().fold(1u128, |n, l| {
            let codes = l.cards.iter().fold(1u128, |n, c| n.saturating_mul(*c));
            n.saturating_mul(codes.min(l.rows as u128 + 1))
        });
        if last.table != t || !own || others.is_empty() || crossed > MOST_LED {
            return None;
        }
        let mut told: Vec<(Shift, Option<Classes>)> = Vec::with_capacity(shifts.len());
        for shift in shifts {
            let kept = |g: &usize| groups.get(*g).is_some_and(|c| !shift.replaced.contains(c));
            let kept: Vec<bool> = last.cols.iter().map(kept).collect();
            let classes = match kept.iter().all(|k| *k) {
                true => None,
                false => Some(last.classes(eng, &kept)?),
            };
            told.push((shift, classes));
        }
        Some(Led {
            shifts: told,
            base: base.child(),
            groups: groups.to_vec(),
        })
    }

    /// The rows of the last level where some value may have one, under the combinations `picked` before it.
    fn led_rows(&self, eng: &mut Engine<'_, '_>, picked: &[Block]) -> Result<Option<Arc<Vec<bool>>>, Fail> {
        let (Some(led), Some(last)) = (&self.led, self.levels.last()) else {
            return Ok(None);
        };
        let mut rows = vec![false; last.rows];
        let mut each = |eng: &mut Engine<'_, '_>, codes: &[u32]| -> Result<bool, Fail> {
            let mut fc = led.base.child();
            for g in self.levels.iter().rev().skip(1).flat_map(|l| &l.cols) {
                if let (Some(c), Some(code)) = (led.groups.get(*g), codes.get(*g)) {
                    fc.filters.push(eng.codes_filter(*c, &[*code])?);
                }
            }
            let env = Env::new();
            let scope = Scope {
                fc: &fc,
                rc: &[],
                env: &env,
            };
            let mut all = vec![(fc.child(), None)];
            for (shift, classes) in &led.shifts {
                match eng.context_by_plan(&shift.args, last.table, &scope) {
                    Ok(Some(fc)) => all.push((fc, classes.as_ref())),
                    // (a branch that is not taken may hide the error: the cells tell)
                    Ok(None) | Err(Fail::Dax(_)) => return Ok(false),
                    Err(e) => return Err(e),
                }
            }
            for (fc, classes) in &all {
                let own = match eng.pred(fc, last.table)? {
                    Some(p) => eng.materialize(&p)?,
                    None => vec![true; last.rows],
                };
                let Some(Classes { of, n, .. }) = classes else {
                    for (row, own) in rows.iter_mut().zip(own) {
                        *row |= own;
                    }
                    continue;
                };
                let mut met = vec![0u64; n.div_ceil(64)];
                for (class, _) in of.iter().zip(own).filter(|(_, own)| *own) {
                    if let Some(met) = met.get_mut(*class as usize / 64) {
                        *met |= 1 << (class % 64);
                    }
                }
                for (row, class) in rows.iter_mut().zip(of) {
                    let met = met.get(*class as usize / 64).copied().unwrap_or(0);
                    *row |= met >> (class % 64) & 1 == 1;
                }
            }
            Ok(true)
        };
        // (combinations that tie are walked together)
        let mut codes = vec![0u32; self.width];
        let before = self.levels.len().saturating_sub(1);
        let mut at = vec![0usize; before];
        loop {
            for ((level, (_, block)), i) in self.levels.iter().zip(picked).zip(&at) {
                if let Some((_, key)) = block.get(*i) {
                    level.put_codes(*key, &mut codes);
                }
            }
            if !each(eng, &codes)? {
                return Ok(None);
            }
            let more = (at.iter_mut().zip(picked)).any(|(i, (_, block))| {
                *i = i.saturating_add(1);
                let more = *i < block.len();
                if !more {
                    *i = 0;
                }
                more
            });
            if !more {
                break;
            }
        }
        if let Some(own) = &last.mask {
            for (row, own) in rows.iter_mut().zip(own.iter()) {
                *row &= *own;
            }
        }
        Ok(Some(Arc::new(rows)))
    }

    /// No two values of a grouping column tie.
    fn strict(&self) -> bool {
        self.levels.iter().all(|l| l.strict)
    }

    /// One table's rows under the filters hold every combination but its blank row's.
    fn held(&self) -> bool {
        matches!(self.levels.as_slice(), [level] if !level.own)
    }

    /// Hands each candidate in order (its codes per grouping column, whether one table's row
    /// holds it) to `f` until it returns `false`; `false` then.
    fn run<F>(&mut self, eng: &mut Engine<'_, '_>, f: &mut F) -> Result<bool, Fail>
    where
        F: FnMut(&mut Engine<'_, '_>, &[u32], bool) -> Result<bool, Fail>,
    {
        let mut picked = Vec::with_capacity(self.levels.len());
        self.level(eng, 0, &mut picked, f)
    }

    /// The candidates of level `li` on, under the blocks `picked` of the levels before it.
    fn level<F>(
        &mut self,
        eng: &mut Engine<'_, '_>,
        li: usize,
        picked: &mut Vec<Block>,
        f: &mut F,
    ) -> Result<bool, Fail>
    where
        F: FnMut(&mut Engine<'_, '_>, &[u32], bool) -> Result<bool, Fail>,
    {
        if li >= self.levels.len() {
            return self.emit(eng, picked, f);
        }
        // a table met before: within the combination picked there
        let within = match self.levels.get(li).and_then(|l| l.prefix) {
            Some((at, _)) => match picked.get(at) {
                Some((rank, _)) => Some(*rank),
                None => return Ok(true),
            },
            None => None,
        };
        let led = match li.saturating_add(1) == self.levels.len() {
            true => self.led_rows(eng, picked)?,
            false => None,
        };
        if let Some(rows) = &led
            && !rows.contains(&true)
            && !self.levels.last().is_some_and(|l| l.blank)
        {
            return Ok(true);
        }
        let mut after = None;
        let mut m = first_batch(self.n);
        loop {
            let (blocks, more) = self.blocks(eng, li, after, m, within, led.as_ref())?;
            for block in blocks.iter() {
                picked.push(block.clone());
                let go = self.level(eng, li.saturating_add(1), picked, f)?;
                picked.pop();
                if !go {
                    return Ok(false);
                }
            }
            match blocks.last() {
                Some((last, _)) if more => after = Some(*last),
                _ => return Ok(true),
            }
            m = m.saturating_mul(2);
        }
    }

    /// Among the rows `led` alone when given, level `li`'s first blocks after rank key `after` holding at least `m` combinations (within
    /// the combination of rank key `within` of its earlier columns), and whether blocks were left
    /// out (one pass over its rows, kept when it read them all).
    fn blocks(
        &mut self,
        eng: &mut Engine<'_, '_>,
        li: usize,
        after: Option<u128>,
        m: usize,
        within: Option<u128>,
        led: Option<&Arc<Vec<bool>>>,
    ) -> Result<(Arc<Vec<Block>>, bool), Fail> {
        let Some(level) = self.levels.get_mut(li) else {
            return Ok((Arc::default(), false));
        };
        if let Some(rows) = led {
            eng.tick(level.rows)?;
            let own = level.mask.replace(Arc::clone(rows));
            let (blocks, more) = level.first_blocks(after, m, within);
            level.mask = own;
            return Ok((Arc::new(blocks), more));
        }
        if after.is_none()
            && within.is_none()
            && let Some(all) = &level.all
        {
            return Ok((Arc::clone(all), false));
        }
        if let (None, Some(w)) = (after, within) {
            if !level.ahead.as_ref().is_some_and(|a| a.from == w || a.holds(w)) {
                eng.tick(level.rows)?;
                #[cfg(test)]
                WALKED.with(|n| n.set(n.get().saturating_add(1)));
                level.ahead = level.read_ahead(w, m.max(AHEAD));
            }
            if let Some(ahead) = level.ahead.as_ref().filter(|a| a.holds(w)) {
                return Ok((Arc::new(ahead.within(w, level.within_of())), false));
            }
        }
        eng.tick(level.rows)?;
        #[cfg(test)]
        WALKED.with(|n| n.set(n.get().saturating_add(1)));
        let (blocks, more) = level.first_blocks(after, m, within);
        let blocks = Arc::new(blocks);
        if after.is_none() && within.is_none() && !more {
            level.all = Some(Arc::clone(&blocks));
        }
        Ok((blocks, more))
    }

    /// The candidates of one block per level: their cross product, the levels' combinations
    /// crossed in the order of [`Walk::ties`].
    fn emit<F>(&self, eng: &mut Engine<'_, '_>, picked: &[Block], f: &mut F) -> Result<bool, Fail>
    where
        F: FnMut(&mut Engine<'_, '_>, &[u32], bool) -> Result<bool, Fail>,
    {
        let mut at = vec![0usize; picked.len()];
        let mut codes = vec![0u32; self.width];
        let one = self.held();
        loop {
            let mut held = one;
            for ((level, (_, block)), i) in self.levels.iter().zip(picked).zip(&at) {
                let Some((tie, key)) = block.get(*i) else {
                    return Ok(true);
                };
                held &= *tie != u64::MAX;
                level.put_codes(*key, &mut codes);
            }
            if !f(eng, &codes, held)? {
                return Ok(false);
            }
            // the next one: the last table crossed changes fastest
            let mut carry = true;
            for li in self.ties.iter().rev() {
                let (Some(i), Some((_, block))) = (at.get_mut(*li), picked.get(*li)) else {
                    continue;
                };
                *i = i.saturating_add(1);
                if *i < block.len() {
                    carry = false;
                    break;
                }
                *i = 0;
            }
            if carry {
                return Ok(true);
            }
        }
    }

    /// How many candidates there are, when each table has at most [`MAX_COUNTED`]
    /// combinations (of its last run, which holds all of its columns).
    fn count(&self, eng: &mut Engine<'_, '_>) -> Result<Option<u128>, Fail> {
        let mut total: u128 = 1;
        for level in self.levels.iter().filter(|l| l.last) {
            eng.tick(level.rows)?;
            let Some(c) = level.count() else {
                return Ok(None);
            };
            let Some(t) = total.checked_mul(c) else {
                return Ok(None);
            };
            total = t;
        }
        Ok(Some(total))
    }
}

impl Ahead {
    fn holds(&self, within: u128) -> bool {
        self.from <= within && self.to.is_none_or(|to| within < to)
    }

    /// Those within the combination `within`, of which each has `of` rank keys.
    fn within(&self, within: u128, of: u128) -> Vec<Block> {
        let from = self.blocks.partition_point(|(rank, _)| rank / of < within);
        let own = self.blocks.iter().skip(from);
        own.take_while(|(rank, _)| rank / of == within).cloned().collect()
    }
}

impl Level {
    /// The rank keys within each combination of the earlier columns ([`Level::prefix`]), one at least.
    fn within_of(&self) -> u128 {
        let own = self.prefix.map_or(0, |(_, len)| len);
        let of = |d: u128, (ranks, _): &Ranked| d.saturating_mul(ranks.0.len().max(1) as u128);
        self.ranked.iter().skip(own).fold(1u128, of)
    }

    /// The first blocks within the combination `within` and those after it, `m` combinations at least: of none where it has more.
    fn read_ahead(&self, within: u128, m: usize) -> Option<Ahead> {
        let of = self.within_of();
        let before = within.checked_mul(of)?.checked_sub(1);
        let (mut blocks, more) = self.first_blocks(before, m, None);
        let to = match more {
            // (the last one may have others)
            true => Some(blocks.last()?.0 / of),
            false => None,
        };
        if let Some(to) = to {
            blocks.truncate(blocks.partition_point(|(rank, _)| rank / of < to));
        }
        Some(Ahead {
            from: within,
            to,
            blocks,
        })
    }

    /// The rows told apart by those of the level's columns that are `kept`; `None`: too many, or no memory for them.
    fn classes(&self, eng: &mut Engine<'_, '_>, kept: &[bool]) -> Option<Classes> {
        let n = self.rows.checked_mul(CLASSES)?.checked_next_power_of_two()?;
        let last = u32::try_from(n.checked_sub(1)?).ok()?;
        let bytes = self.rows.saturating_mul(size_of::<u32>());
        let what = || format!("the classes of {} rows", self.rows);
        let held = eng.charge_bytes(&what, bytes).ok()?;
        let mut of = Vec::with_capacity(self.rows);
        let block = GROUP_BLOCK.min(self.rows);
        let (mut keys, mut codes, mut buf) = (vec![0u64; block], vec![0u32; block], Vec::new());
        while of.len() < self.rows {
            let (start, len) = (of.len(), block.min(self.rows - of.len()));
            let (keys, codes) = (keys.get_mut(..len)?, codes.get_mut(..len)?);
            keys.fill(0);
            for (reach, _) in self.reaches.iter().zip(kept).filter(|(_, kept)| **kept) {
                reach.fill(start, codes, &mut buf);
                for (k, c) in keys.iter_mut().zip(codes.iter()) {
                    // (the bits of the codes before are spread over those that tell the class)
                    let mixed = (*k ^ u64::from(*c)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
                    *k = mixed ^ (mixed >> 32);
                }
            }
            of.extend(keys.iter().map(|k| (*k as u32) & last));
        }
        Some(Classes { of, n, _held: held })
    }

    /// The keys of rows `start..start + keys.len()` (`codes` as long, a scratch): each row's
    /// codes of the level's columns in mixed radix.
    fn code_keys(&self, start: usize, keys: &mut [u128], codes: &mut [u32], buf: &mut Vec<u32>) {
        keys.fill(0);
        for (reach, card) in self.reaches.iter().zip(&self.cards) {
            reach.fill(start, codes, buf);
            for (k, c) in keys.iter_mut().zip(codes.iter()) {
                *k = k.saturating_mul(*card).saturating_add(u128::from(*c));
            }
        }
    }

    /// The key of the blank row's combination (every code 0): its rank key, and its key of codes.
    fn blank_keys(&self) -> (u128, u128) {
        if let Some(folded) = &self.folded {
            return folded.keys(self.rows);
        }
        let rank = self.ranked.iter().fold(0u128, |k, (ranks, _)| {
            let rank = &ranks.0;
            let card = rank.len().max(1) as u128;
            k.saturating_mul(card)
                .saturating_add(u128::from(rank.first().copied().unwrap_or(0)))
        });
        (rank, if self.strict { rank } else { 0 })
    }

    /// Hands each visible row (and the blank row) to `f` as its rank key, its combination's key
    /// (the rank key when strict) and its place among tied combinations; with `within`, only the
    /// rows whose earlier columns ([`Level::prefix`]) have that rank key.
    fn each_row<F: FnMut(u128, u128, u64)>(&self, within: Option<u128>, f: &mut F) {
        // a rank key over the earlier columns: the key divided by the ranks of the others
        let div = self.within_of();
        let keep = |r: u128| within.is_none_or(|w| r / div == w);
        let block = GROUP_BLOCK.min(self.rows);
        let mut ranks = vec![0u128; block];
        let mut keys = vec![0u128; block];
        let mut codes = vec![0u32; block];
        let mut buf = Vec::new();
        let mut start = 0usize;
        while start < self.rows {
            let len = block.min(self.rows - start);
            let seen = |m: &Arc<Vec<bool>>| m.get(start..start + len).is_none_or(|m| m.contains(&true));
            if !self.mask.as_ref().is_none_or(seen) {
                start += len;
                continue;
            }
            let (Some(rk), Some(ks), Some(cs)) =
                (ranks.get_mut(..len), keys.get_mut(..len), codes.get_mut(..len))
            else {
                break;
            };
            match &self.folded {
                Some(folded) => {
                    for (i, (r, k)) in rk.iter_mut().zip(ks.iter_mut()).enumerate() {
                        (*r, *k) = folded.keys(start.saturating_add(i));
                    }
                }
                None => {
                    rank_keys(&self.reaches, &self.ranked, start, rk, cs, &mut buf);
                    if !self.strict {
                        self.code_keys(start, ks, cs, &mut buf);
                    }
                }
            }
            for (i, (r, k)) in rk.iter().zip(ks.iter()).enumerate() {
                let row = start.saturating_add(i);
                if !visible(self.mask.as_ref(), row) || !keep(*r) {
                    continue;
                }
                let key = if self.strict { *r } else { *k };
                f(*r, key, self.place(key, row));
            }
            start += len;
        }
        if self.blank {
            let (r, k) = self.blank_keys();
            if keep(r) {
                f(r, k, u64::MAX);
            }
        }
    }

    /// What [`Level::each_row`] hands of the rows whose first column has the first ranks from that of `after` on, as many
    /// ranks as hold more than `m` rows after it, and whether rows are left after them: the rows of each rank are counted
    /// first, so that no key is made for the others. `None`: too few rows for that.
    fn leading(&self, after: Option<u128>, m: usize) -> Option<(Vec<Offered>, bool)> {
        if self.rows < MANY_ROWS
            || self.prefix.is_some()
            || self.folded.is_some()
            || self.reaches.iter().any(|r| !r.hops.is_empty())
        {
            return None;
        }
        let (first, (ranks, _)) = (self.reaches.first()?, self.ranked.first()?);
        let ranks = &ranks.0;
        let div = self
            .ranked
            .iter()
            .skip(1)
            .fold(1u128, |d, (r, _)| d.saturating_mul(r.0.len().max(1) as u128));
        let from = after.map_or(0, |a| usize::try_from(a / div).unwrap_or(usize::MAX));
        let tasks = self.rows.div_ceil(GROUP_BLOCK);
        // the rank of the first column of each visible row of a task
        let each = |task: usize, f: &mut dyn FnMut(usize, usize)| {
            let start = task.saturating_mul(GROUP_BLOCK);
            let mut codes = vec![0u32; GROUP_BLOCK.min(self.rows.saturating_sub(start))];
            first.fill(start, &mut codes, &mut Vec::new());
            for (i, c) in codes.iter().enumerate() {
                let row = start.saturating_add(i);
                if visible(self.mask.as_ref(), row) {
                    f(row, ranks.get(*c as usize).copied().unwrap_or(0) as usize);
                }
            }
        };
        let counts: Vec<AtomicU32> = std::iter::repeat_with(AtomicU32::default)
            .take(ranks.len().max(1))
            .collect();
        let count = |task: usize| {
            each(task, &mut |_, rank| {
                if let Some(n) = counts.get(rank) {
                    n.fetch_add(1, Ordering::Relaxed);
                }
            });
        };
        pool::map(tasks, count)?;
        // (the rows of the first rank may all be before `after`)
        let (mut held, mut to, mut beyond) = (0usize, from, false);
        for (rank, n) in counts.iter().enumerate().skip(from.saturating_add(1)) {
            let n = n.load(Ordering::Relaxed) as usize;
            if held > m && n > 0 {
                beyond = true;
                break;
            }
            held = held.saturating_add(n);
            to = rank;
        }
        let made = pool::map(tasks, |task| {
            let mut out: Vec<Offered> = Vec::new();
            each(task, &mut |row, rank| {
                if (from..=to).contains(&rank) {
                    out.push(self.offered(row));
                }
            });
            out
        })?;
        let mut rows: Vec<Offered> = made.into_iter().flatten().collect();
        if self.blank {
            let (rank, key) = self.blank_keys();
            // (past the ranks read, those between are to come first)
            match rank / div <= to as u128 {
                true => rows.push((rank, key, u64::MAX)),
                false => beyond = true,
            }
        }
        Some((rows, beyond))
    }

    /// Row `row` as [`Level::each_row`] hands it.
    fn offered(&self, row: usize) -> Offered {
        let (mut rank, mut own) = (0u128, 0u128);
        for ((reach, (ranks, _)), card) in self.reaches.iter().zip(&self.ranked).zip(&self.cards) {
            let code = reach.data.codes.get(row).unwrap_or(0);
            let ranks = &ranks.0;
            let place = ranks.get(code as usize).copied().unwrap_or(0);
            rank = rank
                .saturating_mul(ranks.len().max(1) as u128)
                .saturating_add(u128::from(place));
            own = own.saturating_mul(*card).saturating_add(u128::from(code));
        }
        let key = if self.strict { rank } else { own };
        (rank, key, self.place(key, row))
    }

    /// A combination's place among those it ties with: its first row, or its code (the blank code last) where the
    /// general evaluator lists them by code.
    fn place(&self, key: u128, row: usize) -> u64 {
        match self.by_code {
            true if key == 0 => u64::MAX,
            true => u64::try_from(key).unwrap_or(u64::MAX),
            false => row as u64,
        }
    }

    /// The first blocks after rank key `after` holding at least `m` combinations (`within`: see
    /// [`Level::each_row`]), and whether blocks were left out.
    fn first_blocks(&self, after: Option<u128>, m: usize, within: Option<u128>) -> (Vec<Block>, bool) {
        let mut top = Top {
            keys: BTreeMap::new(),
            sizes: BTreeMap::new(),
            m: m.max(1),
            after,
            more: false,
        };
        match self.leading(after, top.m).filter(|_| within.is_none()) {
            Some((rows, beyond)) => {
                for (rank, key, place) in rows {
                    top.offer(rank, key, place);
                }
                top.more |= beyond;
            }
            None => self.each_row(within, &mut |rank, key, place| top.offer(rank, key, place)),
        }
        let more = top.more;
        let mut blocks: Vec<Block> = Vec::with_capacity(top.sizes.len());
        for ((rank, key), place) in top.keys {
            match blocks.last_mut() {
                Some((r, list)) if *r == rank => list.push((place, key)),
                _ => blocks.push((rank, vec![(place, key)])),
            }
        }
        for (_, list) in &mut blocks {
            list.sort_unstable();
        }
        (blocks, more)
    }

    /// How many combinations there are (the blank row's included), up to
    /// [`MAX_COUNTED`].
    fn count(&self) -> Option<u128> {
        let mut seen: Option<HashSet<u128>> = Some(HashSet::new());
        self.each_row(None, &mut |_, key, _| {
            if let Some(s) = seen.as_mut()
                && s.insert(key)
                && s.len() > MAX_COUNTED.get()
            {
                seen = None;
            }
        });
        seen.map(|s| s.len() as u128)
    }

    /// Writes the codes of combination key `key` into `codes` (by grouping column).
    fn put_codes(&self, key: u128, codes: &mut [u32]) {
        if let Some(folded) = &self.folded {
            let row = usize::try_from(key).ok().and_then(|k| folded.first.get(k));
            for (g, reach) in self.cols.iter().zip(&self.reaches) {
                // (the blank row is past the others)
                let code = row.and_then(|row| reach.data.codes.get(*row as usize));
                if let Some(slot) = codes.get_mut(*g) {
                    *slot = code.unwrap_or(0);
                }
            }
            return;
        }
        let mut rest = key;
        for ((g, (ranks, _)), card) in self.cols.iter().zip(&self.ranked).zip(&self.cards).rev() {
            let (rank, by_rank) = &**ranks;
            let code = if self.strict {
                let card = rank.len().max(1) as u128;
                let r = usize::try_from(rest % card).unwrap_or(0);
                rest /= card;
                by_rank.get(r).copied().unwrap_or(0)
            } else {
                let c = u32::try_from(rest % *card).unwrap_or(0);
                rest /= *card;
                c
            };
            if let Some(slot) = codes.get_mut(*g) {
                *slot = code;
            }
        }
    }
}

/// A pass's first blocks of combinations: by (rank key, combination key) their place among tied
/// combinations, the number of combinations of each rank key, how many are wanted (`m`, whole
/// blocks), after which rank key, and whether some were left out.
struct Top {
    keys: BTreeMap<(u128, u128), u64>,
    sizes: BTreeMap<u128, usize>,
    m: usize,
    after: Option<u128>,
    more: bool,
}

impl Top {
    /// Offers a row's combination (rank key, combination key, place): kept when its block is
    /// among the first blocks that hold `m` combinations; a combination met again keeps its
    /// first place.
    fn offer(&mut self, rank: u128, key: u128, place: u64) {
        if self.after.is_some_and(|a| rank <= a) {
            return;
        }
        if self.keys.len() >= self.m && self.sizes.last_key_value().is_some_and(|(last, _)| rank > *last) {
            self.more = true;
            return;
        }
        if let std::collections::btree_map::Entry::Vacant(e) = self.keys.entry((rank, key)) {
            e.insert(place);
            let size = self.sizes.entry(rank).or_insert(0);
            *size = size.saturating_add(1);
        }
        // the last block goes when the others hold `m` combinations
        while let Some((&last, &size)) = self.sizes.last_key_value() {
            if self.keys.len().saturating_sub(size) < self.m {
                break;
            }
            drop(self.keys.split_off(&(last, 0)));
            self.sizes.pop_last();
            self.more = true;
        }
    }
}
