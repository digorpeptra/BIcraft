//! The records of a block of CSV text typed straight into packed columns, for `fastcsv.rs`.
//!
//! Role: parse csv (fast-path)
//!
//! A record is read once, field after field, from its bytes: a whole number, an amount, a number
//! or an ISO date is computed eight bytes at a time as its digits are recognised, with no slice
//! or text made of the field first, and pushed as a machine number. These direct forms are the
//! ones `value::fast_int`, `fast_fixed`, `fast_plain_number` and `fast_iso_day` accept, with the
//! same values. Any other unquoted field goes through [`Shape::convert`], the evaluator's own
//! conversion; a record with a quote it cannot take in one pass, too few or too many fields, or an
//! end this block does not hold is read again by [`csvscan::scan`], which has the last word on
//! where fields and records end.

use super::convert::CultureInfo;
use super::fastcsv::{CellErr, Fast, Spec, convert_cell};
use crate::csvscan::{self, Dialect, Quoting, Rec, Scan, Stop};
use crate::value as cv;
use crate::{CellValue, DataType, Values};
use bicraft_vertipaq::CodedColumn;

/// What the records of a file are read into.
pub(super) struct Shape<'p> {
    pub(super) dialect: Dialect<'p>,
    pub(super) specs: Vec<Spec>,
    pub(super) culture: &'p CultureInfo,
    /// The culture's decimal separator, when it is one ASCII byte.
    pub(super) sep: Option<u8>,
    /// A value that does not convert is loaded as a blank.
    pub(super) nulls: bool,
    /// A record wider than the table is the evaluator's to report.
    pub(super) extra_error: bool,
    /// Columns are packed; else one cell per row.
    pub(super) packed: bool,
}

/// The columns read from one block of text.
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

const LOW: u64 = 0x0101_0101_0101_0101;
const HIGH: u64 = 0x8080_8080_8080_8080;

/// The high bit of each byte of `w` equal to `c`, exact up to and including the first such byte.
#[inline(always)]
fn equal(w: u64, c: u8) -> u64 {
    let x = w ^ LOW.wrapping_mul(u64::from(c));
    x.wrapping_sub(LOW) & !x & HIGH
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

/// A number of at most 15 digits at the start of `b` and its length. Its digits and the power of
/// ten are both exact doubles, so their quotient is the double nearest to the text's value: the
/// one parsing the text gives.
#[inline(always)]
fn real(b: &[u8], sep: u8) -> Option<(f64, usize)> {
    let (neg, (v, n), (f, m), end) = parts(b, sep)?;
    if n + m > 15 {
        return None;
    }
    let scale = *POW10_F.get(m)?;
    // `m` is at most 14 here, and `v` has at most 15 − m digits
    let whole = v * pow10(m.min(8)) * pow10(m.saturating_sub(8)) + f;
    let x = whole as f64 / scale;
    Some((if neg { -x } else { x }, end))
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

/// From this many rows on, a text column with more distinct values than half its rows is kept one
/// text per row.
const MANY_ROWS: usize = if cfg!(test) { 4 } else { 4096 };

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
        DataType::String | DataType::Boolean if packed => Values::Coded(CodedColumn::default()),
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
            (Values::Coded(_), CellValue::Text(t)) => self.push_text(&t),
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
            Values::Coded(c) => {
                let many = c.len() >= MANY_ROWS && c.distinct().len() > c.len() / 2;
                // more distinct values than a column holds: one text per row too
                if !many && c.push_str(t).is_ok() {
                    return;
                }
                self.spill();
                self.push_text(t);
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
            Values::Cells(_) | Values::Coded(_) => return,
        };
        if !blank.is_empty() {
            blank.resize(rows, false);
        }
    }

    fn reserve(&mut self, rows: usize) {
        match &mut self.values {
            Values::Int { values, .. } | Values::Decimal { values, .. } => values.reserve_exact(rows),
            Values::Real { values, .. } | Values::DateTime { values, .. } => values.reserve_exact(rows),
            Values::Cells(cells) => cells.reserve_exact(rows),
            Values::Coded(_) => {}
        }
    }

    /// The bytes of its texts (a coded column's once each).
    fn text_bytes(&self) -> usize {
        let texts = match &self.values {
            Values::Cells(cells) => cells.as_slice(),
            Values::Coded(c) => c.distinct(),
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
    fn convert(
        &self,
        s: &str,
        spec: &Spec,
        buf: &mut String,
        erred: &mut bool,
    ) -> Result<CellValue, CellErr> {
        convert_cell(s, spec, self.culture, (self.sep, self.nulls), buf, erred)
    }

    /// The delimiter when fields can be read in place: one byte no number or date holds, and no
    /// cap a plain number could be over.
    fn direct_delim(&self) -> Option<u8> {
        let [d] = self.dialect.delim else { return None };
        let part_of_a_number = d.is_ascii_digit() || *d == b'-' || Some(*d) == self.sep;
        (!part_of_a_number && self.dialect.max_cell >= 64).then_some(*d)
    }

    /// Reads the field at `at` into its column.
    #[inline(always)]
    fn field(
        &self,
        text: &str,
        at: usize,
        delim: u8,
        (column, spec): (&mut Column, &Spec),
        months: &mut Months,
        buf: &mut String,
    ) -> Field {
        let b = text.as_bytes();
        let Some(rest) = b.get(at..) else {
            return Field::Scan;
        };
        let ends = |n: usize| matches!(rest.get(n), Some(&c) if c == delim || c == b'\n' || c == b'\r');
        match (spec.fast, &mut column.values) {
            (Fast::Int, Values::Int { values, .. }) => {
                if let Some((v, n)) = int(rest)
                    && ends(n)
                {
                    values.push(v);
                    return Field::At(at + n);
                }
            }
            (Fast::Number, Values::Real { values, .. }) => {
                if let Some((v, n)) = self.sep.and_then(|sep| real(rest, sep))
                    && ends(n)
                {
                    values.push(v);
                    return Field::At(at + n);
                }
            }
            (Fast::Date, Values::DateTime { values, .. }) => {
                if ends(10)
                    && let Some(d) = months.day(rest)
                {
                    values.push(d as f64);
                    return Field::At(at + 10);
                }
            }
            (Fast::Currency, Values::Decimal { values, .. }) => {
                if let Some((v, n)) = self.sep.and_then(|sep| amount(rest, sep))
                    && ends(n)
                {
                    values.push(v);
                    return Field::At(at + n);
                }
            }
            _ => {}
        }
        // the field's text: up to the closing quote, or to the delimiter or the line's end
        let (from, to, next) = if rest.first() == Some(&b'"') {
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
            let end = field_end(b, at, delim);
            (at, end, end)
        };
        if next >= b.len() || to - from > self.dialect.max_cell {
            return Field::Scan;
        }
        let Some(s) = text.get(from..to) else {
            return Field::Scan;
        };
        if spec.fast == Fast::Text {
            column.push_text(s);
            return Field::At(next);
        }
        let mut erred = false;
        match self.convert(s, spec, buf, &mut erred) {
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
        let mut buf = String::new();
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
                for (i, column) in cols.iter_mut().zip(&self.specs).enumerate() {
                    match self.field(text, at, delim, column, &mut months, &mut buf) {
                        Field::At(end) => at = end,
                        Field::Erred(end) => {
                            erred.push(i);
                            at = end;
                        }
                        Field::Scan => break,
                    }
                    read = i + 1;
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
            for (i, (column, spec)) in cols.iter_mut().zip(&self.specs).enumerate().skip(read) {
                let s = rec.field(text, i).map_or("", |f| f.0);
                let mut erred = false;
                let (errs, message) = match self.convert(s, spec, &mut buf, &mut erred) {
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
        part.cols = cols
            .into_iter()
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
