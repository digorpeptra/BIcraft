//! The fast path of a Parquet query (`docs/formats/parquet.md`, *Large files*):
//!
//! Role: load parquet (fast-path)
//!
//! ```text
//! let
//!     Source = Parquet.Document(File.Contents("…"))
//! in
//!     Source
//! ```
//!
//! (the Navigator's query; also as a nested call, over any binary value read from a file not
//! read yet, such as a `Folder.Files` item, and followed by one
//! `Table.TransformColumnTypes(…, {{name, type}, …}[, culture])` step). Instead of building an M row of values per
//! record, the file is read row group by row group and each column's values are decoded straight
//! into typed buffers (`bicraft_parquet::Reader::read_group_typed`: integers, doubles, dates,
//! decimals, text as a dictionary and one code per row or as offsets and bytes) and converted
//! straight into the loaded column, with the conversions `Parquet.Document` and the load make
//! (`lib::parquet::m_value`, then `super::cell` and the coercion). A plain integer, double,
//! text, date or currency is loaded without the M value, its cell the one the general path
//! makes of it; a large text column loaded straight is made on several threads, row range by
//! row range. When a row group's columns leave cores free, two row groups are decoded and
//! converted on their own threads at once (up to five for packed chunks, `group_threads`), and
//! with a sink each worker also builds the chunk the sink takes; the values come back in the
//! file's order whatever order the threads finish in. A sink that takes packed chunks
//! (`super::load_m_chunks`) gets a column whose rows all load straight packed (`pack`): a text
//! column read as a dictionary as its distinct values and codes, whole numbers, doubles, dates
//! and exact currency as one number per row, or as distinct values and codes too when the file
//! has a small dictionary of them. With a sink, each row group goes to the sink and is
//! dropped, so the file is never held whole (at most one row group per worker and the one the
//! sink takes are held); without one, the rows are kept, one group at a time,
//! under the evaluator's row and cell caps.
//!
//! The result is the evaluator's: same names, types, values, error values loaded as blanks (or
//! the first one with `strict_errors`), the same row cap. Anything else (another shape, a file in
//! memory, a type step a thread cannot carry, an error the evaluator reports) returns `None` and
//! the evaluator runs the query.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use bicraft_parquet::{
    Budget, ColumnType, ColumnValues, FileSource, Reader, TextValues, Validity, Value as PqValue,
};

use super::convert::CultureInfo;
use super::eval::{Interp, MAX_DAY, MIN_DAY};
use super::fastcsv::{CountSink, Steps};
use super::fastload::{Conv, Step, Types, chunk, fail, table, types_step};
use super::lib::parquet as pq;
use super::value::{Facet, Flow, Kind, MType, Value};
use crate::csvscan;
use crate::{CellValue, Chunk, DataType, DateKind, Error, SourceOptions, TableData, Values};

/// Loads `main` by the fast path when it has the shape; `None` otherwise (the caller evaluates
/// it). With a sink, the rows go to it row group by row group (see `fastcsv::try_load_into`);
/// `packed`: the chunks may hold packed columns (`super::load_m_chunks`).
pub(super) fn try_load_into(
    main: &super::ast::Expr,
    interp: &mut Interp,
    opts: &SourceOptions,
    sink: Option<CountSink<'_>>,
    packed: bool,
) -> Option<Result<(TableData, usize), Error>> {
    let (steps, body) = Steps::of(main, interp, opts);
    let top = steps.resolve(body);
    let (types, source) = types_step(&steps, interp, top)?;
    let args = steps.call(interp, source, "Parquet.Document")?;
    let options = steps.value(interp, args.get(1))?;
    pq::check_options(&options).ok()?;
    let content = steps.value(interp, args.first())?;
    let Value::Binary(bin) = &content else {
        return None;
    };
    let path = bin.file_path()?;
    // a file the evaluator would refuse or report on: it does
    let reader = pq::open_file(interp, path).ok()?;
    load(reader, path, types.as_ref(), interp, opts, sink, packed)
}

/// The threads that decode and convert a row group at once: when its columns leave cores free,
/// two groups (at most). Each group may decode with one thread per column and convert with one
/// per column, so two groups keep about `2 × columns` threads busy. Packed chunks
/// (`super::load_m_chunks`) leave the thread that takes them almost idle and their columns are
/// mostly moved, not converted, so up to five groups are taken at once, about `3 × threads`
/// columns in all (measured on 10 M rows of six columns, 20 threads: 0.214 s with two groups at
/// once, 0.166 s with five, 0.163 s with six).
fn group_threads(columns: usize, groups: usize, packed: bool) -> usize {
    let threads = csvscan::threads();
    let most = if packed {
        threads.saturating_mul(3) / columns.max(1)
    } else {
        threads / columns.max(1)
    };
    most.clamp(1, if packed { 5 } else { 2 }).min(groups)
}

/// A row group's converted columns: in column order to keep (no sink), or the chunk the sink
/// takes, built on the worker so the main thread only hands it over.
enum Body {
    Columns(Vec<Vec<CellValue>>),
    Chunk(Chunk),
}

/// A row group a worker hands the main thread, with its index (the row group's).
enum Ready {
    /// Its columns converted, and the error values loaded as blanks in each column.
    Cells {
        index: usize,
        rows: usize,
        body: Body,
        errors: Vec<usize>,
    },
    /// A value the evaluator reports: it runs the query.
    Evaluator { index: usize },
    /// A limit or a malformed file.
    Failed { index: usize, error: Error },
}

impl Ready {
    /// The row group's index.
    fn index(&self) -> usize {
        match self {
            Ready::Cells { index, .. } | Ready::Evaluator { index } | Ready::Failed { index, .. } => *index,
        }
    }
}

fn load(
    reader: Reader<FileSource>,
    path: &std::path::Path,
    types: Option<&Types>,
    interp: &mut Interp,
    opts: &SourceOptions,
    mut sink: Option<CountSink<'_>>,
    packed: bool,
) -> Option<Result<(TableData, usize), Error>> {
    let mut cols: Vec<Conv> = Vec::new();
    let mut tys: Vec<ColumnType> = Vec::new();
    for (name, ty) in reader.columns() {
        let to = Types::of(types, &name);
        let conv = Conv::new(name, &pq::m_type(ty), to)?;
        cols.push(conv);
        tys.push(ty);
    }
    // a type step naming a column the file does not have: the evaluator reports it
    if let Some(t) = types
        && t.ops.iter().any(|(n, _)| !cols.iter().any(|c| c.name == *n))
    {
        return None;
    }
    // two columns of one name: the evaluator reports them. The type of an untyped column comes from
    // all its values, not from those of each row group: with a sink, the evaluator reads the file
    let twice = |(i, c): (usize, &Conv)| cols.iter().take(i).any(|d| d.name == c.name);
    if cols.iter().enumerate().any(twice) || sink.is_some() && cols.iter().any(|c| c.declared.is_none()) {
        return None;
    }
    // the columns as a worker thread carries them: a type step's kind and facet, not its shared
    // parts (`Step`); a step with facets leaves the query to the evaluator
    let mut jobs: Vec<Job> = Vec::with_capacity(cols.len());
    for (c, ty) in cols.iter().zip(&tys) {
        let step = match &c.to {
            None => None,
            Some(t) => Some(Step::of(t)?),
        };
        jobs.push(Job {
            name: c.name.clone(),
            declared: c.declared,
            step,
            kind: c.kind,
            ty: *ty,
        });
    }
    let culture = types.map_or_else(|| interp.culture.clone(), |t| t.culture.clone());
    let caps = pq::caps(&interp.limits);
    let nulls = !opts.strict_errors;
    let groups: Vec<usize> = reader.groups().to_vec();
    // Without a sink the rows are kept, so their texts share the file's budget: one worker. With
    // one, a group's texts are dropped with it, and several groups may be decoded and converted at
    // once (a file on disk is read from one handle per worker).
    let workers = if sink.is_some() {
        group_threads(cols.len(), groups.len(), packed)
    } else {
        1
    };
    let mut readers = Vec::with_capacity(workers);
    readers.push(reader);
    for _ in 1..workers {
        let src = FileSource::open(path).ok()?;
        readers.push(Reader::open(src, &caps).ok()?);
    }
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let resets = sink.is_some();
    let mut kept: Vec<Vec<CellValue>> = cols.iter().map(|_| Vec::new()).collect();
    // the groups in flight at once, one per worker and one handed over (three with two
    // workers): a slow group cannot let the later ones pile up
    let window = Window::new(workers.saturating_add(1));
    let work = Work {
        jobs: &jobs,
        groups: &groups,
        caps: &caps,
        culture: &culture,
        window: &window,
        nulls,
        resets,
        packed: packed && resets,
    };
    let outcome: Option<Result<usize, Error>> = std::thread::scope(|scope| {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Ready>(0);
        for reader in readers {
            let tx = tx.clone();
            let work = &work;
            let next = &next;
            let stop = &stop;
            if std::thread::Builder::new()
                .name("bicraft-parquet".into())
                .spawn_scoped(scope, move || worker(reader, tx, next, stop, work))
                .is_err()
            {
                return Some(Err(Error::LimitExceeded(
                    "a thread to read the Parquet file could not be started".into(),
                )));
            }
        }
        drop(tx);
        // The groups in the file's order, whatever order the workers finish them in; at most
        // one group is held here beyond the workers' own.
        let mut pending: BTreeMap<usize, Ready> = BTreeMap::new();
        let mut want = 0usize;
        let mut rows = 0usize;
        let mut outcome: Option<Result<usize, Error>> = None;
        while want < groups.len() {
            let ready = match pending.remove(&want) {
                Some(r) => Some(r),
                None => loop {
                    match rx.recv() {
                        Ok(ready) if ready.index() == want => break Some(ready),
                        Ok(ready) => {
                            pending.insert(ready.index(), ready);
                        }
                        // every worker stopped before this group: the evaluator reads the file
                        Err(_) => break None,
                    }
                },
            };
            let (n, body, errors) = match ready {
                Some(Ready::Cells {
                    rows: n,
                    body,
                    errors,
                    ..
                }) => (n, body, errors),
                Some(Ready::Failed { error, .. }) => {
                    stop.store(true, Ordering::Relaxed);
                    outcome = Some(Err(error));
                    break;
                }
                // a value the evaluator reports, or no worker left to read the group
                _ => {
                    stop.store(true, Ordering::Relaxed);
                    outcome = None;
                    break;
                }
            };
            rows = rows.saturating_add(n);
            if let Err(e) = interp.check_rows(rows) {
                stop.store(true, Ordering::Relaxed);
                outcome = fail(e);
                break;
            }
            if let Err(e) = interp.tick((n as u64).saturating_mul(cols.len() as u64 + 1)) {
                stop.store(true, Ordering::Relaxed);
                outcome = fail(e);
                break;
            }
            match (sink.as_mut(), body) {
                (Some(sink), Body::Chunk(chunk)) => {
                    if let Err(e) = sink(chunk, &errors) {
                        stop.store(true, Ordering::Relaxed);
                        outcome = Some(Err(e));
                        break;
                    }
                }
                (None, Body::Columns(columns)) => {
                    for (k, mut c) in kept.iter_mut().zip(columns) {
                        k.append(&mut c);
                    }
                }
                // a worker builds the chunk exactly when there is a sink
                _ => {
                    stop.store(true, Ordering::Relaxed);
                    outcome = None;
                    break;
                }
            }
            window.leave();
            want = want.saturating_add(1);
        }
        if outcome.is_none() && want == groups.len() {
            outcome = Some(Ok(rows));
        }
        // a worker waiting for room (the load stopped before taking the groups it holds) is
        // released, sees `stop` and returns
        stop.store(true, Ordering::Relaxed);
        for _ in 0..workers {
            window.leave();
        }
        outcome
    });
    let rows = match outcome {
        Some(Ok(rows)) => rows,
        Some(Err(e)) => return Some(Err(e)),
        None => return None,
    };
    let t = match table(&cols, std::mem::take(&mut kept)) {
        Ok(t) => t,
        Err(e) => return Some(Err(e)),
    };
    Some(Ok((t, rows)))
}

/// The row groups in flight at once: a worker takes a slot before it starts a group and the
/// main thread gives one back when it has taken the group, so a slow group cannot let the
/// later ones pile up in memory.
struct Window {
    slots: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
    back: std::sync::mpsc::SyncSender<()>,
}

impl Window {
    /// A window of `slots` groups.
    fn new(slots: usize) -> Self {
        let (back, taken) = std::sync::mpsc::sync_channel(slots);
        for _ in 0..slots {
            let _ = back.send(());
        }
        Self {
            slots: std::sync::Mutex::new(taken),
            back,
        }
    }

    /// Waits for a free slot; false when the main thread has stopped.
    fn enter(&self) -> bool {
        match self.slots.lock() {
            Ok(taken) => taken.recv().is_ok(),
            Err(_) => false,
        }
    }

    /// Gives a slot back (ignored when the main thread is finishing, its slots free again).
    fn leave(&self) {
        let _ = self.back.try_send(());
    }
}

/// What every worker reads: the columns' conversions, the row groups' rows, the caps, and
/// whether each group starts a text budget of its own (with a sink).
struct Work<'a> {
    jobs: &'a [Job],
    groups: &'a [usize],
    caps: &'a bicraft_parquet::Caps,
    culture: &'a CultureInfo,
    window: &'a Window,
    nulls: bool,
    resets: bool,
    /// The chunks may hold packed columns (with a sink only).
    packed: bool,
}

/// One worker: takes the next row group not taken yet, decodes and converts it, hands it over.
fn worker(
    mut reader: Reader<FileSource>,
    tx: std::sync::mpsc::SyncSender<Ready>,
    next: &AtomicUsize,
    stop: &AtomicBool,
    work: &Work<'_>,
) {
    let mut index = 0usize;
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        read_groups(&mut reader, &tx, next, stop, work, &mut index);
    }))
    .is_err();
    if panicked {
        // a worker that panicked leaves the query to the evaluator
        let _ = tx.send(Ready::Evaluator { index });
    }
}

/// [`worker`]'s loop.
fn read_groups(
    reader: &mut Reader<FileSource>,
    tx: &std::sync::mpsc::SyncSender<Ready>,
    next: &AtomicUsize,
    stop: &AtomicBool,
    work: &Work<'_>,
    index: &mut usize,
) {
    // the texts kept: the whole file's without a sink, one row group's with one
    let mut budget = Budget::new(work.caps.max_value_bytes, work.caps.max_value_total);
    loop {
        if stop.load(Ordering::Relaxed) || !work.window.enter() || stop.load(Ordering::Relaxed) {
            return;
        }
        *index = next.fetch_add(1, Ordering::Relaxed);
        let Some(&rows) = work.groups.get(*index) else {
            return;
        };
        if work.resets {
            budget = Budget::new(work.caps.max_value_bytes, work.caps.max_value_total);
        }
        let ready = decode_group(reader, *index, rows, work, &mut budget);
        let last = !matches!(ready, Ready::Cells { .. });
        if tx.send(ready).is_err() || last {
            return;
        }
    }
}

/// One row group decoded into typed buffers and converted, or why the evaluator must run the
/// query.
fn decode_group(
    reader: &mut Reader<FileSource>,
    index: usize,
    rows: usize,
    work: &Work<'_>,
    budget: &mut Budget,
) -> Ready {
    let jobs = work.jobs;
    let read = if work.packed {
        reader.read_group_coded(index, rows, budget)
    } else {
        reader.read_group_typed(index, rows, budget)
    };
    let group = match read {
        Ok(group) => group,
        Err(e) => {
            return match pq::pq_err::<()>(e) {
                Err(Flow::Fatal(e)) => Ready::Failed { index, error: e },
                _ => Ready::Evaluator { index },
            };
        }
    };
    let mut errors = vec![0usize; jobs.len()];
    let columns = match convert_group(group, jobs, work, &mut errors) {
        Some(Ok(columns)) => columns,
        Some(Err(e)) => return Ready::Failed { index, error: e },
        None => return Ready::Evaluator { index },
    };
    // with a sink, the chunk it takes is built here, on the worker
    let body = if work.resets {
        let convs: Vec<Conv> = jobs.iter().map(Job::conv).collect();
        match chunk(&convs, columns) {
            Ok(chunk) => Body::Chunk(chunk),
            Err(e) => return Ready::Failed { index, error: e },
        }
    } else {
        Body::Columns(columns.into_iter().map(Values::into_cells).collect())
    };
    Ready::Cells {
        index,
        rows,
        body,
        errors,
    }
}

/// One column's conversion, as a thread carries it: the column's name and type in the table,
/// the type step (`Step` is what a thread can hold of an `MType`) and the Parquet column type.
struct Job {
    name: String,
    declared: Option<DataType>,
    step: Option<Step>,
    kind: Option<DateKind>,
    ty: ColumnType,
}

/// The smallest row group whose columns are each worth a thread, in cells (in tests, so a small
/// generated file takes the parallel path).
#[cfg(not(test))]
const MIN_CONVERT: usize = 4096;
#[cfg(test)]
const MIN_CONVERT: usize = 64;

/// A column's values converted and how many were error values loaded as blanks; `None` when one
/// needs the evaluator, `Err` when the cells cannot be held.
type Converted = Option<Result<(Vec<CellValue>, usize), Error>>;

/// A column's cells while they are made, with where a value the typed path does not load goes.
struct Cells<'a> {
    out: Vec<CellValue>,
    errors: usize,
    c: &'a Conv,
    culture: &'a CultureInfo,
    nulls: bool,
    ty: ColumnType,
}

impl<'a> Cells<'a> {
    fn new(
        rows: usize,
        c: &'a Conv,
        ty: ColumnType,
        culture: &'a CultureInfo,
        nulls: bool,
    ) -> Result<Self, Error> {
        let mut out = Vec::new();
        if out.try_reserve_exact(rows).is_err() {
            return Err(Error::LimitExceeded(format!("cannot hold {rows} rows")));
        }
        Ok(Self {
            out,
            errors: 0,
            c,
            culture,
            nulls,
            ty,
        })
    }

    /// One value through the M value and the load's conversion, as the evaluator's own path
    /// does (the typed path's fallback).
    fn general(&mut self, v: PqValue) -> Option<CellValue> {
        let m = pq::m_value(v, self.ty).ok()?;
        let mut erred = false;
        let cell = self.c.load(m, self.culture, self.nulls, &mut erred)?;
        if erred {
            self.errors = self.errors.saturating_add(1);
        }
        Some(cell)
    }

    /// Adds a cell: the typed branches' cells are of the column's declared type already, and the
    /// general path (`Conv::load`) coerces its own, so no coercion is due here.
    fn push(&mut self, cell: CellValue) {
        self.out.push(cell);
    }

    fn blank(&mut self) {
        self.out.push(CellValue::Null);
    }
}

/// The cells of a compact typed column: one per row, a blank for a row without a value. `fast`
/// gives the cell the typed path loads straight (none when the row goes through the M value).
fn compact<T>(
    cells: &mut Cells<'_>,
    values: &[T],
    valid: &Validity,
    rows: usize,
    mut fast: impl FnMut(&T) -> Option<CellValue>,
    value: impl Fn(&T) -> PqValue,
) -> Option<()> {
    let mut k = 0usize;
    for row in 0..rows {
        if !valid.is_valid(row) {
            cells.blank();
            continue;
        }
        let v = values.get(k)?;
        k += 1;
        let cell = match fast(v) {
            Some(cell) => cell,
            None => cells.general(value(v))?,
        };
        cells.push(cell);
    }
    Some(())
}

/// One typed column as the load holds it, with the values the typed path does not convert put
/// through the general one: `None` when the evaluator must run the query, `Err` when the cells
/// cannot be held.
fn convert_column(
    column: ColumnValues,
    ty: ColumnType,
    c: &Conv,
    culture: &CultureInfo,
    nulls: bool,
) -> Converted {
    let column = column.decode();
    let rows = column.rows();
    let mut cells = match Cells::new(rows, c, ty, culture, nulls) {
        Ok(cells) => cells,
        Err(e) => return Some(Err(e)),
    };
    let ints = c.declared == Some(DataType::Int64) && c.to.is_none();
    let doubles = c.declared == Some(DataType::Double) && c.to.is_none();
    let texts = c.declared == Some(DataType::String) && c.to.is_none();
    let dates = c.declared == Some(DataType::DateTime) && c.to.is_none();
    let done = match column {
        // decoded above
        ColumnValues::Coded { .. } => None,
        ColumnValues::Null { .. } => {
            for _ in 0..rows {
                cells.blank();
            }
            Some(())
        }
        ColumnValues::Bool { values, valid } => {
            compact(&mut cells, &values, &valid, rows, |_| None, |v| PqValue::Bool(*v))
        }
        ColumnValues::Int { values, valid } => compact(
            &mut cells,
            &values,
            &valid,
            rows,
            |v| if ints { Some(CellValue::Int(*v)) } else { None },
            |v| PqValue::Int(*v),
        ),
        ColumnValues::Double { values, valid } => compact(
            &mut cells,
            &values,
            &valid,
            rows,
            |v| {
                if doubles {
                    Some(super::fastremote::number(*v, c.declared))
                } else {
                    None
                }
            },
            |v| PqValue::Double(*v),
        ),
        ColumnValues::Date { days, valid } => compact(
            &mut cells,
            &days,
            &valid,
            rows,
            |d| {
                if !dates {
                    return None;
                }
                let day = i64::from(*d).saturating_add(pq::UNIX_DAY);
                (MIN_DAY..=MAX_DAY)
                    .contains(&day)
                    .then_some(CellValue::DateTime(day as f64))
            },
            |d| PqValue::Date(*d),
        ),
        ColumnValues::Time { millis, valid } => compact(
            &mut cells,
            &millis,
            &valid,
            rows,
            |_| None,
            |ms| PqValue::Time(*ms),
        ),
        ColumnValues::Timestamp { millis, valid } => compact(
            &mut cells,
            &millis,
            &valid,
            rows,
            |_| None,
            |ms| PqValue::Timestamp(*ms),
        ),
        ColumnValues::Decimal {
            unscaled,
            wide,
            scale,
            valid,
        } => decimals(&mut cells, &unscaled, &wide, scale, &valid, rows),
        ColumnValues::Bytes { values, valid } => compact(
            &mut cells,
            &values,
            &valid,
            rows,
            |_| None,
            |b| PqValue::Bytes(b.clone()),
        ),
        ColumnValues::Text(text) if texts && rows >= PARALLEL_TEXT => {
            // the texts straight into their cells, row ranges on their own threads
            return parallel_text(&text, rows).map(|cells| Ok((cells, 0)));
        }
        ColumnValues::Text(text) => match text {
            TextValues::Dictionary {
                entries,
                codes,
                valid,
            } => dictionary_text(&mut cells, &entries, &codes, &valid, rows, texts),
            TextValues::Plain {
                offsets,
                bytes,
                valid,
            } => plain_text(&mut cells, &offsets, &bytes, &valid, rows, texts),
        },
    };
    match done {
        Some(()) => Some(Ok((cells.out, cells.errors))),
        None => None,
    }
}

/// The rows from which a text column loaded straight into its cells is made on several threads
/// (in tests, so a small generated file takes that path).
#[cfg(not(test))]
const PARALLEL_TEXT: usize = 1 << 16;
#[cfg(test)]
const PARALLEL_TEXT: usize = 64;

/// A text column's cells, each row's text as the typed path loads it straight (a column of
/// declared text without a type step), made on several threads: every row owns its text, so
/// making them is the column's cost. `None` when a row is out of its buffers (the evaluator
/// reports the file).
fn parallel_text(text: &TextValues, rows: usize) -> Option<Vec<CellValue>> {
    let cell = |row: usize| -> Option<CellValue> {
        if !text.validity().is_valid(row) {
            return Some(CellValue::Null);
        }
        Some(CellValue::Text(match text {
            TextValues::Dictionary { entries, codes, .. } => {
                entries.get(usize::try_from(*codes.get(row)?).ok()?)?.clone()
            }
            TextValues::Plain { offsets, bytes, .. } => {
                let start = usize::try_from(*offsets.get(row)?).ok()?;
                let end = usize::try_from(*offsets.get(row.checked_add(1)?)?).ok()?;
                String::from_utf8_lossy(bytes.get(start..end)?).into_owned()
            }
        }))
    };
    let mut out: Vec<CellValue> = Vec::new();
    out.try_reserve_exact(rows).ok()?;
    out.resize(rows, CellValue::Null);
    let parts = (csvscan::threads() / 4).clamp(1, 8);
    let size = rows.div_ceil(parts).max(1);
    let cell = &cell;
    let filled = std::thread::scope(|s| {
        let handles: Vec<_> = out
            .chunks_mut(size)
            .enumerate()
            .map(|(k, slots)| {
                s.spawn(move || {
                    let first = k.checked_mul(size)?;
                    for (i, slot) in slots.iter_mut().enumerate() {
                        *slot = cell(first.checked_add(i)?)?;
                    }
                    Some(())
                })
            })
            .collect();
        // a thread that panicked leaves the column to the evaluator
        handles.into_iter().all(|h| h.join().ok().flatten().is_some())
    });
    filled.then_some(out)
}

/// A text column held as a dictionary and one code per row: each cell owns a copy of its entry,
/// as the `Value` decode's text does.
fn dictionary_text(
    cells: &mut Cells<'_>,
    entries: &[String],
    codes: &[u32],
    valid: &Validity,
    rows: usize,
    fast: bool,
) -> Option<()> {
    for row in 0..rows {
        if !valid.is_valid(row) {
            cells.blank();
            continue;
        }
        let code = usize::try_from(*codes.get(row)?).ok()?;
        let entry = entries.get(code)?;
        let cell = if fast {
            CellValue::Text(entry.clone())
        } else {
            cells.general(PqValue::Text(entry.clone()))?
        };
        cells.push(cell);
    }
    Some(())
}

/// A text column held as offsets and bytes: one text per row, as the decode's own `String`
/// construction makes it (invalid UTF-8 replaced).
fn plain_text(
    cells: &mut Cells<'_>,
    offsets: &[u32],
    bytes: &[u8],
    valid: &Validity,
    rows: usize,
    fast: bool,
) -> Option<()> {
    for row in 0..rows {
        if !valid.is_valid(row) {
            cells.blank();
            continue;
        }
        let start = usize::try_from(*offsets.get(row)?).ok()?;
        let end = usize::try_from(*offsets.get(row.checked_add(1)?)?).ok()?;
        let b = bytes.get(start..end)?;
        let text = String::from_utf8_lossy(b).into_owned();
        let cell = if fast {
            CellValue::Text(text)
        } else {
            cells.general(PqValue::Text(text))?
        };
        cells.push(cell);
    }
    Some(())
}

/// A decimal column's cells: a currency's ten-thousandths where they are exact, the general path
/// otherwise (a value of more than 128 bits is a double).
fn decimals(
    cells: &mut Cells<'_>,
    unscaled: &[i128],
    wide: &[(u32, f64)],
    scale: u32,
    valid: &Validity,
    rows: usize,
) -> Option<()> {
    let c = cells.c;
    let exact = c.declared == Some(DataType::Decimal) && currency(c.to.as_ref()) && scale <= 4;
    let mut wide = wide.iter().peekable();
    let mut k = 0usize;
    for row in 0..rows {
        if !valid.is_valid(row) {
            cells.blank();
            continue;
        }
        let v = *unscaled.get(k)?;
        k += 1;
        if let Some((at, x)) = wide.peek().copied().copied()
            && at as usize == row
        {
            wide.next();
            let cell = cells.general(PqValue::Double(x))?;
            cells.push(cell);
            continue;
        }
        let cell = match priced_cents(v, scale) {
            Some(cents) if exact && priced(v, scale) => CellValue::Decimal(cents),
            _ => cells.general(PqValue::Decimal { unscaled: v, scale })?,
        };
        cells.push(cell);
    }
    Some(())
}

/// The row group's columns converted, in column order, each column's error count in `errors`.
/// `None` when a value is one the evaluator raises on or refuses to load (the whole query then
/// runs through the evaluator). The columns are independent, so each is converted on a thread of
/// its own when the group is big enough (the CSV path's rule); the values come back in column
/// order, whatever order the threads finish in.
fn convert_group(
    group: Vec<ColumnValues>,
    jobs: &[Job],
    work: &Work<'_>,
    errors: &mut [usize],
) -> Option<Result<Vec<Values>, Error>> {
    let cells: usize = group.iter().map(ColumnValues::rows).sum();
    let threads = csvscan::threads();
    if threads <= 1 || group.len() <= 1 || cells < MIN_CONVERT {
        return convert_serially(group, jobs, work, errors);
    }
    let (culture, nulls, packed) = (work.culture, work.nulls, work.packed);
    let work =
        |job: &Job, column: ColumnValues| -> Loaded { column_values(column, job, culture, nulls, packed) };
    let work = &work;
    let count = threads.saturating_sub(1).min(group.len() - 1);
    let mut out: Vec<Loaded> = Vec::with_capacity(group.len());
    std::thread::scope(|s| {
        let mut columns = group.into_iter();
        let first = columns.next();
        let spawned: Vec<_> = columns
            .by_ref()
            .take(count)
            .zip(jobs.iter().skip(1))
            .map(|(v, job)| s.spawn(move || work(job, v)))
            .collect();
        out.push(first.and_then(|v| jobs.first().and_then(|job| work(job, v))));
        for h in spawned {
            // a worker that panicked leaves its column to the evaluator
            out.push(h.join().ok().flatten());
        }
        for (v, job) in columns.zip(jobs.iter().skip(1 + count)) {
            out.push(work(job, v));
        }
    });
    let mut converted = Vec::with_capacity(out.len());
    for (column, errs) in out.into_iter().zip(errors.iter_mut()) {
        let (values, n) = match column? {
            Ok(v) => v,
            Err(e) => return Some(Err(e)),
        };
        *errs = n;
        converted.push(values);
    }
    Some(Ok(converted))
}

/// The same conversion on this thread, column by column.
fn convert_serially(
    group: Vec<ColumnValues>,
    jobs: &[Job],
    work: &Work<'_>,
    errors: &mut [usize],
) -> Option<Result<Vec<Values>, Error>> {
    let mut converted = Vec::with_capacity(jobs.len());
    for ((job, column), errs) in jobs.iter().zip(group).zip(errors.iter_mut()) {
        let (values, n) = match column_values(column, job, work.culture, work.nulls, work.packed)? {
            Ok(v) => v,
            Err(e) => return Some(Err(e)),
        };
        *errs = n;
        converted.push(values);
    }
    Some(Ok(converted))
}

/// A column's loaded values and its error count, as [`Converted`].
type Loaded = Option<Result<(Values, usize), Error>>;

/// One column's values: packed when `packed` and every row loads straight ([`pack`]), else its
/// cells ([`convert_column`]).
fn column_values(
    column: ColumnValues,
    job: &Job,
    culture: &CultureInfo,
    nulls: bool,
    packed: bool,
) -> Loaded {
    let c = job.conv();
    let column = if packed {
        match pack(column, &c) {
            Ok(Ok(values)) => return Some(Ok((values, 0))),
            Ok(Err(e)) => return Some(Err(e)),
            Err(column) => column,
        }
    } else {
        column
    };
    convert_column(column, job.ty, &c, culture, nulls).map(|r| r.map(|(cells, n)| (Values::Cells(cells), n)))
}

/// A column packed for the chunk when every row takes a branch of [`convert_column`] that loads
/// the value straight, with the same cells: whole numbers, doubles and dates of a column
/// loaded as they are, a currency's exact ten-thousandths, and a text column read as a
/// dictionary, or a column of these numbers left as one, as its distinct values and one code per
/// row. The column back when a row would go through the general path (or the evaluator); `Err`
/// inside when the rows cannot be held.
fn pack(column: ColumnValues, c: &Conv) -> Result<Result<Values, Error>, ColumnValues> {
    let plain = |t: DataType| c.declared == Some(t) && c.to.is_none();
    let rows = column.rows();
    // the compact values are enough for the valid rows (else the general path reports it)
    let enough = |len: usize, valid: &Validity| len >= rows.saturating_sub(valid.nulls());
    match column {
        ColumnValues::Coded { entries, codes } => match pack(*entries, c) {
            Ok(Ok(entries)) => Ok(
                bicraft_vertipaq::CodedColumn::from_codes(entries.into_cells(), codes)
                    .map(Values::Coded)
                    .map_err(|e| Error::LimitExceeded(e.to_string())),
            ),
            Ok(Err(e)) => Ok(Err(e)),
            Err(entries) => Err(ColumnValues::Coded {
                entries: Box::new(entries),
                codes,
            }),
        },
        ColumnValues::Int { values, valid } if plain(DataType::Int64) && enough(values.len(), &valid) => {
            Ok(spread(values, &valid, rows).map(|(values, blank)| Values::Int { values, blank }))
        }
        ColumnValues::Double { values, valid } if plain(DataType::Double) && enough(values.len(), &valid) => {
            Ok(spread(values, &valid, rows).map(|(values, blank)| Values::Real { values, blank }))
        }
        ColumnValues::Date { days, valid }
            if plain(DataType::DateTime)
                && enough(days.len(), &valid)
                && days
                    .iter()
                    .take(rows.saturating_sub(valid.nulls()))
                    .all(|d| (MIN_DAY..=MAX_DAY).contains(&i64::from(*d).saturating_add(pq::UNIX_DAY))) =>
        {
            let serials = days
                .into_iter()
                .map(|d| i64::from(d).saturating_add(pq::UNIX_DAY) as f64)
                .collect();
            Ok(spread(serials, &valid, rows).map(|(values, blank)| Values::DateTime { values, blank }))
        }
        ColumnValues::Decimal {
            unscaled,
            wide,
            scale,
            valid,
        } if c.declared == Some(DataType::Decimal)
            && currency(c.to.as_ref())
            && scale <= 4
            && wide.is_empty()
            && enough(unscaled.len(), &valid)
            && unscaled
                .iter()
                .take(rows.saturating_sub(valid.nulls()))
                .all(|v| priced(*v, scale) && priced_cents(*v, scale).is_some()) =>
        {
            let cents = unscaled
                .iter()
                .map(|v| priced_cents(*v, scale).unwrap_or(0))
                .collect();
            Ok(spread(cents, &valid, rows).map(|(values, blank)| Values::Decimal { values, blank }))
        }
        ColumnValues::Text(TextValues::Dictionary {
            entries,
            codes,
            valid,
        }) if plain(DataType::String)
            && codes.len() >= rows
            && (0..rows).all(|row| {
                !valid.is_valid(row) || codes.get(row).is_some_and(|k| (*k as usize) < entries.len())
            }) =>
        {
            let entries = entries.into_iter().map(CellValue::Text).collect();
            let row_codes = codes
                .iter()
                .take(rows)
                .enumerate()
                .map(|(row, k)| valid.is_valid(row).then_some(*k));
            let mut coded = bicraft_vertipaq::CodedColumn::with_capacity(rows);
            Ok(coded
                .extend_dictionary(entries, row_codes)
                .map(|()| Values::Coded(coded))
                .map_err(|e| Error::LimitExceeded(e.to_string())))
        }
        other => Err(other),
    }
}

/// Compact values (one per valid row) spread over every row, a blank row's value the default
/// and flagged in the second vector (empty when no row is blank).
fn spread<T: Copy + Default>(
    values: Vec<T>,
    valid: &Validity,
    rows: usize,
) -> Result<(Vec<T>, Vec<bool>), Error> {
    if valid.nulls() == 0 {
        let mut values = values;
        values.truncate(rows);
        return Ok((values, Vec::new()));
    }
    let full = || Error::LimitExceeded(format!("cannot hold {rows} rows"));
    let mut out = Vec::new();
    out.try_reserve_exact(rows).map_err(|_| full())?;
    let mut blank = Vec::new();
    blank.try_reserve_exact(rows).map_err(|_| full())?;
    let mut it = values.into_iter();
    for row in 0..rows {
        let v = if valid.is_valid(row) { it.next() } else { None };
        blank.push(v.is_none());
        out.push(v.unwrap_or_default());
    }
    Ok((out, blank))
}

impl Job {
    /// The column's conversion, as the evaluator's own path makes it.
    fn conv(&self) -> Conv {
        Conv {
            name: self.name.clone(),
            declared: self.declared,
            to: self.step.map(Step::mtype),
            kind: self.kind,
        }
    }
}

/// Whether the column is a currency with no type step (the file's own `DECIMAL`), or with
/// `Currency.Type` as its step: the load's rounding to 4 decimals leaves a decimal of at most
/// 4 decimals exact.
fn currency(t: Option<&MType>) -> bool {
    t.is_none_or(|t| t.kind == Kind::Number && t.facet == Facet::Currency)
}

/// Whether the general path holds the decimal exactly (its first step, `Dec::from_parts`,
/// succeeds): otherwise it falls back to a double, and the ten-thousandths are not exact.
fn priced(unscaled: i128, scale: u32) -> bool {
    super::decimal::Dec::from_parts(unscaled.unsigned_abs(), scale, unscaled < 0).is_some()
}

/// A decimal of at most 4 decimals as a currency cell: its value times 10 000, when that fits.
fn priced_cents(unscaled: i128, scale: u32) -> Option<i64> {
    let factor = 10i128.checked_pow(4u32.checked_sub(scale)?)?;
    i64::try_from(unscaled.checked_mul(factor)?).ok()
}
