//! What is known of a column until its data change (`docs/dev/kept-results.md`, "Facts of a column", G952): what it
//! adds up to over every row, its average, its median, how many values and blanks it has. Imported data change
//! only when they are refreshed, so a question over the whole column is answered once.
//!
//! - **Held with the data they are of** ([`Facts`], in what is derived of a [`ColData`]): new data are another
//!   `ColData`, without a fact. `dax.clear_cache` leaves them, as it leaves the dictionary.
//! - **Exact, or not held**: a fact is the very answer that the evaluator gave over every row, noted once the
//!   evaluation ended well ([`State::note_facts`]), or the same computed by the same functions behind
//!   ([`super::general::facts_of_counts`]). An error is no fact.
//! - **Of the data alone**: nothing is noted nor given under a role, for a DirectQuery table, nor where a filter
//!   reaches the table (`preview_eval_facts.rs`).
//! - **Kept between sessions** ([`Earlier`]) beside the aggregations, in one small file for the identity of the data and
//!   the structure of the model, read as hostile input. Only the columns of the stored data are in it.
//!
//! Role: cache column value (import-mode)

use std::collections::HashMap;
use std::io::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use bicraft_scan::pool::{self, Once as _};

use super::crc_file::{In, Out};
use super::general::storage::aggs::{self, disk::Place};
use super::general::{V, facts_of_counts};
use super::store::{ColData, LiteralTable};
use super::{Agg, Nth, State};
use crate::kept_here::{owner_only, private, used};
use crate::{Session, Source};

/// The file's first bytes.
const MAGIC: &[u8; 8] = b"BCFACTS\x01";
/// Answers held for a column at most: the percentiles a report asks for are few.
const MOST: usize = 24;
/// Bytes of a file at most.
const MOST_BYTES: u64 = 4 << 20;
/// Longest name read back, or path of the files the data came from.
const LONGEST: usize = aggs::disk::MAX_FROM;
/// Values of a column whose facts are made behind, at most: each takes 24 bytes meanwhile.
const MOST_VALUES: usize = 1 << 20;
/// How long the work behind waits before it looks again whether the session is idle.
const PAUSE: std::time::Duration = std::time::Duration::from_millis(5);

/// Whether facts are kept and used: `BICRAFT_FACTS=0` has every question read its column.
pub(super) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    #[cfg(test)]
    if let Some(on) = TEST_ON.with(std::cell::Cell::get) {
        return on;
    }
    *ON.once(|| !bicraft_env::var("BICRAFT_FACTS").is_ok_and(|v| matches!(v.trim(), "0" | "off")))
}

#[cfg(test)]
thread_local! {
    /// Tests: whether this thread's sessions keep facts, whatever the process' environment says.
    pub(crate) static TEST_ON: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    /// Tests: the answers facts gave on this thread.
    pub(crate) static GIVEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Tests: the groupings on this thread whose columns one of them told.
    pub(crate) static TOLD: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Tests: until it is dropped, this thread's sessions read their columns whatever is known of them.
#[cfg(test)]
pub(crate) struct Unused;

#[cfg(test)]
impl Unused {
    pub(crate) fn new() -> Unused {
        TEST_ON.with(|t| t.set(Some(false)));
        Unused
    }
}

#[cfg(test)]
impl Drop for Unused {
    fn drop(&mut self) {
        TEST_ON.with(|t| t.set(None));
    }
}

/// The facts of one column.
#[derive(Debug, Default)]
pub(crate) struct Facts {
    known: Mutex<Vec<(Agg, V)>>,
    /// Those made behind are, or cannot be.
    filled: AtomicBool,
    /// Whether a row has the blank code, once it was seen that rows have all the others.
    pub(crate) listed: std::sync::OnceLock<bool>,
}

impl Facts {
    fn lock(&self) -> MutexGuard<'_, Vec<(Agg, V)>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn get(&self, agg: Agg) -> Option<V> {
        let known = self.lock();
        known.iter().find(|(a, _)| *a == agg).map(|(_, v)| v.clone())
    }

    /// Holds `v`, unless there is something for `agg` or too much; whether it does now.
    fn hold(&self, agg: Agg, v: V) -> bool {
        let mut known = self.lock();
        let new = known.len() < MOST && !known.iter().any(|(a, _)| *a == agg) && is_fact(&v);
        if new {
            // (they are few, and memory limits count them)
            known.reserve_exact(1);
            known.push((agg, v));
        }
        new
    }

    /// The bytes they take.
    pub(super) fn bytes(&self) -> usize {
        self.lock().capacity().saturating_mul(size_of::<(Agg, V)>())
    }
}

/// The columns that one tells, or not: every row with one of its values has the same value of the other. What it
/// tells is by its codes: the other's code.
#[derive(Debug, Default)]
pub(crate) struct Tells(Mutex<Vec<(Weak<ColData>, Told)>>);

/// See [`Tells`].
type Told = Option<Arc<Vec<u32>>>;

/// The columns whose link with one is held at most.
const MOST_TOLD: usize = 8;

impl Tells {
    fn lock(&self) -> MutexGuard<'_, Vec<(Weak<ColData>, Told)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What is known of `other`.
    pub(super) fn get(&self, other: &Arc<ColData>) -> Option<Told> {
        let held = self.lock();
        let of = |(d, _): &&(Weak<ColData>, Told)| std::ptr::eq(d.as_ptr(), Arc::as_ptr(other));
        held.iter().find(of).map(|(_, told)| told.clone())
    }

    pub(super) fn hold(&self, other: &Arc<ColData>, told: Told) {
        let mut held = self.lock();
        // (a column that is gone tells nothing any more)
        held.retain(|(d, _)| d.strong_count() > 0 && !std::ptr::eq(d.as_ptr(), Arc::as_ptr(other)));
        if held.len() >= MOST_TOLD {
            held.remove(0);
        }
        held.push((Arc::downgrade(other), told));
    }

    pub(super) fn bytes(&self) -> usize {
        let held = self.lock();
        let codes = held.iter().filter_map(|(_, t)| Some(t.as_ref()?.len()));
        codes.fold(0, |n, len| n.saturating_add(len.saturating_mul(4)))
    }
}

/// Whether `v` is kept: a text is found in the dictionary as fast, and its order is the language's.
pub(super) fn is_fact(v: &V) -> bool {
    !matches!(v, V::Text(_))
}

/// A fact found by an evaluation that has not ended: the column's, what it answers, the answer.
pub(super) type Due = (Arc<Facts>, Agg, V);

/// A column of the stored data, by its lower-cased (table, column).
type Key = (String, String);

/// The rows of a column's table, and its facts.
type Known = (u64, Vec<(Agg, V)>);

type Columns = HashMap<Key, Known>;

/// The facts an earlier session kept of the stored data.
#[derive(Debug)]
pub(super) struct Earlier {
    /// The rows of the column's table, and its facts.
    columns: Columns,
    /// The file they are kept in.
    file: Place,
}

impl Earlier {
    /// What is known of `agg` for a column of `rows` rows.
    pub(super) fn get(&self, key: &Key, rows: usize, agg: Agg) -> Option<V> {
        let (n, known) = self.columns.get(key)?;
        let known = known.iter().filter(|_| *n == rows as u64);
        known.into_iter().find(|(a, _)| *a == agg).map(|(_, v)| v.clone())
    }

    pub(super) fn has(&self, key: &Key) -> bool {
        self.columns.contains_key(key)
    }

    fn bytes(&self) -> usize {
        let of = |((t, c), (_, known)): (&Key, &Known)| {
            known
                .capacity()
                .saturating_mul(size_of::<(Agg, V)>())
                .saturating_add(t.len().saturating_add(c.len()))
                .saturating_add(size_of::<(Key, Known)>())
        };
        self.columns.iter().map(of).fold(0, usize::saturating_add)
    }
}

/// [`Earlier`] as a state holds it: the revision and the generation of the data it was looked for at.
pub(super) type Looked = Option<((u64, u64), Option<Arc<Earlier>>)>;

/// The facts of the columns read of the stored data, at a generation of them.
pub(super) type Outlasting = (u64, HashMap<Key, Arc<Facts>>);

impl State {
    /// The facts an earlier session kept of the stored data, when these have an identity and nothing of them is
    /// changed, loaded or given rows in this session.
    pub(super) fn earlier_facts(&mut self, s: &Session) -> Option<Arc<Earlier>> {
        if !on() || self.security.is_some() || self.dq_model.is_some() {
            return None;
        }
        // (rows given or loaded since it was looked for)
        if !self.literal.is_empty() || !self.provided_rows.is_empty() || !self.late.is_empty() {
            return None;
        }
        let at = (s.revision, self.generation);
        if let Some((of, earlier)) = &self.earlier
            && *of == at
        {
            return earlier.clone();
        }
        let earlier = self.facts_file(s).map(|file| {
            Arc::new(Earlier {
                columns: load(&file.path).unwrap_or_default(),
                file,
            })
        });
        self.earlier = Some((at, earlier.clone()));
        earlier
    }

    /// The file that keeps the facts of the stored data; `None`: they are not kept.
    fn facts_file(&mut self, s: &Session) -> Option<Place> {
        let dir = aggs::disk::dir(s)?;
        let model = s.model.as_ref()?;
        // (the identity of a part held in memory is a CRC-32 of all of it: not taken for this)
        let costs = match &s.source {
            Some(Source::Package { package, .. }) => package
                .get(bicraft_pbix::DATA_MODEL)
                .is_none_or(|part| part.deferred.is_none() && part.data.len() > (1 << 24)),
            _ => false,
        };
        if costs && self.identity.is_none() {
            return None;
        }
        let data = super::data_identity(s, self)?;
        let shape = aggs::structure_hash(model);
        Some(Place::of_facts(s, &dir, data, shape))
    }

    /// Bytes of the facts held beside the columns.
    pub(super) fn facts_bytes(&self) -> usize {
        let earlier = self.earlier.as_ref().and_then(|(_, e)| e.as_ref());
        // (those of a column in memory are counted with it)
        let alone = self.outlasting.1.values().filter(|f| Arc::strong_count(f) == 1);
        let outlasting = alone.map(|f| f.bytes());
        let outlasting = outlasting.fold(0, usize::saturating_add);
        earlier.map_or(0, |e| e.bytes()).saturating_add(outlasting)
    }

    /// Holds what the evaluation that just ended well found, and has the rest made once the session is idle.
    pub(super) fn note_facts(&mut self, s: &Session) {
        let due = std::mem::take(&mut self.facts_due);
        if !on() || self.security.is_some() {
            return;
        }
        let mut new = false;
        for (facts, agg, v) in due {
            new |= facts.hold(agg, v);
        }
        self.keep_facts();
        let read = self.columns.values().filter_map(|c| c.as_ref().ok());
        let unfilled = |c: &Arc<ColData>| !c.derived.facts().filled.load(Ordering::Relaxed);
        if new || read.into_iter().any(unfilled) {
            s.preview.set_pending();
        }
    }

    /// Has the facts of the columns of the stored data outlast them: a memory limit lets go of a column long before the
    /// few bytes that answer in its place, and one read again has them again.
    fn keep_facts(&mut self) {
        let Some(Ok(store)) = self.store.clone() else {
            return;
        };
        if self.outlasting.0 != self.generation {
            self.outlasting = (self.generation, HashMap::new());
        }
        for (key, d) in &self.columns {
            let Ok(d) = d else { continue };
            let own = d.derived.facts();
            match self.outlasting.1.get(key) {
                Some(kept) if Arc::ptr_eq(kept, &own) => {}
                Some(kept) => {
                    for (agg, v) in own.lock().drain(..) {
                        kept.hold(agg, v);
                    }
                    d.derived.set_facts(Arc::clone(kept));
                }
                // (a calculated column computed here goes with the model)
                None if store.column_file_bytes(&key.0, &key.1).is_some() => {
                    self.outlasting.1.insert(key.clone(), own);
                }
                None => {}
            }
        }
    }

    /// The facts of a column of the stored data that was read, whether it is in memory or not.
    pub(super) fn outlasting_facts(&self, key: &Key) -> Option<&Arc<Facts>> {
        let (of, facts) = &self.outlasting;
        let read = *of == self.generation && self.late.is_empty() && self.security.is_none();
        facts.get(key).filter(|_| read)
    }

    /// Lets go of the facts of the stored columns of the tables `of` says.
    pub(super) fn leave_facts_of(&mut self, of: impl Fn(&str) -> bool) {
        self.outlasting.1.retain(|(table, _), _| !of(table));
    }

    /// The facts of the stored columns at the generation `before` are those of now: an edit changed the rows of others.
    pub(super) fn carry_facts(&mut self, before: u64) {
        if self.outlasting.0 == before {
            self.outlasting.0 = self.generation;
        }
    }

    /// Lets go of the facts held beside the columns, for memory that nothing else can give.
    pub(super) fn drop_facts(&mut self) {
        self.outlasting.1.clear();
        if let Some((_, earlier)) = &mut self.earlier {
            *earlier = None;
        }
    }

    /// The columns in memory.
    fn columns_read(&self) -> Vec<Read> {
        let store = self.store.as_ref().and_then(|s| s.as_ref().ok()).cloned();
        let read = self
            .columns
            .iter()
            .filter_map(|(k, c)| Some((k, c.as_ref().ok()?)));
        let read = read.map(|(k, c)| Read {
            // (a calculated column computed here is of the model's expression, not of the stored data)
            stored: store
                .as_ref()
                .is_some_and(|s| s.column_file_bytes(&k.0, &k.1).is_some()),
            key: k.clone(),
            rows: c.rows() as u64,
            data: Arc::downgrade(c),
        });
        let loaded = self
            .literal
            .iter()
            .filter_map(|(t, (_, d))| Some((t, d.as_ref().ok()?)));
        let loaded = loaded.flat_map(|(t, d)| {
            d.ready().map(|c| Read {
                stored: false,
                key: (t.clone(), String::new()),
                rows: c.rows() as u64,
                data: Arc::downgrade(c),
            })
        });
        read.chain(loaded).collect()
    }

    /// Writes the facts of the stored data that the session's questions found, for a command that ends after its answer:
    /// it reads what they were found of no further.
    pub(super) fn write_facts(&mut self, s: &Session) {
        if !on() || self.security.is_some() || self.dq_model.is_some() {
            return;
        }
        let earlier = self
            .earlier_facts(s)
            .filter(|_| matches!(self.store_unchecked(), Some(None)));
        save(earlier.as_deref(), &self.columns_read());
    }

    /// Makes the facts of the columns read since the last time and writes those of the stored data, on a thread that
    /// gives way to every question.
    pub(super) fn work_on_facts(&mut self, s: &Session) {
        if !on() || self.security.is_some() || self.dq_model.is_some() {
            return;
        }
        let earlier = self
            .earlier_facts(s)
            .filter(|_| matches!(self.store_unchecked(), Some(None)));
        let columns = self.columns_read();
        let (idle, pool) = (self.idle(), self.memory.pool());
        let work = move || {
            save(earlier.as_deref(), &columns);
            let mut made = false;
            for c in &columns {
                made |= c.fill(&idle, pool);
            }
            if made {
                save(earlier.as_deref(), &columns);
            }
        };
        // (without a thread they are found by the questions that ask for them)
        let _ = std::thread::Builder::new()
            .name("bicraft-facts".into())
            .spawn(work);
    }
}

/// A column read by the session, as the work behind finds it: it ends with the column.
struct Read {
    key: Key,
    rows: u64,
    /// It is one of the stored data.
    stored: bool,
    data: Weak<ColData>,
}

impl Read {
    /// Makes the facts of a column of numbers in one pass over its rows; whether there are new ones.
    fn fill(&self, idle: &impl Fn() -> bool, memory: &'static bicraft_mem::Pool) -> bool {
        let waits = || {
            self.data
                .upgrade()
                .is_some_and(|d| !d.derived.facts().filled.load(Ordering::Relaxed))
        };
        loop {
            while waits() && !idle() {
                std::thread::sleep(PAUSE);
            }
            let Some(d) = self.data.upgrade() else {
                return false;
            };
            let facts = d.derived.facts();
            if facts.filled.swap(true, Ordering::Relaxed) {
                return false;
            }
            if let Some(new) = self.fill_while(&d, &facts, idle, memory) {
                return new;
            }
            // (somebody asks for something: begun again after it)
            facts.filled.store(false, Ordering::Relaxed);
        }
    }

    /// [`Read::fill`] as long as the session is idle, looked at every few thousand rows: neither a frame of the window
    /// nor a question waits for a whole column. `None`: it is not any more.
    fn fill_while(
        &self,
        d: &ColData,
        facts: &Facts,
        idle: &impl Fn() -> bool,
        memory: &'static bicraft_mem::Pool,
    ) -> Option<bool> {
        let values = d.values.len_at_most();
        // (values nobody read yet are not read for this, nor segments read on demand to spare the memory)
        let packed = d.codes.as_packed();
        if packed.is_some_and(bicraft_scan::Packed::is_lazy)
            || values > MOST_VALUES
            || d.values.unread() > 0
            || !d.only_numbers()
        {
            return Some(false);
        }
        let mut held = memory.empty(bicraft_mem::Class::Background);
        if held.grow(values.saturating_mul(24), None, &mut |_| 0).is_err() {
            return Some(false);
        }
        let mut goes_on = || idle();
        let counts = match packed {
            Some(packed) => packed.counts_while(d.values.len(), &mut goes_on)?,
            None => {
                let mut counts = vec![0u64; d.values.len()];
                for code in d.codes.iter() {
                    if let Some(n) = counts.get_mut(*code as usize) {
                        *n = n.saturating_add(1);
                    }
                }
                counts
            }
        };
        pool::set_background(Some(bicraft_scan::configured_threads()));
        let found = facts_of_counts(d, &counts, &mut goes_on);
        pool::set_background(None);
        let found = found?;
        // (its values could not be read: nothing is known)
        if d.values.failure().is_some() || counts.iter().fold(0u64, |a, n| a.saturating_add(*n)) != self.rows
        {
            return Some(false);
        }
        let hold = |new, (agg, v)| facts.hold(agg, v) || new;
        Some(found.into_iter().fold(false, hold))
    }
}

/// Makes the facts of the columns of `tables`, just made ready.
pub(super) fn fill_tables(
    tables: &[Weak<LiteralTable>],
    idle: &impl Fn() -> bool,
    memory: &'static bicraft_mem::Pool,
) {
    let columns = tables.iter().filter_map(Weak::upgrade).flat_map(|t| {
        let ready = t.ready().map(|d| Read {
            key: Key::default(),
            rows: d.rows() as u64,
            stored: false,
            data: Arc::downgrade(d),
        });
        ready.collect::<Vec<_>>()
    });
    for c in columns.collect::<Vec<_>>() {
        c.fill(idle, memory);
    }
}

/// Writes what is known of a column whose rows are kept with it ([`super::kept`]).
pub(super) fn write_with(w: &mut Out<impl std::io::Write>, d: &ColData) -> std::io::Result<()> {
    let known = d.derived.facts().lock().clone();
    write_known(w, if on() { &known } else { &[] })
}

/// What [`write_with`] wrote of a column of `rows` rows.
pub(super) fn read_with(r: &mut In<impl std::io::Read>, rows: usize) -> Option<Vec<(Agg, V)>> {
    read_known(r, rows as u64)
}

/// Has the column `d`, just read back, know `known` again.
pub(super) fn know_again(d: &ColData, known: Vec<(Agg, V)>) {
    let facts = d.derived.facts();
    // (those made behind end with this one)
    let filled = known.iter().any(|(agg, _)| *agg == Agg::CountBlank);
    for (agg, v) in known {
        facts.hold(agg, v);
    }
    facts.filled.store(filled, Ordering::Relaxed);
}

/// Writes the facts of `columns` with those an earlier session kept, when there are new ones. A failure only means
/// that the next session finds them again.
fn save(earlier: Option<&Earlier>, columns: &[Read]) {
    let Some(earlier) = earlier else { return };
    // (another session on the same file may have written since)
    let before = load(&earlier.file.path).unwrap_or_default();
    let mut all = before.clone();
    let mut hold = |key: &Key, rows: u64, facts: &[(Agg, V)]| {
        let (n, known) = all.entry(key.clone()).or_insert_with(|| (rows, Vec::new()));
        if *n != rows {
            (*n, *known) = (rows, Vec::new());
        }
        for (agg, v) in facts {
            if known.len() < MOST && !known.iter().any(|(a, _)| a == agg) {
                known.push((*agg, v.clone()));
            }
        }
    };
    for (key, (rows, facts)) in &earlier.columns {
        hold(key, *rows, facts);
    }
    for c in columns.iter().filter(|c| c.stored) {
        if let Some(d) = c.data.upgrade() {
            let facts = d.derived.facts();
            let known = facts.lock().clone();
            if !known.is_empty() {
                hold(&c.key, c.rows, &known);
            }
        }
    }
    let news = all.len() != before.len()
        || all.iter().any(|(k, (n, facts))| {
            before
                .get(k)
                .is_none_or(|(m, known)| m != n || known.len() != facts.len())
        });
    if news {
        let _ = write(&earlier.file, &all);
    }
}

fn write(place: &Place, columns: &Columns) -> std::io::Result<()> {
    place.put(|tmp| write_to(tmp, place, columns))
}

fn write_to(path: &Path, place: &Place, columns: &Columns) -> std::io::Result<()> {
    let f = owner_only().open(path)?;
    let mut w = Out::new(std::io::BufWriter::new(f), MOST_BYTES);
    place.head(&mut w)?;
    write_columns(&mut w, columns)?;
    w.finish()?.flush()
}

fn write_columns(w: &mut Out<impl std::io::Write>, columns: &Columns) -> std::io::Result<()> {
    w.bytes(MAGIC)?;
    w.u64(columns.len() as u64)?;
    for ((table, column), (rows, facts)) in columns {
        w.str(table)?;
        w.str(column)?;
        w.u64(*rows)?;
        write_known(w, facts)?;
    }
    Ok(())
}

/// The fuzzers' entry ([`crate::fuzz`]): `data` as what follows the head of a file, as it is and with the CRC-32 it
/// should have.
pub(crate) fn fuzz(data: &[u8]) {
    let read = |bytes: &[u8]| {
        let mut r = In::new(bytes, bytes.len() as u64, LONGEST);
        read_columns(&mut r).filter(|_| r.ends_well())
    };
    for bytes in [data, &super::crc_file::with_its_crc(data)] {
        let Some(columns) = read(bytes) else { continue };
        for (rows, facts) in columns.values() {
            assert!(facts.len() <= MOST);
            for (agg, v) in facts {
                // (an answer a question gives as it is: a count of more rows than there are would be told)
                if let (Agg::Count | Agg::CountRows | Agg::Distinct, V::Num(n)) = (agg, v) {
                    assert!(*n <= *rows as f64);
                }
            }
        }
        // written, it reads back as itself
        let mut w = Out::new(Vec::new(), u64::MAX);
        let written = write_columns(&mut w, &columns).and_then(|()| w.finish());
        let again = written.ok().and_then(|w| read(&w));
        assert!(again.is_some_and(|again| {
            again.len() == columns.len()
                && columns.iter().all(|(k, known)| {
                    again
                        .get(k)
                        .is_some_and(|a| format!("{a:?}") == format!("{known:?}"))
                })
        }));
    }
}

/// Writes the facts of one column.
fn write_known(w: &mut Out<impl std::io::Write>, facts: &[(Agg, V)]) -> std::io::Result<()> {
    // (an amount past the largest one is added up again)
    let facts: Vec<_> = facts.iter().filter(|(_, v)| !matches!(v, V::Large(_))).collect();
    w.u64(facts.len() as u64)?;
    for (agg, v) in facts {
        let (tag, k) = tag_of(*agg);
        w.u64(tag)?;
        w.u64(k)?;
        let (tag, bits) = match v {
            V::Num(x) => (1, x.to_bits()),
            V::Whole(n) => (2, *n as u64),
            V::Cur(n) => (3, *n as u64),
            V::Date(x) => (4, x.to_bits()),
            V::Bool(b) => (5, u64::from(*b)),
            V::Blank | V::Text(_) | V::Large(_) => (0, 0),
        };
        w.u64(tag)?;
        w.u64(bits)?;
    }
    Ok(())
}

/// The facts kept at `path`; `None`: there is no such file, or it is not what was written, and is removed.
fn load(path: &Path) -> Option<Columns> {
    // a folder others may write in could hold answers no session of this user found
    if !private(path.parent()?) {
        return None;
    }
    let f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut r = In::new(
        std::io::BufReader::new(f),
        len.min(MOST_BYTES.saturating_add(4)),
        LONGEST,
    );
    let read = read_from(&mut r);
    if read.is_none() || !r.ends_well() {
        let _ = std::fs::remove_file(path);
        return None;
    }
    used(path);
    read
}

fn read_from(r: &mut In<impl std::io::Read>) -> Option<Columns> {
    aggs::disk::read_from(r)?;
    read_columns(r)
}

/// What [`write_columns`] wrote.
fn read_columns(r: &mut In<impl std::io::Read>) -> Option<Columns> {
    if r.array::<8>()? != *MAGIC {
        return None;
    }
    // (two names, the rows and the number of facts)
    let n = r.count(32)?;
    let mut columns = HashMap::with_capacity(n);
    for _ in 0..n {
        let key = (r.str()?, r.str()?);
        let rows = r.u64()?;
        let facts = read_known(r, rows)?;
        if columns.insert(key, (rows, facts)).is_some() {
            return None;
        }
    }
    Some(columns)
}

/// The facts of one column of `rows` rows, as [`write_known`] wrote them.
fn read_known(r: &mut In<impl std::io::Read>, rows: u64) -> Option<Vec<(Agg, V)>> {
    let count = r.count(32).filter(|n| *n <= MOST)?;
    let mut facts: Vec<(Agg, V)> = Vec::with_capacity(count);
    for _ in 0..count {
        let agg = agg_of(r.u64()?, r.u64()?)?;
        let (tag, bits) = (r.u64()?, r.u64()?);
        let finite = |x: f64| x.is_finite().then_some(x);
        let v = match tag {
            0 if bits == 0 => V::Blank,
            1 => V::Num(finite(f64::from_bits(bits))?),
            2 => V::whole(bits as i64),
            3 => V::Cur(bits as i64),
            4 => V::Date(finite(f64::from_bits(bits))?),
            5 if bits < 2 => V::Bool(bits == 1),
            _ => return None,
        };
        // (rows are counted: no more than there are)
        let counts = matches!(
            agg,
            Agg::Count | Agg::CountBlank | Agg::Distinct | Agg::DistinctNoBlank | Agg::CountRows
        );
        let fits = match &v {
            V::Blank => true,
            V::Num(x) => *x >= 1.0 && x.fract() == 0.0 && *x <= rows as f64,
            _ => false,
        };
        if (counts && !fits) || facts.iter().any(|(a, _)| *a == agg) {
            return None;
        }
        facts.push((agg, v));
    }
    Some(facts)
}

/// What tells an aggregation in a file: its number, and the place of a percentile.
fn tag_of(agg: Agg) -> (u64, u64) {
    let tag = match agg {
        Agg::Sum => 0,
        Agg::Avg => 1,
        Agg::Min => 2,
        Agg::Max => 3,
        Agg::Median => 4,
        Agg::StdDev => 5,
        Agg::Var => 6,
        Agg::StdDevP => 7,
        Agg::VarP => 8,
        Agg::Count => 9,
        Agg::CountBlank => 10,
        Agg::Distinct => 11,
        Agg::DistinctNoBlank => 12,
        Agg::CountRows => 13,
        Agg::Percentile(nth) => {
            let kind = 16 + u64::from(nth.exclusive) + 2 * u64::from(nth.iterated);
            return (kind, nth.k);
        }
    };
    (tag, 0)
}

fn agg_of(tag: u64, k: u64) -> Option<Agg> {
    if let Some(kind @ 0..=3) = tag.checked_sub(16) {
        return Some(Agg::Percentile(Nth {
            k,
            exclusive: kind & 1 != 0,
            iterated: kind & 2 != 0,
            zeros: false,
        }));
    }
    let all = [
        Agg::Sum,
        Agg::Avg,
        Agg::Min,
        Agg::Max,
        Agg::Median,
        Agg::StdDev,
        Agg::Var,
        Agg::StdDevP,
        Agg::VarP,
        Agg::Count,
        Agg::CountBlank,
        Agg::Distinct,
        Agg::DistinctNoBlank,
        Agg::CountRows,
    ];
    all.get(usize::try_from(tag).ok()?).copied().filter(|_| k == 0)
}

/// Tests: makes the facts of the columns in memory now; how many columns had new ones.
#[cfg(test)]
pub(crate) fn fill_now(s: &Session) -> usize {
    let st = s.preview.lock();
    let (columns, pool) = (st.columns_read(), st.memory.pool());
    columns.iter().filter(|c| c.fill(&|| true, pool)).count()
}

#[cfg(test)]
#[path = "preview_facts_tests.rs"]
pub(crate) mod tests;
