//! The columns of a Parquet file shared out to threads, for `fastparquet.rs` (`docs/formats/parquet.md`,
//! *Large files*).
//!
//! Role: schedule parquet (fast-path)
//!
//! A row group of a few bytes is one piece of work, and so is one of more while there are enough of them
//! for every thread. The columns of a larger one are read each by a
//! thread; its rows are then cut where pages start ([`bicraft_parquet::cuts`]), and each range of each
//! column is decoded and converted by whatever thread is free, so one long column of texts keeps no
//! core waiting. Work of the earliest row group goes first. The next row group is begun when no work is
//! left on those before it, while few enough bytes are held; the ranges are handed over in the file's
//! order, on the thread that called.

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use bicraft_parquet::{Budget, ColumnChunk, ColumnValues, FileSource, Reader};

use crate::{Error, Values};

/// The bytes of a row group, once decompressed, under which one thread reads it whole (few in tests, so
/// that small files are shared out).
const SMALL: u64 = if cfg!(test) { 1 << 10 } else { 1 << 20 };
/// The same while every thread has a row group to read: one read whole costs no waiting for the columns
/// of others.
const WHOLE: u64 = if cfg!(test) { 1 << 11 } else { 8 << 20 };
/// The bytes and the rows worth a range of their own.
const RANGE_BYTES: u64 = if cfg!(test) { 1 << 9 } else { 2 << 20 };
const RANGE_ROWS: usize = if cfg!(test) { 40 } else { 1 << 15 };
/// The columns still to be read for each thread from which those of a row group are not cut: a page is then decoded once, and a dictionary
/// serves all of its rows. The last row group is cut whatever there is: nothing is left to read beside it.
const EACH_COLUMNS: usize = 4;
/// The bytes of the texts of a row group read whole, at most: past them, the table that tells them apart leaves the processor's cache.
const NEAR_BYTES: u64 = 2 << 20;
/// The rows of a range when there are enough for the threads.
const NEAR_ROWS: usize = 1 << 17;
/// The bytes of the row groups held at once, beside the two that always may be (few in tests, so that the threads wait
/// for the rows to be taken).
const HELD: u64 = if cfg!(test) { 1 << 14 } else { 64 << 20 };

/// Why a file is not loaded here.
#[derive(Debug)]
pub(super) enum Stop {
    /// A value or a file the evaluator reports: it runs the query.
    Evaluator,
    /// A limit.
    Failed(Error),
}

/// A column's loaded values, and how many were error values loaded as blanks.
pub(super) type Column = Result<(Values, usize), Stop>;

/// What the threads make of a file's columns.
pub(super) struct Work<'a, B> {
    pub(super) reader: &'a Reader<FileSource>,
    pub(super) path: &'a Path,
    pub(super) threads: usize,
    /// The text bytes the file may hold when its rows are all kept, else those of each row group.
    pub(super) budget: &'a (dyn Fn() -> Budget + Sync),
    /// Columns of numbers may be given by their codes.
    pub(super) coded: bool,
    /// Converts values of the column at a place.
    pub(super) convert: &'a (dyn Fn(usize, ColumnValues) -> Column + Sync),
    /// Puts the columns of some rows together.
    pub(super) finish: &'a (dyn Fn(Vec<Values>) -> Result<B, Error> + Sync),
}

/// Rows ready to be taken: how many, what [`Work::finish`] made of them, and each column's errors.
pub(super) type Rows<B> = (usize, B, Vec<usize>);

/// One piece of work.
enum Task {
    /// Every column of a row group.
    Whole { group: usize },
    /// A column of a row group, to be read.
    Open { group: usize, column: usize },
    /// A range of the rows of a column that was.
    Range {
        group: usize,
        range: usize,
        column: usize,
        rows: std::ops::Range<usize>,
        chunk: Arc<ColumnChunk>,
    },
}

/// The columns of a range of rows while they are made.
struct Range<B> {
    rows: usize,
    columns: Vec<Option<Values>>,
    errors: Vec<usize>,
    /// The columns still to come.
    left: usize,
    /// The first column that stops the load, and why.
    stop: Option<(usize, Stop)>,
    made: Option<Rows<B>>,
}

/// A row group being read.
struct Group<B> {
    budget: Budget,
    bytes: u64,
    /// The columns read, until their last range is decoded.
    chunks: Vec<Option<Arc<ColumnChunk>>>,
    /// The columns still to be read.
    unread: usize,
    stop: Option<(usize, Stop)>,
    /// Its ranges in the order of the rows, once they are known, and how many were taken.
    ranges: Option<Vec<Range<B>>>,
    taken: usize,
}

struct State<B> {
    /// By row group, range (the columns to read first) and rank: the first is done first.
    tasks: BTreeMap<(usize, usize, usize), Task>,
    groups: BTreeMap<usize, Group<B>>,
    /// The first row group not begun.
    next: usize,
    held: u64,
    /// The threads are to end.
    over: bool,
}

struct Shared<'a, B> {
    work: &'a Work<'a, B>,
    state: Mutex<State<B>>,
    /// Told when there is work, or none any more.
    tasks: Condvar,
    /// Told when a range is made.
    made: Condvar,
}

/// Decodes and converts every row group, `take` being given the rows in the file's order until it says
/// not to go on (`false`).
pub(super) fn each<B: Send>(work: &Work<'_, B>, mut take: impl FnMut(Rows<B>) -> bool) -> Result<(), Stop> {
    let shared = Shared {
        work,
        state: Mutex::new(State {
            tasks: BTreeMap::new(),
            groups: BTreeMap::new(),
            next: 0,
            held: 0,
            over: false,
        }),
        tasks: Condvar::new(),
        made: Condvar::new(),
    };
    let shared = &shared;
    std::thread::scope(|scope| {
        // on every way out, `take` panicking too: the scope waits for the threads
        let _ends = Ends(shared);
        let mut done = Ok(());
        for _ in 0..work.threads.max(1) {
            let thread = std::thread::Builder::new().name("bicraft-parquet".into());
            // (a file that is no longer there is the evaluator's to report)
            let started = FileSource::open(work.path)
                .map_err(|_| Stop::Evaluator)
                .and_then(|src| {
                    let started = bicraft_env::threads::let_go_in(scope, thread, move || shared.run(src));
                    started.map_err(|_| {
                        Stop::Failed(Error::LimitExceeded(
                            "a thread to read the Parquet file could not be started".into(),
                        ))
                    })
                });
            if let Err(stop) = started {
                done = Err(stop);
                break;
            }
        }
        if done.is_ok() {
            done = shared.hand_over(&mut take);
        }
        done
    })
}

/// Tells the threads that there is no work any more once dropped.
struct Ends<'s, 'a, B: Send>(&'s Shared<'a, B>);

impl<B: Send> Drop for Ends<'_, '_, B> {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.over = true;
        state.tasks.clear();
        drop(state);
        self.0.tasks.notify_all();
    }
}

impl<B> Group<B> {
    fn stopped(&mut self, column: usize, stop: Stop) {
        if self.stop.as_ref().is_none_or(|(first, _)| column < *first) {
            self.stop = Some((column, stop));
        }
    }
}

impl<B: Send> Shared<'_, B> {
    fn lock(&self) -> MutexGuard<'_, State<B>> {
        // what a panicking thread leaves is whole: each change is made under one lock
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Gives `take` the ranges in the file's order.
    fn hand_over(&self, take: &mut impl FnMut(Rows<B>) -> bool) -> Result<(), Stop> {
        let mut state = self.lock();
        for group in 0..self.work.reader.groups().len() {
            loop {
                if let Some(g) = state.groups.get_mut(&group) {
                    if g.unread == 0
                        && let Some((_, stop)) = g.stop.take()
                    {
                        return Err(stop);
                    }
                    let at = g.taken;
                    if let Some(range) = g.ranges.as_mut().map(|r| r.get_mut(at)) {
                        let Some(range) = range else { break };
                        if range.left == 0
                            && let Some((_, stop)) = range.stop.take()
                        {
                            return Err(stop);
                        }
                        if let Some(rows) = range.made.take() {
                            g.taken = g.taken.saturating_add(1);
                            drop(state);
                            if !take(rows) {
                                return Ok(());
                            }
                            state = self.lock();
                            continue;
                        }
                    }
                }
                state = self.made.wait(state).unwrap_or_else(PoisonError::into_inner);
            }
            if let Some(g) = state.groups.remove(&group) {
                state.held = state.held.saturating_sub(g.bytes);
            }
            self.tasks.notify_all();
        }
        Ok(())
    }

    /// A thread's work, until none is left.
    fn run(&self, mut src: FileSource) {
        while let Some(task) = self.next() {
            let of = match &task {
                Task::Whole { group } => (*group, None, 0),
                Task::Open { group, column } => (*group, None, *column),
                Task::Range {
                    group, range, column, ..
                } => (*group, Some(*range), *column),
            };
            if catch_unwind(AssertUnwindSafe(|| self.make(task, &mut src))).is_err() {
                // a panic leaves the query to the evaluator
                let (group, range, column) = of;
                match range {
                    Some(range) => self.converted((group, range, column), Err(Stop::Evaluator)),
                    None => self.stopped(group, column),
                }
            }
        }
    }

    /// The next piece of work; `None` when there is none any more.
    fn next(&self) -> Option<Task> {
        let mut state = self.lock();
        loop {
            if state.over {
                return None;
            }
            if let Some((_, task)) = state.tasks.pop_first() {
                return Some(task);
            }
            if state.next >= self.work.reader.groups().len() {
                // no group is left to begin; one being read may still be cut
                if state.groups.values().all(|g| g.unread == 0) {
                    return None;
                }
            } else {
                let group = state.next;
                let bytes = self.bytes(group);
                if state.groups.len() < 2 || state.held.saturating_add(bytes) <= HELD {
                    self.begin(&mut state, group, bytes);
                    continue;
                }
            }
            state = self.tasks.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// The bytes a row group takes once decoded, about, whatever the file says of it.
    fn bytes(&self, group: usize) -> u64 {
        let rows = self.work.reader.groups().get(group).copied().unwrap_or(0) as u64;
        let codes = rows.saturating_mul(4).saturating_mul(self.columns() as u64);
        self.work.reader.group_size(group).max(codes)
    }

    fn columns(&self) -> usize {
        self.work.reader.width()
    }

    fn begin(&self, state: &mut State<B>, group: usize, bytes: u64) {
        state.next = state.next.saturating_add(1);
        state.held = state.held.saturating_add(bytes);
        let columns = self.columns();
        // this row group and those after it
        let left = self.work.reader.groups().len().saturating_sub(group);
        let each = left >= self.work.threads.saturating_mul(2) && bytes < WHOLE;
        let whole = columns == 0 || bytes < SMALL || each;
        state.groups.insert(
            group,
            Group {
                budget: (self.work.budget)(),
                bytes,
                chunks: Vec::new(),
                unread: if whole { 1 } else { columns },
                stop: None,
                ranges: None,
                taken: 0,
            },
        );
        if whole {
            state.tasks.insert((group, 0, 0), Task::Whole { group });
            return;
        }
        // the largest columns first, so that they end together
        let mut order: Vec<usize> = (0..columns).collect();
        order.sort_by_key(|c| std::cmp::Reverse(self.work.reader.column_size(group, *c)));
        for (rank, column) in order.into_iter().enumerate() {
            state.tasks.insert((group, 0, rank), Task::Open { group, column });
        }
        self.tasks.notify_all();
    }

    fn budget(&self, group: usize) -> Budget {
        let state = self.lock();
        let budget = state.groups.get(&group).map(|g| g.budget.share());
        budget.unwrap_or_else(|| Budget::new(0, 0))
    }

    fn make(&self, task: Task, src: &mut FileSource) {
        let reader = self.work.reader;
        match task {
            Task::Whole { group } => {
                let made = self.whole(group, src);
                let mut state = self.lock();
                if let Some(g) = state.groups.get_mut(&group) {
                    g.unread = 0;
                    match made {
                        Ok(rows) => {
                            g.ranges = Some(vec![Range {
                                rows: rows.0,
                                columns: Vec::new(),
                                errors: Vec::new(),
                                left: 0,
                                stop: None,
                                made: Some(rows),
                            }]);
                        }
                        Err(stop) => g.stopped(0, stop),
                    }
                }
                drop(state);
                self.made.notify_one();
                self.tasks.notify_all();
            }
            Task::Open { group, column } => {
                let mut budget = self.budget(group);
                let read = reader.check_group(group);
                let read = read.and_then(|()| reader.open_column(src, group, column, &mut budget));
                self.opened(group, column, read.map_err(stop_of));
            }
            Task::Range {
                group,
                range,
                column,
                rows,
                chunk,
            } => {
                let mut budget = self.budget(group);
                let values = reader.read_piece(src, &chunk, rows, self.work.coded, &mut budget);
                // the last range to be decoded gives the memory of the column back
                if let Some(chunk) = Arc::into_inner(chunk) {
                    reader.close_column(chunk);
                }
                let column_values = values.map_err(stop_of);
                let values = column_values.and_then(|values| (self.work.convert)(column, values));
                self.converted((group, range, column), values);
            }
        }
    }

    /// A row group read by one thread.
    fn whole(&self, group: usize, src: &mut FileSource) -> Result<Rows<B>, Stop> {
        let reader = self.work.reader;
        let rows = reader.groups().get(group).copied().unwrap_or(0);
        reader.check_group(group).map_err(stop_of)?;
        let mut budget = self.budget(group);
        let mut columns = Vec::with_capacity(self.columns());
        let mut errors = Vec::with_capacity(self.columns());
        for column in 0..self.columns() {
            let chunk = reader.open_column(src, group, column, &mut budget);
            let chunk = chunk.map_err(stop_of)?;
            let values = reader.read_piece(src, &chunk, 0..rows, self.work.coded, &mut budget);
            reader.close_column(chunk);
            let (values, erred) = (self.work.convert)(column, values.map_err(stop_of)?)?;
            columns.push(values);
            errors.push(erred);
        }
        let made = (self.work.finish)(columns).map_err(Stop::Failed)?;
        Ok((rows, made, errors))
    }

    fn stopped(&self, group: usize, column: usize) {
        let mut state = self.lock();
        if let Some(g) = state.groups.get_mut(&group) {
            g.unread = 0;
            g.stopped(column, Stop::Evaluator);
        }
        drop(state);
        self.made.notify_one();
        self.tasks.notify_all();
    }

    /// A column of a row group was read: with the last one, its rows are cut.
    fn opened(&self, group: usize, column: usize, read: Result<ColumnChunk, Stop>) {
        let columns = self.columns();
        let rows = self.work.reader.groups().get(group).copied().unwrap_or(0);
        let mut state = self.lock();
        let Some(g) = state.groups.get_mut(&group) else {
            return;
        };
        g.unread = g.unread.saturating_sub(1);
        g.chunks.resize_with(columns, || None);
        match read {
            Ok(chunk) => {
                if let Some(slot) = g.chunks.get_mut(column) {
                    *slot = Some(Arc::new(chunk));
                }
            }
            Err(stop) => g.stopped(column, stop),
        }
        if g.unread > 0 {
            return;
        }
        if g.stop.is_none() {
            let chunks: Vec<Arc<ColumnChunk>> = std::mem::take(&mut g.chunks).into_iter().flatten().collect();
            let bytes = usize::try_from(g.bytes / RANGE_BYTES).unwrap_or(usize::MAX);
            // two ranges for each thread, or more so that what is made of one stays near the processor
            let parts = (self.work.threads.saturating_mul(2)).max(rows / NEAR_ROWS);
            let parts = parts.min(rows / RANGE_ROWS).min(bytes);
            // (this row group and those after it)
            let left = self.work.reader.groups().len().saturating_sub(group);
            let kinds = self.work.reader.columns();
            let sizes = kinds.iter().enumerate().map(|(c, (_, kind))| {
                let text = matches!(kind, bicraft_parquet::ColumnType::Text);
                (self.work.reader.column_size(group, c), text)
            });
            let enough = keeps_threads_busy(sizes, g.bytes, left, self.work.threads);
            let parts = if enough { 1 } else { parts };
            let held: Vec<&ColumnChunk> = chunks.iter().map(|c| &**c).collect();
            let cuts = bicraft_parquet::cuts(&held, rows, parts);
            let ranges: Vec<std::ops::Range<usize>> = cuts
                .windows(2)
                .filter_map(|w| Some(*w.first()?..*w.last()?))
                .collect();
            let empty = |rows: &std::ops::Range<usize>| Range {
                rows: rows.len(),
                columns: (0..columns).map(|_| None).collect(),
                errors: vec![0; columns],
                left: columns,
                stop: None,
                made: None,
            };
            g.ranges = Some(ranges.iter().map(empty).collect());
            let mut order: Vec<usize> = (0..columns).collect();
            order.sort_by_key(|c| std::cmp::Reverse(self.work.reader.column_size(group, *c)));
            for (range, rows) in ranges.iter().enumerate() {
                for (rank, &column) in order.iter().enumerate() {
                    let Some(chunk) = chunks.get(column) else { continue };
                    let task = Task::Range {
                        group,
                        range,
                        column,
                        rows: rows.clone(),
                        chunk: Arc::clone(chunk),
                    };
                    state.tasks.insert((group, range.saturating_add(1), rank), task);
                }
            }
        }
        drop(state);
        self.made.notify_one();
        self.tasks.notify_all();
    }

    /// The values of a column in a range: with the last one, the range is put together.
    fn converted(&self, (group, range, column): (usize, usize, usize), values: Column) {
        let mut state = self.lock();
        let ranges = state.groups.get_mut(&group).and_then(|g| g.ranges.as_mut());
        let Some(r) = ranges.and_then(|r| r.get_mut(range)) else {
            return;
        };
        match values {
            Ok((values, erred)) => {
                if let (Some(slot), Some(errors)) = (r.columns.get_mut(column), r.errors.get_mut(column)) {
                    (*slot, *errors) = (Some(values), erred);
                }
            }
            Err(stop) => {
                if r.stop.as_ref().is_none_or(|(first, _)| column < *first) {
                    r.stop = Some((column, stop));
                }
            }
        }
        r.left = r.left.saturating_sub(1);
        if r.left > 0 {
            return;
        }
        if r.stop.is_none() {
            let columns = std::mem::take(&mut r.columns).into_iter().flatten().collect();
            let (rows, errors) = (r.rows, std::mem::take(&mut r.errors));
            drop(state);
            let finish = || (self.work.finish)(columns);
            let made = catch_unwind(AssertUnwindSafe(finish));
            state = self.lock();
            let ranges = state.groups.get_mut(&group).and_then(|g| g.ranges.as_mut());
            if let Some(r) = ranges.and_then(|r| r.get_mut(range)) {
                match made {
                    Ok(Ok(made)) => r.made = Some((rows, made, errors)),
                    Ok(Err(e)) => r.stop = Some((0, Stop::Failed(e))),
                    Err(_) => r.stop = Some((0, Stop::Evaluator)),
                }
            }
        }
        drop(state);
        self.made.notify_one();
    }
}

/// Whether the columns of a row group are read whole, each by one thread; `sizes`: the bytes of each and whether it is of texts, `bytes` in
/// all. As many as there are to read in the `left` row groups from it on keep `threads` busy, the longest is no more than half of a
/// thread's share of the row groups held at once (a thread that reads a column of long texts to its end holds back the row groups after
/// it), and no texts are of more than [`NEAR_BYTES`].
fn keeps_threads_busy(
    sizes: impl ExactSizeIterator<Item = (u64, bool)>,
    bytes: u64,
    left: usize,
    threads: usize,
) -> bool {
    let columns = sizes.len();
    let (longest, near) = sizes.fold((0, true), |(longest, near), (size, text)| {
        (size.max(longest), near && (!text || size <= NEAR_BYTES))
    });
    let held = bytes
        .saturating_mul(left as u64)
        .min(HELD.max(bytes.saturating_mul(2)));
    left > 1
        && near
        && left.saturating_mul(columns) >= threads.saturating_mul(EACH_COLUMNS)
        && longest.saturating_mul(threads as u64).saturating_mul(2) <= held
}

/// What a reader's error is to the load: a limit is its error, anything else the evaluator's to report.
fn stop_of(e: bicraft_parquet::Error) -> Stop {
    match super::lib::parquet::pq_err::<()>(e) {
        Err(super::value::Flow::Fatal(e)) => Stop::Failed(e),
        _ => Stop::Evaluator,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Columns alike are read whole while there are enough of them; one of long texts among them, or the last row group, is cut.
    #[test]
    fn a_long_column_is_cut_whatever_there_is_beside_it() {
        const MB: u64 = 1 << 20;
        let alike = || [(2 * MB, true); 10].into_iter();
        assert!(keeps_threads_busy(alike(), 20 * MB, 9, 4));
        assert!(!keeps_threads_busy(alike(), 20 * MB, 1, 4));
        assert!(!keeps_threads_busy(alike(), 20 * MB, 2, 16));
        let long = |text| [(MB, true), (MB, false), (38 * MB, text), (10 * MB, false)].into_iter();
        assert!(!keeps_threads_busy(long(false), 50 * MB, 40, 4));
        assert!(keeps_threads_busy(long(false), 50 * MB, 40, 1));
        assert!(!keeps_threads_busy(long(true), 50 * MB, 40, 1));
    }
}
