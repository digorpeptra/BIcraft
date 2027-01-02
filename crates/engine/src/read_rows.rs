//! The rows an import read from local files, kept for the first question about the table: `table.import` reads
//! them all to check and count them, and the first question would read the files again.
//!
//! Role: cache table rows (import-mode)
//!
//! They are given once, and only when loading the table then would give them: the same query, options and
//! columns, every file and folder it read with the size and the time it had. Nothing is kept of a query that
//! read a connector or the clock, of a file modified just before (its time may not tell another change), in
//! server mode, or past a share of the memory limit; they give way when something else needs the memory. A
//! save takes those of the tables it writes, but for large ones after the largest that would take much of the memory left. A command that opens, saves or
//! refreshes forgets the others. Once a question took the rows of a table, a save takes them from what that question made of them, as long
//! as it is there and under the same conditions: the file is not read again. A query evaluated whole (a sort, a pivot) gives its rows once it ends: they are kept too.
//!
//! The rows of a table that cannot be held are told by the import, once, with what is missing: a question about
//! that table then has the same answer without reading the files again.

use std::collections::HashMap;
use std::hash::{Hash as _, Hasher as _};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant, SystemTime};

use bicraft_data::Chunk;
use bicraft_data::stamp::{Trace, stamp};
use bicraft_mem::{Class, Evictor, Pool, Reservation};
use bicraft_model::{DataType, SemanticModel, Table};
use bicraft_vertipaq::{CodedColumn, GrowingColumn};

use crate::pbix_struct::{Cols, GrowingCols, append_rows};
use crate::preview::store::{LiteralTable, literal_key};

/// The bytes of the rows kept at most, of all tables: three quarters of the memory limit, a question about them
/// holding as many and working in the rest; without one, half of the machine's memory.
fn most(pool: &Pool) -> usize {
    let without = || {
        let machine = bicraft_mem::system_memory_bytes().map_or(4u64 << 30, |all| all / 2);
        usize::try_from(machine).unwrap_or(usize::MAX)
    };
    pool.limit().map_or_else(without, |limit| limit / 4 * 3)
}

/// The share of the largest table's bytes that the rows of those written after it are held under.
const SMALL: usize = 16;

/// The share of the memory left that the rows of large tables written after the largest are held under too: the write of
/// the largest takes a few times its rows, and what is held gives way to it under a limit.
const BESIDE: usize = 4;

/// The share of a source that must be read before the memory its table takes is told from it.
const TOLD_FROM: u64 = 16;

/// A file modified less than this before it was read may be modified again under the same time.
const SETTLED: Duration = Duration::from_secs(2);

/// The rows of a table while an import reads them.
pub(crate) struct Reading {
    pub trace: Trace,
    columns: GrowingCols,
    types: Vec<DataType>,
    pool: &'static Pool,
    held: Reservation,
    /// Of the rows kept beside them.
    others: usize,
    /// Of all of them, at most ([`most`]).
    most: usize,
    started: SystemTime,
    clock: Instant,
    rows: usize,
    /// They are read to tell whether the table can be held, and never kept ([`Reading::only_to_tell`]).
    only_to_tell: bool,
    /// They are not kept.
    given_up: bool,
    /// They cannot be held at all.
    refused: Option<Refused>,
}

/// Why the rows of a table cannot be held.
#[derive(Debug, Clone)]
struct Refused {
    /// The rows there are, and the bytes they need, about.
    rows: usize,
    needs: usize,
    /// The bytes that were left for them, of the memory limit.
    left: usize,
    limit: usize,
}

impl Refused {
    /// The sentence that says it of table `name`.
    fn text(&self, name: &str) -> String {
        let size = bicraft_mem::size_text;
        format!(
            "table '{name}' cannot be held to answer questions: its rows, about {}, need about {} of memory, {} more \
             than is left, over the memory limit of {} (BICRAFT_MEMORY_LIMIT); leave out rows, or columns of many \
             different values",
            self.rows,
            size(self.needs),
            size(self.needs.saturating_sub(self.left)),
            size(self.limit)
        )
    }
}

/// The rows of a table, read.
pub(crate) struct Read {
    pub trace: Trace,
    pub columns: GrowingCols,
    pub started: SystemTime,
    pub took: Duration,
    pub rows: usize,
    table: String,
    key: u64,
    held: Reservation,
    pool: &'static Pool,
}

/// The rows kept, of each table once.
#[derive(Default)]
pub(crate) struct ReadRows {
    kept: Arc<Kept>,
    /// They are asked to give way when the memory limit is reached.
    registered: AtomicBool,
    refused: Mutex<Refusals>,
    given: Mutex<HashMap<String, Given>>,
    /// Those no file nor query gives again without asking their source.
    pub fetched: crate::fetched::Fetched,
}

/// The rows that a question took of a table: what they depend on, as [`Read`] says it, and the table it made of them.
struct Given {
    key: u64,
    trace: Trace,
    table: Weak<LiteralTable>,
}

/// The tables that cannot be held, by name, with what each depended on ([`key`]) and what it read.
type Refusals = HashMap<String, (u64, Trace, Refused)>;

#[derive(Default)]
struct Kept(Mutex<Vec<Read>>);

impl Evictor for Kept {
    /// Lets go of the rows of whole tables, the largest first: the first question about one reads its files.
    fn evict(&self, want: usize) -> usize {
        let Ok(mut kept) = self.0.try_lock() else {
            return 0;
        };
        let mut freed = 0usize;
        while freed < want {
            let largest = kept.iter().enumerate().max_by_key(|(_, r)| r.held.bytes());
            let Some((at, bytes)) = largest.map(|(at, r)| (at, r.held.bytes())) else {
                break;
            };
            drop(kept.swap_remove(at));
            freed = freed.saturating_add(bytes);
        }
        freed
    }
}

impl std::fmt::Debug for ReadRows {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ReadRows({})", self.with(|kept| kept.len()))
    }
}

/// What the rows of `t` depend on but its files: its one query and what it names, its columns, the options.
/// `None`: a table of several partitions, or of none.
fn key(
    model: &SemanticModel,
    t: &Table,
    privacy: &crate::source_settings::UserPrivacy,
    root: Option<&Path>,
) -> Option<u64> {
    let [_] = t.partitions.as_slice() else {
        return None;
    };
    reads(model, t, privacy, root)
}

/// What the rows of `t` depend on but its files: the query of each partition and what it names, its columns, the options.
/// `None`: a partition without one.
pub(crate) fn reads(
    model: &SemanticModel,
    t: &Table,
    privacy: &crate::source_settings::UserPrivacy,
    root: Option<&Path>,
) -> Option<u64> {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    literal_key(t).hash(&mut h);
    for partition in &t.partitions {
        let expr = partition.expression.as_deref()?;
        // (the row cap differs between callers: the rows are counted)
        let limits = bicraft_data::Limits::default();
        let options = crate::datasrc::source_options(Some(model), privacy, &t.name, expr, root, limits);
        crate::refresh_cache::options_text(expr, &options).hash(&mut h);
    }
    (!t.partitions.is_empty()).then(|| h.finish())
}

impl Reading {
    /// No row yet. The query that gives them is to say in `trace` what it reads.
    pub fn new(kept: &ReadRows, pool: &'static Pool) -> Self {
        Reading {
            pool,
            trace: Trace::new(),
            columns: GrowingCols::new(),
            types: Vec::new(),
            held: pool.empty(Class::Kept),
            others: kept.with(|kept| kept.iter().map(bytes_of).fold(0, usize::saturating_add)),
            most: most(pool),
            started: SystemTime::now(),
            clock: Instant::now(),
            rows: 0,
            only_to_tell: false,
            given_up: false,
            refused: None,
        }
    }

    /// [`Reading::new`] on a server, which keeps no rows between an import and a question: the first ones tell whether all
    /// of them can be held, and are let go of.
    pub fn only_to_tell(kept: &ReadRows, pool: &'static Pool) -> Self {
        Reading {
            only_to_tell: true,
            ..Self::new(kept, pool)
        }
    }

    /// Forgets the rows so far: the query is evaluated whole after all, and gives them again.
    pub fn again(&mut self) {
        self.columns = GrowingCols::new();
        self.held = self.pool.empty(Class::Kept);
        self.rows = 0;
        self.given_up = false;
        self.refused = None;
    }

    /// Takes the next rows, unless they are too many to be kept.
    pub fn take(&mut self, chunk: Chunk) {
        if self.given_up {
            return;
        }
        self.rows = self.rows.saturating_add(chunk.row_count());
        let read = chunk.read();
        if self.only_to_tell && read.is_none() {
            // (nothing will tell it)
            self.given_up = true;
            return;
        }
        if self.columns.is_empty() {
            self.types = chunk.columns().iter().map(|c| c.data_type).collect();
        }
        let values = chunk.into_columns().into_iter().map(|c| (c.name, c.values));
        let taken = append_rows(&mut self.columns, values.collect(), true, self.pool).is_ok();
        let bytes = bytes(&self.columns);
        let more = bytes.saturating_sub(self.held.bytes());
        let told = self.only_to_tell && tells(read).is_some();
        if !taken
            || told
            || bytes.saturating_add(self.others) > self.most
            || self.held.try_grow(more).is_err()
        {
            self.refused = self.too_large(bytes, read);
            self.given_up = true;
            self.columns = GrowingCols::new();
            self.held = self.pool.empty(Class::Kept);
        }
    }
}

impl Reading {
    /// Whether the table cannot be held whatever gives way, its rows so far taking `bytes` and `read` telling how
    /// much of the source they come from.
    fn too_large(&self, bytes: usize, read: Option<(u64, u64)>) -> Option<Refused> {
        let pool = self.pool;
        let limit = pool.limit()?;
        let (done, total) = tells(read)?;
        let all = |n: usize| (n as f64 * total as f64 / done as f64) as usize;
        // (the rows kept of other tables would give way)
        let others = pool.stats().used.saturating_sub(self.held.bytes());
        let left = match self.only_to_tell {
            // (what the other sessions of the server keep would give way too)
            true => limit,
            false => limit.saturating_sub(others.saturating_sub(self.others)),
        };
        let needs = all(bytes);
        (needs > left).then(|| Refused {
            rows: all(self.rows),
            needs,
            left,
            limit,
        })
    }
}

/// How much was read of the source, when it is enough to tell the size of the table.
fn tells(read: Option<(u64, u64)>) -> Option<(u64, u64)> {
    read.filter(|(done, total)| *done > 0 && *done >= total / TOLD_FROM)
}

fn bytes(columns: &GrowingCols) -> usize {
    let bytes = columns.iter().map(|(_, c)| c.heap_bytes());
    bytes.fold(0, usize::saturating_add)
}

fn bytes_of(read: &Read) -> usize {
    bytes(&read.columns)
}

/// Whether every source has the stamp it had when it was read, `settled` or older than that when given.
fn unchanged(trace: &Trace, settled: Option<SystemTime>) -> bool {
    !trace.is_volatile()
        && trace.sources().iter().all(|(kind, path, at)| {
            let old = settled.is_none_or(|settled| {
                let modified = std::fs::metadata(path).and_then(|m| m.modified());
                modified.is_ok_and(|m| m <= settled)
            });
            old && at.is_some() && stamp(*kind, path) == *at
        })
}

impl ReadRows {
    fn with<R>(&self, f: impl FnOnce(&mut Vec<Read>) -> R) -> R {
        f(&mut self.kept.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub fn is_empty(&self) -> bool {
        self.with(|kept| kept.is_empty())
    }

    /// Forgets the rows a save of `model` would hold while it writes a large table: it writes them one after the
    /// other, needs the most memory for the largest, and reads again the large ones after that which are more than a part
    /// of the memory there is.
    pub fn spare(&self, model: Option<&SemanticModel>, pool: &Pool) {
        let free = bicraft_mem::holdable_bytes().map_or(0, |b| usize::try_from(b).unwrap_or(usize::MAX));
        let room = free.min(pool.left()) / BESIDE;
        let forgotten = self.with(|kept| {
            let tables = model.map(|m| m.tables.as_slice()).unwrap_or_default();
            kept.retain(|r| tables.iter().any(|t| t.name == r.table));
            kept.sort_by_key(|r| tables.iter().position(|t| t.name == r.table));
            let most = kept.iter().map(bytes_of).max().unwrap_or(0);
            let large = kept.iter().position(|r| bytes_of(r) >= most / 2);
            let after = large.map_or(0, |at| at.saturating_add(1));
            let mut held = 0usize;
            let mut forgotten = Vec::new();
            for read in kept.split_off(after.min(kept.len())) {
                let more = held.saturating_add(bytes_of(&read));
                if more <= room.max(most / SMALL) {
                    held = more;
                    kept.push(read);
                } else {
                    forgotten.push(read);
                }
            }
            forgotten
        });
        drop(forgotten);
        // (nor is what the imports freed to stay beside what the save takes)
        bicraft_mem::give_back();
    }

    /// Whether a save may take rows from here.
    pub fn has_some(&self) -> bool {
        let given = self.given.lock().unwrap_or_else(PoisonError::into_inner);
        !self.is_empty() || given.values().any(|g| g.table.strong_count() > 0)
    }

    /// The rows of the table `name`, which depend on `of`, are in `table` now.
    pub fn gave(&self, name: &str, (key, trace): (u64, Trace), table: &Arc<LiteralTable>) {
        let table = Arc::downgrade(table);
        let mut given = self.given.lock().unwrap_or_else(PoisonError::into_inner);
        given.insert(name.to_string(), Given { key, trace, table });
    }

    /// The rows of the table `t` of `model` that a question took, numbered as loading the table numbers them, if loading it with these
    /// options gives them still and `pool` has room for them once more.
    pub fn taken(
        &self,
        (model, t): (&SemanticModel, &Table),
        privacy: &crate::source_settings::UserPrivacy,
        root: Option<&Path>,
        pool: &'static Pool,
    ) -> Option<(usize, Cols)> {
        let table = {
            let given = self.given.lock().unwrap_or_else(PoisonError::into_inner);
            let given = given.get(&t.name)?;
            let same = key(model, t, privacy, root) == Some(given.key) && unchanged(&given.trace, None);
            given.table.upgrade().filter(|_| same)?
        };
        let mut held = pool.empty(Class::Query);
        held.try_grow(table.held_bytes()).ok()?;
        let own = t
            .columns
            .iter()
            .filter(|c| c.expression.is_none() && !c.is_row_number());
        let mut columns = Cols::new();
        for c in own {
            let column = table.waiting.get(&c.name.to_lowercase())?.stored_again()?;
            (column.len() == table.rows).then_some(())?;
            columns.push((c.name.clone(), column));
        }
        #[cfg(test)]
        TAKEN.with(|n| n.set(n.get().saturating_add(1)));
        Some((table.rows, columns))
    }

    /// Forgets every row.
    pub fn clear(&self) {
        self.given.lock().unwrap_or_else(PoisonError::into_inner).clear();
        self.refusals(HashMap::clear);
        let kept = self.with(std::mem::take);
        if !kept.is_empty() {
            drop(kept);
            bicraft_mem::give_back();
        }
    }

    fn refusals<R>(&self, f: impl FnOnce(&mut Refusals) -> R) -> R {
        f(&mut self.refused.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Why the table `t` of `model`, loaded with these options, cannot be held, when the import that read it found
    /// so and there is no more memory for it since.
    pub fn refused(
        &self,
        (model, t): (&SemanticModel, &Table),
        privacy: &crate::source_settings::UserPrivacy,
        root: Option<&Path>,
        pool: &Pool,
    ) -> Option<String> {
        let (of, trace, refused) = self.refusals(|all| all.get(&t.name).cloned())?;
        let left = pool.limit()?.saturating_sub(pool.stats().used);
        let same = key(model, t, privacy, root) == Some(of) && unchanged(&trace, None);
        (left < refused.needs && same).then(|| refused.text(&t.name))
    }

    /// Keeps the rows `read` of the table `t` of `model`, loaded with these options, when they are all its
    /// columns hold and its sources can be told unchanged later. Gives a sentence that says so when they cannot
    /// be held.
    pub fn keep(
        &self,
        read: Reading,
        (model, t): (&SemanticModel, &Table),
        privacy: &crate::source_settings::UserPrivacy,
        root: Option<&Path>,
    ) -> Option<String> {
        if read.only_to_tell {
            return read.refused.map(|why| why.text(&t.name));
        }
        // (mapped onto such columns, the rows are the ones read)
        let own = t
            .columns
            .iter()
            .filter(|c| c.expression.is_none() && !c.is_row_number());
        let given = read.columns.iter().zip(&read.types);
        let same = own
            .map(|c| (&c.name, c.data_type))
            .eq(given.map(|((name, _), ty)| (name, *ty)));
        // (a folder's own time says nothing of the files in it)
        let files = read.trace.sources();
        let files = files
            .iter()
            .all(|(kind, ..)| *kind == bicraft_data::stamp::SourceKind::File);
        let settled = read.started.checked_sub(SETTLED);
        let key = key(model, t, privacy, root);
        self.with(|kept| kept.retain(|r| r.table != t.name));
        self.refusals(|all| all.remove(&t.name));
        if let (Some(why), Some(key)) = (read.refused, key) {
            let text = why.text(&t.name);
            self.refusals(|all| all.insert(t.name.clone(), (key, read.trace, why)));
            return Some(text);
        }
        if let Some(key) = key
            && !read.given_up
            && read.rows > 0
            && same
            && files
            && settled.is_some()
            && unchanged(&read.trace, settled)
        {
            let pool = read.pool;
            let read = Read {
                trace: read.trace,
                columns: read.columns,
                started: read.started,
                took: read.clock.elapsed(),
                rows: read.rows,
                table: t.name.clone(),
                key,
                held: read.held,
                pool,
            };
            self.with(|kept| kept.push(read));
            if pool.limit().is_some() && !self.registered.swap(true, Ordering::Relaxed) {
                let kept: Weak<dyn Evictor> = Arc::downgrade(&(Arc::clone(&self.kept) as Arc<dyn Evictor>));
                pool.register(kept);
            }
        }
        None
    }

    /// The rows kept for the table `t` of `model`, if loading it with these options gives them; they are kept no
    /// longer, unless they are more than `most`: another caller may want as many.
    pub fn take(
        &self,
        (model, t): (&SemanticModel, &Table),
        privacy: &crate::source_settings::UserPrivacy,
        root: Option<&Path>,
        most: usize,
    ) -> Option<Read> {
        let read = self.with(|kept| {
            let at = kept.iter().position(|r| r.table == t.name && r.rows <= most)?;
            Some(kept.swap_remove(at))
        })?;
        let same = key(model, t, privacy, root) == Some(read.key);
        (same && unchanged(&read.trace, None)).then_some(read)
    }
}

impl ReadRows {
    /// Whether more than `rows` rows of the table `table` are kept.
    pub fn hold_more_than(&self, rows: usize, table: &str) -> bool {
        self.with(|kept| kept.iter().any(|r| r.table == table && r.rows > rows))
    }

    /// The column `column` of the rows kept for the table `t` of `model`, however many, as [`Self::take`]
    /// gives them, which are kept still.
    pub fn column(
        &self,
        (model, t): (&SemanticModel, &Table),
        privacy: &crate::source_settings::UserPrivacy,
        root: Option<&Path>,
        column: &str,
    ) -> Option<CodedColumn> {
        self.with_column((model, t), privacy, root, column, |held| {
            // (numbered where it is: the first question about the table finds that done)
            held.settle_all(&crate::pbix_struct::on_pool).ok()?;
            Some(held.numbered().clone())
        })?
    }

    /// Whether the column `column` of the rows kept for the table `t` of `model`, as [`Self::column`] finds it, is seen
    /// to have a value of its own on each row without numbering them ([`GrowingColumn::has_keys_as_read`]).
    pub fn has_keys(
        &self,
        of: (&SemanticModel, &Table),
        privacy: &crate::source_settings::UserPrivacy,
        root: Option<&Path>,
        column: &str,
    ) -> bool {
        let seen = |held: &mut GrowingColumn| held.has_keys_as_read(&crate::pbix_struct::on_pool);
        self.with_column(of, privacy, root, column, seen) == Some(true)
    }

    /// `f` of the column `column` of the rows kept for the table `t` of `model`, when they still are what loading it gives.
    fn with_column<R>(
        &self,
        (model, t): (&SemanticModel, &Table),
        privacy: &crate::source_settings::UserPrivacy,
        root: Option<&Path>,
        column: &str,
        f: impl FnOnce(&mut GrowingColumn) -> R,
    ) -> Option<R> {
        let mut kept = self.kept.0.lock().unwrap_or_else(PoisonError::into_inner);
        let read = kept.iter_mut().find(|r| r.table == t.name)?;
        if key(model, t, privacy, root) != Some(read.key) || !unchanged(&read.trace, None) {
            return None;
        }
        let mut columns = read.columns.iter_mut();
        let (_, held) = columns.find(|(n, _)| n.eq_ignore_ascii_case(column))?;
        Some(f(held))
    }
}

impl Read {
    /// What the rows depend on.
    pub fn depends_on(&self) -> (u64, Trace) {
        (self.key, self.trace.clone())
    }

    /// Its columns, no longer counted here.
    /// The rows, and what counts them in the memory limit, to be held as long as they are.
    pub fn into_counted(self) -> (GrowingCols, Reservation, &'static Pool) {
        (self.columns, self.held, self.pool)
    }

    pub fn into_columns(self) -> GrowingCols {
        drop(self.held);
        self.columns
    }
}

#[cfg(test)]
thread_local! {
    /// The tables whose rows a save took from a question, on this thread.
    static TAKEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
#[path = "read_rows_tests.rs"]
mod tests;
