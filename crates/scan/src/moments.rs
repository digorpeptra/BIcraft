//! The variance of numbers from their count, their sum and the sum of their squares, none of which has an error
//! (`docs/dev/column-store.md`, "Variances and deviations"; G1122): `n Σx² − (Σx)²` is a whole number of units, rounded
//! once, then
//! divided. It is the same whatever the order of the values, the number of threads and the way they are grouped, and the
//! groups of one scan add up to those of another.
//!
//! - [`Moments`] are those of values on one [`Grid`], whole multiples of its unit of at most 92 bits: a scan cuts each value
//!   in two halves ([`Cut`]) and adds their products in 128 bits ([`real_moments`]).
//! - [`variance_of`] is the variance of any doubles, in as many bits as they span where no such grid holds them. Both
//!   give the same number.
//!
//! Role: aggregate number (fast-path)

use crate::exact::{CellSums, Cut, Grid, RealSum, parts};
use crate::pool;
use crate::reals::{FEW_GROUPS, Held, RealValues, TURNS, blocks, counted_first};
use crate::{
    Col, Counts, Histogram, Key, KeyPart, Ranged, Selection, Sink, configured_threads, fold, join,
    per_worker, scan_groups_within, threads_for,
};
use bicraft_env::seams::Seam;

/// The power of two of the last bit of the smallest double.
const LEAST: i32 = -1074;
/// Words of 64 bits that hold the sum of 2^64 doubles, and of 2^64 of their squares, each once more times 2^64.
const WIDE: usize = 36;
const WIDEST: usize = 72;

/// Adds `x × 2^by` to the number in `words`, the least first; what is past them is lost.
fn add_at(words: &mut [u64], x: u128, by: usize) {
    let (from, by) = (by / 64, by % 64);
    let low = x << by;
    let high = if by == 0 { 0 } else { (x >> (128 - by)) as u64 };
    let mut carry = false;
    for (i, w) in words.iter_mut().skip(from).enumerate() {
        let more = match i {
            0 => low as u64,
            1 => (low >> 64) as u64,
            2 => high,
            _ if !carry => return,
            _ => 0,
        };
        let (sum, a) = w.overflowing_add(more);
        let (sum, b) = sum.overflowing_add(u64::from(carry));
        (*w, carry) = (sum, a || b);
    }
}

/// Takes the number in `less` from that in `words`, which is no smaller.
fn take(words: &mut [u64], less: &[u64]) {
    let mut borrow = false;
    for (i, w) in words.iter_mut().enumerate() {
        let (x, a) = w.overflowing_sub(less.get(i).copied().unwrap_or(0));
        let (x, b) = x.overflowing_sub(u64::from(borrow));
        (*w, borrow) = (x, a || b);
    }
}

/// Adds `a × b` to the number in `words`.
fn add_product(words: &mut [u64], a: &[u64], b: &[u64]) {
    for (i, x) in a.iter().enumerate().filter(|(_, x)| **x != 0) {
        for (j, y) in b.iter().enumerate().filter(|(_, y)| **y != 0) {
            add_at(words, u128::from(*x) * u128::from(*y), 64 * (i + j));
        }
    }
}

/// The double nearest to the number in `words`, as one of at most 2^128 and the power of two it is times.
fn nearest(words: &[u64]) -> (f64, i32) {
    let Some(top) = words.iter().rposition(|w| *w != 0) else {
        return (0.0, 0);
    };
    let at = |i: usize| words.get(i).copied().unwrap_or(0);
    let from = top.saturating_sub(1);
    let mut held = u128::from(at(from));
    if top > from {
        held |= u128::from(at(top)) << 64;
    }
    let mut power = 64 * from as i32;
    // (the bits below, those that fit; the last one tells whether there are others)
    let room = held.leading_zeros().min(64);
    if from > 0 {
        let below = u128::from(at(from - 1));
        held = (held << room) | (below >> (64 - room));
        power -= room as i32;
        let lost = below & ((1u128 << (64 - room)) - 1);
        if lost != 0 || words.iter().take(from - 1).any(|w| *w != 0) {
            held |= 1;
        }
    }
    (held as f64, power)
}

/// `x × 2^by`.
fn times_power(mut x: f64, mut by: i32) -> f64 {
    const STEP: i32 = 1000;
    let (up, down) = (2f64.powi(STEP), 2f64.powi(-STEP));
    while by > STEP {
        (x, by) = (x * up, by - STEP);
    }
    while by < -STEP {
        (x, by) = (x * down, by + STEP);
    }
    x * 2f64.powi(by)
}

/// The variance of `count` numbers from the size of their sum and the sum of their squares, in units of 2^`unit` and of its
/// square; `N`: words that hold the products.
fn variance<const N: usize>(count: u64, sum: &[u64], squares: &[u64], unit: i32, sample: bool) -> f64 {
    let mut all = [0u64; N];
    add_product(&mut all, squares, &[count]);
    let mut square = [0u64; N];
    add_product(&mut square, sum, sum);
    take(&mut all, &square);
    let (size, power) = nearest(&all);
    let by = u128::from(count) * u128::from(count.saturating_sub(u64::from(sample)));
    // (a sample of one: zero by zero, which is no number)
    times_power(size / by as f64, power.saturating_add(unit.saturating_mul(2)))
}

/// How many numbers there are, their sum and the sum of their squares, in units of the [`Grid`] they are on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Moments {
    count: u64,
    sum: i128,
    squares: [u64; 4],
}

impl Moments {
    pub fn count(&self) -> u64 {
        self.count
    }

    /// Adds `times` times the value of `whole` units, under 2^92.
    pub fn add_times(&mut self, whole: i128, times: u64) {
        self.count = self.count.wrapping_add(times);
        self.sum = self.sum.wrapping_add(whole.wrapping_mul(i128::from(times)));
        let size = whole.unsigned_abs();
        let Ok(small) = u64::try_from(size) else {
            let halves = [size as u64, (size >> 64) as u64];
            let mut square = [0u64; 4];
            add_product(&mut square, &halves, &halves);
            add_product(&mut self.squares, &square, &[times]);
            return;
        };
        // (nearly every column: two products of 64 bits, and their carries)
        let square = u128::from(small) * u128::from(small);
        let (low, high) = (
            u128::from(square as u64) * u128::from(times),
            u128::from((square >> 64) as u64) * u128::from(times),
        );
        let [a, b, c, d] = self.squares;
        let (sum, one) = (u128::from(a) | u128::from(b) << 64).overflowing_add(low);
        let (sum, two) = sum.overflowing_add(high << 64);
        let above = (u128::from(c) | u128::from(d) << 64)
            .wrapping_add(high >> 64)
            .wrapping_add(u128::from(one) + u128::from(two));
        self.squares = [sum as u64, (sum >> 64) as u64, above as u64, (above >> 64) as u64];
    }

    /// Adds the numbers of `other`, on the same grid.
    pub fn merge(&mut self, other: &Moments) {
        self.count = self.count.wrapping_add(other.count);
        self.sum = self.sum.wrapping_add(other.sum);
        let [a, b, c, d] = other.squares;
        add_at(&mut self.squares, u128::from(a) | u128::from(b) << 64, 0);
        add_at(&mut self.squares, u128::from(c) | u128::from(d) << 64, 128);
    }

    /// The variance of the numbers, on `grid`, or that of a `sample` of others; no number where these are none, or one.
    pub fn variance(&self, grid: Grid, sample: bool) -> f64 {
        self.variance_in(grid.unit(), sample)
    }

    /// [`Moments::variance`] of units of 2^`unit`.
    pub fn variance_in(&self, unit: i32, sample: bool) -> f64 {
        let size = self.sum.unsigned_abs();
        let sum = [size as u64, (size >> 64) as u64];
        variance::<6>(self.count, &sum, &self.squares, unit, sample)
    }
}

/// Rows whose products of halves, each under 2^92, add up in a word of 128 bits.
const WORD_ROWS: u64 = 1 << 34;

/// The variance of `items`, each number so many times, or that of a `sample` of others; `None`: there are none. It is no
/// number where one of them is infinite or none.
pub fn variance_of(items: impl Iterator<Item = (f64, u64)> + Clone, sample: bool) -> Option<f64> {
    // (a value of no row adds nothing: read as 0 for the grid, and added no times. Half of the places of a histogram are
    // often empty, without an order: to leave each out costs more than to take it)
    let mut count = 0u64;
    let counted = items.clone().map(|(x, n)| {
        count = count.saturating_add(n);
        f64::from_bits(x.to_bits() * u64::from(n > 0))
    });
    let grid = Grid::of_all(counted);
    if count == 0 {
        return None;
    }
    let Some(grid) = grid else {
        return Some(f64::NAN);
    };
    let held = items.clone().filter(|(_, n)| *n > 0);
    let Some(cut) = grid.cut() else {
        return Some(of_any(held, sample));
    };
    let all = if count <= WORD_ROWS {
        let mut words = Words::<i128>::default();
        match cut.by {
            0 => items.for_each(|(x, n)| words.add_times::<false>(cut, x, n)),
            _ => items.for_each(|(x, n)| words.add_times::<true>(cut, x, n)),
        }
        Moments {
            count,
            ..words.told(cut)
        }
    } else {
        let mut all = Moments::default();
        held.for_each(|(x, n)| all.add_times(grid.whole(x), n));
        all
    };
    Some(all.variance(grid, sample))
}

/// [`variance_of`] of finite numbers however far apart.
fn of_any(items: impl Iterator<Item = (f64, u64)>, sample: bool) -> f64 {
    let mut all = Spans::new();
    items.for_each(|(x, n)| all.add(x, n));
    all.variance(sample)
}

/// Digits of 32 bits that hold the sum of 2^64 doubles, and of 2^64 of their squares.
const DIGITS: usize = 2 * WIDE;
const SQUARED: usize = 2 * WIDEST;
/// Numbers added before the carries of the digits are taken on: each adds two parts of 32 bits to one, at most.
const CARRY_EVERY: u32 = 1 << 28;

/// How many numbers, their sum and that of their squares in as many bits as doubles span: digits of 32 bits with room for
/// their carries, as [`crate::RealSum`] has them.
struct Spans {
    count: u64,
    sum: [i64; DIGITS],
    squares: [i64; SQUARED],
    room: u32,
}

/// Adds `x × 2^by` to the number in `digits`, or takes it away.
#[inline(always)]
fn put(digits: &mut [i64], x: u128, by: usize, less: bool) {
    let (from, by) = (by / 32, by % 32);
    let low = x << by;
    let high = if by == 0 { 0 } else { (x >> (128 - by)) as i64 };
    let sign = if less { -1 } else { 1 };
    let part = |k: u32| (low >> (32 * k)) as u32 as i64;
    if let Some([a, b, c, d, e]) = digits.get_mut(from..from + 5) {
        *a += sign * part(0);
        *b += sign * part(1);
        *c += sign * part(2);
        *d += sign * part(3);
        *e += sign * high;
    }
}

/// Takes the carries of `digits` on: every one but the last is then from 0 to 2^32 - 1.
fn carried(digits: &mut [i64]) {
    let mut carry = 0i64;
    let last = digits.len().saturating_sub(1);
    for (i, d) in digits.iter_mut().enumerate() {
        let v = d.wrapping_add(carry);
        (*d, carry) = if i == last {
            (v, 0)
        } else {
            (v & 0xFFFF_FFFF, v >> 32)
        };
    }
}

/// The size of the number in `digits`, by words of 64 bits.
fn size_of_digits<const N: usize>(digits: &mut [i64]) -> [u64; N] {
    carried(digits);
    if digits.last().is_some_and(|x| *x < 0) {
        digits.iter_mut().for_each(|x| *x = x.wrapping_neg());
        carried(digits);
    }
    let mut words = [0u64; N];
    for (w, d) in words.iter_mut().zip(digits.chunks(2)) {
        let at = |i: usize| d.get(i).map_or(0, |x| *x as u64);
        *w = at(0) | at(1) << 32;
    }
    words
}

impl Spans {
    fn new() -> Spans {
        Spans {
            count: 0,
            sum: [0; DIGITS],
            squares: [0; SQUARED],
            room: CARRY_EVERY,
        }
    }

    /// Adds the finite number `x`, `times` times.
    #[inline(always)]
    fn add(&mut self, x: f64, times: u64) {
        if self.room == 0 {
            self.carry();
        }
        self.room = self.room.wrapping_sub(1);
        self.count = self.count.wrapping_add(times);
        let (whole, power) = parts(x);
        let (size, by) = (u128::from(whole.unsigned_abs()), power.abs_diff(LEAST) as usize);
        put(&mut self.sum, size * u128::from(times), by, whole < 0);
        let square = size * size;
        let (low, high) = (square & u128::from(u64::MAX), square >> 64);
        put(&mut self.squares, low * u128::from(times), 2 * by, false);
        put(&mut self.squares, high * u128::from(times), 2 * by + 64, false);
    }

    fn carry(&mut self) {
        carried(&mut self.sum);
        carried(&mut self.squares);
        self.room = CARRY_EVERY;
    }

    fn merge(&mut self, mut other: Spans) {
        self.carry();
        other.carry();
        self.count = self.count.wrapping_add(other.count);
        let add = |a: &mut [i64], b: &[i64]| a.iter_mut().zip(b).for_each(|(a, b)| *a = a.wrapping_add(*b));
        add(&mut self.sum, &other.sum);
        add(&mut self.squares, &other.squares);
        self.carry();
    }

    fn variance(mut self, sample: bool) -> f64 {
        let sum: [u64; WIDE] = size_of_digits(&mut self.sum);
        let squares: [u64; WIDEST] = size_of_digits(&mut self.squares);
        variance::<WIDEST>(self.count, &sum, &squares, LEAST, sample)
    }
}

/// Magnitudes between which the square of a number is two doubles ([`square`]); 0 is one of them.
const SQUARED_FROM: f64 = 1.0e-130;
const SQUARED_TO: f64 = 1.0e150;

/// The square of `x` and what its rounding left: their sum is exact (Dekker, "A floating-point technique for extending the
/// available precision", 1971).
#[inline(always)]
fn square(x: f64) -> (f64, f64) {
    // (2^27 + 1: two halves of at most 26 bits)
    const HALVES: f64 = 134_217_729.0;
    let p = x * x;
    let c = HALVES * x;
    let high = c - (c - x);
    let low = x - high;
    (p, ((high * high - p) + 2.0 * (high * low)) + low * low)
}

/// The count, the sum and the sum of the squares of the numbers of many cells, without an error, of rows given a block at a
/// time: what an expression gives, whose numbers nobody knows before.
#[derive(Debug, Clone)]
pub struct CellSquares {
    sums: CellSums,
    /// The sums of the squares, and of what their roundings left.
    squares: [CellSums; 2],
    made: [Vec<f64>; 2],
}

impl CellSquares {
    /// Bytes a cell takes at most, but for values too far apart for 128 bits.
    pub const CELL_MOST: usize = 3 * CellSums::CELL_MOST;

    /// `cells` without a value.
    pub fn new(cells: usize) -> CellSquares {
        CellSquares {
            sums: CellSums::new(cells),
            squares: [CellSums::new(cells), CellSums::new(cells)],
            made: [Vec::new(), Vec::new()],
        }
    }

    /// Adds each of `values` to its cell of `cells`; one of a cell past the last is not counted. `false`: a value is no
    /// number, or its square is out of range, and nothing was added.
    pub fn add(&mut self, cells: &[u32], values: &[f64]) -> bool {
        let [squares, rests] = &mut self.made;
        squares.resize(values.len(), 0.0);
        rests.resize(values.len(), 0.0);
        let held = crate::wide::wide(
            #[inline(always)]
            || {
                let mut held = true;
                for ((x, p), e) in values.iter().zip(squares.iter_mut()).zip(rests.iter_mut()) {
                    (*p, *e) = square(*x);
                    let size = x.abs();
                    held &= (size == 0.0) | ((size > SQUARED_FROM) & (size < SQUARED_TO));
                }
                held
            },
        );
        if held {
            self.sums.add(cells, values);
            for (sums, made) in self.squares.iter_mut().zip(&self.made) {
                sums.add(cells, made);
            }
        }
        held
    }

    /// Adds the rows `other`, of as many cells, was given.
    pub fn merge(&mut self, other: &mut CellSquares) {
        self.sums.merge(&mut other.sums);
        for (a, b) in self.squares.iter_mut().zip(&mut other.squares) {
            a.merge(b);
        }
    }

    /// The variance of the numbers of the cell `cell`, or that of a `sample` of others; `None`: there are none.
    pub fn variance(&self, cell: usize, sample: bool) -> Option<f64> {
        let (sum, count) = self.sums.sum(cell);
        if count == 0 {
            return None;
        }
        let mut all = Spans::new();
        all.count = count;
        let mut finite = sum.each_part(|size, power, less| {
            put(
                &mut all.sum,
                size,
                power.saturating_sub(LEAST).max(0) as usize,
                less,
            );
        });
        for of in &self.squares {
            let squares: RealSum = of.sum(cell).0;
            finite &= squares.each_part(|size, power, less| {
                let by = power.saturating_sub(LEAST).saturating_sub(LEAST).max(0) as usize;
                put(&mut all.squares, size, by, less);
            });
        }
        // (the values were looked at as they came)
        finite.then(|| all.variance(sample))
    }
}

/// Cells whose numbers each task of [`variances`] adds.
const FEW_CELLS: usize = 64;
/// Numbers a task of [`variances`] adds.
const TASK: Seam = Seam::new("scan::moments::TASK", 1 << 17).of(64);

/// The variance of the finite numbers that `of` gives `rows` rows in each of `cells` cells, where `cell` says that of a row:
/// of numbers however far apart. `None`: too many cells for each task to have them all, or a worker failed.
pub fn variances(
    rows: usize,
    of: impl Fn(usize) -> Option<f64> + Sync,
    (cell, cells): (impl Fn(usize) -> usize + Sync, usize),
    sample: bool,
) -> Option<Vec<Option<f64>>> {
    if cells > FEW_CELLS {
        return None;
    }
    let new = || (0..cells).map(|_| Spans::new()).collect::<Vec<Spans>>();
    let shares = pool::map(rows.div_ceil(TASK.get()), |i| {
        let from = i.saturating_mul(TASK.get());
        let to = from.saturating_add(TASK.get()).min(rows);
        pool::read(to.saturating_sub(from));
        let mut own = new();
        for row in from..to {
            if let (Some(x), Some(own)) = (of(row), own.get_mut(cell(row))) {
                own.add(x, 1);
            }
        }
        own
    })?;
    let mut all = new();
    for share in shares {
        all.iter_mut().zip(share).for_each(|(a, b)| a.merge(b));
    }
    let told = |s: Spans| (s.count > 0).then(|| s.variance(sample));
    Some(all.into_iter().map(told).collect())
}

/// A sum of halves of values.
trait Half: Copy + Default + Send + Sync {
    fn plus(self, x: i64) -> Self;
    fn with(self, x: Self) -> Self;
    fn all(self) -> i128;
}

impl Half for i64 {
    #[inline(always)]
    fn plus(self, x: i64) -> i64 {
        self.wrapping_add(x)
    }

    fn with(self, x: i64) -> i64 {
        self.wrapping_add(x)
    }

    fn all(self) -> i128 {
        i128::from(self)
    }
}

impl Half for i128 {
    #[inline(always)]
    fn plus(self, x: i64) -> i128 {
        self.wrapping_add(i128::from(x))
    }

    fn with(self, x: i128) -> i128 {
        self.wrapping_add(x)
    }

    fn all(self) -> i128 {
        self
    }
}

/// What a scan adds up for a group: the two halves of its values (`T`: 64 bits where they hold those of every row) and
/// the products of these, each under 2^92.
#[derive(Clone, Copy, Default)]
struct Words<T> {
    high: T,
    low: T,
    count: i64,
    highs: i128,
    both: i128,
    lows: i128,
}

impl<T: Half> Words<T> {
    /// Adds `x`; `HALVES`: it may have a low one.
    #[inline(always)]
    fn add<const HALVES: bool>(&mut self, cut: Cut, x: f64) {
        let [high, low, n] = cut.cut(x);
        self.high = self.high.plus(high);
        self.count = self.count.wrapping_add(n);
        self.highs = self.highs.wrapping_add(i128::from(high) * i128::from(high));
        if HALVES {
            self.low = self.low.plus(low);
            self.both = self.both.wrapping_add(i128::from(high) * i128::from(low));
            self.lows = self.lows.wrapping_add(i128::from(low) * i128::from(low));
        }
    }

    fn merge(&mut self, other: &Words<T>) {
        self.high = self.high.with(other.high);
        self.low = self.low.with(other.low);
        self.count = self.count.wrapping_add(other.count);
        self.highs = self.highs.wrapping_add(other.highs);
        self.both = self.both.wrapping_add(other.both);
        self.lows = self.lows.wrapping_add(other.lows);
    }

    fn told(&self, cut: Cut) -> Moments {
        let by = cut.by as usize;
        let mut squares = [0u64; 4];
        add_at(&mut squares, self.highs.unsigned_abs(), 2 * by);
        add_at(&mut squares, self.lows.unsigned_abs(), 0);
        let both = self.both.unsigned_abs();
        if self.both < 0 {
            let mut less = [0u64; 4];
            add_at(&mut less, both, by + 1);
            take(&mut squares, &less);
        } else {
            add_at(&mut squares, both, by + 1);
        }
        Moments {
            count: self.count as u64,
            sum: (self.high.all() << cut.by).wrapping_add(self.low.all()),
            squares,
        }
    }
}

impl Words<i128> {
    /// Adds `times` times `x`, but for their count; `HALVES`: it may have a low one.
    #[inline(always)]
    fn add_times<const HALVES: bool>(&mut self, cut: Cut, x: f64, times: u64) {
        let [high, low, _] = cut.cut(x);
        // (a product of 64 bits by 64, which is one step of the processor, and the times: under 2^34)
        let wide = |a: i64, b: i64| i128::from(a) * i128::from(b);
        let times = times as i64;
        self.high = self.high.wrapping_add(wide(high, times));
        self.highs = self.highs.wrapping_add(wide(high, high) * i128::from(times));
        if HALVES {
            self.low = self.low.wrapping_add(wide(low, times));
            self.both = self.both.wrapping_add(wide(high, low) * i128::from(times));
            self.lows = self.lows.wrapping_add(wide(low, low) * i128::from(times));
        }
    }
}

/// The words of every group of a scan that shares the groups out; `ROW`: `of` gives the value of a row, not of a code.
struct Shared<F, T, const ROW: bool> {
    of: F,
    cut: Cut,
    words: Vec<Words<T>>,
}

impl<F: Fn(usize) -> Option<f64> + Send, T: Half, const ROW: bool> Sink for Shared<F, T, ROW> {
    const NEEDS_ROW: bool = ROW;

    #[inline]
    fn add(&mut self, group: usize, value: u32, row: usize) {
        let at = if ROW { row } else { value as usize };
        if let (Some(x), Some(words)) = ((self.of)(at), self.words.get_mut(group)) {
            words.add::<true>(self.cut, x);
        }
    }

    fn merge(&mut self, others: &[Self]) -> Option<()> {
        fold(&mut self.words, others, |o| &o.words, |a, b| a.merge(&b))
    }
}

impl<F: Fn(usize) -> Option<f64> + Send, T: Half, const ROW: bool> Ranged for Shared<F, T, ROW> {
    fn append(&mut self, others: Vec<Self>) {
        join(&mut self.words, &others, |o| &o.words);
    }
}

/// Bytes [`real_moments`] holds for a group, at most: in a worker, and in what it gives.
pub const MOMENTS_BYTES: usize = size_of::<Words<i128>>();

/// Bytes [`real_moments`] holds, but for the rows it routes.
pub fn moments_bytes(sel: &Selection<'_>, key: &Key<'_>) -> usize {
    let one = key.groups().saturating_mul(MOMENTS_BYTES);
    let turns = if key.groups() <= FEW_GROUPS.get() {
        TURNS
    } else {
        1
    };
    match per_worker(sel.rows, one, usize::MAX) {
        true => one
            .saturating_mul(turns)
            .saturating_mul(threads_for(sel.rows, one)),
        false => one.saturating_mul(2),
    }
}

/// The moments by group of `values` (those of `codes`) over the selected rows; `routed`: the most bytes of rows held to be
/// sorted by group. `None`: a worker failed, or the values are not added in words ([`RealValues::adds_in_words`]).
pub fn real_moments(
    sel: &Selection<'_>,
    key: &Key<'_>,
    codes: Col<'_>,
    values: &RealValues,
    routed: usize,
) -> Option<Vec<Moments>> {
    let cut = values.grid_of().cut()?;
    match sel.rows <= cut.rows {
        true => moments_in::<i64>(sel, key, (codes, values), cut, routed),
        false => moments_in::<i128>(sel, key, (codes, values), cut, routed),
    }
}

fn moments_in<T: Half>(
    sel: &Selection<'_>,
    key: &Key<'_>,
    (codes, values): (Col<'_>, &RealValues),
    cut: Cut,
    routed: usize,
) -> Option<Vec<Moments>> {
    let groups = key.groups();
    let bytes = groups.saturating_mul(size_of::<Words<T>>());
    if !per_worker(sel.rows, bytes, usize::MAX) {
        let words = |n: usize| vec![Words::<T>::default(); n];
        let bytes = size_of::<Words<T>>();
        let words = match &values.held {
            Held::Codes(of) => {
                let make = |n| Shared::<_, T, false> {
                    of: |code: usize| of.get(code).copied(),
                    cut,
                    words: words(n),
                };
                scan_groups_within(sel, key, Some(codes), bytes, routed, make)?.words
            }
            Held::Rows(of, _) => {
                let make = |n| Shared::<_, T, true> {
                    of: |row: usize| of.get(row).copied(),
                    cut,
                    words: words(n),
                };
                scan_groups_within(sel, key, None, bytes, routed, make)?.words
            }
            Held::Parts(of, parts, _) => {
                let make = |n| Shared::<_, T, true> {
                    of: |row: usize| of.get(row).map(|x| parts.number(*x)),
                    cut,
                    words: words(n),
                };
                scan_groups_within(sel, key, None, bytes, routed, make)?.words
            }
        };
        return Some(words.iter().map(|w| w.told(cut)).collect());
    }
    if let Held::Codes(of) = &values.held
        && counted_first(sel, key, of.len())
    {
        return by_counts(sel, key, codes, of, values.grid_of());
    }
    let turns = if groups <= FEW_GROUPS.get() { TURNS } else { 1 };
    let states = blocks(
        sel,
        key,
        (codes, values),
        bytes.saturating_mul(turns),
        || vec![Words::<T>::default(); groups.saturating_mul(turns)],
        |words, values, of| match (groups, cut.by) {
            (1, 0) => add_to_one::<T, false>(words, cut, values),
            (1, _) => add_to_one::<T, true>(words, cut, values),
            (_, 0) if turns > 1 => add_block::<T, TURNS, false>(words, cut, values, of),
            (_, 0) => add_block::<T, 1, false>(words, cut, values, of),
            _ if turns > 1 => add_block::<T, TURNS, true>(words, cut, values, of),
            _ => add_block::<T, 1, true>(words, cut, values, of),
        },
    )?;
    let mut states = states.into_iter();
    let mut all = states.next()?;
    for s in states {
        all.iter_mut().zip(&s).for_each(|(a, b)| a.merge(b));
    }
    let told = all.chunks(turns).map(|words| {
        let mut all = Words::default();
        words.iter().for_each(|w| all.merge(w));
        all.told(cut)
    });
    Some(told.collect())
}

/// Adds the values of a block to the words of their groups, each of which has `N` places.
fn add_block<T: Half, const N: usize, const HALVES: bool>(
    words: &mut [Words<T>],
    cut: Cut,
    values: &[f64],
    of: &[u32],
) {
    for (i, (x, g)) in values.iter().zip(of).enumerate() {
        let at = (*g as usize).wrapping_mul(N).wrapping_add(i % N);
        if let Some(words) = words.get_mut(at) {
            words.add::<HALVES>(cut, *x);
        }
    }
}

/// Adds the values of a block to one group.
fn add_to_one<T: Half, const HALVES: bool>(words: &mut [Words<T>], cut: Cut, values: &[f64]) {
    let mut own = Words::<T>::default();
    for x in values {
        own.add::<HALVES>(cut, *x);
    }
    if let Some(words) = words.first_mut() {
        words.merge(&own);
    }
}

/// The moments by group from the rows of each value.
fn by_counts(
    sel: &Selection<'_>,
    key: &Key<'_>,
    codes: Col<'_>,
    of: &[f64],
    grid: Grid,
) -> Option<Vec<Moments>> {
    // (on several threads they are counted as so many groups of both, which costs a row less than a table for each group)
    let card = of.len().max(1);
    let part = KeyPart {
        codes,
        lut: None,
        card,
    };
    let counts = match key.and(part).filter(|_| configured_threads() > 1) {
        Some(places) => scan_groups_within(sel, &places, None, 8, usize::MAX, Counts::new)?.0,
        None => {
            let make = |len| Histogram::new(len, card, usize::MAX).unwrap_or_else(|| Histogram::empty(card));
            scan_groups_within(sel, key, Some(codes), card.saturating_mul(8), usize::MAX, make)?.counts
        }
    };
    let wholes: Vec<Option<i128>> = of
        .iter()
        .map(|x| RealValues::present(*x).map(|x| grid.whole(x)))
        .collect();
    let moments = |g: usize| {
        let mut all = Moments::default();
        pool::read(of.len());
        let own = counts.iter().skip(g.saturating_mul(card)).take(card);
        for (n, whole) in own.zip(&wholes) {
            if let (true, Some(whole)) = (*n > 0, whole) {
                all.add_times(*whole, *n);
            }
        }
        all
    };
    pool::map(key.groups(), moments)
}

#[cfg(test)]
#[path = "moments_tests.rs"]
mod tests;
