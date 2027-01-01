//! Rows of a column kept as they came, in as few bytes as their values need, until somebody reads the column
//! ([`crate::GrowingColumn::append_later`]): whole numbers, days and amounts as what each is over the least of
//! them, in one, two or four bytes, the codes that the file or the thread that read some texts gave them the
//! same. Making them so reads the rows once and compares nothing with what came before; they come back to the
//! bit.
//!
//! Role: compress column (streaming)

use crate::encode::Runner;
use crate::firsts::{Cell, Numbers, by_hash, by_place};
use crate::growing::gather;
use crate::{CellRef, CellValue, CodedColumn, Error, NumberKind, Rows, TextRows};
use bicraft_env::seams::Seam;

/// Whole numbers, each over `least`, the greatest `most`; that of a blank row is any between them.
#[derive(Debug, Clone)]
pub(crate) struct Narrow {
    least: i64,
    most: i64,
    over: Over,
}

#[derive(Debug, Clone)]
enum Over {
    One(Vec<u8>),
    Two(Vec<u16>),
    Four(Vec<u32>),
}

/// What each row's number is over the least of them, 0 for a blank ([`KeptRows::of_wholes`]), or its code
/// ([`KeptRows::of_few_indexed`]).
#[derive(Debug, Clone)]
pub enum OverLeast {
    One(Vec<u8>),
    Two(Vec<u16>),
    Four(Vec<u32>),
}

impl From<OverLeast> for Over {
    fn from(over: OverLeast) -> Over {
        match over {
            OverLeast::One(o) => Over::One(o),
            OverLeast::Two(o) => Over::Two(o),
            OverLeast::Four(o) => Over::Four(o),
        }
    }
}

/// `$body` with `$o` the numbers of `$over`, whatever their bytes.
macro_rules! each_width {
    ($over:expr, $o:ident => $body:expr) => {
        match $over {
            Over::One($o) => $body,
            Over::Two($o) => $body,
            Over::Four($o) => $body,
        }
    };
}

/// A number of any of the widths.
#[inline]
fn wide(over: impl Into<u32>) -> u32 {
    over.into()
}

impl Narrow {
    /// Whole numbers, those that `blank` flags left out; `None`: they are too far apart for four bytes.
    pub(crate) fn of(v: &[i64], blank: &[bool]) -> Option<Narrow> {
        if let Some((low, ends)) = near_one(v, blank) {
            return Some(Narrow::of_low(low, ends, blank));
        }
        // (those near zero in steps the processor does several of at once)
        if let Some(narrow) = in_wholes(v, blank, real, |v, _| is_near(v)) {
            return Some(narrow);
        }
        let none = (i64::MAX, i64::MIN);
        let ends = |(lo, hi): (i64, i64), v: i64| (lo.min(v), hi.max(v));
        let (least, most) = match blank.is_empty() {
            true => v.iter().fold(none, |all, v| ends(all, *v)),
            false => held(v, blank).fold(none, |all, v| v.map_or(all, |v| ends(all, v))),
        };
        // (no row, or blanks alone)
        let (least, most) = if least > most { (0, 0) } else { (least, most) };
        let over = |v: i64| v.wrapping_sub(least);
        macro_rules! all {
            ($t:ty) => {
                match blank.is_empty() {
                    true => v.iter().map(|v| over(*v) as $t).collect(),
                    false => held(v, blank)
                        .map(|v| v.map_or(0, |v| over(v) as $t))
                        .collect(),
                }
            };
        }
        let over = match most.abs_diff(least) {
            0..=0xff => Over::One(all!(u8)),
            0x100..=0xffff => Over::Two(all!(u16)),
            0x1_0000..=0xffff_ffff => Over::Four(all!(u32)),
            _ => return None,
        };
        Some(Narrow { least, most, over })
    }

    /// Codes.
    fn of_codes(codes: Vec<u32>) -> Narrow {
        let most = greatest(&codes);
        Narrow::of_low(codes, (0, i64::from(most)), &[])
    }

    /// Codes in few bytes already.
    fn of_few(codes: OverLeast) -> Narrow {
        let over = Over::from(codes);
        let most = match &over {
            Over::One(o) => o.iter().fold(0, |most, code| most.max(*code)).into(),
            Over::Two(o) => o.iter().fold(0, |most, code| most.max(*code)).into(),
            Over::Four(o) => greatest(o),
        };
        Narrow {
            least: 0,
            most: i64::from(most),
            over,
        }
    }

    /// The numbers from the least to the greatest of `ends`, not four bytes apart, given by their low four bytes.
    fn of_low(mut low: Vec<u32>, (least, most): (i64, i64), blank: &[bool]) -> Narrow {
        let first = least as u32;
        for (low, _) in low.iter_mut().zip(blank).filter(|(_, blank)| **blank) {
            *low = first;
        }
        let over = match most.abs_diff(least) {
            0..=0xff => Over::One(low.iter().map(|low| low.wrapping_sub(first) as u8).collect()),
            0x100..=0xffff => Over::Two(low.iter().map(|low| low.wrapping_sub(first) as u16).collect()),
            _ => {
                low.iter_mut().for_each(|low| *low = low.wrapping_sub(first));
                Over::Four(low)
            }
        };
        Narrow { least, most, over }
    }

    fn map<T>(&self, of: impl Fn(i64) -> T) -> Vec<T> {
        let v = |over: u32| of(self.least.wrapping_add(i64::from(over)));
        each_width!(&self.over, o => o.iter().map(|o| v(wide(*o))).collect())
    }

    /// `of` the numbers of the rows from `from` on.
    pub(crate) fn fill<T>(&self, from: usize, out: &mut [T], of: impl Fn(i64) -> T) {
        let least = self.least;
        each_width!(&self.over, o => {
            for (out, o) in out.iter_mut().zip(o.get(from..).unwrap_or_default()) {
                *out = of(least.wrapping_add(i64::from(*o)));
            }
        });
    }

    /// Says in `out` of the rows from `from` on whether `number` of each is from `low` to `high`; `number` never goes down where
    /// its argument goes up.
    pub(crate) fn within(
        &self,
        from: usize,
        out: &mut [bool],
        ends: (f64, f64),
        number: impl Fn(i64) -> f64,
    ) {
        let span = self.most.abs_diff(self.least);
        // (the first of all there may be that is not `below`)
        let first = |below: &dyn Fn(f64) -> bool| {
            let (mut from, mut to) = (0u64, span.saturating_add(1));
            while from < to {
                let mid = from.midpoint(to);
                match below(number(self.least.wrapping_add_unsigned(mid))) {
                    true => from = mid.saturating_add(1),
                    false => to = mid,
                }
            }
            from
        };
        let (start, end) = (first(&|x| x < ends.0), first(&|x| x <= ends.1));
        let Some(last) = end.checked_sub(1).filter(|last| *last >= start) else {
            return out.fill(false);
        };
        let len = last.saturating_sub(start);
        // (each in its own few bytes: the processor compares many at once)
        fn all<T: Copy>(v: &[T], out: &mut [bool], is: impl Fn(T) -> bool) {
            out.iter_mut().zip(v).for_each(|(o, v)| *o = is(*v));
        }
        match &self.over {
            Over::One(v) => {
                let (start, len) = (start as u8, len as u8);
                all(v.get(from..).unwrap_or_default(), out, |v| {
                    v.wrapping_sub(start) <= len
                });
            }
            Over::Two(v) => {
                let (start, len) = (start as u16, len as u16);
                all(v.get(from..).unwrap_or_default(), out, |v| {
                    v.wrapping_sub(start) <= len
                });
            }
            Over::Four(v) => {
                let (start, len) = (start as u32, len as u32);
                all(v.get(from..).unwrap_or_default(), out, |v| {
                    v.wrapping_sub(start) <= len
                });
            }
        }
    }

    /// Whether some code is 0.
    fn has_none(&self) -> bool {
        self.least == 0 && each_width!(&self.over, o => o.contains(&0))
    }

    /// The number of row `at`.
    fn at(&self, at: usize) -> Option<i64> {
        let over = each_width!(&self.over, o => o.get(at).map(|o| wide(*o)));
        over.map(|over| self.least.wrapping_add(i64::from(over)))
    }

    /// The least and the greatest.
    pub(crate) fn ends(&self) -> (i64, i64) {
        (self.least, self.most)
    }

    pub(crate) fn len(&self) -> usize {
        each_width!(&self.over, o => o.len())
    }

    fn bytes(&self) -> usize {
        each_width!(&self.over, o => size_of_val(o.as_slice()))
    }
}

/// The greatest of some codes, 0 of none.
pub(crate) fn greatest(codes: &[u32]) -> u32 {
    // (the order of signed numbers, which every processor compares several at once, the greatest half after the least)
    let most = |codes: &[u32], half: u32| {
        let each = codes.iter().map(|code| (code ^ half).cast_signed());
        each.fold(i32::MIN, |most, code| if code > most { code } else { most })
    };
    most(codes, 1 << 31).cast_unsigned() ^ (1 << 31)
}

/// The numbers of the rows, none for one that `blank` flags.
fn held<'a, T: Copy>(v: &'a [T], blank: &'a [bool]) -> impl Iterator<Item = Option<T>> + 'a {
    let blank = blank.iter().copied().chain(std::iter::repeat(false));
    v.iter().zip(blank).map(|(v, blank)| (!blank).then_some(*v))
}

/// The parts of one that doubles are looked at as whole numbers of: units, hundredths, ten-thousandths, millionths (the
/// degrees of a map).
pub const PARTS: [f64; 4] = [1.0, 100.0, 10_000.0, 1_000_000.0];
/// Those of moments, a day being one: days, minutes, seconds and thousandths of them, then those of any double.
const PARTS_OF_DAY: [f64; 7] = [1.0, 1_440.0, 86_400.0, 86_400_000.0, 100.0, 10_000.0, 1_000_000.0];
/// The greatest whole number of parts looked at: each is a double of its own, and so is what [`TO_WHOLE`] makes of it.
const MOST: f64 = 2_251_799_813_685_248.0;

/// Added to a double nearer to zero than [`MOST`], it leaves in its low bits the whole number nearest to it: no function is
/// called, and the processor does several at once.
const TO_WHOLE: f64 = 6_755_399_441_055_744.0;

/// Doubles as whole numbers of a part of one among `parts`, when each is, to the bit.
fn in_parts(v: &[f64], blank: &[bool], parts: &[f64]) -> Option<(Narrow, f64)> {
    let whole = |x: f64, parts: f64| (x * parts + TO_WHOLE) - TO_WHOLE;
    // (the number it was is asked for: how it was rounded does not matter)
    let same = |x: f64, n: f64, parts: f64| (n.abs() < MOST) & ((n / parts).to_bits() == x.to_bits());
    let one = |x: f64, parts: f64| same(x, whole(x, parts), parts);
    let parts = (parts.iter().copied()).find(|parts| v.iter().take(64).all(|x| one(*x, *parts)))?;
    let narrow = in_wholes(v, blank, |x| whole(x, parts), |x, n| same(x, n, parts))?;
    Some((narrow, parts))
}

/// The low four bytes of whole numbers that are all less than 2^31 from the first of them, the least and the greatest; those that
/// `blank` flags are left out. Sums and comparisons of four bytes alone: the processor does several at once.
fn near_one(v: &[i64], blank: &[bool]) -> Option<(Vec<u32>, (i64, i64))> {
    const HALF: u64 = 1 << 31;
    let first = held(v, blank).flatten().next()?;
    let mut low: Vec<u32> = Vec::with_capacity(v.len());
    let (mut least, mut most) = (0i32, 0i32);
    let mut from_first = [0i64; BLOCK];
    for (k, v) in v.chunks(BLOCK).enumerate() {
        let some = from_first.get_mut(..v.len()).unwrap_or_default();
        some.iter_mut()
            .zip(v)
            .for_each(|(d, v)| *d = v.wrapping_sub(first));
        let blank = blank.get(k.saturating_mul(BLOCK)..).unwrap_or_default();
        for (d, blank) in some.iter_mut().zip(blank) {
            // (a blank is as near as the first is)
            *d &= i64::from(*blank) - 1;
        }
        let far = |d: &i64| (*d as u64).wrapping_add(HALF) >> 32;
        if some.iter().fold(0, |all, d| all | far(d)) != 0 {
            return None;
        }
        for d in some.iter() {
            let d = *d as i32;
            least = if d < least { d } else { least };
            most = if d > most { d } else { most };
        }
        low.extend(v.iter().map(|v| *v as u32));
    }
    // (numbers at the two ends of what 64 bits hold are near one another by their bits alone)
    let end = |d: i32| first.checked_add(i64::from(d));
    Some((low, (end(least)?, end(most)?)))
}

/// Whether a whole number is nearer to zero than [`MOST`], of which every one is a double.
fn is_near(n: i64) -> bool {
    const HALF: u64 = MOST as u64;
    (n as u64).wrapping_add(HALF) < 2 * HALF
}

/// A whole number that [`is_near`] as a double, in steps the processor does several of at once.
fn real(n: i64) -> f64 {
    f64::from_bits(n.wrapping_add(TO_WHOLE.to_bits() as i64) as u64) - TO_WHOLE
}

/// Rows as the whole numbers, nearer to zero than [`MOST`], that `whole` makes of them, when `fine` says so of each row that `blank`
/// does not flag and its number.
fn in_wholes<T: Copy>(
    v: &[T],
    blank: &[bool],
    whole: impl Fn(T) -> f64,
    fine: impl Fn(T, f64) -> bool,
) -> Option<Narrow> {
    const LANES: usize = 8;
    let mut low: Vec<u32> = Vec::with_capacity(v.len());
    let (mut least, mut most) = ([f64::INFINITY; LANES], [f64::NEG_INFINITY; LANES]);
    // (that of a blank row is one of those there are)
    let mut any = None;
    let mut some = [0f64; BLOCK];
    // (by blocks, each step over a whole one: the processor does several rows at once, and rows that are not such numbers are
    // left soon)
    for (k, v) in v.chunks(BLOCK).enumerate() {
        let some = some.get_mut(..v.len()).unwrap_or_default();
        some.iter_mut().zip(v).for_each(|(n, v)| *n = whole(*v));
        let blank = blank.get(k.saturating_mul(BLOCK)..).unwrap_or_default();
        let mut all = true;
        if blank.is_empty() {
            some.iter().zip(v).for_each(|(n, v)| all &= fine(*v, *n));
        } else {
            for ((n, v), blank) in some
                .iter_mut()
                .zip(v)
                .zip(blank.iter().chain(std::iter::repeat(&false)))
            {
                all &= *blank || fine(*v, *n);
                if *blank {
                    *n = any.unwrap_or(f64::NAN);
                } else if any.is_none() {
                    any = Some(*n);
                }
            }
        }
        if !all {
            return None;
        }
        let (lanes, rest) = some.as_chunks::<LANES>();
        let mut ends = |some: &[f64; LANES]| {
            // (what is no number, a blank before the first row that is none, is neither less nor more)
            for ((n, least), most) in some.iter().zip(&mut least).zip(&mut most) {
                *least = if *n < *least { *n } else { *least };
                *most = if *n > *most { *n } else { *most };
            }
        };
        lanes.iter().for_each(&mut ends);
        let mut last = [f64::NAN; LANES];
        last.iter_mut().zip(rest).for_each(|(to, n)| *to = *n);
        ends(&last);
        // (the bits that [`TO_WHOLE`] has there are zeros)
        low.extend(some.iter().map(|n| (n + TO_WHOLE).to_bits() as u32));
    }
    let least = least.iter().copied().fold(f64::INFINITY, f64::min);
    let most = most.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    // (no row, or blanks alone)
    let ends = if least > most {
        (0, 0)
    } else {
        (least as i64, most as i64)
    };
    (ends.1.abs_diff(ends.0) <= u64::from(u32::MAX)).then(|| Narrow::of_low(low, ends, blank))
}

/// The rows looked at together.
const BLOCK: usize = 1 << 10;

/// The distinct values of some rows, the blank left out.
#[derive(Debug, Clone)]
pub(crate) enum Entries {
    /// Numbers of one kind.
    Numbers(Box<Later>),
    Cells(Vec<CellValue>),
}

impl Entries {
    fn of(column: &CodedColumn) -> Entries {
        fn all<T>(column: &CodedColumn, one: impl Fn(CellRef<'_>) -> Option<T>) -> Option<Vec<T>> {
            column.values().skip(1).map(one).collect()
        }
        let rows = match column.value(1) {
            Some(CellRef::Int(_)) => all(column, |v| match v {
                CellRef::Int(n) => Some(n),
                _ => None,
            })
            .map(|v| Rows::Int(v, Vec::new())),
            Some(CellRef::Decimal(_)) => all(column, |v| match v {
                CellRef::Decimal(n) => Some(n),
                _ => None,
            })
            .map(|v| Rows::Decimal(v, Vec::new())),
            Some(CellRef::Real(_)) => all(column, |v| match v {
                CellRef::Real(x) => Some(x),
                _ => None,
            })
            .map(|v| Rows::Real(v, Vec::new())),
            Some(CellRef::DateTime(_)) => all(column, |v| match v {
                CellRef::DateTime(x) => Some(x),
                _ => None,
            })
            .map(|v| Rows::DateTime(v, Vec::new())),
            _ => None,
        };
        match rows {
            Some(rows) => Entries::Numbers(Box::new(Later::of(rows))),
            None => Entries::Cells(column.values().skip(1).map(CellValue::from).collect()),
        }
    }

    /// How many there are.
    pub(crate) fn len(&self) -> usize {
        match self {
            Entries::Numbers(n) => n.len(),
            Entries::Cells(c) => c.len(),
        }
    }

    fn cells(self) -> Vec<CellValue> {
        match self {
            Entries::Cells(c) => c,
            Entries::Numbers(n) => match n.rows() {
                Ok(rows) => (0..rows.len()).map(|at| rows.cell(at)).collect(),
                // (rows of one kind of number are never coded ones)
                Err(_) => Vec::new(),
            },
        }
    }

    fn bytes(&self) -> usize {
        match self {
            Entries::Numbers(n) => n.bytes(),
            Entries::Cells(c) => {
                let texts = c.iter().map(|v| match v {
                    CellValue::Text(t) => t.capacity(),
                    _ => 0,
                });
                size_of_val(c.as_slice()).saturating_add(texts.sum())
            }
        }
    }
}

/// Rows of a column that may never be read, in few bytes ([`crate::GrowingColumn::append_kept`]): made so by the thread that
/// read them, which still has them at hand. In several pieces when those of a file are.
#[derive(Debug, Clone)]
pub struct KeptRows(pub(crate) Vec<Later>);

impl From<Later> for KeptRows {
    fn from(rows: Later) -> Self {
        KeptRows(vec![rows])
    }
}

impl KeptRows {
    /// `rows` in fewer bytes, numbers that do not go in four by the codes of those that are few; `Err`, as they were: they
    /// are too few for a piece of memory of their own, or texts of many values.
    pub fn of(rows: Rows) -> Result<KeptRows, Box<Rows>> {
        if rows.len() < crate::growing::SHORT.get() {
            return Err(Box::new(rows));
        }
        Ok(KeptRows::from(match Later::of(rows) {
            Later::Rows(rows @ Rows::Texts(_)) => return Err(Box::new(rows)),
            Later::Rows(rows) if has_few(&rows) => {
                let mut own = CodedColumn::default();
                match rows.append_to(&mut own) {
                    Ok(()) => Later::of_coded(&own),
                    Err(_) => Later::Rows(rows),
                }
            }
            kept => kept,
        }))
    }

    /// Texts, some after the others.
    pub fn of_texts(parts: Vec<TextRows>) -> KeptRows {
        KeptRows(parts.into_iter().map(|t| Later::of(Rows::Texts(t))).collect())
    }

    /// Rows of texts given by their codes among `texts`, 0 for a blank, else one more than the place of the text: each once, in the order
    /// the rows first have them. `None`: they are few rows, not few texts, or a code has no text.
    pub fn of_few_texts<'t>(texts: impl Iterator<Item = &'t str>, codes: OverLeast) -> Option<KeptRows> {
        let codes = Narrow::of_few(codes);
        let kept = TextRows::of_distinct(texts)?;
        let fine = codes.most <= kept.kept() as i64 && few(kept.kept(), codes.len());
        (fine && codes.len() >= crate::growing::SHORT.get()).then(|| Later::Texts(kept, codes).into())
    }

    /// Rows given by their codes among `values`, 0 for a blank, else one more than the place of the value; the values are in
    /// the order the rows first have them. `None`: a code has no value.
    pub fn of_few(mut values: Vec<CellValue>, codes: Vec<u8>) -> Option<KeptRows> {
        let most = codes.iter().fold(0, |most, code| most.max(*code));
        if usize::from(most) > values.len() {
            return None;
        }
        // (no row has those after them)
        values.truncate(usize::from(most));
        let (least, most, over) = (0, i64::from(most), Over::One(codes));
        Some(Later::Coded(Entries::Cells(values), Narrow { least, most, over }).into())
    }

    /// Doubles each of which is a whole number of `parts` of one, a power of ten, divided by them, those that `blank` flags left out.
    /// `None`, nothing being known of them: they are few, or too far apart or from zero.
    pub fn of_parts(wholes: &[i64], blank: &[bool], parts: u32) -> Option<KeptRows> {
        if wholes.len() < crate::growing::SHORT.get() {
            return None;
        }
        let kept = in_wholes(wholes, blank, real, |n, _| is_near(n))?;
        Some(Later::Real(kept, f64::from(parts), blank.to_vec()).into())
    }

    /// Whether [`KeptRows::of_wholes`] takes `rows` rows of numbers of `kind` whose ends are `ends`, `parts` of which make one:
    /// they are enough for a piece of memory of their own, and each is that number divided by `parts` to the bit.
    pub fn takes_wholes(kind: NumberKind, parts: f64, (least, most): (i64, i64), rows: usize) -> bool {
        // (a moment of whole seconds is that double from this day on: see [`KeptRows::of_moments`])
        const FIRST: f64 = 512.0;
        let near = is_near(least) && is_near(most);
        rows >= crate::growing::SHORT.get()
            && match kind {
                NumberKind::Int | NumberKind::Decimal => parts == 1.0,
                NumberKind::Real => near,
                NumberKind::DateTime => near && (parts == 1.0 || least as f64 / parts >= FIRST),
            }
    }

    /// Numbers of `kind`, each `least` and what `over` says of its row, divided by `parts`, the greatest `most`; the rows that `blank`
    /// flags have none. For those that [`KeptRows::takes_wholes`].
    pub fn of_wholes(
        (kind, parts): (NumberKind, f64),
        (least, most): (i64, i64),
        over: OverLeast,
        blank: Vec<bool>,
    ) -> KeptRows {
        let over = Over::from(over);
        let numbers = Narrow { least, most, over };
        KeptRows::from(match kind {
            NumberKind::Int => Later::Int(numbers, blank),
            NumberKind::Decimal => Later::Decimal(numbers, blank),
            NumberKind::Real => Later::Real(numbers, parts, blank),
            NumberKind::DateTime => Later::DateTime(numbers, parts, blank),
        })
    }

    /// Moments given in thousandths of a second since `from`, itself so many since the day 0, those that `blank` flags left
    /// out: the doubles that the day, one being a day, and what is past of it, divided by the length of a day, add up to. `None`,
    /// nothing being known of them: they are few, are not all of whole seconds, are before the day 512 or from the day `to` on, or
    /// too far apart.
    pub fn of_moments(moments: &[i64], blank: &[bool], from: i64, to: i64) -> Option<KeptRows> {
        const DAY: i64 = 86_400_000;
        // (from that day on, a whole number of seconds divided by those of a day is that sum to the bit: seconds are
        // 675ths of a power of two of a day, so the sum is never as near to the middle of two doubles as the first
        // division rounds)
        const FIRST: i64 = 512;
        // (the days whose thousandths of a second are fewer than [`MOST`])
        const LAST: i64 = 1 << 24;
        if moments.len() < crate::growing::SHORT.get() || from.unsigned_abs() > (LAST * DAY).unsigned_abs() {
            return None;
        }
        let some = || held(moments, blank).flatten().take(64);
        let unit = [DAY, 60_000, 1_000].into_iter();
        let unit = unit
            .into_iter()
            .find(|unit| some().all(|ms| ms.wrapping_add(from) % unit == 0))?;
        let (each, parts) = (real(unit), real(DAY / unit));
        let (first, last) = (FIRST.checked_mul(DAY)?, to.min(LAST).checked_mul(DAY)?);
        let least = first.checked_sub(from)?;
        let span = u64::try_from(last.checked_sub(first)?).ok()?;
        let whole = |ms: i64| (real(ms.wrapping_add(from)) / each + TO_WHOLE) - TO_WHOLE;
        // (a whole number of units is a double, and so is the moment it makes)
        let fine = |ms: i64, n: f64| {
            (n * each == real(ms.wrapping_add(from))) & ((ms.wrapping_sub(least) as u64) < span)
        };
        let kept = in_wholes(moments, blank, whole, fine)?;
        Some(Later::DateTime(kept, parts, blank.to_vec()).into())
    }

    /// The rows given by `codes` among `entries`, as [`crate::GrowingColumn::append_indexed_later`] takes them.
    /// `Err`, as they were: a code has no entry.
    pub fn of_indexed(mut entries: Rows, codes: Vec<u32>) -> Result<KeptRows, Box<(Rows, Vec<u32>)>> {
        if entries.truncate_to_codes(&codes).is_err() {
            return Err(Box::new((entries, codes)));
        }
        Ok(Later::of_indexed(entries, codes).into())
    }

    /// [`KeptRows::of_indexed`] of codes in few bytes already; `None`: a code has no entry.
    pub fn of_few_indexed(mut entries: Rows, codes: OverLeast) -> Option<KeptRows> {
        let codes = Narrow::of_few(codes);
        let most = usize::try_from(codes.most).unwrap_or(usize::MAX);
        if most > entries.len() {
            return None;
        }
        // (no row has those after them)
        entries.truncate(most);
        Some(Later::Coded(Entries::Numbers(Box::new(Later::of(entries))), codes).into())
    }

    /// Rows.
    pub fn len(&self) -> usize {
        self.0.iter().map(Later::len).fold(0, usize::saturating_add)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The value of row `at`.
    pub fn get(&self, at: usize) -> Option<CellValue> {
        let mut at = at;
        for rows in &self.0 {
            match at.checked_sub(rows.len()) {
                None => return rows.cell(at),
                Some(after) => at = after,
            }
        }
        None
    }

    /// Appends the rows to `column`.
    pub fn append_to(self, column: &mut CodedColumn) -> Result<(), Error> {
        for rows in self.0 {
            match rows.rows() {
                Ok(rows) => rows.append_to(column)?,
                Err((values, codes)) => column.append_owned(CodedColumn::from_codes(values, codes)?)?,
            }
        }
        Ok(())
    }
}

/// Whether the numbers of a chunk are so few that their codes take less memory than they do: told by some of them.
fn has_few(rows: &Rows) -> bool {
    const SOME: usize = 2_048;
    let step = (rows.len() / SOME).max(1);
    let mut some: Vec<u64> = Vec::with_capacity(SOME.saturating_mul(2));
    let mut at = 0usize;
    rows.each_bits(|bits| {
        at += 1;
        if at == step {
            at = 0;
            some.extend(bits);
        }
    });
    let read = some.len();
    some.sort_unstable();
    some.dedup();
    some.len() <= read - read / 6
}

/// Whether `values` distinct ones are few beside the `rows` that have them: each is then looked up once in the
/// column, not each row.
fn few(values: usize, rows: usize) -> bool {
    values <= rows / 4
}

/// Some rows of a column.
#[derive(Debug, Clone)]
pub(crate) enum Later {
    Int(Narrow, Vec<bool>),
    Decimal(Narrow, Vec<bool>),
    /// Each a whole number of parts of one.
    Real(Narrow, f64, Vec<bool>),
    DateTime(Narrow, f64, Vec<bool>),
    /// The rows without their codes, and these.
    Texts(TextRows, Narrow),
    /// The distinct values and the code of each row among them, 0 for a blank.
    Coded(Entries, Narrow),
    /// As they came.
    Rows(Rows),
}

impl Later {
    /// `rows` in fewer bytes; as they are when they do not go in four a row.
    pub fn of(rows: Rows) -> Later {
        match rows {
            Rows::Int(v, blank) => match Narrow::of(&v, &blank) {
                Some(n) => Later::Int(n, blank),
                None => Later::Rows(Rows::Int(v, blank)),
            },
            Rows::Decimal(v, blank) => match Narrow::of(&v, &blank) {
                Some(n) => Later::Decimal(n, blank),
                None => Later::Rows(Rows::Decimal(v, blank)),
            },
            Rows::Real(v, blank) => match in_parts(&v, &blank, &PARTS) {
                Some((n, parts)) => Later::Real(n, parts, blank),
                None => Later::Rows(Rows::Real(v, blank)),
            },
            Rows::DateTime(v, blank) => match in_parts(&v, &blank, &PARTS_OF_DAY) {
                Some((n, parts)) => Later::DateTime(n, parts, blank),
                None => Later::Rows(Rows::DateTime(v, blank)),
            },
            // (those with a text for each row wait where they were read; of others with many, each chunk would hold
            // its own copy of what the chunks before it have too. That texts are no longer looked up says nothing of
            // how many there are: those a file gives by a dictionary never were)
            Rows::Texts(t) if !few(t.kept(), t.len()) => Later::Rows(Rows::Texts(t)),
            Rows::Texts(mut t) => {
                let codes = t.take_codes();
                Later::Texts(t, Narrow::of_codes(codes))
            }
        }
    }

    /// The rows of `column`.
    pub fn of_coded(column: &CodedColumn) -> Later {
        let codes = column.codes().to_vec();
        Later::Coded(Entries::of(column), Narrow::of_codes(codes))
    }

    /// The rows given by `codes` among `entries`, 0 for a blank.
    pub fn of_indexed(entries: Rows, codes: Vec<u32>) -> Later {
        Later::Coded(
            Entries::Numbers(Box::new(Later::of(entries))),
            Narrow::of_codes(codes),
        )
    }

    /// Rows given by the codes of some numbers, each with its number; `None` of others.
    fn spread(&self) -> Option<Later> {
        let Later::Coded(Entries::Numbers(entries), codes) = self else {
            return None;
        };
        fn rows<T: Copy + Default>(entries: &[T], codes: &Narrow) -> (Vec<T>, Vec<bool>) {
            let mut by_code = Vec::with_capacity(entries.len().saturating_add(1));
            by_code.push(T::default());
            by_code.extend_from_slice(entries);
            let of = |code: i64| by_code.get(code as usize).copied().unwrap_or_default();
            // (a blank's code is the least)
            let blank = match codes.has_none() {
                true => codes.map(|code| code == 0),
                false => Vec::new(),
            };
            (codes.map(of), blank)
        }
        Some(Later::of(match Later::rows((**entries).clone()).ok()? {
            Rows::Int(v, _) => {
                let (v, blank) = rows(&v, codes);
                Rows::Int(v, blank)
            }
            Rows::Decimal(v, _) => {
                let (v, blank) = rows(&v, codes);
                Rows::Decimal(v, blank)
            }
            Rows::Real(v, _) => {
                let (v, blank) = rows(&v, codes);
                Rows::Real(v, blank)
            }
            Rows::DateTime(v, _) => {
                let (v, blank) = rows(&v, codes);
                Rows::DateTime(v, blank)
            }
            Rows::Texts(_) => return None,
        }))
    }

    /// The rows; `Err`: their distinct values, the blank left out, and their codes.
    pub fn rows(self) -> Result<Rows, (Vec<CellValue>, Vec<u32>)> {
        Ok(match self {
            Later::Int(n, blank) => Rows::Int(n.map(|n| n), blank),
            Later::Decimal(n, blank) => Rows::Decimal(n.map(|n| n), blank),
            Later::Real(n, parts, blank) => Rows::Real(n.map(|n| n as f64 / parts), blank),
            Later::DateTime(n, parts, blank) => Rows::DateTime(n.map(|n| n as f64 / parts), blank),
            Later::Texts(mut t, n) => {
                t.put_codes(n.map(|n| n as u32));
                Rows::Texts(t)
            }
            Later::Coded(entries, codes) => return Err((entries.cells(), codes.map(|n| n as u32))),
            Later::Rows(rows) => rows,
        })
    }

    /// What its numbers are, those of a dictionary aside.
    pub fn kind(&self) -> Option<NumberKind> {
        match self {
            Later::Int(..) => Some(NumberKind::Int),
            Later::Decimal(..) => Some(NumberKind::Decimal),
            Later::Real(..) => Some(NumberKind::Real),
            Later::DateTime(..) => Some(NumberKind::DateTime),
            Later::Rows(rows) => NumberKind::told_by(rows),
            Later::Texts(..) | Later::Coded(..) => None,
        }
    }

    /// Rows.
    pub fn len(&self) -> usize {
        match self {
            Later::Int(n, _) | Later::Decimal(n, _) | Later::Texts(_, n) | Later::Coded(_, n) => n.len(),
            Later::Real(n, _, _) | Later::DateTime(n, _, _) => n.len(),
            Later::Rows(rows) => rows.len(),
        }
    }

    /// The value of row `at`.
    pub(crate) fn cell(&self, at: usize) -> Option<CellValue> {
        let of = |n: &Narrow, blank: &[bool], cell: &dyn Fn(i64) -> CellValue| {
            let n = n.at(at)?;
            Some(match blank.get(at) {
                Some(true) => CellValue::Null,
                _ => cell(n),
            })
        };
        let place = |codes: &Narrow| Some(usize::try_from(codes.at(at)?).ok()?.checked_sub(1));
        match self {
            Later::Int(n, blank) => of(n, blank, &CellValue::Int),
            Later::Decimal(n, blank) => of(n, blank, &CellValue::Decimal),
            Later::Real(n, parts, blank) => of(n, blank, &|n| CellValue::Real(n as f64 / parts)),
            Later::DateTime(n, parts, blank) => of(n, blank, &|n| CellValue::DateTime(n as f64 / parts)),
            Later::Texts(t, codes) => match place(codes)? {
                Some(place) => t.text(place).map(|t| CellValue::Text(t.to_string())),
                None => Some(CellValue::Null),
            },
            Later::Coded(entries, codes) => match (place(codes)?, entries) {
                (None, _) => Some(CellValue::Null),
                (Some(place), Entries::Numbers(n)) => n.cell(place),
                (Some(place), Entries::Cells(c)) => c.get(place).cloned(),
            },
            Later::Rows(Rows::Texts(t)) => t.get(at),
            Later::Rows(rows) => (at < rows.len()).then(|| match rows.is_blank(at) {
                true => CellValue::Null,
                false => rows.cell(at),
            }),
        }
    }

    /// The values to be looked up when each is once, those of rows that did not tell theirs apart being each row's.
    pub fn values(&self) -> usize {
        match self {
            Later::Texts(t, _) => t.kept(),
            Later::Coded(entries, _) => entries.len(),
            _ => self.len(),
        }
    }

    /// Bytes held, about.
    pub fn bytes(&self) -> usize {
        match self {
            Later::Int(n, blank) | Later::Decimal(n, blank) => n.bytes().saturating_add(blank.capacity()),
            Later::Real(n, _, blank) | Later::DateTime(n, _, blank) => {
                n.bytes().saturating_add(blank.capacity())
            }
            Later::Texts(t, n) => n.bytes().saturating_add(t.heap_bytes()),
            Later::Coded(entries, n) => n.bytes().saturating_add(entries.bytes()),
            Later::Rows(rows) => rows.bytes(),
        }
    }
}

/// The places that numbers are looked up by at most, in all for a short column and for each row of a long one: they
/// then take less memory than a table of hashes does.
const MOST_PLACES: usize = 1 << 24;
const PLACES_EACH: Seam = Seam::new("vertipaq::later::PLACES_EACH", 16);
const PLACES_LONG: Seam = Seam::new("vertipaq::later::PLACES_LONG", 4);
/// The least of them there may be.
const FEW_PLACES: Seam = Seam::new(
    "vertipaq::later::FEW_PLACES",
    if cfg!(test) { 1 << 8 } else { 1 << 16 },
)
.or(1 << 16);
/// The rows whose places are made at once.
const SOME: usize = 256;

impl Numbers for Later {
    fn len(&self) -> usize {
        Later::len(self)
    }

    fn each_bits(&self, mut take: impl FnMut(Option<u64>)) {
        fn all(n: &Narrow, blank: &[bool], of: impl Fn(i64) -> u64, take: &mut impl FnMut(Option<u64>)) {
            let of = |over: u32| of(n.least.wrapping_add(i64::from(over)));
            each_width!(&n.over, o => match blank.is_empty() {
                true => o.iter().for_each(|o| take(Some(of(wide(*o))))),
                false => o.iter().zip(blank).for_each(|(o, blank)| take((!blank).then(|| of(wide(*o))))),
            });
        }
        match self {
            Later::Int(n, blank) | Later::Decimal(n, blank) => all(n, blank, |n| n as u64, &mut take),
            Later::Real(n, parts, blank) | Later::DateTime(n, parts, blank) => {
                all(n, blank, |n| (n as f64 / parts).to_bits(), &mut take);
            }
            Later::Rows(rows) => rows.each_bits(take),
            Later::Texts(..) | Later::Coded(..) => {}
        }
    }
}

/// `all`, chunks of numbers, in forms that go together, when some are given by codes of their own and some are not, or their values
/// are so many that looking each up would take longer than reading every row: the rows of those by codes one by one, and of those
/// that came as they are, in few bytes when they go so. `None`: they are as well as they are.
pub(crate) fn alike(all: &[Later], many: usize, run: Runner<'_>) -> Result<Option<Vec<Later>>, Error> {
    let by_codes = |rows: &Later| matches!(rows, Later::Coded(Entries::Numbers(_), _));
    let as_came = |rows: &Later| matches!(rows, Later::Rows(rows) if rows.kind().is_some());
    let narrow = |rows: &Later| {
        matches!(
            rows,
            Later::Int(..) | Later::Decimal(..) | Later::Real(..) | Later::DateTime(..)
        )
    };
    if !all
        .iter()
        .all(|rows| by_codes(rows) || as_came(rows) || narrow(rows))
    {
        return Ok(None);
    }
    let count = |of: &dyn Fn(&Later) -> bool| all.iter().filter(|rows| of(rows)).count();
    let (coded, came) = (count(&by_codes), count(&as_came));
    let values = all.iter().map(Later::values).fold(0, usize::saturating_add);
    let well = match (coded, came) {
        (0, came) => came == 0 || came == all.len(),
        (coded, _) => coded == all.len() && values <= many,
    };
    if well {
        return Ok(None);
    }
    let one = |rows: &Later| match rows {
        Later::Rows(rows) => Later::of(rows.clone()),
        rows => rows.spread().unwrap_or_else(|| rows.clone()),
    };
    let made = gather(all.len(), run, |i| all.get(i).map(one))?;
    Ok(Some(made.into_iter().flatten().collect()))
}

/// The column of `all`, rows of numbers of one kind, on every thread of `run`: the one that pushing each row makes;
/// `loose`: with [`CodedColumn::hold_loose`]. `None`: they are not such rows.
pub(crate) fn numbered(all: &[Later], loose: bool, run: Runner<'_>) -> Result<Option<CodedColumn>, Error> {
    let kind = |rows: &Later| match rows {
        Later::Int(..) => Some(0),
        Later::Decimal(..) => Some(1),
        Later::Real(..) => Some(2),
        Later::DateTime(..) => Some(3),
        Later::Rows(rows) => rows.kind(),
        _ => None,
    };
    let Some(first) = all.first().and_then(kind) else {
        return Ok(None);
    };
    if all.iter().any(|rows| kind(rows) != Some(first)) {
        return Ok(None);
    }
    let cell = cell_of(first);
    if let Some(column) = near(all, cell, loose, run)? {
        return Ok(Some(column));
    }
    by_hash(all, cell, loose, run)
}

/// The number of a kind by its bits ([`Rows::kind`]).
pub(crate) fn cell_of(kind: u8) -> Cell {
    match kind {
        0 => |bits| CellValue::Int(bits as i64),
        1 => |bits| CellValue::Decimal(bits as i64),
        2 => |bits| CellValue::Real(f64::from_bits(bits)),
        _ => |bits| CellValue::DateTime(f64::from_bits(bits)),
    }
}

/// [`numbered`] of numbers near enough to one another for a place each.
fn near(all: &[Later], cell: Cell, loose: bool, run: Runner<'_>) -> Result<Option<CodedColumn>, Error> {
    let mut some = Vec::with_capacity(all.len());
    for rows in all {
        match rows {
            Later::Int(n, blank) | Later::Decimal(n, blank) => some.push((n, 1.0, blank)),
            Later::Real(n, parts, blank) | Later::DateTime(n, parts, blank) => some.push((n, *parts, blank)),
            _ => return Ok(None),
        }
    }
    let whole = matches!(all.first(), Some(Later::Int(..) | Later::Decimal(..)));
    // (blanks alone have no number)
    let held = some
        .iter()
        .filter(|(.., blank)| blank.is_empty() || blank.contains(&false));
    let parts = held.fold(1.0, |most: f64, (_, parts, _)| most.max(*parts));
    let mut ends: Option<(i64, i64)> = None;
    for (n, own, blank) in &some {
        // (blanks alone have no number)
        if !blank.is_empty() && blank.iter().all(|b| *b) {
            continue;
        }
        // (a hundredth of a day is no whole number of minutes)
        if parts % own != 0.0 {
            return Ok(None);
        }
        let by = (parts / own) as i64;
        let (Some(lo), Some(hi)) = (n.least.checked_mul(by), n.most.checked_mul(by)) else {
            return Ok(None);
        };
        let (least, most) = ends.unwrap_or((lo, hi));
        ends = Some((least.min(lo), most.max(hi)));
    }
    let Some((least, most)) = ends else {
        return Ok(None);
    };
    let lens: Vec<usize> = some.iter().map(|(n, ..)| n.len()).collect();
    let rows = lens.iter().fold(0usize, |n, len| n.saturating_add(*len));
    let places = usize::try_from(most.abs_diff(least))
        .unwrap_or(usize::MAX)
        .saturating_add(1);
    let room = rows
        .saturating_mul(PLACES_EACH.get())
        .clamp(FEW_PLACES.get(), MOST_PLACES);
    let room = room.max(rows.saturating_mul(PLACES_LONG.get()));
    // (one more: that of a blank is none)
    if places > room || u32::try_from(rows.max(places).saturating_add(1)).is_err() {
        return Ok(None);
    }
    let each = |i: usize, take: &mut dyn FnMut(&[u32])| {
        let Some((n, own, blank)) = some.get(i) else {
            return;
        };
        let by = (parts / own) as i64;
        // (blanks alone are not looked up)
        let base = u32::try_from(n.least.saturating_mul(by).saturating_sub(least)).unwrap_or(0);
        let by = by as u32;
        let place = |over: u32| base.wrapping_add(over.wrapping_mul(by));
        let mut out = [0u32; SOME];
        each_width!(&n.over, o => for (k, o) in o.chunks(SOME).enumerate() {
            let now = out.get_mut(..o.len()).unwrap_or_default();
            now.iter_mut().zip(o).for_each(|(out, o)| *out = place(wide(*o)));
            let blank = blank.get(k.saturating_mul(SOME)..).unwrap_or_default();
            now.iter_mut().zip(blank).for_each(|(out, blank)| {
                if *blank {
                    *out = u32::MAX;
                }
            });
            take(now);
        });
    };
    let bits = |place: u32| {
        let n = least.saturating_add(i64::from(place));
        if whole {
            n as u64
        } else {
            (n as f64 / parts).to_bits()
        }
    };
    by_place(&lens, places, each, (bits, cell), loose, run)
}

/// The code that `column` gives each value of `rows`, told apart by the thread that read them, in the order the rows meet
/// them, 0, the blank's, first; and the rows' own codes. `None`: rows of another form, or of nearly as many values as rows.
pub(crate) fn mapped<'a>(
    rows: &'a Later,
    column: &mut CodedColumn,
) -> Result<Option<(Vec<u32>, &'a Narrow)>, Error> {
    let few = |values: usize| few(values, rows.len());
    let mut codes = vec![0u32];
    let own = match rows {
        Later::Texts(t, own) if few(t.kept()) => {
            codes = column.codes_of_texts(t)?;
            own
        }
        Later::Coded(Entries::Numbers(entries), own) if few(entries.len()) => {
            if let Ok(entries) = entries.clone().rows() {
                column.codes_of(&entries, &mut codes)?;
            }
            own
        }
        Later::Coded(Entries::Cells(entries), own) if few(entries.len()) => {
            for value in entries {
                codes.push(column.code_of_ref(value.into())?);
            }
            own
        }
        _ => return Ok(None),
    };
    Ok(Some((codes, own)))
}

/// Rows whose thread told their values apart, each value's code in the column known.
pub(crate) struct Mapped {
    rows: Later,
    codes: Vec<u32>,
}

impl Mapped {
    /// `rows` with the codes that `column` gives their values ([`mapped`]); `Err`: as they were.
    pub fn of(rows: Later, column: &mut CodedColumn) -> Result<Result<Mapped, Later>, Error> {
        Ok(match mapped(&rows, column)?.map(|(codes, _)| codes) {
            Some(codes) => Ok(Mapped { rows, codes }),
            None => Err(rows),
        })
    }

    /// The code of each row.
    pub fn codes(&self) -> Vec<u32> {
        let of = |code: u32| self.codes.get(code as usize).copied().unwrap_or(0);
        match &self.rows {
            Later::Texts(_, n) | Later::Coded(_, n) => n.map(|code| of(code as u32)),
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is kept gives back the very rows, whatever is near a limit of its bytes, and takes fewer of them when
    /// it can.
    #[test]
    fn rows_come_back_to_the_bit() {
        let ints: &[(&[i64], bool)] = &[
            (&[5, 5, 260], true),
            (&[-3, 253], true),
            (&[0, 65_535, 9], true),
            (&[-1, 65_535], true),
            (&[i64::MAX, i64::MAX - 4_294_967_295], true),
            (&[i64::MIN, i64::MIN + 4_294_967_296], false),
            (&[i64::MIN, i64::MAX, 0], false),
        ];
        for (v, small) in ints {
            let kept = Later::of(Rows::Int(v.to_vec(), Vec::new()));
            assert_eq!(!matches!(kept, Later::Rows(_)), *small, "{v:?}");
            assert_eq!(kept.len(), v.len());
            assert!(
                matches!(kept.rows(), Ok(Rows::Int(back, _)) if back == *v),
                "{v:?}"
            );
        }
        let doubles: &[(&[f64], bool)] = &[
            (&[1.0, 45_000.0, -7.0], true),
            (&[0.1, 0.07, 1234.56, -0.29], true),
            (&[0.0001, 99.9999], true),
            (&[1.0, -0.0], false),
            (&[1.0, f64::NAN], false),
            (&[1.0, f64::INFINITY], false),
            (&[1.0 / 3.0], false),
            (&[0.1, 0.1 + f64::EPSILON], false),
            (&[1e300, 2.0], false),
        ];
        for (v, small) in doubles {
            let kept = Later::of(Rows::Real(v.to_vec(), Vec::new()));
            assert_eq!(!matches!(kept, Later::Rows(_)), *small, "{v:?}");
            let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
            assert!(
                matches!(kept.rows(), Ok(Rows::Real(back, _)) if bits(&back) == bits(v)),
                "{v:?}"
            );
        }
    }

    /// Moments, a day being one, are kept in few bytes whether they are of whole hours, minutes, seconds or thousandths of
    /// them, and come back to the bit; those further apart than four bytes of the least of these hold stay. So do those that the
    /// reader gives in thousandths of a second, whose doubles are what a day and what is past of it add up to.
    #[test]
    fn moments_come_back_to_the_bit() {
        let moment = |day: i64, ms: i64| day as f64 + ms as f64 / 86_400_000.0;
        for (of, days, small) in [
            (3_600_000, 9_000, true),
            (60_000, 3_000, true),
            (1_000, 3_000, true),
            (1, 40, true),
            (1, 90, false),
        ] {
            let of_row = |i: i64| (70_000 + i * 7 % days, i * 7_919 * of % 86_400_000);
            let rows = || (0..5_000).map(of_row).chain([(70_000 + days, 0)]);
            let v: Vec<f64> = rows().map(|(day, ms)| moment(day, ms)).collect();
            let given: Vec<i64> = rows().map(|(day, ms)| day * 86_400_000 + ms).collect();
            let blank: Vec<bool> = (0..given.len()).map(|i| i % 5 == 0).collect();
            let kept = KeptRows::of_moments(&given, &blank, 0, 1 << 20);
            assert_eq!(kept.is_some(), of >= 1_000);
            // (the first ones do not say it for one that is no whole second)
            let mut late = given.clone();
            late[4_999] += 1;
            assert!(KeptRows::of_moments(&late, &blank, 0, 1 << 20).is_none());
            // (from another day, or up to one too early)
            let from = 86_400_000 * 25_569;
            let since: Vec<i64> = given.iter().map(|ms| ms - from).collect();
            let other = KeptRows::of_moments(&since, &blank, from, 1 << 20);
            assert_eq!(format!("{other:?}"), format!("{kept:?}"));
            assert!(KeptRows::of_moments(&since, &blank, from, 70_001).is_none());
            for (i, v) in v.iter().enumerate().filter(|_| kept.is_some()) {
                let got = kept.as_ref().unwrap().get(i).unwrap();
                match blank[i] {
                    true => assert_eq!(got, CellValue::Null),
                    false => assert!(matches!(got, CellValue::DateTime(x) if x.to_bits() == v.to_bits())),
                }
            }
            let kept = Later::of(Rows::DateTime(v.clone(), Vec::new()));
            assert_eq!(!matches!(kept, Later::Rows(_)), small, "{of} over {days} days");
            let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
            assert!(matches!(kept.rows(), Ok(Rows::DateTime(back, _)) if bits(&back) == bits(&v)));
        }
        // (near the first day, the two divisions may round otherwise: those are left to who looks at each)
        let early: Vec<i64> = (0..100).map(|i| i * 61_000).collect();
        assert!(KeptRows::of_moments(&early, &[], 0, 1 << 20).is_none());
    }
}
