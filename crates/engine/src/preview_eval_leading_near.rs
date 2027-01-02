//! The first groups from the least or the largest value, found from their rows ([`super`], G1176).
//!
//! An average of some numbers is no less than the least of them, nor is a sum of numbers none negative, nor the ratio of two sums than
//! the least ratio of their rows where the divisors are positive. So a group whose value is `x` at most has a row whose own number is
//! `x` at most: the groups of the rows of the least numbers are made, and no other, and they hold the first ones as soon as enough
//! of their values are no more than the greatest number looked at. From the largest value it is the same the other way, but for a sum or
//! a count, which many small numbers make: what the rows of a group add up to is taken.
//!
//! For this each group has a place among as many as there are rows, which it may share with others. A place holds the sum of its rows,
//! and each row is given what its place holds: no group's value comes before it, and the rows that are looked at are every row of their
//! groups, whose values are then made of these rows alone.
//!
//! Where the numbers of a sum are whole, or amounts, the places add them up as whole numbers, to the last one. The groups of the largest
//! sums are then told among themselves too, and where more of them tie for the last one than are wanted (a quantity of one to twenty, with about
//! a row for each group), only those of the first values of the column that orders the ties are made.
//!
//! It is left to the whole grouping where a sum has numbers on both sides of zero, where a divisor is not positive, where a blank would
//! change the value, where the largest number of a sum of decimal numbers is on many rows, and past a quarter of the rows.
//!
//! Role: group row visual (fast-path)

use std::sync::atomic::{AtomicU64, Ordering};

use bicraft_env::seams::Seam;
use bicraft_env::timings::mark;
use bicraft_model::NameCase;
use bicraft_scan::pool;
use bicraft_vertipaq::CellValue;

use super::super::mem::Charge;
use super::super::storage::cells::CellItem;
use super::super::storage::fewrows::Left;
use super::super::tables::sort_cmp;
use super::*;
use crate::preview::seam;
use crate::preview::store::ColData;

/// Rows of a table from which the first groups are looked for so.
pub(in crate::preview::general) const LARGE: Seam = seam("leading::near::LARGE", 1 << 19, 24);

/// Rows looked at first for each group wanted, and how many times more each time.
const ROWS_A_GROUP: usize = limit(8, 2);
const SOME: usize = limit(1 << 13, 4);
const MORE: usize = 8;

/// Parts of the rows that are looked at, at most: past them every group costs as little.
const PART_OF_ROWS: usize = limit(4, 1);

/// The part of the rows that tie for the largest number from which a sum over about one of them is not looked for so.
const TIED: usize = 100;

/// The unit of an amount.
const CENT: f64 = 1.0e-4;

/// Values of a column that are put in order for the groups that tie, at most.
const MOST_ORDERED: usize = 1 << 20;

/// How many times the rows of the largest sums are added up again in other places.
const AGAIN: usize = 3;

/// Numbers a place among them is guessed from.
const SAMPLED: usize = limit(1 << 16, 1 << 10);

/// Steps of an expression by row.
const MOST_STEPS: usize = 32;

/// How far an amount may be from the number it stands for: half its last digit, and as much for the quotient of two.
const DIGIT: f64 = 1.0e-4;

/// The column that orders the groups of one value: its place among the grouping ones, whether from its last value, the rank of each of
/// its codes, and its values.
type Ordered = (usize, bool, Arc<(Vec<u32>, Vec<u32>)>, Arc<ColData>);

/// The first groups asked for, and what was found of them.
pub(in crate::preview::general) struct ByRows {
    /// How many groups, and whether from the largest value.
    pub(in crate::preview::general) take: usize,
    pub(in crate::preview::general) desc: bool,
    /// The value is the only one shown: a group where it is blank has no row.
    pub(in crate::preview::general) alone: bool,
    /// The column that orders the groups of one value, whether from its last value; `None`: nothing does, or what is not told here.
    pub(in crate::preview::general) then: Option<(ColId, bool)>,
    /// The rows to look at next, or the number up to which all of them are: the value of the last group wanted among those found.
    rows: usize,
    wanted: Option<f64>,
    /// The number of each row, once it was made.
    ready: Option<Ready>,
    /// No group left out has a value before this one.
    pub(in crate::preview::general) upto: f64,
}

impl ByRows {
    pub(in crate::preview::general) fn new(take: usize, desc: bool, alone: bool) -> ByRows {
        ByRows {
            take,
            desc,
            alone,
            then: None,
            wanted: None,
            ready: None,
            rows: take.saturating_mul(ROWS_A_GROUP).max(SOME),
            upto: f64::NAN,
        }
    }

    /// Whether each group of the rows has a value.
    pub(in crate::preview::general) fn is_full(&self) -> bool {
        self.ready.as_ref().is_some_and(|r| r.full)
    }

    /// Looks next at the rows that may make a group come before one of the value `last`, that of the last one wanted among those found;
    /// `None`: they are fewer, and more rows are.
    pub(in crate::preview::general) fn again(&mut self, last: Option<f64>) {
        self.wanted = last;
    }

    /// Whether a group of value `x` comes before every one that was left out.
    pub(in crate::preview::general) fn holds(&self, x: f64) -> bool {
        if self.desc { x > self.upto } else { x < self.upto }
    }
}

/// The number of a row, by the numbers that its columns have there.
enum Num {
    Const(f64),
    /// The column at this place of those read.
    Col(usize),
    /// One where that column has a value.
    There(usize),
    Of(Op, Box<(Num, Num)>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Add,
    Sub,
    Mul,
    /// Of two sums: the divisor is to be positive in every row.
    Ratio,
}

/// What a value is made of, for each row.
struct RowNumber {
    num: Num,
    /// It adds the numbers of its rows up, or is no more than their sum: none is to be negative.
    sum: bool,
    /// It is their very sum.
    very: bool,
}

/// The rows of a table, and what each is among the first by.
struct Ready {
    left: Left,
    /// The other side of zero from the largest: the first ones are the least.
    numbers: Vec<f64>,
    /// How far one may be from what the evaluator makes of it.
    far: f64,
    /// Each is what the rows of its place add up to: those of one group have one number.
    summed: bool,
    /// Each row has one.
    full: bool,
    /// What its sums are counted with, where they are whole numbers.
    counted: Option<Counted>,
    _held: Charge,
}

/// What the numbers of the rows are, where their sums are told to the last unit: whole numbers of `unit`.
struct Counted {
    unit: f64,
    num: Num,
    cols: Vec<Column>,
    /// Some of the numbers, one row in `step`, in order: no sum of a group is less than that of any of its rows.
    some: Vec<f64>,
    step: usize,
}

impl Counted {
    /// The units of the row `i`, the other side of zero; infinite: it has none.
    fn at(&self, i: usize) -> f64 {
        match self.num.at(&self.cols, i).0 {
            x if x.is_finite() => -(x / self.unit).round(),
            _ => f64::INFINITY,
        }
    }

    /// A number that some `rows` of them are no more than.
    fn last(&self, rows: usize) -> Option<f64> {
        let at = (rows / self.step.max(1)).min(self.some.len().checked_sub(1)?);
        self.some.get(at).copied()
    }
}

/// Where the groups of some rows are, each in one place, which others may share.
struct Places {
    /// The place of each row, as it was mixed of its codes.
    mixed: Vec<u64>,
    bits: u32,
}

/// Groups among which the first ones are.
pub(in crate::preview::general) struct Found {
    pub(in crate::preview::general) combos: Combos,
    /// The values of the columns that they have, where these are few.
    pub(in crate::preview::general) columns: Vec<Filter>,
    /// Their rows, every one, where these are told: what reads them alone is the same under it.
    pub(in crate::preview::general) rows: Option<Filter>,
}

/// What some rows of the largest sums tell.
struct Looked {
    /// The groups that come before every other, where they are as many as are wanted.
    found: Option<Found>,
    /// The units that none of these is less than.
    last: f64,
    /// How many rows were looked at.
    rows: usize,
}

/// The columns read and the steps taken so far.
#[derive(Default)]
struct Read {
    cols: Vec<ColId>,
    steps: usize,
}

/// The numbers of some rows of a column: that of each of its codes, and the codes of the rows.
struct Column {
    values: Vec<f64>,
    codes: Arc<Vec<u32>>,
}

impl Num {
    fn of(op: Op, a: Num, b: Num) -> Num {
        Num::Of(op, Box::new((a, b)))
    }

    /// The number of the row `i`, and how far from it the value that the evaluator gives it may be; NaN: none.
    fn at(&self, cols: &[Column], i: usize) -> (f64, f64) {
        match self {
            Num::Const(x) => (*x, 0.0),
            Num::Col(c) => {
                let x = cols.get(*c).and_then(|c| {
                    let code = *c.codes.get(i)?;
                    c.values.get(code as usize).copied()
                });
                (x.unwrap_or(f64::NAN), 0.0)
            }
            Num::There(c) => match Num::Col(*c).at(cols, i).0.is_nan() {
                true => (f64::NAN, 0.0),
                false => (1.0, 0.0),
            },
            Num::Of(op, of) => {
                let ((a, far_a), (b, far_b)) = (of.0.at(cols, i), of.1.at(cols, i));
                let (x, far) = match op {
                    Op::Add => (a + b, far_a + far_b),
                    Op::Sub => (a - b, far_a + far_b),
                    // (the product of two amounts is rounded as one)
                    Op::Mul => (a * b, a.abs() * far_b + b.abs() * far_a + far_a * far_b + DIGIT),
                    Op::Ratio if b > far_b => {
                        let x = a / b;
                        (x, (far_a + x.abs() * far_b) / (b - far_b))
                    }
                    Op::Ratio => (f64::NAN, 0.0),
                };
                (x, far + x.abs() * 1.0e-12)
            }
        }
    }
}

impl<'c, 'a> Engine<'c, 'a> {
    /// The groups of `groups`, whose rows are those of `t` that `fc` leaves, that may be among the first by `item`, as `near` asks.
    /// `None`: they are not told by their rows, or all of them cost as little.
    pub(in crate::preview::general) fn groups_near(
        &mut self,
        near: &mut ByRows,
        item: CellItem<'_>,
        t: TabId,
        groups: &[ColId],
        fc: &FCtx,
    ) -> Result<Option<Found>, Fail> {
        let all = self.rows(t)?;
        if all < LARGE.get()
            || near.take == 0
            || !self.over_tables.is_empty()
            || near.wanted.is_none() && near.rows > all / PART_OF_ROWS
        {
            return Ok(None);
        }
        // (a value that no row makes, or an error in a group that is left out)
        if !self.of_own_rows(std::slice::from_ref(&item))? {
            return Ok(None);
        }
        // (each row makes one group, one that is shown)
        for g in groups {
            if self.lut_unmade(fc, t, *g)?.is_none() || self.blank_lost(*g)? {
                return Ok(None);
            }
        }
        if near.ready.is_none() {
            near.ready = self.numbers_for(near, &item, t, groups, fc)?;
        }
        let Some(ready) = &near.ready else {
            return Ok(None);
        };
        if ready.counted.is_some() {
            return self.groups_counted(near, t, groups, fc);
        }
        let n = ready.numbers.len();
        // (a sum of many numbers, one after the other or not, differs by its last digits)
        let about = |x: f64| ready.far + DIGIT + x.abs() * 1.0e-9;
        // the greatest number looked at: that of the last group wanted among those found, or one guessed from some of them, which as many
        // rows as wanted are no more than, about
        let last = match near.wanted {
            Some(x) => Some(if near.desc { -x } else { x }),
            None => place_of(&ready.numbers, near.rows),
        };
        // (with those that tie with it, which come before all that are left out)
        let Some(last) = last.map(|x| x + 3.0 * about(x)) else {
            return Ok(None);
        };
        self.tick(n)?;
        let numbers = ready.numbers.as_slice();
        let kept = pool::table(n, |i| numbers.get(i).is_some_and(|x| *x <= last));
        let Some(some) = self.left_among(&ready.left, |i| kept.get(i) == Some(&true)) else {
            return Ok(None);
        };
        drop(kept);
        if bicraft_env::timings::on() {
            mark(&format!("first groups by value: {} rows of {n}", some.len()));
        }
        if some.len() > n / PART_OF_ROWS {
            return Ok(None);
        }
        near.rows = near.rows.max(some.len()).saturating_mul(MORE);
        let (last, summed) = (last - about(last), ready.summed);
        near.upto = if near.desc { -last } else { last };
        self.groups_those_make(some, (t, summed), groups, fc)
    }

    /// The number of each row of `t` that `fc` leaves; `None`: as [`Engine::groups_near`] says it.
    fn numbers_for(
        &mut self,
        near: &ByRows,
        item: &CellItem<'_>,
        t: TabId,
        groups: &[ColId],
        fc: &FCtx,
    ) -> Result<Option<Ready>, Fail> {
        let mut read = Read::default();
        let Some(by_row) = self.by_row_of(item, t, near.desc, &mut read)? else {
            return Ok(None);
        };
        let Some(mut left) = self.rows_left(t, fc, None)? else {
            return Ok(None);
        };
        let n = left.len();
        if n < LARGE.get() || near.rows > n / PART_OF_ROWS {
            return Ok(None);
        }
        let bytes = n.saturating_mul(size_of::<f64>());
        let Some(_held) = self.room_for(&|| format!("a number for each of {n} rows"), bytes) else {
            return Ok(None);
        };
        let mut cols = Vec::with_capacity(read.cols.len());
        for c in &read.cols {
            let Some(column) = self.numbers_of_rows(&mut left, *c)? else {
                return Ok(None);
            };
            cols.push(column);
        }
        self.tick(n)?;
        let unit = match by_row.very && near.desc {
            true => self.unit_of(&by_row.num, &read.cols),
            false => None,
        };
        let Some((mut numbers, mut far, full)) = numbers_by_row(&by_row, &cols, n, near, unit.is_some())
        else {
            return Ok(None);
        };
        let unit = unit.filter(|unit| in_units(&mut numbers, *unit));
        let counted = unit.map(|unit| {
            let step = (n / SAMPLED).max(1);
            let mut some: Vec<f64> = numbers.iter().copied().step_by(step).collect();
            some.sort_unstable_by(f64::total_cmp);
            Counted {
                unit,
                num: by_row.num,
                cols,
                some,
                step,
            }
        });
        mark("first groups by value: numbers read");
        let summed = by_row.sum && near.desc;
        if summed {
            // (about a row for each group, and as large a number on many of them: no more are left out than there are rows that tie)
            let most = numbers.iter().copied().fold(0.0, f64::min);
            let tied = numbers.iter().filter(|x| **x == most).count();
            if counted.is_none() && tied > n / TIED && self.most_groups(groups)? / 2 > n {
                return Ok(None);
            }
            let Some((places, _mixed)) = self.places_of(&mut left, groups, fc, None)? else {
                return Ok(None);
            };
            self.tick(n)?;
            let bytes = (1usize << places.bits).saturating_mul(size_of::<u64>());
            let Some(_held) = self.room_for(&|| "the sums of the rows by place".into(), bytes) else {
                return Ok(None);
            };
            if places.add_up(&mut numbers).is_none() {
                return Ok(None);
            }
            far = 0.0;
            mark("first groups by value: numbers by place");
        }
        Ok(Some(Ready {
            left,
            numbers,
            far,
            summed,
            full,
            counted,
            _held,
        }))
    }

    /// What the number of a row, made of `cols`, is a whole number of; `None`: it is rounded, or is a decimal number.
    fn unit_of(&mut self, num: &Num, cols: &[ColId]) -> Option<f64> {
        Some(match num {
            Num::Const(x) if x.fract() != 0.0 => return None,
            Num::Const(_) | Num::There(_) => 1.0,
            Num::Col(at) => match self.col_type(*cols.get(*at)?)? {
                DataType::Int64 => 1.0,
                DataType::Decimal => CENT,
                _ => return None,
            },
            Num::Of(op, of) => {
                let (a, b) = (self.unit_of(&of.0, cols)?, self.unit_of(&of.1, cols)?);
                match op {
                    Op::Add | Op::Sub => a.min(b),
                    Op::Mul if a == 1.0 || b == 1.0 => a.min(b),
                    Op::Mul | Op::Ratio => return None,
                }
            }
        })
    }

    /// [`Engine::groups_near`] of the largest sums, which are counted to the last unit: the groups that come first, and no other.
    fn groups_counted(
        &mut self,
        near: &mut ByRows,
        t: TabId,
        groups: &[ColId],
        fc: &FCtx,
    ) -> Result<Option<Found>, Fail> {
        // (the order of the values of the column that orders the ties)
        let order = match near.then {
            Some((c, desc)) => match groups.iter().position(|g| *g == c) {
                Some(at) => {
                    let d = self.col(c)?;
                    (d.values.len() <= MOST_ORDERED).then(|| (at, desc, self.rank_table(&d), d))
                }
                None => None,
            },
            None => None,
        };
        // the place of a code, from the first
        let place = |code: u32| match &order {
            Some((_, desc, ranks, _)) => {
                let rank = ranks.0.get(code as usize).copied().unwrap_or(u32::MAX);
                if *desc {
                    u32::MAX.saturating_sub(rank)
                } else {
                    rank
                }
            }
            None => 0,
        };
        loop {
            let Some(mut ready) = near.ready.take() else {
                return Ok(None);
            };
            let n = ready.numbers.len();
            let (at, take) = (near.rows, near.take);
            let found = self.first_counted(&mut ready, (at, take), (t, groups, fc), (&order, &place));
            let unit = ready.counted.as_ref().map_or(1.0, |c| c.unit);
            near.ready = Some(ready);
            let Some(Looked { found, last, rows }) = found? else {
                return Ok(None);
            };
            near.rows = at.max(rows).saturating_mul(MORE);
            if let Some(found) = found {
                near.upto = (last - 0.5) * unit;
                return Ok(Some(found));
            }
            if near.rows > n / PART_OF_ROWS {
                return Ok(None);
            }
        }
    }

    /// The first groups of some `at` rows of the largest sums, where they are `take` at least. `None`: a quarter of the rows do not tell.
    fn first_counted(
        &mut self,
        ready: &mut Ready,
        (at, take): (usize, usize),
        (t, groups, fc): (TabId, &[ColId], &FCtx),
        (order, place): (&Option<Ordered>, &(dyn Fn(u32) -> u32 + Sync)),
    ) -> Result<Option<Looked>, Fail> {
        let n = ready.numbers.len();
        let Some(counted) = &ready.counted else {
            return Ok(None);
        };
        // (from the largest: each is the other side of zero. A group without a number may be one of zero)
        let Some(last) = counted.last(at).filter(|x| *x < 0.0) else {
            return Ok(None);
        };
        self.tick(n)?;
        // the rows of the places that hold as much, which several groups may share: most of these are left out by adding up the rows
        // left in other places
        let numbers = ready.numbers.as_slice();
        let of_block = |b: usize| {
            let from = b.saturating_mul(BLOCK);
            let some = numbers.iter().skip(from).take(BLOCK).zip(from..);
            let some = some.filter(|(x, _)| **x <= last).map(|(x, i)| (numbered(i), *x));
            some.collect::<Vec<(u32, f64)>>()
        };
        let bytes = n.saturating_mul(size_of::<(u32, f64)>());
        let Some(_rows) = self.room_for(&|| "the rows of the largest sums".into(), bytes) else {
            return Ok(None);
        };
        let Some(rows) = pool::map(n.div_ceil(BLOCK), of_block) else {
            return Ok(None);
        };
        let (mut rows, mut sums): (Vec<u32>, Vec<f64>) = rows.into_iter().flatten().unzip();
        for _ in 0..AGAIN {
            let before = rows.len();
            if before <= at.saturating_mul(2) {
                break;
            }
            let Some((places, _mixed)) = self.places_of(&mut ready.left, groups, fc, Some(&rows))? else {
                return Ok(None);
            };
            self.tick(before)?;
            sums = pool::table(before, |i| {
                rows.get(i).map_or(f64::INFINITY, |row| counted.at(*row as usize))
            });
            if places.add_up(&mut sums).is_none() {
                return Ok(None);
            }
            (rows, sums) = (rows.iter().copied().zip(sums))
                .filter(|(_, x)| *x <= last)
                .unzip();
            if rows.len() > before / 4 * 3 {
                break;
            }
        }
        // the last place among those that tie whose groups are made
        let tied = sums.iter().filter(|x| **x == last).count();
        let mut upto = u32::MAX;
        if let Some((column, _, _, d)) = order
            && tied > at.saturating_mul(2)
            && let Some(c) = groups.get(*column)
        {
            let Some(own) = self.codes_left(&mut ready.left, fc, *c)? else {
                return Ok(None);
            };
            let code = |row: u32| own.get(row as usize).copied().unwrap_or(0);
            let mut met = vec![0u32; d.values.len()];
            for (row, _) in rows.iter().zip(&sums).filter(|(_, x)| **x == last) {
                if let Some(m) = met.get_mut(code(*row) as usize) {
                    *m = m.saturating_add(1);
                }
            }
            let mut places: Vec<(u32, u32)> =
                (0u32..).zip(&met).map(|(code, _)| (place(code), code)).collect();
            places.sort_unstable();
            let (mut sum, mut until) = (0usize, None::<u32>);
            for (p, code) in places {
                // (values that are one in the order go together)
                if let Some(of) = until
                    && sum >= at
                {
                    let (a, b) = (V::of_code(&d.values, of), V::of_code(&d.values, code));
                    if !sort_cmp(self.lang, &a, &b).is_eq() {
                        break;
                    }
                }
                sum = sum.saturating_add(met.get(code as usize).copied().unwrap_or(0) as usize);
                (upto, until) = (p, Some(code));
            }
            let kept = |(row, x): &(u32, f64)| *x < last || place(code(*row)) <= upto;
            rows = rows
                .iter()
                .copied()
                .zip(sums)
                .filter(kept)
                .map(|(row, _)| row)
                .collect();
        }
        let looked = rows.len();
        if bicraft_env::timings::on() {
            mark(&format!(
                "first groups by value: {looked} rows of {n}, {tied} tied"
            ));
        }
        if looked > n / PART_OF_ROWS {
            return Ok(None);
        }
        let mut next = rows.iter().copied().peekable();
        let Some(mut some) = self.left_among(&ready.left, |i| next.next_if_eq(&numbered(i)).is_some()) else {
            return Ok(None);
        };
        // the sums of their groups, whose rows are all there, and those that come before every group left out
        let Some((combos, ids)) = self.combos_and_ids(&mut some, fc, groups)? else {
            return Ok(None);
        };
        let mut sums = vec![0.0f64; combos.len()];
        for (row, id) in rows.iter().zip(ids.iter()) {
            let x = counted.at(*row as usize);
            if let Some(sum) = sums.get_mut(*id as usize).filter(|_| x.is_finite()) {
                *sum -= x;
            }
        }
        let rows = looked;
        let column = order.as_ref().map(|(column, ..)| *column);
        let first: Vec<usize> = (combos.iter().zip(&sums).enumerate())
            .filter(|(_, (combo, sum))| {
                let tied = || {
                    let code = column.and_then(|c| combo.get(c));
                    upto == u32::MAX || code.is_some_and(|code| place(*code) <= upto)
                };
                -**sum < last || -**sum == last && tied()
            })
            .map(|(i, _)| i)
            .collect();
        let last = -last;
        if first.len() < take {
            return Ok(Some(Looked {
                found: None,
                last,
                rows,
            }));
        }
        let width = groups.len();
        let of: Vec<u32> = (first.iter().filter_map(|i| combos.get(*i)).flatten().copied()).collect();
        let codes = |i: usize, out: &mut [u32]| {
            let from = i.saturating_mul(width);
            out.iter_mut()
                .zip(of.iter().skip(from))
                .for_each(|(o, code)| *o = *code);
        };
        let combos = Combos::filled(width, first.len(), codes);
        let found = Some(self.found(some, (t, true), groups, combos)?);
        Ok(Some(Looked { found, last, rows }))
    }

    /// The places of the groups of the rows `left`, or of those `only` among them, which then share others; `None`: there is no room for
    /// them.
    fn places_of(
        &mut self,
        left: &mut Left,
        groups: &[ColId],
        fc: &FCtx,
        only: Option<&[u32]>,
    ) -> Result<Option<(Places, Charge)>, Fail> {
        let n = only.map_or(left.len(), <[u32]>::len);
        let Some(held) = self.room_for(
            &|| format!("the places of {n} rows"),
            n.saturating_mul(size_of::<u64>()),
        ) else {
            return Ok(None);
        };
        let mut mixed = vec![only.map_or(0, |only| only.len() as u64); n];
        for g in groups {
            let Some(codes) = self.codes_left(left, fc, *g)? else {
                return Ok(None);
            };
            // (the odd number nearest 2^64 over the golden ratio: Knuth, TAOCP 3, 6.4)
            let with = |m: &mut u64, code: u32| {
                let x = (*m ^ (*m >> 32)).wrapping_add(u64::from(code)).wrapping_add(1);
                *m = x.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            };
            let mix = |from: usize, part: &mut [u64]| match only {
                None => {
                    for (m, code) in part.iter_mut().zip(codes.iter().skip(from)) {
                        with(m, *code);
                    }
                }
                Some(only) => {
                    for (m, row) in part.iter_mut().zip(only.iter().skip(from)) {
                        with(m, codes.get(*row as usize).copied().unwrap_or(0));
                    }
                }
            };
            if pool::parts(&mut mixed, 1, mix).is_none() {
                return Ok(None);
            }
        }
        let bits = n
            .saturating_add(n / 2)
            .next_power_of_two()
            .trailing_zeros()
            .clamp(PARTS, MOST_BITS);
        Ok(Some((Places { mixed, bits }, held)))
    }

    /// The groups that the rows `rows` of `t` make; `whole`: they are every row of these.
    fn groups_those_make(
        &mut self,
        mut rows: Left,
        (t, whole): (TabId, bool),
        groups: &[ColId],
        fc: &FCtx,
    ) -> Result<Option<Found>, Fail> {
        let Some(combos) = self.combos_of_rows(&mut rows, fc, groups)? else {
            return Ok(None);
        };
        self.found(rows, (t, whole), groups, combos).map(Some)
    }

    /// The groups `combos`, which the rows `rows` of `t` make; `whole`: they are every row of these.
    fn found(
        &mut self,
        rows: Left,
        (t, whole): (TabId, bool),
        groups: &[ColId],
        combos: Combos,
    ) -> Result<Found, Fail> {
        mark("first groups by value: listed");
        let columns = self.values_met(groups, combos.iter())?;
        let rows = whole.then(|| {
            let mut mask = rows.mask();
            // (the blank row is none of them)
            mask.push(false);
            Filter {
                table: t,
                cols: Arc::new(self.value_cols(t)),
                kind: FKind::Rows(Arc::new(mask)),
            }
        });
        #[cfg(test)]
        NEAR.with(|n| n.set(n.get().saturating_add(1)));
        Ok(Found {
            combos,
            columns,
            rows,
        })
    }

    /// The filters on the values that `combos` have of each of `groups`, where these are few.
    pub(in crate::preview::general) fn values_met<'x>(
        &mut self,
        groups: &[ColId],
        combos: impl Iterator<Item = &'x [u32]>,
    ) -> Result<Vec<Filter>, Fail> {
        let mut met = Vec::with_capacity(groups.len());
        for g in groups {
            met.push(vec![false; self.col(*g)?.values.len()]);
        }
        for combo in combos {
            for (met, code) in met.iter_mut().zip(combo) {
                if let Some(m) = met.get_mut(*code as usize) {
                    *m = true;
                }
            }
        }
        let mut out = Vec::new();
        for (g, met) in groups.iter().zip(met) {
            let card = met.len();
            let codes: Vec<u32> = (0u32..).zip(met).filter(|(_, m)| *m).map(|(c, _)| c).collect();
            if few_left(codes.len() as u64, card) {
                out.push(self.codes_filter(*g, &codes)?);
            }
        }
        Ok(out)
    }

    /// The number that each of the values of `c` is, and the codes of the rows `left`; `None`: some are no numbers.
    fn numbers_of_rows(&mut self, left: &mut Left, c: ColId) -> Result<Option<Column>, Fail> {
        let d = self.col(c)?;
        if !d.only_numbers() {
            return Ok(None);
        }
        d.values.ready();
        let card = d.values.len();
        let Some(_held) = self.room_for(&|| "the numbers of a column".into(), card.saturating_mul(8)) else {
            return Ok(None);
        };
        let of = |v: &CellValue| match v {
            CellValue::Int(x) => *x as f64,
            CellValue::Decimal(x) => *x as f64 / 1e4,
            CellValue::Real(x) => *x,
            _ => f64::NAN,
        };
        let values = pool::table(card, |code| d.values.with(code, of));
        let codes = self.own_codes(left, c)?;
        Ok(Some(Column { values, codes }))
    }

    /// What `item` is made of for each row of `t`, where its value in a group is no less than the least of them, or no more than the
    /// greatest (`desc`). `None`: it may be.
    fn by_row_of(
        &mut self,
        item: &CellItem<'_>,
        t: TabId,
        desc: bool,
        read: &mut Read,
    ) -> Result<Option<RowNumber>, Fail> {
        match item {
            CellItem::Agg(agg, c) => self.agg_by_row((*agg, *c), t, desc, read),
            CellItem::Expr(e) => self.value_by_row(e, &mut Vec::new(), t, desc, read),
            CellItem::Measure(def) => match &def.expr {
                Some(e) => self.value_by_row(e, &mut Vec::new(), t, desc, read),
                None => Ok(None),
            },
        }
    }

    fn agg_by_row(
        &mut self,
        (agg, c): (Agg, ColId),
        t: TabId,
        desc: bool,
        read: &mut Read,
    ) -> Result<Option<RowNumber>, Fail> {
        let num = match agg {
            Agg::Avg | Agg::Min | Agg::Max | Agg::Sum => self.column_by_row(c, t, read)?,
            // (from the least, nearly every group is one of the first. No more values than rows)
            Agg::CountRows | Agg::Distinct if desc && self.col_table(c)? == t => Some(Num::Const(1.0)),
            Agg::Count if desc => match self.column_by_row(c, t, read)? {
                Some(Num::Col(at)) => Some(Num::There(at)),
                _ => None,
            },
            _ => None,
        };
        let sum = !matches!(agg, Agg::Avg | Agg::Min | Agg::Max);
        let very = sum && agg != Agg::Distinct;
        Ok(num.map(|num| RowNumber { num, sum, very }))
    }

    /// The place of the column `c` of `t` among those read.
    fn column_by_row(&mut self, c: ColId, t: TabId, read: &mut Read) -> Result<Option<Num>, Fail> {
        let number = matches!(
            self.col_type(c),
            Some(DataType::Int64 | DataType::Double | DataType::Decimal)
        );
        if !number || self.col_table(c)? != t {
            return Ok(None);
        }
        let at = read.cols.iter().position(|x| *x == c).unwrap_or_else(|| {
            read.cols.push(c);
            read.cols.len().saturating_sub(1)
        });
        Ok(Some(Num::Col(at)))
    }

    /// [`Engine::by_row_of`] of the expression `e`; `vars`: the variables it is within.
    fn value_by_row<'e>(
        &mut self,
        e: &'e Expr,
        vars: &mut Vec<(&'e str, &'e Expr)>,
        t: TabId,
        desc: bool,
        read: &mut Read,
    ) -> Result<Option<RowNumber>, Fail> {
        read.steps = read.steps.saturating_add(1);
        if read.steps > MOST_STEPS {
            return Ok(None);
        }
        if names_none(e, &|n| variable(vars, n).is_some(), 0)
            && let Some(of) = self.direct_agg(e, &Env::new(), 0)
        {
            return self.agg_by_row(of, t, desc, read);
        }
        match e {
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => {
                let def = self.measure_def(table.as_deref(), name);
                match def.as_ref().and_then(|d| d.expr.as_ref()) {
                    Some(b) => self.value_by_row(b, &mut Vec::new(), t, desc, read),
                    None => Ok(None),
                }
            }
            Expr::Var { bindings, body, .. } => {
                vars.extend(bindings.iter().map(|b| (b.name.as_str(), &b.value)));
                self.value_by_row(body, vars, t, desc, read)
            }
            Expr::Name { name, .. } => match variable(vars, name) {
                Some((of, mut before)) => self.value_by_row(of, &mut before, t, desc, read),
                None => Ok(None),
            },
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                match (up.as_str(), args.as_slice()) {
                    ("DIVIDE", [Some(a), Some(b)] | [Some(a), Some(b), _]) => {
                        self.ratio_by_row(a, b, vars, t, read)
                    }
                    ("AVERAGEX" | "MINX" | "MAXX", [Some(Expr::Name { name, .. }), Some(x)])
                        if variable(vars, name).is_none() && self.table_id(name) == Some(t) =>
                    {
                        let num = self.row_number_of(x, t, read)?;
                        Ok(num.map(|num| RowNumber {
                            num,
                            sum: false,
                            very: false,
                        }))
                    }
                    _ => {
                        let num = self.sum_by_row(e, vars, t, read)?;
                        Ok(num.map(|num| RowNumber {
                            num,
                            sum: true,
                            very: true,
                        }))
                    }
                }
            }
            Expr::Binary { op, lhs, rhs, .. } if op == "/" => self.ratio_by_row(lhs, rhs, vars, t, read),
            _ => {
                let num = self.sum_by_row(e, vars, t, read)?;
                Ok(num.map(|num| RowNumber {
                    num,
                    sum: true,
                    very: true,
                }))
            }
        }
    }

    fn ratio_by_row<'e>(
        &mut self,
        a: &'e Expr,
        b: &'e Expr,
        vars: &[(&'e str, &'e Expr)],
        t: TabId,
        read: &mut Read,
    ) -> Result<Option<RowNumber>, Fail> {
        let (Some(a), Some(b)) = (
            self.sum_by_row(a, vars, t, read)?,
            self.sum_by_row(b, vars, t, read)?,
        ) else {
            return Ok(None);
        };
        Ok(Some(RowNumber {
            num: Num::of(Op::Ratio, a, b),
            sum: false,
            very: false,
        }))
    }

    /// The number of each row of `t` whose sum over the rows of a group `e` is; `None`: it is none.
    fn sum_by_row<'e>(
        &mut self,
        e: &'e Expr,
        vars: &[(&'e str, &'e Expr)],
        t: TabId,
        read: &mut Read,
    ) -> Result<Option<Num>, Fail> {
        read.steps = read.steps.saturating_add(1);
        if read.steps > MOST_STEPS {
            return Ok(None);
        }
        if names_none(e, &|n| variable(vars, n).is_some(), 0)
            && let Some((agg, c)) = self.direct_agg(e, &Env::new(), 0)
        {
            return match agg {
                Agg::Sum => self.column_by_row(c, t, read),
                Agg::CountRows if self.col_table(c)? == t => Ok(Some(Num::Const(1.0))),
                _ => Ok(None),
            };
        }
        Ok(match e {
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => {
                let def = self.measure_def(table.as_deref(), name);
                match def.as_ref().and_then(|d| d.expr.as_ref()) {
                    Some(b) => self.sum_by_row(b, &[], t, read)?,
                    None => None,
                }
            }
            Expr::Name { name, .. } => match variable(vars, name) {
                Some((of, before)) => self.sum_by_row(of, &before, t, read)?,
                None => None,
            },
            Expr::Var { bindings, body, .. } => {
                let mut vars = vars.to_vec();
                vars.extend(bindings.iter().map(|b| (b.name.as_str(), &b.value)));
                self.sum_by_row(body, &vars, t, read)?
            }
            Expr::Unary { op, operand, .. } if op == "-" => {
                let of = self.sum_by_row(operand, vars, t, read)?;
                of.map(|of| Num::of(Op::Sub, Num::Const(0.0), of))
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                let op = match op.as_str() {
                    "+" => Op::Add,
                    "-" => Op::Sub,
                    "*" => {
                        // (a number of times a sum)
                        let (times, of) = match (constant(lhs), constant(rhs)) {
                            (Some(k), None) => (k, rhs),
                            (None, Some(k)) => (k, lhs),
                            _ => return Ok(None),
                        };
                        let of = self.sum_by_row(of, vars, t, read)?;
                        return Ok(of.map(|of| Num::of(Op::Mul, Num::Const(times), of)));
                    }
                    _ => return Ok(None),
                };
                let (a, b) = (
                    self.sum_by_row(lhs, vars, t, read)?,
                    self.sum_by_row(rhs, vars, t, read)?,
                );
                a.zip(b).map(|(a, b)| Num::of(op, a, b))
            }
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("SUMX") => match args.as_slice() {
                [Some(Expr::Name { name, .. }), Some(x)]
                    if variable(vars, name).is_none() && self.table_id(name) == Some(t) =>
                {
                    self.row_number_of(x, t, read)?
                }
                _ => None,
            },
            _ => None,
        })
    }

    /// The number `e` of a row of `t`: sums and products of its columns.
    fn row_number_of(&mut self, e: &Expr, t: TabId, read: &mut Read) -> Result<Option<Num>, Fail> {
        read.steps = read.steps.saturating_add(1);
        if read.steps > MOST_STEPS {
            return Ok(None);
        }
        Ok(match e {
            Expr::Number { .. } => constant(e).map(Num::Const),
            Expr::Column {
                table: Some(tn),
                name,
                variation: None,
                ..
            } if self.measure_def(Some(tn), name).is_none() => match self.col_id(tn, name) {
                Some(c) => self.column_by_row(c, t, read)?,
                None => None,
            },
            Expr::Unary { op, operand, .. } if op == "-" => {
                let of = self.row_number_of(operand, t, read)?;
                of.map(|of| Num::of(Op::Sub, Num::Const(0.0), of))
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                let op = match op.as_str() {
                    "+" => Op::Add,
                    "-" => Op::Sub,
                    "*" => Op::Mul,
                    _ => return Ok(None),
                };
                let (a, b) = (
                    self.row_number_of(lhs, t, read)?,
                    self.row_number_of(rhs, t, read)?,
                );
                a.zip(b).map(|(a, b)| Num::of(op, a, b))
            }
            _ => None,
        })
    }
}

/// Places at most, a power of two.
const MOST_BITS: u32 = 26;

/// Parts that the sums of the places are made ready in.
const PARTS: u32 = 6;

impl Places {
    /// The part of the place of a row mixed so, and where it is there.
    fn at(&self, mixed: u64) -> (usize, usize) {
        let place = mixed >> (64 - self.bits.clamp(PARTS, 63));
        let within = self.bits.saturating_sub(PARTS);
        let (part, at) = (place >> within, place & ((1 << within) - 1));
        (
            usize::try_from(part).unwrap_or(usize::MAX),
            usize::try_from(at).unwrap_or(usize::MAX),
        )
    }

    /// Gives each row what the rows of its place add up to. A row without a number is none of them.
    fn add_up(&self, numbers: &mut [f64]) -> Option<()> {
        let size = 1usize << self.bits.saturating_sub(PARTS);
        // (each part written first by the thread that takes it: a page of memory is made at its first use)
        let part = |_: usize| (0..size).map(|_| AtomicU64::new(0)).collect::<Vec<AtomicU64>>();
        let held: Vec<Vec<AtomicU64>> = pool::map(1 << PARTS, part)?;
        let place = |m: &u64| {
            let (part, at) = self.at(*m);
            held.get(part)?.get(at)
        };
        let add = |b: usize| {
            let from = b.saturating_mul(BLOCK);
            let rows = self.mixed.iter().zip(numbers.iter()).skip(from).take(BLOCK);
            for (m, x) in rows.filter(|(_, x)| x.is_finite()) {
                let Some(sum) = place(m) else { continue };
                let mut was = sum.load(Ordering::Relaxed);
                // (another thread may have added to it meanwhile)
                while let Err(now) = sum.compare_exchange_weak(
                    was,
                    (f64::from_bits(was) + x).to_bits(),
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                ) {
                    was = now;
                }
            }
        };
        pool::map(numbers.len().div_ceil(BLOCK), add)?;
        let take = |from: usize, part: &mut [f64]| {
            for (x, m) in part.iter_mut().zip(self.mixed.iter().skip(from)) {
                *x = place(m).map_or(f64::INFINITY, |s| f64::from_bits(s.load(Ordering::Relaxed)));
            }
        };
        pool::parts(numbers, 1, take)
    }
}

/// Rows that one task reads.
const BLOCK: usize = 1 << 14;

/// The value of the variable `name` among `vars`, and those it is within.
fn variable<'e>(vars: &[(&'e str, &'e Expr)], name: &str) -> Option<(&'e Expr, Vec<(&'e str, &'e Expr)>)> {
    let at = vars.iter().rposition(|(n, _)| n.same_name(name))?;
    Some((vars.get(at)?.1, vars.get(..at)?.to_vec()))
}

fn constant(e: &Expr) -> Option<f64> {
    match e {
        Expr::Number { text, .. } => text.parse::<f64>().ok().filter(|x| x.is_finite()),
        _ => None,
    }
}

/// The number of each of `n` rows, the other side of zero from the largest, the farthest one may be from what the evaluator makes
/// of it, and whether each has one; a row without a number comes last. `None`: one is missing that changes the value of its group, or of a sum is negative.
/// `exact`: the evaluator makes them so, to the last digit.
fn numbers_by_row(
    of: &RowNumber,
    cols: &[Column],
    n: usize,
    near: &ByRows,
    exact: bool,
) -> Option<(Vec<f64>, f64, bool)> {
    // (a row without a number in the one column aggregated changes nothing of its group, which has no row where none has one)
    let desc = near.desc;
    let skips = near.alone && matches!(of.num, Num::Col(_) | Num::There(_));
    let mut out = pool::filled(n, |from, part: &mut [f64]| {
        for (o, i) in part.iter_mut().zip(from..) {
            let (x, far) = of.num.at(cols, i);
            // (none is added up for less than it is)
            *o = if of.sum && desc && !exact { x + far } else { x };
        }
    });
    let blocks: Vec<&[f64]> = out.chunks(BLOCK).collect();
    let look = |b: usize| {
        let (mut fine, mut far, mut full) = (true, 0.0f64, true);
        for (x, i) in blocks
            .get(b)
            .copied()
            .unwrap_or(&[])
            .iter()
            .zip(b.saturating_mul(BLOCK)..)
        {
            fine &= if x.is_nan() {
                skips
            } else {
                x.is_finite() && (!of.sum || *x >= 0.0)
            };
            full &= !x.is_nan();
            far = far.max(of.num.at(cols, i).1);
        }
        (fine, far, full)
    };
    let looked = pool::map(blocks.len(), look)?;
    if !looked.iter().all(|(fine, ..)| *fine) {
        return None;
    }
    let far = looked.iter().fold(0.0f64, |a, (_, far, _)| a.max(*far));
    let placed = |_: usize, part: &mut [f64]| {
        for x in part {
            *x = match (x.is_nan(), desc) {
                (true, _) => f64::INFINITY,
                (false, true) => -*x,
                (false, false) => *x,
            };
        }
    };
    pool::parts(&mut out, 1, placed)?;
    let full = looked.iter().all(|(.., full)| *full);
    far.is_finite().then_some((out, far, full))
}

/// The number of a row, which 32 bits hold.
fn numbered(row: usize) -> u32 {
    u32::try_from(row).unwrap_or(u32::MAX)
}

/// Makes `numbers` whole numbers of `unit`; `false`: together they are more than a double counts one by one, and they are left.
fn in_units(numbers: &mut [f64], unit: f64) -> bool {
    /// The whole numbers a double holds, every one of them.
    const COUNTED: f64 = 9.0e15;
    let blocks: Vec<&[f64]> = numbers.chunks(BLOCK).collect();
    let all = |b: usize| {
        let some = blocks.get(b).copied().unwrap_or(&[]).iter();
        some.filter(|x| x.is_finite())
            .map(|x| x.abs() / unit + 1.0)
            .sum::<f64>()
    };
    let all = pool::map(blocks.len(), all);
    if !all.is_some_and(|all| all.iter().sum::<f64>() < COUNTED) {
        return false;
    }
    let turn = |_: usize, part: &mut [f64]| part.iter_mut().for_each(|x| *x = (*x / unit).round());
    pool::parts(numbers, 1, turn).is_some()
}

/// A number that some `rows` of `numbers` are no more than, guessed from some of them, spread over all.
fn place_of(numbers: &[f64], rows: usize) -> Option<f64> {
    let step = (numbers.len() / SAMPLED).max(1);
    let mut some: Vec<f64> = numbers.iter().copied().step_by(step).collect();
    let at = (rows / step).min(some.len().checked_sub(1)?);
    let last = *some.select_nth_unstable_by(at, f64::total_cmp).1;
    last.is_finite().then_some(last)
}

#[cfg(test)]
thread_local! {
    /// The times the groups of the rows of the first numbers were made alone on this thread.
    pub(in crate::preview::general) static NEAR: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
