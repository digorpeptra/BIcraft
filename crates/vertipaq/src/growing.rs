//! A column while its rows are read, chunk by chunk. A column of few distinct values is coded as they come
//! ([`CodedColumn`]); once they are many, looking each row up in an index larger than the processor's caches
//! costs more than reading the rows did, and one thread does it. The rows then wait as they came, and
//! [`GrowingColumn::settle`] numbers them together, on every thread: the numbers (or the hashes of the texts)
//! are shared out by hash into parts whose index fits a cache, each part finds the first row of each of its
//! values, and the codes follow from the order of those first rows. The column is the one pushing each row
//! makes, to the code.
//!
//! Role: store column

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError};

use crate::coded::{bits_and_kind, hash_text, mixed};
use crate::encode::Runner;
use crate::{CellValue, CodedColumn, Error, Numbers, TextRows};

/// The distinct values from which the rows that follow wait (few in tests).
const MANY: usize = if cfg!(test) { 24 } else { 1 << 17 };
/// The rows a thread takes at once; each is told by 16 bits.
const BLOCK: usize = if cfg!(test) { 32 } else { 1 << 16 };
/// The values of a part, about: an index of twice as many slots stays in a core's own cache.
const PART: usize = if cfg!(test) { 16 } else { 1 << 14 };
/// Parts at most: a block's rows are written to as many places at once.
const MOST_PARTS: usize = 1 << 10;
/// The texts made before they are put in the column.
const MADE: usize = if cfg!(test) { 100 } else { 1 << 20 };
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
            Rows::Texts(t) => t.tags().len(),
            _ => self.len(),
        }
    }

    /// The bytes they take once numbered, about, most of their values being new: more than they do now.
    fn bytes(&self) -> usize {
        let each = size_of::<CellValue>().saturating_add(4);
        let values = self.values().saturating_mul(each);
        match self {
            Rows::Texts(t) => t.heap_bytes().saturating_add(values),
            _ => values,
        }
    }

    fn append_to(&self, column: &mut CodedColumn) -> Result<(), Error> {
        match self {
            Rows::Int(v, blank) => column.extend_numbers(Numbers::Int(v), blank),
            Rows::Decimal(v, blank) => column.extend_numbers(Numbers::Decimal(v), blank),
            Rows::Real(v, blank) => column.extend_numbers(Numbers::Real(v), blank),
            Rows::DateTime(v, blank) => column.extend_numbers(Numbers::DateTime(v), blank),
            Rows::Texts(t) => column.append_texts(t),
        }
    }

    /// The value at `at`, of numbers.
    fn cell(&self, at: usize) -> CellValue {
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

/// A column being read. [`GrowingColumn::finish`] gives it whole.
#[derive(Debug, Clone, Default)]
pub struct GrowingColumn {
    /// The rows numbered so far.
    column: CodedColumn,
    /// Those after them, all numbers of one kind or all texts.
    waiting: Vec<Rows>,
    bytes: usize,
    /// The hash of each of the first values of `column`, texts numbered here: of all of them, or not used.
    hashes: Vec<u64>,
    /// The values the last rows numbered gave the column, and how many rows they were.
    fresh: (usize, usize),
}

impl GrowingColumn {
    /// The rows numbered so far: those of [`GrowingColumn::waiting_bytes`] come after them.
    pub fn numbered(&self) -> &CodedColumn {
        &self.column
    }

    /// Rows, those that wait among them.
    pub fn len(&self) -> usize {
        let waiting = self.waiting.iter().map(Rows::len);
        self.column.len().saturating_add(waiting.sum())
    }

    pub fn is_empty(&self) -> bool {
        self.column.is_empty() && self.waiting.is_empty()
    }

    /// The bytes the rows that wait take once numbered, about.
    pub fn waiting_bytes(&self) -> usize {
        self.bytes
    }

    /// Bytes held, about.
    pub fn heap_bytes(&self) -> usize {
        self.column
            .heap_bytes()
            .saturating_add(self.bytes)
            .saturating_add(self.hashes.capacity().saturating_mul(8))
    }

    /// Appends `rows`, which may wait.
    pub fn append(&mut self, rows: Rows, run: Runner<'_>) -> Result<(), Error> {
        let alike = self
            .waiting
            .last()
            .is_none_or(|last| std::mem::discriminant(last) == std::mem::discriminant(&rows));
        if !alike {
            self.settle(run)?;
        }
        if self.waiting.is_empty() && !self.waits(&rows) {
            let (known, len) = (self.column.distinct().len(), self.column.len());
            rows.append_to(&mut self.column)?;
            self.fresh = (
                self.column.distinct().len().saturating_sub(known),
                self.column.len().saturating_sub(len),
            );
            return Ok(());
        }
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
        self.column.distinct().len() > MANY && far && !quick()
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

    /// Numbers the rows that wait, on the threads of `run`.
    pub fn settle(&mut self, run: Runner<'_>) -> Result<(), Error> {
        self.settle_and(run, true)
    }

    /// [`GrowingColumn::settle`]; `more`: other rows may come.
    fn settle_and(&mut self, run: Runner<'_>, more: bool) -> Result<(), Error> {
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
        let known = self.column.distinct().len();
        // what does not fit the marks is appended in turn (no load holds so many rows)
        if known.saturating_add(values) >= AGAIN as usize {
            self.hashes = Vec::new();
            return waiting
                .iter()
                .try_for_each(|rows| rows.append_to(&mut self.column));
        }
        let texts = matches!(first, Rows::Texts(_));
        if !texts || self.hashes.len() != known {
            self.hashes = Vec::new();
        }
        if texts && more && self.hashes.is_empty() {
            let of = |v: &CellValue| match v {
                CellValue::Text(t) => key_of(t),
                _ => 0,
            };
            self.hashes = self.column.distinct().iter().map(of).collect();
        }
        let kind = bits_and_kind(&first.cell(0)).map_or(0, |(kind, _)| kind);
        // whole numbers that turn out to be near one another, once all of them are there
        if let Some(ends) = ends_of(&waiting)
            && self.column.nears(kind, ends, values)
        {
            let from = self.column.distinct().len();
            waiting
                .iter()
                .try_for_each(|rows| rows.append_to(&mut self.column))?;
            self.fresh = (self.column.distinct().len().saturating_sub(from), values);
            return Ok(());
        }
        let at = |block: usize| block.saturating_mul(BLOCK);
        let rows_at = |b| starts.partition_point(|start| *start <= at(b)).saturating_sub(1);
        let rows_at = (0..values.div_ceil(BLOCK)).map(rows_at).collect();
        let work = Numbering {
            column: &self.column,
            hashes: &self.hashes,
            waiting: &waiting,
            starts,
            rows_at,
            values,
            known,
            kind,
        };
        let Some(numbered) = work.number(run)? else {
            // two texts of one hash: each is looked up by itself
            self.hashes = Vec::new();
            return waiting
                .iter()
                .try_for_each(|rows| rows.append_to(&mut self.column));
        };
        self.fresh = (numbered.new, values);
        self.keep(waiting, numbered, more, run)
    }

    /// Puts the waiting rows in the column, the code of each of their values known.
    fn keep(
        &mut self,
        waiting: Vec<Rows>,
        numbered: Numbered,
        more: bool,
        run: Runner<'_>,
    ) -> Result<(), Error> {
        let Numbered { codes, new } = numbered;
        self.column.renumbered(new)?;
        let mut from = 0usize;
        let mut waiting = waiting.into_iter().peekable();
        while let Some(rows) = waiting.next() {
            let coded = Coded { codes: &codes, from };
            from = from.saturating_add(rows.values());
            let first = match rows {
                Rows::Int(v, _) => {
                    self.numbers(&v, &coded, CellValue::Int);
                    continue;
                }
                Rows::Decimal(v, _) => {
                    self.numbers(&v, &coded, CellValue::Decimal);
                    continue;
                }
                Rows::Real(v, _) => {
                    self.numbers(&v, &coded, CellValue::Real);
                    continue;
                }
                Rows::DateTime(v, _) => {
                    self.numbers(&v, &coded, CellValue::DateTime);
                    continue;
                }
                Rows::Texts(texts) => texts,
            };
            // enough texts for every thread, and no more: those before them are given back
            let mut texts = vec![(first, coded)];
            let from_here = from;
            while from.saturating_sub(from_here) < MADE
                && let Some(Rows::Texts(t)) = waiting.next_if(|rows| matches!(rows, Rows::Texts(_)))
            {
                let coded = Coded { codes: &codes, from };
                from = from.saturating_add(t.tags().len());
                texts.push((t, coded));
            }
            self.texts(&texts, more, run)?;
        }
        Ok(())
    }

    /// Appends the rows of `values`: codes are given in the order the values come, so the first of a value is
    /// one more than the last given.
    fn numbers<T: Copy>(&mut self, values: &[T], codes: &Coded<'_>, cell: impl Fn(T) -> CellValue) {
        let mut next = self.column.distinct().len();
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

    /// Appends the rows of `texts`, those new to the column made by the threads of `run`.
    fn texts(&mut self, texts: &[(TextRows, Coded<'_>)], more: bool, run: Runner<'_>) -> Result<(), Error> {
        // the codes of the texts, a block after the other, with the first each block may give
        let mut blocks: Vec<(&TextRows, usize, &[u32], usize)> = Vec::new();
        let mut next = self.column.distinct().len();
        for (rows, codes) in texts {
            let mut at = 0usize;
            while let Some(block) = codes.block(at, rows.tags().len()) {
                blocks.push((rows, at, block, next));
                next = next.saturating_add(block.iter().fold(0, |new, code| {
                    // (the first of a value is one more than the last given)
                    new + usize::from(*code as usize == next + new)
                }));
                at = at.saturating_add(block.len());
            }
        }
        let made = gather(blocks.len(), run, |i| {
            let Some(&(rows, at, block, mut next)) = blocks.get(i) else {
                return (Vec::new(), Vec::new());
            };
            let mut new = Vec::with_capacity(block.len());
            let mut hashes = Vec::with_capacity(if more { block.len() } else { 0 });
            for (i, code) in block.iter().enumerate() {
                if *code as usize == next {
                    let text = rows.text(at.saturating_add(i)).unwrap_or_default();
                    if more {
                        hashes.push(key_of(text));
                    }
                    new.push(CellValue::Text(text.to_string()));
                    next = next.saturating_add(1);
                }
            }
            (new, hashes)
        })?;
        for (new, hashes) in made {
            self.hashes.extend(hashes);
            new.into_iter().for_each(|v| self.column.add_numbered(v));
        }
        for (rows, codes) in texts {
            // the code of each of its texts, a blank's first
            let mut of: Vec<u32> = Vec::with_capacity(rows.tags().len().saturating_add(1));
            of.push(0);
            while let Some(block) = codes.block(of.len().saturating_sub(1), rows.tags().len()) {
                of.extend_from_slice(block);
            }
            let mut room = [0u32; 256];
            for rows in rows.codes().chunks(room.len()) {
                let now = room.get_mut(..rows.len()).unwrap_or_default();
                for (slot, place) in now.iter_mut().zip(rows) {
                    *slot = of.get(*place as usize).copied().unwrap_or(0);
                }
                self.column.add_codes(now);
            }
        }
        Ok(())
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
        let rest = self.codes.get(from / BLOCK)?.get(from % BLOCK..)?;
        let block = rest.get(..n.saturating_sub(at)).unwrap_or(rest);
        (!block.is_empty()).then_some(block)
    }
}

/// The places of block `b` of `values` values.
fn places(b: usize, values: usize) -> std::ops::Range<usize> {
    let from = b.saturating_mul(BLOCK);
    from..from.saturating_add(BLOCK).min(values)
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

fn unfinished() -> Error {
    Error::LimitExceeded("the values of a column could not be numbered".into())
}

/// What `task` makes of every number below `n`, in order.
fn gather<T: Send>(n: usize, run: Runner<'_>, task: impl Fn(usize) -> T + Sync) -> Result<Vec<T>, Error> {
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
    new: usize,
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

    fn part(&self, part: usize) -> impl Iterator<Item = (u64, u16)> + '_ {
        let end = |p: usize| self.ends.get(p).map_or(0, |e| *e as usize);
        let range = part.checked_sub(1).map_or(0, end)..end(part);
        let keys = self.keys.get(range.clone()).unwrap_or_default();
        let places = self.places.get(range).unwrap_or_default();
        keys.iter().copied().zip(places.iter().copied())
    }
}

/// The first place of each key of a part, in open addressing.
struct Firsts {
    slots: Vec<(u64, u32)>,
    held: usize,
}

const FREE: u32 = u32::MAX;

impl Firsts {
    fn new() -> Firsts {
        Firsts {
            slots: vec![(0, FREE); PART.saturating_mul(4)],
            held: 0,
        }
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

/// Rows that wait being numbered, after the `known` values of a column (the blank among them). A value is told
/// by its place: those of the column first, by their codes, then those that wait.
struct Numbering<'c> {
    column: &'c CodedColumn,
    /// The hash of each text of the column, when they are known.
    hashes: &'c [u64],
    waiting: &'c [Rows],
    /// The place of the first value of each of `waiting` among them.
    starts: Vec<usize>,
    /// Which of `waiting` each block starts in.
    rows_at: Vec<usize>,
    values: usize,
    known: usize,
    kind: u64,
}

impl Numbering<'_> {
    /// `None` when two texts have the same hash.
    fn number(&self, run: Runner<'_>) -> Result<Option<Numbered>, Error> {
        let blocks = self.values.div_ceil(BLOCK);
        let known_blocks = self.known.div_ceil(BLOCK);
        let parts = self.known.saturating_add(self.values) / PART;
        let parts = parts.next_power_of_two().clamp(1, MOST_PARTS);
        let known: Vec<Shared> = gather(known_blocks, run, |b| Shared::of(&self.known_keys(b), parts))?;
        let shared: Vec<(Shared, Vec<AtomicU32>)> = gather(blocks, run, |b| {
            let mut keys = Vec::with_capacity(BLOCK);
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
            let mut firsts = Firsts::new();
            let place_of =
                |block: usize, place: u16| block.saturating_mul(BLOCK).saturating_add(place as usize) as u32;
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
            let block = marks.get(at / BLOCK);
            block
                .and_then(|b| b.get(at % BLOCK))
                .map_or(0, |mark| mark.load(Relaxed))
        };
        let codes = gather(blocks, run, |b| {
            marks.get(b).into_iter().flatten().map(code).collect()
        })?;
        Ok(Some(Numbered { codes, new }))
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
        places(b, self.values)
    }

    /// Gives `take` the place in the block and the key of each value of block `b` that is no blank.
    fn each_key(&self, b: usize, mut take: impl FnMut(usize, u64)) {
        let block = self.block(b);
        let first = self.rows_at.get(b).copied().unwrap_or(0);
        for (rows, &start) in self.waiting.iter().zip(&self.starts).skip(first) {
            if start >= block.end {
                return;
            }
            let from = block.start.saturating_sub(start);
            let range = from..block.end.saturating_sub(start).min(rows.values());
            let at = start.saturating_add(range.start).saturating_sub(block.start);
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
        if self.kind == 0 {
            let hashes = self.hashes.get(places.clone()).unwrap_or_default();
            let values = self.column.distinct().get(places).unwrap_or_default();
            keys.extend(values.iter().enumerate().filter_map(|(at, v)| {
                let CellValue::Text(t) = v else { return None };
                let hash = hashes.get(at).copied();
                Some((at as u16, hash.unwrap_or_else(|| key_of(t))))
            }));
            return keys;
        }
        let values = self.column.distinct().get(places).unwrap_or_default();
        keys.extend(values.iter().enumerate().filter_map(|(at, v)| {
            let (_, bits) = bits_and_kind(v).filter(|(kind, _)| *kind == self.kind)?;
            Some((at as u16, bits))
        }));
        keys
    }

    /// The bytes of the text at `place`.
    #[inline]
    fn text(&self, place: u32) -> Option<&[u8]> {
        let Some(at) = (place as usize).checked_sub(self.known) else {
            return match self.column.distinct().get(place as usize) {
                Some(CellValue::Text(t)) => Some(t.as_bytes()),
                _ => None,
            };
        };
        // the rows its block starts in, or those soon after them: a search would guess wrong at every step
        let mut rows = *self.rows_at.get(at / BLOCK)?;
        while self
            .starts
            .get(rows.saturating_add(1))
            .is_some_and(|next| *next <= at)
        {
            rows = rows.saturating_add(1);
        }
        match self.waiting.get(rows)? {
            Rows::Texts(t) => t.text_bytes_at(at.checked_sub(*self.starts.get(rows)?)?),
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
