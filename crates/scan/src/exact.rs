//! Sums of doubles without an error: the values are added as the whole multiples of a power of two they
//! are, and the sum is rounded once, to the nearest double. It is then the same whatever the order of the
//! values, the number of threads and the way they are grouped (`docs/dev/column-store.md`, "Sums of doubles"; G493, G772).
//!
//! - [`RealSum`] adds any doubles one at a time: in 128 bits beside the first one, which nearly every
//!   column stays within, else in as many bits as doubles span (the accumulator of Kulisch, in 32-bit digits
//!   with room for their carries as Neal describes it, "Fast exact summation using small and large
//!   superaccumulators", 2015).
//! - [`Grid`] is the power of two every value of a column is a multiple of, and how large they are: when
//!   the sum of all its rows holds in 128 bits, a scan adds whole numbers.
//! - [`CellSums`] adds the values of many cells, a block of rows at a time.
//! - [`RealSum::add_all`] adds many at once in lanes: each value is cut in two or three parts by adding and
//!   taking away a large number, which rounds it without an error (Dekker's splitting, as Rump, Ogita and Oishi
//!   use it in "Accurate floating-point summation", 2008), and the parts are too short for their sums to be
//!   rounded.
//!
//! Role: aggregate number (fast-path)

use crate::wide::wide;
use bicraft_env::seams::Seam;

/// The power of two of the last bit of the smallest double.
const LEAST: i32 = -1074;
/// Bits of a digit of [`Digits`].
const DIGIT: u32 = 32;
/// Digits that hold any sum of doubles: 2^1024 down to 2^-1074, and 2^64 rows of them.
const DIGITS: usize = 70;
/// Numbers added before the carries of the digits are taken on.
const CARRY_EVERY: u32 = 1 << 29;
/// Values of a block added in lanes.
const LANED: usize = 1 << 11;
/// Lanes.
const LANES: usize = 16;
/// Bits of a part of a value in the lanes: the sum of a lane, of 129 of them at most, each a multiple of 2^n
/// of at most 2^(n + 45), is one of at most 53 bits.
const PART: i32 = 45;

/// A finite double as `whole × 2^power`.
#[inline(always)]
pub(crate) fn parts(x: f64) -> (i64, i32) {
    let bits = x.to_bits();
    let exponent = ((bits >> 52) & 0x7FF) as i32;
    let fraction = (bits & ((1 << 52) - 1)) as i64;
    // (a number under 2^-1022 has no hidden bit, and the exponent of those above)
    let whole = if exponent == 0 {
        fraction
    } else {
        fraction | (1 << 52)
    };
    let sign = (bits as i64) >> 63;
    ((whole ^ sign).wrapping_sub(sign), exponent.max(1) - 1 + LEAST)
}

/// 2^`n`, for the powers doubles have (0 or infinity past them).
fn power(n: i32) -> f64 {
    match n {
        ..LEAST => 0.0,
        LEAST..-1022 => f64::from_bits(1 << (n - LEAST)),
        -1022..=1023 => f64::from_bits(((n + 1023) as u64) << 52),
        _ => f64::INFINITY,
    }
}

/// The double nearest to `whole × 2^unit` (`unit` no less than [`LEAST`]).
fn rounded(whole: i128, unit: i32) -> f64 {
    // (the conversion rounds once; the product then does not: a number of over 53 bits times 2^-1074 is
    // no smaller than the least one with all its bits)
    let x = whole as f64;
    if unit <= 1023 {
        x * power(unit)
    } else {
        x * power(1023) * power(unit - 1023)
    }
}

/// A sum of doubles in as many bits as they span.
#[derive(Debug, Clone)]
struct Digits {
    /// The sum of `digit × 2^(32 i - 1074)`, each digit with room above its 32 bits.
    digits: [i64; DIGITS],
    /// Numbers that may still be added before the carries are taken on.
    room: u32,
}

impl Digits {
    fn new() -> Digits {
        Digits {
            digits: [0; DIGITS],
            room: CARRY_EVERY,
        }
    }

    /// Takes the carries on: every digit but the last is then from 0 to 2^32 - 1.
    fn carry(&mut self) {
        let mut carry = 0i64;
        let last = DIGITS - 1;
        for (i, d) in self.digits.iter_mut().enumerate() {
            let v = d.wrapping_add(carry);
            if i == last {
                *d = v;
            } else {
                *d = v & 0xFFFF_FFFF;
                carry = v >> DIGIT;
            }
        }
        self.room = CARRY_EVERY;
    }

    /// Adds `whole × 2^power`.
    fn add(&mut self, whole: i128, power: i32) {
        if self.room == 0 {
            self.carry();
        }
        self.room = self.room.saturating_sub(1);
        let at = power.saturating_sub(LEAST).max(0) as u32;
        let (mut i, shift) = ((at / DIGIT) as usize, at % DIGIT);
        let negative = whole < 0;
        // (what the shift would push out of the 128 bits comes last)
        let size = whole.unsigned_abs();
        let mut low = size << shift;
        let mut high = if shift == 0 { 0 } else { size >> (128 - shift) };
        while low != 0 || high != 0 {
            let digit = (low & 0xFFFF_FFFF) as i64;
            if let Some(d) = self.digits.get_mut(i) {
                *d = d.wrapping_add(if negative { -digit } else { digit });
            }
            low = (low >> DIGIT) | (high << (128 - DIGIT));
            high >>= DIGIT;
            i += 1;
        }
    }

    /// Adds the double `whole × 2^power`.
    #[inline]
    fn add_double(&mut self, whole: i64, power: i32) {
        if self.room == 0 {
            self.carry();
        }
        self.room = self.room.saturating_sub(1);
        let at = power.saturating_sub(LEAST).max(0) as u32;
        // (54 bits by at most 31)
        let v = i128::from(whole) << (at % DIGIT);
        let from = (at / DIGIT) as usize;
        if let Some([a, b, c]) = self.digits.get_mut(from..from + 3) {
            *a = a.wrapping_add(v as i64 & 0xFFFF_FFFF);
            *b = b.wrapping_add((v >> DIGIT) as i64 & 0xFFFF_FFFF);
            *c = c.wrapping_add((v >> (2 * DIGIT)) as i64);
        }
    }

    fn merge(&mut self, other: &Digits) {
        self.carry();
        let mut other = other.clone();
        other.carry();
        for (a, b) in self.digits.iter_mut().zip(other.digits) {
            *a = a.wrapping_add(b);
        }
        self.carry();
    }

    fn opposite(&self) -> Digits {
        let mut d = self.clone();
        d.carry();
        d.digits.iter_mut().for_each(|x| *x = x.wrapping_neg());
        d.carry();
        d
    }

    /// The nearest double, the even one of two as near.
    fn rounded(&self) -> f64 {
        let mut d = self.clone();
        d.carry();
        let negative = d.digits.last().is_some_and(|x| *x < 0);
        if negative {
            d.digits.iter_mut().for_each(|x| *x = x.wrapping_neg());
            d.carry();
        }
        let Some(top) = d.digits.iter().rposition(|x| *x != 0) else {
            return 0.0;
        };
        // the four digits from the top, and whether anything is below them: over 96 bits
        let from = top.saturating_sub(3);
        let held = d.digits.get(from..=top).unwrap_or(&[]);
        // (the last digit alone may be wider than the others: such a sum is past every double)
        if held.last().is_some_and(|x| *x > 0xFFFF_FFFF) {
            return if negative {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            };
        }
        let mut size = held.iter().rev().fold(0u128, |a, x| (a << DIGIT) | *x as u128);
        if d.digits.iter().take(from).any(|x| *x != 0) {
            // (only seen by a sum just between two doubles, whose last bits are all 0)
            size |= 1;
        }
        let unit = i32::try_from(from).unwrap_or(0) * DIGIT as i32 + LEAST;
        let x = size as f64;
        let x = if unit <= 900 {
            x * power(unit)
        } else {
            x * power(900) * power(unit - 900)
        };
        if negative { -x } else { x }
    }
}

/// The sum of doubles added one after another in any order, rounded once ([`RealSum::value`]).
#[derive(Debug, Clone, Default)]
pub struct RealSum {
    /// The sum is `held × 2^unit`, with what is in `all`.
    held: i128,
    /// The power of two `held` counts; none before a value is added.
    unit: Option<i32>,
    all: Option<Box<Wider>>,
}

/// What does not hold in 128 bits.
#[derive(Debug, Clone)]
struct Wider {
    digits: Digits,
    /// The sum of the infinities and of the values that are no number (0: none).
    other: f64,
}

impl RealSum {
    pub const NEW: RealSum = RealSum {
        held: 0,
        unit: None,
        all: None,
    };

    /// Bits kept below the first value: later ones a billion times smaller still hold.
    const BELOW: i32 = 30;
    /// The largest unit: an infinity, whose bits read as a double's give a power past the others, is then never
    /// beside a value.
    const MOST: i32 = 899;

    /// Adds `x`.
    #[inline]
    pub fn add(&mut self, x: f64) {
        let (whole, power) = parts(x);
        if let Some(unit) = self.unit {
            let by = power.wrapping_sub(unit);
            // (54 bits and their shift stay in 128; the sum is checked)
            if (0..=72).contains(&by)
                && let Some(sum) = self.held.checked_add(i128::from(whole) << by)
            {
                self.held = sum;
                return;
            }
        }
        self.add_other(x);
    }

    /// Adds a value that is not beside the others.
    #[cold]
    fn add_other(&mut self, x: f64) {
        if x == 0.0 {
            return;
        }
        if !x.is_finite() {
            self.wider().other += x;
            return;
        }
        let (whole, power) = parts(x);
        match &mut self.all {
            Some(w) => w.digits.add_double(whole, power),
            None => self.add_whole(i128::from(whole), power),
        }
    }

    /// Adds `x`, `times` times.
    pub fn add_times(&mut self, x: f64, times: u64) {
        if times == 0 || x == 0.0 {
            return;
        }
        if !x.is_finite() {
            self.wider().other += x;
            return;
        }
        let (whole, power) = parts(x);
        if let Some(unit) = self.unit {
            let by = power.wrapping_sub(unit);
            // (53 bits by 20, moved by 52 more)
            if times < 1 << 20
                && (0..=52).contains(&by)
                && let Some(sum) = self
                    .held
                    .checked_add((i128::from(whole) * i128::from(times)) << by)
            {
                self.held = sum;
                return;
            }
        }
        // (53 bits by 64)
        self.add_whole(i128::from(whole) * i128::from(times), power);
    }

    /// Adds `whole × 2^power`.
    pub fn add_whole(&mut self, whole: i128, power: i32) {
        if whole == 0 {
            return;
        }
        // as the shortest whole number: 1 is 2^52 × 2^-52
        let zeros = whole.trailing_zeros();
        let (whole, power) = (whole >> zeros, power.saturating_add(zeros as i32));
        let bits = 128 - whole.unsigned_abs().leading_zeros();
        // (below the last bit of a double as large)
        let unit = *self
            .unit
            .get_or_insert_with(|| (power + bits as i32 - 53 - Self::BELOW).clamp(LEAST, Self::MOST));
        let by = power.saturating_sub(unit);
        if by >= 0
            && (by as u32).saturating_add(bits) < 127
            && let Some(sum) = self.held.checked_add(whole << by)
        {
            self.held = sum;
            return;
        }
        self.wider().digits.add(whole, power);
    }

    fn wider(&mut self) -> &mut Wider {
        self.all.get_or_insert_with(|| {
            Box::new(Wider {
                digits: Digits::new(),
                other: 0.0,
            })
        })
    }

    /// Adds every value `other` was given.
    pub fn merge(&mut self, other: &RealSum) {
        if let Some(unit) = other.unit {
            self.add_whole(other.held, unit);
        }
        if let Some(w) = &other.all {
            let all = self.wider();
            all.digits.merge(&w.digits);
            all.other += w.other;
        }
    }

    /// Takes off every value `other` was given, all of them finite and given to this sum too: what is left is as
    /// exact as if they had never been added.
    pub fn take_off(&mut self, other: &RealSum) {
        self.merge(&RealSum {
            held: other.held.saturating_neg(),
            unit: other.unit,
            all: other.all.as_ref().map(|w| {
                Box::new(Wider {
                    digits: w.digits.opposite(),
                    other: -w.other,
                })
            }),
        });
    }

    /// Gives `each` whole numbers of a power of two (and whether they are negative) that add up to the sum; `false`: one of the
    /// values is infinite, or no number.
    pub(crate) fn each_part(&self, mut each: impl FnMut(u128, i32, bool)) -> bool {
        each(self.held.unsigned_abs(), self.unit.unwrap_or(0), self.held < 0);
        let Some(all) = &self.all else { return true };
        // (its size: below zero, its last digit alone would say so, past what a reader has room for)
        let mut digits = all.digits.clone();
        digits.carry();
        let negative = digits.digits.last().is_some_and(|d| *d < 0);
        if negative {
            digits = digits.opposite();
        }
        for (d, power) in digits.digits.iter().zip((LEAST..).step_by(DIGIT as usize)) {
            if *d != 0 {
                each(u128::from(d.unsigned_abs()), power, negative);
            }
        }
        all.other == 0.0
    }

    /// The double nearest to the sum (the even one of two as near; 0 for a sum of nothing, or of zeros of any
    /// sign): infinite past the largest one, or when a value is; NaN when one is no number, or two are
    /// infinities of both signs.
    pub fn value(&self) -> f64 {
        let unit = self.unit.unwrap_or(0);
        let Some(all) = &self.all else {
            return rounded(self.held, unit);
        };
        if all.other != 0.0 {
            // (one NaN for all of them, whichever came first)
            return if all.other.is_nan() { f64::NAN } else { all.other };
        }
        let mut digits = all.digits.clone();
        digits.add(self.held, unit);
        digits.rounded()
    }

    /// Adds `values`, many at a time in lanes.
    pub fn add_all(&mut self, values: &[f64]) {
        for block in values.chunks(LANED) {
            if block.len() < LANES || !self.add_lanes(block) {
                block.iter().for_each(|x| self.add(*x));
            }
        }
    }

    /// Adds a block of at most [`LANED`] values; `false`: they are too far apart, or one is infinite, no
    /// number or nearly as large, and nothing was added.
    fn add_lanes(&mut self, block: &[f64]) -> bool {
        let largest = wide(
            #[inline(always)]
            || largest_bits(block),
        );
        // every value is under 2^top
        let top = (largest >> 52) as i32 - 1022;
        if top > 900 {
            return false;
        }
        // the last bit of the first parts, and of the second ones
        let first = (top - PART).max(LEAST);
        let second = (first - 1 - PART).max(LEAST);
        let sums = wide(
            #[inline(always)]
            || cut_sums(block, 1.5 * power(first + 52), 1.5 * power(second + 52)),
        );
        if sums.left.iter().any(|x| *x != 0) {
            return false;
        }
        for x in sums.first.into_iter().chain(sums.second) {
            self.add(x);
        }
        true
    }
}

/// Bits of a part of a value of [`CellSums`]: 2^21 of them, each under 2^41, add up in 64 bits.
const CELL_PART: i32 = 40;
/// Rows whose parts a cell of [`CellSums`] takes before they are emptied.
const CELL_ROWS: Seam = Seam::new("scan::exact::CELL_ROWS", 1 << 21);
/// Cells of [`CellSums`] that take their rows in [`TURNS`] places in turn: rows that follow each other are often
/// of one cell, and a sum waits for the one before.
const FEW_CELLS: Seam = Seam::new("scan::exact::FEW_CELLS", 256);
const TURNS: usize = 4;

/// The sums of doubles by cell, without an error, of rows given a block at a time.
///
/// A value is cut in two whole numbers of 64 bits as it is added, on powers of two that suit the largest one met
/// so far; what is left of one far smaller is added alone. The words are emptied in a [`RealSum`] for each
/// cell when a larger value comes, or before one can be full.
#[derive(Debug, Clone)]
pub struct CellSums {
    cells: usize,
    /// Places a cell has among `words`.
    turns: usize,
    /// The high parts, the low ones, and the rows of each cell so far.
    words: Vec<[i64; 3]>,
    /// Values are under 2^`top`; none before a value is met.
    top: Option<i32>,
    /// Rows added since the words were emptied, at most.
    used: usize,
    /// What the words were emptied in, by cell; none before they are.
    sums: Vec<RealSum>,
}

impl CellSums {
    pub fn new(cells: usize) -> CellSums {
        let turns = if cells > 1 && cells <= FEW_CELLS.get() {
            TURNS
        } else {
            1
        };
        CellSums {
            cells,
            turns,
            words: vec![[0; 3]; cells.saturating_mul(turns)],
            top: None,
            used: 0,
            sums: Vec::new(),
        }
    }

    /// Bytes a cell takes, and those it takes at most: when the words are emptied, and but for values too far apart
    /// for 128 bits.
    pub const CELL: usize = size_of::<[i64; 3]>();
    pub const CELL_MOST: usize = CellSums::CELL + size_of::<RealSum>();

    /// The powers of two of the last bits of the high and of the low parts.
    fn units(top: i32) -> (i32, i32) {
        let first = (top - CELL_PART).max(LEAST);
        (first, (first - 1 - CELL_PART).max(LEAST))
    }

    /// Adds each of `values` to its cell of `cells`; one of a cell past the last is not counted.
    pub fn add(&mut self, cells: &[u32], values: &[f64]) {
        for (cells, values) in cells.chunks(LANED).zip(values.chunks(LANED)) {
            if self.cells == 1 {
                self.add_to_one(cells, values);
            } else {
                self.add_block(cells, values);
            }
        }
    }

    /// Adds a block to the one cell, in lanes.
    fn add_to_one(&mut self, cells: &[u32], values: &[f64]) {
        let mut kept = [-0.0; LANED];
        let mut rows = 0i64;
        for ((k, c), x) in kept.iter_mut().zip(cells).zip(values) {
            *k = if *c == 0 { *x } else { -0.0 };
            rows = rows.wrapping_add(i64::from(*c == 0));
        }
        if let Some([_, _, n]) = self.words.first_mut() {
            *n = n.wrapping_add(rows);
        }
        self.sums.resize(1, RealSum::NEW);
        if let Some(sum) = self.sums.first_mut() {
            sum.add_all(kept.get(..values.len()).unwrap_or(&[]));
        }
    }

    fn add_block(&mut self, cells: &[u32], values: &[f64]) {
        let largest = wide(
            #[inline(always)]
            || largest_bits(values),
        );
        let top = (largest >> 52) as i32 - 1022;
        if top > 900 {
            return self.add_each(cells, values);
        }
        if self.top.is_none_or(|t| t < top) || self.used.saturating_add(values.len()) > CELL_ROWS.get() {
            self.empty();
            // (a little more, so that values that grow slowly do not empty the words each time)
            self.top = Some(self.top.map_or(top, |t| if t < top { top + 2 } else { t }));
        }
        self.used = self.used.saturating_add(values.len());
        let (first, second) = CellSums::units(self.top.unwrap_or(top));
        let (m, n) = (1.5 * power(first + 52), 1.5 * power(second + 52));
        let whole = |sum: f64, of: f64| (sum.to_bits() as i64).wrapping_sub(of.to_bits() as i64);
        let (words, turns) = (self.words.as_mut_slice(), self.turns);
        let left = wide(
            #[inline(always)]
            || {
                let mut left = 0u64;
                for (i, (x, c)) in values.iter().zip(cells).enumerate() {
                    let high = *x + m;
                    let low = *x - (high - m);
                    let mid = low + n;
                    // (0 or -0 when nothing is left)
                    left |= (low - (mid - n)).to_bits() << 1;
                    let at = (*c as usize).wrapping_mul(turns).wrapping_add(i & (turns - 1));
                    if let Some([a, b, k]) = words.get_mut(at) {
                        *a = a.wrapping_add(whole(high, m));
                        *b = b.wrapping_add(whole(mid, n));
                        *k = k.wrapping_add(1);
                    }
                }
                left
            },
        );
        if left != 0 {
            self.held();
            for (x, c) in values.iter().zip(cells) {
                let low = *x - ((*x + m) - m);
                let rest = low - ((low + n) - n);
                if let Some(sum) = self.sums.get_mut(*c as usize).filter(|_| rest != 0.0) {
                    sum.add(rest);
                }
            }
        }
    }

    /// Adds a block of values that are not cut: one is infinite, no number or nearly as large.
    #[cold]
    fn add_each(&mut self, cells: &[u32], values: &[f64]) {
        self.held();
        for (c, x) in cells.iter().zip(values) {
            let at = *c as usize;
            if let (Some(sum), Some([_, _, n])) = (
                self.sums.get_mut(at),
                self.words.get_mut(at.wrapping_mul(self.turns)),
            ) {
                sum.add(*x);
                *n = n.wrapping_add(1);
            }
        }
    }

    /// Makes room for what the words do not hold.
    fn held(&mut self) {
        if self.sums.is_empty() {
            self.sums.resize(self.cells, RealSum::NEW);
        }
    }

    /// Empties the words, but for the rows of the cells.
    fn empty(&mut self) {
        let Some(top) = self.top.filter(|_| self.used > 0) else {
            return;
        };
        self.used = 0;
        self.held();
        let (first, second) = CellSums::units(top);
        for (sum, words) in self.sums.iter_mut().zip(self.words.chunks_mut(self.turns)) {
            for [high, low, _] in words {
                sum.add_whole(CellSums::whole(*high, *low, (first, second)), second);
                (*high, *low) = (0, 0);
            }
        }
    }

    /// Adds the rows `other`, of as many cells, was given.
    pub fn merge(&mut self, other: &mut CellSums) {
        let used = self.used.saturating_add(other.used);
        if used > CELL_ROWS.get() || self.top != other.top && self.used > 0 && other.used > 0 {
            other.empty();
        }
        if other.used > 0 {
            (self.top, self.used) = (other.top, used);
        }
        for (a, b) in self.words.iter_mut().zip(&other.words) {
            for (a, b) in a.iter_mut().zip(b) {
                *a = a.wrapping_add(*b);
            }
        }
        if !other.sums.is_empty() {
            self.held();
            self.sums
                .iter_mut()
                .zip(&other.sums)
                .for_each(|(a, b)| a.merge(b));
        }
    }

    /// The sum of the cell `cell`, and its rows.
    pub fn sum(&self, cell: usize) -> (RealSum, u64) {
        let mut sum = self.sums.get(cell).cloned().unwrap_or_default();
        let mut rows = 0i64;
        let from = cell.saturating_mul(self.turns);
        let own = self.words.get(from..from.saturating_add(self.turns));
        let (first, second) = CellSums::units(self.top.unwrap_or(0));
        for [high, low, n] in own.unwrap_or(&[]) {
            sum.add_whole(CellSums::whole(*high, *low, (first, second)), second);
            rows = rows.wrapping_add(*n);
        }
        (sum, rows as u64)
    }

    /// The parts `high` and `low`, whose last bits are the powers of two given, in units of the second.
    fn whole(high: i64, low: i64, (first, second): (i32, i32)) -> i128 {
        (i128::from(high) << first.abs_diff(second)).wrapping_add(i128::from(low))
    }
}

/// How the values of a [`Grid`] are added in lanes ([`Grid::block_sum`]).
#[derive(Debug, Clone, Copy)]
pub(crate) enum Way {
    /// As they are: the sum of a lane is a double.
    Whole,
    /// Cut in two parts by these two numbers.
    Cut(f64, f64),
    /// One after another: too far apart.
    Each,
}

/// How the values of a [`Grid`] are cut in one or two whole numbers of 64 bits, whose sums of
/// [`Cut::rows`] rows hold in 64 bits: a value is `high × 2^by + low` units.
///
/// Adding 1.5 × 2^(n + 52) to a number under 2^(n + 51) rounds it to a multiple of 2^n, and the last bits of the
/// sum are that multiple: the difference with the bits of the number added is a whole number.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Cut {
    high: f64,
    low: f64,
    pub by: u32,
    pub rows: usize,
}

impl Cut {
    /// The high part of `x`, the low one, and 1 (0 for -0: no value).
    #[inline(always)]
    pub fn cut(self, x: f64) -> [i64; 3] {
        let rounded = x + self.high;
        let low = x - (rounded - self.high);
        [
            (rounded.to_bits() as i64).wrapping_sub(self.high.to_bits() as i64),
            ((low + self.low).to_bits() as i64).wrapping_sub(self.low.to_bits() as i64),
            i64::from(x.to_bits() != ZERO),
        ]
    }

    /// The sum of parts, in units.
    pub fn whole(self, high: i64, low: i64) -> i128 {
        (i128::from(high) << self.by).wrapping_add(i128::from(low))
    }
}

/// The bits of -0, which adds nothing to a sum: a block holds it for a row without a value.
const ZERO: u64 = 1 << 63;

/// The bits of `x` without its sign.
#[inline(always)]
fn magnitude(x: &f64) -> i64 {
    (x.to_bits() & (u64::MAX >> 1)) as i64
}

/// The bits of the largest magnitude of `block`: infinities and NaN have more than any number.
#[inline(always)]
fn largest_bits(block: &[f64]) -> u64 {
    let (chunks, rest) = block.as_chunks::<LANES>();
    let mut most = [0i64; LANES];
    for c in chunks {
        for (m, x) in most.iter_mut().zip(c) {
            *m = (*m).max(magnitude(x));
        }
    }
    let rest = rest.iter().map(magnitude).max().unwrap_or(0);
    most.into_iter().fold(rest, i64::max) as u64
}

/// The sums by lane of the first and of the second parts of values, and whether one has a third part (not 0).
struct Lanes {
    first: [f64; LANES],
    second: [f64; LANES],
    left: [u64; LANES],
}

impl Lanes {
    /// Adds the parts of `c` that adding and taking away `m`, then `n`, round to.
    #[inline(always)]
    fn add(&mut self, c: &[f64; LANES], m: f64, n: f64) {
        let sums = self.first.iter_mut().zip(&mut self.second).zip(&mut self.left);
        for (x, ((a, b), left)) in c.iter().zip(sums) {
            let high = (*x + m) - m;
            let low = *x - high;
            let mid = (low + n) - n;
            *a += high;
            *b += mid;
            // (0 or -0 when nothing is left)
            *left |= (low - mid).to_bits() << 1;
        }
    }
}

/// The parts of `block`'s values, added.
#[inline(always)]
fn cut_sums(block: &[f64], m: f64, n: f64) -> Lanes {
    let mut sums = Lanes {
        first: [0.0; LANES],
        second: [0.0; LANES],
        left: [0; LANES],
    };
    let (chunks, rest) = block.as_chunks::<LANES>();
    for c in chunks {
        sums.add(c, m, n);
    }
    sums.add(&filled(rest), m, n);
    sums
}

/// `rest` and -0 after it.
#[inline(always)]
fn filled(rest: &[f64]) -> [f64; LANES] {
    let mut last = [-0.0; LANES];
    for (l, x) in last.iter_mut().zip(rest) {
        *l = *x;
    }
    last
}

/// How many values of `block` are not -0. Read before the sums: beside them it costs less in a cache, and more
/// from memory, where a large column is.
#[inline(always)]
fn held(block: &[f64]) -> u64 {
    block.iter().map(|x| u64::from(x.to_bits() != ZERO)).sum()
}

/// The sums by lane of `block`'s values, none of which rounds.
#[inline(always)]
fn whole_sums(block: &[f64]) -> [f64; LANES] {
    let mut sums = [0.0; LANES];
    let mut add = |c: &[f64; LANES]| {
        for (s, x) in sums.iter_mut().zip(c) {
            *s += *x;
        }
    };
    let (chunks, rest) = block.as_chunks::<LANES>();
    chunks.iter().for_each(&mut add);
    add(&filled(rest));
    sums
}

/// The powers of two between which the values of a column are: each is a whole multiple of
/// 2^[`Grid::unit`] under 2^`top`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grid {
    unit: i32,
    top: i32,
}

impl Grid {
    /// That of a column whose values are all 0.
    pub(crate) const NONE: Grid = Grid {
        unit: i32::MAX,
        top: i32::MIN,
    };

    /// The grid of `values`; `None`: one is infinite or no number.
    pub fn of(values: impl IntoIterator<Item = f64>) -> Option<Grid> {
        let mut g = Grid::NONE;
        for x in values {
            if !x.is_finite() {
                return None;
            }
            let (whole, power) = parts(x);
            if whole != 0 {
                g.unit = g.unit.min(power + whole.trailing_zeros() as i32);
                g.top = g
                    .top
                    .max(power + 64 - whole.unsigned_abs().leading_zeros() as i32);
            }
        }
        Some(g)
    }

    /// [`Grid::of`], every value taken whatever the first ones are, and the largest looked at once.
    pub(crate) fn of_all(values: impl Iterator<Item = f64>) -> Option<Grid> {
        let (mut unit, mut most) = (i32::MAX, 0u64);
        for x in values {
            let bits = x.to_bits() & (u64::MAX >> 1);
            most = most.max(bits);
            if bits != 0 {
                let (whole, power) = parts(f64::from_bits(bits));
                unit = unit.min(power + whole.trailing_zeros() as i32);
            }
        }
        let most = f64::from_bits(most);
        if !most.is_finite() {
            return None;
        }
        let top = Grid::of([most])?.top;
        Some(Grid { unit, top })
    }

    /// The grid of the values of both.
    pub fn with(self, other: Grid) -> Grid {
        Grid {
            unit: self.unit.min(other.unit),
            top: self.top.max(other.top),
        }
    }

    /// The power of two every value is under.
    pub fn most(self) -> f64 {
        if self.top == i32::MIN {
            0.0
        } else {
            power(self.top)
        }
    }

    /// Whether every value is under 2^`bits`.
    pub fn under(self, bits: i32) -> bool {
        self.top <= bits
    }

    /// Whether the sum of any `rows` of the values holds in 127 bits, as multiples of 2^unit.
    pub fn holds(self, rows: usize) -> bool {
        let rows = (usize::BITS - rows.leading_zeros()) as i32;
        self.top <= self.unit || self.top - self.unit + rows <= 126
    }

    /// How values of the grid are added in lanes.
    pub(crate) fn way(self) -> Way {
        let bits = self.top.saturating_sub(self.unit);
        // (the sums of a lane, 129 values at most, take 8 bits more)
        if bits <= f64::MANTISSA_DIGITS as i32 - 8 {
            Way::Whole
        } else if self.top <= 900 && bits <= 2 * PART + 1 {
            let first = (self.top - PART).max(LEAST);
            let second = (first - 1 - PART).max(LEAST);
            Way::Cut(1.5 * power(first + 52), 1.5 * power(second + 52))
        } else {
            Way::Each
        }
    }

    /// The sum of a block of at most [`LANED`] values of the grid, in multiples of 2^unit, and how many of them are
    /// not -0.
    pub(crate) fn block_sum(self, way: Way, block: &[f64]) -> (i128, u64) {
        let on = |sums: &[f64]| sums.iter().fold(0i128, |s, x| s.wrapping_add(self.whole(*x)));
        match way {
            Way::Whole => {
                let (n, sums) = wide(
                    #[inline(always)]
                    || (held(block), whole_sums(block)),
                );
                (on(&sums), n)
            }
            Way::Cut(first, second) => {
                let (n, sums) = wide(
                    #[inline(always)]
                    || (held(block), cut_sums(block, first, second)),
                );
                (on(&sums.first).wrapping_add(on(&sums.second)), n)
            }
            Way::Each => (on(block), held(block)),
        }
    }

    /// How values of the grid are cut in whole numbers of 64 bits; `None`: they are too far apart, or too large.
    pub(crate) fn cut(self) -> Option<Cut> {
        let bits = self.top.saturating_sub(self.unit).max(0);
        // (a part of 2^46 leaves room for 2^17 rows)
        let low = match bits {
            0..=40 => 0,
            41..=92 => (bits + 1) / 2,
            _ => return None,
        };
        let unit = self.unit();
        let first = unit.saturating_add(low);
        if self.top > 900 {
            return None;
        }
        Some(Cut {
            high: 1.5 * power(first + 52),
            low: 1.5 * power(unit + 52),
            by: low as u32,
            // (a count of rows: no more than a size holds, which has 32 bits in a browser)
            rows: 1 << (62 - (bits - low).max(low)).min(if usize::BITS > 32 { 40 } else { 30 }),
        })
    }

    /// The power of two the sums count.
    pub fn unit(self) -> i32 {
        if self.unit == i32::MAX { 0 } else { self.unit }
    }

    /// `x`, one of the values, as a multiple of 2^unit.
    #[inline(always)]
    pub fn whole(self, x: f64) -> i128 {
        let (whole, power) = parts(x);
        let by = power.wrapping_sub(self.unit);
        // (a number of few bits, 1 for one, ends with zeros below the unit)
        if by >= 0 {
            i128::from(whole).wrapping_shl(by as u32)
        } else {
            i128::from(whole >> by.unsigned_abs().min(63))
        }
    }

    /// The double nearest to `sum` multiples of 2^unit.
    pub fn value(self, sum: i128) -> f64 {
        rounded(sum, self.unit())
    }
}

#[cfg(test)]
#[path = "exact_tests.rs"]
mod tests;
