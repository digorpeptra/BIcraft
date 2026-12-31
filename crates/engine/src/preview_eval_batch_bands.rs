//! An expression that only compares a column of numbers with values that are the same in every row, or asks whether it
//! is blank (`docs/dev/batch-evaluation.md`, "Keys made in the question"): it is one value between two of the numbers the
//! column is compared with, whatever is made of the comparisons. It is computed once for each such band, and which band
//! a number is in is a few comparisons of plain numbers.
//!
//! Role: group column value (fast-path)

use super::super::super::cols::called;
use super::super::super::func::{Kernel, is_division};
use super::*;
use crate::preview::general::{Fail, compare_vals, strictly_equal};
use std::cmp::Ordering;

/// Most numbers a column is compared with, and most steps of a function that rises.
const MOST_ENDS: usize = 32;
const MOST_STEPS: usize = 256;

/// Bands from which the one of a number is looked for, not compared with each.
const LOOKED_FOR: usize = 24;

/// Numbers read at a time.
const READ: usize = 1 << 10;

/// A number as a column holds it: whole ones and amounts in units, the others and dates as doubles.
trait Number: Copy + Default + PartialOrd + Send + Sync + crate::preview::store::Stated {
    /// Whether it is no number that has a place among the others.
    fn odd(self) -> bool;
    /// The one before it; `None`: there is none.
    fn before(self) -> Option<Self>;
    /// The first number that is not less than `k` by `order`, which rises, and the first that is greater; `None`: every
    /// number is less, or none is.
    fn ends(k: &V, order: &dyn Fn(Self) -> Option<Ordering>) -> Option<(Self, Self)>;
    /// The one half way between two in the order of the numbers there are, when one is.
    fn between(self, other: Self) -> Option<Self>;
}

impl Number for i64 {
    fn odd(self) -> bool {
        false
    }

    fn before(self) -> Option<i64> {
        self.checked_sub(1)
    }

    fn ends(_: &V, order: &dyn Fn(i64) -> Option<Ordering>) -> Option<(i64, i64)> {
        let first = |past: Ordering| -> Option<i64> {
            let (mut low, mut high) = (i64::MIN, i64::MAX);
            if order(low)? >= past || order(high)? < past {
                return None;
            }
            // (`low` is before it, `high` is not)
            while i128::from(high) - i128::from(low) > 1 {
                let middle = low.midpoint(high);
                match order(middle)? < past {
                    true => low = middle,
                    false => high = middle,
                }
            }
            Some(high)
        };
        Some((first(Ordering::Equal)?, first(Ordering::Greater)?))
    }

    fn between(self, other: i64) -> Option<i64> {
        Some(self.midpoint(other)).filter(|m| *m != self && *m != other)
    }
}

impl Number for f64 {
    fn odd(self) -> bool {
        self.is_nan()
    }

    fn before(self) -> Option<f64> {
        Some(self.next_down()).filter(|x| x.is_finite())
    }

    fn ends(k: &V, order: &dyn Fn(f64) -> Option<Ordering>) -> Option<(f64, f64)> {
        let k = match k {
            V::Num(x) | V::Date(x) => *x,
            V::Blank => 0.0,
            // (what it is as a double is said by the comparison itself, below)
            V::Whole(n) => *n as f64,
            V::Cur(n) => *n as f64 / 10_000.0,
            _ => return None,
        };
        let next = k.next_up();
        let fine = next.is_finite()
            && order(k.next_down())? == Ordering::Less
            && order(k)? == Ordering::Equal
            && order(next)? == Ordering::Greater;
        fine.then_some((k, next))
    }

    fn between(self, other: f64) -> Option<f64> {
        // (the bits of a double, as whole numbers that follow its order)
        let place = |x: f64| match x.to_bits() as i64 {
            n if n < 0 => i64::MIN.wrapping_sub(n),
            n => n,
        };
        let middle = place(self).between(place(other))?;
        let bits = if middle < 0 {
            i64::MIN.wrapping_sub(middle)
        } else {
            middle
        };
        Some(f64::from_bits(bits as u64))
    }
}

/// What the rows of an expression are compared with.
struct Told<'x> {
    /// The numbers, and whether two that are equal to one by `<` may be told apart (`==`).
    with: Vec<(V, bool)>,
    /// What only rises, or only falls, by steps: an `INT`, a limit on a quotient.
    rises: Vec<&'x X>,
}

impl Run<'_, '_, '_> {
    /// [`Run::classes`] of `x` where it only compares the column with values that are the same in every row; `None`: it
    /// does more.
    pub(super) fn bands(
        &mut self,
        x: &X,
        f: &std::rc::Rc<Frame>,
        (data, one): (&Arc<ColData>, &Codes),
    ) -> Out<Option<Classes>> {
        let mut told = Told {
            with: Vec::new(),
            rises: Vec::new(),
        };
        if data.values.texts()
            || !self.steps(x, f, one, &mut told, MAX_DEPTH)?
            || (told.with.is_empty() && told.rises.is_empty())
        {
            return Ok(None);
        }
        let kinds = data.values.kinds();
        if kinds.none() {
            return Ok(None);
        }
        if kinds.all(Kinds::INT) {
            return self.banded::<i64>(x, f, (data, one), &told, CellValue::Int);
        }
        if kinds.all(Kinds::CURRENCY) {
            return self.banded::<i64>(x, f, (data, one), &told, CellValue::Decimal);
        }
        match numbers_as_doubles(data) {
            Some(false) => self.banded::<f64>(x, f, (data, one), &told, CellValue::Real),
            Some(true) => self.banded::<f64>(x, f, (data, one), &told, CellValue::DateTime),
            None => Ok(None),
        }
    }

    /// Whether `x` changes only where the column of the codes `one` passes one of the numbers it is compared with, which
    /// are added to `told`, or is blank.
    fn steps<'x>(
        &mut self,
        x: &'x X,
        f: &std::rc::Rc<Frame>,
        one: &Codes,
        told: &mut Told<'x>,
        depth: usize,
    ) -> Out<bool> {
        let Some(d) = depth.checked_sub(1) else {
            return Ok(false);
        };
        if let X::Cmp(op, _, sides) = x
            && matches!(*op, "=" | "==" | "<>" | "<" | "<=" | ">" | ">=")
        {
            let [a, b] = sides.as_ref();
            for (read, with) in [(a, b), (b, a)] {
                if self.is_column(read, f, one)? {
                    let value = match with {
                        X::Const(v) => v.clone(),
                        X::Slot(_) => match self.scalar(with, f)? {
                            Column {
                                data: Data::Const(v),
                                err: None,
                            } => v,
                            _ => return Ok(false),
                        },
                        _ => return Ok(false),
                    };
                    told.with.push((value, *op == "=="));
                    return Ok(told.with.len() <= MOST_ENDS);
                }
            }
        }
        let by_steps = match x {
            X::Fun(k, xs) if self.known().is_int(k) => xs.first(),
            X::Cmp("<" | "<=" | ">" | ">=", _, sides) => match sides.as_ref() {
                [a, X::Const(_)] | [X::Const(_), a] => Some(a),
                _ => None,
            },
            _ => None,
        };
        if let Some(a) = by_steps
            && self.goes_one_way(a, f, one, d)?
        {
            told.rises.push(x);
            return Ok(told.rises.len() <= MOST_ENDS);
        }
        let all: Vec<&X> = match x {
            X::Const(_) => return Ok(true),
            X::Blank(a) if self.is_column(a, f, one)? => return Ok(true),
            X::Fun(_, xs) | X::Text(_, xs) | X::First(xs) => xs.iter().collect(),
            X::Cmp(_, _, xs) | X::Both(_, xs) => xs.iter().collect(),
            X::If(xs) => xs.iter().collect(),
            X::Blank(a) => vec![a],
            _ => return Ok(false),
        };
        // (what reads nothing may be another at each call)
        if all.is_empty() {
            return Ok(false);
        }
        for x in all {
            if !self.steps(x, f, one, told, d)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether `x` only rises, or only falls, with the column of the codes `one`: that column, a constant added, taken away
    /// or multiplied, divided by one. The rounding of a double or of an amount keeps the order.
    fn goes_one_way(&mut self, x: &X, f: &std::rc::Rc<Frame>, one: &Codes, depth: usize) -> Out<bool> {
        let Some(d) = depth.checked_sub(1) else {
            return Ok(false);
        };
        let number = |x: &X| matches!(x, X::Const(V::Num(n)) if n.is_finite() && *n != 0.0);
        match x {
            X::Cmp("+" | "-" | "*", _, sides) => match sides.as_ref() {
                [a, k] | [k, a] if number(k) => self.goes_one_way(a, f, one, d),
                _ => Ok(false),
            },
            X::Cmp("/", _, sides) => match sides.as_ref() {
                [a, k] if number(k) => self.goes_one_way(a, f, one, d),
                _ => Ok(false),
            },
            X::Fun(kernel, xs) if is_division(kernel) => match xs.as_slice() {
                [a, k] if number(k) => self.goes_one_way(a, f, one, d),
                _ => Ok(false),
            },
            x => self.is_column(x, f, one),
        }
    }

    /// Whether `x` is the column whose codes in the one row of `f` are `one`.
    fn is_column(&mut self, x: &X, f: &std::rc::Rc<Frame>, one: &Codes) -> Out<bool> {
        if !matches!(x, X::Row(..) | X::Related(..)) {
            return Ok(false);
        }
        let c = self.scalar(x, f)?;
        Ok(c.err.is_none() && matches!(&c.data, Data::Coded(_, codes) if Arc::ptr_eq(codes, one)))
    }

    /// [`Run::bands`] of a column whose values are `N`, each made a value by `cell`.
    fn banded<N: Number>(
        &mut self,
        x: &X,
        f: &std::rc::Rc<Frame>,
        (data, one): (&Arc<ColData>, &Codes),
        told: &Told<'_>,
        cell: impl Fn(N) -> CellValue,
    ) -> Out<Option<Classes>> {
        let lang = self.known().lang;
        let value = |n: N| V::of_cell(&cell(n));
        // the first number of each band but the first
        let mut starts: Vec<N> = Vec::with_capacity(told.with.len().saturating_mul(2));
        for (k, strictly) in &told.with {
            let order = |n: N| -> Option<Ordering> {
                let r: Result<Option<Ordering>, Fail> = compare_vals(lang, &value(n), k);
                // (beside what is no number there is no order)
                r.ok().flatten()
            };
            let Some((from, past)) = N::ends(k, &order) else {
                return Ok(None);
            };
            // (several numbers that `<` finds equal to it: `==` may not)
            if *strictly && past.before().is_none_or(|n| n != from) {
                return Ok(None);
            }
            starts.extend([from, past]);
        }
        if !told.rises.is_empty() {
            let Some(ends) = ends_of::<N>(data) else {
                return Ok(None);
            };
            for x in &told.rises {
                let at = |n: N| risen(x, &value(n), MAX_DEPTH);
                if stepped(ends, &at, &mut starts).is_none() {
                    return Ok(None);
                }
            }
            // (one value for every number)
            if starts.is_empty() {
                starts.push(ends.0);
            }
        }
        starts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
        starts.dedup_by(|a, b| a == b);
        // a number of each band, after the blank
        let Some(before) = starts.first().and_then(|n| n.before()) else {
            return Ok(None);
        };
        let mut some = vec![V::Blank, value(before)];
        some.extend(starts.iter().map(|n| value(*n)));
        let card = some.len();
        let mut found = Found::default();
        let Some(node) = self.node(x, f, &mut found, MAX_DEPTH)? else {
            return Ok(None);
        };
        let some = Column::of(Data::Vals(Arc::new(some)));
        let mut leaves = Vec::with_capacity(found.leaves.len());
        for c in found.leaves {
            let c = match &c.data {
                _ if c.err.is_some() => return Ok(None),
                Data::Const(_) => c,
                Data::Coded(_, codes) if Arc::ptr_eq(codes, one) => some.clone(),
                _ => return Ok(None),
            };
            leaves.push(Leaf {
                at: None,
                by: None,
                of: Source::Column(c),
                err: None,
            });
        }
        let made = self.made_whole(node, leaves, card)?;
        if made.fails() {
            return Ok(None);
        }
        let n = data.values.len();
        self.step_rows(n, n.saturating_mul(2))?;
        let task = task_of(n);
        let part = |t: usize| -> Option<Vec<u16>> {
            let from = t.saturating_mul(task);
            let mut bands = vec![1u16; task.min(n.saturating_sub(from))];
            let mut held = [N::default(); READ];
            for (k, bands) in bands.chunks_mut(READ).enumerate() {
                let held = held.get_mut(..bands.len())?;
                held.fill(N::default());
                if !data
                    .values
                    .numbers(from.saturating_add(k.saturating_mul(READ)), held)
                    || in_bands(held, &starts, bands)
                {
                    return None;
                }
            }
            Some(bands)
        };
        let tasks = n.div_ceil(task);
        let parts = pool::map(tasks, part).unwrap_or_else(|| (0..tasks).map(part).collect());
        let Some(mut parts) = parts.into_iter().collect::<Option<Vec<_>>>() else {
            return Ok(None);
        };
        for code in data.values.blank_codes() {
            let part = parts.get_mut(code.checked_div(task).unwrap_or(0));
            if let Some(b) = part.and_then(|p| p.get_mut(code.checked_rem(task).unwrap_or(0))) {
                *b = 0;
            }
        }
        #[cfg(test)]
        BANDED.with(|b| b.set(b.get().saturating_add(1)));
        let same: Vec<u32> = (0..card).map(|k| u32::try_from(k).unwrap_or(0)).collect();
        let bands = Classes {
            parts: parts.into_iter().map(|p| (p, same.clone())).collect(),
            task,
            card,
            values: some,
        };
        Ok(bands.then(&made))
    }
}

/// `x`, which [`Run::goes_one_way`] or is told by one that does, where the column is `v`; `None`: an error.
fn risen(x: &X, v: &V, depth: usize) -> Option<V> {
    let d = depth.checked_sub(1)?;
    let of = |k: &Kernel, xs: &[X]| {
        let args = xs.iter().map(|x| risen(x, v, d)).collect::<Option<Vec<V>>>()?;
        called(k, args).ok()
    };
    match x {
        X::Const(k) => Some(k.clone()),
        X::Row(..) | X::Related(..) => Some(v.clone()),
        X::Fun(k, xs) => of(k, xs),
        X::Cmp(_, k, xs) => of(k, xs.as_ref()),
        _ => None,
    }
}

/// The least and the greatest number of the column `d`; `None`: it has none, or one that has no place among the others.
fn ends_of<N: Number>(d: &ColData) -> Option<(N, N)> {
    let (n, mut blank) = (d.values.len(), d.values.blank_codes());
    blank.sort_unstable();
    let part = |t: usize| -> Option<Option<(N, N)>> {
        let from = t.saturating_mul(TASK);
        let mut own = vec![N::default(); TASK.min(n.saturating_sub(from))];
        if !d.values.numbers(from, &mut own) {
            return None;
        }
        // (a blank stands as any number that is one)
        let first = blank.partition_point(|b| *b < from);
        let none = blank.get(first..).unwrap_or(&[]);
        let none: Vec<usize> = none
            .iter()
            .map_while(|b| (*b < from + own.len()).then(|| b - from))
            .collect();
        let some = (0..own.len()).find(|i| none.binary_search(i).is_err());
        let Some(some) = some.and_then(|i| own.get(i).copied()) else {
            return Some(None);
        };
        for i in none {
            if let Some(x) = own.get_mut(i) {
                *x = some;
            }
        }
        bicraft_scan::wide(
            #[inline(always)]
            || {
                let (mut low, mut high, mut odd) = (some, some, false);
                for x in &own {
                    odd |= x.odd();
                    low = if *x < low { *x } else { low };
                    high = if *x > high { *x } else { high };
                }
                (!odd).then_some(Some((low, high)))
            },
        )
    };
    let tasks = n.div_ceil(TASK);
    let parts = pool::map(tasks, part).unwrap_or_else(|| (0..tasks).map(part).collect());
    let mut all: Option<(N, N)> = None;
    for p in parts {
        let Some((low, high)) = p? else { continue };
        all = Some(match all {
            None => (low, high),
            Some((a, b)) => (if low < a { low } else { a }, if high > b { high } else { b }),
        });
    }
    all
}

/// Adds to `starts` the first number of each value that `at`, which only rises or only falls, has after its first one from
/// `low` to `high`; `None`: it is an error, or has too many.
fn stepped<N: Number>((low, high): (N, N), at: &dyn Fn(N) -> Option<V>, starts: &mut Vec<N>) -> Option<()> {
    let same = |a: &V, b: &V| strictly_equal(a, b).ok();
    let (mut from, mut own, last) = (low, at(low)?, at(high)?);
    for _ in 0..MOST_STEPS {
        if same(&own, &last)? {
            return Some(());
        }
        // (`from` has the value looked at, `past` another)
        let mut past = high;
        while let Some(middle) = from.between(past) {
            match same(&at(middle)?, &own)? {
                true => from = middle,
                false => past = middle,
            }
        }
        starts.push(past);
        (from, own) = (past, at(past)?);
    }
    None
}

#[cfg(test)]
thread_local! {
    /// Expressions told by their bands since they were counted.
    pub(in super::super::super) static BANDED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Adds to each of `bands` how many of `starts` its number is not before; `true`: one of them has no place among the
/// others.
fn in_bands<N: Number>(numbers: &[N], starts: &[N], bands: &mut [u16]) -> bool {
    bicraft_scan::wide(
        #[inline(always)]
        || {
            if starts.len() > LOOKED_FOR {
                for (b, n) in bands.iter_mut().zip(numbers) {
                    let before = starts.partition_point(|s| *n >= *s);
                    *b = b.wrapping_add(before as u16);
                }
                return numbers.iter().fold(false, |odd, n| odd | n.odd());
            }
            for s in starts {
                for (b, n) in bands.iter_mut().zip(numbers) {
                    *b = b.wrapping_add(u16::from(*n >= *s));
                }
            }
            numbers.iter().fold(false, |odd, n| odd | n.odd())
        },
    )
}
