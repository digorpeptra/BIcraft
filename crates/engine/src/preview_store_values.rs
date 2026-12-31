//! The distinct values of a column, by code (code 0: blank). A column of the backup with many
//! values keeps what its file has (`docs/dev/memory-and-files.md`, "Values read when a query needs them"):
//! the data id of each code, and the `.dictionary` file as it is stored, read the first time a
//! query needs a value. Counting ten million order numbers, grouping by a key or summing a column
//! reads its codes only. A loaded column of many texts keeps them where they were read, one of many
//! numbers eight bytes for each. Other columns hold their values one by one.
//! Role: read column value (incremental)

use bicraft_env::seams::Seam;
use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::ops::{Deref, Range};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use bicraft_scan::Numbering;
use bicraft_scan::pool::Once as _;
use bicraft_vertipaq::dictionary::{XM_TYPE_LONG, XM_TYPE_REAL, XM_TYPE_STRING};
use bicraft_vertipaq::{
    Beginnings, CellValue, ColumnEncoding, DictionaryHead, EncodingKind, FIRST_DATA_ID, IdDecoder,
    LogicalType, NULL_DATA_ID, NumberKind, NumberPool, StoredDictionary, TextBlock, TextPool, convert,
    ids_to_values, parse_dictionary,
};

use super::super::{limit, seam};
use super::{Backing, Miss, admitted, read_backing, read_unsettled};

/// Columns of the backup with at least this many values keep them as their file does. A smaller
/// column's take 16 MB at most and are read at once: a filter on a text compares it with every
/// value, which costs half as much again when each is decoded. (Few in tests, so that they do.)
#[cfg(not(test))]
pub(super) const STORED_FROM: usize = 1 << 18;
#[cfg(test)]
pub(super) const STORED_FROM: usize = 16;

/// Texts decoded from a column's file, as many times over as it has values, past which they are
/// written out ([`Values::keep_read_again`]).
const READ_AGAIN: Seam = seam("store::values::READ_AGAIN", 2, 1 << 20);

/// One text decoded in as many is counted, for all of them: the threads that decode them would
/// otherwise wait for one another at each.
const COUNTED: Seam = seam("store::values::COUNTED", 64, 1);

/// Texts one task writes out ([`Values::keep_read_again`]).
const PART: usize = limit(1 << 16, 8);

/// Whether a column of the backup with `values` values keeps them as its file does.
pub(super) fn keeps(values: usize) -> bool {
    values >= STORED_FROM
}

/// The values of a column by code; code 0 is always blank.
#[derive(Debug, Clone)]
pub(crate) struct Values(Repr);

#[derive(Debug, Clone)]
enum Repr {
    /// One by one.
    Cells(Vec<CellValue>),
    /// As the backup stores them.
    Stored(Arc<Stored>),
    /// The texts of a loaded column, where they were read, or its numbers in eight bytes each.
    Pooled(Arc<Pooled>),
}

/// The values of a column as they are held ([`Values::held`]).
pub(crate) enum Held<'v> {
    /// One by one, or read from the backup.
    Cells,
    /// That of code `c` at place `c - 1`.
    Texts(&'v TextPool),
    Numbers(&'v NumberPool),
}

/// The values of a loaded column of many, that of code `c` at place `c - 1`.
#[derive(Debug)]
enum Pool {
    /// Shared with the column they were loaded in.
    Texts(Arc<TextPool>),
    Numbers(NumberPool),
}

#[derive(Debug)]
struct Pooled {
    pool: Pool,
    /// Every value one by one, for what reads them as a slice ([`Values::deref`]), and the bytes they take.
    cells: OnceLock<(Vec<CellValue>, usize)>,
    /// They were refused: the evaluation that asked for them gives no answer ([`Values::forgive`]).
    refused: AtomicBool,
}

impl Pooled {
    fn len(&self) -> usize {
        let values = match &self.pool {
            Pool::Texts(texts) => texts.len(),
            Pool::Numbers(numbers) => numbers.len(),
        };
        values.saturating_add(1)
    }

    #[inline]
    fn text(&self, code: usize) -> Option<&str> {
        match &self.pool {
            Pool::Texts(texts) => texts.get(code.checked_sub(1)?),
            Pool::Numbers(_) => None,
        }
    }

    fn numbers(&self) -> Option<&NumberPool> {
        match &self.pool {
            Pool::Texts(_) => None,
            Pool::Numbers(numbers) => Some(numbers),
        }
    }

    /// The number of `code`, a blank for any other value.
    #[inline]
    fn number(&self, code: usize) -> CellValue {
        let number = |numbers: &NumberPool| numbers.get(code.checked_sub(1)?);
        self.numbers()
            .and_then(number)
            .map_or(CellValue::Null, CellValue::from)
    }

    fn heap_bytes(&self) -> usize {
        match &self.pool {
            Pool::Texts(texts) => texts.heap_bytes(),
            Pool::Numbers(numbers) => numbers.heap_bytes(),
        }
    }

    /// Every value one by one.
    fn all(&self) -> &[CellValue] {
        if let Some((cells, _)) = self.cells.get() {
            return cells;
        }
        // (an allocation of its own for each text)
        let bytes = match &self.pool {
            Pool::Texts(texts) => self.len().saturating_mul(48).saturating_add(texts.text_bytes()),
            Pool::Numbers(_) => self.len().saturating_mul(size_of::<CellValue>()),
        };
        if !admitted(bytes, WRITING) {
            self.refused.store(true, Ordering::Relaxed);
            return &[];
        }
        let (cells, _) = self.cells.once(|| {
            let cells = match &self.pool {
                Pool::Texts(texts) => texts.cells(),
                Pool::Numbers(numbers) => numbers.cells(),
            };
            let bytes = cells_bytes(&cells);
            (cells, bytes)
        });
        cells
    }
}

/// Values decoded when they are read.
#[derive(Debug)]
struct Stored {
    ids: Ids,
    /// Whether some row holds the blank data id, and its code.
    blanks: bool,
    blank_code: OnceLock<Option<usize>>,
    decoder: IdDecoder,
    /// `(a, b)`: each value that is not blank is `a + b * id` ([`IdDecoder::linear`]).
    linear: Option<(i64, i64)>,
    /// Of a hash-encoded column.
    dictionary: Option<Dictionary>,
    /// Every value one by one, for what reads them as a slice ([`Values::deref`]).
    cells: OnceLock<Vec<CellValue>>,
    /// Bytes `cells` takes: the memory budget asks at every request, and adding up millions of texts
    /// takes longer than most answers.
    cells_size: OnceLock<usize>,
    /// The values read alone of a dictionary that is not, by code ([`Values::ready_for`]), and how many times some
    /// were.
    some: RwLock<HashMap<usize, CellValue>>,
    some_read: AtomicU32,
    /// The texts one after the other, once decoding them again would cost more
    /// ([`Values::keep_read_again`]).
    texts: OnceLock<Texts>,
    /// Texts decoded from the file so far, about ([`COUNTED`]).
    decoded: AtomicU64,
    /// Why a value could not be read: the evaluation that read it gives no answer (`unread`
    /// changed), and the column is read again by the next one.
    failure: OnceLock<String>,
    /// The store's count of them ([`super::VertipaqStore::unread_values`]).
    unread: Arc<AtomicU64>,
}

/// The data id of each code from 1 on.
#[derive(Debug)]
enum Ids {
    /// They follow one another from this one, for as many codes.
    From(u32, usize),
    Each(Vec<u32>),
    /// Found when one is asked for.
    Later(Arc<Numbering>),
}

/// A `.dictionary` file of the backup, read once.
#[derive(Debug)]
struct Dictionary {
    abf: Arc<RwLock<Backing>>,
    at: Range<usize>,
    head: DictionaryHead,
    open: OnceLock<StoredDictionary>,
    reading: Mutex<()>,
}

/// Texts by code, [`PART`] to a piece of memory: ten million names one by one would take five times
/// what their letters do.
#[derive(Debug)]
struct Texts {
    parts: Vec<TextPart>,
    bytes: usize,
}

/// The texts of codes that follow one another, decoded together ([`Values::decoded`]).
#[derive(Debug)]
pub(crate) struct Decoded {
    all: String,
    ends: Vec<u32>,
    /// The places of the blanks.
    blanks: Vec<usize>,
    ascii: bool,
}

impl Decoded {
    /// All the texts, and where each of the `n` from the place `from` on starts and ends (`none`: a blank), when all of
    /// them are ASCII.
    pub fn slices(&self, from: usize, n: usize, none: (u32, u32)) -> Option<(&str, Vec<(u32, u32)>)> {
        if !self.ascii {
            return None;
        }
        let ends = self.ends.get(from..from.checked_add(n)?)?;
        let mut start = match from.checked_sub(1) {
            Some(before) => *self.ends.get(before)?,
            None => 0,
        };
        let each = |end: &u32| (std::mem::replace(&mut start, *end), *end);
        let mut at: Vec<(u32, u32)> = ends.iter().map(each).collect();
        for k in &self.blanks {
            if let Some(slot) = k.checked_sub(from).and_then(|k| at.get_mut(k)) {
                *slot = none;
            }
        }
        Some((&self.all, at))
    }

    /// The text at the place `at`; `None`: a blank.
    #[inline]
    pub fn text(&self, at: usize) -> Option<&str> {
        let from = match at.checked_sub(1) {
            Some(before) => *self.ends.get(before)? as usize,
            None => 0,
        };
        let text = self.all.get(from..*self.ends.get(at)? as usize)?;
        // (a blank has no character)
        (!text.is_empty() || !self.blanks.contains(&at)).then_some(text)
    }
}

/// Texts one after the other, where each ends, and whether all are ASCII.
type TextPart = (Box<str>, Box<[u32]>, bool);

impl Texts {
    /// `None`: a part's texts take more than 32 bits count.
    fn part(texts: impl Iterator<Item = String>) -> Option<TextPart> {
        let (mut all, mut ends) = (String::new(), Vec::with_capacity(PART));
        for text in texts {
            all.push_str(&text);
            ends.push(u32::try_from(all.len()).ok()?);
        }
        let ascii = all.is_ascii();
        Some((all.into_boxed_str(), ends.into_boxed_slice(), ascii))
    }

    fn new(parts: Vec<TextPart>) -> Texts {
        let of = |(all, ends, _): &TextPart| all.len().saturating_add(ends.len().saturating_mul(4));
        let bytes = parts.iter().map(of).sum();
        Texts { parts, bytes }
    }

    #[inline]
    fn get(&self, code: usize) -> Option<&str> {
        let (all, ends, _) = self.parts.get(code / PART)?;
        let at = code % PART;
        let from = match at.checked_sub(1) {
            Some(before) => *ends.get(before)? as usize,
            None => 0,
        };
        all.get(from..*ends.get(at)? as usize)
    }
}

static BLANK: CellValue = CellValue::Null;

/// Bytes of a dictionary from which a few values are read without the rest ([`Values::ready_for`]), how many they are
/// at most, and how many times.
const SOME_FROM: Seam = seam("store::values::SOME_FROM", 4 << 20, 1 << 10);
const SOME: usize = 1 << 10;
const SOME_TIMES: u32 = 3;

fn read<T>(lock: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The values at the places `wanted` of the dictionary at `at` of the backup; `None`: the blocks they are in are most
/// of its own, and `all` does not ask for them all the same, or they are not told alone
/// ([`bicraft_vertipaq::some_values`]).
pub(super) fn some_of(
    abf: &RwLock<Backing>,
    at: &Range<usize>,
    wanted: &[usize],
    all: bool,
) -> Option<Vec<CellValue>> {
    let compressed = match &*read(abf) {
        Backing::Compressed(r, _) => Some(Arc::clone(r)),
        Backing::Memory(_) | Backing::File(_) => None,
    };
    // the blocks decompressed stay until every value is told: the ranges follow one another in the same
    let mut held = Vec::new();
    let mut met: Vec<Range<usize>> = Vec::new();
    let mut read = |places: &[Range<usize>]| -> Option<Vec<Vec<u8>>> {
        let place = |r: &Range<usize>| {
            let of = at.start.checked_add(r.start)?..at.start.checked_add(r.end)?;
            (of.start <= of.end && of.end <= at.end).then_some(of)
        };
        let places: Vec<Range<usize>> = places.iter().map(place).collect::<Option<_>>()?;
        if let Some(ranged) = &compressed {
            met.extend(places.iter().cloned());
            if !all && ranged.decoded_with(&met) > at.len() / 2 {
                return None;
            }
            held.push(super::Ahead::of(ranged, &places));
        }
        let bytes = |r: &Range<usize>| read_unsettled(abf, r, |b| Ok(b.into_owned())).ok();
        places.iter().map(bytes).collect()
    };
    bicraft_vertipaq::some_values(at.len(), wanted, &mut read)
}

/// The largest text whose memory a thread keeps for the next one.
const KEPT_TEXT: usize = 1 << 16;

thread_local! {
    /// The symbols and the text [`Values::with`] read last.
    static TEXT: Cell<(Vec<u8>, String)> = const { Cell::new((Vec::new(), String::new())) };
}

/// What an evaluation that the memory limit stops was doing.
const READING: &str = "reading the values of a column";
const WRITING: &str = "writing out the values of a column";

/// Kinds of values, blanks aside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Kinds(u8);

impl Kinds {
    /// Whole numbers.
    pub const INT: Kinds = Kinds(1);
    pub const CURRENCY: Kinds = Kinds(2);
    pub const REAL: Kinds = Kinds(4);
    /// Dates, texts and booleans.
    const OTHER: Kinds = Kinds(8);

    /// Whether some value is of kind `k`.
    pub fn any(self, k: Kinds) -> bool {
        self.0 & k.0 != 0
    }

    /// Whether every value is of kind `k` (none is of another).
    pub fn all(self, k: Kinds) -> bool {
        self.0 & !k.0 == 0
    }

    /// Whether there is no value.
    pub fn none(self) -> bool {
        self.0 == 0
    }

    /// Whether every value is a number: whole, Currency or real.
    pub fn numbers(self) -> bool {
        !self.any(Kinds::OTHER)
    }
}

/// `read` of a text as a cell, in the memory of the last one this thread read ([`TEXT`]).
fn with_text<R>(text: &str, read: impl FnOnce(&CellValue) -> R) -> R {
    // (taken while `read` runs: a value it reads in turn has memory of its own)
    let (symbols, mut held) = TEXT.try_with(Cell::take).unwrap_or_default();
    held.clear();
    held.push_str(text);
    let cell = CellValue::Text(held);
    let out = read(&cell);
    if let CellValue::Text(held) = cell
        && held.capacity() <= KEPT_TEXT
    {
        let _ = TEXT.try_with(|t| t.set((symbols, held)));
    }
    out
}

/// Whether `others` texts to be read alone are too many beside the `read` ones they are among: reading them together
/// first is then work done twice.
fn mostly(others: usize, read: usize) -> bool {
    const SEEN: usize = limit(256, 4);
    read >= SEEN && others.saturating_mul(4) > read
}

impl Values {
    /// The blank, then the texts of `texts`, which are shared.
    pub(in crate::preview) fn pooled(texts: &Arc<TextPool>) -> Values {
        if !keeps(texts.len()) {
            return texts.cells().into();
        }
        Self::of_pool(Pool::Texts(Arc::clone(texts)))
    }

    /// The blank, then `numbers`.
    pub fn numbered(numbers: NumberPool) -> Values {
        if !keeps(numbers.len()) {
            return numbers.cells().into();
        }
        Self::of_pool(Pool::Numbers(numbers))
    }

    /// The distinct values `cells`, the blank's first, as a load holds as many.
    pub(super) fn of_cells(cells: Vec<CellValue>) -> Values {
        if !keeps(cells.len().saturating_sub(1)) {
            return cells.into();
        }
        if let Some(numbers) = NumberPool::of_cells(&cells) {
            return Self::numbered(numbers);
        }
        match TextPool::of_distinct(&cells) {
            Some(texts) => Self::pooled(&Arc::new(texts)),
            None => cells.into(),
        }
    }

    /// The same values, held as a load holds as many.
    pub(super) fn into_loaded(self) -> Values {
        match self.0 {
            Repr::Cells(cells) => Self::of_cells(cells),
            _ => self,
        }
    }

    /// How they are held.
    pub fn held(&self) -> Held<'_> {
        match &self.0 {
            Repr::Pooled(p) => match &p.pool {
                Pool::Texts(texts) => Held::Texts(texts),
                Pool::Numbers(numbers) => Held::Numbers(numbers),
            },
            Repr::Cells(_) | Repr::Stored(_) => Held::Cells,
        }
    }

    fn of_pool(pool: Pool) -> Values {
        Values(Repr::Pooled(Arc::new(Pooled {
            pool,
            cells: OnceLock::new(),
            refused: AtomicBool::new(false),
        })))
    }

    /// The values of the data ids `distinct` (codes from 1 on, in that order), read when they are
    /// needed; `None`: a small column, or one whose file does not say its values this way, to be
    /// read now. `dictionary`: where its file is in the backup, and its head.
    pub(super) fn stored(
        abf: &Arc<RwLock<Backing>>,
        unread: &Arc<AtomicU64>,
        dictionary: Option<(Range<usize>, DictionaryHead)>,
        encoding: ColumnEncoding,
        distinct: Vec<u32>,
    ) -> Result<Result<Values, Vec<u32>>, Miss> {
        let hash = encoding.kind == EncodingKind::Hash;
        // (a raw column's ids are its values, the blank id's too)
        if !keeps(distinct.len()) || encoding.kind == EncodingKind::Raw || (hash && dictionary.is_none()) {
            return Ok(Err(distinct));
        }
        let error = |e: bicraft_vertipaq::Error| Miss::Error(e.to_string());
        let decoder = IdDecoder::new(encoding).map_err(error)?;
        let blank = distinct
            .iter()
            .position(|id| *id == NULL_DATA_ID)
            .map(|k| k.saturating_add(1));
        let dictionary = dictionary.filter(|_| hash).map(|(at, head)| Dictionary {
            abf: Arc::clone(abf),
            at,
            head,
            open: OnceLock::new(),
            reading: Mutex::new(()),
        });
        // an id without a value is an error of the column, whichever values are read
        let (mut lo, mut hi) = (u32::MAX, 0u32);
        for id in distinct.iter().filter(|id| **id != NULL_DATA_ID) {
            (lo, hi) = (lo.min(*id), hi.max(*id));
        }
        let linear = decoder.linear(lo..=hi);
        let known = match &dictionary {
            _ if linear.is_some() || lo > hi => true,
            // (the ids of a dictionary follow one another: the lowest and the highest say it for all)
            Some(d) => lo >= FIRST_DATA_ID && u64::from(hi - FIRST_DATA_ID) < d.head.len,
            None => distinct.iter().all(|id| decoder.value(*id, None).is_ok()),
        };
        if !known {
            return Ok(Err(distinct));
        }
        let first = distinct.first().copied().unwrap_or(FIRST_DATA_ID);
        let ids = match (first..).zip(&distinct).all(|(want, id)| want == *id) {
            true => Ids::From(first, distinct.len()),
            false => {
                let mut ids = distinct;
                ids.shrink_to_fit();
                Ids::Each(ids)
            }
        };
        Ok(Ok(Self::of_ids(ids, blank, decoder, linear, dictionary, unread)))
    }

    /// The values of the data ids from `first` to `last` of a dictionary, codes from 1 on in that order; `None`: its
    /// file does not say them this way.
    pub(super) fn following(
        abf: &Arc<RwLock<Backing>>,
        unread: &Arc<AtomicU64>,
        dictionary: Option<(Range<usize>, DictionaryHead)>,
        encoding: ColumnEncoding,
        (first, last): (u32, u32),
    ) -> Result<Option<Values>, Miss> {
        let n = last
            .checked_sub(first)
            .map_or(0, |n| n as usize)
            .saturating_add(1);
        let Some((at, head)) = dictionary.filter(|(_, head)| {
            keeps(n) && first >= FIRST_DATA_ID && u64::from(last - FIRST_DATA_ID) < head.len
        }) else {
            return Ok(None);
        };
        let decoder = IdDecoder::new(encoding).map_err(|e| Miss::Error(e.to_string()))?;
        let dictionary = Dictionary {
            abf: Arc::clone(abf),
            at,
            head,
            open: OnceLock::new(),
            reading: Mutex::new(()),
        };
        let ids = Ids::From(first, n);
        Ok(Some(Self::of_ids(
            ids,
            None,
            decoder,
            None,
            Some(dictionary),
            unread,
        )))
    }

    /// The values `a + b * id` (`line`) of the data ids of `numbering`, the blank one's aside.
    pub(super) fn later(
        unread: &Arc<AtomicU64>,
        decoder: IdDecoder,
        numbering: &Arc<Numbering>,
        line: (i64, i64),
        blank: bool,
    ) -> Values {
        let ids = Ids::Later(Arc::clone(numbering));
        let mut values = Self::of_ids(ids, None, decoder, Some(line), None, unread);
        if let Repr::Stored(s) = &mut values.0
            && let Some(s) = Arc::get_mut(s)
        {
            s.blanks = blank;
            s.blank_code = OnceLock::new();
        }
        values
    }

    fn of_ids(
        ids: Ids,
        blank: Option<usize>,
        decoder: IdDecoder,
        linear: Option<(i64, i64)>,
        dictionary: Option<Dictionary>,
        unread: &Arc<AtomicU64>,
    ) -> Values {
        Values(Repr::Stored(Arc::new(Stored {
            ids,
            blanks: blank.is_some(),
            blank_code: OnceLock::from(blank),
            decoder,
            linear,
            dictionary,
            cells: OnceLock::new(),
            cells_size: OnceLock::new(),
            some: RwLock::default(),
            some_read: AtomicU32::new(0),
            texts: OnceLock::new(),
            decoded: AtomicU64::new(0),
            failure: OnceLock::new(),
            unread: Arc::clone(unread),
        })))
    }

    /// `(a, b)` when each value that is not blank is known to be the whole number or Currency value
    /// `a + b * id` of its data id.
    pub fn linear(&self) -> Option<(i64, i64)> {
        match &self.0 {
            Repr::Cells(_) | Repr::Pooled(_) => None,
            Repr::Stored(s) => s.linear,
        }
    }

    /// Codes, the blank one included (no value is read).
    pub fn len(&self) -> usize {
        match &self.0 {
            Repr::Cells(v) => v.len(),
            Repr::Stored(s) => s.len(),
            Repr::Pooled(p) => p.len(),
        }
    }

    /// [`Values::len`], or one more than the rows where the values are only numbered once they are asked for: for
    /// what is planned by it, and right with more.
    pub fn len_at_most(&self) -> usize {
        match &self.0 {
            Repr::Stored(s) => match &s.ids {
                Ids::Later(numbering) if !numbering.is_made() => numbering.rows().saturating_add(1),
                _ => s.len(),
            },
            _ => self.len(),
        }
    }

    /// The value of `code` (blank past the last).
    #[inline]
    pub fn cell(&self, code: usize) -> Cow<'_, CellValue> {
        match &self.0 {
            Repr::Cells(v) => Cow::Borrowed(v.get(code).unwrap_or(&BLANK)),
            _ => self.cell_made(code),
        }
    }

    /// [`Values::cell`] of values not held one by one (apart from it, whose loops stay short).
    fn cell_made(&self, code: usize) -> Cow<'_, CellValue> {
        match &self.0 {
            Repr::Cells(_) => Cow::Borrowed(&BLANK),
            Repr::Stored(s) => s.cell(code),
            Repr::Pooled(p) => match p.text(code) {
                Some(text) => Cow::Owned(CellValue::Text(text.to_string())),
                None => Cow::Owned(p.number(code)),
            },
        }
    }

    /// The text of `code` where it is held, read there or written out ([`Values::keep_read_again`]): nothing is
    /// copied. `None`: a blank, or a column that holds its values another way.
    #[inline]
    pub fn text_in_place(&self, code: usize) -> Option<&str> {
        match &self.0 {
            Repr::Pooled(p) => p.text(code),
            // (a code without one is a blank, or a column that is not of texts)
            Repr::Stored(s) if s.blank() != Some(code) && code > 0 => s.texts.get()?.get(code),
            _ => None,
        }
    }

    /// Whether [`Values::text_in_place`] gives the texts of every code.
    pub fn in_place(&self) -> bool {
        matches!(&self.0, Repr::Pooled(p) if p.numbers().is_none())
    }

    /// `read` of the value of `code` ([`Values::cell`]): a text read from its file is written over the last
    /// one this thread read, so that reading millions of them allocates nothing.
    pub fn with<R>(&self, code: usize, read: impl FnOnce(&CellValue) -> R) -> R {
        match &self.0 {
            Repr::Cells(v) => read(v.get(code).unwrap_or(&BLANK)),
            Repr::Stored(s) => s.with(code, read),
            Repr::Pooled(p) => match p.text(code) {
                Some(text) => with_text(text, read),
                None => read(&p.number(code)),
            },
        }
    }

    /// The values in the order of their codes, each read when it is asked for.
    pub fn cells(&self) -> impl ExactSizeIterator<Item = Cow<'_, CellValue>> + Clone + '_ {
        (0..self.len()).map(|code| self.cell(code))
    }

    /// `f` of each value, in the order of their codes: on every thread when they are many, a value
    /// of the file being decoded where it is read.
    pub fn each<T: Copy + Default + Send>(&self, f: impl Fn(&CellValue) -> T + Sync) -> Vec<T> {
        // (the file is read by this thread, which reserves it)
        self.ready();
        bicraft_scan::pool::table(self.len(), |code| self.with(code, &f))
    }

    /// Bytes the texts of the file take written out, about, once they were decoded several times over
    /// ([`READ_AGAIN`]): a search among a million names, or an order by them, takes half as much
    /// again each time it decodes them. `None`: they were not, or are written out.
    pub fn read_again(&self) -> Option<usize> {
        let Repr::Stored(s) = &self.0 else {
            return None;
        };
        // (numbers are not decoded this way: how many they are is not asked)
        let decoded = s.decoded.load(Ordering::Relaxed);
        if decoded == 0 {
            return None;
        }
        // (about: the blank is not decoded, and the last texts may not be counted)
        let all = s.len().saturating_sub(s.len() / 64).max(1);
        let often = decoded / (READ_AGAIN.get() as u64) >= all as u64;
        let file = s.dictionary.as_ref().map_or(0, |d| d.at.len());
        (often && s.cells.get().is_none() && s.texts.get().is_none())
            .then(|| s.len().saturating_mul(4).saturating_add(file.saturating_mul(2)))
    }

    /// Writes out the texts [`Values::read_again`] counts, once the caller reserved them.
    pub fn keep_read_again(&self) {
        if let Repr::Stored(s) = &self.0
            && s.cells.get().is_none()
            && s.texts.get().is_none()
        {
            let parts = bicraft_scan::pool::map(s.len().div_ceil(PART), |k| {
                let from = k.saturating_mul(PART);
                let codes = from..from.saturating_add(PART).min(s.len());
                if let Some(d) = self.decoded(codes.clone(), None) {
                    let ascii = d.all.is_ascii();
                    return Some((d.all.into_boxed_str(), d.ends.into_boxed_slice(), ascii));
                }
                Texts::part(codes.map(|code| match s.cell(code).into_owned() {
                    CellValue::Text(text) => text,
                    _ => String::new(),
                }))
            });
            let parts = parts.and_then(|p| p.into_iter().collect::<Option<Vec<_>>>());
            // (one that cannot be read gave a blank: the evaluation gives no answer)
            if let Some(parts) = parts.filter(|_| s.failure.get().is_none()) {
                let _ = s.texts.set(Texts::new(parts));
            }
        }
    }

    /// The values of the codes from `from` on as `N`, into `out`: whole units (`i64`: whole numbers, or
    /// Currency's) or doubles (`f64`: decimal numbers and dates). A blank one is left as it was: which
    /// codes are blank is told by [`Values::is_blank`]. `false`: some value is of another kind, or its
    /// file is not read yet, and what `out` holds means nothing.
    pub fn numbers<N: Stated>(&self, from: usize, out: &mut [N]) -> bool {
        match &self.0 {
            Repr::Cells(v) => {
                let cells = v.get(from..).unwrap_or(&[]).iter();
                out.iter_mut().zip(cells).all(|(o, v)| match (N::of(v), v) {
                    (Some(x), _) => {
                        *o = x;
                        true
                    }
                    (None, v) => matches!(v, CellValue::Null),
                })
            }
            Repr::Stored(s) => s.numbers(from, out),
            Repr::Pooled(p) => {
                let Some(all) = p.numbers().filter(|n| is_real(n.kind()) == N::REAL) else {
                    return false;
                };
                let (skipped, from) = match from.checked_sub(1) {
                    Some(k) => (0, k),
                    None => (1, 0),
                };
                let out = out.get_mut(skipped..).unwrap_or(&mut []);
                let numbers = all.numbers().get(from..).unwrap_or(&[]);
                for (o, b) in out.iter_mut().zip(numbers) {
                    *o = N::stored(*b);
                }
                true
            }
        }
    }

    /// [`Values::numbers`] of a column of doubles alone, and whether they are dates; `None`: another one, or one that
    /// holds its values one by one.
    pub fn doubles(&self, from: usize, out: &mut [f64]) -> Option<bool> {
        let Repr::Stored(s) = &self.0 else {
            return None;
        };
        let date = s.decoder.encoding().logical_type == Some(LogicalType::DateTime);
        s.numbers(from, out).then_some(date)
    }

    /// Whether the values are surely as many keys of a relationship that matches texts as `keys` does; `false`
    /// when that is not known.
    pub fn are_keys(&self, keys: &bicraft_vertipaq::system::TextStorage) -> bool {
        match &self.0 {
            Repr::Cells(v) => super::apart_among(v.iter().map(Into::into)) && keys.tells_cells_apart(v),
            Repr::Pooled(p) => match &p.pool {
                Pool::Texts(texts) => keys.tells_apart(texts),
                Pool::Numbers(numbers) => !numbers.may_be_alike(),
            },
            Repr::Stored(_) => false,
        }
    }

    /// The numbers of the codes from 1 on and what they are, when they are held together.
    pub fn numbers_held(&self) -> Option<(&[[u8; 8]], bicraft_vertipaq::NumberKind)> {
        match &self.0 {
            Repr::Pooled(p) => p.numbers().map(|all| (all.numbers(), all.kind())),
            _ => None,
        }
    }

    /// Where the number of each data id is, for loops over the rows that read no code. The ids below
    /// [`FIRST_DATA_ID`] are blanks. `None`: other values, or a file not read yet.
    pub fn numbers_by_id(&self) -> Option<ById<'_>> {
        if let Repr::Pooled(p) = &self.0 {
            // (the ids of its codes follow them from the first one on: `Codes::packed_of`)
            let all = p.numbers()?;
            return Some(match is_real(all.kind()) {
                true => ById::Reals(all.numbers()),
                false => ById::Wholes(all.numbers()),
            });
        }
        let Repr::Stored(s) = &self.0 else {
            return None;
        };
        if let Some((_, step)) = s.linear {
            return (step > 0).then_some(ById::Rising);
        }
        let open = s.dictionary.as_ref()?.open.get()?;
        if let Some(all) = open.short_numbers() {
            return s.reads_as(false).then_some(ById::Shorts(all));
        }
        let (all, real) = open.numbers()?;
        s.reads_as(real).then_some(match real {
            true => ById::Reals(all),
            false => ById::Wholes(all),
        })
    }

    /// Texts of a part of [`Values::ascii_part`].
    pub const PART: usize = PART;

    /// `read` of the texts of the codes from `part` times [`Values::PART`] on, one after the other, and where
    /// each ends, once they are written out ([`Values::keep_read_again`]) or from their file, whose texts are
    /// decoded into one buffer; then the codes to be read alone, whatever `read` made of them: those whose text is not
    /// all ASCII. `None`: they are all read one by one, so
    /// many of them would be.
    pub fn ascii_part<R>(
        &self,
        part: usize,
        read: impl FnOnce(&[u8], &[u32]) -> R,
    ) -> Option<(R, Vec<usize>)> {
        let Repr::Stored(s) = &self.0 else {
            return None;
        };
        if let Some(texts) = s.texts.get() {
            let (all, ends, ascii) = texts.parts.get(part)?;
            let mut others = Vec::new();
            if !ascii {
                let (from, mut start) = (part.checked_mul(PART)?, 0);
                for (i, end) in ends.iter().enumerate() {
                    let text = all.as_bytes().get(start..*end as usize)?;
                    if !text.is_ascii() {
                        others.push(from.saturating_add(i));
                        if mostly(others.len(), i) {
                            return None;
                        }
                    }
                    start = *end as usize;
                }
            }
            return Some((read(all.as_bytes(), ends), others));
        }
        let (all, ends, others) = s.decoded_part(part)?;
        Some((read(&all, &ends), others))
    }

    /// Gives `read` the texts of the codes from `part` times [`Values::PART`] on, some that follow one another at a time, and
    /// the place in the part of the first of them, a blank's being a text of nothing; `false`: they are read one by one.
    pub fn text_part(&self, part: usize, mut read: impl FnMut(TextBlock<'_>, usize)) -> bool {
        let Some(from) = part.checked_mul(PART) else {
            return false;
        };
        let last = from.saturating_add(PART);
        let s = match &self.0 {
            Repr::Cells(_) => return false,
            Repr::Pooled(p) => {
                let Pool::Texts(texts) = &p.pool else {
                    return false;
                };
                // (that of code `c` is at place `c - 1`)
                let mut at = usize::from(from == 0);
                for block in texts.blocks(from.saturating_sub(1)..last.saturating_sub(1)) {
                    let n = block.ends.len();
                    read(block, at);
                    at = at.saturating_add(n);
                }
                return true;
            }
            Repr::Stored(s) => s,
        };
        let whole = |all: &str, ends: &[u32], read: &mut dyn FnMut(TextBlock<'_>, usize)| {
            let (start, gap) = (0, 0);
            read(
                TextBlock {
                    all: all.as_bytes(),
                    ends,
                    start,
                    gap,
                },
                0,
            );
        };
        if let Some(texts) = s.texts.get() {
            let Some((all, ends, _)) = texts.parts.get(part) else {
                return false;
            };
            whole(all, ends, &mut read);
            return true;
        }
        match s.texts_of_part(part) {
            Some((all, ends)) => whole(&all, &ends, &mut read),
            None => return false,
        }
        true
    }

    /// The texts of the codes `codes`, decoded from their file into one buffer; of `most`, their first characters are
    /// enough. `None`: they are held another way, or one cannot be read, which reading it alone says.
    pub fn decoded(&self, codes: Range<usize>, most: Option<usize>) -> Option<Decoded> {
        let Repr::Stored(s) = &self.0 else {
            return None;
        };
        if s.cells.get().is_some() || s.texts.get().is_some() {
            return None;
        }
        let file = s.dictionary.as_ref()?.open.get().filter(|f| f.is_text())?;
        let (mut all, mut ends) = (Vec::new(), Vec::with_capacity(codes.len()));
        let mut blanks = Vec::new();
        let (mut symbols, mut text) = (Vec::new(), String::new());
        let (from, last) = (codes.start, codes.end);
        let mut code = from;
        while code < last {
            let Some(id) = s.id(code).filter(|id| *id != NULL_DATA_ID) else {
                blanks.push(code.saturating_sub(from));
                ends.push(u32::try_from(all.len()).ok()?);
                code = code.saturating_add(1);
                continue;
            };
            let place = id.checked_sub(FIRST_DATA_ID)? as usize;
            // (the start of a text is no reason to write it out)
            let many = match (&s.ids, most) {
                // (their places follow the codes)
                (Ids::From(..), Some(most)) => {
                    let n = s.blank().filter(|b| *b > code).unwrap_or(last).min(last);
                    file.push_ascii_starts((place, n.saturating_sub(code)), most, &mut all, &mut ends)
                        .ok()?
                }
                _ => 0,
            };
            code = code.saturating_add(many);
            if many > 0 {
                continue;
            }
            let mut whole = most.is_none();
            if !file
                .push_ascii_start(place, most.unwrap_or(usize::MAX), &mut all)
                .ok()?
            {
                whole = true;
                if !s.decoder.text(id, file, &mut symbols, &mut text).ok()? {
                    return None;
                }
                all.extend_from_slice(text.as_bytes());
            }
            // (one that is not all ASCII is decoded whole, whatever is read of it)
            if whole {
                s.count(code);
            }
            ends.push(u32::try_from(all.len()).ok()?);
            code = code.saturating_add(1);
        }
        let ascii = all.is_ascii();
        Some(Decoded {
            all: String::from_utf8(all).ok()?,
            ends,
            blanks,
            ascii,
        })
    }

    /// The number that `seen` gives the first characters of the text of each of the codes `codes`, decoded from their
    /// file; 0: a blank. `None`: they are held another way, one has a character there that is not ASCII, or too many are
    /// different.
    pub fn beginnings(&self, codes: Range<usize>, seen: &mut Beginnings, out: &mut Vec<u16>) -> Option<()> {
        let Repr::Stored(s) = &self.0 else {
            return None;
        };
        if s.cells.get().is_some() || s.texts.get().is_some() || !matches!(s.ids, Ids::From(..)) {
            return None;
        }
        let file = s.dictionary.as_ref()?.open.get().filter(|f| f.is_text())?;
        let (mut code, last) = (codes.start, codes.end);
        while code < last {
            let Some(id) = s.id(code).filter(|id| *id != NULL_DATA_ID) else {
                out.push(0);
                code = code.saturating_add(1);
                continue;
            };
            // (their places follow the codes, up to a blank)
            let place = id.checked_sub(FIRST_DATA_ID)? as usize;
            let n = s.blank().filter(|b| *b > code).unwrap_or(last).min(last);
            let told = file.beginnings((place, n.saturating_sub(code)), seen, out).ok()?;
            if told == 0 {
                return None;
            }
            code = code.saturating_add(told);
        }
        Some(())
    }

    /// The texts of every code but the first, the only blank, in turn; `None`: other values, another blank among them, or a
    /// file not read yet.
    pub fn as_pool(&self) -> Option<Arc<TextPool>> {
        if let Repr::Pooled(p) = &self.0 {
            return match &p.pool {
                Pool::Texts(texts) => Some(Arc::clone(texts)),
                Pool::Numbers(_) => None,
            };
        }
        if self.unread() > 0 || !self.texts() || self.blank_codes() != [0] {
            return None;
        }
        if let Repr::Cells(cells) = &self.0 {
            return TextPool::of_distinct(cells).map(Arc::new);
        }
        let blocks = bicraft_scan::pool::map(self.len().div_ceil(PART), |part| {
            let mut made = None;
            self.text_part(part, |texts, _| {
                // (the blank is a text of nothing before the others)
                let ends = texts.ends.get(usize::from(part == 0)..).unwrap_or(&[]);
                made = String::from_utf8(texts.all.to_vec())
                    .ok()
                    .map(|all| (all, ends.to_vec()));
            });
            made
        })?;
        TextPool::of_blocks(blocks.into_iter().collect::<Option<_>>()?).map(Arc::new)
    }

    /// Whether [`Values::text_part`] may give the texts.
    pub fn by_parts(&self) -> bool {
        self.texts_kept()
            || matches!(&self.0, Repr::Pooled(p) if matches!(p.pool, Pool::Texts(_)))
            || matches!(&self.0, Repr::Stored(s) if s.cells.get().is_none()
                && s.dictionary.as_ref().and_then(|d| d.open.get()).is_some_and(StoredDictionary::is_text))
    }

    /// Whether the value of `code` is blank (no value is read).
    pub fn is_blank(&self, code: usize) -> bool {
        match &self.0 {
            Repr::Cells(v) => matches!(v.get(code), Some(CellValue::Null) | None),
            Repr::Stored(s) => code == 0 || code >= s.len() || s.blank() == Some(code),
            Repr::Pooled(p) => code == 0 || code >= p.len(),
        }
    }

    /// The codes of a blank, in order (no value is read).
    pub fn blank_codes(&self) -> Vec<usize> {
        match &self.0 {
            Repr::Cells(v) => {
                let blank = v.iter().enumerate().filter(|(_, v)| matches!(v, CellValue::Null));
                blank.map(|(code, _)| code).collect()
            }
            Repr::Stored(s) => std::iter::once(0).chain(s.blank()).collect(),
            Repr::Pooled(_) => vec![0],
        }
    }

    /// How many values are not blank (no value is read).
    pub fn present(&self) -> usize {
        match &self.0 {
            Repr::Cells(v) => v.iter().filter(|v| !matches!(v, CellValue::Null)).count(),
            Repr::Stored(s) => s.len().saturating_sub(1).saturating_sub(usize::from(s.blanks)),
            Repr::Pooled(p) => p.len().saturating_sub(1),
        }
    }

    /// The kinds the values are of, blanks aside (no dictionary is read).
    pub fn kinds(&self) -> Kinds {
        let kind_of = |v: &CellValue| match v {
            CellValue::Null => Kinds(0),
            CellValue::Int(_) => Kinds::INT,
            CellValue::Decimal(_) => Kinds::CURRENCY,
            CellValue::Real(_) => Kinds::REAL,
            CellValue::DateTime(_) | CellValue::Text(_) | CellValue::Bool(_) => Kinds::OTHER,
        };
        if let Repr::Pooled(p) = &self.0 {
            return match p.numbers().map(NumberPool::kind) {
                Some(NumberKind::Int) => Kinds::INT,
                Some(NumberKind::Decimal) => Kinds::CURRENCY,
                Some(NumberKind::Real) => Kinds::REAL,
                Some(NumberKind::DateTime) | None => Kinds::OTHER,
            };
        }
        // (the values of a scale of whole numbers are all of the first one's kind)
        if let Repr::Stored(s) = &self.0
            && s.linear.is_some()
        {
            // (a line is through one value at least)
            return kind_of(&convert(CellValue::Int(0), s.decoder.encoding().logical_type));
        }
        // a dictionary's values are all of one kind, which its head tells
        if let Repr::Stored(s) = &self.0
            && let Some(d) = &s.dictionary
        {
            let one = match d.head.type_tag {
                XM_TYPE_LONG => CellValue::Int(0),
                XM_TYPE_REAL => CellValue::Real(0.0),
                _ => CellValue::Text(String::new()),
            };
            return match self.present() {
                0 => Kinds(0),
                _ => kind_of(&convert(one, s.decoder.encoding().logical_type)),
            };
        }
        self.cells().fold(Kinds(0), |k, v| Kinds(k.0 | kind_of(&v).0))
    }

    /// Whether the values are texts (its first one is; no value is read).
    pub fn texts(&self) -> bool {
        match &self.0 {
            Repr::Cells(v) => matches!(
                v.iter().find(|v| !matches!(v, CellValue::Null)),
                Some(CellValue::Text(_))
            ),
            Repr::Stored(s) => s
                .dictionary
                .as_ref()
                .is_some_and(|d| d.head.type_tag == XM_TYPE_STRING),
            Repr::Pooled(p) => p.numbers().is_none(),
        }
    }

    /// Bytes to read from the backup before a value can be given (0: none).
    pub fn unread(&self) -> usize {
        match &self.0 {
            Repr::Cells(_) | Repr::Pooled(_) => 0,
            Repr::Stored(s) => match &s.dictionary {
                Some(d) if d.open.get().is_none() && s.cells.get().is_none() && s.texts.get().is_none() => {
                    d.at.len()
                }
                _ => 0,
            },
        }
    }

    /// Whether the texts are written out ([`Values::keep_read_again`]).
    pub fn texts_kept(&self) -> bool {
        matches!(&self.0, Repr::Stored(s) if s.texts.get().is_some())
    }

    /// Whether every value was written out although its file has them (tests: what should read them
    /// where they are does).
    #[cfg(test)]
    pub fn written_out(&self) -> bool {
        match &self.0 {
            Repr::Cells(_) => false,
            Repr::Stored(s) => s.cells.get().is_some() || s.texts.get().is_some(),
            Repr::Pooled(p) => p.cells.get().is_some(),
        }
    }

    /// About how many of its texts were decoded, one read twice counting for two.
    #[cfg(test)]
    pub fn counted(&self) -> u64 {
        match &self.0 {
            Repr::Stored(s) => s.decoded.load(Ordering::Relaxed),
            _ => 0,
        }
    }

    /// As if the texts had been decoded often enough to be written out (tests).
    #[cfg(test)]
    pub fn decoded_often(&self) {
        if let Repr::Stored(s) = &self.0 {
            let often = (READ_AGAIN.get() as u64).saturating_mul(s.len() as u64);
            s.decoded.fetch_add(often, Ordering::Relaxed);
        }
    }

    /// Reads what [`Values::unread`] counts now, once the caller reserved it.
    pub fn read(&self) -> Result<(), Miss> {
        match &self.0 {
            Repr::Cells(_) | Repr::Pooled(_) => Ok(()),
            Repr::Stored(s) => s.read(),
        }
    }

    /// Reads what [`Values::unread`] counts now, on the thread of the evaluation, which reserves it:
    /// before the threads of a scan read the values, whose reservations nobody would make. `false`:
    /// refused, and the evaluation gives no answer.
    pub fn ready(&self) -> bool {
        match &self.0 {
            Repr::Stored(s) if self.unread() > 0 => s.read_now(),
            _ => true,
        }
    }

    /// [`Values::ready`] for the values of `codes` alone, which nothing else is to be asked for before the next call:
    /// a few of a large dictionary are read without the rest of it.
    pub fn ready_for(&self, codes: impl ExactSizeIterator<Item = usize>) -> bool {
        if let Repr::Stored(s) = &self.0
            && codes.len() <= SOME
            && self.unread() >= SOME_FROM.get()
            && s.read_some(codes)
        {
            return true;
        }
        self.ready()
    }

    /// Why a value could not be read, if one could not.
    pub fn failure(&self) -> Option<&str> {
        match &self.0 {
            Repr::Cells(_) => None,
            Repr::Stored(s) => s.failure.get().map(String::as_str),
            Repr::Pooled(p) => p.refused.load(Ordering::Relaxed).then_some(WRITING),
        }
    }

    /// Forgets that the values of a loaded column were refused to an evaluation, once what it made of them is
    /// gone: they are where they were, for the next one.
    pub fn forgive(&self) {
        if let Repr::Pooled(p) = &self.0 {
            p.refused.store(false, Ordering::Relaxed);
        }
    }

    /// Bytes that do not change once the column is read.
    pub fn base_bytes(&self) -> usize {
        match &self.0 {
            Repr::Cells(v) => cells_bytes(v),
            Repr::Stored(s) => match &s.ids {
                Ids::From(..) => 0,
                Ids::Each(v) => v.capacity().saturating_mul(4),
                // (counted with the table of the codes, found with them)
                Ids::Later(_) => 0,
            },
            Repr::Pooled(p) => p.heap_bytes(),
        }
    }

    /// Bytes of what was read since: the dictionary, and the values written out.
    pub fn read_bytes(&self) -> usize {
        match &self.0 {
            Repr::Cells(_) => 0,
            Repr::Pooled(p) => p.cells.get().map_or(0, |(_, bytes)| *bytes),
            Repr::Stored(s) => {
                let file = s.dictionary.as_ref().and_then(|d| d.open.get());
                let cells = s.cells.get();
                file.map_or(0, StoredDictionary::size)
                    .saturating_add(cells.map_or(0, |v| *s.cells_size.once(|| cells_bytes(v))))
                    .saturating_add(s.texts.get().map_or(0, |t| t.bytes))
            }
        }
    }

    /// Bytes of the dictionary held beside its texts written out, which are read instead.
    pub fn held_twice(&self) -> usize {
        match &self.0 {
            Repr::Stored(s) if s.texts.get().is_some() => {
                let file = s.dictionary.as_ref().and_then(|d| d.open.get());
                file.map_or(0, StoredDictionary::size)
            }
            _ => 0,
        }
    }

    /// Lets go of what [`Values::held_twice`] counts when nothing else holds the values.
    pub fn forget_dictionary(&mut self) {
        if self.held_twice() > 0
            && let Repr::Stored(s) = &mut self.0
            && let Some(d) = Arc::get_mut(s).and_then(|s| s.dictionary.as_mut())
        {
            d.open.take();
        }
    }

    /// Lets go of what was read ([`Values::read_bytes`]) when nothing else holds the values; read
    /// again when a query needs them. Returns the bytes freed.
    pub fn forget_read(&mut self) -> usize {
        let freed = self.read_bytes();
        match &mut self.0 {
            Repr::Stored(s) if freed > 0 => match Arc::get_mut(s) {
                Some(s) => {
                    s.cells.take();
                    s.cells_size.take();
                    s.texts.take();
                    s.some = RwLock::default();
                    // (written out again only after as many reads)
                    s.decoded = AtomicU64::new(0);
                    if let Some(d) = &mut s.dictionary {
                        d.open.take();
                    }
                    freed
                }
                None => 0,
            },
            Repr::Pooled(p) if freed > 0 => match Arc::get_mut(p) {
                Some(p) => {
                    p.cells.take();
                    freed
                }
                None => 0,
            },
            _ => 0,
        }
    }
}

/// Whether numbers of `kind` are doubles.
fn is_real(kind: NumberKind) -> bool {
    matches!(kind, NumberKind::Real | NumberKind::DateTime)
}

/// Bytes of values held one by one: a text is an allocation of its own, which takes at least 32
/// bytes and is rounded to 16.
fn cells_bytes(v: &Vec<CellValue>) -> usize {
    #[cfg(test)]
    SIZED.with(|n| n.set(n.get().saturating_add(1)));
    let text = |v: &CellValue| match v {
        CellValue::Text(s) if s.capacity() > 0 => s.capacity().saturating_add(8).max(32).next_multiple_of(16),
        _ => 0,
    };
    v.capacity()
        .saturating_mul(std::mem::size_of::<CellValue>())
        .saturating_add(v.iter().map(text).sum::<usize>())
}

#[cfg(test)]
thread_local! {
    /// How many times this thread added up the bytes of a column's values (tests).
    pub(crate) static SIZED: Cell<usize> = const { Cell::new(0) };
}

/// What [`Values::numbers`] reads a column's values as.
pub(crate) trait Stated: Copy {
    /// Whether they are doubles.
    const REAL: bool;
    fn of(v: &CellValue) -> Option<Self>;
    /// The number the bytes of a dictionary hold.
    fn stored(bytes: [u8; 8]) -> Self;
    /// The one a scale gives; doubles have none.
    fn scaled(first: i64, step: i64, id: u32) -> Self;
}

impl Stated for i64 {
    const REAL: bool = false;

    fn of(v: &CellValue) -> Option<i64> {
        match v {
            CellValue::Int(n) | CellValue::Decimal(n) => Some(*n),
            _ => None,
        }
    }

    fn stored(bytes: [u8; 8]) -> i64 {
        i64::from_le_bytes(bytes)
    }

    fn scaled(first: i64, step: i64, id: u32) -> i64 {
        // (what `IdDecoder::linear` checked at both ends)
        first.wrapping_add(step.wrapping_mul(i64::from(id)))
    }
}

impl Stated for f64 {
    const REAL: bool = true;

    fn of(v: &CellValue) -> Option<f64> {
        match v {
            CellValue::Real(x) | CellValue::DateTime(x) => Some(*x),
            _ => None,
        }
    }

    fn stored(bytes: [u8; 8]) -> f64 {
        f64::from_le_bytes(bytes)
    }

    fn scaled(_: i64, _: i64, _: u32) -> f64 {
        f64::NAN
    }
}

/// [`Values::numbers_by_id`].
#[derive(Clone, Copy)]
pub(crate) enum ById<'a> {
    /// The larger the id, the larger the number.
    Rising,
    /// The number of [`FIRST_DATA_ID`], then of each id after it: doubles.
    Reals(&'a [[u8; 8]]),
    /// The same of whole units.
    Wholes(&'a [[u8; 8]]),
    /// The same of whole units in four bytes.
    Shorts(&'a [[u8; 4]]),
}

impl Stored {
    /// Codes, the blank one included.
    fn len(&self) -> usize {
        let ids = match &self.ids {
            Ids::From(_, n) => *n,
            Ids::Each(ids) => ids.len(),
            Ids::Later(numbering) => numbering.ids().len(),
        };
        ids.saturating_add(1)
    }

    /// The data id of each code from 1 on, or the first of those that follow one another.
    fn ids(&self) -> Result<&[u32], u32> {
        match &self.ids {
            Ids::From(first, _) => Err(*first),
            Ids::Each(ids) => Ok(ids),
            Ids::Later(numbering) => Ok(numbering.ids()),
        }
    }

    /// The code of the blank data id, when some row holds it.
    fn blank(&self) -> Option<usize> {
        if !self.blanks {
            return None;
        }
        *self.blank_code.once(|| {
            let at = self.ids().ok()?.iter().position(|id| *id == NULL_DATA_ID)?;
            at.checked_add(1)
        })
    }

    /// Whether the numbers of its dictionary, doubles (`real`) or whole ones, are its values as they are.
    fn reads_as(&self, real: bool) -> bool {
        let kind = self.decoder.encoding().logical_type;
        match real {
            true => matches!(kind, None | Some(LogicalType::Double | LogicalType::DateTime)),
            false => matches!(kind, None | Some(LogicalType::Int64 | LogicalType::Decimal)),
        }
    }

    /// [`Values::numbers`].
    fn numbers<N: Stated>(&self, from: usize, out: &mut [N]) -> bool {
        let (skipped, from) = match from.checked_sub(1) {
            Some(k) => (0, k),
            None => (1, 0),
        };
        let out = out.get_mut(skipped..).unwrap_or(&mut []);
        if let Some((first, step)) = self.linear {
            if N::REAL {
                return false;
            }
            match self.ids() {
                Err(id) => {
                    for (o, k) in out.iter_mut().zip(from as u64..) {
                        *o = N::scaled(first, step, id.wrapping_add(k as u32));
                    }
                }
                Ok(ids) => {
                    for (o, id) in out.iter_mut().zip(ids.get(from..).unwrap_or(&[])) {
                        *o = N::scaled(first, step, *id);
                    }
                }
            }
            return true;
        }
        let Some(open) = self.dictionary.as_ref().and_then(|d| d.open.get()) else {
            return false;
        };
        if let Some(all) = open.short_numbers() {
            return self.read_stored(from, out, all, |b| {
                N::scaled(i64::from(i32::from_le_bytes(b)), 0, 0)
            });
        }
        match open.numbers() {
            Some((all, real)) if real == N::REAL => self.read_stored(from, out, all, N::stored),
            _ => false,
        }
    }

    /// The numbers `all` of the dictionary, each read by `read`, of the codes after the `from`-th.
    fn read_stored<N: Stated, const B: usize>(
        &self,
        from: usize,
        out: &mut [N],
        all: &[[u8; B]],
        read: impl Fn([u8; B]) -> N,
    ) -> bool {
        if (N::REAL && B == 4) || !self.reads_as(N::REAL) {
            return false;
        }
        match self.ids() {
            Err(id) => {
                // (the blank id, the only one below, is no code's then or is the first's)
                let Some(at) = (id as usize)
                    .checked_add(from)
                    .and_then(|i| i.checked_sub(FIRST_DATA_ID as usize))
                else {
                    return false;
                };
                for (o, b) in out.iter_mut().zip(all.get(at..).unwrap_or(&[])) {
                    *o = read(*b);
                }
            }
            Ok(ids) => {
                for (o, id) in out.iter_mut().zip(ids.get(from..).unwrap_or(&[])) {
                    let at = id.wrapping_sub(FIRST_DATA_ID) as usize;
                    if let Some(b) = all.get(at) {
                        *o = read(*b);
                    }
                }
            }
        }
        true
    }

    /// The data id of `code`, from 1 on.
    fn id(&self, code: usize) -> Option<u32> {
        let k = code.checked_sub(1)?;
        match &self.ids {
            Ids::From(first, n) if k < *n => u32::try_from(k).ok()?.checked_add(*first),
            Ids::From(..) => None,
            Ids::Each(v) => v.get(k).copied(),
            Ids::Later(numbering) => numbering.ids().get(k).copied(),
        }
    }

    /// The texts of the codes from `part` times [`PART`] on, decoded one after the other, where each ends, and the
    /// codes of those that are no ASCII, left out. `None`: one that cannot be read, which reading it alone tells.
    fn decoded_part(&self, part: usize) -> Option<(Vec<u8>, Vec<u32>, Vec<usize>)> {
        let file = self.dictionary.as_ref()?.open.get()?;
        let from = part.checked_mul(PART)?;
        let to = from.saturating_add(PART).min(self.len());
        let (mut all, mut others) = (Vec::new(), Vec::new());
        let mut ends = Vec::with_capacity(to.saturating_sub(from));
        for code in from..to {
            // (a blank is a text of nothing here: the caller tells it)
            if let Some(id) = self.id(code).filter(|id| *id != NULL_DATA_ID) {
                let at = id.checked_sub(FIRST_DATA_ID)? as usize;
                if !file.push_ascii(at, &mut all).ok()? {
                    others.push(code);
                    if mostly(others.len(), code.saturating_sub(from)) {
                        return None;
                    }
                }
                self.count(code);
            }
            ends.push(u32::try_from(all.len()).ok()?);
        }
        Some((all, ends, others))
    }

    /// [`StoredValues::decoded_part`] of every text, whatever its letters.
    fn texts_of_part(&self, part: usize) -> Option<(String, Vec<u32>)> {
        let file = self.dictionary.as_ref()?.open.get().filter(|f| f.is_text())?;
        let from = part.checked_mul(PART)?;
        let to = from.saturating_add(PART).min(self.len());
        let (mut all, mut ends) = (Vec::new(), Vec::with_capacity(to.saturating_sub(from)));
        let (mut symbols, mut text) = (Vec::new(), String::new());
        for code in from..to {
            if let Some(id) = self.id(code).filter(|id| *id != NULL_DATA_ID) {
                let at = id.checked_sub(FIRST_DATA_ID)? as usize;
                if !file.push_ascii(at, &mut all).ok()? {
                    if !self.decoder.text(id, file, &mut symbols, &mut text).ok()? {
                        return None;
                    }
                    all.extend_from_slice(text.as_bytes());
                }
                self.count(code);
            }
            ends.push(u32::try_from(all.len()).ok()?);
        }
        Some((String::from_utf8(all).ok()?, ends))
    }

    /// Counts the text of `code`, decoded once more ([`COUNTED`]).
    fn count(&self, code: usize) {
        if code.is_multiple_of(COUNTED.get()) {
            self.decoded.fetch_add(COUNTED.get() as u64, Ordering::Relaxed);
        }
    }

    fn cell(&self, code: usize) -> Cow<'_, CellValue> {
        if let Some(v) = self.cells.get() {
            return Cow::Borrowed(v.get(code).unwrap_or(&BLANK));
        }
        let Some(id) = self.id(code).filter(|id| *id != NULL_DATA_ID) else {
            return Cow::Borrowed(&BLANK);
        };
        if let Some(text) = self.texts.get().and_then(|t| t.get(code)) {
            return Cow::Owned(CellValue::Text(text.to_string()));
        }
        let file = match &self.dictionary {
            None => None,
            Some(d) => {
                if d.open.get().is_none()
                    && let Some(v) = read(&self.some).get(&code)
                {
                    return Cow::Owned(v.clone());
                }
                if d.open.get().is_none() && !self.read_now() {
                    // refused or not read: the evaluation gives no answer
                    return Cow::Borrowed(&BLANK);
                }
                match d.open.get() {
                    Some(f) => Some(f),
                    // written out while it was read
                    None => {
                        let v = self.cells.get().and_then(|v| v.get(code));
                        return Cow::Borrowed(v.unwrap_or(&BLANK));
                    }
                }
            }
        };
        match self.decoder.value(id, file) {
            Ok(v) => {
                if matches!(v, CellValue::Text(_)) {
                    self.count(code);
                }
                Cow::Owned(v)
            }
            Err(e) => {
                self.fail(e.to_string());
                Cow::Borrowed(&BLANK)
            }
        }
    }

    fn with<R>(&self, code: usize, read: impl FnOnce(&CellValue) -> R) -> R {
        let written = self.texts.get();
        let file = self.dictionary.as_ref().and_then(|d| d.open.get());
        if self.cells.get().is_none()
            && (written.is_some() || file.is_some())
            && let Some(id) = self.id(code).filter(|id| *id != NULL_DATA_ID)
        {
            // (taken while `read` runs: a value it reads in turn has memory of its own)
            let (mut symbols, mut text) = TEXT.try_with(Cell::take).unwrap_or_default();
            let known = if let Some(written) = written.and_then(|t| t.get(code)) {
                text.clear();
                text.push_str(written);
                true
            } else if let Some(file) = file
                && let Ok(true) = self.decoder.text(id, file, &mut symbols, &mut text)
            {
                self.count(code);
                true
            } else {
                false
            };
            if known {
                let cell = CellValue::Text(text);
                let out = read(&cell);
                if let CellValue::Text(text) = cell
                    && text.capacity().max(symbols.capacity()) <= KEPT_TEXT
                {
                    let _ = TEXT.try_with(|t| t.set((symbols, text)));
                }
                return out;
            }
        }
        read(&self.cell(code))
    }

    /// Reads the dictionary, a value being needed; `false`: it could not be, and the evaluation
    /// fails.
    fn read_now(&self) -> bool {
        let bytes = self.dictionary.as_ref().map_or(0, |d| d.at.len());
        if self.failure.get().is_some() {
            self.unread.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        if !admitted(bytes, READING) {
            // (what the evaluation makes of the column goes with it)
            let _ = self.failure.set(READING.into());
            return false;
        }
        match self.read() {
            Ok(()) => true,
            Err(Miss::Error(m) | Miss::Unavailable(m)) => {
                self.fail(m);
                false
            }
        }
    }

    /// Reads the values of `codes` alone ([`Values::ready_for`]); `false`: they are too many, or spread over most of
    /// the file, or it is to be read whole.
    fn read_some(&self, codes: impl Iterator<Item = usize>) -> bool {
        let Some(d) = self.dictionary.as_ref().filter(|_| self.failure.get().is_none()) else {
            return false;
        };
        let mut wanted: BTreeMap<usize, usize> = BTreeMap::new();
        {
            let known = read(&self.some);
            for code in codes {
                // (a blank has no value there)
                if let Some(id) = self.id(code).filter(|id| *id != NULL_DATA_ID)
                    && !known.contains_key(&code)
                {
                    wanted.insert(code, id.saturating_sub(FIRST_DATA_ID) as usize);
                }
            }
        }
        if wanted.is_empty() {
            return true;
        }
        // (who asks for others each time is soon better served by the whole)
        if self.some_read.fetch_add(1, Ordering::Relaxed) >= SOME_TIMES {
            return false;
        }
        let places: Vec<usize> = wanted.values().copied().collect();
        let Some(values) = some_of(&d.abf, &d.at, &places, false) else {
            self.some_read.store(SOME_TIMES, Ordering::Relaxed);
            return false;
        };
        let logical = self.decoder.encoding().logical_type;
        let values = wanted.into_keys().zip(values);
        self.some
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend(values.map(|(code, v)| (code, convert(v, logical))));
        bicraft_env::timings::mark("column: some values read");
        true
    }

    fn fail(&self, why: String) {
        let _ = self.failure.set(why);
        self.unread.fetch_add(1, Ordering::Relaxed);
    }

    fn read(&self) -> Result<(), Miss> {
        let Some(d) = &self.dictionary else {
            return Ok(());
        };
        let _one = d
            .reading
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if d.open.get().is_some() || self.cells.get().is_some() || self.texts.get().is_some() {
            return Ok(());
        }
        let error = |e: bicraft_vertipaq::Error| Miss::Error(e.to_string());
        let open = read_backing(&d.abf, &d.at, |b| {
            StoredDictionary::open(b.into_owned()).map_err(error)
        })?;
        bicraft_env::timings::mark("column: dictionary read");
        if let Some(open) = open {
            let _ = d.open.set(open);
            return Ok(());
        }
        // texts that do not follow each other in the order of their handles
        let whole = read_backing(&d.abf, &d.at, |b| parse_dictionary(&b).map_err(error))?;
        let ids: Vec<u32> = (1..self.len())
            .map(|c| self.id(c).unwrap_or(NULL_DATA_ID))
            .collect();
        let read = ids_to_values(&ids, Some(&whole), self.decoder.encoding()).map_err(error)?;
        let mut cells = Vec::with_capacity(self.len());
        cells.push(CellValue::Null);
        cells.extend(read);
        let _ = self.cells.set(cells);
        Ok(())
    }

    /// Every value one by one.
    fn all(&self) -> &[CellValue] {
        if let Some(v) = self.cells.get() {
            return v;
        }
        // a text's cell and allocation, 32 bytes each at least
        let bytes = self.len().saturating_mul(64);
        if self.failure.get().is_some() {
            self.unread.fetch_add(1, Ordering::Relaxed);
            return &[];
        }
        if !admitted(bytes, WRITING) {
            let _ = self.failure.set(WRITING.into());
            return &[];
        }
        // the dictionary first: reading one that is not in order fills `cells` itself
        let unread = self.dictionary.as_ref().is_some_and(|d| d.open.get().is_none());
        if unread && !self.read_now() {
            return &[];
        }
        self.cells
            .once(|| (0..self.len()).map(|c| self.cell(c).into_owned()).collect())
    }
}

/// The values as a slice: each is written out and kept, 5 times the memory of the file for a text.
/// [`Values::cell`] and [`Values::cells`] read them where they are.
impl Deref for Values {
    type Target = [CellValue];

    fn deref(&self) -> &[CellValue] {
        match &self.0 {
            Repr::Cells(v) => v,
            Repr::Stored(s) => s.all(),
            Repr::Pooled(p) => p.all(),
        }
    }
}

impl From<Vec<CellValue>> for Values {
    fn from(v: Vec<CellValue>) -> Self {
        Values(Repr::Cells(v))
    }
}

impl PartialEq for Values {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.cells().zip(other.cells()).all(|(a, b)| a == b)
    }
}

impl<'a> IntoIterator for &'a Values {
    type Item = &'a CellValue;
    type IntoIter = std::slice::Iter<'a, CellValue>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
