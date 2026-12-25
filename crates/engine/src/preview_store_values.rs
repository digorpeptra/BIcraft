//! The distinct values of a column, by code (code 0: blank). A column of the backup with many
//! values keeps what its file has (`docs/beyond-ram.md`, "Values read when a query needs them"):
//! the data id of each code, and the `.dictionary` file as it is stored, read the first time a
//! query needs a value. Counting ten million order numbers, grouping by a key or summing a column
//! reads its codes only. Other columns hold their values one by one.
//! Role: read column value (incremental)

use std::borrow::Cow;
use std::cell::Cell;
use std::ops::{Deref, Range};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use bicraft_vertipaq::dictionary::{XM_TYPE_LONG, XM_TYPE_REAL, XM_TYPE_STRING};
use bicraft_vertipaq::{
    CellValue, ColumnEncoding, DictionaryHead, EncodingKind, FIRST_DATA_ID, IdDecoder, NULL_DATA_ID,
    StoredDictionary, convert, ids_to_values, parse_dictionary,
};

use super::super::limit;
use super::{Backing, Miss, admitted, read_backing};

/// Columns of the backup with at least this many values keep them as their file does. A smaller
/// column's take 16 MB at most and are read at once: a filter on a text compares it with every
/// value, which costs half as much again when each is decoded. (Few in tests, so that they do.)
#[cfg(not(test))]
const STORED_FROM: usize = 1 << 18;
#[cfg(test)]
const STORED_FROM: usize = 16;

/// Texts decoded from a column's file, as many times over as it has values, past which they are
/// written out ([`Values::keep_read_again`]).
const READ_AGAIN: u64 = limit(2, 1 << 20) as u64;

/// One text decoded in as many is counted, for all of them: the threads that decode them would
/// otherwise wait for one another at each.
const COUNTED: usize = limit(64, 1);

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
}

/// Values decoded when they are read.
#[derive(Debug)]
struct Stored {
    /// Codes, the blank one included.
    len: usize,
    ids: Ids,
    /// The code of the blank data id, when some row holds it.
    blank: Option<usize>,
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
    /// They follow one another from this one.
    From(u32),
    Each(Vec<u32>),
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
    /// Those of each part, and where each ends.
    parts: Vec<(Box<str>, Box<[u32]>)>,
    bytes: usize,
}

impl Texts {
    /// `None`: a part's texts take more than 32 bits count.
    fn part(texts: impl Iterator<Item = String>) -> Option<(Box<str>, Box<[u32]>)> {
        let (mut all, mut ends) = (String::new(), Vec::with_capacity(PART));
        for text in texts {
            all.push_str(&text);
            ends.push(u32::try_from(all.len()).ok()?);
        }
        Some((all.into_boxed_str(), ends.into_boxed_slice()))
    }

    fn new(parts: Vec<(Box<str>, Box<[u32]>)>) -> Texts {
        let of =
            |(all, ends): &(Box<str>, Box<[u32]>)| all.len().saturating_add(ends.len().saturating_mul(4));
        let bytes = parts.iter().map(of).sum();
        Texts { parts, bytes }
    }

    #[inline]
    fn get(&self, code: usize) -> Option<&str> {
        let (all, ends) = self.parts.get(code / PART)?;
        let at = code % PART;
        let from = match at.checked_sub(1) {
            Some(before) => *ends.get(before)? as usize,
            None => 0,
        };
        all.get(from..*ends.get(at)? as usize)
    }
}

static BLANK: CellValue = CellValue::Null;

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

    /// Whether every value is a number: whole, Currency or real.
    pub fn numbers(self) -> bool {
        !self.any(Kinds::OTHER)
    }
}

impl Values {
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
        for id in distinct.iter().filter(|_| linear.is_none()) {
            let known = match &dictionary {
                Some(d) => {
                    *id == NULL_DATA_ID
                        || id
                            .checked_sub(FIRST_DATA_ID)
                            .is_some_and(|i| u64::from(i) < d.head.len)
                }
                None => decoder.value(*id, None).is_ok(),
            };
            if !known {
                return Ok(Err(distinct));
            }
        }
        let first = distinct.first().copied().unwrap_or(FIRST_DATA_ID);
        let len = distinct.len().saturating_add(1);
        let ids = match (first..).zip(&distinct).all(|(want, id)| want == *id) {
            true => Ids::From(first),
            false => {
                let mut ids = distinct;
                ids.shrink_to_fit();
                Ids::Each(ids)
            }
        };
        Ok(Ok(Values(Repr::Stored(Arc::new(Stored {
            len,
            ids,
            blank,
            decoder,
            linear,
            dictionary,
            cells: OnceLock::new(),
            cells_size: OnceLock::new(),
            texts: OnceLock::new(),
            decoded: AtomicU64::new(0),
            failure: OnceLock::new(),
            unread: Arc::clone(unread),
        })))))
    }

    /// `(a, b)` when each value that is not blank is known to be the whole number or Currency value
    /// `a + b * id` of its data id.
    pub(super) fn linear(&self) -> Option<(i64, i64)> {
        match &self.0 {
            Repr::Cells(_) => None,
            Repr::Stored(s) => s.linear,
        }
    }

    /// Codes, the blank one included (no value is read).
    pub fn len(&self) -> usize {
        match &self.0 {
            Repr::Cells(v) => v.len(),
            Repr::Stored(s) => s.len,
        }
    }

    /// The value of `code` (blank past the last).
    pub fn cell(&self, code: usize) -> Cow<'_, CellValue> {
        match &self.0 {
            Repr::Cells(v) => Cow::Borrowed(v.get(code).unwrap_or(&BLANK)),
            Repr::Stored(s) => s.cell(code),
        }
    }

    /// `read` of the value of `code` ([`Values::cell`]): a text read from its file is written over the last
    /// one this thread read, so that reading millions of them allocates nothing.
    pub fn with<R>(&self, code: usize, read: impl FnOnce(&CellValue) -> R) -> R {
        match &self.0 {
            Repr::Cells(v) => read(v.get(code).unwrap_or(&BLANK)),
            Repr::Stored(s) => s.with(code, read),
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
        let often = s.decoded.load(Ordering::Relaxed) / READ_AGAIN >= s.len as u64;
        let file = s.dictionary.as_ref().map_or(0, |d| d.at.len());
        (often && s.cells.get().is_none() && s.texts.get().is_none())
            .then(|| s.len.saturating_mul(4).saturating_add(file.saturating_mul(2)))
    }

    /// Writes out the texts [`Values::read_again`] counts, once the caller reserved them.
    pub fn keep_read_again(&self) {
        if let Repr::Stored(s) = &self.0
            && s.cells.get().is_none()
            && s.texts.get().is_none()
        {
            let parts = bicraft_scan::pool::map(s.len.div_ceil(PART), |k| {
                let from = k.saturating_mul(PART);
                let codes = from..from.saturating_add(PART).min(s.len);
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

    /// Whether the value of `code` is blank (no value is read).
    pub fn is_blank(&self, code: usize) -> bool {
        match &self.0 {
            Repr::Cells(v) => matches!(v.get(code), Some(CellValue::Null) | None),
            Repr::Stored(s) => code == 0 || code >= s.len || s.blank == Some(code),
        }
    }

    /// How many values are not blank (no value is read).
    pub fn present(&self) -> usize {
        match &self.0 {
            Repr::Cells(v) => v.iter().filter(|v| !matches!(v, CellValue::Null)).count(),
            Repr::Stored(s) => s
                .len
                .saturating_sub(1)
                .saturating_sub(usize::from(s.blank.is_some())),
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
        // (the values of a scale of whole numbers are all of the first one's kind)
        if let Repr::Stored(s) = &self.0
            && s.linear.is_some()
        {
            let blank = |v: &Cow<'_, CellValue>| matches!(v.as_ref(), CellValue::Null);
            let first = self.cells().find(|v| !blank(v));
            return first.map_or(Kinds(0), |v| kind_of(&v));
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
        }
    }

    /// Bytes to read from the backup before a value can be given (0: none).
    pub fn unread(&self) -> usize {
        match &self.0 {
            Repr::Cells(_) => 0,
            Repr::Stored(s) => match &s.dictionary {
                Some(d) if d.open.get().is_none() && s.cells.get().is_none() && s.texts.get().is_none() => {
                    d.at.len()
                }
                _ => 0,
            },
        }
    }

    /// Whether every value was written out although its file has them (tests: what should read them
    /// where they are does).
    #[cfg(test)]
    pub fn written_out(&self) -> bool {
        matches!(&self.0, Repr::Stored(s) if s.cells.get().is_some() || s.texts.get().is_some())
    }

    /// As if the texts had been decoded often enough to be written out (tests).
    #[cfg(test)]
    pub fn decoded_often(&self) {
        if let Repr::Stored(s) = &self.0 {
            let often = READ_AGAIN.saturating_mul(s.len as u64);
            s.decoded.fetch_add(often, Ordering::Relaxed);
        }
    }

    /// Reads what [`Values::unread`] counts now, once the caller reserved it.
    pub fn read(&self) -> Result<(), Miss> {
        match &self.0 {
            Repr::Cells(_) => Ok(()),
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

    /// Why a value could not be read, if one could not.
    pub fn failure(&self) -> Option<&str> {
        match &self.0 {
            Repr::Cells(_) => None,
            Repr::Stored(s) => s.failure.get().map(String::as_str),
        }
    }

    /// Bytes that do not change once the column is read.
    pub fn base_bytes(&self) -> usize {
        match &self.0 {
            Repr::Cells(v) => cells_bytes(v),
            Repr::Stored(s) => match &s.ids {
                Ids::From(_) => 0,
                Ids::Each(v) => v.capacity().saturating_mul(4),
            },
        }
    }

    /// Bytes of what was read since: the dictionary, and the values written out.
    pub fn read_bytes(&self) -> usize {
        match &self.0 {
            Repr::Cells(_) => 0,
            Repr::Stored(s) => {
                let file = s.dictionary.as_ref().and_then(|d| d.open.get());
                let cells = s.cells.get();
                file.map_or(0, StoredDictionary::size)
                    .saturating_add(cells.map_or(0, |v| *s.cells_size.get_or_init(|| cells_bytes(v))))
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
                    // (written out again only after as many reads)
                    s.decoded = AtomicU64::new(0);
                    if let Some(d) = &mut s.dictionary {
                        d.open.take();
                    }
                    freed
                }
                None => 0,
            },
            _ => 0,
        }
    }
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

impl Stored {
    /// The data id of `code`, from 1 on.
    fn id(&self, code: usize) -> Option<u32> {
        let k = code.checked_sub(1)?;
        match &self.ids {
            Ids::From(first) if code < self.len => u32::try_from(k).ok()?.checked_add(*first),
            Ids::From(_) => None,
            Ids::Each(v) => v.get(k).copied(),
        }
    }

    /// Counts the text of `code`, decoded once more ([`COUNTED`]).
    fn count(&self, code: usize) {
        if code.is_multiple_of(COUNTED) {
            self.decoded.fetch_add(COUNTED as u64, Ordering::Relaxed);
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
        if let Some(open) = open {
            let _ = d.open.set(open);
            return Ok(());
        }
        // texts that do not follow each other in the order of their handles
        let whole = read_backing(&d.abf, &d.at, |b| parse_dictionary(&b).map_err(error))?;
        let ids: Vec<u32> = (1..self.len)
            .map(|c| self.id(c).unwrap_or(NULL_DATA_ID))
            .collect();
        let read = ids_to_values(&ids, Some(&whole), self.decoder.encoding()).map_err(error)?;
        let mut cells = Vec::with_capacity(self.len);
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
        let bytes = self.len.saturating_mul(64);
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
            .get_or_init(|| (0..self.len).map(|c| self.cell(c).into_owned()).collect())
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
