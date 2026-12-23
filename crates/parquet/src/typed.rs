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

use crate::column::{Conv, Leaf, Target, decimal_bytes, int96, page_phys, time, to_millis, uuid};
use crate::encoding::{self as enc, Cur, Phys, PhysType};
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
    fn push_page(&mut self, levels: Option<&[u32]>, n: usize) {
        match levels {
            None => self.push_valid(n),
            Some(levels) => levels.iter().for_each(|l| self.push(*l == 1)),
        }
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

/// A text column's rows: a dictionary and one code per row, or the rows' bytes in one buffer.
#[derive(Debug, Clone, PartialEq)]
pub enum TextValues {
    /// A dictionary decoded once and one code per row into it; a blank row's code is 0.
    Dictionary {
        entries: Vec<String>,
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
}

impl TextValues {
    /// The rows described.
    pub fn rows(&self) -> usize {
        self.validity().rows()
    }

    /// Which rows hold a value.
    pub fn validity(&self) -> &Validity {
        match self {
            TextValues::Dictionary { valid, .. } | TextValues::Plain { valid, .. } => valid,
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
    /// Milliseconds since midnight.
    Time {
        millis: Vec<i64>,
        valid: Validity,
    },
    /// Milliseconds since 1970-01-01T00:00 (UTC for a timestamp adjusted to UTC).
    Timestamp {
        millis: Vec<i64>,
        valid: Validity,
    },
    Text(TextValues),
    Bytes {
        values: Vec<Vec<u8>>,
        valid: Validity,
    },
    /// Rows given by their codes ([`crate::Reader::read_group_coded`] only): 0 for a blank row, else
    /// one more than the place of its value in `entries`, integers, doubles, decimals or dates
    /// without a blank, in the order the rows first use them (then any no row uses).
    Coded {
        entries: Box<ColumnValues>,
        codes: Vec<u32>,
    },
}

/// The value of each row that `codes` does not say is blank.
fn decoded<T: Copy>(entries: &[T], codes: &[u32]) -> Vec<T> {
    let entry = |code: &u32| entries.get((*code as usize).checked_sub(1)?).copied();
    codes.iter().filter_map(entry).collect()
}

impl ColumnValues {
    /// One value per row that holds one, of a column given by its codes; another column as it is.
    pub fn decode(self) -> ColumnValues {
        let ColumnValues::Coded { entries, codes } = self else {
            return self;
        };
        let mut valid = Validity::default();
        codes.iter().for_each(|code| valid.push(*code != 0));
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
            | ColumnValues::Bytes { valid, .. } => valid.rows(),
        }
    }

    /// How many rows are blank.
    pub fn nulls(&self) -> usize {
        match self {
            ColumnValues::Null { rows } => *rows,
            ColumnValues::Coded { codes, .. } => codes.iter().filter(|code| **code == 0).count(),
            ColumnValues::Text(t) => t.validity().nulls(),
            ColumnValues::Bool { valid, .. }
            | ColumnValues::Int { valid, .. }
            | ColumnValues::Double { valid, .. }
            | ColumnValues::Decimal { valid, .. }
            | ColumnValues::Date { valid, .. }
            | ColumnValues::Time { valid, .. }
            | ColumnValues::Timestamp { valid, .. }
            | ColumnValues::Bytes { valid, .. } => valid.nulls(),
        }
    }

    /// The values as [`Value`]s, a blank row being [`Value::Null`].
    pub fn to_values(&self) -> Vec<Value> {
        let rows = self.rows();
        let mut out = Vec::with_capacity(rows);
        match self {
            ColumnValues::Null { .. } => out.resize(rows, Value::Null),
            ColumnValues::Coded { .. } => return self.clone().decode().to_values(),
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
            ColumnValues::Time { millis, valid } => {
                for_each(millis, valid, rows, |v| Value::Time(*v), &mut out);
            }
            ColumnValues::Timestamp { millis, valid } => {
                for_each(millis, valid, rows, |v| Value::Timestamp(*v), &mut out);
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
                    out.push(text.map_or(Value::Null, |s| Value::Text(s.clone())));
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
fn plain_at<'a>(offsets: &[u32], bytes: &'a [u8], row: usize) -> Option<&'a [u8]> {
    let start = usize::try_from(*offsets.get(row)?).ok()?;
    let end = usize::try_from(*offsets.get(row.checked_add(1)?)?).ok()?;
    bytes.get(start..end)
}

/// A column chunk's dictionary: text entries (held by the builder), the column's own values where
/// each entry has one, or the physical values.
pub(crate) enum Dict {
    Text,
    Ints(Vec<i64>),
    Doubles(Vec<f64>),
    Days(Vec<i32>),
    Decimals(Vec<i128>),
    Phys(Phys),
}

/// Rows reserved for a column at most before any is read (a file may announce more than it
/// holds).
const RESERVED: usize = 1 << 20;

/// The rows for each entry of a dictionary from which a column is given by its codes.
const ROWS_PER_ENTRY: usize = 32;

/// A text column's buffers while a chunk is decoded.
struct TextBuffers {
    /// The dictionary's entries, once its page has been read.
    entries: Option<Vec<String>>,
    /// One code per row (when a dictionary page was read).
    codes: Vec<u32>,
    /// The end of each plain value; the first entry is 0.
    offsets: Vec<u32>,
    bytes: Vec<u8>,
}

impl TextBuffers {
    fn new() -> Self {
        Self {
            entries: None,
            codes: Vec::new(),
            offsets: vec![0],
            bytes: Vec::new(),
        }
    }

    /// Turns the plain values read before the dictionary page into entries from `base` on (the
    /// specification puts the dictionary page first; a file that does not is still read).
    fn plain_to_entries(&mut self, base: usize) -> Result<Vec<String>> {
        let rows = self.offsets.len().saturating_sub(1);
        let mut entries = Vec::with_capacity(rows);
        for row in 0..rows {
            let b = plain_at(&self.offsets, &self.bytes, row)
                .ok_or_else(|| bad("a text value out of its buffer"))?;
            entries.push(String::from_utf8_lossy(b).into_owned());
            let code = base
                .checked_add(row)
                .and_then(|c| u32::try_from(c).ok())
                .ok_or_else(|| bad("too many text values"))?;
            self.codes.push(code);
        }
        self.offsets = vec![0];
        self.bytes = Vec::new();
        Ok(entries)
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
    rows: Vec<u32>,
}

impl Codes {
    /// A page's `nn` indices of `w` bits into `dict`; an entry met for the first time goes to
    /// `used`.
    fn page<T: Copy>(
        &mut self,
        cur: &mut Cur,
        w: u32,
        nn: usize,
        dict: &[T],
        used: &mut Vec<T>,
        levels: Option<&[u32]>,
    ) -> Result<()> {
        let first = self.rows.len();
        let places = &mut self.places;
        enc::hybrid_into(cur, w, nn, &mut self.rows, |index| {
            let place = places.get_mut(index as usize)?;
            if *place == 0 {
                used.push(*dict.get(index as usize)?);
                *place = u32::try_from(used.len()).ok()?;
            }
            Some(*place)
        })?;
        let Some(levels) = levels else {
            return Ok(());
        };
        // the codes to their rows, the last first
        self.rows.resize(first.saturating_add(levels.len()), 0);
        let rows = self.rows.get_mut(first..).unwrap_or_default();
        let mut left = nn;
        for (row, level) in levels.iter().enumerate().rev() {
            let code = if *level == 1 {
                left = left
                    .checked_sub(1)
                    .ok_or_else(|| bad("fewer values than definition levels"))?;
                rows.get(left).copied().unwrap_or(0)
            } else {
                0
            };
            if let Some(slot) = rows.get_mut(row) {
                *slot = code;
            }
        }
        Ok(())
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
            Conv::Float => Buffers::Double(Vec::with_capacity(rows)),
            Conv::Decimal(_) | Conv::UInt64 => Buffers::Decimal {
                unscaled: Vec::new(),
                wide: Vec::new(),
            },
            Conv::Date => Buffers::Date(Vec::with_capacity(rows)),
            Conv::Time(_) => Buffers::Time(Vec::new()),
            Conv::Timestamp(_) | Conv::Int96 => Buffers::Timestamp(Vec::new()),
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
        }
    }

    /// Starts to keep codes, when the column may be given by them, its dictionary comes before
    /// its rows and is small beside them (each entry a load keeps is looked up once).
    fn start_codes(&mut self, dict: &Dict) {
        let len = match dict {
            Dict::Ints(d) if matches!(self.buffers, Buffers::Int(_)) => d.len(),
            Dict::Doubles(d) => d.len(),
            Dict::Days(d) => d.len(),
            Dict::Decimals(d) => d.len(),
            _ => return,
        };
        let Some(rows) = self.coded else {
            return;
        };
        if self.valid.rows() == 0 && len <= rows / ROWS_PER_ENTRY {
            self.codes = Some(Codes {
                places: vec![0; len],
                rows: Vec::with_capacity(rows.min(RESERVED)),
            });
        }
    }

    /// Goes on with one value per row that holds one, from the codes kept so far.
    fn stop_codes(&mut self) {
        let Some(Codes { rows, .. }) = self.codes.take() else {
            return;
        };
        match &mut self.buffers {
            Buffers::Int(v) => *v = decoded(v, &rows),
            Buffers::Double(v) => *v = decoded(v, &rows),
            Buffers::Date(v) => *v = decoded(v, &rows),
            Buffers::Decimal { unscaled, .. } => *unscaled = decoded(unscaled, &rows),
            _ => {}
        }
    }
}

impl Target for AsTyped {
    type Dict = Dict;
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
                let mut entries = Vec::with_capacity(v.len());
                for b in v {
                    budget.value(b.len())?;
                    entries.push(match self.conv {
                        Conv::Uuid => uuid(b),
                        _ => String::from_utf8_lossy(b).into_owned(),
                    });
                }
                let Buffers::Text(t) = &mut self.buffers else {
                    return Err(bad("a dictionary of another type"));
                };
                let prior = t.plain_to_entries(entries.len())?;
                entries.extend(prior);
                t.entries = Some(entries);
                Ok(Dict::Text)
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
                    Conv::Timestamp(_) => Dict::Ints(
                        values
                            .map(|i| timestamp_at(&phys, i, conv))
                            .collect::<Result<_>>()?,
                    ),
                    Conv::Float => Dict::Doubles(values.map(|i| float_at(&phys, i)).collect::<Result<_>>()?),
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
        levels: Option<&[u32]>,
        nn: usize,
        dict: Option<&Dict>,
        budget: &mut Budget,
    ) -> Result<()> {
        let rows = levels.map_or(nn, <[u32]>::len);
        if nn == 0 {
            // no values: the `Value` decode reads nothing from such a page (not even a
            // dictionary page's bit width)
            push_blanks(&mut self.buffers, &mut self.valid, rows);
            if let Some(codes) = &mut self.codes {
                codes.rows.resize(self.valid.rows(), 0);
            }
            return Ok(());
        }
        let indices = matches!(encoding, enc::PLAIN_DICTIONARY | enc::RLE_DICTIONARY);
        if !indices {
            self.stop_codes();
        }
        if indices {
            let Some(dict) = dict else {
                return Err(bad("a dictionary-encoded page without a dictionary page"));
            };
            let w = u32::from(*cur.take(1)?.first().ok_or_else(|| bad("truncated"))?);
            if let Some(codes) = &mut self.codes {
                match (&mut self.buffers, dict) {
                    (Buffers::Int(used), Dict::Ints(d)) => codes.page(cur, w, nn, d, used, levels)?,
                    (Buffers::Double(used), Dict::Doubles(d)) => codes.page(cur, w, nn, d, used, levels)?,
                    (Buffers::Date(used), Dict::Days(d)) => codes.page(cur, w, nn, d, used, levels)?,
                    (Buffers::Decimal { unscaled, .. }, Dict::Decimals(d)) => {
                        codes.page(cur, w, nn, d, unscaled, levels)?;
                    }
                    _ => return Err(bad("a dictionary of another type")),
                }
                self.valid.push_page(levels, nn);
                return Ok(());
            }
            // the entries straight into the column where they are its values
            match (&mut self.buffers, dict) {
                (Buffers::Int(out) | Buffers::Timestamp(out), Dict::Ints(d)) => entries(cur, w, nn, d, out)?,
                (Buffers::Double(out), Dict::Doubles(d)) => entries(cur, w, nn, d, out)?,
                (Buffers::Date(out), Dict::Days(d)) => entries(cur, w, nn, d, out)?,
                (Buffers::Decimal { unscaled, .. }, Dict::Decimals(d)) => entries(cur, w, nn, d, unscaled)?,
                _ => {
                    let codes = enc::hybrid(cur, w, nn)?;
                    return self.push_codes(&codes, dict, levels, rows, budget);
                }
            }
            self.valid.push_page(levels, nn);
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
                (Buffers::Date(out), PhysType::Int32, _) => {
                    enc::fixed_into(cur, nn, out, i32::from_le_bytes).map(|()| true)
                }
                _ => Ok(false),
            }?;
            if read {
                self.valid.push_page(levels, nn);
                return Ok(());
            }
        }
        match self.buffers {
            Buffers::Null => {
                push_blanks(&mut self.buffers, &mut self.valid, rows);
                Ok(())
            }
            Buffers::Bool(ref mut values) => {
                let p = page_phys(cur, encoding, self.phys, nn, budget)?;
                let Phys::Bool(v) = p else {
                    return Err(bad("values of another physical type"));
                };
                push_compact(values, &mut self.valid, levels, nn, |k, _| {
                    v.get(k)
                        .copied()
                        .ok_or_else(|| bad("fewer values than definition levels"))
                })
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
                push_compact(values, &mut self.valid, levels, nn, |k, _| {
                    let Value::Time(ms) = time(int_at(&p, k, conv)?, time_unit(conv)?)? else {
                        return Err(bad("a time of another type"));
                    };
                    Ok(ms)
                })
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

    /// Keeps the first `rows` rows (a page's values after them are not kept).
    fn truncate(&mut self, rows: usize) {
        let have = self.valid.rows();
        if rows >= have {
            return;
        }
        if let Some(codes) = &mut self.codes {
            codes.rows.truncate(rows);
            self.valid.truncate(rows);
            return;
        }
        let mut defined = 0usize;
        for row in rows..have {
            if self.valid.is_valid(row) {
                defined = defined.saturating_add(1);
            }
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
                if t.entries.is_some() {
                    t.codes.truncate(rows);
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
    /// A dictionary-encoded page: `codes` index the dictionary; text is charged per row, as the
    /// load then holds one text per row.
    fn push_codes(
        &mut self,
        codes: &[u32],
        dict: &Dict,
        levels: Option<&[u32]>,
        rows: usize,
        budget: &mut Budget,
    ) -> Result<()> {
        let defined = |row: usize| -> Result<bool> {
            match levels {
                None => Ok(true),
                Some(l) => l
                    .get(row)
                    .map(|x| *x == 1)
                    .ok_or_else(|| bad("fewer levels than values")),
            }
        };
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
            let Dict::Text = dict else {
                return Err(bad("a dictionary of another type"));
            };
            let Some(entries) = &t.entries else {
                return Err(bad("a dictionary-encoded page without a dictionary page"));
            };
            // the whole page's text is checked value by value and charged in one go
            let mut total = 0usize;
            let mut k = 0usize;
            for row in 0..rows {
                if !defined(row)? {
                    continue;
                }
                let s = entries
                    .get(code(k)? as usize)
                    .ok_or_else(|| bad("a dictionary index out of range"))?;
                budget.check_value(s.len())?;
                total = total.checked_add(s.len()).ok_or_else(|| bad("too much text"))?;
                k += 1;
            }
            budget.charge(total)?;
            let mut k = 0usize;
            for row in 0..rows {
                if defined(row)? {
                    t.codes.push(code(k)?);
                    self.valid.push(true);
                    k += 1;
                } else {
                    t.codes.push(0);
                    self.valid.push(false);
                }
            }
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
                    let Value::Time(ms) = time(int_at(p, index(k)?, conv)?, time_unit(conv)?)? else {
                        return Err(bad("a time of another type"));
                    };
                    Ok(ms)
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
                Buffers::Int(v) => v.len(),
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
            Buffers::Time(millis) => ColumnValues::Time { millis, valid },
            Buffers::Timestamp(millis) => ColumnValues::Timestamp { millis, valid },
            Buffers::Text(t) => ColumnValues::Text(match t.entries {
                Some(entries) => TextValues::Dictionary {
                    entries,
                    codes: t.codes,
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
    levels: Option<&[u32]>,
    rows: usize,
    nn: usize,
    budget: &mut Budget,
) -> Result<()> {
    let uuids = conv == Conv::Uuid;
    let flat = t.entries.is_none()
        && !uuids
        && encoding == enc::PLAIN
        && matches!(phys, PhysType::ByteArray | PhysType::Fixed(_));
    if flat && levels.is_none() {
        if nn != rows {
            return Err(bad("a page's null count differs from its levels"));
        }
        // the pages' common case: the values are appended where they are
        enc::plain_flat(phys, cur, nn, &mut t.offsets, &mut t.bytes, budget)?;
        for _ in 0..nn {
            valid.push(true);
        }
        return Ok(());
    }
    // a page with blanks, another encoding, or a dictionary-encoded chunk: decode it, then place
    // its values
    let mut offsets = vec![0];
    let mut bytes = Vec::new();
    let mut charged = 0usize;
    if flat {
        enc::plain_flat(phys, cur, nn, &mut offsets, &mut bytes, budget)?;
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
    if t.entries.is_none() {
        // the page's bytes are kept as they are
        budget.charge(charged)?;
    }
    let mut k = 0usize;
    for row in 0..rows {
        let defined = match levels {
            None => true,
            Some(l) => *l.get(row).ok_or_else(|| bad("fewer levels than values"))? == 1,
        };
        if !defined {
            valid.push(false);
            match &mut t.entries {
                Some(_) => t.codes.push(0),
                None => {
                    let end = t.offsets.last().copied().unwrap_or(0);
                    t.offsets.push(end);
                }
            }
            continue;
        }
        let value = plain_at(&offsets, &bytes, k).ok_or_else(|| bad("a text value out of its buffer"))?;
        k += 1;
        if let Some(entries) = &mut t.entries {
            // a plain value in a dictionary-encoded chunk: its own entry
            budget.value(value.len())?;
            entries.push(String::from_utf8_lossy(value).into_owned());
            let code = entries
                .len()
                .checked_sub(1)
                .and_then(|c| u32::try_from(c).ok())
                .ok_or_else(|| bad("too many text values"))?;
            t.codes.push(code);
        } else {
            let end = t.bytes.len().saturating_add(value.len());
            t.bytes.extend_from_slice(value);
            t.offsets
                .push(u32::try_from(end).map_err(|_| bad("a column's text is over 4 GiB"))?);
        }
        valid.push(true);
    }
    Ok(())
}

/// Adds `rows` blank rows (a page without values).
fn push_blanks(buffers: &mut Buffers, valid: &mut Validity, rows: usize) {
    for _ in 0..rows {
        valid.push(false);
        if let Buffers::Text(t) = buffers {
            if t.entries.is_some() {
                t.codes.push(0);
            } else {
                let end = t.offsets.last().copied().unwrap_or(0);
                t.offsets.push(end);
            }
        }
    }
}

/// The `n` dictionary entries a page's indices of `w` bits name, appended to `out`.
fn entries<T: Copy>(cur: &mut Cur, w: u32, n: usize, dict: &[T], out: &mut Vec<T>) -> Result<()> {
    enc::hybrid_into(cur, w, n, out, |code| dict.get(code as usize).copied())
}

/// Puts the `nn` values `val` gives into `buf`, one per row the levels say holds a value.
fn push_compact<T>(
    buf: &mut Vec<T>,
    valid: &mut Validity,
    levels: Option<&[u32]>,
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
                if *level == 1 {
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

fn time_unit(conv: Conv) -> Result<crate::meta::Unit> {
    match conv {
        Conv::Time(unit) => Ok(unit),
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
        Conv::Timestamp(unit) => Ok(to_millis(int_at(p, i, conv)?, unit)),
        _ => Err(bad("a timestamp of another type")),
    }
}
