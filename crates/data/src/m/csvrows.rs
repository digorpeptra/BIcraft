//! The records of a block of CSV text typed straight into packed columns, for `fastcsv.rs`.
//!
//! Role: parse csv (fast-path)
//!
//! A record is read once, field after field, from its bytes: a whole number, an amount, a number
//! or an ISO date is computed eight bytes at a time as its digits are recognised, with no slice
//! or text made of the field first, and pushed as a machine number. These direct forms are the
//! ones `value::fast_int`, `fast_fixed`, `fast_plain_number` and `fast_iso_day` accept, with the
//! same values, numbers of more digits or with an exponent ([`long_int`], [`long_real`]), an ISO date
//! with its time, and true and false. Any other field goes through [`Shape::convert`]: the plain forms
//! of `written.rs`, then the evaluator's own conversion, whose answers a column keeps while its texts
//! repeat ([`Memo`]); a record with a quote it cannot take in one pass, too few or too many fields, or
//! an end this block does not hold is read again by [`csvscan::scan`], which has the last word on where
//! fields and records end.

use std::borrow::Cow;

use super::convert::{self, CultureInfo};
use super::fastcsv::{CellErr, Fast, Spec, general, plain};
use super::written;
use crate::csvscan::{self, Dialect, Quoting, Rec, Scan, Stop};
use crate::stamp::Losing;
use crate::value as cv;
use crate::{CellValue, DataType, Values};
use bicraft_vertipaq::{CodedColumn, TextRows};

/// What the records of a file are read into.
pub(super) struct Shape<'p> {
    pub(super) dialect: Dialect<'p>,
    pub(super) specs: Vec<Spec>,
    /// The places among them of the columns given back, in their order; the others are
    /// [`Fast::Skip`].
    pub(super) kept: Vec<usize>,
    pub(super) culture: &'p CultureInfo,
    /// The culture's decimal separator, when it is one ASCII byte.
    pub(super) sep: Option<u8>,
    /// A value that does not convert is loaded as a blank.
    pub(super) nulls: bool,
    /// A record wider than the table is the evaluator's to report.
    pub(super) extra_error: bool,
    /// Columns are packed; else one cell per row.
    pub(super) packed: bool,
    /// The replacements made in each column before its texts are converted, or after for a column of
    /// texts; empty: none at all.
    pub(super) edits: Vec<Vec<Edit>>,
    /// Where the numbers each column's type step rounds are noted; empty: nowhere.
    pub(super) losing: Vec<Option<Losing>>,
}

/// A `Table.ReplaceValue` step on a column of texts, or on a column that is then converted. There, its
/// text is none that [`Shape::direct`] reads (`fastcsv.rs` sees to it), so only the fields read as texts
/// go through it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Edit {
    /// `Replacer.ReplaceValue` of this text by null.
    Blank(String),
    /// `Replacer.ReplaceText` of this part of the texts by another.
    Part(String, String),
}

/// `s` after `edits`, made in order; `None`: null.
fn edited<'t>(s: &'t str, edits: &[Edit]) -> Option<Cow<'t, str>> {
    let mut out = Cow::Borrowed(s);
    for e in edits {
        match e {
            Edit::Blank(old) if *out == **old => return None,
            Edit::Part(old, new) if out.contains(old.as_str()) => {
                out = Cow::Owned(out.replace(old.as_str(), new));
            }
            _ => {}
        }
    }
    Some(out)
}

/// The columns kept of one block of text.
pub(super) struct Part {
    pub(super) cols: Vec<Values>,
    pub(super) records: usize,
    /// Error values per column, loaded as blanks.
    pub(super) errors: Vec<usize>,
    /// First errors per column (row in the block, 1-based; message).
    pub(super) cell_errs: Vec<Option<(usize, String)>>,
    pub(super) coerce_errs: Vec<Option<(usize, String)>>,
    /// The evaluator must run the query.
    pub(super) fallback: bool,
    pub(super) text_bytes: usize,
}

/// The longest text a direct form takes, below any cap on the length of a cell.
const DIRECT: usize = 40;

const LOW: u64 = 0x0101_0101_0101_0101;
const HIGH: u64 = 0x8080_8080_8080_8080;

/// The high bit of each byte of `w` equal to `c`, exact up to and including the first such byte.
#[inline(always)]
fn equal(w: u64, c: u8) -> u64 {
    let x = w ^ LOW.wrapping_mul(u64::from(c));
    x.wrapping_sub(LOW) & !x & HIGH
}

/// The high bit of each byte of `w` equal to `c`, exact for every byte.
#[inline(always)]
fn each(w: u64, c: u8) -> u64 {
    let x = w ^ LOW.wrapping_mul(u64::from(c));
    !((x & !HIGH).wrapping_add(!HIGH) | x) & HIGH
}

/// Where the last of `fields` fields from `at` ends, none of them read: at a `delim`, or with `rest` at the
/// end of the line, however many fields are left there. `None` when a quote or, but for that end, a line
/// break is met, or the end of `b`.
#[inline]
fn past(b: &[u8], at: usize, delim: u8, fields: usize, rest: bool) -> Option<usize> {
    let mut i = at;
    let mut left = fields;
    while let Some(w) = b.get(i..).and_then(<[u8]>::first_chunk::<8>) {
        let w = u64::from_le_bytes(*w);
        // the breaks and the quotes, exact up to the first one
        let stop = equal(w, b'\n') | equal(w, b'\r') | equal(w, b'"');
        if rest {
            if stop != 0 {
                let end = i + (stop.trailing_zeros() / 8) as usize;
                return (b.get(end) != Some(&b'"')).then_some(end);
            }
        } else {
            let mut hits = each(w, delim);
            if stop != 0 {
                // those before it
                hits &= (stop & stop.wrapping_neg()).wrapping_sub(1);
            }
            while hits != 0 {
                left -= 1;
                if left == 0 {
                    return Some(i + (hits.trailing_zeros() / 8) as usize);
                }
                hits &= hits - 1;
            }
            if stop != 0 {
                return None;
            }
        }
        i += 8;
    }
    None
}

/// The first byte of `b` from `at` that is `a`, CR or LF (the end of `b` when none is).
#[inline]
fn field_end(b: &[u8], at: usize, a: u8) -> usize {
    let mut i = at;
    while let Some(w) = b.get(i..).and_then(<[u8]>::first_chunk::<8>) {
        let w = u64::from_le_bytes(*w);
        let hit = equal(w, a) | equal(w, b'\n') | equal(w, b'\r');
        if hit != 0 {
            return i + (hit.trailing_zeros() / 8) as usize;
        }
        i += 8;
    }
    while let Some(&c) = b.get(i) {
        if c == a || c == b'\n' || c == b'\r' {
            break;
        }
        i += 1;
    }
    i
}

const POW10: [u64; 9] = [
    1,
    10,
    100,
    1_000,
    10_000,
    100_000,
    1_000_000,
    10_000_000,
    100_000_000,
];

#[inline(always)]
fn pow10(n: usize) -> u64 {
    POW10.get(n).copied().unwrap_or(1)
}

/// The digits among the first eight bytes of `b`, up to the first byte that is not one: their
/// value and how many. `None` with fewer than eight bytes left.
#[inline(always)]
fn eight(b: &[u8]) -> Option<(u64, usize)> {
    let x = u64::from_le_bytes(*b.first_chunk::<8>()?) ^ 0x3030_3030_3030_3030;
    // a byte over 9 carries into its high bit; one over 127 has it already
    let other = ((x & !HIGH).wrapping_add(0x7676_7676_7676_7676) | x) & HIGH;
    let n = (other.trailing_zeros() / 8) as usize;
    if n == 0 {
        return Some((0, 0));
    }
    // the digits moved to the high bytes (zeros before them), then paired up: units with tens,
    // then hundreds, then ten-thousands
    let d = x << (64 - 8 * n as u32);
    let d = (d & 0x0f0f_0f0f_0f0f_0f0f).wrapping_mul(10 * 256 + 1) >> 8;
    let d = (d & 0x00ff_00ff_00ff_00ff).wrapping_mul((100 << 16) + 1) >> 16;
    let d = (d & 0x0000_ffff_0000_ffff).wrapping_mul((10_000 << 32) + 1) >> 32;
    Some((d, n))
}

/// The value of some digits and how many they are.
type Digits = (u64, usize);

/// The digits at the start of `b`. `None` near the end of `b` and for
/// more than 18.
#[inline(always)]
fn digits(b: &[u8]) -> Option<Digits> {
    let (v, n) = eight(b)?;
    if n < 8 {
        return Some((v, n));
    }
    let (w, m) = eight(b.get(8..)?)?;
    let v = v * pow10(m) + w;
    if m < 8 {
        return Some((v, 8 + m));
    }
    match eight(b.get(16..)?)? {
        (w, m @ 0..=2) => Some((v * pow10(m) + w, 16 + m)),
        _ => None,
    }
}

/// `-?` at the start of `b`, and where the digits start.
#[inline(always)]
fn sign(b: &[u8]) -> (bool, usize) {
    let neg = b.first() == Some(&b'-');
    (neg, usize::from(neg))
}

/// A whole number at the start of `b` and its length.
#[inline(always)]
fn int(b: &[u8]) -> Option<(i64, usize)> {
    let (neg, at) = sign(b);
    let (v, n) = digits(b.get(at..)?)?;
    let v = i64::try_from(v).ok()?;
    (n > 0).then_some((if neg { -v } else { v }, at + n))
}

/// A whole number of 19 digits at the start of `b`, or of more with zeros first, and its length.
#[inline(never)]
fn long_int(b: &[u8]) -> Option<(i64, usize)> {
    let (neg, at) = sign(b);
    let mut v = 0i64;
    let mut n = at;
    while let Some(d) = b.get(n).map(|c| c.wrapping_sub(b'0')).filter(|d| *d < 10) {
        let d = i64::from(d);
        v = v.checked_mul(10)?.checked_add(if neg { -d } else { d })?;
        n += 1;
    }
    (n > at && n <= DIRECT).then_some((v, n))
}

/// The digits before and after the separator `sep` of a number at the start of `b`: whether it is
/// negative, both parts with their digit counts, and its length.
#[inline(always)]
fn parts(b: &[u8], sep: u8) -> Option<(bool, Digits, Digits, usize)> {
    let (neg, at) = sign(b);
    let (v, n) = digits(b.get(at..)?)?;
    if n == 0 {
        return None;
    }
    let end = at + n;
    if b.get(end) != Some(&sep) {
        return Some((neg, (v, n), (0, 0), end));
    }
    let (f, m) = digits(b.get(end + 1..)?)?;
    (m > 0).then_some((neg, (v, n), (f, m), end + 1 + m))
}

/// An amount of at most four decimals at the start of `b`, times 10,000, and its length.
#[inline(always)]
fn amount(b: &[u8], sep: u8) -> Option<(i64, usize)> {
    let (neg, (v, n), (f, m), end) = parts(b, sep)?;
    if n > 14 || m > 4 {
        return None;
    }
    let v = i64::try_from(v * 10_000 + f * pow10(4 - m)).ok()?;
    Some((if neg { -v } else { v }, end))
}

pub(super) const POW10_F: [f64; 16] = [
    1.0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15,
];

/// The powers of ten of 64 bits.
const POW10_19: [u64; 20] = {
    let mut table = [1u64; 20];
    let mut n = 1;
    while n < 20 {
        table[n] = table[n - 1] * 10;
        n += 1;
    }
    table
};

/// The double nearest to `w / 10^m`, `m` at most 18. The quotient of the two as doubles is one of the few
/// around it; how far each is, in whole numbers, says which. `None` for one next to a power of two, whose
/// neighbours are not equally far, and for one so large that it is a whole number.
#[inline]
fn nearest(w: u64, m: usize) -> Option<f64> {
    let power = *POW10_19.get(m).filter(|_| m <= 18)?;
    let mut bits = (w as f64 / power as f64).to_bits();
    for _ in 0..3 {
        // the double is `mantissa` × 2^−`shift`
        let mantissa = bits & ((1 << 52) - 1) | 1 << 52;
        let shift = 1075u32.checked_sub((bits >> 52) as u32).filter(|s| *s < 64)?;
        if bits & ((1 << 52) - 1) == 0 || bits >> 52 == 0 {
            return None;
        }
        // both below 2^113
        let far =
            (u128::from(w) << shift).cast_signed() - (u128::from(mantissa) * u128::from(power)).cast_signed();
        let half = i128::from(power);
        match (far * 2).cmp(&half) {
            std::cmp::Ordering::Greater => bits += 1,
            std::cmp::Ordering::Equal => return Some(f64::from_bits(bits + (bits & 1))),
            std::cmp::Ordering::Less if far * 2 < -half => bits -= 1,
            std::cmp::Ordering::Less if far * 2 == -half => return Some(f64::from_bits(bits - (bits & 1))),
            std::cmp::Ordering::Less => return Some(f64::from_bits(bits)),
        }
    }
    None
}

/// A number at the start of `b` and its length: the double nearest to the text's value, the one
/// parsing the text gives. The digits, 15 at most, and the power of ten are both exact doubles, so it
/// is their quotient; a longer number, as programs write doubles, is parsed when it has a point.
#[inline(always)]
fn real(b: &[u8], sep: u8) -> Option<(f64, usize)> {
    let (neg, (v, n), (f, m), end) = parts(b, sep)?;
    if n + m > 15 {
        if n + m <= 19
            && let Some(x) = nearest(v * POW10_19.get(m)? + f, m)
        {
            return Some((if neg { -x } else { x }, end));
        }
        // a number of more than 28 digits is a decimal rounded to them
        if sep != b'.' || n + m > 28 {
            return None;
        }
        let x = std::str::from_utf8(b.get(..end)?).ok()?.parse().ok()?;
        return Some((x, end));
    }
    let scale = *POW10_F.get(m)?;
    // `m` is at most 14 here, and `v` has at most 15 − m digits
    let whole = v * pow10(m.min(8)) * pow10(m.saturating_sub(8)) + f;
    let x = whole as f64 / scale;
    Some((if neg { -x } else { x }, end))
}

/// A number at the start of `b` that [`real`] does not take: up to 28 digits, an exponent or not.
/// `None` when a digit is past the 28th decimal, where the evaluator's decimals round. Up to there
/// they hold the number as it is written, and give the double nearest to it.
#[inline(never)]
fn long_real(b: &[u8], sep: u8) -> Option<(f64, usize)> {
    // `-`, the digits, the separator, `e`, its sign and three digits
    let mut text = [0u8; DIRECT];
    let (mut digits, mut decimals, mut exponent) = (0usize, None, None);
    let mut n = 0usize;
    loop {
        let c = *b.get(n)?;
        let kept = match c {
            b'0'..=b'9' if exponent.is_some() => {
                exponent = exponent.map(|(e, neg, n)| (e * 10 + i32::from(c - b'0'), neg, n + 1));
                c
            }
            b'0'..=b'9' => {
                digits += 1;
                decimals = decimals.map(|d: i32| d + 1);
                c
            }
            b'-' if n == 0 => c,
            c if c == sep && decimals.is_none() && exponent.is_none() && digits > 0 => {
                decimals = Some(0);
                b'.'
            }
            b'e' | b'E' if exponent.is_none() && digits > 0 && decimals != Some(0) => {
                exponent = Some((0i32, false, 0usize));
                b'e'
            }
            b'-' | b'+' if exponent == Some((0, false, 0)) && matches!(b.get(n - 1), Some(b'e' | b'E')) => {
                exponent = Some((0, c == b'-', 0));
                c
            }
            _ => break,
        };
        if digits > 28 || exponent.is_some_and(|(_, _, n)| n > 3) {
            return None;
        }
        *text.get_mut(n)? = kept;
        n += 1;
    }
    let exponent = match exponent {
        None => 0,
        Some((_, _, 0)) => return None,
        Some((e, true, _)) => -e,
        Some((e, false, _)) => e,
    };
    if digits == 0 || decimals == Some(0) || decimals.unwrap_or(0) - exponent > 28 {
        return None;
    }
    let x: f64 = std::str::from_utf8(text.get(..n)?).ok()?.parse().ok()?;
    x.is_finite().then_some((x, n))
}

/// The texts of a column last converted the long way, with what each gave (a value, or the blank of an
/// error): a date with its month's name, `NULL` or `n/a` comes back from row to row. It grows while new
/// texts keep coming, and is given up when they do not come back.
#[derive(Default)]
struct Memo {
    slots: Vec<Option<(Key, CellValue, bool)>>,
    asked: usize,
    missed: usize,
    /// Texts missed since it grew.
    fresh: usize,
}

/// A text of at most 24 bytes: its bytes, zeros after them, and its length.
type Key = ([u64; 3], usize);

impl Memo {
    const MOST: usize = 1 << 14;

    fn key(s: &str) -> Option<Key> {
        let mut bytes = [0u8; 24];
        bytes.get_mut(..s.len())?.copy_from_slice(s.as_bytes());
        let (words, _) = bytes.as_chunks::<8>();
        let mut key = [0u64; 3];
        for (k, w) in key.iter_mut().zip(words) {
            *k = u64::from_le_bytes(*w);
        }
        Some((key, s.len()))
    }

    fn slot(&mut self, ([a, b, c], len): &Key) -> Option<&mut Option<(Key, CellValue, bool)>> {
        let mixed =
            (a ^ b.rotate_left(23) ^ c.rotate_left(46) ^ *len as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let last = self.slots.len().wrapping_sub(1);
        self.slots.get_mut((mixed >> 40) as usize & last)
    }

    /// Whether the texts asked for so far came back too rarely to go on.
    fn is_given_up(&self) -> bool {
        self.asked >= 2 * Self::MOST && self.missed > self.asked / 2
    }

    fn get(&mut self, key: &Key) -> Option<(CellValue, bool)> {
        self.asked += 1;
        if let Some(Some((k, v, erred))) = self.slot(key)
            && k == key
        {
            return Some((v.clone(), *erred));
        }
        self.missed += 1;
        self.fresh += 1;
        if self.slots.is_empty() || (self.fresh > self.slots.len() && self.slots.len() < Self::MOST) {
            let size = (self.slots.len() * 4).max(16);
            self.slots.clear();
            self.slots.resize_with(size, || None);
            self.fresh = 0;
        }
        None
    }

    fn keep(&mut self, key: Key, v: &CellValue, erred: bool) {
        if let Some(slot) = self.slot(&key) {
            *slot = Some((key, v.clone(), erred));
        }
    }
}

/// The months met, by the eight bytes of their `yyyy-mm-`: the day number of their first day
/// less one, and their length.
struct Months {
    slots: Vec<(u64, i64, i64)>,
}

impl Months {
    const SLOTS: usize = 256;

    fn new() -> Self {
        Self {
            slots: vec![(0, 0, 0); Self::SLOTS],
        }
    }

    /// The day number of the ISO date (`yyyy-mm-dd`) at the start of `b`.
    #[inline(always)]
    fn day(&mut self, b: &[u8]) -> Option<i64> {
        let month = *b.first_chunk::<8>()?;
        let key = u64::from_le_bytes(month);
        let (tens, units) = (b.get(8)?.wrapping_sub(b'0'), b.get(9)?.wrapping_sub(b'0'));
        if tens > 9 || units > 9 {
            return None;
        }
        let day = i64::from(tens) * 10 + i64::from(units);
        let slot = (key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 56) as usize;
        let slot = self.slots.get_mut(slot)?;
        if slot.0 != key {
            let [y0, y1, y2, y3, _, m0, m1, _] = month;
            let first = cv::fast_iso_day(
                std::str::from_utf8(&[y0, y1, y2, y3, b'-', m0, m1, b'-', b'0', b'1']).ok()?,
            )?;
            // a separator other than `-` is not an ISO date
            if month.get(4) != Some(&b'-') || month.get(7) != Some(&b'-') {
                return None;
            }
            let number = |d: &[u8]| d.iter().fold(0i64, |n, c| n * 10 + i64::from(c - b'0'));
            let length =
                bicraft_locale::calendar::days_in_month(number(&[y0, y1, y2, y3]), number(&[m0, m1]));
            *slot = (key, first - 1, length);
        }
        (1..=slot.2).contains(&day).then_some(slot.1 + day)
    }
}

fn blank_values(data_type: DataType, packed: bool) -> Values {
    let (values, blank) = (Vec::new(), Vec::new());
    match data_type {
        DataType::Int64 => Values::Int { values, blank },
        DataType::Decimal => Values::Decimal { values, blank },
        DataType::Double => Values::Real {
            values: Vec::new(),
            blank,
        },
        DataType::DateTime => Values::DateTime {
            values: Vec::new(),
            blank,
        },
        DataType::String if packed => Values::Texts(TextRows::default()),
        DataType::Boolean if packed => Values::Coded(CodedColumn::default()),
        _ => Values::Cells(Vec::new()),
    }
}

/// A column while it is read. The blank flags of a number column stop at its last blank row until
/// [`Column::finish`].
pub(super) struct Column {
    pub(super) values: Values,
}

impl Column {
    /// An empty column of type `data_type`; `packed`: texts are kept as distinct values and codes.
    pub(super) fn new(data_type: DataType, packed: bool) -> Self {
        Self {
            values: blank_values(data_type, packed),
        }
    }

    /// Adds a blank to a number column.
    fn number_blank<T: Default>(values: &mut Vec<T>, blank: &mut Vec<bool>) {
        blank.resize(values.len(), false);
        blank.push(true);
        values.push(T::default());
    }

    pub(super) fn push(&mut self, v: CellValue) {
        match (&mut self.values, v) {
            (Values::Int { values, .. }, CellValue::Int(v)) => values.push(v),
            (Values::Decimal { values, .. }, CellValue::Decimal(v)) => values.push(v),
            (Values::Real { values, .. }, CellValue::Real(v)) => values.push(v),
            (Values::DateTime { values, .. }, CellValue::DateTime(v)) => values.push(v),
            (Values::Int { values, blank } | Values::Decimal { values, blank }, CellValue::Null) => {
                Self::number_blank(values, blank);
            }
            (Values::Real { values, blank } | Values::DateTime { values, blank }, CellValue::Null) => {
                Self::number_blank(values, blank);
            }
            (Values::Texts(_), CellValue::Text(t)) => self.push_text(&t),
            (Values::Texts(rows), CellValue::Null) => rows.push_blank(),
            (Values::Coded(c), v @ (CellValue::Bool(_) | CellValue::Null)) => {
                if c.push(v.clone()).is_err() {
                    self.spill();
                    self.push(v);
                }
            }
            (Values::Cells(cells), v) => cells.push(v),
            // a value of another type than its column's: one cell per row
            (_, v) => {
                self.spill();
                self.push(v);
            }
        }
    }

    #[inline]
    pub(super) fn push_text(&mut self, t: &str) {
        match &mut self.values {
            Values::Texts(rows) => {
                // texts of 4 GiB in all: one text per row
                if !rows.push(t) {
                    self.spill();
                    self.push_text(t);
                }
            }
            Values::Cells(cells) => cells.push(CellValue::Text(t.to_string())),
            _ => self.push(CellValue::Text(t.to_string())),
        }
    }

    /// Turned into one cell per row.
    pub(super) fn spill(&mut self) {
        self.finish();
        let values = std::mem::replace(&mut self.values, Values::Cells(Vec::new()));
        self.values = Values::Cells(values.into_cells());
    }

    /// Pads the blank flags to the rows.
    pub(super) fn finish(&mut self) {
        let (rows, blank) = match &mut self.values {
            Values::Int { values, blank } | Values::Decimal { values, blank } => (values.len(), blank),
            Values::Real { values, blank } | Values::DateTime { values, blank } => (values.len(), blank),
            Values::Cells(_) | Values::Coded(_) | Values::Indexed(_) | Values::Texts(_) | Values::Kept(_) => {
                return;
            }
        };
        if !blank.is_empty() {
            blank.resize(rows, false);
        }
    }

    pub(super) fn reserve(&mut self, rows: usize) {
        match &mut self.values {
            Values::Int { values, .. } | Values::Decimal { values, .. } => values.reserve_exact(rows),
            Values::Real { values, .. } | Values::DateTime { values, .. } => values.reserve_exact(rows),
            Values::Cells(cells) => cells.reserve_exact(rows),
            Values::Texts(texts) => texts.reserve(rows),
            Values::Coded(_) | Values::Indexed(_) | Values::Kept(_) => {}
        }
    }

    /// The bytes of its texts (those of packed ones once each).
    fn text_bytes(&self) -> usize {
        let texts = match &self.values {
            Values::Cells(cells) => cells.as_slice(),
            Values::Texts(t) => return t.text_bytes() + t.texts().len() * csvscan::TEXT_OVERHEAD,
            _ => return 0,
        };
        texts
            .iter()
            .map(|v| match v {
                CellValue::Text(t) => t.len() + csvscan::TEXT_OVERHEAD,
                _ => 0,
            })
            .sum()
    }
}

/// What a field read in place was.
enum Field {
    /// Pushed; the next byte is at this offset.
    At(usize),
    /// Pushed as the blank of an error value; the next byte is at this offset.
    Erred(usize),
    /// Not read, nothing pushed: the tokenizer's.
    Scan,
}

/// Records read before their count in the block is estimated.
const SAMPLE: usize = 256;

impl Shape<'_> {
    /// The value of the field `s` of the column `i`, of type `spec`.
    fn convert(
        &self,
        s: &str,
        (i, spec): (usize, &Spec),
        memo: &mut Memo,
        erred: &mut bool,
    ) -> Result<CellValue, CellErr> {
        if let Some(edits) = self.edits.get(i).filter(|e| !e.is_empty()) {
            return match edited(s, edits) {
                Some(s) => self.converted(&s, (i, spec), memo, erred),
                None => Ok(CellValue::Null),
            };
        }
        self.converted(s, (i, spec), memo, erred)
    }

    /// Notes the number `s` of the column `i` when its type step changes it.
    #[inline]
    fn note_changed(&self, s: &str, i: usize) {
        convert::note_text(self.losing.get(i).and_then(Option::as_ref), s, self.culture);
    }

    /// Notes the `n` bytes at the start of `b`, read in place as a value of the column `i`, when they are a code whose
    /// zeros in front are lost.
    #[inline(always)]
    fn note_zeros(&self, b: &[u8], n: usize, i: usize) {
        if let [b'0', b'0'..=b'9', ..] = b
            && let Some(Some(l)) = self.losing.get(i)
        {
            l.note_zeros(b.get(..n).unwrap_or_default());
        }
    }

    #[inline]
    fn converted(
        &self,
        s: &str,
        (i, spec): (usize, &Spec),
        memo: &mut Memo,
        erred: &mut bool,
    ) -> Result<CellValue, CellErr> {
        if let Some(v) = plain(s, spec, self.culture) {
            self.note_changed(s, i);
            return Ok(v);
        }
        let key = if memo.is_given_up() { None } else { Memo::key(s) };
        if let Some((v, blank)) = key.as_ref().and_then(|key| memo.get(key)) {
            *erred = blank;
            return Ok(v);
        }
        let v = general(s, spec, self.culture, self.nulls, erred)?;
        self.note_changed(s, i);
        if let Some(key) = key {
            memo.keep(key, &v, *erred);
        }
        Ok(v)
    }

    /// The delimiter when fields can be read in place: one byte no number or date holds, but the point or
    /// comma before a fraction of a second ([`Shape::direct`] minds those), and no cap a plain number could
    /// be over.
    fn direct_delim(&self) -> Option<u8> {
        let [d] = self.dialect.delim else { return None };
        let held = d.is_ascii_digit() || matches!(d, b'-' | b':') || Some(*d) == self.sep;
        (!held && self.dialect.max_cell >= 2 * DIRECT).then_some(*d)
    }

    /// Reads a number, an ISO date or a truth value at the start of `b` into its column when `ends` says
    /// that the field ends after it; its length. `b` goes on after the field: nothing past a `delim` is
    /// read.
    #[inline(always)]
    fn direct(
        &self,
        b: &[u8],
        delim: u8,
        ends: impl Fn(usize) -> bool,
        (column, spec): (&mut Column, &Spec),
        months: &mut Months,
    ) -> Option<usize> {
        // letters and `+` are read only where none ends the field
        let words = !(delim.is_ascii_alphabetic() || delim == b'+');
        match (spec.fast, &mut column.values) {
            (Fast::Int, Values::Int { values, .. }) => {
                let whole = |read: Option<(i64, usize)>| read.filter(|(_, n)| ends(*n));
                let (v, n) = whole(int(b)).or_else(|| whole(long_int(b)))?;
                values.push(v);
                Some(n)
            }
            (Fast::Number, Values::Real { values, .. }) => {
                let sep = self.sep?;
                let whole = |read: Option<(f64, usize)>| read.filter(|(_, n)| ends(*n));
                let long = || words.then(|| long_real(b, sep)).flatten();
                let (v, n) = whole(real(b, sep)).or_else(|| whole(long()))?;
                values.push(v);
                Some(n)
            }
            (Fast::Date, Values::DateTime { values, .. }) => {
                let day = months.day(b)?;
                if ends(10) {
                    let alone = written::Moment {
                        day,
                        time: None,
                        offset: None,
                    };
                    values.push(spec.serial(&alone)?);
                    return Some(10);
                }
                let [b'T' | b' ', after @ ..] = b.get(10..)? else {
                    return None;
                };
                let (time, rest) = written::clock(after, Some(delim))?;
                let n = b.len() - rest.len();
                let (offset, n) = match rest {
                    [b'Z', ..] if words => (Some(0), n + 1),
                    _ => (None, n),
                };
                let timed = written::Moment {
                    day,
                    time: Some(time),
                    offset,
                };
                (n <= DIRECT && ends(n)).then_some(())?;
                values.push(spec.serial(&timed)?);
                Some(n)
            }
            (Fast::Currency, Values::Decimal { values, .. }) => {
                let (v, n) = amount(b, self.sep?)?;
                ends(n).then(|| values.push(v))?;
                Some(n)
            }
            (Fast::Logical, Values::Coded(_)) if words => {
                let word = |w: &[u8]| b.get(..w.len()).is_some_and(|b| b.eq_ignore_ascii_case(w));
                let (v, n) = if word(b"true") { (true, 4) } else { (false, 5) };
                ((v || word(b"false")) && ends(n)).then_some(())?;
                column.push(CellValue::Bool(v));
                Some(n)
            }
            _ => None,
        }
    }

    /// Reads the field at `at` into its column.
    #[inline(always)]
    fn field(
        &self,
        text: &str,
        at: usize,
        delim: u8,
        (i, column, spec): (usize, &mut Column, &Spec),
        months: &mut Months,
        memo: &mut Memo,
    ) -> Field {
        let b = text.as_bytes();
        let Some(rest) = b.get(at..) else {
            return Field::Scan;
        };
        let ends = |n: usize| matches!(rest.get(n), Some(&c) if c == delim || c == b'\n' || c == b'\r');
        // nothing between two delimiters: a blank, but for a text (as `plain` has it)
        if ends(0)
            && !matches!(spec.fast, Fast::Text | Fast::General | Fast::Skip)
            && convert::empty_is_null(spec.kind())
        {
            column.push(CellValue::Null);
            return Field::At(at);
        }
        // the field's text: up to the closing quote, or to the delimiter or the line's end
        let (from, to, next) = if let [b'"', inside @ ..] = rest {
            let closed = |n: usize| inside.get(n) == Some(&b'"') && ends(n + 2);
            if let Some(n) = self.direct(inside, delim, closed, (column, spec), months) {
                self.note_zeros(inside, n, i);
                return Field::At(at + n + 2);
            }
            let mut close = at + 1;
            loop {
                close = field_end(b, close, b'"');
                match b.get(close) {
                    Some(b'"') => break,
                    // a line break inside the quotes
                    Some(_) if self.dialect.quoting == Quoting::MCsv => close += 1,
                    _ => return Field::Scan,
                }
            }
            if !ends(close + 1 - at) {
                return Field::Scan;
            }
            (at + 1, close, close + 1)
        } else {
            if let Some(n) = self.direct(rest, delim, ends, (column, spec), months) {
                self.note_zeros(rest, n, i);
                return Field::At(at + n);
            }
            let end = field_end(b, at, delim);
            (at, end, end)
        };
        if next >= b.len() || to - from > self.dialect.max_cell {
            return Field::Scan;
        }
        if spec.fast == Fast::Skip {
            return Field::At(next);
        }
        let Some(s) = text.get(from..to) else {
            return Field::Scan;
        };
        if spec.fast == Fast::Text {
            match self.edits.get(i).map(|edits| edited(s, edits)) {
                None => column.push_text(s),
                Some(Some(s)) => column.push_text(&s),
                Some(None) => column.push(CellValue::Null),
            }
            return Field::At(next);
        }
        let mut erred = false;
        match self.convert(s, (i, spec), memo, &mut erred) {
            Ok(v) => {
                column.push(v);
                if erred {
                    Field::Erred(next)
                } else {
                    Field::At(next)
                }
            }
            // reported with the record's number once the tokenizer has read it
            Err(_) => Field::Scan,
        }
    }

    /// At each column that is not kept, how many follow one another from it on.
    fn skips(&self) -> Vec<usize> {
        let mut run = 0;
        let mut runs: Vec<usize> = (self.specs.iter().rev())
            .map(|spec| {
                run = if spec.fast == Fast::Skip { run + 1 } else { 0 };
                run
            })
            .collect();
        runs.reverse();
        runs
    }

    /// What `all` holds, one for each column of the file, for the columns kept.
    fn kept<T: Default>(&self, all: &mut [T]) -> Vec<T> {
        let at = self.kept.iter();
        at.filter_map(|at| all.get_mut(*at).map(std::mem::take)).collect()
    }

    /// Reads the records of `text`, which starts at a record; `eof`: nothing follows it. Returns
    /// the columns, where the first record not read starts, and why the reading stopped.
    pub(super) fn read(&self, text: &str, eof: bool) -> (Part, usize, Stop) {
        let width = self.specs.len();
        let mut cols: Vec<Column> = self
            .specs
            .iter()
            .map(|s| Column::new(s.declared, self.packed))
            .collect();
        let mut part = Part {
            cols: Vec::new(),
            records: 0,
            errors: vec![0; width],
            cell_errs: vec![None; width],
            coerce_errs: vec![None; width],
            fallback: false,
            text_bytes: 0,
        };
        let b = text.as_bytes();
        let delim = self.direct_delim();
        let mut months = Months::new();
        let skips = self.skips();
        let mut memos: Vec<Memo> = self.specs.iter().map(|_| Memo::default()).collect();
        let mut rec = Rec::new();
        // the columns whose value in the record being read is an error loaded as a blank
        let mut erred: Vec<usize> = Vec::new();
        let mut pos = 0usize;
        let stop = loop {
            if part.records == SAMPLE {
                let left = text.len().saturating_sub(pos) as f64;
                let more = (left * SAMPLE as f64 / pos.max(1) as f64 * 1.02) as usize + 64;
                // a record takes a byte at least
                let more = more.min(text.len());
                cols.iter_mut().for_each(|c| c.reserve(more));
            }
            let mut read = 0usize;
            let mut next = None;
            if let Some(delim) = delim {
                let mut at = pos;
                let mut columns = cols.iter_mut().zip(&self.specs).zip(&mut memos).enumerate();
                while let Some((i, ((column, spec), memo))) = columns.next() {
                    // columns that are not kept, all at once
                    let mut columns_read = 1;
                    let fields = skips.get(i).copied().unwrap_or(0);
                    let rest = i + fields == width;
                    if spec.fast == Fast::Skip
                        && !(rest && self.extra_error)
                        && let Some(end) = past(b, at, delim, fields, rest)
                        && end - at <= self.dialect.max_cell
                    {
                        at = end;
                        columns_read = fields;
                        if fields > 1 {
                            columns.nth(fields - 2);
                        }
                    } else {
                        match self.field(text, at, delim, (i, column, spec), &mut months, memo) {
                            Field::At(end) => at = end,
                            Field::Erred(end) => {
                                erred.push(i);
                                at = end;
                            }
                            Field::Scan => break,
                        }
                    }
                    read = i + columns_read;
                    let last = read == width;
                    match b.get(at) {
                        Some(&c) if c == delim && !last => at += 1,
                        Some(b'\n') if last => next = Some(at + 1),
                        // a CR at the end of the block may start a CR LF
                        Some(b'\r') if last => {
                            next = match b.get(at + 1) {
                                Some(b'\n') => Some(at + 2),
                                Some(_) => Some(at + 1),
                                None => None,
                            }
                        }
                        _ => break,
                    }
                }
            }
            if let Some(next) = next {
                part.records += 1;
                for i in erred.drain(..) {
                    if let Some(e) = part.errors.get_mut(i) {
                        *e += 1;
                    }
                }
                pos = next;
                continue;
            }
            // the tokenizer reads the record: the fields already pushed are its first ones
            let end = match csvscan::scan(text, pos, eof, &self.dialect, width, &mut rec) {
                Scan::Record(end) => end,
                stopped => {
                    cols.iter_mut()
                        .take(read)
                        .for_each(|c| c.values.truncate(part.records));
                    break match stopped {
                        Scan::Incomplete => Stop::Incomplete,
                        Scan::Bad(p) => Stop::Bad(p),
                        _ => Stop::End,
                    };
                }
            };
            if self.extra_error && rec.count() > width {
                part.fallback = true;
                break Stop::Halt;
            }
            part.records += 1;
            for i in erred.drain(..) {
                if let Some(e) = part.errors.get_mut(i) {
                    *e += 1;
                }
            }
            let columns = cols.iter_mut().zip(&self.specs).zip(&mut memos);
            for (i, ((column, spec), memo)) in columns.enumerate().skip(read) {
                if spec.fast == Fast::Skip {
                    continue;
                }
                let s = rec.field(text, i).map_or("", |f| f.0);
                let mut erred = false;
                let (errs, message) = match self.convert(s, (i, spec), memo, &mut erred) {
                    Ok(v) => {
                        if erred && let Some(e) = part.errors.get_mut(i) {
                            *e += 1;
                        }
                        column.push(v);
                        continue;
                    }
                    Err(CellErr::Fatal) => {
                        part.fallback = true;
                        break;
                    }
                    Err(CellErr::Cell(m)) => (&mut part.cell_errs, m),
                    Err(CellErr::Coerce(m)) => (&mut part.coerce_errs, m),
                };
                if let Some(e @ None) = errs.get_mut(i) {
                    *e = Some((part.records, message));
                }
                column.push(CellValue::Null);
            }
            if part.fallback {
                break Stop::Halt;
            }
            pos = end;
        };
        part.text_bytes = cols.iter().map(Column::text_bytes).sum();
        part.errors = self.kept(&mut part.errors);
        part.cell_errs = self.kept(&mut part.cell_errs);
        part.coerce_errs = self.kept(&mut part.coerce_errs);
        let mut cols: Vec<Option<Column>> = cols.into_iter().map(Some).collect();
        part.cols = self
            .kept(&mut cols)
            .into_iter()
            .flatten()
            .map(|mut c| {
                c.finish();
                if self.packed {
                    c.values
                } else {
                    Values::Cells(c.values.into_cells())
                }
            })
            .collect();
        (part, pos, stop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A memo gives back what was kept for the same text, never for one that only looks like it, and is
    /// given up when texts do not come back.
    #[test]
    fn a_memo_answers_for_the_same_text_only() {
        let mut memo = Memo::default();
        let texts: Vec<String> = (0..200)
            .flat_map(|i| {
                let long = "x".repeat(i % 25);
                [
                    format!("{i}-Jan"),
                    format!("{i}-Jan\0"),
                    long.clone(),
                    format!("{long}\0\0"),
                ]
            })
            .collect();
        let mut found = 0;
        for round in 0..20 {
            for (i, s) in texts.iter().enumerate() {
                let Some(key) = Memo::key(s) else {
                    assert!(s.len() > 24);
                    continue;
                };
                let first = texts.iter().position(|t| t == s).unwrap_or(i) as i64;
                let kept = (CellValue::Int(first), first % 2 == 0);
                match memo.get(&key) {
                    Some(got) => {
                        assert_eq!(got, kept, "{s:?} in round {round}");
                        found += 1;
                    }
                    None => memo.keep(key, &kept.0, kept.1),
                }
            }
        }
        assert!(found > 10 * texts.len(), "{found}");
        assert!(!memo.is_given_up());
        for i in 0..4 * Memo::MOST {
            let key = Memo::key(&i.to_string()).unwrap();
            assert_eq!(memo.get(&key), None);
            memo.keep(key, &CellValue::Null, true);
        }
        assert!(memo.is_given_up() && memo.slots.len() <= Memo::MOST);
    }

    /// Fields passed over end where they do read one by one, unless a quote or a line break is met.
    #[test]
    fn fields_passed_over_end_where_they_do_one_by_one() {
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut below = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            ((seed >> 20) % n as u64) as usize
        };
        let (mut found, mut refused) = (0, 0);
        for _ in 0..50_000 {
            // bytes that differ from the marks by one bit or by one among them
            let marks = [
                ";", ";", ";", ":", "<", "é", "\u{bb}", " ", "12", "text", "\n", "\r", "\"",
            ];
            let most = [10, marks.len()][below(2)];
            let line: String = (0..below(40)).map(|_| marks[below(most)]).collect();
            let b = [line.as_bytes(), &[b'x'; 8]].concat();
            let (at, fields) = (below(line.len() + 1), 1 + below(6));
            let stop = b[at..]
                .iter()
                .position(|c| matches!(c, b'\n' | b'\r' | b'"'))
                .map(|n| at + n);
            let ends = (at..b.len()).filter(|i| b[*i] == b';');
            let nth = ends
                .clone()
                .nth(fields - 1)
                .filter(|end| stop.is_none_or(|stop| *end < stop));
            let line_end = stop.filter(|stop| b[*stop] != b'"');
            // (the last seven bytes are not looked at)
            let seen = |end: Option<usize>| end.filter(|end| *end < at + (b.len() - at) / 8 * 8);
            assert_eq!(
                past(&b, at, b';', fields, false),
                seen(nth),
                "{line:?} from {at}, {fields}"
            );
            assert_eq!(
                past(&b, at, b';', fields, true),
                seen(line_end),
                "{line:?} from {at}"
            );
            found += usize::from(nth.is_some());
            refused += usize::from(nth.is_none() && stop.is_some());
        }
        assert!(found > 5_000 && refused > 5_000, "{found} {refused}");
    }

    /// The double nearest to a quotient of whole numbers is the one parsing its digits gives, halfway ones
    /// included.
    #[test]
    fn the_nearest_double_is_the_one_parsing_gives() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let (mut read, mut half) = (0, 0);
        for round in 0..400_000u64 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let m = 1 + (seed >> 3) as usize % 18;
            // any digits, those of a double, and those halfway between two
            let w = match round % 3 {
                0 => seed >> (seed % 14),
                1 => ((seed >> 11) as f64 / 1e3 * POW10_19[m] as f64) as u64,
                _ => {
                    // an odd number of 54 bits over a power of two, written in full
                    let k = m.min(4);
                    half += 1;
                    ((seed >> 14) | 1 | 1 << 49) * 5u64.pow(k as u32)
                }
            };
            let m = if round % 3 == 2 { m.min(4) } else { m };
            let Some(x) = nearest(w, m) else { continue };
            let digits = format!("{w:020}");
            let (whole, rest) = digits.split_at(20 - m);
            let want: f64 = format!("{whole}.{rest}").parse().unwrap();
            assert_eq!(x.to_bits(), want.to_bits(), "{w} / 10^{m}");
            read += 1;
        }
        assert!(read > 300_000 && half > 100_000, "{read}");
        // halfway between two: the even one
        let even = ((1u64 << 52) + 2) as f64;
        assert_eq!(nearest(((1 << 53) + 3) * 5, 1), Some(even));
        assert_eq!(nearest(((1 << 53) + 5) * 5, 1), Some(even));
    }

    /// Every number and date read in place is the one the general forms read in the same bytes,
    /// doubles bit for bit: digits of every length, both separators, bytes next to the digits in
    /// ASCII, every day of a few years and days that do not exist.
    #[test]
    fn forms_read_in_place_are_the_general_ones() {
        let mut seed = 0xD1B5_4A32_D192_ED03u64;
        let mut below = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            ((seed >> 20) % n as u64) as usize
        };
        let mut months = Months::new();
        let mut buf = String::new();
        let mut read = [0usize; 4];
        for _ in 0..200_000 {
            let mut s = String::from(if below(3) == 0 { "-" } else { "" });
            let (n, m) = (below(21), below(18));
            s.extend((0..n).map(|_| char::from(b'0' + below(10) as u8)));
            if below(3) > 0 {
                s.push([',', '.'][below(2)]);
                s.extend((0..m).map(|_| char::from(b'0' + below(10) as u8)));
            }
            if below(8) == 0 {
                s.push(['/', ':', '-', 'e', ' ', '.'][below(6)]);
            }
            if below(4) == 0 {
                s = format!("{:04}-{:02}-{:02}", 1896 + below(210), below(14), below(33));
            }
            let end = s.len();
            // the bytes of the next fields
            s.push_str(";1234567,89.0-12;12345678901234567");
            let b = s.as_bytes();
            if let Some((v, n)) = int(b) {
                assert_eq!(cv::fast_int(&s[..n]), Some(v), "{s}");
                read[0] += usize::from(n == end);
            }
            for sep in *b",." {
                if let Some((v, n)) = amount(b, sep) {
                    assert_eq!(cv::fast_fixed(&s[..n], sep), Some(v), "{s}");
                    read[1] += usize::from(n == end);
                }
                if let Some((v, n)) = real(b, sep) {
                    let text = cv::fast_plain_number(&s[..n], sep, &mut buf).unwrap();
                    assert_eq!(text.parse::<f64>().unwrap().to_bits(), v.to_bits(), "{s}");
                    read[2] += usize::from(n == end);
                }
            }
            let day = months.day(b);
            assert_eq!(day, cv::fast_iso_day(s.get(..10).unwrap()), "{s}");
            read[3] += usize::from(day.is_some());
        }
        assert!(read.iter().all(|n| *n > 10_000), "{read:?}");
    }
}
