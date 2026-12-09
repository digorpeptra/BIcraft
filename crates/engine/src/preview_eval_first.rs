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
//!   columns) whose columns of one table come together: a combination's place is a number made
//!   from its values' ranks, table by table in that order ([`Walk`]). Values that sort as equal
//!   (a sort-by column with repeated keys, texts differing in case) share a rank, and the
//!   combinations they leave tied keep the general evaluator's order, the one the visual's
//!   stable sort keeps: each table's combinations in the order of their first row (of their
//!   codes, where it lists them so, [`Engine::combos_by_code`]), crossed table by table in the
//!   order of the visual's fields.
//! - Sorted by a value, then by the grouping columns, when the row-by-row evaluator computes that
//!   value ([`valued`]): its rows of the grouping columns and that value alone are the groups
//!   whose value is not blank, in the visual's order, so the first ones are evaluated in full; the
//!   groups whose value is blank sort first (ascending) or last (descending), in the order of the
//!   grouping columns, and are found by the walk above, skipping the groups that have a value
//!   when they are all known. The order of the first rows needs every group's value: a value the
//!   row-by-row evaluator cannot compute keeps the refusal, as does a second sort key that is a
//!   value.
//! - The storage engine's caches serve the groups after the first one from the same grouped
//!   scans: the grouping columns' distinct values in a group's context are its codes when one
//!   table's row holds them, recorded instead of scanned ([`Engine::seed_values`]), and a grouped
//!   aggregation with too many groups keeps the filters of the order's leading columns in its
//!   base, since they change slowest ([`Engine::slow`]); a column's distinct values in a
//!   group's context come from one scan grouped by the group's column
//!   ([`Engine::group_values`]).
//! - Bounded: each group's evaluation has the preview's work cap, and the export stops at its
//!   time budget ([`super::super::PreviewLimits::budget`]) with the rows made so far
//!   ([`Total::Stopped`]), which are the first rows of the visual's order.

use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use bicraft_report::{FieldRef, Visual};

use super::super::{
    Ctx, Fail, GROUP_BLOCK, Grid, Out, Query, Ranked, Reach, Sorter, Total, each_once, order_spec,
    rank_classes, rank_keys, row_by_row,
};
use super::{ColId, Engine, FCtx, Field, MAX_TIME, TabId, candidate_row, out_v, visible, visual_fields};

#[cfg(test)]
thread_local! {
    /// Tests stop the export sooner than its time budget.
    static DEADLINE: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
}

/// Stops an export's evaluation of its groups after `d` instead of its time budget (tests).
#[cfg(test)]
pub(in crate::preview) fn set_deadline(d: Option<Duration>) {
    DEADLINE.with(|c| c.set(d));
}

/// How long an export evaluates its groups: its time budget (less in tests).
fn deadline(budget: Duration) -> Duration {
    #[cfg(test)]
    {
        DEADLINE.with(std::cell::Cell::get).unwrap_or(budget)
    }
    #[cfg(not(test))]
    {
        budget
    }
}

/// How many combinations the first pass reads for `n` rows: a quarter more, for groups whose
/// values are blank (a few in tests, so the tests cross several passes).
#[cfg(not(test))]
fn first_batch(n: usize) -> usize {
    n.saturating_add(1).saturating_add(n / 4).max(64)
}
#[cfg(test)]
fn first_batch(_n: usize) -> usize {
    4
}

/// Most combinations of one table counted ([`Walk::count`]): a key each, about 50 MB.
const MAX_COUNTED: usize = 2_000_000;

/// The first rows of visual `v` an export writes (`rows_per_visual`), in its order, each its
/// fields' values as [`super::evaluate`] makes them, in the orders the module's rules read;
/// `None` otherwise.
pub(in crate::preview) fn first_rows(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    q: &Query<'_>,
) -> Result<Option<Grid>, Fail> {
    let n = ctx.limits.rows_per_visual;
    let until = deadline(ctx.limits.budget);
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
    let by_value = match spec.split_first() {
        Some((&(at, desc), rest)) if !column(at) => {
            if !rest.iter().all(|(j, _)| column(*j)) {
                return Ok(None);
            }
            match valued(ctx, v, q, at, &is_column, &spec)? {
                Some(rows) => Some((at, desc, rows)),
                None => return Ok(None),
            }
        }
        _ => None,
    };
    let mut eng = Engine::new(ctx);
    let (fields, columns, group_names) = visual_fields(&mut eng, v, q)?;
    let shown = v.fields.len();
    let groups = eng.group_cols.clone();
    if groups.is_empty() {
        return Ok(None);
    }
    // the visual's order of its grouping columns, each once
    let gspec: Option<Vec<(usize, bool)>> = spec
        .iter()
        .skip(usize::from(by_value.is_some()))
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
    let mut ignored = Vec::new();
    let base = eng.outer_ctx(q.filters, &mut ignored)?;
    let Some(mut walk) = Walk::new(&mut eng, &base, &groups, &order, n)? else {
        return Ok(None);
    };
    // the groups come in the visual's order: every grouping column but the last changes slower
    // than the next one, so a grouped aggregation keeps their filters in its cached scan's base
    let slow: Vec<ColId> = order
        .iter()
        .take(order.len().saturating_sub(1))
        .filter_map(|(g, _)| groups.get(*g).copied())
        .collect();
    // an evaluation begun before the deadline has the preview's time to finish
    eng.max_time = until.saturating_add(MAX_TIME);
    eng.group_values = true;
    let mut made = Made {
        kept: Vec::new(),
        n,
        until,
        stopped: false,
        fields: &fields,
        shown,
        base: &base,
        groups: &groups,
    };
    let total = match by_value {
        None => {
            eng.slow = slow;
            walk.run(&mut eng, &mut |eng, cand, held| made.take(eng, cand, held, None))?;
            Total::All
        }
        Some((at, desc, rows)) => {
            if !walk.strict() {
                return Ok(None);
            }
            // the groups whose value is not blank, in the visual's order
            let mut a: Vec<Vec<u32>> = Vec::with_capacity(rows.rows.len());
            for row in &rows.rows {
                let mut cand = vec![0u32; groups.len()];
                for (p, j) in rows.fields.iter().enumerate() {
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
                a.push(cand);
            }
            // `a` holds every group whose value is not blank: the others are the groups with a
            // blank value, found without evaluating the groups of `a` again
            let every = rows.total <= n;
            let known: HashSet<Vec<u32>> = match every {
                true => a.iter().cloned().collect(),
                false => HashSet::new(),
            };
            let one = walk.levels.len() == 1;
            let valued_rows = |made: &mut Made<'_>, eng: &mut Engine<'_, '_>| -> Result<bool, Fail> {
                for cand in &a {
                    let held = one && cand.iter().any(|c| *c != 0);
                    if !made.take(eng, cand, held, None)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            };
            let blank_rows =
                |made: &mut Made<'_>, eng: &mut Engine<'_, '_>, walk: &mut Walk| -> Result<bool, Fail> {
                    eng.slow = slow.clone();
                    let go = walk.run(eng, &mut |eng, cand, held| match every && known.contains(cand) {
                        true => Ok(true),
                        false => made.take(eng, cand, held, Some(at)),
                    });
                    eng.slow = Vec::new();
                    go
                };
            let mut total = match every {
                true => Total::All,
                false => Total::Over(n),
            };
            if desc {
                // the values, largest first, then the blank ones
                if valued_rows(&mut made, &mut eng)? && every {
                    blank_rows(&mut made, &mut eng, &mut walk)?;
                }
            } else {
                // the blank values first: none when every candidate has a value
                let none_blank = !every && walk.count(&mut eng)? == u128::try_from(rows.total).ok();
                if none_blank {
                    total = Total::Counted(rows.total);
                }
                if none_blank || blank_rows(&mut made, &mut eng, &mut walk)? {
                    valued_rows(&mut made, &mut eng)?;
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
        ignored,
        total,
    }))
}

/// The rows of a visual sorted by a value: the row-by-row evaluator's rows of its grouping
/// columns and that value, sorted as the visual sorts them, the first `rows_per_visual` kept;
/// the field of the visual each of their cells is; how many there are.
struct Valued {
    rows: Vec<Vec<Out>>,
    fields: Vec<usize>,
    total: usize,
}

/// The rows of visual `v` (its fields: `is_column` when a grouping column) whose value field `at`
/// is not blank, in its order `spec` (`at` first, then grouping columns only): the row-by-row
/// evaluator's rows of the grouping columns and that value alone, which are the general
/// evaluator's rows of that visual. `None` when the row-by-row evaluator cannot compute them or
/// count them.
fn valued(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    q: &Query<'_>,
    at: usize,
    is_column: &[bool],
    spec: &[(usize, bool)],
) -> Result<Option<Valued>, Fail> {
    let keep: Vec<usize> = (0..v.fields.len())
        .filter(|j| *j == at || is_column.get(*j).copied().unwrap_or(false))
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
    };
    let mut g = match row_by_row(ctx, &one, &q1) {
        Ok(g) => g,
        Err(Fail::Unsupported(r)) if r == crate::CANCELLED => return Err(Fail::Unsupported(r)),
        Err(_) => return Ok(None),
    };
    let total = match g.total {
        Total::All => g.rows.len(),
        Total::Counted(k) => k.max(g.rows.len()),
        Total::Over(_) | Total::Stopped(_) => return Ok(None),
    };
    Sorter::new(ctx, &one, &g.is_group, &g.groups).sort(&mut g.rows);
    g.rows.truncate(ctx.limits.rows_per_visual);
    Ok(Some(Valued {
        rows: g.rows,
        fields: keep,
        total,
    }))
}

/// The rows an export makes: the candidates' rows kept until one more than `n`, or until the
/// time budget `until` passes; and what evaluates a candidate (the visual's fields, how many
/// are shown, the outer filter context, the grouping columns).
struct Made<'f> {
    kept: Vec<Vec<Out>>,
    n: usize,
    until: Duration,
    stopped: bool,
    fields: &'f [Field],
    shown: usize,
    base: &'f FCtx,
    groups: &'f [ColId],
}

impl Made<'_> {
    /// Evaluates candidate `cand` (`held`: one table's row holds it) and keeps its row, unless
    /// every shown value is blank or, with `blank_at`, that field's value is not blank; `false`
    /// once the rows wanted are made or the time budget passed.
    fn take(
        &mut self,
        eng: &mut Engine<'_, '_>,
        cand: &[u32],
        held: bool,
        blank_at: Option<usize>,
    ) -> Result<bool, Fail> {
        if !self.kept.is_empty() && eng.start.elapsed() >= self.until {
            self.stopped = true;
            return Ok(false);
        }
        // each group gets the preview's work cap
        eng.work = 0;
        match candidate_row(eng, self.fields, self.shown, self.base, self.groups, cand, held) {
            Ok(Some(row)) => {
                if blank_at.is_none_or(|i| row.get(i).is_none_or(|o| *o == Out::Blank)) {
                    self.kept.push(row);
                }
                Ok(self.kept.len() <= self.n)
            }
            Ok(None) => Ok(true),
            // the deadline passed during this group's evaluation: the rows made so far
            Err(Fail::Unsupported(_)) if !self.kept.is_empty() && eng.start.elapsed() >= self.until => {
                self.stopped = true;
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }

    /// The grid's total: `done` when neither the rows wanted nor the time budget stopped it.
    fn total(&self, done: Total) -> Total {
        if self.stopped {
            Total::Stopped(self.until)
        } else if self.kept.len() > self.n {
            Total::Over(self.n)
        } else {
            done
        }
    }
}

/// A run of tied combinations of one table: its rank key and its combinations (first row, or
/// code, where the general evaluator lists them so; key of their codes), in the general
/// evaluator's order.
type Block = (u128, Vec<(u64, u128)>);

/// The candidates of a visual in its order of its grouping columns: one [`Level`] per table, in
/// the order of its first column there (each table's columns together), crossed table by table.
struct Walk {
    levels: Vec<Level>,
    /// The levels in the order the general evaluator crosses the tables (of their first grouping
    /// field): the order of combinations that tie on every column.
    ties: Vec<usize>,
    width: usize,
    n: usize,
}

/// One table's combinations of its grouping columns, among the rows the outer filters leave.
struct Level {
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
    mask: Option<Arc<Vec<bool>>>,
    rows: usize,
    /// The blank row is a candidate.
    blank: bool,
    /// Every block, when one pass read them all.
    all: Option<Rc<Vec<Block>>>,
}

impl Walk {
    /// The walk over `groups` in `order` (grouping column, descending) under `base`; `None` when
    /// a table's columns are not together in `order` or the ranks do not fit a key.
    fn new(
        eng: &mut Engine<'_, '_>,
        base: &FCtx,
        groups: &[ColId],
        order: &[(usize, bool)],
        n: usize,
    ) -> Result<Option<Walk>, Fail> {
        let mut runs: Vec<(TabId, Vec<(usize, bool)>)> = Vec::new();
        for (g, desc) in order {
            let Some(c) = groups.get(*g).copied() else {
                return Ok(None);
            };
            let t = eng.col_table(c)?;
            if let Some((lt, cols)) = runs.last_mut()
                && *lt == t
            {
                cols.push((*g, *desc));
            } else if runs.iter().any(|(lt, _)| *lt == t) {
                return Ok(None);
            } else {
                runs.push((t, vec![(*g, *desc)]));
            }
        }
        let mut crossed: Vec<TabId> = Vec::new();
        for c in groups {
            let t = eng.col_table(*c)?;
            if !crossed.contains(&t) {
                crossed.push(t);
            }
        }
        let ties: Vec<usize> = crossed
            .iter()
            .filter_map(|t| runs.iter().position(|(lt, _)| lt == t))
            .collect();
        let mut levels = Vec::with_capacity(runs.len());
        for (t, cols) in runs {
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
            let Some((ranked, strict)) = rank_classes(eng.ctx, &spec) else {
                return Ok(None);
            };
            let by_code = !strict && eng.combos_by_code(base, t, &ids)?;
            let cards = spec
                .iter()
                .map(|(_, _, data, _)| data.values.len().max(1) as u128)
                .collect();
            let reaches = spec
                .into_iter()
                .map(|(_, _, data, _)| Reach {
                    hops: Vec::new(),
                    data,
                })
                .collect();
            let rows = eng.rows(t)?;
            let mask = eng.mask(base, t)?;
            let blank = visible(mask.as_ref(), rows) && eng.has_blank_row(t)?;
            levels.push(Level {
                cols: cols.into_iter().map(|(g, _)| g).collect(),
                reaches,
                ranked,
                cards,
                strict,
                by_code,
                mask,
                rows,
                blank,
                all: None,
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
        }))
    }

    /// No two values of a grouping column tie.
    fn strict(&self) -> bool {
        self.levels.iter().all(|l| l.strict)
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
        picked: &mut Vec<Vec<(u64, u128)>>,
        f: &mut F,
    ) -> Result<bool, Fail>
    where
        F: FnMut(&mut Engine<'_, '_>, &[u32], bool) -> Result<bool, Fail>,
    {
        if li >= self.levels.len() {
            return self.emit(eng, picked, f);
        }
        let mut after = None;
        let mut m = first_batch(self.n);
        loop {
            let (blocks, more) = self.blocks(eng, li, after, m)?;
            for (_, block) in blocks.iter() {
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

    /// Level `li`'s first blocks after rank key `after` holding at least `m` combinations, and
    /// whether blocks were left out (one pass over its rows, kept when it read them all).
    fn blocks(
        &mut self,
        eng: &mut Engine<'_, '_>,
        li: usize,
        after: Option<u128>,
        m: usize,
    ) -> Result<(Rc<Vec<Block>>, bool), Fail> {
        let Some(level) = self.levels.get_mut(li) else {
            return Ok((Rc::default(), false));
        };
        if after.is_none()
            && let Some(all) = &level.all
        {
            return Ok((Rc::clone(all), false));
        }
        eng.tick(level.rows)?;
        let (blocks, more) = level.first_blocks(after, m);
        let blocks = Rc::new(blocks);
        if after.is_none() && !more {
            level.all = Some(Rc::clone(&blocks));
        }
        Ok((blocks, more))
    }

    /// The candidates of one block per level: their cross product, the levels' combinations
    /// crossed in the order of [`Walk::ties`].
    fn emit<F>(&self, eng: &mut Engine<'_, '_>, picked: &[Vec<(u64, u128)>], f: &mut F) -> Result<bool, Fail>
    where
        F: FnMut(&mut Engine<'_, '_>, &[u32], bool) -> Result<bool, Fail>,
    {
        let mut at = vec![0usize; picked.len()];
        let mut codes = vec![0u32; self.width];
        let one = self.levels.len() == 1;
        loop {
            let mut held = one;
            for ((level, block), i) in self.levels.iter().zip(picked).zip(&at) {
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
                let (Some(i), Some(block)) = (at.get_mut(*li), picked.get(*li)) else {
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
    /// combinations.
    fn count(&self, eng: &mut Engine<'_, '_>) -> Result<Option<u128>, Fail> {
        let mut total: u128 = 1;
        for level in &self.levels {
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

impl Level {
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
        let rank = self.ranked.iter().fold(0u128, |k, (rank, _, _)| {
            let card = rank.len().max(1) as u128;
            k.saturating_mul(card)
                .saturating_add(u128::from(rank.first().copied().unwrap_or(0)))
        });
        (rank, if self.strict { rank } else { 0 })
    }

    /// Hands each visible row (and the blank row) to `f` as its rank key, its combination's key
    /// (the rank key when strict) and its place among tied combinations.
    fn each_row<F: FnMut(u128, u128, u64)>(&self, f: &mut F) {
        let block = GROUP_BLOCK.min(self.rows);
        let mut ranks = vec![0u128; block];
        let mut keys = vec![0u128; block];
        let mut codes = vec![0u32; block];
        let mut buf = Vec::new();
        let mut start = 0usize;
        while start < self.rows {
            let len = block.min(self.rows - start);
            let (Some(rk), Some(ks), Some(cs)) =
                (ranks.get_mut(..len), keys.get_mut(..len), codes.get_mut(..len))
            else {
                break;
            };
            rank_keys(&self.reaches, &self.ranked, start, rk, cs, &mut buf);
            if !self.strict {
                self.code_keys(start, ks, cs, &mut buf);
            }
            for (i, (r, k)) in rk.iter().zip(ks.iter()).enumerate() {
                let row = start.saturating_add(i);
                if !visible(self.mask.as_ref(), row) {
                    continue;
                }
                let key = if self.strict { *r } else { *k };
                // a combination's place among those it ties with: its first row, or its code
                // (the blank code last) where the general evaluator lists them by code
                let place = match self.by_code {
                    true if key == 0 => u64::MAX,
                    true => u64::try_from(key).unwrap_or(u64::MAX),
                    false => row as u64,
                };
                f(*r, key, place);
            }
            start += len;
        }
        if self.blank {
            let (r, k) = self.blank_keys();
            f(r, k, u64::MAX);
        }
    }

    /// The first blocks after rank key `after` holding at least `m` combinations, and whether
    /// blocks were left out.
    fn first_blocks(&self, after: Option<u128>, m: usize) -> (Vec<Block>, bool) {
        let mut top = Top {
            keys: BTreeMap::new(),
            sizes: BTreeMap::new(),
            m: m.max(1),
            after,
            more: false,
        };
        self.each_row(&mut |rank, key, place| top.offer(rank, key, place));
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
        self.each_row(&mut |_, key, _| {
            if let Some(s) = seen.as_mut()
                && s.insert(key)
                && s.len() > MAX_COUNTED
            {
                seen = None;
            }
        });
        seen.map(|s| s.len() as u128)
    }

    /// Writes the codes of combination key `key` into `codes` (by grouping column).
    fn put_codes(&self, key: u128, codes: &mut [u32]) {
        let mut rest = key;
        for ((g, (rank, by_rank, _)), card) in self.cols.iter().zip(&self.ranked).zip(&self.cards).rev() {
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
