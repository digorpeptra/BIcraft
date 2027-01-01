//! The fast path of files put one after the other (`docs/formats/data-sources.md`, *Fast CSV loading*):
//!
//! Role: load table (fast-path)
//!
//! ```text
//! let
//!     January = Parquet.Document(File.Contents("…")),
//!     February = Parquet.Document(File.Contents("…")),
//!     Source = Table.Combine({January, February}),
//!     #"Changed Type" = Table.TransformColumnTypes(Source, {{"Date", type date}, …})
//! in
//!     #"Changed Type"
//! ```
//!
//! or, for the files of an archive (docs/formats/archives.md):
//!
//! ```text
//!     Source = Table.Combine(List.Transform(Files, each Table.PromoteHeaders(Csv.Document([Content], …)))),
//! ```
//!
//! Each table of the list is read by the fast path of its file (`fastcsv`, `fastparquet`) into the same sink, in the order of
//! the list: a large file by every thread, small ones side by side, one a thread ([`SMALL`]). The steps after `Table.Combine` on whole columns alone give each row
//! what they would give it in its own table, so they are made there. When the tables have not the same
//! columns, in one order and of the same types, the evaluator puts them together, as it runs any other
//! query.

use std::collections::BTreeMap;
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::{Condvar, Mutex, PoisonError};

use super::ast::{Expr, ListItem};
use super::eval::Interp;
use super::fastcsv::{CountSink, Steps};
use super::fastload::{Columns, fail};
use super::value::Value;
use super::{fastcsv, fastparquet};
use crate::{Chunk, Error, SourceOptions, TableData, csvscan};

/// Most steps after `Table.Combine`.
const MAX_STEPS: usize = 16;

/// The queries that read each table `main` combines, the steps after it made in each; `None` for a
/// query of another shape. Whether each table is written in the list, too: not a function of the files of an archive.
fn parts(main: &Expr, interp: &mut Interp, opts: &SourceOptions) -> Option<(Vec<Expr>, bool)> {
    let (steps, body) = Steps::of(main, interp, opts);
    let mut after: Vec<(&Expr, &[Expr])> = Vec::new();
    let mut e = steps.resolve(body);
    let list = loop {
        if let Some(args) = steps.call(interp, e, "Table.Combine") {
            let [list] = args else { return None };
            break steps.resolve(list);
        }
        let step = [
            "Table.TransformColumnTypes",
            "Table.SelectColumns",
            "Table.RemoveColumns",
            "Table.RenameColumns",
            "Table.ReorderColumns",
        ]
        .into_iter()
        .find_map(|name| steps.call(interp, e, name))?;
        let (Expr::Call(f, _), [input, rest @ ..]) = (e, step) else {
            return None;
        };
        if after.len() >= MAX_STEPS {
            return None;
        }
        after.push((f, rest));
        e = steps.resolve(input);
    };
    let written = matches!(list, Expr::List(_));
    let (tables, param): (Vec<(Expr, Option<Value>)>, Rc<str>) = match list {
        Expr::List(items) => {
            let one = |item: &ListItem| match item {
                ListItem::One(table) => Some((table.clone(), None)),
                ListItem::Range(..) => None,
            };
            (items.iter().map(one).collect::<Option<_>>()?, "".into())
        }
        // a function of each file of an archive
        list => {
            let [files, Expr::Func(params, table)] = steps.call(interp, list, "List.Transform")? else {
                return None;
            };
            let [param] = params.as_slice() else { return None };
            if !steps.only_takes_apart(files) {
                return None;
            }
            let Value::List(files) = steps.value(interp, Some(files))? else {
                return None;
            };
            let table = |file: &Value| ((**table).clone(), Some(file.clone()));
            (files.iter().map(table).collect(), Rc::clone(&param.name))
        }
    };
    let one = |(table, file): (Expr, Option<Value>)| {
        let mut query = table;
        for (f, rest) in after.iter().rev() {
            let args = std::iter::once(query).chain(rest.iter().cloned()).collect();
            query = Expr::Call(Box::new((*f).clone()), args);
        }
        let bindings = match main {
            Expr::Let(bindings, _) => Some(bindings),
            _ => None,
        };
        match (bindings, file) {
            // the function's parameter is a step of its own, which none has the name of
            (bindings, Some(file)) => {
                let mut with = bindings.map(|b| b.to_vec()).unwrap_or_default();
                with.push((Rc::clone(&param), Rc::new(Expr::Const(file))));
                Expr::Let(Rc::new(with), Box::new(query))
            }
            (Some(bindings), None) => Expr::Let(Rc::clone(bindings), Box::new(query)),
            (None, None) => query,
        }
    };
    if bound(main, &param) {
        return None;
    }
    let parts: Vec<Expr> = tables.into_iter().map(one).collect();
    (!parts.is_empty()).then_some((parts, written))
}

/// Whether a step of `main` has the name `name`.
fn bound(main: &Expr, name: &str) -> bool {
    matches!(main, Expr::Let(b, _) if b.iter().any(|(n, _)| &**n == name))
}

/// A file under this size is read by one thread, others reading the next ones; a larger one is shared by all of them.
pub(super) const SMALL: u64 = if cfg!(test) { 1 << 10 } else { 4 << 20 };
/// The files read ahead of the one handed over, for each thread, and their bytes at most.
const AHEAD: usize = 2;
const AHEAD_BYTES: u64 = 64 << 20;

/// A table of the list, whose query is the one at its place among [`parts`].
struct Part {
    query: Expr,
    /// The bytes of its file, and whether it is a text.
    bytes: u64,
    text: bool,
}

/// What a thread made of a table: its rows, chunk by chunk with the error values of each, its columns and how many rows; `None`:
/// the evaluator is to run the query.
pub(super) type Made = Option<Result<(Vec<(Chunk, Vec<usize>)>, TableData, usize), Error>>;

/// What a thread reads the table at a place by.
pub(super) type Reads<'w> = Box<dyn FnMut(usize) -> Made + 'w>;

impl Part {
    fn read(
        &self,
        interp: &mut Interp,
        opts: &SourceOptions,
        sink: CountSink<'_>,
        packed: bool,
    ) -> Option<Result<(TableData, usize), Error>> {
        match self.text {
            true => fastcsv::try_load_into(&self.query, interp, opts, Some(sink), packed),
            false => fastparquet::try_load_into(&self.query, interp, opts, Some(sink), packed),
        }
    }
}

/// Loads `main`, written `text`, file by file when it has the shape and there is a sink for the rows; `None` otherwise (the
/// caller evaluates it, and the chunks the sink received are void).
pub(super) fn try_load_into(
    (text, main): (&str, &Expr),
    interp: &mut Interp,
    opts: &SourceOptions,
    sink: Option<CountSink<'_>>,
    packed: bool,
) -> Option<Result<(TableData, usize), Error>> {
    let sink = sink?;
    // (the firewall follows the data of each step the evaluator runs)
    if interp.firewall.is_some() {
        return None;
    }
    let (queries, written) = parts(main, interp, opts)?;
    // every table is one read here, with the same columns, before any is read: columns of two types are
    // combined into one of any type, whatever their values
    let mut parts = Vec::with_capacity(queries.len());
    let mut first: Option<Columns> = None;
    for query in queries {
        let (text, (bytes, columns)) = match fastcsv::columns(&query, interp, opts) {
            Some(read) => (true, read),
            None => (false, fastparquet::columns(&query, interp, opts)?),
        };
        if first.as_ref().is_some_and(|first| *first != columns) {
            return None;
        }
        first.get_or_insert(columns);
        parts.push(Part { query, bytes, text });
    }
    // how far a load is, in bytes of text, is known when every file is a text
    let total: Option<u64> = parts.iter().map(|p| p.text.then_some(p.bytes)).sum();
    let mut before = 0u64;
    let mut rows = 0usize;
    let mut table = None;
    let mut at = 0usize;
    while let Some(part) = parts.get(at) {
        let small = parts.iter().skip(at).take_while(|p| p.bytes < SMALL).count();
        if written && small > 1 && csvscan::threads() > 1 {
            let mut given = |i: usize, made: Made| -> Option<Result<(), Error>> {
                let (chunks, columns, n) = match made? {
                    Ok(made) => made,
                    Err(Error::Value { .. }) => return None,
                    Err(e) => return Some(Err(e)),
                };
                for (mut chunk, errors) in chunks {
                    if let (Some((done, _)), Some(total)) = (chunk.read(), total) {
                        chunk.set_read(before.saturating_add(done).min(total), total);
                    }
                    if let Err(e) = sink(chunk, &errors) {
                        return Some(Err(e));
                    }
                }
                rows = rows.saturating_add(n);
                if let Err(e) = interp.check_rows(rows).and_then(|()| interp.tick(n as u64)) {
                    return fail(e);
                }
                before = before.saturating_add(parts.get(i).map_or(0, |p| p.bytes));
                table.get_or_insert(columns);
                Some(Ok(()))
            };
            let run = at..at.saturating_add(small);
            let sizes: Vec<u64> = parts.iter().map(|p| p.bytes).collect();
            let texts: Vec<bool> = parts.iter().map(|p| p.text).collect();
            let start = || reads((text, opts), (&sizes, &texts), packed);
            if let Err(e) = side_by_side(&sizes, run.clone(), &start, &mut given)? {
                return Some(Err(e));
            }
            at = run.end;
            continue;
        }
        let mut placed = |mut chunk: Chunk, errors: &[usize]| {
            if let (Some((done, _)), Some(total)) = (chunk.read(), total) {
                chunk.set_read(before.saturating_add(done).min(total), total);
            }
            sink(chunk, errors)
        };
        let (columns, n) = match part.read(interp, opts, &mut placed, packed)? {
            Ok(read) => read,
            // the evaluator says which row of them all an error is at
            Err(Error::Value { .. }) => return None,
            Err(e) => return Some(Err(e)),
        };
        rows = rows.saturating_add(n);
        if let Err(e) = interp.check_rows(rows) {
            return fail(e);
        }
        before = before.saturating_add(part.bytes);
        table.get_or_insert(columns);
        at = at.saturating_add(1);
    }
    table.map(|table| Ok((table, rows)))
}

/// What the threads that read files share.
#[derive(Default)]
struct Turn {
    /// The table read next, and those handed over.
    next: usize,
    handed: usize,
    /// The bytes of the files read and not handed over.
    bytes: u64,
    made: BTreeMap<usize, Made>,
    over: bool,
}

/// What a thread reads the queries of `text` by, whose files are of these sizes, a text or not.
fn reads<'w>(
    (text, opts): (&'w str, &'w SourceOptions),
    (sizes, texts): (&'w [u64], &'w [bool]),
    packed: bool,
) -> Reads<'w> {
    // (the queries hold what no other thread may: each makes them again from the text)
    let own = || {
        let (main, shared) = super::parsed(text, opts).ok()?;
        let mut interp = Interp::new(opts, shared);
        let (queries, _) = self::parts(&main, &mut interp, opts)?;
        Some((interp, queries))
    };
    let mut made_own = None;
    Box::new(move |at| {
        let (interp, queries) = made_own.get_or_insert_with(own).as_mut()?;
        let part = Part {
            query: queries.get(at)?.clone(),
            bytes: sizes.get(at).copied()?,
            text: texts.get(at).copied()?,
        };
        held(|sink| part.read(interp, opts, sink, packed))
    })
}

/// The rows `read` gives its sink, held: read by this thread alone.
pub(super) fn held(read: impl FnOnce(CountSink<'_>) -> Option<Result<(TableData, usize), Error>>) -> Made {
    let mut chunks = Vec::new();
    let mut sink = |chunk: Chunk, errors: &[usize]| {
        chunks.push((chunk, errors.to_vec()));
        Ok(())
    };
    let read = csvscan::alone(|| read(&mut sink))?;
    Some(read.map(|(columns, rows)| (chunks, columns, rows)))
}

/// Reads the tables at `run`, of files of these `sizes`, one a thread, and gives each to `take` in their order; `None` when a
/// table, or `take`, leaves the query to the evaluator.
pub(super) fn side_by_side<'w>(
    sizes: &[u64],
    run: Range<usize>,
    start: &(dyn Fn() -> Reads<'w> + Sync),
    take: &mut dyn FnMut(usize, Made) -> Option<Result<(), Error>>,
) -> Option<Result<(), Error>> {
    let threads = csvscan::threads().min(run.len());
    let shared = Mutex::new(Turn {
        next: run.start,
        handed: run.start,
        ..Turn::default()
    });
    let moved = Condvar::new();
    let locked = || shared.lock().unwrap_or_else(PoisonError::into_inner);
    let ends = bicraft_env::deadline::here();
    let size = |at: usize| sizes.get(at).copied().unwrap_or(0);
    let work = || {
        let _ends = bicraft_env::deadline::enter(ends.clone());
        let mut read = None;
        loop {
            let mut turn = locked();
            let at = loop {
                if turn.over || turn.next >= run.end {
                    return;
                }
                let ahead = turn.next.saturating_sub(turn.handed);
                if ahead == 0 || (ahead < threads.saturating_mul(AHEAD) && turn.bytes < AHEAD_BYTES) {
                    break turn.next;
                }
                turn = moved.wait(turn).unwrap_or_else(PoisonError::into_inner);
            };
            turn.next = at.saturating_add(1);
            turn.bytes = turn.bytes.saturating_add(size(at));
            drop(turn);
            let one = || read.get_or_insert_with(start)(at);
            let made = catch_unwind(AssertUnwindSafe(one)).unwrap_or(None);
            locked().made.insert(at, made);
            moved.notify_all();
        }
    };
    std::thread::scope(|scope| {
        // on every way out, `take` panicking too: the scope waits for the threads
        let _over = Over(&shared, &moved);
        for _ in 0..threads {
            let thread = std::thread::Builder::new()
                .name("bicraft-combine".into())
                .stack_size(super::EVAL_STACK);
            bicraft_env::threads::let_go_in(scope, thread, work).ok()?;
        }
        for at in run.clone() {
            let mut turn = locked();
            let made = loop {
                if let Some(made) = turn.made.remove(&at) {
                    break made;
                }
                turn = moved.wait(turn).unwrap_or_else(PoisonError::into_inner);
            };
            drop(turn);
            if let Err(e) = take(at, made)? {
                return Some(Err(e));
            }
            let mut turn = locked();
            turn.handed = at.saturating_add(1);
            turn.bytes = turn.bytes.saturating_sub(size(at));
            drop(turn);
            moved.notify_all();
        }
        Some(Ok(()))
    })
}

/// Tells the threads that no table is wanted any more once dropped.
struct Over<'t>(&'t Mutex<Turn>, &'t Condvar);

impl Drop for Over<'_> {
    fn drop(&mut self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).over = true;
        self.1.notify_all();
    }
}
