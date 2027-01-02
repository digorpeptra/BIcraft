//! What a structural save or a PBIX refresh holds, reserved against the process' memory limit
//! (`bicraft_mem`) before it is allocated: what reading the stored part takes, the rows as they load,
//! what encoding each takes, then the new part. What does not fit is refused with the table and the limit
//! named, and nothing was written; without a limit nothing is counted.
//!
//! Role: limit memory table (streaming)

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use bicraft_env::aside::SetAside;
use bicraft_mem::{Class, Pool, Reservation, WriteTicket, size_text};
use bicraft_model::{SemanticModel, Table};
use bicraft_pbix::structural::{
    Again, DataModelEditor, ENCODE_AHEAD_BYTES, ENCODE_ROW_BYTES, EncodedTable, StructuralData, asked_again,
    is_related,
};
use bicraft_vertipaq::{CodedColumn, GrowingColumn, JoinedColumn};

use crate::pbix_struct::Cols;
use crate::preview::store::StoredPart;

/// How long a write that lacks room waits for what works in the background.
const BACKGROUND_ENDS: std::time::Duration = std::time::Duration::from_secs(1);

/// The bytes a stored column takes for a row while it is read: its id, then its code.
const READ_ROW_BYTES: usize = 8;

/// The bytes reading a dictionary takes for one of it: the file, its values, and those of the column made of them.
const READ_DICTIONARY: usize = 4;

/// What reading back a column of `rows` rows with a dictionary of so many bytes takes.
pub(crate) fn read_bytes(rows: u64, dictionary: usize) -> usize {
    let rows = usize::try_from(rows).unwrap_or(usize::MAX);
    rows.saturating_mul(READ_ROW_BYTES)
        .saturating_add(dictionary.saturating_mul(READ_DICTIONARY))
}

/// See [`WriteMemory::reading`].
pub(crate) struct Reading {
    held: Reservation,
}

impl Reading {
    /// Reserves what reading `table[column]` takes beside the columns `read` already.
    pub fn column(
        &mut self,
        editor: &DataModelEditor<'_>,
        table: &str,
        column: &str,
        read: &Cols,
    ) -> Result<(), String> {
        if self.held.limit().is_none() {
            return Ok(());
        }
        // (one that is not there is said by its reading)
        let Ok((rows, dictionary)) = editor.stored_size(table, column) else {
            return Ok(());
        };
        let (rows, bytes) = (
            usize::try_from(rows).unwrap_or(usize::MAX),
            read_bytes(rows, dictionary),
        );
        self.held.set(held_bytes(read));
        self.held.grow(bytes, None, &mut |_| 0).map_err(|e| {
            format!(
                "column '{table}'[{column}] ({rows} rows) is read back to be written again and needs about {} of \
                 memory, {e}",
                size_text(bytes)
            )
        })
    }
}

/// The share of a source that must be read before the size of its table is estimated from it.
const ESTIMATE_FROM: u64 = 16;

/// An allocation so large goes back to the system once it is freed, whatever was freed before (glibc maps
/// apart, always, those over 32 MiB: `M_MMAP_THRESHOLD` in mallopt(3)).
const GIVEN_BACK: usize = 32 << 20;

/// The size of a stored backup from which how much it is compressed tells how much the new files will be.
const TELLING_BACKUP: usize = 16 << 20;

/// Else, the share of their size files take compressed: that of numbers of many values.
const COMPRESSED: f64 = 0.75;

/// The bytes of new files a write holds before the next ones go to a temporary file: those of an everyday
/// model never leave the memory (few in tests, which then take the way of large ones).
pub(crate) const HELD_FILES: usize = if cfg!(test) { 1 << 20 } else { 128 << 20 };

/// The bytes of a new part held until the package is written, past which it goes to a temporary file: an eighth of
/// the limit. The rows written before it took more, and it is written once instead of twice.
pub(crate) fn part_held(pool: &Pool) -> usize {
    const LEAST: usize = if cfg!(test) { 1 << 20 } else { 64 << 20 };
    pool.limit().map_or(1 << 30, |limit| limit / 8).max(LEAST)
}

#[cfg(test)]
thread_local! {
    /// Bytes the last write of this thread put in its temporary file.
    pub(crate) static SET_ASIDE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
impl Drop for WriteMemory {
    fn drop(&mut self) {
        SET_ASIDE.with(|b| b.set(self.aside.as_ref().map_or(0, |a| a.bytes())));
    }
}

/// What a write that reads the stored backup by ranges holds beside the rows, the files and the new
/// part: the blocks read, and the chunk and the encoder of each thread.
fn work_beside() -> usize {
    const BLOCKS: usize = 32 << 20;
    const A_THREAD: usize = 16 << 20;
    let threads = bicraft_env::threads::processors();
    let threads = threads.min(bicraft_xpress9::datamodel::MAX_AUTO_THREADS);
    BLOCKS.saturating_add(threads.saturating_mul(A_THREAD))
}

/// The limits of a stored backup that is read by ranges, never decompressed whole: a file is written as long as
/// questions can be asked of it.
pub(crate) fn by_ranges() -> bicraft_pbix::DataModelLimits {
    bicraft_pbix::DataModelLimits {
        max_bytes: crate::preview::RANGED_BACKUP_BYTES,
        ..bicraft_pbix::DataModelLimits::default()
    }
}

/// The memory of one write, given back when it is dropped.
pub(crate) struct WriteMemory {
    pool: &'static Pool,
    /// Nothing begins in the background over the columns it may need the room of.
    _writing: WriteTicket,
    held: Mutex<Reservation>,
    /// Bytes of the stored part, compressed, and of its backup when it is held.
    part: usize,
    backup: usize,
    /// The most [`WriteMemory::written_again`] counted for encoding one column.
    work: AtomicUsize,
    /// What the tables being encoded use of [`ENCODE_AHEAD_BYTES`] ([`Encoding::room`]).
    ahead: AtomicUsize,
    /// Where the editor puts the large files; `None`: it holds them.
    aside: Option<Arc<SetAside>>,
}

impl WriteMemory {
    /// Opens `part`, `stored` where it is: its backup is read by ranges and not held, but for a part
    /// that is not read this way, whose backup is decompressed; each reserved first.
    pub fn open<'s>(
        pool: &'static Pool,
        part: &bicraft_opc::Part,
        stored: &'s StoredPart<'_>,
    ) -> Result<(Self, DataModelEditor<'s>), String> {
        let limits = bicraft_pbix::DataModelLimits::default();
        if let Some(source) = stored.source() {
            let writing = pool.enter_write();
            let size = usize::try_from(part.len()).unwrap_or(usize::MAX);
            let work = work_beside().min(size.saturating_mul(2));
            let held = pool
                .reserve(Class::Io, work)
                .map_err(|e| format!("reading the stored DataModel needs memory {e}"))?;
            if let Ok(editor) = DataModelEditor::open_stored(source, &by_ranges()) {
                let aside = SetAside::new(crate::preview::memory::spill_dir(), HELD_FILES);
                let aside = Arc::new(aside);
                let editor = editor.with_set_aside(Arc::clone(&aside), part_held(pool));
                let memory = WriteMemory {
                    pool,
                    _writing: writing,
                    held: Mutex::new(held),
                    part: size,
                    backup: 0,
                    work: AtomicUsize::new(0),
                    ahead: AtomicUsize::new(0),
                    aside: Some(aside),
                };
                return Ok((memory, editor));
            }
        }
        if !crate::preview::may_hold(part) {
            return Err(bicraft_pbix::Error::DataModelTooLargeToWrite(part.len()).to_string());
        }
        let mut memory = Self::new(pool, part.len())?;
        let editor = {
            let bytes = part.bytes().map_err(|e| e.to_string())?;
            let backup = bicraft_pbix::structural::backup_size(&bytes).map_err(|e| e.to_string())?;
            memory.backup(backup)?;
            DataModelEditor::open(&bytes, &limits).map_err(|e| e.to_string())?
        };
        memory.part_freed(part.len());
        Ok((memory, editor))
    }

    /// Reserves what reading the stored `DataModel` of `part` bytes takes.
    pub fn new(pool: &'static Pool, part: u64) -> Result<Self, String> {
        let part = usize::try_from(part).unwrap_or(usize::MAX);
        let held = pool
            .reserve(Class::Io, part)
            .map_err(|e| format!("the stored DataModel needs memory {e}"))?;
        Ok(WriteMemory {
            pool,
            _writing: pool.enter_write(),
            held: Mutex::new(held),
            part,
            backup: 0,
            work: AtomicUsize::new(0),
            ahead: AtomicUsize::new(0),
            aside: None,
        })
    }

    /// Reserves what the stored backup of `bytes` takes, before it is decompressed.
    pub fn backup(&mut self, bytes: u64) -> Result<(), String> {
        self.backup = usize::try_from(bytes).unwrap_or(usize::MAX);
        self.grow(self.backup)
            .map_err(|e| format!("the decompressed DataModel needs memory {e}"))
    }

    /// The compressed part of `bytes` was freed.
    pub fn part_freed(&self, bytes: u64) {
        self.freed(usize::try_from(bytes).unwrap_or(0));
    }

    /// The new part is made: the files set aside for it give their room on the disk to the package.
    pub fn part_made(&self) {
        if let Some(aside) = &self.aside {
            aside.close();
        }
    }

    /// What is counted now, for [`WriteMemory::back_to`].
    pub fn counted(&self) -> usize {
        self.held.lock().unwrap_or_else(PoisonError::into_inner).bytes()
    }

    /// What was counted since `counted` was let go of: a try that failed, before another.
    pub fn back_to(&self, counted: usize) {
        self.held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .shrink_to(counted);
    }

    /// What to tell of the temporary file ([`SetAside::told`]).
    pub fn told(&self) -> Option<String> {
        self.aside.as_ref().and_then(|a| a.told())
    }

    fn freed(&self, bytes: usize) {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let left = held.bytes().saturating_sub(bytes);
        held.shrink_to(left);
    }

    /// Whether another table may load beside those loading: half of the limit is free.
    pub fn has_room(&self) -> bool {
        self.pool
            .limit()
            .is_none_or(|limit| self.pool.stats().used <= limit / 2)
    }

    fn grow(&self, bytes: usize) -> Result<(), bicraft_mem::Refused> {
        let since = std::time::Instant::now();
        loop {
            let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
            let made = held.grow(bytes, None, &mut |_| 0);
            drop(held);
            // (what was begun in the background before the write ends soon, and holds columns that can go once it has)
            let ends = self.pool.stats().class(Class::Background) > 0 && since.elapsed() < BACKGROUND_ENDS;
            if made.is_ok() || !ends {
                return made;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// Reserves the rows of a loaded table.
    pub fn table(&self, table: &str, rows: usize, cols: &Cols) -> Result<(), String> {
        if self.pool.limit().is_none() {
            return Ok(());
        }
        let bytes = held_bytes(cols);
        self.grow(bytes).map_err(|e| too_large(table, rows, bytes, &e))
    }

    /// What reading a table back from the stored data takes, counted before each column is.
    pub fn reading(&self) -> Reading {
        Reading {
            held: self.pool.empty(Class::Io),
        }
    }

    /// Reserves the values of a computed column.
    pub fn column(&self, table: &str, column: &str, values: &CodedColumn) -> Result<(), String> {
        if self.pool.limit().is_none() {
            return Ok(());
        }
        let bytes = values.heap_bytes();
        self.grow(bytes).map_err(|e| {
            format!(
                "column '{table}'[{column}] ({} rows) needs about {} of memory, {e}",
                values.len(),
                size_text(bytes)
            )
        })
    }

    /// Reserves a stored column that is written again beside what [`WriteMemory::encoding`]
    /// counted (`DataModelEditor::with_count`): its values, its files, and what encoding the largest of
    /// these columns takes.
    /// Before it is read, what its rows take meanwhile is.
    pub fn written_again(&self, table: &str, column: &str, values: Again<'_>) -> Result<(), String> {
        if self.pool.limit().is_none() {
            return Ok(());
        }
        let refused = |rows: usize, bytes: usize, e: bicraft_mem::Refused| {
            format!(
                "column '{table}'[{column}] ({rows} rows) is written again for a relationship and needs about \
                 {} of memory, {e}",
                size_text(bytes)
            )
        };
        let values = match values {
            Again::Rows(rows) => {
                let rows = usize::try_from(rows).unwrap_or(usize::MAX);
                let bytes = rows.saturating_mul(READ_ROW_BYTES);
                return self.grow(bytes).map_err(|e| refused(rows, bytes, e));
            }
            Again::Read(values) => values,
        };
        // (what was counted for reading it is given back)
        self.freed(values.len().saturating_mul(READ_ROW_BYTES));
        let work = work_bytes(values);
        let before = self.work.fetch_max(work, Ordering::Relaxed);
        let bytes = sum([
            values.heap_bytes(),
            encoded_bytes(values, values.len()),
            work.saturating_sub(before),
        ]
        .into_iter());
        self.grow(bytes).map_err(|e| refused(values.len(), bytes, e))
    }

    pub fn pool(&self) -> &'static Pool {
        self.pool
    }

    /// What stays in memory of files of `bytes` in all, made one after the other.
    fn staying(&self, bytes: usize, held: usize) -> usize {
        let aside = self.aside.as_ref().filter(|_| bytes > held);
        if aside.is_some_and(|a| a.works()) {
            held
        } else {
            bytes
        }
    }

    /// Refuses a new part of about `bytes` that would take the process past the memory of the machine or
    /// its container, whatever is reserved: what the allocator keeps of the memory freed is not counted, and
    /// the system would end the process.
    fn fits_in_fact(&self, bytes: usize) -> Result<(), String> {
        if !std::ptr::eq(self.pool, bicraft_mem::global()) {
            return Ok(());
        }
        bicraft_mem::fits_in_fact(bytes).map_err(|e| format!("the new DataModel does not fit in memory: {e}"))
    }

    /// Reserves what encoding the columns `cols` of table `t` of `model` takes beside them
    /// ([`WriteMemory::table`] has them counted). Refused, they are no longer counted.
    pub fn encoding_table<'m>(
        &'m self,
        model: &SemanticModel,
        t: &Table,
        cols: &Cols,
    ) -> Result<Encoding<'m>, String> {
        let rows = cols.first().map_or(0, |(_, c)| c.len());
        // what one column takes, for each of them
        let all = rows.saturating_mul(ENCODE_ROW_BYTES).saturating_mul(cols.len());
        let Some(limit) = self.pool.limit() else {
            // tables encoded at the same time share what one may use
            let used = self
                .ahead
                .fetch_add(all.min(ENCODE_AHEAD_BYTES), Ordering::Relaxed);
            return Ok(Encoding {
                memory: self,
                held: 0,
                reserved: 0,
                ahead: all.min(ENCODE_AHEAD_BYTES),
                room: ENCODE_AHEAD_BYTES.saturating_sub(used),
            });
        };
        let held = held_bytes(cols);
        let gone = |name: &str, c: &CodedColumn| match asked_again(model, t, name) {
            true => 0,
            false => c.heap_bytes(),
        };
        let files = sum(cols.iter().map(|(_, c)| encoded_bytes(c, c.len())));
        let staying = self.staying(files, HELD_FILES);
        let least = if staying < files {
            // each column in its turn, those of the most values first, beside the rows of the others: its
            // files, then nothing of it
            let mut turns: Vec<_> = cols.iter().collect();
            turns.sort_by_key(|(_, c)| {
                std::cmp::Reverse((c.pool().map(|p| p.text_bytes()), c.distinct_len()))
            });
            let (mut before, mut most) = (0usize, 0usize);
            for (name, c) in turns {
                let turn = turn_bytes(c, is_related(model, &t.name, name));
                most = most.max(turn.saturating_sub(before));
                before = before.saturating_add(gone(name, c));
            }
            staying.saturating_add(most)
        } else {
            let beside = cols
                .iter()
                .map(|(name, c)| encoded_bytes(c, c.len()).saturating_sub(gone(name, c)));
            let one = cols.iter().map(|(_, c)| work_bytes(c)).max().unwrap_or(0);
            sum(beside).saturating_add(one)
        };
        self.grow(least).map_err(|e| {
            self.freed(held);
            format!(
                "encoding table '{}' ({rows} rows) needs about {} more memory, {e}",
                t.name,
                size_text(least)
            )
        })?;
        // more columns at once in a quarter of what is left
        let left = limit.saturating_sub(self.pool.stats().used) / 4;
        let more = left.min(ENCODE_AHEAD_BYTES).min(all);
        let more = if self.grow(more).is_ok() { more } else { 0 };
        Ok(Encoding {
            memory: self,
            held,
            reserved: least.saturating_add(more),
            ahead: 0,
            room: rows.saturating_mul(ENCODE_ROW_BYTES).saturating_add(more),
        })
    }

    /// Reserves what encoding `data` and putting the new part together take beside what is held;
    /// returns the bytes the columns encoded at once may use
    /// (`DataModelEditor::with_encoding_room`). `early`: the tables encoded already
    /// ([`WriteMemory::encoding_table`]). `replaced`: the tables whose stored rows go.
    pub fn encoding(
        &self,
        data: &StructuralData,
        early: &[EncodedTable],
        model: &SemanticModel,
        editor: &DataModelEditor<'_>,
        replaced: &[String],
    ) -> Result<usize, String> {
        let Some(limit) = self.pool.limit() else {
            return Ok(ENCODE_AHEAD_BYTES);
        };
        if data.tables.is_empty() && data.columns.is_empty() && data.replaced_columns.is_empty() {
            // the metadata alone: compressed, beside the stored backup when it is held
            let new = self.part.saturating_add(self.part / 16);
            let new = self.staying(new, part_held(self.pool));
            return match self.grow(new) {
                Ok(()) => Ok(0),
                Err(e) => Err(format!("the new DataModel needs about {}, {e}", size_text(new))),
            };
        }
        // the columns still to encode: values may be there for those encoded, which ask for them again
        let left = || {
            data.tables.iter().flat_map(|t| {
                let done = early.iter().find(|e| e.name().eq_ignore_ascii_case(&t.name));
                let left = move |name: &str| !done.is_some_and(|e| e.has(name));
                t.columns
                    .iter()
                    .filter(move |c| left(&c.name))
                    .map(move |c| (t, c))
            })
        };
        let columns = || {
            left().map(|(_, c)| &c.values).chain(
                data.columns
                    .iter()
                    .chain(&data.replaced_columns)
                    .map(|c| &c.values),
            )
        };
        // the files are let go of as they are written: the large ones make room for the new part, which
        // grows as they go, beside the one being written; the others stay with the allocator
        let sizes = || early.iter().flat_map(EncodedTable::file_sizes);
        let largest = sizes().filter(|(_, n)| *n >= GIVEN_BACK).map(|(_, n)| n).max();
        let largest = largest.unwrap_or(0);
        let small = sum(sizes().filter(|(_, n)| *n < GIVEN_BACK).map(|(n, _)| n));
        let early = sum(early.iter().map(EncodedTable::heap_bytes));
        let mut growth = 0usize;
        let encoded = sum(columns().map(|c| encoded_bytes(c, c.len())));
        // the files that come beside the rows: those of a column whose rows go once it is encoded take
        // their place
        let beside = left().map(|(t, c)| {
            let of = model.tables.iter().find(|m| m.name == t.name);
            let kept = of.is_none_or(|m| asked_again(model, m, &c.name));
            let gone = if kept { 0 } else { c.values.heap_bytes() };
            encoded_bytes(&c.values, c.values.len()).saturating_sub(gone)
        });
        let of_kept = data.columns.iter().chain(&data.replaced_columns);
        let of_kept = of_kept.map(|c| encoded_bytes(&c.values, c.values.len()));
        let beside = sum(beside).saturating_add(sum(of_kept));
        let rows = sum(columns().map(CodedColumn::heap_bytes));
        // (the large files go to the disk as each is made)
        let staying = self.staying(encoded, HELD_FILES);
        let set_aside = staying < encoded;
        let (encoded, beside) = (staying, beside.min(staying));
        // one column at a time at least, with the copies of its distinct values
        let one = match set_aside {
            true => {
                let of_tables = left().map(|(t, c)| (t.name.as_str(), c.name.as_str(), &c.values));
                let alone = data.columns.iter().chain(&data.replaced_columns);
                let alone = alone.map(|c| (c.table.as_str(), c.column.as_str(), &c.values));
                let turn = |(t, c, values)| turn_bytes(values, is_related(model, t, c));
                of_tables.chain(alone).map(turn).max()
            }
            false => columns().map(work_bytes).max(),
        };
        let one = one.unwrap_or(0);
        let together = if editor.holds_backup() {
            // the backup is put together beside the stored one and the new files, the rows freed
            self.backup
                .saturating_add(encoded)
                .saturating_add(early)
                .saturating_mul(2)
                .saturating_sub(self.backup.saturating_add(rows).saturating_add(early))
        } else {
            // the new part, the rows freed: what stays of the stored one, as compressed as it is, and the
            // files, as much as the stored ones are
            let stays = editor.bytes_beside(replaced) as f64 / editor.backup_len().max(1) as f64;
            let part = (self.part as f64 * stays) as usize;
            let backup = editor.backup_len();
            let compressed = match backup >= TELLING_BACKUP {
                true => self.part as f64 / backup as f64,
                false => COMPRESSED,
            };
            let new = (encoded.saturating_add(small) as f64 * compressed.min(1.0)) as usize;
            growth = self.staying(new.saturating_add(part), part_held(self.pool));
            growth = growth.saturating_add(largest);
            encoded.saturating_add(growth).saturating_sub(rows)
        };
        let least = beside.saturating_add(one).max(together);
        self.grow(least).map_err(|e| {
            format!(
                "writing the rows needs about {} more memory, {e}",
                size_text(least)
            )
        })?;
        self.fits_in_fact(growth)?;
        // more columns at once in a quarter of what is left
        let left = limit.saturating_sub(self.pool.stats().used) / 4;
        let more = left.min(ENCODE_AHEAD_BYTES);
        let more = if self.grow(more).is_ok() { more } else { 0 };
        let rows = columns().map(CodedColumn::len).max().unwrap_or(0);
        Ok(rows.saturating_mul(ENCODE_ROW_BYTES).saturating_add(more))
    }
}

/// The memory reserved while a table is encoded ([`WriteMemory::encoding_table`]), given back when it is
/// dropped.
pub(crate) struct Encoding<'m> {
    memory: &'m WriteMemory,
    /// Bytes of the rows, as they were counted.
    held: usize,
    reserved: usize,
    ahead: usize,
    room: usize,
}

impl Encoding<'_> {
    /// The bytes the columns encoded at once may use (`DataModelEditor::encode_table`).
    pub fn room(&self) -> usize {
        self.room
    }

    /// The table is encoded: `left` and `encoded` are what it now holds.
    pub fn done(mut self, left: &Cols, encoded: &EncodedTable) -> Result<(), String> {
        if self.memory.pool.limit().is_none() {
            return Ok(());
        }
        let now = held_bytes(left).saturating_add(encoded.heap_bytes());
        match now.checked_sub(self.held) {
            None => self.memory.freed(self.held - now),
            // (part of what was reserved stays)
            Some(more) => {
                // files that no disk took, more of them than there was room for
                let over = more.saturating_sub(self.reserved);
                self.memory.grow(over).map_err(|e| {
                    let name = encoded.name();
                    format!("the new files of table '{name}' fit neither in memory nor on the disk: {e}")
                })?;
                self.reserved = self.reserved.saturating_sub(more);
            }
        }
        Ok(())
    }
}

impl Drop for Encoding<'_> {
    fn drop(&mut self) {
        self.memory.freed(self.reserved);
        self.memory.ahead.fetch_sub(self.ahead, Ordering::Relaxed);
    }
}

/// A column whose rows are read: what it holds, and those of its rows that have their code.
pub(crate) trait Held {
    fn bytes(&self) -> usize;
    fn numbered(&self) -> &CodedColumn;
}

impl Held for CodedColumn {
    fn bytes(&self) -> usize {
        self.heap_bytes()
    }

    fn numbered(&self) -> &CodedColumn {
        self
    }
}

impl Held for GrowingColumn {
    fn bytes(&self) -> usize {
        self.heap_bytes()
    }

    fn numbered(&self) -> &CodedColumn {
        self.numbered()
    }
}

impl Held for JoinedColumn {
    fn bytes(&self) -> usize {
        self.heap_bytes()
    }

    fn numbered(&self) -> &CodedColumn {
        self.joined()
    }
}

/// The rows of one table while they are read, reserved as they come and given back when it is
/// dropped ([`WriteMemory::table`] then counts the whole table).
pub(crate) struct Loading {
    pool: &'static Pool,
    held: Reservation,
    /// The rows from which the bytes are counted again.
    next: usize,
    /// The rows are to be written, beside what they take here.
    written: bool,
}

impl Loading {
    pub fn new(pool: &'static Pool) -> Self {
        Loading {
            pool,
            held: pool.empty(Class::Io),
            next: 0,
            written: true,
        }
    }

    /// The memory limit they are held against.
    pub fn pool(&self) -> &'static Pool {
        self.pool
    }

    /// The rows are held to answer questions, not written.
    pub fn to_be_asked(pool: &'static Pool) -> Self {
        Loading {
            written: false,
            ..Self::new(pool)
        }
    }

    /// `cols`, all there is to count here, are held: columns of the same rows come one after the other.
    pub fn holds(&mut self, cols: &Cols) -> Result<(), String> {
        if self.pool.limit().is_none() {
            return Ok(());
        }
        let bytes = held_bytes(cols);
        let more = bytes.saturating_sub(self.held.bytes());
        self.held
            .grow(more, None, &mut |_| 0)
            .map_err(|e| format!("its rows need about {} of memory, {e}", size_text(bytes)))
    }

    /// `cols` now holds `rows` rows, `read` telling how much of the source they come
    /// from. Refused as soon as the rows still to come cannot fit, not when memory is short.
    pub fn grown<C: Held>(
        &mut self,
        rows: usize,
        cols: &[(String, C)],
        read: Option<(u64, u64)>,
    ) -> Result<(), String> {
        let Some(limit) = self.pool.limit() else {
            return Ok(());
        };
        if rows < self.next {
            return Ok(());
        }
        self.next = rows.saturating_add(rows / 8).saturating_add(1);
        let bytes = sum(cols.iter().map(|(_, c)| c.bytes()));
        let more = bytes.saturating_sub(self.held.bytes());
        self.held.grow(more, None, &mut |_| 0).map_err(|e| {
            format!(
                "its first {rows} rows need about {} of memory, {e}",
                size_text(bytes)
            )
        })?;
        // the codes of the rows to come, in as many bits as now, with no more distinct values than now: the
        // least the table can take
        let Some((done, total)) = read.filter(|(done, total)| *done > 0 && *done >= total / ESTIMATE_FROM)
        else {
            return Ok(());
        };
        let all = (rows as f64 * total as f64 / done as f64) as usize;
        let least = sum(cols.iter().map(|(_, c)| {
            let c = c.numbered();
            let codes = c.codes().bytes() as f64 * total as f64 / done as f64;
            (codes as usize).saturating_add(c.values_bytes())
        }));
        // (its files, or what stays of them in memory when the others are set aside)
        let files = match self.written {
            true => sum(cols.iter().map(|(_, c)| encoded_bytes(c.numbered(), all))),
            false => 0,
        };
        let least = least.saturating_add(files.min(HELD_FILES));
        // (what sessions keep gives way as the rows come)
        let now = self.pool.stats();
        let stays = now.used.saturating_sub(now.class(Class::Kept));
        let others = stays.saturating_sub(self.held.bytes());
        if least > limit.saturating_sub(others) {
            return Err(format!(
                "its rows, about {all}, need at least {} of memory, {} more than is left, over the memory limit of {} \
                 ({} already reserved; BICRAFT_MEMORY_LIMIT)",
                size_text(least),
                size_text(least.saturating_sub(limit.saturating_sub(others))),
                size_text(limit),
                size_text(others)
            ));
        }
        Ok(())
    }
}

fn too_large(table: &str, rows: usize, bytes: usize, e: &bicraft_mem::Refused) -> String {
    format!(
        "table '{table}' ({rows} rows) needs about {} of memory, {e}",
        size_text(bytes)
    )
}

fn sum(bytes: impl Iterator<Item = usize>) -> usize {
    bytes.fold(0, usize::saturating_add)
}

/// Bytes loaded columns hold: codes, distinct values and their texts.
fn held_bytes(cols: &Cols) -> usize {
    sum(cols.iter().map(|(_, c)| c.heap_bytes()))
}

/// Bytes of the files of `rows` rows of a column, about: packed ids, dictionary and hierarchy, with the
/// ids of its values kept beside them.
fn encoded_bytes(c: &CodedColumn, rows: usize) -> usize {
    let distinct = c.distinct_len();
    let bits = usize::BITS.saturating_sub(distinct.leading_zeros()) as usize;
    (rows / 8)
        .saturating_mul(bits)
        .saturating_add(distinct.saturating_mul(24))
        .saturating_add(c.text_bytes())
}

/// Bytes held while a column is encoded and read back beside its files: its segments again, the rows of
/// one of them a thread, and for each distinct value its copy, its id and its place in the order, with
/// the start of a text's sort key.
fn work_bytes(c: &CodedColumn) -> usize {
    const SEGMENT_ROWS: usize = 1 << 20;
    let threads = bicraft_env::threads::processors();
    let rows = c.len().min(threads.saturating_mul(SEGMENT_ROWS));
    let text = c.text_bytes();
    // (texts left where they were read are compared there, not copied)
    let copied = if c.pool().is_some() { 0 } else { text };
    encoded_bytes(c, c.len())
        .saturating_sub(text)
        .saturating_add(rows.saturating_mul(ENCODE_ROW_BYTES))
        .saturating_add(c.distinct_len().saturating_mul(64))
        .saturating_add(copied)
        .saturating_add(text.saturating_mul(4).min(256 << 20))
}

/// Bytes held while a column is encoded, read back and sorted, its files set aside as each is made: what it holds of its
/// rows is counted already. Measured on columns of 30 million values: 19 bytes a text, 21 to 26 a number. `related`:
/// an end of a relationship, whose index is made of its values: a hash and a place and a half for each key looked for,
/// and the index.
fn turn_bytes(c: &CodedColumn, related: bool) -> usize {
    const SEGMENT_ROWS: usize = 1 << 20;
    /// The pages of texts written together.
    const PAGES: usize = 160 << 20;
    let threads = bicraft_env::threads::processors();
    let rows = c.len().min(threads.saturating_mul(SEGMENT_ROWS));
    let distinct = c.distinct_len();
    let bits = usize::BITS.saturating_sub(distinct.leading_zeros()) as usize;
    let (each, copied) = match c.pool() {
        Some(_) => (22, 0),
        // (texts held as cells are copied next to one another)
        None => (28, c.text_bytes()),
    };
    let sought = if related { 16 } else { 0 };
    (c.len() / 8)
        .saturating_mul(bits)
        .saturating_add(rows.saturating_mul(ENCODE_ROW_BYTES))
        .saturating_add(distinct.saturating_mul(each + sought))
        .saturating_add(copied)
        .saturating_add(c.text_bytes().saturating_mul(8).min(PAGES))
}

#[cfg(test)]
mod tests {
    use bicraft_vertipaq::CellValue;

    use super::*;

    fn pool(limit: usize) -> &'static Pool {
        let p: &'static Pool = Box::leak(Box::new(Pool::new()));
        p.set_limit(Some(limit));
        p
    }

    fn cols(rows: usize) -> Cols {
        let values = (0..rows).map(|i| CellValue::Int((i % 10) as i64)).collect();
        vec![("n".into(), CodedColumn::from_values(values).unwrap())]
    }

    #[test]
    fn a_table_that_cannot_fit_is_refused_from_its_first_rows() {
        let first = cols(100_000);
        let p = pool(held_bytes(&first) * 4);
        let mut l = Loading::new(p);
        // a tenth of the file read: ten times these rows do not fit, though these do
        let e = l.grown(100_000, &first, Some((10, 100))).unwrap_err();
        assert!(e.contains("about 1000000,"), "{e}");
        assert!(e.contains("memory limit"), "{e}");
        // most of it read, or a source that does not say: they go on
        for read in [Some((90, 100)), Some((1, 100)), None] {
            Loading::new(p).grown(100_000, &first, read).unwrap();
        }
        drop(l);
        assert_eq!(p.stats().used, 0);
    }

    /// What a session keeps gives way to rows that fit without it: a refresh was refused for the questions asked before it.
    #[test]
    fn rows_that_fit_without_what_a_session_keeps_are_loaded() {
        let first = cols(100_000);
        let least = |kept: Class| {
            let p = pool(held_bytes(&first) * 8);
            let _held = p.reserve(kept, held_bytes(&first) * 3).unwrap();
            // (a third of the file read: the whole takes more than five times these rows)
            Loading::new(p).grown(100_000, &first, Some((35, 100)))
        };
        assert!(least(Class::Kept).is_ok());
        assert!(least(Class::Io).is_err(), "what a write holds does not");
    }

    #[test]
    fn rows_are_counted_as_they_load() {
        let some = cols(100_000);
        let p = pool(held_bytes(&some) - 1);
        let e = Loading::new(p).grown(100_000, &some, None).unwrap_err();
        assert!(e.contains("first 100000 rows"), "{e}");
        assert_eq!(p.stats().used, 0);
    }

    /// A save that lacks room waits for what was begun in the background before it, which nothing begins again until it is
    /// written: whether it was refused depended on what the session had begun on its columns.
    #[test]
    fn a_write_waits_for_what_works_in_the_background() {
        let p = pool(1_000);
        let begun = p.reserve(Class::Background, 600).unwrap();
        let memory = WriteMemory::new(p, 100).unwrap();
        assert!(p.is_writing());
        let ends = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            drop(begun);
        });
        assert!(memory.grow(800).is_ok());
        ends.join().unwrap();
        drop(memory);
        assert!(!p.is_writing());
    }
}
