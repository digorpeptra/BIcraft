//! Typed decoding of a column chunk (G136): a column's values in typed buffers and a validity
//! mask instead of one [`Value`] per cell, so a load converts them straight into its own
//! columns. Text is handed over as the dictionary decoded once and one code per row (a
//! dictionary-encoded chunk), or as the rows' bytes in one buffer with the start of each (plain
//! pages), never as a `String` per cell.
//!
//! The values are the [`Value`] decode's: the same conversions of the schema's leaf
//! ([`Conv`]), the same nulls, the same lossy replacement of text that is not UTF-8, and the
//! same text budget. [`ColumnValues::to_values`] gives the values back as [`Value`]s.
//!
//! Role: decode column

use std::sync::Arc;

use crate::column::{
    Conv, Leaf, TICKS_PER_MS, Target, decimal_bytes, half, int96, page_phys, time, to_ticks, uuid,
};
use crate::encoding::{self as enc, Cur, Phys, PhysType};
use crate::few::{self, Few, Kept, Of, Over, Raw, Wholes, each_width};
use crate::meta::Unit;
use crate::{Budget, Error, Result, Value};

fn bad(what: &str) -> Error {
    Error::Malformed(what.to_string())
}

/// Which rows hold a value; the others are blank. One bit per row, lowest bit of a word first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Validity {
    bits: Vec<u64>,
    rows: usize,
    nulls: usize,
}

impl Validity {
    /// Whether row `row` holds a value (false when there is no such row).
    pub fn is_valid(&self, row: usize) -> bool {
        if self.nulls == 0 {
            return row < self.rows;
        }
        row < self.rows && self.bits.get(row / 64).is_some_and(|w| w >> (row % 64) & 1 == 1)
    }

    /// The rows described.
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// How many of them are blank.
    pub fn nulls(&self) -> usize {
        self.nulls
    }

    /// Adds a row that holds a value, or a blank.
    fn push(&mut self, valid: bool) {
        if self.rows.is_multiple_of(64) {
            self.bits.push(0);
        }
        if valid {
            if let Some(w) = self.bits.get_mut(self.rows / 64) {
                *w |= 1u64 << (self.rows % 64);
            }
        } else {
            self.nulls = self.nulls.saturating_add(1);
        }
        self.rows = self.rows.saturating_add(1);
    }

    /// Adds `n` rows that hold a value.
    fn push_valid(&mut self, n: usize) {
        let mut left = n;
        while left > 0 && !self.rows.is_multiple_of(64) {
            self.push(true);
            left -= 1;
        }
        self.bits.resize(self.bits.len() + left / 64, u64::MAX);
        self.rows = self.rows.saturating_add(left / 64 * 64);
        for _ in 0..left % 64 {
            self.push(true);
        }
    }

    /// `rows` rows that all hold a value.
    fn all(rows: usize) -> Self {
        let mut valid = Self::default();
        valid.push_valid(rows);
        valid
    }

    /// Adds a page's rows: `n` that hold a value, or those `levels` describes.
    fn push_page(&mut self, levels: Option<&Self>, n: usize) {
        match levels {
            None => self.push_valid(n),
            Some(levels) => {
                let mut left = levels.rows;
                for word in &levels.bits {
                    self.push_bits(*word, left.min(64));
                    left = left.saturating_sub(64);
                }
            }
        }
    }

    /// Adds `n` rows (at most 64), those of the bits set of `word` holding a value; `word` has none past
    /// them.
    pub(crate) fn push_bits(&mut self, word: u64, n: usize) {
        if n == 0 {
            return;
        }
        let shift = self.rows % 64;
        if shift == 0 {
            self.bits.push(word);
        } else {
            if let Some(last) = self.bits.last_mut() {
                *last |= word << shift;
            }
            if shift + n > 64 {
                self.bits.push(word >> (64 - shift));
            }
        }
        self.rows = self.rows.saturating_add(n);
        self.nulls = self
            .nulls
            .saturating_add(n.saturating_sub(word.count_ones() as usize));
    }

    /// Whether each row holds a value.
    pub(crate) fn iter(&self) -> impl DoubleEndedIterator<Item = bool> + ExactSizeIterator {
        (0..self.rows).map(|row| self.bits.get(row / 64).is_some_and(|w| w >> (row % 64) & 1 == 1))
    }

    /// Whether each of the rows of a word holds a value, 64 rows a word, the lowest bit first; the last one
    /// may have fewer rows.
    pub fn words(&self) -> &[u64] {
        &self.bits
    }

    /// Forgets the first `rows` rows: how many of them held a value.
    fn skip(&mut self, rows: usize) -> usize {
        let left = self.rows.saturating_sub(rows);
        let held = self.rows.saturating_sub(self.nulls);
        if self.nulls == 0 {
            *self = Self::all(left);
        } else {
            let (first, shift) = (rows / 64, rows % 64);
            let word = |at: usize| self.bits.get(at).copied().unwrap_or(0);
            let mut kept = Self::default();
            for k in 0..left.div_ceil(64) {
                let n = left.saturating_sub(k * 64).min(64);
                let mut bits = word(first + k) >> shift;
                if shift > 0 {
                    bits |= word(first + k + 1) << (64 - shift);
                }
                if n < 64 {
                    bits &= (1 << n) - 1;
                }
                kept.push_bits(bits, n);
            }
            *self = kept;
        }
        held.saturating_sub(self.rows.saturating_sub(self.nulls))
    }

    /// Keeps the first `rows` rows.
    fn truncate(&mut self, rows: usize) {
        if rows >= self.rows {
            return;
        }
        if self.bits.is_empty() {
            self.rows = rows;
            return;
        }
        self.bits.truncate(rows.div_ceil(64));
        if let Some(last) = self.bits.last_mut() {
            let used = rows % 64;
            if used != 0 {
                *last &= (1u64 << used) - 1;
            }
        }
        let set: usize = self.bits.iter().map(|w| w.count_ones() as usize).sum();
        self.nulls = rows.saturating_sub(set);
        self.rows = rows;
    }
}

/// Texts one after the other in a buffer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Texts {
    text: String,
    /// Where each ends in `text`, after a 0 once there is one.
    ends: Vec<usize>,
}

impl Texts {
    /// How many there are.
    pub fn len(&self) -> usize {
        self.ends.len().saturating_sub(1)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The text at `place`.
    pub fn get(&self, place: usize) -> Option<&str> {
        let to = *self.ends.get(place.checked_add(1)?)?;
        self.text.get(*self.ends.get(place)?..to)
    }

    /// The length of the text at `place`, 0 when there is none.
    fn len_at(&self, place: usize) -> usize {
        self.size(place).unwrap_or(0)
    }

    /// The length of the text at `place`.
    #[inline(always)]
    fn size(&self, place: usize) -> Option<usize> {
        let to = *self.ends.get(place.checked_add(1)?)?;
        Some(to.saturating_sub(*self.ends.get(place)?))
    }

    /// Adds the text of `bytes`, what is not UTF-8 in it replaced ([`String::from_utf8_lossy`]).
    fn push(&mut self, bytes: &[u8]) {
        match std::str::from_utf8(bytes) {
            Ok(t) => self.text.push_str(t),
            Err(_) => self.text.push_str(&String::from_utf8_lossy(bytes)),
        }
        if self.ends.is_empty() {
            self.ends.push(0);
        }
        self.ends.push(self.text.len());
    }

    /// Adds the texts of a buffer, each between two of the `offsets` that follow one another.
    fn push_all(&mut self, offsets: &[u32], bytes: Vec<u8>) -> Result<()> {
        let whole = String::from_utf8(bytes);
        if let Ok(text) = &whole
            && offsets.iter().all(|at| text.is_char_boundary(*at as usize))
        {
            let base = self.text.len();
            self.text.push_str(text);
            if self.ends.is_empty() {
                self.ends.push(0);
            }
            let ends = offsets.iter().skip(1);
            self.ends
                .extend(ends.map(|end| base.saturating_add(*end as usize)));
            return Ok(());
        }
        let bytes = whole.map_or_else(std::string::FromUtf8Error::into_bytes, String::into_bytes);
        for place in 0..offsets.len().saturating_sub(1) {
            let value = plain_at(offsets, &bytes, place);
            self.push(value.ok_or_else(|| bad("a text value out of its buffer"))?);
        }
        Ok(())
    }
}

/// A text column's rows: a dictionary and one code per row, or the rows' bytes in one buffer.
#[derive(Debug, Clone, PartialEq)]
pub enum TextValues {
    /// A dictionary decoded once and one code per row into it; a blank row's code is 0.
    Dictionary {
        entries: Arc<Texts>,
        codes: Vec<u32>,
        valid: Validity,
    },
    /// The rows' bytes in one buffer: row `row` is
    /// `bytes[offsets[row]..offsets[row + 1]]`, an empty range for a blank row, and `offsets`
    /// has one more entry than there are rows. Text that is not UTF-8 is replaced as the decode
    /// makes a text of it ([`String::from_utf8_lossy`]).
    Plain {
        offsets: Vec<u32>,
        bytes: Vec<u8>,
        valid: Validity,
    },
    /// The texts of the rows that hold one, as the file's pages have them, in one buffer or, when the reader was told so, in
    /// several, one after the other. Only a reader given what marks texts has this form ([`crate::Reader::mark_texts`]);
    /// [`TextValues::without_gaps`] puts it in the one above.
    Pages { parts: Vec<TextPart>, valid: Validity },
    /// Rows of few texts, in few bytes, when the reader was told so ([`crate::Reader::mark_texts`]): `codes` has 0 for a blank row, else
    /// one more than the place in `used` of its text's own among `entries`; `used` has them in the order the rows first have them.
    Few {
        entries: Arc<Texts>,
        used: Vec<u32>,
        codes: Over,
        valid: Validity,
    },
}

/// Some texts of [`TextValues::Pages`]: each after [`GAP`] bytes that are no part of it, the first from `start` on, `ends` saying
/// where each ends in `bytes`. Those bytes are ASCII: a buffer whose texts are UTF-8 is UTF-8 whole, each text starting and ending
/// where a character does. `marks`: what the function given says of all of them, and maybe of texts of the same pages that are no
/// row's here.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TextPart {
    pub start: u32,
    pub ends: Vec<u32>,
    pub marks: u8,
    pub bytes: Vec<u8>,
}

/// What a reader says of the texts of each page ([`crate::Reader::mark_texts`]): marks, of which it keeps those that some page has.
/// It is given their bytes, each text after [`GAP`] spaces, and whether one of them ends with a space.
pub type Marks = fn(&[u8], bool) -> u8;

/// The bytes before each text of [`TextValues::Pages`]: where a page has its length.
pub const GAP: usize = 4;
/// What they are made once the length is read.
const GAP_BYTES: [u8; GAP] = [b' '; GAP];

/// The bytes of a page from which it is worth being a buffer of its own (few in tests).
const OWN: usize = if cfg!(test) { 64 } else { 1 << 17 };

/// The texts of [`TextValues::Pages`], one after the other: a buffer of them and an offset a row, the end
/// of a blank row's empty text being that of the one before it.
fn close_up(parts: &[TextPart], valid: &Validity) -> Result<(Vec<u32>, Vec<u8>)> {
    let outside = || bad("a text value out of its buffer");
    let mut offsets = Vec::with_capacity(valid.rows().saturating_add(1));
    offsets.push(0);
    let bytes = parts
        .iter()
        .map(|p| p.bytes.len().saturating_sub(p.ends.len().saturating_mul(GAP)));
    let mut out = Vec::with_capacity(bytes.fold(0, usize::saturating_add));
    let mut texts = parts.iter().flat_map(|p| {
        let starts = std::iter::once(&p.start).chain(&p.ends);
        let ends = starts.zip(&p.ends);
        ends.map(|(from, to)| p.bytes.get((*from as usize).saturating_add(GAP)..*to as usize))
    });
    for held in valid.iter() {
        if held {
            out.extend_from_slice(texts.next().flatten().ok_or_else(outside)?);
        }
        let end = u32::try_from(out.len());
        offsets.push(end.map_err(|_| bad("a column's text is over 4 GiB"))?);
    }
    Ok((offsets, out))
}

/// The places among the entries of a dictionary, 0 for a blank row, of rows given by `codes` among those `used`.
fn in_dictionary(used: &[u32], codes: &Over) -> Vec<u32> {
    let place = |code: usize| used.get(code.wrapping_sub(1)).copied().unwrap_or(0);
    each_width!(codes, codes => codes.iter().map(|code| place(code.wide() as usize)).collect())
}

impl TextValues {
    /// The same texts with none held as the pages have them ([`TextValues::Pages`]), nor in few bytes ([`TextValues::Few`]).
    pub fn without_gaps(self) -> Result<Self> {
        if let TextValues::Few {
            entries,
            used,
            codes,
            valid,
        } = self
        {
            let codes = in_dictionary(&used, &codes);
            return Ok(TextValues::Dictionary {
                entries,
                codes,
                valid,
            });
        }
        let TextValues::Pages { parts, valid } = self else {
            return Ok(self);
        };
        let (offsets, bytes) = close_up(&parts, &valid)?;
        Ok(TextValues::Plain {
            offsets,
            bytes,
            valid,
        })
    }

    /// The rows described.
    pub fn rows(&self) -> usize {
        self.validity().rows()
    }

    /// Which rows hold a value.
    pub fn validity(&self) -> &Validity {
        match self {
            TextValues::Dictionary { valid, .. }
            | TextValues::Plain { valid, .. }
            | TextValues::Few { valid, .. }
            | TextValues::Pages { valid, .. } => valid,
        }
    }
}

/// One column chunk's values in typed buffers, in the rows' order: the defined values are
/// compact (a blank row has none) and [`Validity`] says which rows they belong to.
#[derive(Debug, Clone, PartialEq)]
pub enum ColumnValues {
    /// Every row is blank (an `UNKNOWN` column).
    Null {
        rows: usize,
    },
    Bool {
        values: Vec<bool>,
        valid: Validity,
    },
    /// Integers as they are, an `INT32` read as unsigned included.
    Int {
        values: Vec<i64>,
        valid: Validity,
    },
    Double {
        values: Vec<f64>,
        valid: Validity,
    },
    /// An exact decimal, `unscaled / 10^scale`. A value of more than 128 bits is a double with
    /// its scale applied, given by row in `wide`.
    Decimal {
        unscaled: Vec<i128>,
        wide: Vec<(u32, f64)>,
        scale: u32,
        valid: Validity,
    },
    /// Days since 1970-01-01.
    Date {
        days: Vec<i32>,
        valid: Validity,
    },
    /// Ticks of 100 ns since midnight.
    Time {
        ticks: Vec<i64>,
        valid: Validity,
    },
    /// Ticks of 100 ns since 1970-01-01T00:00 (UTC for a timestamp adjusted to UTC).
    Timestamp {
        ticks: Vec<i64>,
        valid: Validity,
    },
    Text(TextValues),
    Bytes {
        values: Vec<Vec<u8>>,
        valid: Validity,
    },
    /// Rows given by their codes ([`crate::Reader::read_group_coded`] only): 0 for a blank row, else
    /// one more than the place of its value in `entries`, integers, doubles, decimals, dates or times
    /// without a blank, in the order the rows first use them (then any no row uses).
    Coded {
        entries: Box<ColumnValues>,
        codes: Over,
    },
    /// Numbers, days, moments or decimals in few bytes each, when the reader was told so ([`crate::Reader::keep_few`]).
    Few {
        numbers: Wholes,
        of: Of,
        valid: Validity,
    },
}

/// The value of each row that `codes` does not say is blank.
fn decoded<T: Copy>(entries: &[T], codes: &Over) -> Vec<T> {
    fn of<T: Copy, C: Code>(entries: &[T], codes: &[C]) -> Vec<T> {
        let entry = |code: &C| entries.get((code.wide() as usize).checked_sub(1)?).copied();
        codes.iter().filter_map(entry).collect()
    }
    each_width!(codes, codes => of(entries, codes))
}

/// The column of numbers given in few bytes, as it is without them.
fn in_full(numbers: &Wholes, of: Of, valid: Validity) -> ColumnValues {
    let whole = |n: i64| of.whole(n);
    match of {
        Of::Whole => ColumnValues::Int {
            values: numbers.map(whole),
            valid,
        },
        Of::Day => ColumnValues::Date {
            days: numbers.map(|n| n as i32),
            valid,
        },
        Of::Moment(_) => ColumnValues::Timestamp {
            ticks: numbers.map(whole),
            valid,
        },
        Of::Decimal { scale, times } => ColumnValues::Decimal {
            unscaled: numbers.map(|n| i128::from(of.whole(n))),
            wide: Vec::new(),
            scale: scale.saturating_sub(times.checked_ilog10().unwrap_or(0)),
            valid,
        },
        Of::Part(_) => ColumnValues::Double {
            values: numbers.map(|n| of.double(n)),
            valid,
        },
    }
}

impl ColumnValues {
    /// One value per row that holds one, of a column given by its codes or in few bytes; another column as it is.
    pub fn decode(self) -> ColumnValues {
        if let ColumnValues::Few { numbers, of, valid } = self {
            return in_full(&numbers, of, valid);
        }
        let ColumnValues::Coded { entries, codes } = self else {
            return self;
        };
        let mut valid = Validity::default();
        each_width!(&codes, codes => codes.iter().for_each(|code| valid.push(*code != 0)));
        match *entries {
            ColumnValues::Int { values, .. } => ColumnValues::Int {
                values: decoded(&values, &codes),
                valid,
            },
            ColumnValues::Double { values, .. } => ColumnValues::Double {
                values: decoded(&values, &codes),
                valid,
            },
            ColumnValues::Date { days, .. } => ColumnValues::Date {
                days: decoded(&days, &codes),
                valid,
            },
            ColumnValues::Time { ticks, .. } => ColumnValues::Time {
                ticks: decoded(&ticks, &codes),
                valid,
            },
            ColumnValues::Timestamp { ticks, .. } => ColumnValues::Timestamp {
                ticks: decoded(&ticks, &codes),
                valid,
            },
            ColumnValues::Decimal { unscaled, scale, .. } => ColumnValues::Decimal {
                unscaled: decoded(&unscaled, &codes),
                wide: Vec::new(),
                scale,
                valid,
            },
            // no other column is given by its codes
            other => other,
        }
    }

    /// The rows described.
    pub fn rows(&self) -> usize {
        match self {
            ColumnValues::Null { rows } => *rows,
            ColumnValues::Coded { codes, .. } => codes.len(),
            ColumnValues::Text(t) => t.rows(),
            ColumnValues::Bool { valid, .. }
            | ColumnValues::Int { valid, .. }
            | ColumnValues::Double { valid, .. }
            | ColumnValues::Decimal { valid, .. }
            | ColumnValues::Date { valid, .. }
            | ColumnValues::Time { valid, .. }
            | ColumnValues::Timestamp { valid, .. }
            | ColumnValues::Few { valid, .. }
            | ColumnValues::Bytes { valid, .. } => valid.rows(),
        }
    }

    /// How many rows are blank.
    pub fn nulls(&self) -> usize {
        match self {
            ColumnValues::Null { rows } => *rows,
            ColumnValues::Coded { codes, .. } => {
                each_width!(codes, codes => codes.iter().filter(|code| **code == 0).count())
            }
            ColumnValues::Text(t) => t.validity().nulls(),
            ColumnValues::Bool { valid, .. }
            | ColumnValues::Int { valid, .. }
            | ColumnValues::Double { valid, .. }
            | ColumnValues::Decimal { valid, .. }
            | ColumnValues::Date { valid, .. }
            | ColumnValues::Time { valid, .. }
            | ColumnValues::Timestamp { valid, .. }
            | ColumnValues::Few { valid, .. }
            | ColumnValues::Bytes { valid, .. } => valid.nulls(),
        }
    }

    /// The values as [`Value`]s, a blank row being [`Value::Null`].
    pub fn to_values(&self) -> Vec<Value> {
        let rows = self.rows();
        let mut out = Vec::with_capacity(rows);
        match self {
            ColumnValues::Null { .. } => out.resize(rows, Value::Null),
            ColumnValues::Coded { .. } | ColumnValues::Few { .. } => {
                return self.clone().decode().to_values();
            }
            ColumnValues::Bool { values, valid } => {
                for_each(values, valid, rows, |v| Value::Bool(*v), &mut out);
            }
            ColumnValues::Int { values, valid } => {
                for_each(values, valid, rows, |v| Value::Int(*v), &mut out);
            }
            ColumnValues::Double { values, valid } => {
                for_each(values, valid, rows, |v| Value::Double(*v), &mut out);
            }
            ColumnValues::Decimal {
                unscaled,
                wide,
                scale,
                valid,
            } => {
                for_each(
                    unscaled,
                    valid,
                    rows,
                    |v| Value::Decimal {
                        unscaled: *v,
                        scale: *scale,
                    },
                    &mut out,
                );
                for (row, x) in wide {
                    if let Some(slot) = out.get_mut(*row as usize) {
                        *slot = Value::Double(*x);
                    }
                }
            }
            ColumnValues::Date { days, valid } => {
                for_each(days, valid, rows, |v| Value::Date(*v), &mut out);
            }
            ColumnValues::Time { ticks, valid } => {
                for_each(ticks, valid, rows, |v| Value::Time(*v), &mut out);
            }
            ColumnValues::Timestamp { ticks, valid } => {
                for_each(ticks, valid, rows, |v| Value::Timestamp(*v), &mut out);
            }
            ColumnValues::Text(TextValues::Dictionary {
                entries,
                codes,
                valid,
            }) => {
                for row in 0..rows {
                    let text = if valid.is_valid(row) {
                        codes.get(row).and_then(|c| entries.get(*c as usize))
                    } else {
                        None
                    };
                    out.push(text.map_or(Value::Null, |s| Value::Text(s.to_string())));
                }
            }
            ColumnValues::Text(TextValues::Plain {
                offsets,
                bytes,
                valid,
            }) => {
                for row in 0..rows {
                    let text = valid
                        .is_valid(row)
                        .then(|| plain_at(offsets, bytes, row))
                        .flatten();
                    out.push(match text {
                        Some(b) => Value::Text(String::from_utf8_lossy(b).into_owned()),
                        None => Value::Null,
                    });
                }
            }
            ColumnValues::Text(pages @ (TextValues::Pages { .. } | TextValues::Few { .. })) => {
                return match pages.clone().without_gaps() {
                    Ok(texts) => ColumnValues::Text(texts).to_values(),
                    // (the decode makes none whose texts are out of their buffer)
                    Err(_) => vec![Value::Null; rows],
                };
            }
            ColumnValues::Bytes { values, valid } => {
                for_each(values, valid, rows, |v| Value::Bytes(v.clone()), &mut out);
            }
        }
        out
    }
}

/// `out` gets the compact `values` where `valid` says a row holds one and a blank elsewhere.
fn for_each<T>(
    values: &[T],
    valid: &Validity,
    rows: usize,
    value: impl Fn(&T) -> Value,
    out: &mut Vec<Value>,
) {
    let mut defined = values.iter();
    for row in 0..rows {
        if valid.is_valid(row) {
            out.push(match defined.next() {
                Some(v) => value(v),
                None => Value::Null,
            });
        } else {
            out.push(Value::Null);
        }
    }
}

/// Row `row` of a plain text buffer: the bytes the file holds for it.
pub fn plain_at<'a>(offsets: &[u32], bytes: &'a [u8], row: usize) -> Option<&'a [u8]> {
    let start = usize::try_from(*offsets.get(row)?).ok()?;
    let end = usize::try_from(*offsets.get(row.checked_add(1)?)?).ok()?;
    bytes.get(start..end)
}

/// A column chunk's dictionary: text entries, the column's own values where
/// each entry has one, or the physical values.
pub(crate) enum Dict {
    Text(Arc<Texts>),
    Ints(Vec<i64>),
    Doubles(Vec<f64>),
    Days(Vec<i32>),
    Decimals(Vec<i128>),
    Phys(Phys),
}

/// Rows reserved for a column at most before any is read (a file may announce more than it
/// holds).
const RESERVED: usize = 1 << 20;

/// The rows for each entry of a dictionary from which a column is given by its codes: what loads it looks an entry
/// up once or twice, and a row of a column of values once.
pub(crate) const ROWS_PER_ENTRY: usize = 4;

/// A text column's buffers while a chunk is decoded.
struct TextBuffers {
    /// The dictionary's entries, from the first page of indices on, then the plain values of the pages
    /// after it.
    entries: Option<Arc<Texts>>,
    /// One code per row (once there are entries).
    codes: Vec<u32>,
    /// The end of each plain value; the first entry is 0.
    offsets: Vec<u32>,
    bytes: Vec<u8>,
    /// The bytes plain pages may still bring, about.
    expected: usize,
    /// Every page so far was plain, and its texts are kept as they are in it ([`TextValues::Pages`]):
    /// `offsets` then has the end of each text, after a 0, and none for a blank row.
    gaps: bool,
    /// What is said of the texts kept so, and by what.
    marks: u8,
    marked: Option<Marks>,
    /// The rows are those of one page.
    sole: bool,
    /// The dictionary was given up for some of these rows: its texts are nearly all different, and those of the rows given
    /// by it are put one after the other as a plain page has them ([`TextBuffers::spread_codes`]).
    given_up: bool,
    /// The rows so far when their texts are few, all given by the dictionary, by their codes among the entries `used` ([`TextValues::Few`]); that
    /// is `entries`, and there is no other row.
    few: Option<Codes>,
    used: Vec<u32>,
    /// The texts may be in several buffers: those before the one being filled, and whether that is a page's own.
    several: bool,
    before: Vec<TextPart>,
    own: bool,
}

impl TextBuffers {
    fn new() -> Self {
        Self {
            entries: None,
            codes: Vec::new(),
            offsets: vec![0],
            bytes: Vec::new(),
            expected: 0,
            gaps: false,
            marks: 0,
            marked: None,
            sole: false,
            given_up: false,
            few: None,
            used: Vec::new(),
            several: false,
            before: Vec::new(),
            own: false,
        }
    }

    /// The rows, `rows` at most, are to go in few bytes, when none was read and the entries of `dictionary`, that gives all of them, are few.
    fn start_few(&mut self, dictionary: &Arc<Texts>, rows: usize) {
        let first = self.entries.is_none() && self.offsets.len() == 1 && self.before.is_empty();
        if first && self.several && !self.given_up && dictionary.len() <= rows / ROWS_PER_ENTRY {
            self.few = Some(Codes::new(dictionary.len(), rows.min(RESERVED)));
            self.entries = Some(Arc::clone(dictionary));
        }
    }

    /// Goes on with the rows' places among the entries.
    fn stop_few(&mut self) {
        if let Some(few) = self.few.take() {
            self.codes = in_dictionary(&self.used, &few.rows);
        }
    }

    /// The bytes of the texts of the rows `rows` of those in few bytes.
    fn few_bytes(&self, rows: std::ops::Range<usize>) -> usize {
        let (Some(few), Some(entries)) = (&self.few, &self.entries) else {
            return 0;
        };
        let sizes = self.used.iter().map(|at| entries.len_at(*at as usize));
        let sizes: Vec<usize> = std::iter::once(0).chain(sizes).collect();
        let size = |code: usize| sizes.get(code).copied().unwrap_or(0);
        each_width!(&few.rows, codes => {
            let codes = codes.get(rows).unwrap_or_default();
            codes.iter().fold(0, |sum: usize, code| sum.saturating_add(size(code.wide() as usize)))
        })
    }

    /// Adds a page's `nn` indices of `w` bits into the dictionary to the rows in few bytes; `false`, with nothing done, when they are not so.
    fn few_page(
        &mut self,
        cur: &mut Cur,
        (w, nn): (u32, (usize, usize)),
        levels: Option<&Validity>,
        budget: &mut Budget,
    ) -> Result<bool> {
        let (Some(few), Some(entries)) = (&mut self.few, &self.entries) else {
            return Ok(false);
        };
        let (from, known) = (few.rows.len(), self.used.len());
        let places = u32::try_from(entries.len()).map_err(|_| bad("too many text values"))?;
        // (an entry is known by its place)
        let places: Vec<u32> = (0..places).collect();
        few.page(cur, (w, nn), &places, &mut self.used, levels)?;
        let to = few.rows.len();
        for at in self.used.iter().skip(known) {
            budget.check_value(entries.len_at(*at as usize))?;
        }
        budget.charge(self.few_bytes(from..to))?;
        Ok(true)
    }

    /// Puts the texts read so far, kept as the pages have them, with those before them: the next ones have a buffer of their
    /// own.
    fn set_aside(&mut self) {
        self.own = false;
        if self.offsets.len() < 2 {
            return;
        }
        let mut ends = std::mem::replace(&mut self.offsets, vec![0]);
        let start = ends.remove(0);
        self.before.push(TextPart {
            start,
            ends,
            marks: std::mem::take(&mut self.marks),
            bytes: std::mem::take(&mut self.bytes),
        });
    }

    /// The texts kept as the pages have them, in one buffer at least.
    fn into_parts(mut self) -> Vec<TextPart> {
        self.set_aside();
        if self.before.is_empty() {
            self.before.push(TextPart::default());
        }
        self.before
    }

    /// Puts the texts of `dictionary` that `codes` name, `total` bytes in all, after those kept as the pages have them, as
    /// a plain page of them would have been kept; `false`, with nothing done, when that is not how the texts are kept.
    fn spread_codes(&mut self, codes: &[u32], dictionary: &Texts, total: usize) -> Result<bool> {
        let Some(marked) = self
            .marked
            .filter(|_| self.given_up && self.gaps && self.entries.is_none())
        else {
            return Ok(false);
        };
        let all = codes.len().saturating_mul(GAP).saturating_add(total);
        if u32::try_from(self.bytes.len().saturating_add(all)).is_err() {
            return Ok(false);
        }
        if self.own {
            self.set_aside();
        }
        let expected = std::mem::take(&mut self.expected);
        self.bytes.reserve(all.saturating_add(expected));
        self.offsets.reserve(codes.len());
        let (from, mut spaces) = (self.bytes.len(), false);
        for code in codes {
            let text = dictionary.get(*code as usize);
            let text = text
                .ok_or_else(|| bad("a dictionary index out of range"))?
                .as_bytes();
            spaces |= text.last() == Some(&b' ');
            self.bytes.extend_from_slice(&GAP_BYTES);
            self.bytes.extend_from_slice(text);
            // (it fits: all of them do)
            self.offsets.push(self.bytes.len() as u32);
        }
        self.marks |= marked(self.bytes.get(from..).unwrap_or_default(), spaces);
        Ok(true)
    }

    /// Puts the texts kept as the pages have them one after the other, an offset for each row.
    fn close_up(&mut self, valid: &Validity) -> Result<()> {
        if std::mem::take(&mut self.gaps) {
            self.set_aside();
            (self.offsets, self.bytes) = close_up(&std::mem::take(&mut self.before), valid)?;
        }
        Ok(())
    }

    /// Keeps the `n` texts of a plain page as they are in it; `false`, with nothing done, when they are
    /// too many bytes to be kept so.
    fn keep_page(&mut self, cur: &mut Cur, n: usize, budget: &mut Budget) -> Result<bool> {
        if self.own {
            self.set_aside();
        }
        let base = self.bytes.len();
        let Some(marked) = self.marked else {
            return Ok(false);
        };
        if u32::try_from(base.saturating_add(cur.left())).is_err() {
            return Ok(false);
        }
        self.bytes
            .extend_from_slice(cur.buf.get(cur.pos..).unwrap_or_default());
        let len = self.note_texts(base, marked, n, budget)?;
        cur.take(len)?;
        Ok(true)
    }

    /// Notes where each of the `n` texts of a page ends, which are in the buffer from `base` on, and what `marked` says of
    /// them, the bytes of their lengths being made [`GAP_BYTES`]; what comes after them is cut off. Gives the bytes they take.
    fn note_texts(&mut self, base: usize, marked: Marks, n: usize, budget: &mut Budget) -> Result<usize> {
        let truncated = || bad("a page's values are truncated");
        let page = self.bytes.get_mut(base..).unwrap_or_default();
        let (mut at, mut longest, mut spaces) = (0usize, 0usize, false);
        // (a page that says more texts than it has lengths for is refused below)
        self.offsets.reserve(n.min(page.len() / GAP));
        for _ in 0..n {
            let (gap, rest) = page
                .get_mut(at..)
                .and_then(<[u8]>::split_first_chunk_mut::<GAP>)
                .ok_or_else(truncated)?;
            let len = u32::from_le_bytes(*gap) as usize;
            *gap = GAP_BYTES;
            if let Some(last) = len.checked_sub(1) {
                spaces |= *rest.get(last).ok_or_else(truncated)? == b' ';
            }
            at = at.saturating_add(GAP).saturating_add(len);
            longest = longest.max(len);
            // (it fits: the end of the page does)
            self.offsets.push((base + at) as u32);
        }
        budget.check_value(longest)?;
        budget.charge(at.saturating_sub(n.saturating_mul(GAP)))?;
        // (while the page is near the processor)
        self.marks |= marked(page.get(..at).ok_or_else(truncated)?, spaces);
        self.bytes.truncate(base.saturating_add(at));
        Ok(at)
    }

    /// Takes the plain page `page`, whose `n` texts start at `at`, as the buffer of these rows, or of them alone when there may
    /// be several; it is given back when it cannot be.
    fn take_page(
        &mut self,
        mut page: Vec<u8>,
        at: usize,
        n: usize,
        budget: &mut Budget,
    ) -> Result<Option<Vec<u8>>> {
        let start = u32::try_from(at)
            .ok()
            .filter(|_| u32::try_from(page.len()).is_ok());
        let (Some(marked), Some(start)) = (self.marked, start) else {
            return Ok(Some(page));
        };
        if let Some(first) = self.offsets.first_mut() {
            *first = start;
        }
        // (the levels before them are no text)
        page.iter_mut().take(at).for_each(|b| *b = 0);
        self.bytes = page;
        self.own = true;
        self.note_texts(at, marked, n, budget)?;
        Ok(None)
    }

    /// Goes on with codes into `dictionary`: the plain values read before it, if any, are entries after
    /// its own.
    fn start_entries(&mut self, dictionary: &Arc<Texts>, valid: &Validity) -> Result<()> {
        self.close_up(valid)?;
        let mut entries = Arc::clone(dictionary);
        for row in 0..self.offsets.len().saturating_sub(1) {
            if !valid.is_valid(row) {
                self.codes.push(0);
                continue;
            }
            let b = plain_at(&self.offsets, &self.bytes, row)
                .ok_or_else(|| bad("a text value out of its buffer"))?;
            let code = u32::try_from(entries.len()).map_err(|_| bad("too many text values"))?;
            Arc::make_mut(&mut entries).push(b);
            self.codes.push(code);
        }
        self.offsets = vec![0];
        self.bytes = Vec::new();
        self.entries = Some(entries);
        Ok(())
    }
}

/// The values a column's leaf converts to.
enum Buffers {
    Null,
    Bool(Vec<bool>),
    Int(Vec<i64>),
    Double(Vec<f64>),
    Decimal {
        unscaled: Vec<i128>,
        wide: Vec<(u32, f64)>,
    },
    Date(Vec<i32>),
    Time(Vec<i64>),
    Timestamp(Vec<i64>),
    Text(TextBuffers),
    Bytes(Vec<Vec<u8>>),
}

/// The rows of a column all of whose pages so far give indices into a small dictionary
/// ([`ColumnValues::Coded`]); the column's buffer then holds the entries the rows use.
struct Codes {
    /// The code of each entry of the dictionary, 0 for one no row has used yet.
    places: Vec<u32>,
    /// How many of its first entries the rows so far use, each first after those before it, as most writers put them: the code of an
    /// entry is one more than its place, and `places` is not looked at. None: they use them in another order.
    in_order: Option<usize>,
    rows: Over,
}

/// A code in as many bytes as those of a column take.
trait Code: Copy {
    fn of(code: u32) -> Self;
    fn wide(self) -> u32;
}

macro_rules! codes_of {
    ($($t:ty)*) => {
        $(impl Code for $t {
            #[inline(always)]
            fn of(code: u32) -> Self {
                code as $t
            }
            #[inline(always)]
            fn wide(self) -> u32 {
                self.into()
            }
        })*
    };
}
codes_of!(u8 u16 u32);

impl Codes {
    /// Codes of a dictionary of `len` entries, for `rows` rows.
    fn new(len: usize, rows: usize) -> Codes {
        Codes {
            places: vec![0; len],
            in_order: Some(0),
            // (0 is a blank's)
            rows: match len {
                0..=0xff => Over::One(Vec::with_capacity(rows)),
                0x100..=0xffff => Over::Two(Vec::with_capacity(rows)),
                _ => Over::Four(Vec::with_capacity(rows)),
            },
        }
    }

    /// Goes on with the codes of the entries looked up.
    fn look_up(&mut self) {
        let known = self.in_order.take().unwrap_or(0);
        for (place, code) in self.places.iter_mut().take(known).zip(1..) {
            *place = code;
        }
    }

    /// Keeps of the entries `used` those the rows have, in the order they first have them.
    fn renumber<T: Copy>(&mut self, used: &mut Vec<T>) {
        self.look_up();
        let mut places = vec![0u32; used.len()];
        let mut kept: Vec<T> = Vec::new();
        fn of_rows<T: Copy, C: Code>(rows: &mut [C], places: &mut [u32], used: &[T], kept: &mut Vec<T>) {
            for code in rows.iter_mut().filter(|code| code.wide() != 0) {
                let at = (code.wide() as usize).saturating_sub(1);
                if let (Some(place), Some(v)) = (places.get_mut(at), used.get(at)) {
                    if *place == 0 {
                        kept.push(*v);
                        *place = kept.len() as u32;
                    }
                    *code = C::of(*place);
                }
            }
        }
        each_width!(&mut self.rows, rows => of_rows(rows, &mut places, used, &mut kept));
        for place in self.places.iter_mut().filter(|place| **place != 0) {
            let at = (*place as usize).saturating_sub(1);
            *place = places.get(at).copied().unwrap_or(0);
        }
        *used = kept;
    }

    /// A page's indices of `w` bits into `dict`, `nn.1` of them after the first `nn.0`; an entry met for the first time goes to
    /// `used`.
    fn page<T: Copy>(
        &mut self,
        cur: &mut Cur,
        (w, nn): (u32, (usize, usize)),
        dict: &[T],
        used: &mut Vec<T>,
        levels: Option<&Validity>,
    ) -> Result<()> {
        let mut rows = std::mem::replace(&mut self.rows, Over::One(Vec::new()));
        let read = each_width!(&mut rows, rows => self.page_into(rows, cur, (w, nn), dict, used, levels));
        self.rows = rows;
        read
    }

    fn page_into<T: Copy, C: Code>(
        &mut self,
        rows: &mut Vec<C>,
        cur: &mut Cur,
        (w, nn): (u32, (usize, usize)),
        dict: &[T],
        used: &mut Vec<T>,
        levels: Option<&Validity>,
    ) -> Result<()> {
        let first = rows.len();
        let outside = || bad("a dictionary index out of range");
        fn place_of<T: Copy>(places: &mut [u32], index: u32, dict: &[T], used: &mut Vec<T>) -> Option<u32> {
            let place = places.get_mut(index as usize)?;
            if *place == 0 {
                used.push(*dict.get(index as usize)?);
                *place = u32::try_from(used.len()).ok()?;
            }
            Some(*place)
        }
        enc::hybrid_each_past(cur, w, nn, |some| {
            let (some, times) = match &some {
                enc::Codes::Same(index, n) => (std::slice::from_ref(index), *n),
                enc::Codes::Each(some) => (*some, 1),
            };
            if let Some(known) = self.in_order {
                if let Some(known) = next_in_order(some, times, rows, (known, dict.len())) {
                    used.extend_from_slice(dict.get(used.len()..known).unwrap_or_default());
                    self.in_order = Some(known);
                    return Ok(());
                }
                self.look_up();
            }
            if let ([index], 2..) = (some, times) {
                let place = place_of(&mut self.places, *index, dict, used).ok_or_else(outside)?;
                rows.extend(std::iter::repeat_n(C::of(place), times));
                return Ok(());
            }
            // (most have no entry met for the first time: they are read without a way out for each)
            let (from, mut known) = (rows.len(), true);
            rows.extend(some.iter().map(|index| {
                let place = self.places.get(*index as usize).copied().unwrap_or(0);
                known &= place != 0;
                C::of(place)
            }));
            if !known {
                rows.truncate(from);
                for index in some {
                    let place = place_of(&mut self.places, *index, dict, used);
                    rows.push(C::of(place.ok_or_else(outside)?));
                }
            }
            Ok(())
        })?;
        let Some(levels) = levels else {
            return Ok(());
        };
        if nn.1 < levels.rows().saturating_sub(levels.nulls()) {
            return Err(bad("fewer values than definition levels"));
        }
        to_their_rows(rows, first, levels);
        Ok(())
    }
}

/// Puts the codes of `some` indices, `times` times, after `rows` when each entry of the dictionary, which has `len`, is first met after
/// those before it, the first `known` of them being so far: how many are then. `None`, with nothing done, when they are not.
fn next_in_order<C: Code>(
    some: &[u32],
    times: usize,
    rows: &mut Vec<C>,
    (known, len): (usize, usize),
) -> Option<usize> {
    let code = |index: &u32| C::of(index.wrapping_add(1));
    let next = if known == len {
        // (no entry is new: the greatest index tells of them all)
        if crate::few::greatest(some) as usize >= len {
            return None;
        }
        known
    } else {
        let last = u32::try_from(len).ok()?;
        let (mut next, mut fine) = (u32::try_from(known).ok()?, true);
        for index in some {
            fine &= *index <= next && *index < last;
            next += u32::from(*index == next && fine);
        }
        if !fine {
            return None;
        }
        next as usize
    };
    match some {
        [index] => rows.extend(std::iter::repeat_n(code(index), times)),
        some => rows.extend(some.iter().map(code)),
    }
    Some(next)
}

/// Puts the codes from `first` on, those of the rows that `levels` says hold a value, at their rows, 0 at the others.
fn to_their_rows<C: Code>(codes: &mut Vec<C>, first: usize, levels: &Validity) {
    codes.resize(first.saturating_add(levels.rows()), C::of(0));
    let rows = codes.get_mut(first..).unwrap_or_default();
    let mut left = levels.rows().saturating_sub(levels.nulls());
    // the last first: a code goes to its own row or to one after it
    for (at, word) in levels.words().iter().enumerate().rev() {
        let from = at.saturating_mul(64);
        let to = rows.len().min(from.saturating_add(64));
        let held = word.count_ones() as usize;
        let before = left.saturating_sub(held);
        if held == 0 {
            rows.get_mut(from..to).unwrap_or_default().fill(C::of(0));
        } else if held == to.saturating_sub(from) && left <= to {
            rows.copy_within(before..left, from);
        } else {
            // which rows are blank follows no pattern a processor can predict, so the code that may be a row's is
            // read whether it is or not
            let mut left = left;
            for row in (from..to).rev() {
                let level = (word >> (row - from)) as u32 & 1;
                let code = rows.get(left.wrapping_sub(1)).map_or(0, |code| code.wide());
                if let Some(slot) = rows.get_mut(row) {
                    *slot = C::of(code & level.wrapping_neg());
                }
                left = left.wrapping_sub(level as usize);
            }
        }
        left = before;
    }
}

/// Empties `v`, whose memory is the next page's; `true`.
fn emptied<T>(v: &mut Vec<T>) -> bool {
    v.clear();
    true
}

/// A moment, so many units of which make a thousandth of a second, as thousandths of a second. One with digits below them is made
/// one that is no whole second, which [`Raw::Moment`] refuses: its column keeps them.
#[inline]
fn whole_millis(v: i64, each: i64) -> i64 {
    match v.checked_rem(each) {
        Some(0) => v / each,
        _ => 1,
    }
}

/// The typed target of a column chunk's pages.
pub(crate) struct AsTyped {
    phys: PhysType,
    conv: Conv,
    buffers: Buffers,
    valid: Validity,
    /// The rows to read when a column may be given by its codes, else none.
    coded: Option<usize>,
    codes: Option<Codes>,
    /// The numbers read so far, in few bytes, when they are to go so ([`AsTyped::keep_few`]): the column's buffer has none of
    /// them, but those that codes give.
    few: Option<Kept>,
    /// The dictionary's entries as numbers in few bytes, once they were asked for; `None` inside: they do not go so.
    placed: Option<Option<(Wholes, Of)>>,
    /// Rows at the start of the next page that are not to be read.
    ahead: usize,
    /// Values at the start of the page being read that are not to be.
    past: usize,
}

impl AsTyped {
    /// The buffers of a chunk of which `rows` rows are read.
    pub(crate) fn new(leaf: &Leaf, rows: usize, coded: bool) -> Self {
        let coded = coded.then_some(rows);
        let rows = rows.min(RESERVED);
        let buffers = match leaf.conv {
            Conv::Null => Buffers::Null,
            Conv::Bool => Buffers::Bool(Vec::new()),
            Conv::Int | Conv::UInt32 => Buffers::Int(Vec::with_capacity(rows)),
            Conv::Float | Conv::Half => Buffers::Double(Vec::with_capacity(rows)),
            Conv::Decimal(_) | Conv::UInt64 => Buffers::Decimal {
                unscaled: Vec::with_capacity(rows),
                wide: Vec::new(),
            },
            Conv::Date => Buffers::Date(Vec::with_capacity(rows)),
            Conv::Time(_) => Buffers::Time(Vec::new()),
            Conv::Timestamp(_) | Conv::Int96 => Buffers::Timestamp(Vec::with_capacity(rows)),
            Conv::Text | Conv::Uuid => Buffers::Text(TextBuffers::new()),
            Conv::Bytes => Buffers::Bytes(Vec::new()),
        };
        Self {
            phys: leaf.phys,
            conv: leaf.conv,
            buffers,
            valid: Validity::default(),
            coded,
            codes: None,
            few: None,
            placed: None,
            ahead: 0,
            past: 0,
        }
    }

    /// Starts to keep codes, when the column may be given by them, its dictionary comes before
    /// its rows and is small beside them (each entry a load keeps is looked up once).
    pub(crate) fn start_codes(&mut self, dict: &Dict) {
        if let (Buffers::Text(t), Dict::Text(entries), Some(rows)) = (&mut self.buffers, dict, self.coded) {
            return t.start_few(entries, rows);
        }
        let len = match dict {
            Dict::Ints(d) => d.len(),
            Dict::Doubles(d) => d.len(),
            Dict::Days(d) => d.len(),
            Dict::Decimals(d) => d.len(),
            _ => return,
        };
        let Some(rows) = self.coded else {
            return;
        };
        if self.valid.rows() == 0 && len <= rows / ROWS_PER_ENTRY {
            self.codes = Some(Codes::new(len, rows.min(RESERVED)));
        }
    }

    /// Goes on with one value per row that holds one, from the codes kept so far.
    fn stop_codes(&mut self) {
        let Some(Codes { rows, .. }) = self.codes.take() else {
            return;
        };
        match &mut self.buffers {
            Buffers::Int(v) | Buffers::Time(v) | Buffers::Timestamp(v) => *v = decoded(v, &rows),
            Buffers::Double(v) => *v = decoded(v, &rows),
            Buffers::Date(v) => *v = decoded(v, &rows),
            Buffers::Decimal { unscaled, .. } => *unscaled = decoded(unscaled, &rows),
            _ => {}
        }
    }
}

impl Target for AsTyped {
    type Dict = Dict;
    const PLAIN: bool = true;

    fn take_page(
        &mut self,
        page: Vec<u8>,
        at: usize,
        encoding: i32,
        levels: Option<&Validity>,
        nn: usize,
        budget: &mut Budget,
    ) -> Result<Option<Vec<u8>>> {
        let texts = self.conv != Conv::Uuid && self.phys == PhysType::ByteArray && encoding == enc::PLAIN;
        let Buffers::Text(t) = &mut self.buffers else {
            return Ok(Some(page));
        };
        let kept = t.gaps && t.marked.is_some() && t.entries.is_none();
        // (nothing read yet, or a page worth a buffer)
        let first = t.sole && t.offsets.len() == 1 || t.several && page.len() >= OWN;
        if !texts || !kept || !first || nn == 0 {
            return Ok(Some(page));
        }
        t.set_aside();
        let page = t.take_page(page, at, nn, budget)?;
        if page.is_none() {
            self.valid.push_page(levels, nn);
        }
        Ok(page)
    }

    fn plain_dictionary(
        &mut self,
        bytes: &[u8],
        n: usize,
        leaf: &Leaf,
        budget: &mut Budget,
    ) -> Result<Option<Dict>> {
        let mut cur = Cur::new(bytes);
        if self.conv == Conv::Text && self.phys == PhysType::ByteArray {
            let (mut offsets, mut texts) = (vec![0], Vec::with_capacity(bytes.len()));
            enc::plain_flat(self.phys, &mut cur, n, &mut offsets, &mut texts, budget)?;
            let mut entries = Texts::default();
            entries.push_all(&offsets, texts)?;
            return self.text_dictionary(entries).map(Some);
        }
        let numbers = match self.conv {
            Conv::Int | Conv::UInt32 | Conv::Date => true,
            Conv::Float => matches!(self.phys, PhysType::Double | PhysType::Float),
            Conv::Timestamp(_) => self.phys == PhysType::Int64,
            Conv::Decimal(_) => matches!(
                self.phys,
                PhysType::Int32 | PhysType::Int64 | PhysType::Fixed(1..=16)
            ),
            _ => false,
        };
        if !numbers || n == 0 {
            return Ok(None);
        }
        // the values of a page of them
        let mut values = AsTyped::new(leaf, n.min(bytes.len()), false);
        values.page(&mut cur, enc::PLAIN, None, n, None, budget)?;
        let dict = match values.buffers {
            Buffers::Int(v) | Buffers::Timestamp(v) => Dict::Ints(v),
            Buffers::Double(v) => Dict::Doubles(v),
            Buffers::Date(v) => Dict::Days(v),
            Buffers::Decimal { unscaled, wide } if wide.is_empty() => Dict::Decimals(unscaled),
            _ => return Ok(None),
        };
        self.start_codes(&dict);
        Ok(Some(dict))
    }

    fn len(&self) -> usize {
        self.valid.rows()
    }

    /// The dictionary page's values, charged as the [`Value`] decode charges them.
    fn dictionary(&mut self, phys: Phys, _leaf: &Leaf, budget: &mut Budget) -> Result<Self::Dict> {
        match self.conv {
            Conv::Text | Conv::Uuid => {
                let Phys::Bytes(v) = &phys else {
                    return Err(bad("values of another physical type"));
                };
                let mut entries = Texts::default();
                for b in v {
                    budget.value(b.len())?;
                    match self.conv {
                        Conv::Uuid => entries.push(uuid(b).as_bytes()),
                        _ => entries.push(b),
                    }
                }
                self.text_dictionary(entries)
            }
            Conv::Bytes => {
                if let Phys::Bytes(v) = &phys {
                    for b in v {
                        budget.value(b.len())?;
                    }
                }
                Ok(Dict::Phys(phys))
            }
            conv => {
                let values = 0..phys.len();
                let dict = match conv {
                    Conv::Int | Conv::UInt32 => {
                        Dict::Ints(values.map(|i| int_at(&phys, i, conv)).collect::<Result<_>>()?)
                    }
                    Conv::Timestamp(_) | Conv::Int96 => Dict::Ints(
                        values
                            .map(|i| timestamp_at(&phys, i, conv))
                            .collect::<Result<_>>()?,
                    ),
                    Conv::Time(_) => {
                        // a time out of its day is an error of the rows that use it
                        match values.map(|i| time_at(&phys, i, conv)).collect::<Result<_>>() {
                            Ok(values) => Dict::Ints(values),
                            Err(_) => Dict::Phys(phys),
                        }
                    }
                    Conv::UInt64 => Dict::Decimals(
                        values
                            .map(|i| Ok(i128::from(int_at(&phys, i, conv)? as u64)))
                            .collect::<Result<_>>()?,
                    ),
                    Conv::Float | Conv::Half => {
                        Dict::Doubles(values.map(|i| float_at(&phys, i)).collect::<Result<_>>()?)
                    }
                    Conv::Date => Dict::Days(values.map(|i| day_at(&phys, i, conv)).collect::<Result<_>>()?),
                    Conv::Decimal(scale) => {
                        let exact = |i| match decimal_at(&phys, i, scale) {
                            Ok(DecAt::Unscaled(v)) => Some(v),
                            _ => None,
                        };
                        // a value of more than 128 bits is a double, kept by row
                        match values.map(exact).collect() {
                            Some(values) => Dict::Decimals(values),
                            None => Dict::Phys(phys),
                        }
                    }
                    _ => Dict::Phys(phys),
                };
                self.start_codes(&dict);
                Ok(dict)
            }
        }
    }

    /// One data page: `nn` defined values among the rows `levels` describes.
    fn page(
        &mut self,
        cur: &mut Cur,
        encoding: i32,
        levels: Option<&Validity>,
        nn: usize,
        dict: Option<&Dict>,
        budget: &mut Budget,
    ) -> Result<()> {
        let plain = encoding == enc::PLAIN && nn > 0;
        let indices = matches!(encoding, enc::PLAIN_DICTIONARY | enc::RLE_DICTIONARY);
        // (the rows before those wanted are passed over where each value has as many bytes, or is an index)
        let size = if indices {
            Some(0)
        } else {
            self.size().filter(|_| plain)
        };
        if self.ahead > 0
            && nn > 0
            && let Some(size) = size
        {
            let ahead = std::mem::take(&mut self.ahead);
            let mut left = levels.cloned().unwrap_or_else(|| Validity::all(nn));
            let gone = left.skip(ahead);
            if !indices {
                cur.take(gone.checked_mul(size).ok_or_else(|| bad("length overflow"))?)?;
            }
            self.past = if indices { gone } else { 0 };
            let levels = levels.map(|_| &left);
            let read = self.page(cur, encoding, levels, nn.saturating_sub(gone), dict, budget);
            self.past = 0;
            return read;
        }
        if self.few.is_none() || self.codes.is_some() && (indices || nn == 0) {
            return self.wide_page(cur, encoding, levels, nn, dict, budget);
        }
        if self.codes.is_some() {
            self.stop_codes();
            self.narrow();
        }
        if plain && self.few_page(cur, nn)? {
            self.valid.push_page(levels, nn);
            return Ok(());
        }
        if plain {
            self.stop_few();
        }
        if indices && nn > 0 && self.few_placed(cur, nn, dict)? {
            self.valid.push_page(levels, nn);
            return Ok(());
        }
        self.wide_page(cur, encoding, levels, nn, dict, budget)?;
        self.narrow();
        Ok(())
    }

    /// Keeps the first `rows` rows (a page's values after them are not kept).
    fn truncate(&mut self, rows: usize) {
        let have = self.valid.rows();
        if rows >= have {
            return;
        }
        if let Some(codes) = &mut self.codes {
            each_width!(&mut codes.rows, codes => codes.truncate(rows));
            self.valid.truncate(rows);
            return;
        }
        let defined = if self.valid.nulls() == 0 {
            have.saturating_sub(rows)
        } else {
            (rows..have).filter(|row| self.valid.is_valid(*row)).count()
        };
        if let Some(few) = &mut self.few {
            few.truncate(few.len().saturating_sub(defined));
        }
        match &mut self.buffers {
            Buffers::Null => {}
            Buffers::Bool(v) => v.truncate(v.len().saturating_sub(defined)),
            Buffers::Int(v) => v.truncate(v.len().saturating_sub(defined)),
            Buffers::Double(v) => v.truncate(v.len().saturating_sub(defined)),
            Buffers::Decimal { unscaled, wide } => {
                unscaled.truncate(unscaled.len().saturating_sub(defined));
                wide.retain(|(row, _)| *row < u32::try_from(rows).unwrap_or(u32::MAX));
            }
            Buffers::Date(v) => v.truncate(v.len().saturating_sub(defined)),
            Buffers::Time(v) => v.truncate(v.len().saturating_sub(defined)),
            Buffers::Timestamp(v) => v.truncate(v.len().saturating_sub(defined)),
            Buffers::Text(t) => {
                if let Some(few) = &mut t.few {
                    each_width!(&mut few.rows, codes => codes.truncate(rows));
                } else if t.entries.is_some() {
                    t.codes.truncate(rows);
                } else if t.gaps {
                    t.offsets.truncate(t.offsets.len().saturating_sub(defined));
                    t.bytes.truncate(t.offsets.last().map_or(0, |end| *end as usize));
                } else if let Some(end) = t.offsets.get(rows).copied() {
                    t.bytes.truncate(end as usize);
                    t.offsets.truncate(rows + 1);
                }
            }
            Buffers::Bytes(v) => v.truncate(v.len().saturating_sub(defined)),
        }
        self.valid.truncate(rows);
    }
}

impl AsTyped {
    /// [`Target::page`], the values in the column's own buffer.
    fn wide_page(
        &mut self,
        cur: &mut Cur,
        encoding: i32,
        levels: Option<&Validity>,
        nn: usize,
        dict: Option<&Dict>,
        budget: &mut Budget,
    ) -> Result<()> {
        let rows = levels.map_or(nn, Validity::rows);
        if nn == 0 {
            // no values: the `Value` decode reads nothing from such a page (not even a
            // dictionary page's bit width)
            push_blanks(&mut self.buffers, &mut self.valid, rows);
            if let Some(codes) = &mut self.codes {
                let rows = self.valid.rows();
                each_width!(&mut codes.rows, codes => codes.resize(rows, 0));
            }
            return Ok(());
        }
        let indices = matches!(encoding, enc::PLAIN_DICTIONARY | enc::RLE_DICTIONARY);
        if !indices {
            if let Buffers::Text(t) = &mut self.buffers {
                t.stop_few();
            }
            self.stop_codes();
        }
        if indices {
            let Some(dict) = dict else {
                return Err(bad("a dictionary-encoded page without a dictionary page"));
            };
            let w = u32::from(*cur.take(1)?.first().ok_or_else(|| bad("truncated"))?);
            let nn = (self.past, nn);
            if let Buffers::Text(t) = &mut self.buffers
                && t.few_page(cur, (w, nn), levels, budget)?
            {
                self.valid.push_page(levels, nn.1);
                return Ok(());
            }
            if let Some(codes) = &mut self.codes {
                match (&mut self.buffers, dict) {
                    (Buffers::Int(used) | Buffers::Time(used) | Buffers::Timestamp(used), Dict::Ints(d)) => {
                        codes.page(cur, (w, nn), d, used, levels)?;
                    }
                    (Buffers::Double(used), Dict::Doubles(d)) => codes.page(cur, (w, nn), d, used, levels)?,
                    (Buffers::Date(used), Dict::Days(d)) => codes.page(cur, (w, nn), d, used, levels)?,
                    (Buffers::Decimal { unscaled, .. }, Dict::Decimals(d)) => {
                        codes.page(cur, (w, nn), d, unscaled, levels)?;
                    }
                    _ => return Err(bad("a dictionary of another type")),
                }
                self.valid.push_page(levels, nn.1);
                return Ok(());
            }
            // the entries straight into the column where they are its values
            match (&mut self.buffers, dict) {
                (Buffers::Int(out) | Buffers::Time(out) | Buffers::Timestamp(out), Dict::Ints(d)) => {
                    entries(cur, w, nn, d, out)?;
                }
                (Buffers::Double(out), Dict::Doubles(d)) => entries(cur, w, nn, d, out)?,
                (Buffers::Date(out), Dict::Days(d)) => entries(cur, w, nn, d, out)?,
                (Buffers::Decimal { unscaled, .. }, Dict::Decimals(d)) => entries(cur, w, nn, d, unscaled)?,
                _ => {
                    let codes = enc::hybrid_past(cur, w, nn)?;
                    return self.push_codes(&codes, dict, levels, rows, budget);
                }
            }
            self.valid.push_page(levels, nn.1);
            return Ok(());
        }
        if encoding == enc::PLAIN {
            let read = match (&mut self.buffers, self.phys, self.conv) {
                (Buffers::Int(out), PhysType::Int64, _) => {
                    enc::fixed_into(cur, nn, out, i64::from_le_bytes).map(|()| true)
                }
                (Buffers::Int(out), PhysType::Int32, Conv::UInt32) => {
                    enc::fixed_into(cur, nn, out, |b| i64::from(u32::from_le_bytes(b))).map(|()| true)
                }
                (Buffers::Int(out), PhysType::Int32, _) => {
                    enc::fixed_into(cur, nn, out, |b| i64::from(i32::from_le_bytes(b))).map(|()| true)
                }
                (Buffers::Double(out), PhysType::Double, _) => {
                    enc::fixed_into(cur, nn, out, f64::from_le_bytes).map(|()| true)
                }
                (Buffers::Double(out), PhysType::Float, _) => {
                    enc::fixed_into(cur, nn, out, |b| f64::from(f32::from_le_bytes(b))).map(|()| true)
                }
                (Buffers::Date(out), PhysType::Int32, _) => {
                    enc::fixed_into(cur, nn, out, i32::from_le_bytes).map(|()| true)
                }
                (Buffers::Timestamp(out), PhysType::Int64, Conv::Timestamp(unit)) => {
                    let ticks = |b| to_ticks(i64::from_le_bytes(b), unit);
                    enc::fixed_into(cur, nn, out, ticks).map(|()| true)
                }
                (Buffers::Decimal { unscaled, .. }, PhysType::Int32, _) => {
                    enc::fixed_into(cur, nn, unscaled, |b| i128::from(i32::from_le_bytes(b))).map(|()| true)
                }
                (Buffers::Decimal { unscaled, .. }, PhysType::Int64, Conv::UInt64) => {
                    enc::fixed_into(cur, nn, unscaled, |b| i128::from(u64::from_le_bytes(b))).map(|()| true)
                }
                (Buffers::Decimal { unscaled, .. }, PhysType::Int64, _) => {
                    enc::fixed_into(cur, nn, unscaled, |b| i128::from(i64::from_le_bytes(b))).map(|()| true)
                }
                (Buffers::Decimal { unscaled, .. }, PhysType::Fixed(len @ 0..=16), _) => {
                    enc::big_endian_into(cur, len, nn, unscaled).map(|()| true)
                }
                _ => Ok(false),
            }?;
            if read {
                self.valid.push_page(levels, nn);
                return Ok(());
            }
        }
        if let Some(read) = self.packed_page(cur, encoding, nn) {
            read?;
            self.valid.push_page(levels, nn);
            return Ok(());
        }
        match self.buffers {
            Buffers::Null => {
                push_blanks(&mut self.buffers, &mut self.valid, rows);
                Ok(())
            }
            Buffers::Bool(ref mut values) => {
                if encoding == enc::RLE && self.phys == PhysType::Boolean {
                    let len = cur.u32_le()? as usize;
                    enc::hybrid_each(&mut Cur::new(cur.take(len)?), 1, nn, |some| {
                        match some {
                            enc::Codes::Same(b, n) => values.extend(std::iter::repeat_n(b == 1, n)),
                            enc::Codes::Each(some) => values.extend(some.iter().map(|b| *b == 1)),
                        }
                        Ok(())
                    })?;
                } else {
                    let Phys::Bool(v) = page_phys(cur, encoding, self.phys, nn, budget)? else {
                        return Err(bad("values of another physical type"));
                    };
                    let v = v.get(..nn);
                    values.extend_from_slice(v.ok_or_else(|| bad("fewer values than definition levels"))?);
                }
                self.valid.push_page(levels, nn);
                Ok(())
            }
            Buffers::Int(ref mut values) => {
                let p = page_phys(cur, encoding, self.phys, nn, budget)?;
                push_compact(values, &mut self.valid, levels, nn, |k, _| {
                    int_at(&p, k, self.conv)
                })
            }
            Buffers::Double(ref mut values) => {
                let p = page_phys(cur, encoding, self.phys, nn, budget)?;
                push_compact(values, &mut self.valid, levels, nn, |k, _| float_at(&p, k))
            }
            Buffers::Decimal {
                ref mut unscaled,
                ref mut wide,
            } => {
                let p = page_phys(cur, encoding, self.phys, nn, budget)?;
                let conv = self.conv;
                let scale = match conv {
                    Conv::Decimal(s) => s,
                    _ => 0,
                };
                let base = self.valid.rows();
                push_compact(unscaled, &mut self.valid, levels, nn, |k, row| {
                    let v = match conv {
                        Conv::Decimal(_) => decimal_at(&p, k, scale)?,
                        _ => DecAt::Unscaled(i128::from(int_at(&p, k, conv)? as u64)),
                    };
                    wide_value(v, base.saturating_add(row), wide)
                })
            }
            Buffers::Date(ref mut values) => {
                let p = page_phys(cur, encoding, self.phys, nn, budget)?;
                push_compact(values, &mut self.valid, levels, nn, |k, _| {
                    day_at(&p, k, self.conv)
                })
            }
            Buffers::Time(ref mut values) => {
                let p = page_phys(cur, encoding, self.phys, nn, budget)?;
                let conv = self.conv;
                push_compact(values, &mut self.valid, levels, nn, |k, _| time_at(&p, k, conv))
            }
            Buffers::Timestamp(ref mut values) => {
                let p = page_phys(cur, encoding, self.phys, nn, budget)?;
                let conv = self.conv;
                push_compact(values, &mut self.valid, levels, nn, |k, _| {
                    timestamp_at(&p, k, conv)
                })
            }
            Buffers::Text(ref mut t) => plain_text(
                t,
                &mut self.valid,
                self.conv,
                self.phys,
                cur,
                encoding,
                levels,
                rows,
                nn,
                budget,
            ),
            Buffers::Bytes(ref mut values) => {
                let p = page_phys(cur, encoding, self.phys, nn, budget)?;
                let Phys::Bytes(v) = &p else {
                    return Err(bad("values of another physical type"));
                };
                push_compact(values, &mut self.valid, levels, nn, |k, _| {
                    let b = v
                        .get(k)
                        .ok_or_else(|| bad("fewer values than definition levels"))?;
                    budget.value(b.len())?;
                    Ok(b.clone())
                })
            }
        }
    }

    /// A dictionary of texts, which the rows read after it are given by.
    fn text_dictionary(&mut self, entries: Texts) -> Result<Dict> {
        let Buffers::Text(t) = &mut self.buffers else {
            return Err(bad("a dictionary of another type"));
        };
        let entries = Arc::new(entries);
        t.start_entries(&entries, &self.valid)?;
        Ok(Dict::Text(entries))
    }

    /// The texts of plain pages are to be kept as they are, with what `marked` says of them, in one buffer or `several`.
    pub(crate) fn mark_texts(&mut self, marked: Marks, several: bool) {
        if let Buffers::Text(t) = &mut self.buffers {
            (t.gaps, t.marked, t.several) = (true, Some(marked), several);
        }
    }

    /// The rows are those of one page, which they may keep ([`Target::take_page`]).
    pub(crate) fn one_page(&mut self) {
        if let Buffers::Text(t) = &mut self.buffers {
            t.sole = true;
        }
    }

    /// Some of the rows are given by a dictionary and some are not.
    pub(crate) fn dictionary_given_up(&mut self) {
        if let Buffers::Text(t) = &mut self.buffers {
            t.given_up = true;
            if t.few.take().is_some() {
                t.entries = None;
            }
        }
    }

    /// Makes room for the pages of a column of texts, of `bytes` bytes in all.
    pub(crate) fn expect_bytes(&mut self, bytes: usize) {
        // (one of several is as long as what it is given)
        if let Buffers::Text(t) = &mut self.buffers
            && !t.several
        {
            t.expected = bytes;
        }
    }

    /// The bytes of each value of a plain page of numbers.
    fn size(&self) -> Option<usize> {
        match (&self.buffers, self.phys) {
            (Buffers::Text(_) | Buffers::Bytes(_) | Buffers::Bool(_) | Buffers::Null, _) => None,
            (_, PhysType::Int32 | PhysType::Float) => Some(4),
            (_, PhysType::Int64 | PhysType::Double) => Some(8),
            _ => None,
        }
    }

    /// The numbers are to go in few bytes, as `asked`, `rows` of them at most.
    pub(crate) fn keep_few(&mut self, asked: Few, rows: usize) {
        let scale = match self.conv {
            Conv::Decimal(scale) => Some(scale),
            _ => None,
        };
        let more = |to: u32| scale.is_some_and(|scale| scale > to);
        if more(asked.most_scale) || asked.scale.is_some_and(more) {
            return;
        }
        // (the buffer holds a page at a time)
        match &mut self.buffers {
            Buffers::Int(v) | Buffers::Timestamp(v) => *v = Vec::new(),
            Buffers::Double(v) => *v = Vec::new(),
            Buffers::Date(v) => *v = Vec::new(),
            Buffers::Decimal { unscaled, .. } if scale.is_some() => *unscaled = Vec::new(),
            _ => return,
        }
        self.few = Some(Kept::new(asked, rows.min(RESERVED), scale));
    }

    /// The first `rows` rows of the next page are not wanted: how many are still to be left out once it is read
    /// ([`AsTyped::still_ahead`]).
    pub(crate) fn pass(&mut self, rows: usize) {
        self.ahead = rows;
    }

    pub(crate) fn still_ahead(&mut self) -> usize {
        std::mem::take(&mut self.ahead)
    }

    /// Puts the `nn` values of a plain page in few bytes; `false`, with nothing read, when they do not go so.
    fn few_page(&mut self, cur: &mut Cur, nn: usize) -> Result<bool> {
        let Some(few) = &mut self.few else {
            return Ok(false);
        };
        let from = cur.pos;
        macro_rules! wholes {
            ($n:literal, $raw:expr, $get:expr) => {{
                let values = few::fixed::<$n>(cur, nn)?;
                few.wholes(values, &$raw, $get) && cur.take(values.len().saturating_mul($n)).is_ok()
            }};
        }
        let decimal = |scale: u32| Raw::Whole(Of::Decimal { scale, times: 1 });
        let kept = match (self.phys, self.conv) {
            (PhysType::Int64, Conv::Int) => wholes!(8, Raw::Whole(Of::Whole), |b| i64::from_le_bytes(*b)),
            (PhysType::Int32, Conv::UInt32) => {
                wholes!(4, Raw::Whole(Of::Whole), |b| i64::from(u32::from_le_bytes(*b)))
            }
            (PhysType::Int32, Conv::Int) => {
                wholes!(4, Raw::Whole(Of::Whole), |b| i64::from(i32::from_le_bytes(*b)))
            }
            (PhysType::Int32, Conv::Date) => {
                wholes!(4, Raw::Whole(Of::Day), |b| i64::from(i32::from_le_bytes(*b)))
            }
            (PhysType::Int64, Conv::Timestamp(Unit::Millis)) => {
                wholes!(8, Raw::Moment(1), |b| i64::from_le_bytes(*b))
            }
            (PhysType::Int64, Conv::Timestamp(Unit::Micros)) => {
                wholes!(8, Raw::Moment(1_000), |b| i64::from_le_bytes(*b))
            }
            (PhysType::Int64, Conv::Timestamp(Unit::Nanos)) => {
                wholes!(8, Raw::Moment(1), |b| whole_millis(
                    i64::from_le_bytes(*b),
                    1_000_000
                ))
            }
            (PhysType::Int32, Conv::Decimal(scale)) => {
                wholes!(4, decimal(scale), |b| i64::from(i32::from_le_bytes(*b)))
            }
            (PhysType::Int64, Conv::Decimal(scale)) => {
                wholes!(8, decimal(scale), |b| i64::from_le_bytes(*b))
            }
            (PhysType::Fixed(len), Conv::Decimal(scale)) => {
                macro_rules! of_length {
                    ($($n:literal)*) => {
                        match len {
                            $($n => {
                                few::fixed::<$n>(cur, nn)?.iter().all(few::is_one_word)
                                    && wholes!($n, decimal(scale), few::big_endian)
                            })*
                            _ => false,
                        }
                    };
                }
                of_length!(1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16)
            }
            (PhysType::Double, Conv::Float) => {
                let values = few::fixed::<8>(cur, nn)?;
                few.reals(values, |b| f64::from_le_bytes(*b))
                    && cur.take(values.len().saturating_mul(8)).is_ok()
            }
            (PhysType::Float, Conv::Float) => {
                let values = few::fixed::<4>(cur, nn)?;
                few.reals(values, |b| f64::from(f32::from_le_bytes(*b)))
                    && cur.take(values.len().saturating_mul(4)).is_ok()
            }
            _ => false,
        };
        if !kept {
            cur.pos = from;
        }
        Ok(kept)
    }

    /// Puts the values that a page's indices give, `nn` of them after those passed over, in few bytes, each read once from the entries as
    /// they are kept; `false`, with nothing read, when they do not go so.
    fn few_placed(&mut self, cur: &mut Cur, nn: usize, dict: Option<&Dict>) -> Result<bool> {
        let (Some(few), Some(dict)) = (&mut self.few, dict) else {
            return Ok(false);
        };
        let conv = self.conv;
        let entries = self.placed.get_or_insert_with(|| {
            let mut all = few.of_room(0);
            let kept = match (dict, conv) {
                (Dict::Ints(d), Conv::Timestamp(_) | Conv::Int96) => {
                    all.wholes(d, &Raw::Moment(1), |v| whole_millis(*v, TICKS_PER_MS))
                }
                (Dict::Ints(d), Conv::Int | Conv::UInt32) => all.wholes(d, &Raw::Whole(Of::Whole), |v| *v),
                (Dict::Days(d), _) => all.wholes(d, &Raw::Whole(Of::Day), |v| i64::from(*v)),
                (Dict::Doubles(d), _) => all.reals(d, |v| *v),
                (Dict::Decimals(d), Conv::Decimal(scale)) => {
                    d.iter().all(|v| i64::try_from(*v).is_ok())
                        && all.wholes(d, &Raw::Whole(Of::Decimal { scale, times: 1 }), |v| *v as i64)
                }
                _ => false,
            };
            let numbers = kept.then(|| all.finish()).flatten();
            numbers.filter(|(numbers, _)| !numbers.is_empty())
        });
        let Some((entries, of)) = entries else {
            return Ok(false);
        };
        let from = cur.pos;
        let w = u32::from(*cur.take(1)?.first().ok_or_else(|| bad("truncated"))?);
        let nn = (self.past, nn);
        let read = few.placed(entries, *of, Indices { cur, w, nn })?;
        if !read {
            cur.pos = from;
        }
        Ok(read)
    }

    /// Puts what the column's buffer has with the numbers in few bytes, or these before what it has when it does not go so.
    fn narrow(&mut self) {
        let Some(few) = &mut self.few else { return };
        let moment = Raw::Moment(1);
        let decimal = |scale: u32| Raw::Whole(Of::Decimal { scale, times: 1 });
        let kept = match &mut self.buffers {
            Buffers::Int(v) => few.wholes(v, &Raw::Whole(Of::Whole), |v| *v) && emptied(v),
            Buffers::Timestamp(v) => few.wholes(v, &moment, |v| whole_millis(*v, TICKS_PER_MS)) && emptied(v),
            Buffers::Date(v) => few.wholes(v, &Raw::Whole(Of::Day), |v| i64::from(*v)) && emptied(v),
            Buffers::Double(v) => few.reals(v, |v| *v) && emptied(v),
            Buffers::Decimal { unscaled, wide } => {
                let scale = match self.conv {
                    Conv::Decimal(scale) => scale,
                    _ => 0,
                };
                let one_word = |v: &i128| i64::try_from(*v).is_ok();
                wide.is_empty()
                    && unscaled.iter().all(one_word)
                    && few.wholes(unscaled, &decimal(scale), |v| *v as i64)
                    && emptied(unscaled)
            }
            _ => false,
        };
        if !kept {
            self.stop_few();
        }
    }

    /// Goes on with every number in the column's buffer.
    fn stop_few(&mut self) {
        fn before<T>(mut first: Vec<T>, v: &mut Vec<T>) {
            first.append(v);
            *v = first;
        }
        let Some(few) = self.few.take() else { return };
        match &mut self.buffers {
            Buffers::Int(v) | Buffers::Timestamp(v) => before(few.values(), v),
            Buffers::Date(v) => before(few.values().into_iter().map(|d| d as i32).collect(), v),
            Buffers::Double(v) => before(few.doubles(), v),
            Buffers::Decimal { unscaled, .. } => {
                before(few.values().into_iter().map(i128::from).collect(), unscaled);
            }
            _ => {}
        }
    }

    /// Forgets the first `rows` rows read; what their texts were charged goes back to `budget`.
    pub(crate) fn skip(&mut self, rows: usize, budget: &mut Budget) {
        let rows = rows.min(self.valid.rows());
        let mut valid = std::mem::take(&mut self.valid);
        let gone_valid = valid.clone();
        let defined = valid.skip(rows);
        if let Some(codes) = &mut self.codes {
            each_width!(&mut codes.rows, codes => drop(codes.drain(..rows.min(codes.len()))));
            // the entries in the order the rows left first use them
            match &mut self.buffers {
                Buffers::Int(v) | Buffers::Time(v) | Buffers::Timestamp(v) => codes.renumber(v),
                Buffers::Double(v) => codes.renumber(v),
                Buffers::Date(v) => codes.renumber(v),
                Buffers::Decimal { unscaled, .. } => codes.renumber(unscaled),
                _ => {}
            }
        } else {
            if let Some(few) = &mut self.few {
                few.skip(defined);
            }
            match &mut self.buffers {
                Buffers::Null => {}
                Buffers::Bool(v) => drop(v.drain(..defined.min(v.len()))),
                Buffers::Int(v) | Buffers::Time(v) | Buffers::Timestamp(v) => {
                    drop(v.drain(..defined.min(v.len())));
                }
                Buffers::Double(v) => drop(v.drain(..defined.min(v.len()))),
                Buffers::Date(v) => drop(v.drain(..defined.min(v.len()))),
                Buffers::Decimal { unscaled, wide } => {
                    unscaled.drain(..defined.min(unscaled.len()));
                    let left = wide.iter().filter_map(|(row, x)| {
                        let row = (*row as usize).checked_sub(rows)?;
                        Some((u32::try_from(row).ok()?, *x))
                    });
                    *wide = left.collect();
                }
                Buffers::Text(t) if t.few.is_some() => {
                    budget.refund(t.few_bytes(0..rows));
                    if let Some(few) = &mut t.few {
                        each_width!(&mut few.rows, codes => drop(codes.drain(..rows.min(codes.len()))));
                        few.renumber(&mut t.used);
                    }
                }
                Buffers::Text(t) => {
                    let charged = match &t.entries {
                        Some(entries) => {
                            let gone = t.codes.drain(..rows.min(t.codes.len())).enumerate();
                            gone.filter(|(row, _)| gone_valid.is_valid(*row))
                                .map(|(_, code)| entries.len_at(code as usize))
                                .fold(0, usize::saturating_add)
                        }
                        None => {
                            // (one offset more than there are texts, or rows)
                            let gone = if t.gaps { defined } else { rows };
                            let start = t.offsets.first().copied().unwrap_or(0);
                            let first = t.offsets.get(gone).copied().unwrap_or(0);
                            t.offsets.drain(..gone.min(t.offsets.len()));
                            // (a page's own buffer stays when most of it is these rows': the texts start where the
                            // others end)
                            if !t.own || first as usize > t.bytes.len() / 8 {
                                for end in &mut t.offsets {
                                    *end = end.saturating_sub(first);
                                }
                                t.bytes = t.bytes.get(first as usize..).unwrap_or_default().to_vec();
                            }
                            let gaps = if t.gaps { defined.saturating_mul(GAP) } else { 0 };
                            (first.saturating_sub(start) as usize).saturating_sub(gaps)
                        }
                    };
                    budget.refund(charged);
                }
                Buffers::Bytes(v) => {
                    let gone = v.drain(..defined.min(v.len()));
                    budget.refund(gone.map(|b| b.len()).fold(0, usize::saturating_add));
                }
            }
        }
        self.valid = valid;
    }

    /// The `nn` values of a page of whole numbers given by their differences, or of numbers whose
    /// bytes are apart, straight into the column; `None` for another page.
    fn packed_page(&mut self, cur: &mut Cur, encoding: i32, nn: usize) -> Option<Result<()>> {
        let whole = |read: Result<usize>| match read {
            Ok(n) if n == nn => Ok(()),
            Ok(_) => Err(bad("a page holds another number of values than it says")),
            Err(e) => Err(e),
        };
        let conv = self.conv;
        Some(match (encoding, &mut self.buffers, self.phys) {
            (enc::DELTA_BINARY_PACKED, Buffers::Int(out), PhysType::Int64) => {
                whole(enc::delta_into(cur, nn, out, |v| v))
            }
            (enc::DELTA_BINARY_PACKED, Buffers::Int(out), PhysType::Int32) if conv == Conv::UInt32 => {
                whole(enc::delta_into(cur, nn, out, |v| i64::from(v as u32)))
            }
            (enc::DELTA_BINARY_PACKED, Buffers::Int(out), PhysType::Int32) => {
                whole(enc::delta_into(cur, nn, out, |v| i64::from(v as i32)))
            }
            (enc::DELTA_BINARY_PACKED, Buffers::Date(out), PhysType::Int32) => {
                whole(enc::delta_into(cur, nn, out, |v| v as i32))
            }
            (enc::DELTA_BINARY_PACKED, Buffers::Timestamp(out), PhysType::Int64) => {
                let Conv::Timestamp(unit) = conv else {
                    return None;
                };
                whole(enc::delta_into(cur, nn, out, |v| to_ticks(v, unit)))
            }
            (enc::BYTE_STREAM_SPLIT, Buffers::Double(out), PhysType::Double) => {
                enc::split_into(cur, nn, out, f64::from_le_bytes)
            }
            (enc::BYTE_STREAM_SPLIT, Buffers::Double(out), PhysType::Float) => {
                enc::split_into(cur, nn, out, |b| f64::from(f32::from_le_bytes(b)))
            }
            (enc::BYTE_STREAM_SPLIT, Buffers::Int(out), PhysType::Int64) => {
                enc::split_into(cur, nn, out, i64::from_le_bytes)
            }
            _ => return None,
        })
    }

    /// A dictionary-encoded page: `codes` index the dictionary; text is charged per row, as the
    /// load then holds one text per row.
    fn push_codes(
        &mut self,
        codes: &[u32],
        dict: &Dict,
        levels: Option<&Validity>,
        rows: usize,
        budget: &mut Budget,
    ) -> Result<()> {
        let code = |k: usize| -> Result<u32> {
            codes
                .get(k)
                .copied()
                .ok_or_else(|| bad("fewer dictionary indices than values"))
        };
        if matches!(self.conv, Conv::Text | Conv::Uuid) {
            let Buffers::Text(t) = &mut self.buffers else {
                return Err(bad("a dictionary of another type"));
            };
            let Dict::Text(dictionary) = dict else {
                return Err(bad("a dictionary of another type"));
            };
            let entries = dictionary;
            // the page's text is charged in one go; with a code out of the dictionary or a text too long, one
            // by one, to stop at the first
            let (mut total, mut longest, mut inside) = (0usize, 0usize, true);
            for at in codes {
                let len = entries.size(*at as usize);
                inside &= len.is_some();
                total = total.saturating_add(len.unwrap_or(0));
                longest = longest.max(len.unwrap_or(0));
            }
            let fine = inside && longest <= budget.max_value();
            total = if fine { total } else { 0 };
            for at in codes.iter().filter(|_| !fine) {
                let at = *at as usize;
                if at >= entries.len() {
                    return Err(bad("a dictionary index out of range"));
                }
                let len = entries.len_at(at);
                budget.check_value(len)?;
                total = total.checked_add(len).ok_or_else(|| bad("too much text"))?;
            }
            budget.charge(total)?;
            if t.spread_codes(codes, dictionary, total)? {
                self.valid.push_page(levels, codes.len());
                return Ok(());
            }
            if t.entries.is_none() {
                t.start_entries(dictionary, &self.valid)?;
            }
            match levels {
                None => t.codes.extend_from_slice(codes),
                Some(levels) => {
                    let first = t.codes.len();
                    t.codes.extend_from_slice(codes);
                    to_their_rows(&mut t.codes, first, levels);
                }
            }
            self.valid.push_page(levels, codes.len());
            return Ok(());
        }
        let Dict::Phys(p) = dict else {
            return Err(bad("a dictionary of another type"));
        };
        let conv = self.conv;
        let index = |k: usize| -> Result<usize> {
            usize::try_from(code(k)?).map_err(|_| bad("a dictionary index out of range"))
        };
        match self.buffers {
            Buffers::Bool(ref mut values) => {
                push_compact(values, &mut self.valid, levels, codes.len(), |k, _| {
                    match p {
                        Phys::Bool(v) => v.get(index(k)?).copied(),
                        _ => None,
                    }
                    .ok_or_else(|| bad("a dictionary index out of range"))
                })
            }
            Buffers::Int(ref mut values) => {
                push_compact(values, &mut self.valid, levels, codes.len(), |k, _| {
                    int_at(p, index(k)?, conv)
                })
            }
            Buffers::Double(ref mut values) => {
                push_compact(values, &mut self.valid, levels, codes.len(), |k, _| {
                    float_at(p, index(k)?)
                })
            }
            Buffers::Decimal {
                ref mut unscaled,
                ref mut wide,
            } => {
                let scale = match conv {
                    Conv::Decimal(s) => s,
                    _ => 0,
                };
                let base = self.valid.rows();
                push_compact(unscaled, &mut self.valid, levels, codes.len(), |k, row| {
                    let v = match conv {
                        Conv::Decimal(_) => decimal_at(p, index(k)?, scale)?,
                        _ => DecAt::Unscaled(i128::from(int_at(p, index(k)?, conv)? as u64)),
                    };
                    wide_value(v, base.saturating_add(row), wide)
                })
            }
            Buffers::Date(ref mut values) => {
                push_compact(values, &mut self.valid, levels, codes.len(), |k, _| {
                    day_at(p, index(k)?, conv)
                })
            }
            Buffers::Time(ref mut values) => {
                push_compact(values, &mut self.valid, levels, codes.len(), |k, _| {
                    time_at(p, index(k)?, conv)
                })
            }
            Buffers::Timestamp(ref mut values) => {
                push_compact(values, &mut self.valid, levels, codes.len(), |k, _| {
                    timestamp_at(p, index(k)?, conv)
                })
            }
            Buffers::Bytes(ref mut values) => {
                push_compact(values, &mut self.valid, levels, codes.len(), |k, _| {
                    let Phys::Bytes(v) = p else {
                        return Err(bad("values of another physical type"));
                    };
                    let b = v
                        .get(index(k)?)
                        .ok_or_else(|| bad("a dictionary index out of range"))?;
                    budget.value(b.len())?;
                    Ok(b.clone())
                })
            }
            Buffers::Null => {
                for _ in 0..rows {
                    self.valid.push(false);
                }
                Ok(())
            }
            Buffers::Text(_) => Err(bad("a dictionary of another type")),
        }
    }

    /// The column's values as typed buffers.
    pub(crate) fn finish(mut self) -> ColumnValues {
        if let Some(Codes { rows: codes, .. }) = self.codes.take() {
            self.valid = Validity::all(match &self.buffers {
                Buffers::Int(v) | Buffers::Time(v) | Buffers::Timestamp(v) => v.len(),
                Buffers::Double(v) => v.len(),
                Buffers::Date(v) => v.len(),
                Buffers::Decimal { unscaled, .. } => unscaled.len(),
                _ => 0,
            });
            return ColumnValues::Coded {
                entries: Box::new(self.finish()),
                codes,
            };
        }
        if let Some(few) = self.few.as_mut().filter(|few| few.len() > 0) {
            if let Some((numbers, of)) = few.finish() {
                let valid = self.valid;
                return ColumnValues::Few { numbers, of, valid };
            }
            self.stop_few();
        }
        let valid = self.valid;
        match self.buffers {
            Buffers::Null => ColumnValues::Null { rows: valid.rows() },
            Buffers::Bool(values) => ColumnValues::Bool { values, valid },
            Buffers::Int(values) => ColumnValues::Int { values, valid },
            Buffers::Double(values) => ColumnValues::Double { values, valid },
            Buffers::Decimal { unscaled, wide } => ColumnValues::Decimal {
                unscaled,
                wide,
                scale: match self.conv {
                    Conv::Decimal(s) => s,
                    _ => 0,
                },
                valid,
            },
            Buffers::Date(days) => ColumnValues::Date { days, valid },
            Buffers::Time(ticks) => ColumnValues::Time { ticks, valid },
            Buffers::Timestamp(ticks) => ColumnValues::Timestamp { ticks, valid },
            Buffers::Text(t) => ColumnValues::Text(match t.entries {
                Some(entries) if t.few.is_some() => TextValues::Few {
                    entries,
                    used: t.used,
                    codes: t.few.map_or(Over::One(Vec::new()), |few| few.rows),
                    valid,
                },
                Some(entries) => TextValues::Dictionary {
                    entries,
                    codes: t.codes,
                    valid,
                },
                None if t.gaps => TextValues::Pages {
                    parts: t.into_parts(),
                    valid,
                },
                None => TextValues::Plain {
                    offsets: t.offsets,
                    bytes: t.bytes,
                    valid,
                },
            }),
            Buffers::Bytes(values) => ColumnValues::Bytes { values, valid },
        }
    }
}

/// A text page that is not dictionary-encoded.
#[allow(clippy::too_many_arguments)]
fn plain_text(
    t: &mut TextBuffers,
    valid: &mut Validity,
    conv: Conv,
    phys: PhysType,
    cur: &mut Cur,
    encoding: i32,
    levels: Option<&Validity>,
    rows: usize,
    nn: usize,
    budget: &mut Budget,
) -> Result<()> {
    let uuids = conv == Conv::Uuid;
    if t.entries.is_none() {
        t.bytes.reserve(std::mem::take(&mut t.expected));
    }
    if t.gaps {
        let whole = encoding == enc::PLAIN && phys == PhysType::ByteArray && !uuids;
        if whole && t.keep_page(cur, nn, budget)? {
            valid.push_page(levels, nn);
            return Ok(());
        }
        t.close_up(valid)?;
    }
    let first = t.offsets.len();
    let from = t.bytes.len();
    let apart = matches!(encoding, enc::DELTA_LENGTH_BYTE_ARRAY | enc::DELTA_BYTE_ARRAY);
    if t.entries.is_none() && !uuids && apart && phys == PhysType::ByteArray {
        if encoding == enc::DELTA_BYTE_ARRAY {
            // charged as they are built, then for the bytes kept, as the `Value` decode charges them
            enc::delta_byte_array_flat(cur, nn, &mut t.offsets, &mut t.bytes, budget)?;
            budget.charge(t.bytes.len().saturating_sub(from))?;
        } else {
            enc::delta_length_flat(cur, nn, &mut t.offsets, &mut t.bytes, budget)?;
        }
        return place_texts(t, valid, first, levels, rows, nn);
    }
    if t.entries.is_none()
        && !uuids
        && encoding == enc::PLAIN
        && matches!(phys, PhysType::ByteArray | PhysType::Fixed(_))
    {
        // the pages' common case: the values are appended where they are
        enc::plain_flat(phys, cur, nn, &mut t.offsets, &mut t.bytes, budget)?;
        return place_texts(t, valid, first, levels, rows, nn);
    }
    // another encoding, or a dictionary-encoded chunk: decode the page, then place its values
    let mut offsets = vec![0];
    let mut bytes = Vec::new();
    let mut charged = 0usize;
    if !uuids && encoding == enc::PLAIN && matches!(phys, PhysType::ByteArray | PhysType::Fixed(_)) {
        // (the values are charged below, one by one)
        let mut checked = Budget::new(budget.max_value(), usize::MAX);
        enc::plain_flat(phys, cur, nn, &mut offsets, &mut bytes, &mut checked)?;
    } else {
        // `DELTA_BYTE_ARRAY` charges each value as it builds it, so a page of long repeated
        // prefixes cannot build more than the budget; the bytes kept are charged below, as
        // the `Value` decode charges them
        let p = page_phys(cur, encoding, phys, nn, budget)?;
        let Phys::Bytes(v) = &p else {
            return Err(bad("values of another physical type"));
        };
        for b in v {
            budget.check_value(b.len())?;
            charged = charged.saturating_add(b.len());
            // a UUID is its text, as the `Value` decode makes it
            let text = if uuids { uuid(b) } else { String::new() };
            let value: &[u8] = if uuids { text.as_bytes() } else { b };
            let end = bytes.len().saturating_add(value.len());
            bytes.extend_from_slice(value);
            offsets.push(u32::try_from(end).map_err(|_| bad("a column's text is over 4 GiB"))?);
        }
    }
    let Some(entries) = t.entries.as_mut().map(Arc::make_mut) else {
        // the page's bytes are kept as they are
        budget.charge(charged)?;
        let last = t.offsets.last().copied().unwrap_or(0);
        for end in offsets.iter().skip(1) {
            let end = last.checked_add(*end);
            t.offsets
                .push(end.ok_or_else(|| bad("a column's text is over 4 GiB"))?);
        }
        t.bytes.extend_from_slice(&bytes);
        return place_texts(t, valid, first, levels, rows, nn);
    };
    // plain values in a dictionary-encoded chunk: each is an entry of its own
    let code = u32::try_from(entries.len()).ok();
    let codes = code.and_then(|first| Some(first..first.checked_add(u32::try_from(nn).ok()?)?));
    let mut codes = codes.ok_or_else(|| bad("too many text values"))?;
    let mut total = 0usize;
    for k in 0..nn {
        let value = plain_at(&offsets, &bytes, k).ok_or_else(|| bad("a text value out of its buffer"))?;
        budget.check_value(value.len())?;
        total = total.saturating_add(value.len());
    }
    budget.charge(total)?;
    entries.push_all(&offsets, bytes)?;
    match levels {
        None => t.codes.extend(codes),
        Some(levels) => {
            let rows = levels
                .iter()
                .map(|l| if l { codes.next().unwrap_or(0) } else { 0 });
            t.codes.extend(rows);
        }
    }
    valid.push_page(levels, nn);
    Ok(())
}

/// Gives the page's `rows` rows the `nn` values whose ends were appended to `t.offsets` from `first`
/// on: a blank row's text is empty, and ends where the one before it does.
fn place_texts(
    t: &mut TextBuffers,
    valid: &mut Validity,
    first: usize,
    levels: Option<&Validity>,
    rows: usize,
    nn: usize,
) -> Result<()> {
    valid.push_page(levels, nn);
    let Some(levels) = levels else {
        return if nn == rows {
            Ok(())
        } else {
            Err(bad("a page's null count differs from its levels"))
        };
    };
    // the ends to their rows, the last first
    let mut left = first.saturating_add(nn);
    if t.offsets.len() != left {
        return Err(bad("fewer values than definition levels"));
    }
    t.offsets.resize(first.saturating_add(levels.rows()), 0);
    let offsets = t.offsets.as_mut_slice();
    for (row, level) in levels.iter().enumerate().rev() {
        // the end of the last value of the rows up to this one
        let end = left.checked_sub(1).and_then(|at| offsets.get(at)).copied();
        if let Some(slot) = offsets.get_mut(first.saturating_add(row)) {
            *slot = end.unwrap_or(0);
        }
        if level {
            left = left.saturating_sub(1);
        }
    }
    Ok(())
}

/// Adds `rows` blank rows (a page without values).
fn push_blanks(buffers: &mut Buffers, valid: &mut Validity, rows: usize) {
    for _ in 0..rows {
        valid.push(false);
        if let Buffers::Text(t) = buffers {
            if let Some(few) = &mut t.few {
                each_width!(&mut few.rows, codes => codes.push(Code::of(0)));
            } else if t.entries.is_some() {
                t.codes.push(0);
            } else if !t.gaps {
                let end = t.offsets.last().copied().unwrap_or(0);
                t.offsets.push(end);
            }
        }
    }
}

/// The dictionary entries that a page's indices of `w` bits name, `n.1` after the first `n.0`, appended to `out`.
fn entries<T: Copy + Default>(
    cur: &mut Cur,
    w: u32,
    n: (usize, usize),
    dict: &[T],
    out: &mut Vec<T>,
) -> Result<()> {
    enc::hybrid_into(cur, w, n, out, |code| dict.get(code as usize).copied())
}

/// The indices of a page, of `w` bits, those of `nn.1` values after the first `nn.0`.
struct Indices<'a, 'b> {
    cur: &'a mut Cur<'b>,
    w: u32,
    nn: (usize, usize),
}

impl few::Placed for Indices<'_, '_> {
    fn read<T: Copy + Default>(self, rows: &mut Vec<T>, over: &[T]) -> Result<()> {
        entries(self.cur, self.w, self.nn, over, rows)
    }
}

/// Puts the `nn` values `val` gives into `buf`, one per row the levels say holds a value.
fn push_compact<T>(
    buf: &mut Vec<T>,
    valid: &mut Validity,
    levels: Option<&Validity>,
    nn: usize,
    mut val: impl FnMut(usize, usize) -> Result<T>,
) -> Result<()> {
    match levels {
        None => {
            for k in 0..nn {
                valid.push(true);
                buf.push(val(k, k)?);
            }
        }
        Some(levels) => {
            let mut k = 0usize;
            for (row, level) in levels.iter().enumerate() {
                if level {
                    valid.push(true);
                    buf.push(val(k, row)?);
                    k += 1;
                } else {
                    valid.push(false);
                }
            }
            if k != nn {
                return Err(bad("a page's null count differs from its levels"));
            }
        }
    }
    Ok(())
}

/// An integer of a page's or a dictionary's values.
fn int_at(p: &Phys, i: usize, conv: Conv) -> Result<i64> {
    Ok(match p {
        Phys::I32(v) => {
            let v = *v
                .get(i)
                .ok_or_else(|| bad("fewer values than definition levels"))?;
            match conv {
                Conv::UInt32 => i64::from(v as u32),
                _ => i64::from(v),
            }
        }
        Phys::I64(v) => *v
            .get(i)
            .ok_or_else(|| bad("fewer values than definition levels"))?,
        _ => return Err(bad("values of another physical type")),
    })
}

/// A date of a page's or a dictionary's values.
fn day_at(p: &Phys, i: usize, conv: Conv) -> Result<i32> {
    i32::try_from(int_at(p, i, conv)?).map_err(|_| bad("a date out of range"))
}

fn float_at(p: &Phys, i: usize) -> Result<f64> {
    Ok(match p {
        Phys::F32(v) => f64::from(
            *v.get(i)
                .ok_or_else(|| bad("fewer values than definition levels"))?,
        ),
        Phys::F64(v) => *v
            .get(i)
            .ok_or_else(|| bad("fewer values than definition levels"))?,
        Phys::Bytes(v) => {
            let b = v
                .get(i)
                .ok_or_else(|| bad("fewer values than definition levels"))?;
            half(b).ok_or_else(|| bad("a half-precision number of another length"))?
        }
        _ => return Err(bad("values of another physical type")),
    })
}

/// A decimal of a page's or a dictionary's values.
enum DecAt {
    Unscaled(i128),
    Wide(f64),
}

fn decimal_at(p: &Phys, i: usize, scale: u32) -> Result<DecAt> {
    match p {
        Phys::Bytes(v) => {
            let b = v
                .get(i)
                .ok_or_else(|| bad("fewer values than definition levels"))?;
            Ok(match decimal_bytes(b, scale) {
                Value::Decimal { unscaled, .. } => DecAt::Unscaled(unscaled),
                Value::Double(x) => DecAt::Wide(x),
                _ => return Err(bad("a decimal of another type")),
            })
        }
        other => Ok(DecAt::Unscaled(i128::from(int_at(other, i, Conv::Int)?))),
    }
}

/// A decimal value: the buffer's unscaled value, or a wide value kept by row.
fn wide_value(v: DecAt, row: usize, wide: &mut Vec<(u32, f64)>) -> Result<i128> {
    match v {
        DecAt::Unscaled(v) => Ok(v),
        DecAt::Wide(x) => {
            wide.push((u32::try_from(row).map_err(|_| bad("too many values"))?, x));
            Ok(0)
        }
    }
}

/// A time of day of a page's or a dictionary's values.
fn time_at(p: &Phys, i: usize, conv: Conv) -> Result<i64> {
    let Conv::Time(unit) = conv else {
        return Err(bad("a time of another type"));
    };
    match time(int_at(p, i, conv)?, unit)? {
        Value::Time(ms) => Ok(ms),
        _ => Err(bad("a time of another type")),
    }
}

/// A timestamp of a page's or a dictionary's values.
fn timestamp_at(p: &Phys, i: usize, conv: Conv) -> Result<i64> {
    match conv {
        Conv::Int96 => {
            let Phys::I96(v) = p else {
                return Err(bad("values of another physical type"));
            };
            let b = v
                .get(i)
                .ok_or_else(|| bad("fewer values than definition levels"))?;
            let Value::Timestamp(ms) = int96(b)? else {
                return Err(bad("a timestamp of another type"));
            };
            Ok(ms)
        }
        Conv::Timestamp(unit) => Ok(to_ticks(int_at(p, i, conv)?, unit)),
        _ => Err(bad("a timestamp of another type")),
    }
}
