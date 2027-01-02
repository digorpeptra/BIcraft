//! A table's rows held as columns of small cells (G248; docs/formats/data-sources.md, *Steps by
//! blocks*).
//!
//! Role: store table column
//!
//! [`Rows`] is what a [`Table`](super::value::Table) holds: its rows as values, as columns, or both,
//! each form made from the other the first time it is asked for. A [`Cells`] column is one tag byte
//! and 64 bits per row, its texts slices of one shared buffer; a value that has no such form (an
//! error, a list, a decimal read from text) stays a [`Value`] beside them ([`tag::ODD`]). Cloning
//! rows copies nothing, so a step that keeps, renames or drops columns costs the same however many
//! rows there are. A cell gives back exactly the value it was made from, the kind of number included.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use bicraft_scan::pool;

use super::decimal::Dec;
use super::fields::Fields;
use super::held::let_go;
use super::lib::lookup::KeyIndex;
use super::value::{Kind, Num, Table, Value};

pub(crate) mod bytes;

/// What the 64 bits of a cell are.
pub(crate) mod tag {
    pub const NULL: u8 = 0;
    pub const LOGICAL: u8 = 1;
    /// `Num::F`: the double's bits.
    pub const DOUBLE: u8 = 2;
    /// Where the text is in the column's buffer (`super::span`).
    pub const TEXT: u8 = 3;
    pub const DATE: u8 = 4;
    pub const DATETIME: u8 = 5;
    pub const TIME: u8 = 6;
    pub const DURATION: u8 = 7;
    /// Any other value: its index among the column's odd values.
    pub const ODD: u8 = 8;
    /// A date and time of offset 0.
    pub const UTC: u8 = 9;
    /// `Num::D` of scale `tag - DECIMAL` (at most 28): the signed mantissa.
    pub const DECIMAL: u8 = 32;
}

/// Longest text a cell's bits can place; a longer one is an odd value.
const MAX_TEXT: usize = (1 << 24) - 1;

/// The bits of a text of `len` bytes at `at`; `None` when they do not fit.
pub(crate) fn span(at: usize, len: usize) -> Option<u64> {
    let at = at as u64;
    (len <= MAX_TEXT && at < (1 << 40)).then_some((at << 24) | len as u64)
}

/// `bits` of a text whose buffer moved `by` bytes further.
pub(crate) fn moved(bits: u64, by: usize) -> u64 {
    bits.wrapping_add((by as u64) << 24)
}

pub(crate) fn text_at(text: &str, bits: u64) -> &str {
    let at = (bits >> 24) as usize;
    text.get(at..at.saturating_add((bits & MAX_TEXT as u64) as usize))
        .unwrap_or("")
}

/// The value of one cell, its text borrowed where it can be; never an odd value.
#[derive(Debug, Clone)]
pub(crate) enum Cell<'a> {
    Null,
    Logical(bool),
    Double(f64),
    /// Signed mantissa and scale.
    Decimal(i64, u8),
    Text(Cow<'a, str>),
    Date(i64),
    DateTime(i64),
    Time(i64),
    Duration(i64),
    /// A `datetimezone` whose offset is 0, as files and databases give them.
    Utc(i64),
}

impl<'a> Cell<'a> {
    /// The cell of `v`; `None` for a value only a [`Value`] holds.
    pub fn of(v: &'a Value) -> Option<Self> {
        Some(match v {
            Value::Null => Cell::Null,
            Value::Logical(b) => Cell::Logical(*b),
            Value::Number(Num::F(x)) => Cell::Double(*x),
            Value::Number(Num::D(d)) => {
                let (m, scale) = d.small()?;
                Cell::Decimal(m, scale)
            }
            Value::Text(t) if t.len() <= MAX_TEXT => Cell::Text(Cow::Borrowed(t)),
            Value::Date(d) => Cell::Date(*d),
            Value::DateTime(ms) => Cell::DateTime(*ms),
            Value::Time(ms) => Cell::Time(*ms),
            Value::Duration(ms) => Cell::Duration(*ms),
            Value::DateTimeZone(ms, 0) => Cell::Utc(*ms),
            _ => return None,
        })
    }

    pub fn value(&self) -> Value {
        match self {
            Cell::Null => Value::Null,
            Cell::Logical(b) => Value::Logical(*b),
            Cell::Double(x) => Value::num(*x),
            Cell::Decimal(m, s) => Value::dec(Dec::of_small(*m, *s)),
            Cell::Text(t) => Value::text(&**t),
            Cell::Date(d) => Value::Date(*d),
            Cell::DateTime(ms) => Value::DateTime(*ms),
            Cell::Time(ms) => Value::Time(*ms),
            Cell::Duration(ms) => Value::Duration(*ms),
            Cell::Utc(ms) => Value::DateTimeZone(*ms, 0),
        }
    }

    /// The kind of the value.
    pub fn kind(&self) -> Kind {
        match self {
            Cell::Null => Kind::Null,
            Cell::Logical(_) => Kind::Logical,
            Cell::Double(_) | Cell::Decimal(..) => Kind::Number,
            Cell::Text(_) => Kind::Text,
            Cell::Date(_) => Kind::Date,
            Cell::DateTime(_) => Kind::DateTime,
            Cell::Time(_) => Kind::Time,
            Cell::Duration(_) => Kind::Duration,
            Cell::Utc(_) => Kind::DateTimeZone,
        }
    }

    /// The number as a double, as [`Num::f`] gives it.
    pub fn double(&self) -> Option<f64> {
        match self {
            Cell::Double(x) => Some(*x),
            Cell::Decimal(m, 0) => Some(*m as f64),
            Cell::Decimal(m, s) => Some(Dec::of_small(*m, *s).to_f64()),
            _ => None,
        }
    }

    /// Whether the two values are equal, as `=` compares them.
    pub fn equals(&self, other: &Cell<'_>) -> bool {
        match (self, other) {
            (Cell::Text(x), Cell::Text(y)) => x == y,
            (Cell::Null, Cell::Null) => true,
            (Cell::Logical(x), Cell::Logical(y)) => x == y,
            (Cell::Date(x), Cell::Date(y))
            | (Cell::DateTime(x), Cell::DateTime(y))
            | (Cell::Time(x), Cell::Time(y))
            | (Cell::Duration(x), Cell::Duration(y))
            | (Cell::Utc(x), Cell::Utc(y)) => x == y,
            (x, y) => x.double().is_some_and(|x| y.double() == Some(x)),
        }
    }

    /// Whether it is a number equal to none.
    pub fn is_nan(&self) -> bool {
        matches!(self, Cell::Double(x) if x.is_nan())
    }

    /// The same cell, its text its own.
    pub fn into_owned(self) -> Cell<'static> {
        match self {
            Cell::Null => Cell::Null,
            Cell::Logical(b) => Cell::Logical(b),
            Cell::Double(x) => Cell::Double(x),
            Cell::Decimal(m, s) => Cell::Decimal(m, s),
            Cell::Text(t) => Cell::Text(Cow::Owned(t.into_owned())),
            Cell::Date(d) => Cell::Date(d),
            Cell::DateTime(ms) => Cell::DateTime(ms),
            Cell::Time(ms) => Cell::Time(ms),
            Cell::Duration(ms) => Cell::Duration(ms),
            Cell::Utc(ms) => Cell::Utc(ms),
        }
    }
}

/// The tags of a column's rows.
#[derive(Debug, Clone)]
pub(crate) enum Tags {
    /// Every row has this one.
    All(u8),
    Each(Vec<u8>),
}

/// The part of a column any thread may read, and a kept step table shares.
#[derive(Debug)]
pub(crate) struct Flat {
    tags: Tags,
    bits: Vec<u64>,
    text: Arc<String>,
    looked: Looked,
}

/// What looking the column's values up again and again keeps (`lib::lookup`).
#[derive(Debug, Default)]
struct Looked {
    /// How many times one was.
    asked: AtomicU32,
    index: OnceLock<Box<KeyIndex>>,
}

/// A column's cells.
#[derive(Debug, Clone)]
pub(crate) struct Cells {
    flat: Arc<Flat>,
    odd: Rc<Vec<Value>>,
}

/// A column's cells as the worker threads read them.
#[derive(Clone, Copy)]
pub(crate) struct View<'a> {
    tags: &'a Tags,
    bits: &'a [u64],
    text: &'a str,
}

impl<'a> View<'a> {
    pub fn tag(&self, row: usize) -> u8 {
        match self.tags {
            Tags::All(t) => *t,
            Tags::Each(v) => v.get(row).copied().unwrap_or(tag::NULL),
        }
    }

    /// The tag of every row, when they have the same.
    pub fn every(&self) -> Option<u8> {
        match self.tags {
            Tags::All(t) => Some(*t),
            Tags::Each(_) => None,
        }
    }

    pub fn bits(&self, row: usize) -> u64 {
        self.bits.get(row).copied().unwrap_or(0)
    }

    /// The text of `row`, whose tag is a text's.
    pub fn text(&self, row: usize) -> &'a str {
        text_at(self.text, self.bits(row))
    }

    /// The cell of `row`; `None` for an odd value.
    #[inline]
    pub fn cell(&self, row: usize) -> Option<Cell<'a>> {
        cell_of(self.tag(row), self.bits(row), self.text)
    }
}

/// The cell of these bits, a text one of `text`'s; `None` for an odd value.
#[inline]
fn cell_of(tag: u8, bits: u64, text: &str) -> Option<Cell<'_>> {
    Some(match tag {
        tag::NULL => Cell::Null,
        tag::LOGICAL => Cell::Logical(bits != 0),
        tag::DOUBLE => Cell::Double(f64::from_bits(bits)),
        tag::TEXT => Cell::Text(Cow::Borrowed(text_at(text, bits))),
        tag::DATE => Cell::Date(bits as i64),
        tag::DATETIME => Cell::DateTime(bits as i64),
        tag::TIME => Cell::Time(bits as i64),
        tag::DURATION => Cell::Duration(bits as i64),
        tag::UTC => Cell::Utc(bits as i64),
        tag::ODD => return None,
        t => Cell::Decimal(bits as i64, t.saturating_sub(tag::DECIMAL)),
    })
}

impl Flat {
    fn new(tags: Tags, bits: Vec<u64>, text: Arc<String>) -> Self {
        let looked = Looked::default();
        Self {
            tags,
            bits,
            text,
            looked,
        }
    }

    /// Notes that a value of the column is looked up; how many times one was before.
    pub fn asked(&self) -> u32 {
        // it need not be exact, and goes no further once it is large
        match self.looked.asked.load(Ordering::Relaxed) {
            n if n < 1000 => self.looked.asked.fetch_add(1, Ordering::Relaxed),
            n => n,
        }
    }

    /// Whether [`Self::index`] was made.
    pub fn is_indexed(&self) -> bool {
        self.looked.index.get().is_some()
    }

    /// The rows by value, made the first time; only of a column without an odd value.
    pub fn index(&self) -> &KeyIndex {
        let make = || Box::new(KeyIndex::of(self.view(), self.bits.len()));
        self.looked.index.get_or_init(make)
    }

    pub fn view(&self) -> View<'_> {
        View {
            tags: &self.tags,
            bits: &self.bits,
            text: &self.text,
        }
    }

    /// The bytes of the texts its rows place.
    pub fn text_bytes(&self) -> usize {
        let len = |b: &u64| (b & MAX_TEXT as u64) as usize;
        match &self.tags {
            Tags::All(tag::TEXT) => self.bits.iter().map(len).sum(),
            Tags::All(_) => 0,
            Tags::Each(tags) => tags
                .iter()
                .zip(&self.bits)
                .filter(|(t, _)| **t == tag::TEXT)
                .map(|(_, b)| len(b))
                .sum(),
        }
    }

    /// The buffer its texts are in.
    pub fn buffer(&self) -> &Arc<String> {
        &self.text
    }

    /// The bytes it takes beside that buffer, with the index of its values once there is one.
    pub fn bytes(&self) -> usize {
        let index = self.looked.index.get().map_or(0, |i| i.bytes());
        let tags = match &self.tags {
            Tags::All(_) => 0,
            Tags::Each(tags) => tags.len(),
        };
        self.bits
            .len()
            .saturating_mul(size_of::<u64>())
            .saturating_add(tags)
            .saturating_add(index)
    }

    /// The same cells, their texts alone in a buffer of their own, a text that repeats there once.
    pub fn compact(&self) -> Self {
        let mut text = String::new();
        // where each text met is; none any more once most of them are met once
        let mut met: Option<HashMap<&str, u64>> = Some(HashMap::new());
        let view = self.view();
        let mut texts = 0usize;
        let bits = self
            .bits
            .iter()
            .enumerate()
            .map(|(row, &bits)| {
                if view.tag(row) != tag::TEXT {
                    return bits;
                }
                let t = text_at(&self.text, bits);
                if let Some(at) = met.as_ref().and_then(|m| m.get(t)) {
                    texts += 1;
                    return *at;
                }
                let at = text.len();
                text.push_str(t);
                let at = span(at, t.len()).unwrap_or(0);
                texts += 1;
                if let Some(m) = &mut met {
                    m.insert(t, at);
                    if texts >= MANY_TEXTS && m.len() > texts / 2 {
                        met = None;
                    }
                }
                at
            })
            .collect();
        text.shrink_to_fit();
        Self::new(self.tags.clone(), bits, Arc::new(text))
    }
}

/// From this many texts on, [`Flat::compact`] no longer looks for those met before when more than half
/// of them were not.
const MANY_TEXTS: usize = if cfg!(test) { 8 } else { 4096 };

impl Cells {
    /// The cells `flat`, whose odd values are `odd`.
    pub fn new(flat: Arc<Flat>, odd: Vec<Value>) -> Self {
        Self {
            flat,
            odd: Rc::new(odd),
        }
    }

    /// A column of texts that are slices of `text`, placed by `bits` ([`span`]).
    pub fn texts(text: Arc<String>, bits: Vec<u64>) -> Self {
        let tags = Tags::All(tag::TEXT);
        Self::new(Arc::new(Flat::new(tags, bits, text)), Vec::new())
    }

    /// `rows` nulls.
    pub fn nulls(rows: usize) -> Self {
        let (tags, bits) = (Tags::All(tag::NULL), vec![0; rows]);
        let text = Arc::default();
        Self::new(Arc::new(Flat::new(tags, bits, text)), Vec::new())
    }

    pub fn len(&self) -> usize {
        self.flat.bits.len()
    }

    pub fn flat(&self) -> &Arc<Flat> {
        &self.flat
    }

    pub fn odd(&self) -> &[Value] {
        &self.odd
    }

    /// The cells `flat` whose odd values are those of `self`.
    pub fn with_flat(&self, flat: Flat) -> Self {
        Self {
            flat: Arc::new(flat),
            odd: Rc::clone(&self.odd),
        }
    }

    /// No cell, but the odd values: what is kept beside cells written as bytes.
    pub fn odd_alone(&self) -> Self {
        self.with_flat(Flat::new(Tags::All(tag::NULL), Vec::new(), Arc::default()))
    }

    /// How many rows hold each odd value: none, for one only rows since dropped held.
    pub fn odd_rows(&self) -> Vec<usize> {
        let mut rows = vec![0usize; self.odd.len()];
        if let Tags::All(t) = &self.flat.tags
            && *t != tag::ODD
        {
            return rows;
        }
        let view = self.view();
        for (row, &i) in self.flat.bits.iter().enumerate() {
            if view.tag(row) == tag::ODD
                && let Some(n) = usize::try_from(i).ok().and_then(|i| rows.get_mut(i))
            {
                *n = n.saturating_add(1);
            }
        }
        rows
    }

    pub fn view(&self) -> View<'_> {
        self.flat.view()
    }

    /// The value of `row`; null past the end.
    pub fn value(&self, row: usize) -> Value {
        match self.view().cell(row) {
            Some(c) => c.value(),
            None => self.odd_at(row).cloned().unwrap_or(Value::Null),
        }
    }

    /// The odd value of `row`, when it is one.
    pub fn odd_at(&self, row: usize) -> Option<&Value> {
        if self.view().tag(row) != tag::ODD {
            return None;
        }
        self.odd.get(usize::try_from(self.view().bits(row)).ok()?)
    }

    /// Whether every row's tag is `tag`.
    pub fn is_all(&self, tag: u8) -> bool {
        matches!(self.flat.tags, Tags::All(t) if t == tag)
    }

    /// The column of rows [`View::gather`] or [`View::range`] took from this one.
    fn picked(&self, (tags, bits): (Tags, Vec<u64>)) -> Self {
        Self {
            flat: Arc::new(Flat::new(tags, bits, Arc::clone(&self.flat.text))),
            odd: Rc::clone(&self.odd),
        }
    }

    /// The rows `pick` names, in its order; [`NONE`] gives a null.
    pub fn gather(&self, pick: &[u32]) -> Self {
        self.picked(self.view().gather(pick))
    }
}

impl View<'_> {
    fn gather(&self, pick: &[u32]) -> (Tags, Vec<u64>) {
        let tags = match self.tags {
            Tags::All(t) if !pick.contains(&NONE) => Tags::All(*t),
            _ => Tags::Each(
                pick.iter()
                    .map(|&i| {
                        if i == NONE {
                            tag::NULL
                        } else {
                            self.tag(i as usize)
                        }
                    })
                    .collect(),
            ),
        };
        (tags, pick.iter().map(|&i| self.bits(i as usize)).collect())
    }

    fn range(&self, rows: Range<usize>) -> (Tags, Vec<u64>) {
        let tags = match self.tags {
            Tags::All(t) => Tags::All(*t),
            Tags::Each(t) => Tags::Each(t.get(rows.clone()).unwrap_or_default().to_vec()),
        };
        (tags, self.bits.get(rows).unwrap_or_default().to_vec())
    }
}

/// No row, among picked rows.
pub(crate) const NONE: u32 = u32::MAX;

/// Cells being written, by one worker or the whole column's.
#[derive(Debug, Default)]
pub(crate) struct Builder {
    /// The tag of every row so far, while they agree; `tags` once they do not.
    all: Option<u8>,
    tags: Vec<u8>,
    bits: Vec<u64>,
    text: String,
}

impl Builder {
    pub fn with_capacity(rows: usize) -> Self {
        Self {
            bits: Vec::with_capacity(rows),
            ..Self::default()
        }
    }

    fn put(&mut self, tag: u8, bits: u64) {
        match self.all {
            Some(t) if t == tag => {}
            None if self.bits.is_empty() => self.all = Some(tag),
            Some(t) => {
                self.tags = Vec::with_capacity(self.bits.capacity());
                self.tags.resize(self.bits.len(), t);
                self.all = None;
                self.tags.push(tag);
            }
            None => self.tags.push(tag),
        }
        self.bits.push(bits);
    }

    /// Appends `cell`; `false`, and nothing appended, when a text cannot be placed.
    pub fn push(&mut self, cell: &Cell<'_>) -> bool {
        let (t, bits) = match cell {
            Cell::Null => (tag::NULL, 0),
            Cell::Logical(b) => (tag::LOGICAL, u64::from(*b)),
            Cell::Double(x) => (tag::DOUBLE, x.to_bits()),
            Cell::Decimal(m, s) => (tag::DECIMAL.saturating_add((*s).min(28)), *m as u64),
            Cell::Text(t) => match span(self.text.len(), t.len()) {
                Some(bits) => {
                    self.text.push_str(t);
                    (tag::TEXT, bits)
                }
                None => return false,
            },
            Cell::Date(d) => (tag::DATE, *d as u64),
            Cell::DateTime(ms) => (tag::DATETIME, *ms as u64),
            Cell::Time(ms) => (tag::TIME, *ms as u64),
            Cell::Duration(ms) => (tag::DURATION, *ms as u64),
            Cell::Utc(ms) => (tag::UTC, *ms as u64),
        };
        self.put(t, bits);
        true
    }

    /// The bytes it takes.
    pub fn bytes(&self) -> usize {
        let bits = self.bits.len().saturating_mul(size_of::<u64>());
        bits.saturating_add(self.tags.len())
            .saturating_add(self.text.len())
    }

    /// The cell of `row`, one of those pushed; `None` for an odd value.
    pub fn cell(&self, row: usize) -> Option<Cell<'_>> {
        let tag = self.all.or_else(|| self.tags.get(row).copied());
        cell_of(tag?, self.bits.get(row).copied()?, &self.text)
    }

    /// Drops the rows after the first `len`, but not their texts.
    pub fn truncate(&mut self, len: usize) {
        self.bits.truncate(len);
        self.tags.truncate(len);
        if len == 0 {
            (self.all, self.tags) = (None, Vec::new());
        }
    }

    /// Puts `text` in the buffer without a row, for the rows [`Self::push_placed`] appends; `None` when a
    /// cell cannot place it.
    pub fn place(&mut self, text: &str) -> Option<u64> {
        let bits = span(self.text.len(), text.len())?;
        self.text.push_str(text);
        Some(bits)
    }

    /// Appends the text [`Self::place`] gave `bits` for.
    pub fn push_placed(&mut self, bits: u64) {
        self.put(tag::TEXT, bits);
    }

    /// Appends a row whose value is odd value `i` of the column ([`Cells::odd`]).
    pub fn push_odd(&mut self, i: usize) {
        self.put(tag::ODD, i as u64);
    }

    fn finish(self) -> Flat {
        let tags = match self.all {
            Some(t) => Tags::All(t),
            None => Tags::Each(self.tags),
        };
        Flat::new(tags, self.bits, Arc::new(self.text))
    }
}

/// A column being put together from the workers' parts, in row order.
#[derive(Debug, Default)]
pub(crate) struct Joined {
    out: Builder,
    odd: Vec<Value>,
}

impl Joined {
    pub fn with_capacity(rows: usize) -> Self {
        Self {
            out: Builder::with_capacity(rows),
            odd: Vec::new(),
        }
    }

    pub fn push(&mut self, v: &Value) {
        if !Cell::of(v).is_some_and(|c| self.out.push(&c)) {
            self.out.push_odd(self.odd.len());
            self.odd.push(v.clone());
        }
    }

    pub fn extend<'v>(&mut self, vs: impl Iterator<Item = &'v Value>) {
        vs.for_each(|v| self.push(v));
    }

    /// Appends `cell`.
    pub fn push_cell(&mut self, cell: &Cell<'_>) {
        if !self.out.push(cell) {
            self.push(&cell.value());
        }
    }

    /// Appends a whole number, as `Num::int` makes it.
    pub fn push_int(&mut self, i: i64) {
        // up to 15 digits it is a double
        if (-999_999_999_999_999..=999_999_999_999_999).contains(&i) {
            self.push_cell(&Cell::Double(i as f64));
        } else {
            self.push(&Value::Number(Num::int(i128::from(i))));
        }
    }

    /// Appends the rows of `part`; its odd rows take the next values of `odd`, in order.
    pub fn append(&mut self, part: Builder, odd: &mut impl Iterator<Item = Value>) {
        let by = self.out.text.len();
        // the usual part: one tag for all its rows, no odd value
        if let Some(t) = part.all
            && t != tag::ODD
            && (self.out.bits.is_empty() || self.out.all == Some(t))
        {
            self.out.all = Some(t);
            if t == tag::TEXT && by > 0 {
                self.out.bits.extend(part.bits.iter().map(|&b| moved(b, by)));
            } else {
                self.out.bits.extend_from_slice(&part.bits);
            }
            self.take_text(part.text);
            return;
        }
        // the part's texts first: an odd row's value may be a text, put after them
        self.take_text(part.text);
        for (i, &bits) in part.bits.iter().enumerate() {
            let t = part
                .all
                .or_else(|| part.tags.get(i).copied())
                .unwrap_or(tag::NULL);
            match t {
                tag::TEXT => self.out.put(t, moved(bits, by)),
                tag::ODD => self.push(&odd.next().unwrap_or(Value::Null)),
                t => self.out.put(t, bits),
            }
        }
    }

    fn take_text(&mut self, text: String) {
        if self.out.text.is_empty() {
            self.out.text = text;
        } else {
            self.out.text.push_str(&text);
        }
    }

    /// Appends texts placed by `spans` in `text`.
    pub fn append_texts(&mut self, text: String, spans: Vec<u64>) {
        if spans.is_empty() {
            return;
        }
        let part = Builder {
            all: Some(tag::TEXT),
            tags: Vec::new(),
            bits: spans,
            text,
        };
        self.append(part, &mut std::iter::empty());
    }

    /// Appends a text placed by `bits` in `text`.
    pub fn push_text(&mut self, text: &str, bits: u64) {
        // what one buffer places, another does
        self.out.push(&Cell::Text(Cow::Borrowed(text_at(text, bits))));
    }

    pub fn finish(self) -> Cells {
        Cells::new(Arc::new(self.out.finish()), self.odd)
    }
}

/// Columns whose parts, none with an odd value, were made by the workers: put together there too, a
/// column each, its parts freed as it is.
pub(crate) fn put_together(columns: Vec<Vec<Builder>>, rows: usize) -> Option<Vec<Rc<Col>>> {
    let columns: Vec<Mutex<Vec<Builder>>> = columns.into_iter().map(Mutex::new).collect();
    let made = pool::map(columns.len(), |i| {
        let parts = columns.get(i)?.lock().ok().map(|mut p| std::mem::take(&mut *p))?;
        let mut out = Joined::with_capacity(rows);
        for p in parts {
            out.append(p, &mut std::iter::empty());
        }
        (out.odd.is_empty() && out.out.bits.len() == rows).then(|| out.out.finish())
    })?;
    let cells = |f: Option<Flat>| Some(Rc::new(Col::Cells(Cells::new(Arc::new(f?), Vec::new()))));
    made.into_iter().map(cells).collect()
}

/// Columns made each of others one after the other: the part `i` of a column has `lens[i]` rows,
/// nulls where it is `None`. On the workers, a column each.
pub(crate) fn concat<'c>(columns: &[Vec<Option<&'c Cells>>], lens: &[usize]) -> Vec<Cells> {
    // each part's cells, the bytes of its texts, and how many odd values come before its own
    let parts: Vec<Vec<Option<(View<'_>, usize, u64)>>> = columns
        .iter()
        .map(|parts| {
            let mut odd = 0u64;
            let part = |c: Option<&'c Cells>| {
                let c = c?;
                let before = odd;
                odd = odd.saturating_add(c.odd.len() as u64);
                Some((c.view(), c.flat.text_bytes(), before))
            };
            parts.iter().copied().map(part).collect()
        })
        .collect();
    let rows = lens.iter().fold(0usize, |n, l| n.saturating_add(*l));
    let one = |i: usize| {
        let mut out = Builder::with_capacity(rows);
        for (part, &rows) in parts.get(i).into_iter().flatten().zip(lens) {
            let Some((v, bytes, odd)) = part else {
                (0..rows).for_each(|_| out.put(tag::NULL, 0));
                continue;
            };
            let by = out.text.len();
            // the whole buffer, unless most of it is of rows since dropped
            let whole = v.text.len() / 2 <= *bytes;
            if whole {
                out.text.push_str(v.text);
            }
            for row in 0..rows {
                match (v.tag(row), v.bits(row)) {
                    (tag::TEXT, bits) if whole => out.put(tag::TEXT, moved(bits, by)),
                    (tag::TEXT, bits) => {
                        out.push(&Cell::Text(Cow::Borrowed(text_at(v.text, bits))));
                    }
                    (tag::ODD, bits) => out.put(tag::ODD, bits.saturating_add(*odd)),
                    (t, bits) => out.put(t, bits),
                }
            }
        }
        out.finish()
    };
    let n = columns.len();
    let made = pool::map(n, one).unwrap_or_else(|| (0..n).map(one).collect());
    made.into_iter()
        .zip(columns)
        .map(|(flat, parts)| {
            let odd = parts.iter().flatten().flat_map(|c| c.odd.iter().cloned());
            Cells::new(Arc::new(flat), odd.collect())
        })
        .collect()
}

/// The rows of `parts`, tables of the same `width` columns, one after the other; the texts of rows since
/// dropped are let go, and a column's parts once it is made. `None` when a column holds what has no cells.
pub(crate) fn stack(parts: Vec<Rows>, width: usize) -> Option<Rows> {
    let lens: Vec<usize> = parts.iter().map(Rows::len).collect();
    let rows = lens.iter().fold(0usize, |n, l| n.saturating_add(*l));
    let held: Vec<Cols> = parts
        .iter()
        .map(|p| p.cols(width).map(Rc::clone))
        .collect::<Option<_>>()?;
    drop(parts);
    let mut of: Vec<Vec<Option<Rc<Col>>>> = (0..width).map(|_| Vec::with_capacity(held.len())).collect();
    for cols in held {
        for (out, c) in of.iter_mut().zip(cols.iter()) {
            out.push(Some(Rc::clone(c)));
        }
    }
    let mut out = Vec::with_capacity(width);
    // a few columns at a time: the parts of the others are not doubled meanwhile
    for some in of.chunks_mut(STACKED) {
        let cells: Vec<Vec<Cow<'_, Cells>>> = some
            .iter()
            .map(|parts| parts.iter().map(|c| c.as_ref()?.cells()).collect::<Option<_>>())
            .collect::<Option<_>>()?;
        let cells: Vec<Vec<Option<&Cells>>> = cells
            .iter()
            .map(|parts| parts.iter().map(|c| Some(&**c)).collect())
            .collect();
        let made = concat(&cells, &lens);
        some.iter_mut().for_each(Vec::clear);
        out.extend(made.into_iter().map(|c| Rc::new(Col::Cells(c))));
    }
    Some(Rows::of_cols(rows, out))
}

/// The rows of a table of `width` columns to hold after others are read: its cells alone, without the rows or
/// the texts of the table they were picked from. `None` when a column holds what has no cells.
pub(crate) fn own(rows: &Rows, width: usize) -> Option<Rows> {
    let cols = rows.cols(width)?;
    ready(cols.iter());
    let one = |c: &Rc<Col>| {
        let cells = c.cells()?;
        let (all, used) = (cells.flat.text.len(), cells.flat.text_bytes());
        if all / 2 > used {
            return concat(&[vec![Some(&*cells)]], &[cells.len()]).pop();
        }
        Some(cells.into_owned())
    };
    let made = cols.iter().map(|c| Some(Rc::new(Col::Cells(one(c)?))));
    Some(Rows::of_cols(rows.len(), made.collect::<Option<_>>()?))
}

/// Columns [`stack`] makes at a time.
const STACKED: usize = 4;

/// One column of a table held as columns.
#[derive(Debug)]
pub(crate) enum Col {
    Cells(Cells),
    /// The rows named of another column: a group's rows, whose columns are read only if an
    /// aggregation uses them.
    Pick(Rc<Col>, Rc<Vec<u32>>),
    /// Rows of another column of cells too, made once the column is read: most steps that keep or order rows
    /// are followed by some that read few of the columns.
    Later(Later),
    Nested(Nested),
    Lists(Lists),
    /// Records, or lists of one length, a column a field.
    Fields(Fields),
}

/// The numbers of the rows a column takes of another, shared by the columns that take the same.
type Picked = Rc<Vec<u32>>;

/// The rows named of another column, its cells made the first time they are asked for.
#[derive(Debug)]
pub(crate) struct Later {
    /// A column of cells, never one that waits for its own.
    of: Rc<Col>,
    rows: Picked,
    made: OnceCell<Cells>,
}

impl AsRef<Col> for Col {
    fn as_ref(&self) -> &Col {
        self
    }
}

impl Later {
    /// The values it holds that have no cell, its own or the other column's: none when there is none.
    fn has_odd(&self) -> bool {
        self.made
            .get()
            .map_or_else(|| self.of.has_odd(), |c| !c.odd.is_empty())
    }
}

/// A column of lists held as the cells of their items, one list after the other: what a splitter makes of
/// texts.
#[derive(Debug)]
pub(crate) struct Lists {
    pub items: Rc<Cells>,
    /// List `l` is `items[starts[l]..starts[l + 1]]`.
    pub starts: Rc<Vec<u32>>,
    /// Each row's list; [`NONE`]: a null.
    pub list: Vec<u32>,
}

impl Lists {
    /// Where the items of `row` are; `None`: it is a null.
    pub fn of(&self, row: usize) -> Option<Range<usize>> {
        let l = self.list.get(row).copied().filter(|l| *l != NONE)? as usize;
        Some(*self.starts.get(l)? as usize..*self.starts.get(l.checked_add(1)?)? as usize)
    }

    fn value(&self, row: usize) -> Value {
        self.of(row).map_or(Value::Null, |items| {
            Value::list(items.map(|i| self.items.value(i)).collect())
        })
    }
}

/// The column `Table.NestedJoin` adds: each row's table is made when it is read.
#[derive(Debug)]
pub(crate) struct Nested {
    pub right: Rc<Table>,
    /// Each row's group of matching right rows; [`NONE`]: no match.
    pub group: Vec<u32>,
    /// Group `g` is `rows[starts[g]..starts[g + 1]]`.
    pub starts: Arc<Vec<u32>>,
    pub rows: Arc<Vec<u32>>,
}

/// The rows a [`Nested`] column matches, as the workers read them.
#[derive(Clone, Copy)]
pub(crate) struct Hits<'a> {
    group: &'a [u32],
    starts: &'a [u32],
    rows: &'a [u32],
}

impl Nested {
    /// The right rows matching `row`.
    pub fn hits(&self, row: usize) -> &[u32] {
        self.all_hits().of(row)
    }

    /// The right rows matching each row.
    pub fn all_hits(&self) -> Hits<'_> {
        Hits {
            group: &self.group,
            starts: &self.starts,
            rows: &self.rows,
        }
    }
}

impl<'a> Hits<'a> {
    /// Those of `row`.
    pub fn of(&self, row: usize) -> &'a [u32] {
        let at = |g: usize| self.starts.get(g).map(|&s| s as usize);
        match self.group.get(row) {
            Some(&g) if g != NONE => match (at(g as usize), at(g as usize + 1)) {
                (Some(a), Some(z)) => self.rows.get(a..z).unwrap_or_default(),
                _ => &[],
            },
            _ => &[],
        }
    }
}

impl Col {
    pub fn value(&self, row: usize) -> Value {
        match self {
            Col::Cells(c) => c.value(row),
            Col::Pick(of, pick) => pick.get(row).map_or(Value::Null, |&i| of.value(i as usize)),
            Col::Later(l) => match (l.made.get(), l.rows.get(row)) {
                (Some(c), _) => c.value(row),
                (None, Some(&i)) if i != NONE => l.of.value(i as usize),
                (None, _) => Value::Null,
            },
            Col::Nested(n) => {
                let hits: Vec<usize> = n.hits(row).iter().map(|&i| i as usize).collect();
                Value::table(super::lib::table::sub_table(&n.right, &hits))
            }
            Col::Lists(l) => l.value(row),
            Col::Fields(f) => f.value(row),
        }
    }

    /// The column's cells; `None` for nested tables.
    pub fn cells(&self) -> Option<Cow<'_, Cells>> {
        match self {
            Col::Cells(c) => Some(Cow::Borrowed(c)),
            Col::Pick(of, pick) => Some(Cow::Owned(of.cells()?.gather(pick))),
            Col::Later(l) => {
                if l.made.get().is_none() {
                    let made = l.of.cells()?.gather(&l.rows);
                    let _ = l.made.set(made);
                }
                l.made.get().map(Cow::Borrowed)
            }
            Col::Nested(_) => None,
            Col::Lists(l) => {
                let mut out = Joined::with_capacity(l.list.len());
                (0..l.list.len()).for_each(|row| out.push(&l.value(row)));
                Some(Cow::Owned(out.finish()))
            }
            Col::Fields(f) => {
                let mut out = Joined::with_capacity(f.len());
                (0..f.len()).for_each(|row| out.push(&f.value(row)));
                Some(Cow::Owned(out.finish()))
            }
        }
    }

    /// The column's cells when it holds them, or will once they are made; `None` when each call would make
    /// them again.
    pub fn kept_cells(&self) -> Option<&Cells> {
        match self {
            Col::Cells(c) => Some(c),
            Col::Later(l) => {
                self.cells()?;
                l.made.get()
            }
            _ => None,
        }
    }

    /// How many rows the cells it holds are of.
    fn held(&self) -> usize {
        match self {
            Col::Cells(c) => c.len(),
            _ => 0,
        }
    }

    /// Whether some value, of a row or of one a step dropped, may have no cell.
    pub fn has_odd(&self) -> bool {
        match self {
            Col::Cells(c) => !c.odd.is_empty(),
            Col::Pick(of, _) => of.has_odd(),
            Col::Later(l) => l.has_odd(),
            Col::Nested(_) | Col::Lists(_) | Col::Fields(_) => true,
        }
    }

    /// The tables of a join, when the column holds them.
    pub fn nested(&self) -> Option<&Nested> {
        match self {
            Col::Nested(n) => Some(n),
            _ => None,
        }
    }

    /// Whether the column holds the tables of a join.
    pub fn is_nested(&self) -> bool {
        match self {
            Col::Cells(_) | Col::Later(_) | Col::Lists(_) | Col::Fields(_) => false,
            Col::Pick(of, _) => of.is_nested(),
            Col::Nested(_) => true,
        }
    }

    /// The rows `pick` names, in its order. [`NONE`] gives a null (never asked of nested tables).
    pub fn gather(&self, pick: &[u32]) -> Col {
        match self {
            Col::Cells(c) => Col::Cells(c.gather(pick)),
            Col::Pick(of, at) => of.gather(&through(at, pick)),
            Col::Later(l) => match l.made.get() {
                Some(c) => Col::Cells(c.gather(pick)),
                None => Col::Later(Later {
                    of: Rc::clone(&l.of),
                    rows: Rc::new(through(&l.rows, pick)),
                    made: OnceCell::new(),
                }),
            },
            Col::Nested(n) => Col::Nested(Nested {
                right: Rc::clone(&n.right),
                group: pick
                    .iter()
                    .map(|&i| n.group.get(i as usize).copied().unwrap_or(NONE))
                    .collect(),
                starts: Arc::clone(&n.starts),
                rows: Arc::clone(&n.rows),
            }),
            Col::Lists(l) => Col::Lists(Lists {
                items: Rc::clone(&l.items),
                starts: Rc::clone(&l.starts),
                list: pick
                    .iter()
                    .map(|&i| l.list.get(i as usize).copied().unwrap_or(NONE))
                    .collect(),
            }),
            Col::Fields(f) => Col::Fields(f.gather(pick)),
        }
    }
}

/// The columns of a table, shared by the tables that keep them.
pub(crate) type Cols = Rc<Vec<Rc<Col>>>;

/// Fewest rows worth waking the pool for.
const MANY: usize = if cfg!(test) { 20 } else { 1 << 12 };

/// Every column of `cols` with other rows, `rows` of them: `plain` gives them for a column of
/// cells, on the workers, and `other` for the others.
fn each_col(
    cols: &[Rc<Col>],
    rows: usize,
    plain: impl Fn(View<'_>) -> (Tags, Vec<u64>) + Sync,
    other: impl Fn(&Col) -> Col,
) -> Vec<Rc<Col>> {
    let views: Vec<Option<View<'_>>> = cols
        .iter()
        .map(|c| match &**c {
            Col::Cells(c) => Some(c.view()),
            _ => None,
        })
        .collect();
    let one = |i: usize| views.get(i).copied().flatten().map(&plain);
    let made = (rows >= MANY && cols.len() > 1)
        .then(|| pool::map(cols.len(), one))
        .flatten();
    let mut made = made
        .unwrap_or_else(|| (0..cols.len()).map(one).collect())
        .into_iter();
    cols.iter()
        .map(|c| match (&**c, made.next().flatten()) {
            (Col::Cells(c), Some(p)) => Rc::new(Col::Cells(c.picked(p))),
            _ => Rc::new(other(c)),
        })
        .collect()
}

/// The rows `pick` names among `rows`; [`NONE`] past the end.
fn through(rows: &[u32], pick: &[u32]) -> Vec<u32> {
    let of = |i: &u32| rows.get(*i as usize).copied().unwrap_or(NONE);
    pick.iter().map(of).collect()
}

/// The share of a column's rows (1 / this) under which its cells are made at once: the others are not
/// held for them.
const FEW_KEPT: usize = 8;

/// The rows `pick` names of every column of `cols`; [`NONE`] gives a null. The cells of many rows are made
/// when a column is read ([`Col::Later`]).
pub(crate) fn gather(cols: &[Rc<Col>], pick: &[u32]) -> Vec<Rc<Col>> {
    let late = |of: usize| pick.len() >= MANY && cols.len() > 1 && pick.len() >= of / FEW_KEPT;
    let mut picked: Option<Picked> = None;
    // the rows of columns already waiting for theirs, once for those that wait for the same
    let mut waiting: Vec<(&Picked, Picked)> = Vec::new();
    let mut now: Vec<Rc<Col>> = Vec::new();
    let mut out: Vec<Option<Rc<Col>>> = Vec::with_capacity(cols.len());
    for c in cols {
        let (of, rows) = match &**c {
            Col::Cells(cells) if late(cells.len()) => (
                Rc::clone(c),
                Rc::clone(picked.get_or_insert_with(|| Rc::new(pick.to_vec()))),
            ),
            Col::Later(l) if l.made.get().is_none() => {
                let known = waiting.iter().find(|(r, _)| Rc::ptr_eq(r, &l.rows));
                let rows = match known {
                    Some((_, rows)) => Rc::clone(rows),
                    None => {
                        let rows = Rc::new(through(&l.rows, pick));
                        waiting.push((&l.rows, Rc::clone(&rows)));
                        rows
                    }
                };
                (Rc::clone(&l.of), rows)
            }
            Col::Later(l) if late(l.rows.len()) => (
                // the cells themselves: however many steps there are, a column is one away from its cells
                l.made
                    .get()
                    .map_or_else(|| Rc::clone(&l.of), |made| Rc::new(Col::Cells(made.clone()))),
                Rc::clone(picked.get_or_insert_with(|| Rc::new(pick.to_vec()))),
            ),
            _ => {
                now.push(Rc::clone(c));
                out.push(None);
                continue;
            }
        };
        let made = OnceCell::new();
        out.push(Some(Rc::new(Col::Later(Later { of, rows, made }))));
    }
    let mut now = each_col(&now, pick.len(), |v| v.gather(pick), |c| c.gather(pick)).into_iter();
    let mut out: Vec<Rc<Col>> = out.into_iter().filter_map(|c| c.or_else(|| now.next())).collect();
    // few rows left of many: the columns they come from are not held for them
    let few = |c: &Rc<Col>| matches!(&**c, Col::Later(l) if !late(l.of.held()));
    ready(out.iter().filter(|c| few(c)));
    for c in out.iter_mut().filter(|c| few(c)) {
        if let Some(cells) = c.cells().map(Cow::into_owned) {
            *c = Rc::new(Col::Cells(cells));
        }
    }
    out
}

/// Makes the cells of the columns of `cols` that wait to be read, on the workers: for a step that reads
/// several.
pub(crate) fn ready<'c, C: AsRef<Col> + ?Sized + 'c>(cols: impl Iterator<Item = &'c C>) {
    let waiting = cols.filter_map(|c| match c.as_ref() {
        Col::Later(l) if l.made.get().is_none() => Some((l, l.of.cells()?)),
        _ => None,
    });
    let waiting: Vec<(&Later, Cow<'_, Cells>)> = waiting.collect();
    if waiting.len() < 2 {
        return;
    }
    let sources: Vec<(View<'_>, &[u32])> = waiting
        .iter()
        .map(|(l, of)| (of.view(), l.rows.as_slice()))
        .collect();
    let one = |i: usize| sources.get(i).map(|(v, rows)| v.gather(rows));
    let Some(made) = pool::map(sources.len(), one) else {
        return;
    };
    for ((l, of), made) in waiting.iter().zip(made) {
        if let Some(made) = made {
            let _ = l.made.set(of.picked(made));
        }
    }
}

/// A table's rows: as values, as columns, or both once each was asked for.
#[derive(Debug, Clone, Default)]
pub(crate) struct Rows {
    len: usize,
    values: OnceCell<Rc<Vec<Vec<Value>>>>,
    cols: OnceCell<Cols>,
}

impl Drop for Rows {
    fn drop(&mut self) {
        let_go((self.values.take(), self.cols.take()));
    }
}

impl From<Vec<Vec<Value>>> for Rows {
    fn from(rows: Vec<Vec<Value>>) -> Self {
        Self {
            len: rows.len(),
            values: OnceCell::from(Rc::new(rows)),
            cols: OnceCell::new(),
        }
    }
}

/// The rows as values (made from the columns the first time).
impl std::ops::Deref for Rows {
    type Target = Vec<Vec<Value>>;

    fn deref(&self) -> &Self::Target {
        self.values
            .get_or_init(|| Rc::new((0..self.len).map(|i| self.row(i)).collect()))
    }
}

impl<'a> IntoIterator for &'a Rows {
    type Item = &'a Vec<Value>;
    type IntoIter = std::slice::Iter<'a, Vec<Value>>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl Rows {
    /// `len` rows whose columns were put together one row after the other.
    pub fn of_joined(len: usize, cols: Vec<Joined>) -> Self {
        let cols = cols.into_iter().map(|c| Rc::new(Col::Cells(c.finish())));
        Self::of_cols(len, cols.collect())
    }

    /// `len` rows held as columns.
    pub fn of_cols(len: usize, cols: Vec<Rc<Col>>) -> Self {
        Self {
            len,
            values: OnceCell::new(),
            cols: OnceCell::from(Rc::new(cols)),
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The columns, when the rows are held so already.
    pub fn held_cols(&self) -> Option<&Cols> {
        self.cols.get()
    }

    /// The bytes the cells of its columns take.
    pub fn held_bytes(&self) -> usize {
        let of = |c: &Rc<Col>| match &**c {
            Col::Cells(c) => c.flat.bytes().saturating_add(c.flat.text.len()),
            _ => 0,
        };
        let cols = self.held_cols().map(|c| c.as_slice()).unwrap_or_default();
        cols.iter().map(of).fold(0, usize::saturating_add)
    }

    /// Makes the cells of every column that waits to be read: the table is read whole.
    pub fn read_whole(&self) {
        if let Some(cols) = self.cols.get() {
            ready(cols.iter());
        }
    }

    /// The columns, made from the values when needed; `None` when some row has not `width`
    /// values.
    pub fn cols(&self, width: usize) -> Option<&Cols> {
        if self.cols.get().is_none() {
            let rows = self.values.get()?;
            if rows.iter().any(|r| r.len() != width) {
                return None;
            }
            let mut out: Vec<Joined> = (0..width).map(|_| Joined::with_capacity(self.len)).collect();
            for r in rows.iter() {
                for (c, v) in out.iter_mut().zip(r) {
                    c.push(v);
                }
            }
            let cols = out.into_iter().map(|c| Rc::new(Col::Cells(c.finish()))).collect();
            let _ = self.cols.set(Rc::new(cols));
        }
        self.cols.get().filter(|c| c.len() == width)
    }

    /// The values of row `i`, without making the others.
    pub fn row(&self, i: usize) -> Vec<Value> {
        self.row_of(i, None)
    }

    /// [`Self::row`], where a column `used` does not mark may be null.
    pub fn row_of(&self, i: usize, used: Option<&[bool]>) -> Vec<Value> {
        let read = |c: usize| used.is_none_or(|u| u.get(c).copied().unwrap_or(true));
        match (self.values.get(), self.cols.get()) {
            (Some(v), _) => v.get(i).cloned().unwrap_or_default(),
            (None, Some(cols)) => cols
                .iter()
                .enumerate()
                .map(|(c, col)| if read(c) { col.value(i) } else { Value::Null })
                .collect(),
            (None, None) => Vec::new(),
        }
    }

    /// The value of column `c` of row `i`; null when there is none.
    pub fn value(&self, i: usize, c: usize) -> Value {
        match (self.values.get(), self.cols.get()) {
            (Some(v), _) => v.get(i).and_then(|r| r.get(c)).cloned(),
            (None, Some(cols)) => cols.get(c).map(|c| c.value(i)),
            (None, None) => None,
        }
        .unwrap_or(Value::Null)
    }

    /// Moves the last column to place `at`.
    pub fn move_last(&mut self, at: usize) {
        fn moved<T>(row: &mut Vec<T>, at: usize) {
            if let Some(v) = row.pop() {
                row.insert(at.min(row.len()), v);
            }
        }
        if let Some(cols) = self.cols.get_mut() {
            moved(Rc::make_mut(cols), at);
        }
        if let Some(rows) = self.values.get_mut() {
            Rc::make_mut(rows).iter_mut().for_each(|r| moved(r, at));
        }
    }

    /// The rows of `rows` (those there are).
    pub fn range(&self, rows: Range<usize>) -> Self {
        let rows = rows.start.min(self.len)..rows.end.min(self.len);
        match (self.cols.get(), u32::try_from(self.len)) {
            _ if rows == (0..self.len) => self.clone(),
            (Some(cols), Ok(_)) => {
                let pick = || rows.clone().map(|i| i as u32).collect::<Vec<_>>();
                let made = if cols.iter().any(|c| matches!(&**c, Col::Later(_))) {
                    gather(cols, &pick())
                } else {
                    each_col(cols, rows.len(), |v| v.range(rows.clone()), |c| c.gather(&pick()))
                };
                Self::of_cols(rows.len(), made)
            }
            _ => self.get(rows).unwrap_or_default().to_vec().into(),
        }
    }

    /// The rows `pick` names, in its order.
    pub fn gather(&self, pick: &[usize]) -> Self {
        let small: Option<Vec<u32>> = pick
            .iter()
            .map(|&i| u32::try_from(i).ok().filter(|_| i < self.len))
            .collect();
        match (self.cols.get(), small) {
            // every row, in its order
            (Some(_), Some(small))
                if small.len() == self.len && (0u32..).zip(&small).all(|(i, r)| i == *r) =>
            {
                self.clone()
            }
            (Some(cols), Some(small)) => Self::of_cols(small.len(), gather(cols, &small)),
            _ => pick
                .iter()
                .filter_map(|&i| self.get(i).cloned())
                .collect::<Vec<_>>()
                .into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A column made to be kept has the same cells, its texts in a buffer of their own that holds a
    /// repeated one once, until most of them are not repeated.
    #[test]
    fn a_compact_column_has_the_same_cells() {
        for distinct in [1usize, 3, 40, 10_000] {
            let mut out = Joined::default();
            for i in 0..500usize {
                match i % 7 {
                    0 => out.push(&Value::Null),
                    1 => out.push_int(i as i64),
                    _ => out.push_cell(&Cell::Text(Cow::Owned(format!("é{}", i * 31 % distinct)))),
                }
            }
            let cells = out.finish();
            // a step that keeps some of the rows shares the buffer
            let some = cells.gather(&(0..500).step_by(3).collect::<Vec<u32>>());
            for c in [&cells, &some] {
                let kept = Cells::new(Arc::new(c.flat().compact()), c.odd().to_vec());
                assert_eq!(kept.len(), c.len());
                for row in 0..c.len() {
                    assert_eq!(format!("{:?}", kept.value(row)), format!("{:?}", c.value(row)));
                }
                assert!(kept.flat().buffer().len() <= c.flat().text_bytes());
                if distinct <= 3 {
                    assert!(kept.flat().buffer().len() <= distinct * 4);
                }
            }
        }
    }

    /// Rows kept again and again, each time after the column was read, stay one step away from cells: no
    /// chain as long as the query, which would be as deep to read and to free.
    #[test]
    fn a_column_that_waits_is_one_step_from_its_cells() {
        let mut out = Joined::default();
        (0..60).for_each(|i| out.push_int(i));
        let cells = out.finish();
        let mut cols = vec![Rc::new(Col::Cells(cells.clone())), Rc::new(Col::Cells(cells))];
        for round in 0..40_000u32 {
            let turned: Vec<u32> = (0..60).map(|i| (i + 1) % 60).collect();
            cols = gather(&cols, &turned);
            if round % 2 == 0 {
                ready(cols.iter());
            }
        }
        let Some(Col::Later(l)) = cols.first().map(|c| &**c) else {
            panic!("the column was made at once");
        };
        assert!(matches!(&*l.of, Col::Cells(_)));
        assert_eq!(
            format!("{:?}", cols[1].value(0)),
            format!("{:?}", Value::num(f64::from(40_000 % 60)))
        );
    }
}
