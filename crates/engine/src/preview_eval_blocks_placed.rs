//! The number at a place (a median, a percentile) among the values of a row expression in each cell of a grouping, in one
//! pass over the rows (`docs/dev/column-store.md`, "Expressions computed by blocks"): the values of some rows, taken all
//! over the
//! table, say between which two numbers it surely is; the pass counts what is before the first, keeps what is between the two,
//! and the number is selected there. A cell whose number is not between them is read once more, whole.
//!
//! Role: aggregate row value (fast-path)

use bicraft_env::seams::Seam;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use bicraft_dax::ast::Expr;
use bicraft_scan as scan;

use super::super::super::super::{Nth, seam};
use super::super::super::{currency, number_order, whole};
use super::super::{Agg, ColId, Combos, Engine, FCtx, Fail, Scope, V, rel_key};
use super::{BLANK_UNITS, BLOCK, Each, HELD_ROWS, P, Reg, Work, is_blank, off};

/// Rows of a cell, on average, below which cells are put in order one by one instead.
const ROWS_A_CELL: Seam = seam("blocks_placed::ROWS_A_CELL", 256, 4);
/// Most cells whose deviations are made of three exact sums each: telling the variance of one takes a microsecond or so.
const MOST_SPREADS: usize = 1 << 14;
/// Stretches of rows whose values say about where a place is, and the rows of each: near rows are often alike.
const STRETCHES: Seam = seam("blocks_placed::STRETCHES", 1 << 10, 4).of(1);
const STRETCH: Seam = seam("blocks_placed::STRETCH", 1 << 7, 2);
/// Fewest rows of a cell met there for them to say it.
const TELL: Seam = seam("blocks_placed::TELL", 64, 3);
/// How far from the place looked for the two numbers are among those met, in square roots of how many: half of one is what the
/// place of a row drawn is off by, two times in three. (Tests are to miss it.)
const WIDE: f64 = if cfg!(test) { 0.0 } else { 3.0 };

/// The values of the rows from the first to the second, block after block, with the cell of each.
pub(super) type WalkRows<'w> = &'w (dyn Fn((usize, usize), Each<'_>) -> Option<()> + Sync);

/// The numbers a cell's own is between.
type Between = (f64, f64);

const ALL: Between = (f64::NEG_INFINITY, f64::INFINITY);
/// Between which no number is.
const NONE: Between = (f64::INFINITY, f64::NEG_INFINITY);

/// What a task met of a cell: its rows with a number, those before the least one looked for, and those whose number is a blank
/// taken for 0.
type Met = (u64, u64, u64);

/// The numbers kept by a task, with the cell of each.
type Kept = (Vec<u32>, Vec<f64>);

/// What a pass met of each cell, and what its tasks kept.
type Passed = (Vec<Met>, Vec<Kept>);

/// Gives `keep` the cell and the number of each row of a block that has one, and whether it is a blank: these are 0 where `zeros`,
/// else left out. `None`: a value that is no number a double holds as it is (`wholes`: whole ones, by their type).
fn each_number(
    cell: &[u32],
    w: &Work,
    (wholes, zeros): (bool, bool),
    mut keep: impl FnMut(u32, f64, bool),
) -> Option<()> {
    let odd = |x: f64| x.is_nan() || wholes && whole::is_past(x);
    match w.typed() {
        Some(Reg::Num(all)) => {
            let mut fine = true;
            for (c, x) in cell.iter().zip(all) {
                if !is_blank(*x) {
                    fine &= !odd(*x);
                    keep(*c, *x, false);
                } else if zeros {
                    keep(*c, 0.0, true);
                }
            }
            fine.then_some(())
        }
        Some(Reg::Cur(all)) => {
            for (c, n) in cell.iter().zip(all) {
                if *n != BLANK_UNITS {
                    keep(*c, currency::to_f64(*n), false);
                } else if zeros {
                    keep(*c, 0.0, true);
                }
            }
            Some(())
        }
        Some(Reg::Truth(_)) => None,
        None => {
            for (c, p) in cell.iter().zip(w.values()) {
                match p {
                    P::Blank if zeros => keep(*c, 0.0, true),
                    P::Blank => {}
                    P::Num(x) if !odd(*x) => keep(*c, *x, false),
                    P::Cur(n) => keep(*c, currency::to_f64(*n), false),
                    _ => return None,
                }
            }
            Some(())
        }
    }
}

/// `parts`, pairs of a cell and a number, by cell: where each cell's start in the numbers, and these.
fn by_cell(parts: &[Kept], count: usize) -> (Vec<usize>, Vec<f64>) {
    let mut from = vec![0usize; count.saturating_add(1)];
    for c in parts.iter().flat_map(|(cells, _)| cells) {
        if let Some(n) = from.get_mut((*c as usize).saturating_add(1)) {
            *n = n.saturating_add(1);
        }
    }
    let mut sum = 0usize;
    for n in &mut from {
        sum = sum.saturating_add(*n);
        *n = sum;
    }
    let mut next = from.clone();
    let mut all = vec![0f64; sum];
    for (c, x) in parts.iter().flat_map(|(cells, xs)| cells.iter().zip(xs)) {
        if let Some(at) = next.get_mut(*c as usize) {
            if let Some(slot) = all.get_mut(*at) {
                *slot = *x;
            }
            *at = at.saturating_add(1);
        }
    }
    (from, all)
}

/// The numbers of each cell, as [`by_cell`] has put them.
fn cells_of<'a>(from: &[usize], mut all: &'a mut [f64]) -> Vec<&'a mut [f64]> {
    let mut out = Vec::with_capacity(from.len());
    for (a, b) in from.iter().zip(from.iter().skip(1)) {
        let own = std::mem::take(&mut all).split_at_mut_checked(b.saturating_sub(*a));
        let (own, rest) = own.unwrap_or_default();
        out.push(own);
        all = rest;
    }
    out
}

/// The two numbers that the one `k` of the way among those of a cell is between, all but surely, as the numbers `some` that were
/// met there tell.
fn between(some: &mut [f64], k: f64) -> Between {
    if some.len() < TELL.get() {
        return ALL;
    }
    some.sort_unstable_by(|a, b| number_order(*a, *b));
    let n = some.len() as f64;
    let (at, margin) = (k * n, WIDE * n.sqrt() + 1.0);
    let of = |at: f64| (at >= 0.0).then(|| some.get(at as usize).copied()).flatten();
    (of(at - margin).unwrap_or(ALL.0), of(at + margin).unwrap_or(ALL.1))
}

/// What is found of the number of a cell.
enum Found {
    Value(V),
    /// Not between the numbers it was looked for between.
    Elsewhere,
    /// Its place is past its rows, which is an error of its own.
    Out,
}

/// The number `nth` is at in a cell of `rows` rows with one, `before` of them before the numbers `kept` and `zeros` of them blanks.
fn found(nth: Nth, (rows, before, zeros): Met, kept: &mut [f64]) -> Found {
    if rows == zeros {
        return Found::Value(V::Blank);
    }
    let Some((row, part)) = nth.place(rows) else {
        return Found::Out;
    };
    // (the number, and the next one, unless it is the last)
    let next = row.saturating_add(1).min(rows.saturating_sub(1));
    let within = |r: u64| {
        usize::try_from(r.checked_sub(before)?)
            .ok()
            .filter(|i| *i < kept.len())
    };
    let (Some(i), Some(j)) = (within(row), within(next)) else {
        return Found::Elsewhere;
    };
    let (_, a, after) = kept.select_nth_unstable_by(i, |a, b| number_order(*a, *b));
    let least = after.iter().copied().min_by(|a, b| number_order(*a, *b));
    let b = least.filter(|_| j > i).unwrap_or(*a);
    Found::Value(V::Num(Nth::between(*a, b, part)))
}

impl Engine<'_, '_> {
    /// The number `nth` is at among the values of `body` over the rows of `src` (a table of the model, or its rows that a condition
    /// on them keeps) for each of `combos`, codes of the columns `groups`, in `fc`; `None`: another path.
    pub(in crate::preview::general) fn vector_nth(
        &mut self,
        nth: Nth,
        (src, body): (&Expr, &Expr),
        (s, fc): (&Scope, &FCtx),
        groups: &[ColId],
        combos: &Combos,
    ) -> Result<Option<Vec<V>>, Fail> {
        if off() || self.store.is_none() || !self.groups.is_empty() || !rel_key(fc).is_empty() {
            return Ok(None);
        }
        self.blocks_in_cells((Agg::Percentile(nth), None), (src, body), (s, fc), groups, combos)
    }

    /// The deviation or the variance `agg` of the values of `body` over the rows of `src`, as [`Engine::vector_nth`] has
    /// these: one pass, on vectors alone.
    pub(in crate::preview::general) fn vector_spread(
        &mut self,
        agg: Agg,
        (src, body): (&Expr, &Expr),
        (s, fc): (&Scope, &FCtx),
        groups: &[ColId],
        combos: &Combos,
    ) -> Result<Option<Vec<V>>, Fail> {
        if off()
            || self.store.is_none()
            || !self.groups.is_empty()
            || !rel_key(fc).is_empty()
            || combos.len() > MOST_SPREADS
        {
            return Ok(None);
        }
        self.blocks_in_cells((agg, None), (src, body), (s, fc), groups, combos)
    }

    /// The number `nth` is at in each of `count` cells of `n` rows, whose values `walk` gives; `wholes`: they are whole numbers.
    /// `None`: another path.
    pub(super) fn cells_at_a_place(
        &mut self,
        nth: Nth,
        (n, count, wholes): (usize, usize, bool),
        walk: WalkRows<'_>,
    ) -> Result<Option<Vec<V>>, Fail> {
        if count.saturating_mul(ROWS_A_CELL.get()) > n {
            return Ok(None);
        }
        let mut bounds = match self.sampled_bounds(nth, (n, count, wholes), walk)? {
            Some(bounds) => bounds,
            None => return Ok(None),
        };
        let mut out: Vec<Option<V>> = vec![None; count];
        // (the second time, the cells left alone, all their numbers kept)
        for _ in 0..2 {
            let Some((met, parts)) = self.numbers_between(&bounds, (n, (wholes, nth.zeros)), walk)? else {
                return Ok(None);
            };
            let (from, mut all) = by_cell(&parts, count);
            drop(parts);
            let left: Vec<bool> = out.iter().map(Option::is_none).collect();
            let slots: Vec<std::sync::Mutex<Option<&mut [f64]>>> = cells_of(&from, &mut all)
                .into_iter()
                .map(|own| Some(own).into())
                .collect();
            let one = |c: usize| {
                let own = slots.get(c)?.lock().ok()?.take()?;
                let met = met.get(c).copied().unwrap_or_default();
                (left.get(c) == Some(&true)).then(|| found(nth, met, own))
            };
            let Some(made) = scan::pool::map(count, one) else {
                return Ok(None);
            };
            let mut again = false;
            for ((slot, bound), made) in out.iter_mut().zip(&mut bounds).zip(made) {
                *bound = NONE;
                match made {
                    None => {}
                    Some(Found::Value(v)) => *slot = Some(v),
                    Some(Found::Out) => return Ok(None),
                    Some(Found::Elsewhere) => {
                        again = true;
                        *bound = ALL;
                    }
                }
            }
            if !again {
                break;
            }
        }
        Ok(out.into_iter().collect())
    }

    /// Between which two numbers the one looked for is in each cell, by the values of some rows. `None`: a value is no number.
    fn sampled_bounds(
        &mut self,
        nth: Nth,
        (n, count, wholes): (usize, usize, bool),
        walk: WalkRows<'_>,
    ) -> Result<Option<Vec<Between>>, Fail> {
        // (as many rows as are looked at: all are kept)
        let step = n / STRETCHES.get();
        if step < STRETCH.get().saturating_mul(4) {
            return Ok(Some(vec![ALL; count]));
        }
        self.tick(STRETCHES.get().saturating_mul(STRETCH.get()))?;
        const TASKS: usize = 16;
        let task = |t: usize| {
            let (mut cells, mut xs) = (Vec::new(), Vec::new());
            for i in (t..STRETCHES.get()).step_by(TASKS) {
                let from = i.saturating_mul(step);
                walk((from, from.saturating_add(STRETCH.get())), &mut |cell, w| {
                    each_number(cell, w, (wholes, nth.zeros), |c, x, _| {
                        cells.push(c);
                        xs.push(x);
                    })
                })?;
            }
            Some((cells, xs))
        };
        let parts = scan::pool::map(TASKS, task).and_then(|p| p.into_iter().collect::<Option<Vec<_>>>());
        let Some(parts) = parts else { return Ok(None) };
        let (from, mut all) = by_cell(&parts, count);
        let k = f64::from_bits(nth.k);
        Ok(Some(
            cells_of(&from, &mut all)
                .into_iter()
                .map(|own| between(own, k))
                .collect(),
        ))
    }

    /// How many rows of each cell have a number, how many of these are before the first of its two `bounds`, and the numbers
    /// between them, with their cells, by task; `of`: as [`each_number`] has it. `None`: a value is no number.
    fn numbers_between(
        &mut self,
        bounds: &[Between],
        (n, of): (usize, (bool, bool)),
        walk: WalkRows<'_>,
    ) -> Result<Option<Passed>, Fail> {
        let count = bounds.len();
        // (each task has a count for each cell: few beside its rows)
        let tasks = (n / HELD_ROWS.get().max(count.saturating_mul(ROWS_A_CELL.get() / 4))).clamp(1, 64);
        let share = n.div_ceil(tasks).next_multiple_of(BLOCK);
        let _held = self.charge_bytes(
            &move || format!("the numbers of an expression over {n} rows"),
            tasks
                .saturating_mul(count)
                .saturating_mul(size_of::<Met>())
                .saturating_add(n),
        )?;
        self.tick(n)?;
        let other = AtomicBool::new(false);
        let task = |t: usize| {
            let from = t.saturating_mul(share).min(n);
            let mut met: Vec<Met> = vec![(0, 0, 0); count];
            let (mut cells, mut xs) = (Vec::new(), Vec::new());
            let (mut own_cells, mut own_xs) = ([0u32; BLOCK], [0f64; BLOCK]);
            let done = walk((from, from.saturating_add(share).min(n)), &mut |cell, w| {
                if other.load(Relaxed) {
                    return None;
                }
                let mut kept = 0usize;
                each_number(cell, w, of, |c, x, blank| {
                    let (low, high) = bounds.get(c as usize).copied().unwrap_or(NONE);
                    if let Some((rows, before, zeros)) = met.get_mut(c as usize) {
                        *rows = rows.wrapping_add(1);
                        *zeros = zeros.wrapping_add(u64::from(blank));
                        *before = before.wrapping_add(u64::from(x < low));
                    }
                    // (written whatever it is, kept when it lies between: no branch to guess)
                    if let (Some(a), Some(b)) = (own_cells.get_mut(kept), own_xs.get_mut(kept)) {
                        (*a, *b) = (c, x);
                    }
                    kept = kept.wrapping_add(usize::from(x >= low && x <= high));
                })?;
                cells.extend_from_slice(own_cells.get(..kept)?);
                xs.extend_from_slice(own_xs.get(..kept)?);
                Some(())
            });
            if done.is_none() {
                other.store(true, Relaxed);
            }
            done.map(|()| (met, (cells, xs)))
        };
        let made = scan::pool::map(tasks, task).and_then(|p| p.into_iter().collect::<Option<Vec<_>>>());
        let Some(made) = made else { return Ok(None) };
        let mut met: Vec<Met> = vec![(0, 0, 0); count];
        let mut parts = Vec::with_capacity(made.len());
        for (own, part) in made {
            for ((rows, before, zeros), (r, b, z)) in met.iter_mut().zip(own) {
                *rows = rows.saturating_add(r);
                *before = before.saturating_add(b);
                *zeros = zeros.saturating_add(z);
            }
            parts.push(part);
        }
        Ok(Some((met, parts)))
    }
}
