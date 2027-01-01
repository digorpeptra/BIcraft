//! A column while its rows are read, chunk by chunk. A column of few distinct values is coded as they come
//! ([`CodedColumn`]); once they are many, looking each row up in an index larger than the processor's caches
//! costs more than reading the rows did, and one thread does it. The rows then wait as they came, and
//! [`GrowingColumn::settle`] numbers them together, on every thread: the numbers (or the hashes of the texts)
//! are shared out by hash into parts whose index fits a cache, each part finds the first row of each of its
//! values, and the codes follow from the order of those first rows. The column is the one pushing each row
//! makes, to the code.
//!
//! Texts stay in the buffers they came in ([`TextPool`]). Those of a column with a value for each row are not
//! even numbered: their tags, made when they were read, tell that they all differ ([`all_apart`]).
//!
//! Role: store column

use bicraft_env::seams::Seam;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError};

use crate::coded::{bits_and_kind, hash_text, mixed, number_of, text_tag};
use crate::encode::Runner;
use crate::later::{KeptRows, Later, Mapped, Narrow, alike, mapped, numbered};
use crate::textpool::{Taken, all_apart};
use crate::{CellValue, CodedColumn, Error, Numbers, TextPool, TextRows};

/// The distinct values from which the rows that follow wait (few in tests).
pub(crate) const MANY: Seam =
    Seam::new("vertipaq::growing::MANY", if cfg!(test) { 24 } else { 1 << 17 }).or(1 << 17);
/// The texts of some rows from which they wait whatever the column holds, most having one of their own.
const MANY_APART: Seam = Seam::new(
    "vertipaq::growing::MANY_APART",
    if cfg!(test) { 100 } else { 1 << 14 },
)
.or(1 << 14);
/// The rows a thread takes at once; each is told by 16 bits.
const BLOCK: Seam = Seam::new("vertipaq::growing::BLOCK", if cfg!(test) { 32 } else { 1 << 16 }).or(1 << 16);
/// The values of a part, about: an index of twice as many slots stays in a core's own cache.
const PART: Seam = Seam::new("vertipaq::growing::PART", if cfg!(test) { 16 } else { 1 << 14 }).or(1 << 14);
/// Parts at most: a block's rows are written to as many places at once.
const MOST_PARTS: usize = 1 << 10;
/// The texts made before they are put in the column.
const MADE: Seam = Seam::new("vertipaq::growing::MADE", if cfg!(test) { 100 } else { 1 << 20 }).or(1 << 20);
/// The rows kept for later whose codes are made at once: they are put in the column and given back before the next.
const AGAIN_AT_ONCE: Seam = Seam::new("vertipaq::growing::AGAIN_AT_ONCE", 16);
/// The rows under which a chunk is short: those of numbers are gathered before they are kept for later. A piece of
/// memory for each of thousands of chunks would keep what lies between them from the system.
pub(crate) const SHORT: Seam =
    Seam::new("vertipaq::growing::SHORT", if cfg!(test) { 60 } else { 1 << 15 }).or(1 << 15);
/// The rows gathered.
const GATHERED: Seam = Seam::new(
    "vertipaq::growing::GATHERED",
    if cfg!(test) { 100 } else { 1 << 16 },
)
.or(1 << 16);
/// The texts compared at once.
const TOGETHER: usize = 64;

/// A row that has the first of its values, until its code is known (0 is a blank's).
const FIRST: u32 = 1;
/// Marks the place of the first row of a value, for a row that is not the first.
const AGAIN: u32 = 1 << 31;

/// Consecutive rows as they came: numbers of one kind, with the rows that are blanks (none when empty), or
/// texts.
#[derive(Debug, Clone)]
pub enum Rows {
    Int(Vec<i64>, Vec<bool>),
    Decimal(Vec<i64>, Vec<bool>),
    Real(Vec<f64>, Vec<bool>),
    DateTime(Vec<f64>, Vec<bool>),
    Texts(TextRows),
}

impl Rows {
    /// Rows.
    pub fn len(&self) -> usize {
        match self {
            Rows::Int(v, _) | Rows::Decimal(v, _) => v.len(),
            Rows::Real(v, _) | Rows::DateTime(v, _) => v.len(),
            Rows::Texts(t) => t.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The values to be numbered: a text the rows of a chunk share is one.
    fn values(&self) -> usize {
        match self {
            Rows::Texts(t) => t.kept(),
            _ => self.len(),
        }
    }

    /// The bytes they take once numbered, about, most of their values being new: more than they do now.
    pub(crate) fn bytes(&self) -> usize {
        match self {
            // (with what tells them apart while they are numbered)
            Rows::Texts(t) => t.heap_bytes().saturating_add(self.values().saturating_mul(8)),
            // (a number in the pool, and its code)
            _ => self.values().saturating_mul(12),
        }
    }

    /// The tag of each text, of rows of texts.
    fn tags(&self) -> Option<&[u32]> {
        match self {
            Rows::Texts(t) => Some(t.tags()),
            _ => None,
        }
    }

    /// Which kind of number they are, none of texts.
    pub(crate) fn kind(&self) -> Option<u8> {
        match self {
            Rows::Int(..) => Some(0),
            Rows::Decimal(..) => Some(1),
            Rows::Real(..) => Some(2),
            Rows::DateTime(..) => Some(3),
            Rows::Texts(_) => None,
        }
    }

    pub(crate) fn append_to(&self, column: &mut CodedColumn) -> Result<(), Error> {
        match self {
            Rows::Int(v, blank) => column.extend_numbers(Numbers::Int(v), blank),
            Rows::Decimal(v, blank) => column.extend_numbers(Numbers::Decimal(v), blank),
            Rows::Real(v, blank) => column.extend_numbers(Numbers::Real(v), blank),
            Rows::DateTime(v, blank) => column.extend_numbers(Numbers::DateTime(v), blank),
            Rows::Texts(t) => column.append_texts(t),
        }
    }

    /// Makes room for `rows` rows in all.
    fn reserve(&mut self, rows: usize) {
        match self {
            Rows::Int(v, _) | Rows::Decimal(v, _) => v.reserve_exact(rows.saturating_sub(v.len())),
            Rows::Real(v, _) | Rows::DateTime(v, _) => v.reserve_exact(rows.saturating_sub(v.len())),
            Rows::Texts(_) => {}
        }
    }

    /// Appends `more`, numbers of the same kind.
    fn extend(&mut self, more: &Rows) {
        fn all<T: Copy>((v, blank): (&mut Vec<T>, &mut Vec<bool>), (more, blanks): (&[T], &[bool])) {
            // (no flag: none is blank)
            if !blank.is_empty() || !blanks.is_empty() {
                blank.resize(v.len(), false);
                blank.extend_from_slice(blanks);
                blank.resize(v.len().saturating_add(more.len()), false);
            }
            v.extend_from_slice(more);
        }
        match (self, more) {
            (Rows::Int(v, b), Rows::Int(w, c)) | (Rows::Decimal(v, b), Rows::Decimal(w, c)) => {
                all((v, b), (w, c));
            }
            (Rows::Real(v, b), Rows::Real(w, c)) | (Rows::DateTime(v, b), Rows::DateTime(w, c)) => {
                all((v, b), (w, c));
            }
            _ => {}
        }
    }

    /// Keeps the first `rows` rows.
    pub(crate) fn truncate(&mut self, rows: usize) {
        match self {
            Rows::Int(v, blank) | Rows::Decimal(v, blank) => {
                v.truncate(rows);
                blank.truncate(rows);
            }
            Rows::Real(v, blank) | Rows::DateTime(v, blank) => {
                v.truncate(rows);
                blank.truncate(rows);
            }
            Rows::Texts(t) => t.truncate(rows),
        }
    }

    /// Keeps the entries that `codes`, each one more than the place of one, go up to.
    pub(crate) fn truncate_to_codes(&mut self, codes: &[u32]) -> Result<(), Error> {
        let most = crate::later::greatest(codes) as usize;
        if most > self.len() {
            return Err(Error::LimitExceeded("a code out of range".into()));
        }
        self.truncate(most);
        Ok(())
    }

    /// Whether the row `at` of some numbers is flagged as a blank.
    pub(crate) fn is_blank(&self, at: usize) -> bool {
        match self {
            Rows::Int(_, blank) | Rows::Decimal(_, blank) => blank.get(at).copied().unwrap_or(false),
            Rows::Real(_, blank) | Rows::DateTime(_, blank) => blank.get(at).copied().unwrap_or(false),
            Rows::Texts(_) => false,
        }
    }

    /// The value at `at`, of numbers.
    pub(crate) fn cell(&self, at: usize) -> CellValue {
        let cell = match self {
            Rows::Int(v, _) => v.get(at).map(|n| CellValue::Int(*n)),
            Rows::Decimal(v, _) => v.get(at).map(|n| CellValue::Decimal(*n)),
            Rows::Real(v, _) => v.get(at).map(|x| CellValue::Real(*x)),
            Rows::DateTime(v, _) => v.get(at).map(|x| CellValue::DateTime(*x)),
            Rows::Texts(t) => t.text(at).map(|t| CellValue::Text(t.to_string())),
        };
        cell.unwrap_or(CellValue::Null)
    }
}

impl crate::firsts::Numbers for Rows {
    fn len(&self) -> usize {
        Rows::len(self)
    }

    fn each_bits(&self, mut take: impl FnMut(Option<u64>)) {
        fn all<T: Copy>(v: &[T], blank: &[bool], bits: impl Fn(T) -> u64, mut take: impl FnMut(Option<u64>)) {
            match blank.is_empty() {
                true => v.iter().for_each(|v| take(Some(bits(*v)))),
                false => {
                    for (row, v) in v.iter().enumerate() {
                        let blank = blank.get(row).copied().unwrap_or(false);
                        take((!blank).then(|| bits(*v)));
                    }
                }
            }
        }
        match self {
            Rows::Int(v, blank) | Rows::Decimal(v, blank) => all(v, blank, |n| n as u64, &mut take),
            Rows::Real(v, blank) | Rows::DateTime(v, blank) => all(v, blank, f64::to_bits, &mut take),
            Rows::Texts(_) => {}
        }
    }
}

/// A column being read. [`GrowingColumn::finish`] gives it whole.
#[derive(Debug, Clone, Default)]
pub struct GrowingColumn {
    /// The rows numbered so far.
    column: CodedColumn,
    /// Those after them, all numbers of one kind or all texts.
    waiting: Vec<Rows>,
    bytes: usize,
    /// Those after these, kept in few bytes until the column is read ([`GrowingColumn::append_later`]), and the
    /// bytes they take.
    later: Vec<Later>,
    later_bytes: usize,
    /// The last of them are being gathered ([`SHORT`]).
    open: bool,
    /// What reads the column packs its codes at once ([`GrowingColumn::finish_loose`]).
    loose: bool,
    /// The tag of each text of `column` numbered here, one list after the other: of all of them, or not used.
    tags: Vec<Vec<u32>>,
    /// The values the last rows numbered gave the column, and how many rows they were.
    fresh: (usize, usize),
}

/// See [`GrowingColumn::by_chunks`].
#[derive(Debug)]
pub struct ByChunks<'a> {
    /// The distinct values, in the order the rows first have them, and no row.
    values: CodedColumn,
    /// The first row of each chunk, the code of each of its values, and its rows' own codes.
    chunks: Vec<(usize, Vec<u32>, &'a Narrow)>,
    rows: usize,
}

impl ByChunks<'_> {
    /// Rows.
    pub fn len(&self) -> usize {
        self.rows
    }

    pub fn is_empty(&self) -> bool {
        self.rows == 0
    }

    /// How many distinct values there are, the blank one of them, until [`ByChunks::values`] takes them.
    pub fn distinct_len(&self) -> usize {
        self.values.distinct_len()
    }

    /// A column that has each distinct value on one row, the blank's first, in the order of the codes.
    pub fn values(&mut self) -> CodedColumn {
        let mut values = std::mem::take(&mut self.values);
        let codes: Vec<u32> = (0u32..).take(values.distinct_len()).collect();
        values.add_codes(&codes);
        values
    }

    /// Makes each code that the chunks give a value the one `of` has at its place.
    pub fn renumber(&mut self, of: &[u32]) {
        for code in self.chunks.iter_mut().flat_map(|(_, codes, _)| codes) {
            *code = of.get(*code as usize).copied().unwrap_or(0);
        }
    }

    /// Puts the codes of the rows from `from` on in `out`.
    pub fn fill(&self, from: usize, out: &mut [u32]) {
        let mut k = self
            .chunks
            .partition_point(|(start, ..)| *start <= from)
            .saturating_sub(1);
        let (mut rest, mut row) = (out, from);
        while !rest.is_empty()
            && let Some((start, codes, own)) = self.chunks.get(k)
        {
            k = k.saturating_add(1);
            let end = self.chunks.get(k).map_or(self.rows, |(next, ..)| *next);
            let (now, after) = rest.split_at_mut(end.saturating_sub(row).min(rest.len()));
            own.fill(row.saturating_sub(*start), now, |code| {
                codes.get(code as usize).copied().unwrap_or(0)
            });
            (rest, row) = (after, end);
        }
    }
}

impl GrowingColumn {
    /// The rows numbered so far: those of [`GrowingColumn::waiting_bytes`] come after them.
    pub fn numbered(&self) -> &CodedColumn {
        &self.column
    }

    /// How its rows are held, for a log of what takes time: counts alone, no value.
    pub fn form(&self) -> String {
        let coded = (self.column.len(), self.column.distinct_len());
        let (mut texts, mut entries, mut narrow, mut rows) = (0usize, 0usize, 0usize, 0usize);
        for later in &self.later {
            match later {
                Later::Texts(t, _) => (texts, entries) = (texts + 1, entries.saturating_add(t.kept())),
                Later::Coded(e, _) => (texts, entries) = (texts + 1, entries.saturating_add(e.len())),
                Later::Rows(_) => rows += 1,
                _ => narrow += 1,
            }
        }
        format!(
            "{} rows: {} numbered with {} values; {} pieces wait; kept for later {texts} by {entries} values of their own, \
             {narrow} as distances, {rows} as they came",
            self.len(),
            coded.0,
            coded.1,
            self.waiting.len()
        )
    }

    /// Those that wait after them.
    pub(crate) fn unnumbered(&self) -> &[Rows] {
        &self.waiting
    }

    /// Those kept for later after these.
    pub(crate) fn kept_for_later(&self) -> &[Later] {
        &self.later
    }

    /// Whether each chunk of the rows kept for later has its values told apart.
    pub fn told_apart(&self) -> bool {
        self.later
            .iter()
            .all(|rows| matches!(rows, Later::Texts(..) | Later::Coded(..)))
    }

    /// Whether some rows wait to be numbered.
    pub fn has_waiting(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// Whether most of its rows have their codes, packed as they came: they are read back in several times longer than those
    /// left take to be numbered.
    pub fn is_mostly_numbered(&self) -> bool {
        self.column.len() > self.len() / 2
    }

    /// Rows, those that wait among them.
    pub fn len(&self) -> usize {
        let waiting = self.waiting.iter().map(Rows::len);
        let later = self.later.iter().map(Later::len);
        self.column.len().saturating_add(waiting.chain(later).sum())
    }

    pub fn is_empty(&self) -> bool {
        self.column.is_empty() && self.waiting.is_empty() && self.later.is_empty()
    }

    /// The bytes the rows that wait take once numbered, about.
    pub fn waiting_bytes(&self) -> usize {
        self.bytes.saturating_add(self.later_bytes)
    }

    /// The bytes that numbering the rows that wait takes beside them while it lasts, about: the hash, the place and the part
    /// of each, and first those kept for later as they came.
    pub fn numbering_bytes(&self) -> usize {
        const A_ROW: usize = 14;
        let waiting = self.waiting.iter().map(Rows::values);
        let later = self.later.iter().map(Later::len);
        let waiting = waiting.fold(0, usize::saturating_add).saturating_mul(A_ROW);
        waiting.saturating_add(later.fold(0, usize::saturating_add).saturating_mul(A_ROW + 8))
    }

    /// Bytes held, about.
    pub fn heap_bytes(&self) -> usize {
        self.column
            .heap_bytes()
            .saturating_add(self.bytes)
            .saturating_add(self.later_bytes)
            .saturating_add(self.tags.iter().map(|t| t.capacity().saturating_mul(4)).sum())
    }

    /// Appends `rows` of a column that may never be read: they are compared with nothing and take no code until
    /// it is, when they can be kept in few bytes meanwhile. The column is the one [`GrowingColumn::append`] makes.
    pub fn append_later(&mut self, rows: Rows, run: Runner<'_>) -> Result<(), Error> {
        if rows.is_empty() {
            return Ok(());
        }
        // (once some rows are kept, those that follow are too, whatever they take)
        if self.later.is_empty() && !self.is_empty() {
            return self.append(rows, run);
        }
        let short = rows.len() < SHORT.get();
        let numbers = rows.kind().is_some();
        if self.later.is_empty() && short && !numbers {
            return self.append(rows, run);
        }
        let rows = match short && numbers {
            true => match self.gather(rows) {
                Some(rows) => rows,
                None => return Ok(()),
            },
            false => rows,
        };
        match Later::of(rows) {
            Later::Rows(rows) if self.later.is_empty() => self.append(rows, run),
            rows => {
                self.keep(rows);
                Ok(())
            }
        }
    }

    /// [`GrowingColumn::append_later`] of rows that are in few bytes already.
    pub fn append_kept(&mut self, rows: KeptRows, run: Runner<'_>) -> Result<(), Error> {
        for rows in rows.0.into_iter().filter(|rows| rows.len() > 0) {
            if self.later.is_empty() && !self.is_empty() {
                self.append_again(rows, run)?;
            } else if matches!(rows, Later::Rows(Rows::Texts(_))) {
                // (the pages of a file, long already)
                self.keep(rows);
            } else {
                // Copied by the thread that keeps them all: kept where each thread that reads the file made them, among what
                // it takes and lets go of, they hold several times their size from the system.
                self.keep(rows.clone());
            }
        }
        Ok(())
    }

    /// Puts a short chunk of numbers after those gathered; gives rows to be kept: enough of them, or some that do not go
    /// with others.
    fn gather(&mut self, rows: Rows) -> Option<Rows> {
        if self.open
            && let Some(Later::Rows(held)) = self.later.last_mut()
            && held.kind() == rows.kind()
        {
            self.later_bytes = self.later_bytes.saturating_add(rows.bytes());
            held.extend(&rows);
            if held.len() < GATHERED.get() {
                return None;
            }
            self.open = false;
            let Some(Later::Rows(rows)) = self.later.pop() else {
                return None;
            };
            self.later_bytes = self.later_bytes.saturating_sub(rows.bytes());
            return Some(rows);
        }
        let mut held = rows;
        held.reserve(GATHERED.get().saturating_add(SHORT.get()));
        self.keep(Later::Rows(held));
        self.open = true;
        None
    }

    /// [`GrowingColumn::append_later`] of rows that have their codes.
    pub fn append_coded_later(&mut self, rows: CodedColumn, run: Runner<'_>) -> Result<(), Error> {
        if self.later.is_empty() && !self.is_empty() {
            return self.append_with(run, |column| column.append_owned(rows))?;
        }
        if rows.is_empty() {
            return Ok(());
        }
        self.keep(Later::of_coded(&rows));
        Ok(())
    }

    /// [`GrowingColumn::append_later`] of rows given by their codes: 0 for a blank, else one more than the place of
    /// the number among `entries`, which are in the order the rows first have them, then any that no row has.
    pub fn append_indexed_later(
        &mut self,
        mut entries: Rows,
        codes: Vec<u32>,
        run: Runner<'_>,
    ) -> Result<(), Error> {
        entries.truncate_to_codes(&codes)?;
        if codes.is_empty() {
            return Ok(());
        }
        let rows = Later::of_indexed(entries, codes);
        if self.later.is_empty() && !self.is_empty() {
            return self.append_again(rows, run);
        }
        self.keep(rows);
        Ok(())
    }

    /// Appends rows that were kept for later.
    fn append_again(&mut self, rows: Later, run: Runner<'_>) -> Result<(), Error> {
        match rows.rows() {
            // (numbers far apart: every thread numbers them, where one would look each up)
            Ok(rows) if !matches!(rows, Rows::Texts(_)) => self.wait(rows, run),
            // (texts that nobody tells apart, however few of a file's are in one piece)
            Ok(rows) if matches!(&rows, Rows::Texts(t) if t.is_apart()) => self.wait(rows, run),
            Ok(rows) => self.append(rows, run),
            Err((values, codes)) => {
                let coded = CodedColumn::from_codes(values, codes)?;
                self.append_with(run, |column| column.append_owned(coded))?
            }
        }
    }

    fn keep(&mut self, rows: Later) {
        self.open = false;
        self.later_bytes = self.later_bytes.saturating_add(rows.bytes());
        self.later.push(rows);
    }

    /// Appends the rows kept for later.
    fn catch_up(&mut self, run: Runner<'_>) -> Result<(), Error> {
        let later = std::mem::take(&mut self.later);
        (self.later_bytes, self.open) = (0, false);
        let later = alike(&later, MANY.get().saturating_mul(4), run)?.unwrap_or(later);
        if self.column.is_empty()
            && self.waiting.is_empty()
            && let Some(column) = numbered(&later, self.loose, run)?
        {
            self.fresh = (column.distinct_len().saturating_sub(1), column.len());
            self.column = column;
            return Ok(());
        }
        let rows = later.iter().map(Later::len).fold(0, usize::saturating_add);
        let fresh = self.column.is_empty() && self.waiting.is_empty();
        let at_once = match self.loose && fresh && self.column.hold_loose(rows) {
            true => later.len(),
            false => AGAIN_AT_ONCE.get(),
        };
        let mut mapped: Vec<Mapped> = Vec::new();
        for rows in later {
            let known = self.column.distinct_len();
            // (past them, texts are compared where they are, not one after the other)
            let rows = match self.waiting.is_empty() && known <= MANY.get() {
                true => match Mapped::of(rows, &mut self.column)? {
                    Ok(rows) => {
                        mapped.push(rows);
                        if mapped.len() >= at_once {
                            self.add_mapped(&mut mapped, run)?;
                        }
                        continue;
                    }
                    Err(rows) => rows,
                },
                false => rows,
            };
            self.add_mapped(&mut mapped, run)?;
            self.append_again(rows, run)?;
        }
        self.add_mapped(&mut mapped, run)
    }

    /// Appends the rows of `mapped`, and empties it.
    fn add_mapped(&mut self, mapped: &mut Vec<Mapped>, run: Runner<'_>) -> Result<(), Error> {
        if mapped.is_empty() {
            return Ok(());
        }
        let codes = gather(mapped.len(), run, |i| {
            mapped.get(i).map_or_else(Vec::new, Mapped::codes)
        })?;
        mapped.clear();
        self.column.add_code_blocks(&codes, run)
    }

    /// Appends `rows`, which may wait.
    pub fn append(&mut self, rows: Rows, run: Runner<'_>) -> Result<(), Error> {
        if !self.later.is_empty() {
            self.catch_up(run)?;
        }
        self.settle_unlike(&rows, run)?;
        if self.waiting.is_empty() && !self.waits(&rows) {
            let (known, len) = (self.column.distinct_len(), self.column.len());
            rows.append_to(&mut self.column)?;
            self.fresh = (
                self.column.distinct_len().saturating_sub(known),
                self.column.len().saturating_sub(len),
            );
            return Ok(());
        }
        self.wait(rows, run)
    }

    /// Numbers the rows that wait when they are of another kind than `rows`.
    fn settle_unlike(&mut self, rows: &Rows, run: Runner<'_>) -> Result<(), Error> {
        let alike = |last: &Rows| std::mem::discriminant(last) == std::mem::discriminant(rows);
        match self.waiting.last().is_none_or(alike) {
            true => Ok(()),
            false => self.settle(run),
        }
    }

    /// Has `rows` wait.
    fn wait(&mut self, rows: Rows, run: Runner<'_>) -> Result<(), Error> {
        self.settle_unlike(&rows, run)?;
        if !rows.is_empty() {
            self.bytes = self.bytes.saturating_add(rows.bytes());
            self.waiting.push(rows);
        }
        Ok(())
    }

    /// Whether `rows` wait: the values are many, and those met last were new, half of them or more, or are
    /// texts, compared where they are, far apart. Numbers that grow or are near one another take no index to
    /// find.
    fn waits(&self, rows: &Rows) -> bool {
        let (new, met) = self.fresh;
        let quick = || bits_and_kind(&rows.cell(0)).is_some_and(|(kind, _)| self.column.is_rising(kind));
        let far = matches!(rows, Rows::Texts(_)) || (new >= met / 2 && !self.column.is_near());
        // (texts that the thread that read them found to be nearly all different are looked up in no index)
        let apart = matches!(rows, Rows::Texts(t) if t.is_apart() && t.kept() >= MANY_APART.get());
        apart || (self.column.distinct_len() > MANY.get() && far && !quick())
    }

    /// Appends rows of another form by `add`, given the column with no row waiting.
    pub fn append_with<R>(
        &mut self,
        run: Runner<'_>,
        add: impl FnOnce(&mut CodedColumn) -> R,
    ) -> Result<R, Error> {
        self.settle(run)?;
        Ok(add(&mut self.column))
    }

    /// The column, every row numbered.
    pub fn finish(mut self, run: Runner<'_>) -> Result<CodedColumn, Error> {
        self.settle_and(run, false)?;
        Ok(self.column)
    }

    /// The column when each chunk of its rows has its values told apart, and the column few of them: no row is written
    /// before its last place is known. `None`: its rows are of another form.
    pub fn by_chunks(&self, run: Runner<'_>) -> Result<Option<ByChunks<'_>>, Error> {
        if !self.column.is_empty() || !self.waiting.is_empty() || self.later.is_empty() {
            return Ok(None);
        }
        if !self.told_apart() {
            return Ok(None);
        }
        // (the hashes are made on every thread, then one looks them up in turn)
        if !run(self.later.len(), &|i| {
            if let Some(Later::Texts(t, _)) = self.later.get(i) {
                t.tags();
            }
        }) {
            return Err(unfinished());
        }
        // (each value of a chunk is looked up once: so many take less than telling the rows apart where they are)
        let own = self
            .later
            .iter()
            .map(Later::values)
            .fold(0, usize::saturating_add);
        let most = if own <= MANY.get().saturating_mul(4) {
            own
        } else {
            MANY.get()
        };
        let mut made = ByChunks {
            values: CodedColumn::default(),
            chunks: Vec::with_capacity(self.later.len()),
            rows: 0,
        };
        for rows in &self.later {
            // (past them, texts are compared where they are, not one after the other)
            if made.values.distinct_len() > most.max(MANY.get()) {
                return Ok(None);
            }
            let Some((codes, own)) = mapped(rows, &mut made.values)? else {
                return Ok(None);
            };
            made.chunks.push((made.rows, codes, own));
            made.rows = made.rows.saturating_add(rows.len());
        }
        Ok(Some(made))
    }

    /// What [`GrowingColumn::finish_loose`] gives, its rows staying as they are meanwhile for who reads them
    /// ([`GrowingColumn::as_read`]); `None`: they have to be given for it.
    pub fn numbered_apart(&self, run: Runner<'_>) -> Result<Option<CodedColumn>, Error> {
        match self.column.is_empty() && self.waiting.is_empty() {
            true => match alike(&self.later, MANY.get().saturating_mul(4), run)? {
                Some(later) => numbered(&later, true, run),
                None => numbered(&self.later, true, run),
            },
            false => Ok(None),
        }
    }

    /// [`GrowingColumn::finish`] for what packs the codes itself at once: they are not packed here first.
    pub fn finish_loose(mut self, run: Runner<'_>) -> Result<CodedColumn, Error> {
        self.loose = true;
        self.finish(run)
    }

    /// Numbers the rows that wait, on the threads of `run`.
    pub fn settle(&mut self, run: Runner<'_>) -> Result<(), Error> {
        self.settle_and(run, true)
    }

    /// [`GrowingColumn::settle`] of a column whose rows are all there.
    pub fn settle_all(&mut self, run: Runner<'_>) -> Result<(), Error> {
        self.settle_and(run, false)
    }

    /// [`GrowingColumn::settle`]; `more`: other rows may come.
    fn settle_and(&mut self, run: Runner<'_>, more: bool) -> Result<(), Error> {
        if !self.later.is_empty() {
            self.catch_up(run)?;
        }
        let waiting = std::mem::take(&mut self.waiting);
        self.bytes = 0;
        let Some(first) = waiting.first() else {
            return Ok(());
        };
        let mut starts = Vec::with_capacity(waiting.len());
        let mut values = 0usize;
        for rows in &waiting {
            starts.push(values);
            values = values.saturating_add(rows.values());
        }
        let known = self.column.distinct_len();
        // what does not fit the marks is appended in turn (no load holds so many rows)
        if known.saturating_add(values) >= AGAIN as usize {
            return waiting
                .iter()
                .try_for_each(|rows| rows.append_to(&mut self.column));
        }
        if matches!(first, Rows::Texts(_)) {
            return self.settle_texts(waiting, starts, values, more, run);
        }
        let kind = bits_and_kind(&first.cell(0)).map_or(0, |(kind, _)| kind);
        // whole numbers that turn out to be near one another, once all of them are there
        if let Some(ends) = ends_of(&waiting)
            && self.column.nears(kind, ends, values)
        {
            let from = self.column.distinct_len();
            waiting
                .iter()
                .try_for_each(|rows| rows.append_to(&mut self.column))?;
            self.fresh = (self.column.distinct_len().saturating_sub(from), values);
            return Ok(());
        }
        let work = Numbering {
            of: Known::Numbers(&self.column),
            waiting: &waiting,
            placed: Placed::of(starts, values),
            known,
            kind,
        };
        // (numbers are told apart by their bits, all of them in the key)
        let Some(numbered) = work.number(run)? else {
            return waiting
                .iter()
                .try_for_each(|rows| rows.append_to(&mut self.column));
        };
        self.fresh = (numbered.new, values);
        let placed = work.placed;
        if self.loose && !more && self.column.is_empty() {
            self.column.hold_loose(values);
        }
        if let Some(pool) = self.column.renumbered(kind, numbered.new)? {
            pool.extend_by_parts(&numbered.parts(), run, |b, out| {
                numbered.first_of(b, &placed, &waiting, out);
            })?;
            return self.column.add_code_blocks(&numbered.codes, run);
        }
        let mut from = 0usize;
        for rows in waiting {
            let coded = Coded {
                codes: &numbered.codes,
                from,
            };
            from = from.saturating_add(rows.values());
            match rows {
                Rows::Int(v, _) => self.numbers(&v, &coded, CellValue::Int),
                Rows::Decimal(v, _) => self.numbers(&v, &coded, CellValue::Decimal),
                Rows::Real(v, _) => self.numbers(&v, &coded, CellValue::Real),
                Rows::DateTime(v, _) => self.numbers(&v, &coded, CellValue::DateTime),
                // (rows that wait are all of one kind)
                Rows::Texts(_) => return Err(unfinished()),
            }
        }
        Ok(())
    }

    /// [`GrowingColumn::settle_and`] of texts, `values` of them that start in each of `waiting` at `starts`.
    fn settle_texts(
        &mut self,
        waiting: Vec<Rows>,
        starts: Vec<usize>,
        values: usize,
        more: bool,
        run: Runner<'_>,
    ) -> Result<(), Error> {
        // (a column that holds other values too is not made of texts)
        let Some((mut pool, tags)) = self.column.take_pool() else {
            return waiting
                .iter()
                .try_for_each(|rows| rows.append_to(&mut self.column));
        };
        if let Some(tags) = tags {
            self.tags = tags;
        } else if self.tags.iter().map(Vec::len).sum::<usize>() != pool.len() {
            self.tags = vec![pool.iter().map(|t| text_tag(t.as_bytes())).collect()];
        }
        let before = pool.len();
        // (those that nobody made while the rows were read)
        if !run(waiting.len(), &|i| {
            waiting.get(i).map(Rows::tags);
        }) {
            return Err(unfinished());
        }
        let lists = self.tags.iter().map(Vec::as_slice);
        let lists: Vec<&[u32]> = lists.chain(waiting.iter().filter_map(Rows::tags)).collect();
        let text = |place: usize| match place.checked_sub(before) {
            None => pool.get(place).map(str::as_bytes),
            Some(at) => {
                let rows = starts.partition_point(|start| *start <= at).checked_sub(1)?;
                let place = at.checked_sub(*starts.get(rows)?)?;
                match waiting.get(rows)? {
                    Rows::Texts(t) => t.text(place).map(str::as_bytes),
                    _ => None,
                }
            }
        };
        let mut apart = all_apart(&lists, text, run)?;
        drop(lists);
        if apart {
            self.fresh = (values, values);
            for rows in waiting {
                let Rows::Texts(rows) = rows else { continue };
                // every text it holds is new, and some row has it
                self.column.add_codes_from(rows.codes(), pool.len() as u32);
                let mut taken = Taken::all(rows);
                if more {
                    self.tags.push(std::mem::take(&mut taken.tags));
                }
                pool.push(taken);
            }
        } else {
            let work = Numbering {
                of: Known::Texts(&pool),
                waiting: &waiting,
                placed: Placed::of(starts, values),
                known: before.saturating_add(1),
                kind: 0,
            };
            let Some(numbered) = work.number(run)? else {
                // two texts of one hash: each is looked up by itself
                self.tags = Vec::new();
                self.column.set_pool(pool);
                return waiting
                    .iter()
                    .try_for_each(|rows| rows.append_to(&mut self.column));
            };
            self.fresh = (numbered.new, values);
            self.pick(waiting, &numbered.codes, &mut pool, run)?;
            if !more {
                let tags: Vec<&[u32]> = self.tags.iter().map(Vec::as_slice).collect();
                apart = all_apart(&tags, |place| pool.get(place).map(str::as_bytes), run)?;
            }
        }
        if !more {
            self.tags = Vec::new();
        }
        pool.set_apart(apart);
        self.column.set_pool(pool);
        Ok(())
    }

    /// Appends the rows of the texts `waiting`, the code of each known, and puts those new to the column in
    /// `pool`.
    fn pick(
        &mut self,
        waiting: Vec<Rows>,
        codes: &[Vec<u32>],
        pool: &mut TextPool,
        run: Runner<'_>,
    ) -> Result<(), Error> {
        let mut waiting = waiting.into_iter().peekable();
        let mut next = pool.len().saturating_add(1);
        let mut from = 0usize;
        while waiting.peek().is_some() {
            // enough texts for every thread, and no more: those before them are given back
            let mut some = Vec::new();
            let first = from;
            while from.saturating_sub(first) < MADE.get()
                && let Some(rows) = waiting.next()
            {
                let Rows::Texts(rows) = rows else { continue };
                let texts = rows.kept();
                let blocks = Coded { codes, from }.blocks(texts);
                from = from.saturating_add(texts);
                self.rows_of(&rows, &blocks);
                let start = next;
                for code in blocks.iter().copied().flatten() {
                    // (the first of a value is one more than the last given)
                    next += usize::from(*code as usize == next);
                }
                some.push((Mutex::new(Some(rows)), blocks, start));
            }
            let taken = gather(some.len(), run, |i| {
                let (rows, blocks, start) = some.get(i)?;
                let rows = rows.lock().unwrap_or_else(PoisonError::into_inner).take()?;
                Some(Taken::new(rows, blocks, *start))
            })?;
            for taken in taken {
                let mut taken = taken.ok_or_else(unfinished)?;
                self.tags.push(std::mem::take(&mut taken.tags));
                pool.push(taken);
            }
        }
        Ok(())
    }

    /// Appends the codes of `rows`, `blocks` having that of each of its texts.
    fn rows_of(&mut self, rows: &TextRows, blocks: &[&[u32]]) {
        // a blank's first
        let mut of: Vec<u32> = Vec::with_capacity(rows.kept().saturating_add(1));
        of.push(0);
        blocks.iter().for_each(|block| of.extend_from_slice(block));
        let mut room = [0u32; 256];
        for rows in rows.codes().chunks(room.len()) {
            let now = room.get_mut(..rows.len()).unwrap_or_default();
            for (slot, place) in now.iter_mut().zip(rows) {
                *slot = of.get(*place as usize).copied().unwrap_or(0);
            }
            self.column.add_codes(now);
        }
    }

    /// Appends the rows of `values`: codes are given in the order the values come, so the first of a value is
    /// one more than the last given.
    fn numbers<T: Copy>(&mut self, values: &[T], codes: &Coded<'_>, cell: impl Fn(T) -> CellValue) {
        let mut next = self.column.distinct_len();
        let mut at = 0usize;
        while let Some(block) = codes.block(at, values.len()) {
            let rows = values.get(at..).unwrap_or_default();
            for (code, v) in block.iter().zip(rows) {
                if *code as usize == next {
                    self.column.add_numbered(cell(*v));
                    next = next.saturating_add(1);
                }
            }
            self.column.add_codes(block);
            at = at.saturating_add(block.len());
        }
    }
}

/// Where the values that wait are among the rows that do.
struct Placed {
    /// The place of the first value of each of them.
    starts: Vec<usize>,
    /// Which of them each block starts in.
    rows_at: Vec<usize>,
    values: usize,
}

impl Placed {
    /// `values` values, those of each of the rows from its place among `starts` on.
    fn of(starts: Vec<usize>, values: usize) -> Placed {
        let at = |block: usize| block.saturating_mul(BLOCK.get());
        let rows_at = |b| starts.partition_point(|start| *start <= at(b)).saturating_sub(1);
        Placed {
            rows_at: (0..values.div_ceil(BLOCK.get())).map(rows_at).collect(),
            starts,
            values,
        }
    }

    /// The rows of `waiting` that block `b` is made of: which values of them, and the place in the block of the
    /// first of these.
    fn pieces<'r>(
        &self,
        b: usize,
        waiting: &'r [Rows],
    ) -> impl Iterator<Item = (&'r Rows, std::ops::Range<usize>, usize)> {
        let block = places(b, self.values);
        let first = self.rows_at.get(b).copied().unwrap_or(0);
        let rows = waiting.iter().zip(&self.starts).skip(first);
        let end = block.end;
        rows.take_while(move |(_, start)| **start < end)
            .map(move |(rows, start)| {
                let from = block.start.saturating_sub(*start);
                let range = from..block.end.saturating_sub(*start).min(rows.values());
                let at = start.saturating_add(range.start).saturating_sub(block.start);
                (rows, range, at)
            })
    }
}

/// The codes of the values that waited, from `from` on.
struct Coded<'c> {
    codes: &'c [Vec<u32>],
    from: usize,
}

impl<'c> Coded<'c> {
    /// The next codes from the one at `at`, of `n` in all; `None` after the last.
    fn block(&self, at: usize, n: usize) -> Option<&'c [u32]> {
        let from = self.from.saturating_add(at);
        let rest = self.codes.get(from / BLOCK.get())?.get(from % BLOCK.get()..)?;
        let block = rest.get(..n.saturating_sub(at)).unwrap_or(rest);
        (!block.is_empty()).then_some(block)
    }

    /// The next `n` codes.
    fn blocks(&self, n: usize) -> Vec<&'c [u32]> {
        let (mut blocks, mut at) = (Vec::new(), 0usize);
        while let Some(block) = self.block(at, n) {
            at = at.saturating_add(block.len());
            blocks.push(block);
        }
        blocks
    }
}

/// The places of block `b` of `values` values.
fn places(b: usize, values: usize) -> std::ops::Range<usize> {
    let from = b.saturating_mul(BLOCK.get());
    from..from.saturating_add(BLOCK.get()).min(values)
}

/// The hash a text is shared out by (of few bits in tests, where different texts then have the same).
fn key_of(text: &str) -> u64 {
    let hash = hash_text(text.as_bytes());
    if cfg!(test) { hash >> 44 } else { hash }
}

/// The least and the greatest of whole numbers; `None` of others, or when every row is a blank.
fn ends_of(waiting: &[Rows]) -> Option<(i64, i64)> {
    let mut ends = (i64::MAX, i64::MIN);
    for rows in waiting {
        let (Rows::Int(v, blank) | Rows::Decimal(v, blank)) = rows else {
            return None;
        };
        // (a blank row's number may be any)
        if !blank.is_empty() {
            return None;
        }
        ends = v
            .iter()
            .fold(ends, |(least, most), n| (least.min(*n), most.max(*n)));
    }
    (ends.0 <= ends.1).then_some(ends)
}

pub(crate) fn unfinished() -> Error {
    Error::LimitExceeded("the values of a column could not be numbered".into())
}

/// What `task` makes of every number below `n`, in order.
pub(crate) fn gather<T: Send>(
    n: usize,
    run: Runner<'_>,
    task: impl Fn(usize) -> T + Sync,
) -> Result<Vec<T>, Error> {
    let made: Vec<Mutex<Option<T>>> = (0..n).map(|_| Mutex::new(None)).collect();
    let done = run(n, &|i| {
        if let Some(slot) = made.get(i) {
            let one = task(i);
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(one);
        }
    });
    let made: Option<Vec<T>> = made
        .into_iter()
        .map(|slot| slot.into_inner().unwrap_or_else(PoisonError::into_inner))
        .collect();
    made.filter(|_| done).ok_or_else(unfinished)
}

/// The code of each value that waited, by [`BLOCK`], and how many are new to the column.
struct Numbered {
    codes: Vec<Vec<u32>>,
    /// The first code each block gives.
    firsts: Vec<u32>,
    known: usize,
    new: usize,
}

impl Numbered {
    /// How many of the new values are first in each block.
    fn parts(&self) -> Vec<usize> {
        let end = self.known.saturating_add(self.new) as u32;
        let ends = self.firsts.iter().skip(1).copied().chain([end]);
        let parts = self.firsts.iter().zip(ends);
        parts
            .map(|(from, to)| to.saturating_sub(*from) as usize)
            .collect()
    }

    /// Writes to `out` the bytes of the new numbers that block `b` has first, in order.
    fn first_of(&self, b: usize, placed: &Placed, waiting: &[Rows], out: &mut [[u8; 8]]) {
        /// Those among `values` whose codes, `codes`, follow one another from `next` on.
        fn firsts<T: Copy>(
            values: Option<&[T]>,
            codes: &[u32],
            next: &mut u32,
            out: &mut std::slice::IterMut<'_, [u8; 8]>,
            bytes: impl Fn(T) -> [u8; 8],
        ) {
            for (v, code) in values.unwrap_or_default().iter().zip(codes) {
                // (codes are given in the order the values come)
                if *code == *next
                    && let Some(slot) = out.next()
                {
                    *slot = bytes(*v);
                    *next = next.saturating_add(1);
                }
            }
        }
        let codes = self.codes.get(b).map_or(&[][..], Vec::as_slice);
        let mut next = self.firsts.get(b).copied().unwrap_or(0);
        let mut out = out.iter_mut();
        for (rows, range, at) in placed.pieces(b, waiting) {
            let codes = codes.get(at..).unwrap_or_default();
            match rows {
                Rows::Int(v, _) | Rows::Decimal(v, _) => {
                    firsts(v.get(range), codes, &mut next, &mut out, i64::to_le_bytes);
                }
                Rows::Real(v, _) | Rows::DateTime(v, _) => {
                    firsts(v.get(range), codes, &mut next, &mut out, f64::to_le_bytes);
                }
                _ => {}
            }
        }
    }
}

/// The values of a block by part: the key of each (a number's bits, a text's tag) and its place in the block.
#[derive(Default)]
struct Shared {
    keys: Vec<u64>,
    places: Vec<u16>,
    /// Where each part ends.
    ends: Vec<u32>,
}

impl Shared {
    /// The keys of `rows`, a power of two of `parts`.
    fn of(rows: &[(u16, u64)], parts: usize) -> Shared {
        let part = |key: u64| (mixed(key) >> 32) as usize & parts.saturating_sub(1);
        let mut ends = vec![0u32; parts];
        for (_, key) in rows {
            if let Some(n) = ends.get_mut(part(*key)) {
                *n += 1;
            }
        }
        let mut from = 0u32;
        let mut next: Vec<u32> = Vec::with_capacity(parts);
        for end in &mut ends {
            next.push(from);
            from += *end;
            *end = from;
        }
        let mut keys = vec![0u64; rows.len()];
        let mut places = vec![0u16; rows.len()];
        for (place, key) in rows {
            let Some(at) = next.get_mut(part(*key)) else {
                continue;
            };
            if let (Some(k), Some(p)) = (keys.get_mut(*at as usize), places.get_mut(*at as usize)) {
                (*k, *p) = (*key, *place);
            }
            *at += 1;
        }
        Shared { keys, places, ends }
    }

    /// Where the keys of `part` are.
    fn range(&self, part: usize) -> std::ops::Range<usize> {
        let end = |p: usize| self.ends.get(p).map_or(0, |e| *e as usize);
        part.checked_sub(1).map_or(0, end)..end(part)
    }

    fn part(&self, part: usize) -> impl Iterator<Item = (u64, u16)> + '_ {
        let range = self.range(part);
        let keys = self.keys.get(range.clone()).unwrap_or_default();
        let places = self.places.get(range).unwrap_or_default();
        keys.iter().copied().zip(places.iter().copied())
    }
}

/// The first place of each key of a part, in open addressing.
#[derive(Default)]
struct Firsts {
    slots: Vec<(u64, u32)>,
    held: usize,
}

const FREE: u32 = u32::MAX;

thread_local! {
    /// The slots a thread used last ([`Firsts::clear`]).
    static FIRSTS: std::cell::Cell<Firsts> = const { std::cell::Cell::new(Firsts { slots: Vec::new(), held: 0 }) };
}

impl Firsts {
    /// None yet, with room for `keys`: the slots of the part before are used again.
    fn clear(&mut self, keys: usize) {
        self.held = 0;
        self.slots.clear();
        self.slots
            .resize(keys.saturating_mul(2).next_power_of_two().max(4), (0, FREE));
    }

    /// The place held for `key`, or `None` once `place` is.
    fn first(&mut self, key: u64, place: u32) -> Option<u32> {
        if self.held >= self.slots.len() / 2 {
            let more = vec![(0, FREE); self.slots.len().saturating_mul(2)];
            let old = std::mem::replace(&mut self.slots, more);
            for slot in old.into_iter().filter(|(_, place)| *place != FREE) {
                self.put(slot);
            }
        }
        let found = self.put((key, place));
        self.held += usize::from(found.is_none());
        found
    }

    /// Puts `slot` in the first free one, unless one before it has its key.
    #[inline]
    fn put(&mut self, slot: (u64, u32)) -> Option<u32> {
        let last = self.slots.len().wrapping_sub(1);
        let mut at = mixed(slot.0) as usize & last;
        while let Some(held) = self.slots.get_mut(at) {
            if held.1 == FREE {
                *held = slot;
                return None;
            }
            if held.0 == slot.0 {
                return Some(held.1);
            }
            at = (at + 1) & last;
        }
        None
    }
}

/// What the values of a column are found in.
enum Known<'c> {
    Numbers(&'c CodedColumn),
    /// The text of code `c` at place `c - 1`.
    Texts(&'c TextPool),
}

impl Known<'_> {
    fn text(&self, code: usize) -> Option<&str> {
        match self {
            Known::Texts(pool) => pool.get(code.checked_sub(1)?),
            Known::Numbers(_) => None,
        }
    }
}

/// Rows that wait being numbered, after the `known` values of a column (the blank among them). A value is told
/// by its place: those of the column first, by their codes, then those that wait.
struct Numbering<'c> {
    of: Known<'c>,
    waiting: &'c [Rows],
    placed: Placed,
    known: usize,
    kind: u64,
}

impl Numbering<'_> {
    /// `None` when two texts have the same hash.
    fn number(&self, run: Runner<'_>) -> Result<Option<Numbered>, Error> {
        let values = self.placed.values;
        let blocks = values.div_ceil(BLOCK.get());
        let known_blocks = self.known.div_ceil(BLOCK.get());
        let parts = self.known.saturating_add(values) / PART.get();
        let parts = parts.next_power_of_two().clamp(1, MOST_PARTS);
        let known: Vec<Shared> = gather(known_blocks, run, |b| Shared::of(&self.known_keys(b), parts))?;
        let shared: Vec<(Shared, Vec<AtomicU32>)> = gather(blocks, run, |b| {
            let mut keys = Vec::with_capacity(BLOCK.get());
            let rows = self.block(b).len();
            self.each_key(b, |place, key| keys.push((place as u16, key)));
            let mut marks: Vec<AtomicU32> = Vec::with_capacity(rows);
            if keys.len() == rows {
                marks.extend((0..rows).map(|_| AtomicU32::new(FIRST)));
            } else {
                marks.extend((0..rows).map(|_| AtomicU32::new(0)));
                for (place, _) in &keys {
                    if let Some(mark) = marks.get_mut(*place as usize) {
                        *mark.get_mut() = FIRST;
                    }
                }
            }
            (Shared::of(&keys, parts), marks)
        })?;
        let done = run(parts, &|part| {
            // (the keys of the part, whose slots are never more than half full)
            let blocks = known.iter().chain(shared.iter().map(|(block, _)| block));
            let keys = blocks.map(|block| block.range(part).len()).sum();
            let mut firsts = FIRSTS.try_with(std::cell::Cell::take).unwrap_or_default();
            firsts.clear(keys);
            let place_of = |block: usize, place: u16| {
                block.saturating_mul(BLOCK.get()).saturating_add(place as usize) as u32
            };
            for (b, block) in known.iter().enumerate() {
                for (key, place) in block.part(part) {
                    firsts.first(key, place_of(b, place));
                }
            }
            for (b, (block, marks)) in shared.iter().enumerate() {
                for (key, at) in block.part(part) {
                    let place = place_of(b, at).saturating_add(self.known as u32);
                    let first = firsts.first(key, place);
                    if let (Some(first), Some(mark)) = (first, marks.get(at as usize)) {
                        mark.store(AGAIN | first, Relaxed);
                    }
                }
            }
            if firsts.slots.len() <= PART.get().saturating_mul(8) {
                let _ = FIRSTS.try_with(|kept| kept.set(firsts));
            }
        });
        if !done {
            return Err(unfinished());
        }
        drop(known);
        let marks: Vec<Vec<AtomicU32>> = shared.into_iter().map(|(_, marks)| marks).collect();
        let marks = &marks;
        if self.kind == 0 {
            let same = gather(blocks, run, |b| {
                self.are_same(b, marks.get(b).map_or(&[], Vec::as_slice))
            })?;
            if same.contains(&false) {
                return Ok(None);
            }
        }
        let counts: Vec<usize> = gather(blocks, run, |b| {
            let marks = marks.get(b).into_iter().flatten();
            marks.filter(|m| m.load(Relaxed) == FIRST).count()
        })?;
        let (firsts, new) = self.first_codes(&counts);
        let done = run(blocks, &|b| {
            let mut next = firsts.get(b).copied().unwrap_or(0);
            for mark in marks.get(b).into_iter().flatten() {
                if mark.load(Relaxed) == FIRST {
                    mark.store(next, Relaxed);
                    next = next.saturating_add(1);
                }
            }
        });
        if !done {
            return Err(unfinished());
        }
        // (the first row of a value has its code by now, and keeps it)
        let code = |mark: &AtomicU32| {
            let code = mark.load(Relaxed);
            if code & AGAIN == 0 {
                return code;
            }
            let place = code & !AGAIN;
            let Some(at) = (place as usize).checked_sub(self.known) else {
                return place;
            };
            let block = marks.get(at / BLOCK.get());
            block
                .and_then(|b| b.get(at % BLOCK.get()))
                .map_or(0, |mark| mark.load(Relaxed))
        };
        let codes = gather(blocks, run, |b| {
            let marks = marks.get(b).map_or(&[][..], Vec::as_slice);
            marks.iter().map(code).collect()
        })?;
        Ok(Some(Numbered {
            codes,
            firsts,
            known: self.known,
            new,
        }))
    }

    /// The first code each block gives, and how many all of them do.
    fn first_codes(&self, counts: &[usize]) -> (Vec<u32>, usize) {
        let mut new = 0usize;
        let firsts = counts.iter().map(|n| {
            let first = self.known.saturating_add(new) as u32;
            new = new.saturating_add(*n);
            first
        });
        (firsts.collect(), new)
    }

    /// The places of the values of block `b`, of those that wait.
    fn block(&self, b: usize) -> std::ops::Range<usize> {
        places(b, self.placed.values)
    }

    /// Gives `take` the place in the block and the key of each value of block `b` that is no blank.
    fn each_key(&self, b: usize, mut take: impl FnMut(usize, u64)) {
        for (rows, range, at) in self.placed.pieces(b, self.waiting) {
            match rows {
                Rows::Int(v, blank) | Rows::Decimal(v, blank) => {
                    keys_of(v, blank, range, at, |n| n as u64, &mut take);
                }
                Rows::Real(v, blank) | Rows::DateTime(v, blank) => {
                    keys_of(v, blank, range, at, f64::to_bits, &mut take);
                }
                Rows::Texts(t) => {
                    for (at, place) in (at..).zip(range) {
                        take(at, key_of(t.text(place).unwrap_or_default()));
                    }
                }
            }
        }
    }

    /// The keys of block `b` of the column's own values, those of another kind left out.
    fn known_keys(&self, b: usize) -> Vec<(u16, u64)> {
        let places = places(b, self.known);
        let mut keys = Vec::with_capacity(places.len());
        let Known::Numbers(column) = self.of else {
            let texts = places.enumerate().filter_map(|(at, code)| {
                let text = self.of.text(code)?;
                Some((at as u16, key_of(text)))
            });
            keys.extend(texts);
            return keys;
        };
        keys.extend(places.enumerate().filter_map(|(at, code)| {
            let v = column.value(u32::try_from(code).ok()?)?;
            let (_, bits) = number_of(v).filter(|(kind, _)| *kind == self.kind)?;
            Some((at as u16, bits))
        }));
        keys
    }

    /// The bytes of the text at `place`.
    #[inline]
    fn text(&self, place: u32) -> Option<&[u8]> {
        let Some(at) = (place as usize).checked_sub(self.known) else {
            return self.of.text(place as usize).map(str::as_bytes);
        };
        // the rows its block starts in, or those soon after them: a search would guess wrong at every step
        let starts = &self.placed.starts;
        let mut rows = *self.placed.rows_at.get(at / BLOCK.get())?;
        while starts.get(rows.saturating_add(1)).is_some_and(|next| *next <= at) {
            rows = rows.saturating_add(1);
        }
        match self.waiting.get(rows)? {
            Rows::Texts(t) => t.text_bytes_at(at.checked_sub(*starts.get(rows)?)?),
            _ => None,
        }
    }

    /// Whether each text of block `b` is the one its mark says has its hash. They are read a few at a time, first
    /// where they are, then what they are: reads that do not wait for one another.
    fn are_same(&self, b: usize, marks: &[AtomicU32]) -> bool {
        let first = self.known.saturating_add(self.block(b).start);
        let mut pairs: Vec<(&[u8], &[u8])> = Vec::with_capacity(TOGETHER);
        for (n, some) in marks.chunks(TOGETHER).enumerate() {
            let from = first.saturating_add(n.saturating_mul(TOGETHER));
            pairs.clear();
            for (place, mark) in (from..).zip(some) {
                let mark = mark.load(Relaxed);
                if mark & AGAIN != 0 {
                    let (Some(held), Some(text)) = (self.text(mark & !AGAIN), self.text(place as u32)) else {
                        return false;
                    };
                    pairs.push((held, text));
                }
            }
            if !pairs.iter().fold(true, |same, (a, b)| {
                same & (a.len() == b.len() && (a.is_empty() || a == b))
            }) {
                return false;
            }
        }
        true
    }
}

/// The keys of the values of `range`, the first of them at `at`, those that `blank` flags left out.
#[inline]
fn keys_of<T: Copy>(
    values: &[T],
    blank: &[bool],
    range: std::ops::Range<usize>,
    at: usize,
    key: impl Fn(T) -> u64,
    take: &mut impl FnMut(usize, u64),
) {
    let values = values.get(range.clone()).unwrap_or_default().iter().enumerate();
    if blank.is_empty() {
        values.for_each(|(i, v)| take(at + i, key(*v)));
        return;
    }
    let blank = blank.get(range).unwrap_or_default();
    for ((i, v), blank) in values.zip(blank) {
        if !blank {
            take(at + i, key(*v));
        }
    }
}

#[cfg(test)]
#[path = "growing_tests.rs"]
mod tests;
