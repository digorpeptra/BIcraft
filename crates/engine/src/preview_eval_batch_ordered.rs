//! The rows of each place in the order of the column that conditions compare, in the plan by blocks
//! (`docs/dev/engine.md`, "Rows of a cell in order"): where many cells see the rows of one place, each cell's are
//! those next to one another between its two limits, found
//! without going through the others. Their count and their sum are the difference of two totals, their end is one of them.
//!
//! Role: aggregate row cell (fast-path)

use bicraft_env::seams::Seam;
use std::sync::Mutex;

use super::*;

/// Fewest pairs of a row and a cell, for each row and each cell, from which the rows are put in order; or most rows for each cell.
const PAIRS: Seam = crate::preview::seam("batch::ordered::PAIRS", 4, 0);

/// Most bytes a row takes while it is put in order.
pub(super) const ROW: usize = 80;

/// Whole numbers that a double holds, each its own.
const WHOLE: f64 = 9_007_199_254_740_992.0;

/// What is kept beside each row in order.
#[derive(Clone, Copy, PartialEq)]
enum Kept {
    /// Nothing: the rows are counted.
    Count,
    /// What the rows of the place add up to, up to this one.
    Sum,
    /// The same of decimal numbers that are not whole, exact in 128 bits beside the rows ([`Ordered::wide`]).
    Wide,
    /// The value of the row, in the order of the column compared.
    Own,
    /// The end of the values up to this row (`true`) or from it.
    End(bool),
}

/// How the values are held.
#[derive(Clone, Copy, PartialEq)]
enum Value {
    /// Decimal numbers that are whole.
    Whole,
    /// Decimal numbers by the order of their bits.
    Bits,
    /// Amounts, in units.
    Units,
}

pub(super) struct Ordered {
    /// Where the rows of each place begin, and the end.
    from: Vec<u32>,
    /// The number compared of each row and what is kept beside it, the rows of a place together and in the order of that number.
    rows: Vec<(f64, i64)>,
    kept: Kept,
    value: Value,
    least: bool,
    /// What the decimal numbers of the place add up to, up to each row, as multiples of the last bit of them all.
    wide: Vec<i128>,
    grid: Option<scan::Grid>,
}

/// `x` as a whole number of the same order, and back.
fn bits(x: f64) -> i64 {
    let b = x.to_bits().cast_signed();
    b ^ ((b >> 63).cast_unsigned() >> 1).cast_signed()
}

fn number(b: i64) -> f64 {
    f64::from_bits((b ^ ((b >> 63).cast_unsigned() >> 1).cast_signed()).cast_unsigned())
}

/// Whether an order of the `n` rows costs less than giving each to the cells that see its place: there are many such pairs, or as many cells
/// as rows, of which each worker of a pass would have its own.
pub(super) fn pays(seen: &Lists, places: usize, n: usize) -> bool {
    let cells = seen.1.len();
    let held = (0..places).filter(|k| !list(seen, *k).is_empty()).count();
    let pairs = n.saturating_mul(cells.checked_div(held).unwrap_or(0));
    cells.saturating_mul(PAIRS.get()) >= n || pairs >= n.saturating_add(cells).saturating_mul(PAIRS.get())
}

impl Ordered {
    /// What is kept of the values `by` for `agg`, and each value by its code or its row, `None` a blank. `None`: these do not go this way.
    fn values(
        agg: Agg,
        by: &By,
        limits: &[(f64, f64)],
        same: bool,
        n: usize,
    ) -> Option<(Kept, Value, Values)> {
        let up = |x: &&(f64, f64)| x.0 <= x.1;
        let ends = || match same {
            true => Some(Kept::Own),
            _ if limits.iter().filter(up).all(|(a, _)| *a == f64::NEG_INFINITY) => Some(Kept::End(true)),
            _ if limits.iter().filter(up).all(|(_, b)| *b == f64::INFINITY) => Some(Kept::End(false)),
            _ => None,
        };
        let real = |xs: &[f64], of: fn(f64) -> i64| -> Values {
            let one = |x: &f64| (x.to_bits() != Numbers::BLANK).then(|| of(*x));
            xs.iter().map(one).collect()
        };
        Some(match (agg, by) {
            (Agg::Count | Agg::CountRows, By::Rows) => (Kept::Count, Value::Whole, Vec::new()),
            (Agg::Count | Agg::CountRows, By::Real(xs, _)) => (Kept::Count, Value::Whole, real(xs, |_| 0)),
            (Agg::Sum | Agg::Avg, By::Real(xs, _)) => {
                let own = || xs.iter().filter(|x| x.to_bits() != Numbers::BLANK);
                let most = own().fold(0f64, |m, x| m.max(x.abs()));
                if own().any(|x| x.fract() != 0.0) || !(most * n as f64).lt(&WHOLE) {
                    // (a sum in floating point is no difference of two others, but it is in whole multiples of the last bit)
                    scan::Grid::of(own().copied()).filter(|g| g.holds(n))?;
                    return Some((Kept::Wide, Value::Bits, real(xs, |x| x.to_bits().cast_signed())));
                }
                (Kept::Sum, Value::Whole, real(xs, |x| x as i64))
            }
            (Agg::Min | Agg::Max, By::Real(xs, _)) => (ends()?, Value::Bits, real(xs, bits)),
            (_, By::Units(xs, blank)) => {
                let kept = match agg {
                    Agg::Sum | Agg::Avg => Kept::Sum,
                    Agg::Min | Agg::Max => ends()?,
                    _ => Kept::Count,
                };
                let most = xs.iter().fold(0u64, |m, x| m.max(x.unsigned_abs()));
                let all = u128::from(most).checked_mul(n as u128)?;
                if kept == Kept::Sum && i64::try_from(all).is_err() {
                    return None;
                }
                let one = |(x, b): (&i64, &bool)| (!b).then_some(*x);
                (kept, Value::Units, xs.iter().zip(blank).map(one).collect())
            }
            _ => return None,
        })
    }

    /// The rows of `sel`, `n` of them, whose places are told by `key` and that `seen` has cells for. `c`: the column whose values are added.
    /// `None`: the values are not taken this way, or a worker failed.
    pub(super) fn of(
        (sel, key, cols): (&scan::Selection<'_>, &scan::Key<'_>, &[scan::Col<'_>]),
        (seen, places): (&Lists, usize),
        only: &Compared,
        (agg, c, by, from): (Agg, ColId, &By, ReadBy),
        n: usize,
    ) -> Option<Ordered> {
        let same = matches!(from, ReadBy::Codes) && only.col == c && only.reads == c;
        let (kept, value, values) = Ordered::values(agg, by, &only.limits, same, n)?;
        let (mut first, mut last) = (f64::INFINITY, f64::NEG_INFINITY);
        for (a, b) in only.limits.iter().filter(|(a, b)| a <= b) {
            (first, last) = (first.min(*a), last.max(*b));
        }
        // (the place, the number compared and the value of each row that a cell may see)
        let add = |rows: &mut Vec<(u32, f64, i64)>, b: &scan::RowBlock<'_>| {
            let (Some(own), Some(on)) = (b.codes.first(), b.codes.get(1)) else {
                return;
            };
            for r in b.kept {
                let i = *r as usize;
                let x = on.get(i).and_then(|k| only.numbers.get(*k as usize)).copied();
                let Some(x) = x.filter(|x| (*x >= first) & (*x <= last)) else {
                    continue;
                };
                let v = match (by, from) {
                    (By::Rows, _) => Some(0),
                    (_, ReadBy::Codes) => own
                        .get(i)
                        .and_then(|k| values.get(*k as usize))
                        .copied()
                        .flatten(),
                    (_, ReadBy::Rows) => values.get(b.from.saturating_add(i)).copied().flatten(),
                };
                let place = b.groups.get(i).copied().unwrap_or(0);
                if let Some(v) = v.filter(|_| !list(seen, place as usize).is_empty()) {
                    rows.push((place, x, v));
                }
            }
        };
        let threads = scan::configured_threads();
        let read = scan::row_blocks(sel, key, cols, threads, Vec::new, add)?;
        let mut starts = vec![0u32; places.saturating_add(1)];
        for (place, ..) in read.iter().flatten() {
            if let Some(k) = starts.get_mut((*place as usize).saturating_add(1)) {
                *k = k.saturating_add(1);
            }
        }
        let mut sum = 0u32;
        for k in &mut starts {
            sum = sum.saturating_add(*k);
            *k = sum;
        }
        let mut next = starts.clone();
        let mut rows = vec![(0f64, 0i64); sum as usize];
        for part in read {
            for (place, x, v) in part {
                let Some(at) = next.get_mut(place as usize) else {
                    continue;
                };
                if let Some(slot) = rows.get_mut(*at as usize) {
                    *slot = (x, v);
                }
                *at = at.saturating_add(1);
            }
        }
        let least = agg == Agg::Min;
        put_in_order(&mut rows, &starts, threads, |own| {
            own.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            let end = |a: i64, b: i64| if least { a.min(b) } else { a.max(b) };
            let mut had = None;
            let mut so_far = |v: &mut i64, with: &dyn Fn(i64, i64) -> i64| {
                *v = had.map_or(*v, |had| with(had, *v));
                had = Some(*v);
            };
            match kept {
                Kept::Count | Kept::Own | Kept::Wide => {}
                Kept::Sum => own.iter_mut().for_each(|(_, v)| so_far(v, &i64::wrapping_add)),
                Kept::End(true) => own.iter_mut().for_each(|(_, v)| so_far(v, &end)),
                Kept::End(false) => own.iter_mut().rev().for_each(|(_, v)| so_far(v, &end)),
            }
        })?;
        let (mut wide, mut grid) = (Vec::new(), None);
        if kept == Kept::Wide {
            let g = scan::Grid::of(rows.iter().map(|r| f64::from_bits(r.1.cast_unsigned())))?;
            wide.reserve_exact(rows.len());
            for own in starts.windows(2) {
                let [a, b] = own else { continue };
                let mut sum = 0i128;
                for (_, x) in rows.get(*a as usize..*b as usize).unwrap_or(&[]).iter().looking() {
                    sum = sum.wrapping_add(g.whole(f64::from_bits(x.cast_unsigned())));
                    wide.push(sum);
                }
            }
            grid = Some(g);
        }
        Some(Ordered {
            wide,
            grid,
            from: starts,
            rows,
            kept,
            value,
            least,
        })
    }

    /// What the rows of `place` between the limits `a` and `b` have.
    pub(super) fn cell(&self, place: usize, (a, b): (f64, f64)) -> Cell {
        let at = |i: usize| self.from.get(i).map_or(0, |k| *k as usize);
        let own = self
            .rows
            .get(at(place)..at(place.saturating_add(1)))
            .unwrap_or(&[]);
        let (lo, hi) = match a <= b {
            true => (
                own.partition_point(|r| r.0 < a),
                own.partition_point(|r| r.0 <= b),
            ),
            false => (0, 0),
        };
        let mut cell = Cell::NONE;
        let (Some(first), Some(last)) = (own.get(lo), hi.checked_sub(1).and_then(|i| own.get(i))) else {
            return cell;
        };
        let Some(n) = hi.checked_sub(lo).filter(|n| *n > 0) else {
            return cell;
        };
        cell.n = n as u64;
        let end = match self.kept {
            Kept::Count => return cell,
            Kept::Sum => {
                let before = lo.checked_sub(1).and_then(|i| own.get(i)).map_or(0, |r| r.1);
                let sum = last.1.wrapping_sub(before);
                match self.value {
                    Value::Units => cell.units = sum.into(),
                    _ => cell.sum.add(sum as f64),
                }
                return cell;
            }
            Kept::Wide => {
                let at = |i: usize| self.wide.get(at(place).saturating_add(i)).copied();
                let before = lo.checked_sub(1).and_then(at).unwrap_or(0);
                let upto = hi.checked_sub(1).and_then(at).unwrap_or(before);
                let unit = self.grid.map_or(0, scan::Grid::unit);
                cell.sum.add_whole(upto.wrapping_sub(before), unit);
                return cell;
            }
            Kept::Own if self.least => first.1,
            Kept::Own | Kept::End(true) => last.1,
            Kept::End(false) => first.1,
        };
        match self.value {
            Value::Units => cell.end = Some(end),
            _ => cell.bounds.add(number(end)),
        }
        cell
    }
}

/// A value of each code or row, but blanks.
type Values = Vec<Option<i64>>;

/// `each` of the rows of every place, whose first ones `from` tells, some places on each thread. `None`: a worker failed.
fn put_in_order(
    rows: &mut [(f64, i64)],
    from: &[u32],
    threads: usize,
    each: impl Fn(&mut [(f64, i64)]) + Sync,
) -> Option<()> {
    let share = rows.len().div_ceil(threads.max(1).saturating_mul(8)).max(1 << 12);
    // (the places of each task, and their rows)
    let mut tasks = Vec::new();
    let (mut left, mut start) = (rows, 0usize);
    let places = from.len().saturating_sub(1);
    while start < places {
        let begin = from.get(start).copied().unwrap_or(0);
        let upto = (begin as usize).saturating_add(share);
        let end = from
            .partition_point(|k| (*k as usize) < upto)
            .clamp(start.saturating_add(1), places);
        let taken = from.get(end).copied().unwrap_or(begin).saturating_sub(begin) as usize;
        let (own, rest) = left.split_at_mut_checked(taken)?;
        tasks.push(Mutex::new((start, end, own)));
        (left, start) = (rest, end);
    }
    pool::map(tasks.len(), |t| {
        let Some(Ok(mut task)) = tasks.get(t).map(Mutex::lock) else {
            return;
        };
        let (start, end, own) = &mut *task;
        let mut own: &mut [(f64, i64)] = std::mem::take(own);
        for pair in from.get(*start..=*end).unwrap_or(&[]).windows(2) {
            let len = match pair {
                [a, b] => b.saturating_sub(*a) as usize,
                _ => 0,
            };
            let Some((these, rest)) = own.split_at_mut_checked(len) else {
                return;
            };
            each(these);
            own = rest;
        }
    })?;
    Some(())
}

/// Rows of the table for each cell, at most, for the first rows of each cell to be told by their places.
const ROWS_A_CELL: Seam = crate::preview::seam("batch::ordered::ROWS_A_CELL", 16, 1 << 20);

/// The place of each of the `k` numbers among those that differ, from 0, and how many differ.
fn ranks(k: &[u64]) -> (Vec<u64>, u64) {
    let mut all = k.to_vec();
    all.sort_unstable();
    all.dedup();
    let of = pool::table(k.len(), |i| {
        let own = k.get(i).copied().unwrap_or(0);
        all.partition_point(|x| *x < own) as u64
    });
    (of, all.len() as u64)
}

impl Run<'_, '_, '_> {
    /// `MAXX(TOPN(1, T, T[a], …), T[b])`, or `MINX`, in each row of `f`: the last value of each cell. Among the rows a cell sees, the first by `a`
    /// and of these the end of `b` are one end: that of the places by `a`, then by `b`. `None`: something else, or few cells beside the rows.
    pub(in super::super) fn end_of_first(
        &mut self,
        of: &'static str,
        t: &T,
        (rows, body): (Rows, &X),
        f: &Rc<Frame>,
    ) -> Out<Option<Column>> {
        let T::Top(k, src, own, keys) = t else {
            return Ok(None);
        };
        let (T::Model(home, false), X::Const(V::Num(1.0)), X::Row(at, value)) =
            (src.as_ref(), k.as_ref(), body)
        else {
            return Ok(None);
        };
        let ctx = Rc::clone(&f.ctx);
        if *at != rows
            || !["MAXX", "MINX"].contains(&of)
            || !(ctx.among.is_empty() && ctx.rowed.is_empty())
            || bridge::way_is_asked()
        {
            return Ok(None);
        }
        let n = self.eng.rows(*home)?;
        if n == 0
            || f.n.saturating_mul(ROWS_A_CELL.get()) < n
            || self.visible(f, *home)?.0.saturating_mul(VISIBLE.get()) < n
        {
            return Ok(None);
        }
        let cols = self.eng.value_cols(*home).to_vec();
        let Some(value) = cols.get(*value).copied() else {
            return Ok(None);
        };
        // (each column by the places of its values, by code: the first key counts most)
        let mut parts: Vec<(ColId, Vec<u64>, u64)> = Vec::with_capacity(keys.len().saturating_add(1));
        for (x, desc) in keys {
            let c = match x {
                X::Row(at, c) if at == own => cols.get(*c).copied(),
                _ => None,
            };
            let Some(c) = c else {
                return Ok(None);
            };
            let d = self.dict(c)?;
            let by_code = d.by_code();
            let k = self.order(&by_code, d.len(), *desc, BlankAt::First)?;
            let (k, all) = ranks(&k);
            // (the first is the greatest)
            let k = k
                .iter()
                .map(|k| all.saturating_sub(1).saturating_sub(*k))
                .collect();
            parts.push((c, k, all));
        }
        let d = self.dict(value)?;
        let len = d.len();
        self.step(len, len.saturating_mul(16))?;
        let all = d.all();
        let least = of == "MINX";
        let (numbers, blank): (Vec<i64>, _) = match &all.data {
            Data::Units(v, blank) => (v.to_vec(), blank.clone()),
            Data::Nums(..) => match doubles(all, len) {
                Some((xs, blank)) if xs.iter().all(|x| !x.is_nan()) => {
                    (xs.iter().map(|x| bits(*x + 0.0)).collect(), blank.map(Arc::new))
                }
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        let is_blank = |i: usize| blank.as_ref().is_some_and(|b| b.get(i) == Some(&true));
        // (in the order asked, a blank being told only where there is nothing else: it is no value of `MAXX`)
        let asked: Vec<u64> = numbers
            .iter()
            .map(|x| {
                let k = x.cast_unsigned() ^ (1 << 63);
                if least { !k } else { k }
            })
            .collect();
        let (k, all_values) = ranks(&asked);
        let k = k.iter().enumerate();
        let k: Vec<u64> = k
            .map(|(i, k)| if is_blank(i) { 0 } else { k.saturating_add(1) })
            .collect();
        // the code that each place of a value is told by
        let values = usize::try_from(all_values)
            .unwrap_or(usize::MAX)
            .saturating_add(1);
        let mut told = vec![NONE; values];
        for (i, k) in k.iter().enumerate().filter(|(_, k)| **k > 0) {
            if let Some(slot) = told.get_mut(usize::try_from(*k).unwrap_or(usize::MAX)) {
                *slot = row_number(i);
            }
        }
        parts.push((value, k, values as u64));
        let every = parts
            .iter()
            .try_fold(1u64, |all, (.., k)| all.checked_mul((*k).max(1)));
        if every.is_none_or(|all| i64::try_from(all).is_err()) {
            return Ok(None);
        }
        let mut codes = Vec::with_capacity(parts.len());
        for (c, ..) in &parts {
            codes.push(self.row_codes(*c)?);
        }
        self.step(n, n.saturating_mul(9))?;
        let placed = pool::table(n, |r| {
            let one = |at: u64, ((_, k, all), codes): (&(ColId, Vec<u64>, u64), &Codes)| {
                let own = codes.get(r).and_then(|c| k.get(*c as usize)).copied();
                at.saturating_mul(*all).saturating_add(own.unwrap_or(0))
            };
            i64::try_from(parts.iter().zip(&codes).fold(0u64, one)).unwrap_or(i64::MAX)
        });
        let by = By::Units(placed, vec![false; n]);
        let Some(made) = self.in_a_pass((Agg::Max, "MAXX"), (value, by, ReadBy::Rows), f)? else {
            return Ok(None);
        };
        self.partial = None;
        filters::took(filters::Taken::First);
        self.step(f.n, f.n.saturating_mul(4))?;
        let last = |i: usize| match made.read(i).ok().as_deref() {
            Some(V::Cur(at)) => u64::try_from(*at)
                .ok()
                .and_then(|at| at.checked_rem(values as u64))
                .and_then(|k| told.get(usize::try_from(k).ok()?).copied())
                .unwrap_or(NONE),
            _ => NONE,
        };
        Ok(Some(built(f.n, |i| {
            Ok(match last(i) {
                NONE => V::Blank,
                code => d.get(code).into_owned(),
            })
        })))
    }
}
