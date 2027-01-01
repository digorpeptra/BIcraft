//! Power Query (M) evaluation.
//!
//! Role: evaluate m-expression
//!
//! A small, sandboxed evaluator for the subset of the M language that agents
//! and Power BI Desktop commonly write: `let`/`in`, records, lists, `each`,
//! functions, `if`, `try`/`otherwise`, the operators, typed `#table` literals,
//! Desktop's compressed "Enter data" tables, and the common `Table.*`,
//! `List.*`, `Text.*`, `Number.*`, `Date.*` library functions (see
//! `docs/formats/data-sources.md` for the list).
//!
//! Evaluation is pure: there is no network, environment or clock access, and
//! files are read only under the explicit [`SourceOptions::file_roots`].
//! Anything outside the supported surface is [`Error::UnsupportedSource`]
//! naming the function. Steps, time, nesting, rows and text sizes are capped by
//! [`crate::Limits`].

mod ast;
pub mod by_example;
mod catalog;
mod check;
mod coded;
mod cols;
mod coltypes;
mod convert;
mod csvrows;
mod decimal;
mod described;
pub mod entered;
mod eval;
mod fastcell;
mod fastcombine;
mod fastcsv;
mod fastdb;
mod fastdelta;
pub use fastcsv::Sink;
mod fastexcel;
mod fastjson;
mod fastliteral;
mod fastload;
mod fastparquet;
mod fastremote;
mod fields;
mod firewall;
pub mod folding;
mod format;
mod held;
pub use held::let_go;
mod hijri;
mod json;
mod lexer;
mod lib;
pub(crate) use lib::misc::decode_part as decode_page;
pub mod lineage;
pub mod local_sql;
pub mod navigate;
pub mod odbc_drivers;
pub mod oledb_providers;
mod packed;
mod parquetwork;
mod parser;
mod remote;
pub mod scan;
mod settled;
pub mod shape;
pub mod signature;
pub mod sources;
pub mod step_names;
pub mod steps;
pub mod transform;
pub mod transform_more;
pub mod transform_parse;
mod value;
mod wire;
pub mod workbooks;
pub use wire::{ChunkMaker, ColumnChunk, ColumnChunks, Handed, MadeChunks, ValueWriter};
mod written;
mod xml;

use std::collections::HashMap;
use std::rc::Rc;

pub use catalog::{LibraryName, identifier, library_name};
pub use check::{Analysis, Call, Compared, Parameter, Reference, SyntaxError, analyze, analyze_all};
pub use eval::reuse::{CANCELLED, Cancel, Report as StepReport, StepReuse, StepStore};
pub use format::{FormatError, FormatOptions, MAX_INDENT_WIDTH, format};

use crate::value::{self as cv, Coercion};
use crate::{CellValue, ColumnData, DataType, Error, Limits, SourceOptions, TableData};
use value::{Facet, Flow, Kind, MType, Num, Table, Value};

/// Stack size of the evaluation thread: deep but bounded recursion
/// (`Limits::max_eval_depth`) must never overflow the caller's stack.
const EVAL_STACK: usize = 256 << 20;

/// Loads a Power Query expression with no file access and no shared queries.
pub fn load_m(expression: &str, limits: &Limits) -> Result<TableData, Error> {
    load_m_with(
        expression,
        &SourceOptions {
            limits: *limits,
            ..SourceOptions::default()
        },
    )
}

/// Evaluates a Power Query expression (a partition source) to table data.
///
/// The expression may reference the named expressions in
/// [`SourceOptions::shared`] (other queries, parameters). It runs on a
/// dedicated thread with a large stack; every cap in [`Limits`] applies.
pub fn load_m_with(expression: &str, opts: &SourceOptions) -> Result<TableData, Error> {
    opts.limits.check_bytes(expression.len(), "M expression")?;
    for (name, e) in &opts.shared {
        opts.limits
            .check_bytes(e.len(), &format!("M expression `{name}`"))?;
    }
    let expr = expression.to_string();
    let opts = opts.clone();
    on_eval_thread(move || {
        let data = evaluate(&expr, &opts)?;
        if let Some(trace) = &opts.trace {
            trace.unread(data.columns().iter().map(|c| c.name.as_str()), &data.errors);
        }
        Ok(data)
    })
}

/// A foreign key among the queries given to [`source_keys`], by their index: the query whose
/// table holds it, its source columns in key order, the query whose table it references and the
/// referenced source columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceKey {
    pub from: usize,
    pub columns: Vec<String>,
    pub to: usize,
    pub to_columns: Vec<String>,
}

/// The queries [`source_keys`] passed over: each one's index and why.
pub type Passed = Vec<(usize, String)>;

/// The foreign keys among the tables `expressions` evaluate to (partition queries), read from
/// their sources' catalogs as `Tables.GetRelationships` reads them, the queries evaluated
/// together so that equal connector calls are one connection; no row is fetched. A query that
/// fails, is not a connector's table as navigated, or whose connector reads no foreign keys gives
/// none and is listed with why, by index (never an error: the keys are a load's extra).
pub fn source_keys(expressions: &[String], opts: &SourceOptions) -> Result<(Vec<SourceKey>, Passed), Error> {
    for e in expressions {
        opts.limits.check_bytes(e.len(), "M expression")?;
    }
    let exprs = expressions.to_vec();
    let opts = opts.clone();
    on_eval_thread(move || {
        let mut shared = Vec::with_capacity(opts.shared.len());
        for (name, text) in &opts.shared {
            let e = parse_shared(name, text, &opts.limits)?;
            shared.push((Rc::<str>::from(name.as_str()), Rc::new(e)));
        }
        let mut interp = eval::Interp::new(&opts, shared);
        let mut tables = Vec::with_capacity(exprs.len());
        let mut passed = Vec::new();
        for (i, text) in exprs.iter().enumerate() {
            let v = parser::parse(text, &opts.limits)
                .map_err(|e| e.to_string())
                .and_then(|main| {
                    interp
                        .eval(&main, &None)
                        .and_then(Value::check)
                        .map_err(|f| flow_error(f).to_string())
                });
            match v {
                Ok(Value::Remote(r)) => tables.push(Some(r)),
                Ok(_) => tables.push(None),
                Err(e) => {
                    passed.push((i, e));
                    tables.push(None);
                }
            }
        }
        let (keys, more) = remote::keys_among(&mut interp, &tables).map_err(flow_error)?;
        passed.extend(more);
        passed.sort_by_key(|(i, _)| *i);
        let keys = keys
            .into_iter()
            .map(|(from, columns, to, to_columns)| SourceKey {
                from,
                columns,
                to,
                to_columns,
            })
            .collect();
        Ok((keys, passed))
    })
}

/// The fields of the cube `expression` evaluates to, a connector's cube as navigated
/// ([`crate::connect::Source::cube_fields`]): its dimensions, hierarchies, levels and measures,
/// no row read. Any other value, or a connector that does not list them, is an error.
pub fn cube_fields(expression: &str, opts: &SourceOptions) -> Result<crate::connect::CubeFields, Error> {
    opts.limits.check_bytes(expression.len(), "M expression")?;
    let expr = expression.to_string();
    let opts = opts.clone();
    on_eval_thread(move || {
        let main = parser::parse(&expr, &opts.limits)?;
        let mut interp = eval::Interp::new(&opts, Vec::new());
        let v = interp
            .eval(&main, &None)
            .and_then(Value::check)
            .map_err(flow_error)?;
        remote::cube_fields(&mut interp, &v)
            .map_err(flow_error)?
            .ok_or_else(|| {
                Error::UnsupportedSource(
                    "the query is not a connector's cube as navigated, whose fields bicraft can list".into(),
                )
            })
    })
}

/// What [`load_m_chunked`] did with a query's rows.
#[derive(Debug)]
pub enum Chunked {
    /// The rows went to the sink in chunks (the CSV fast path block by block, the Parquet one
    /// row group by row group): the table's columns without rows, and how many rows the chunks
    /// held.
    Streamed { columns: TableData, rows: usize },
    /// The query was evaluated whole: its table, whose columns are packed as
    /// [`load_m_chunks`] says. Any chunk the sink received before is void.
    Whole(crate::Chunk),
}

/// [`load_m_with`] that hands the rows to `sink` in chunks of consecutive rows (one table of
/// the same columns each) when the query takes the CSV fast path
/// (`docs/formats/data-sources.md`, *Fast CSV loading*) or the Parquet one
/// (`docs/formats/parquet.md`, *Large files*), so a large file is never held whole; other
/// queries are evaluated whole. The result, errors included, is [`load_m_with`]'s: an
/// error found after some chunks (a value error, a limit) fails the whole load, and the caller
/// drops what its sink kept. An error the sink returns stops the load, unless the rows it refused
/// lacked a column that later rows of a sheet add: the query is then evaluated
/// ([`Chunked::Whole`]).
pub fn load_m_chunked(
    expression: &str,
    opts: &SourceOptions,
    sink: fastcsv::Sink<'_>,
) -> Result<Chunked, Error> {
    let mut cells = |chunk: crate::Chunk| sink(chunk.into_table()?);
    chunked(expression, opts, false, true, &mut cells)
}

/// Receives the rows of a table in consecutive chunks whose columns may be packed
/// ([`crate::Values`]).
pub type ChunkSink<'s> = &'s mut (dyn FnMut(crate::Chunk) -> Result<(), Error> + Send);

/// [`load_m_chunked`] whose chunks may hold packed columns: the CSV and Parquet fast paths hand a
/// text column whose values repeat as its distinct values and codes, and whole numbers, currency,
/// doubles and dates as one machine number per row, built on their worker threads. A query evaluated
/// whole gives the columns its steps hold as distinct values and codes. Everything else is
/// [`load_m_chunked`]'s.
pub fn load_m_chunks(expression: &str, opts: &SourceOptions, sink: ChunkSink<'_>) -> Result<Chunked, Error> {
    chunked(expression, opts, true, true, sink)
}

/// [`load_m_chunks`]; `packed`: whether the columns may be packed; `pieces`: whether a query the fast paths leave may
/// be evaluated a piece at a time ([`in_pieces`]).
fn chunked(
    expression: &str,
    opts: &SourceOptions,
    packed: bool,
    pieces: bool,
    sink: ChunkSink<'_>,
) -> Result<Chunked, Error> {
    opts.limits.check_bytes(expression.len(), "M expression")?;
    for (name, e) in &opts.shared {
        opts.limits
            .check_bytes(e.len(), &format!("M expression `{name}`"))?;
    }
    let opts = opts.clone();
    let ends = bicraft_env::deadline::here();
    std::thread::scope(|scope| {
        let handle = std::thread::Builder::new()
            .name("bicraft-m".into())
            .stack_size(EVAL_STACK)
            .spawn_scoped(scope, move || {
                let _ends = bicraft_env::deadline::enter(ends.clone());
                if let Some(literal) = fastliteral::load(expression, &opts, packed) {
                    return literal.map(Chunked::Whole);
                }
                let (main, shared) = parsed(expression, &opts)?;
                let restart = || opts.rows_read.iter().for_each(crate::RowsRead::restart);
                let read = |t: &crate::Chunk| opts.rows_read.iter().for_each(|r| r.add(t.row_count()));
                let mut interp = eval::Interp::new(&opts, shared.clone());
                let mut errors = Vec::new();
                let mut counted = |t: crate::Chunk, more: &[usize]| {
                    crate::tally(&mut errors, more);
                    read(&t);
                    sink(t)
                };
                let told = |columns: &TableData, errors: &[usize]| {
                    if let Some(trace) = &opts.trace {
                        trace.unread(columns.columns().iter().map(|c| c.name.as_str()), errors);
                    }
                };
                if let Some(r) = try_fast(
                    (expression, &main),
                    &mut interp,
                    &opts,
                    Some(&mut counted),
                    packed,
                ) {
                    let (columns, rows) = r?;
                    told(&columns, &errors);
                    return Ok(Chunked::Streamed { columns, rows });
                }
                drop(interp);
                restart();
                // files read a piece at a time through any steps
                let mut errors = Vec::new();
                let mut counted = |t: crate::Chunk, more: &[usize]| {
                    crate::tally(&mut errors, more);
                    sink(t)
                };
                if pieces && let Some(r) = in_pieces(&main, &shared, &opts, &mut counted, packed) {
                    let (columns, rows) = r?;
                    told(&columns, &errors);
                    return Ok(Chunked::Streamed { columns, rows });
                }
                // a connector's folded query streams too, and one a type step ends
                restart();
                let mut interp = eval::Interp::new(&opts, shared.clone());
                let mut errors = Vec::new();
                let mut counted = |t: crate::Chunk, more: &[usize]| {
                    crate::tally(&mut errors, more);
                    read(&t);
                    sink(t)
                };
                let typed = fastremote::typed(&main, &mut interp, &opts, Some(&mut counted));
                let made = match typed {
                    Some(r) => r?,
                    None if pieces => match of_connector(&main, &shared, &opts, &mut counted, packed)? {
                        Some(made) => made,
                        None => {
                            restart();
                            let mut interp = eval::Interp::new(&opts, shared);
                            fastremote::evaluate(&main, &mut interp, !opts.strict_errors, Some(&mut counted))?
                        }
                    },
                    None => {
                        let mut interp = eval::Interp::new(&opts, shared);
                        fastremote::evaluate(&main, &mut interp, !opts.strict_errors, Some(&mut counted))?
                    }
                };
                match made {
                    fastremote::Outcome::Streamed(columns, rows) => {
                        told(&columns, &errors);
                        Ok(Chunked::Streamed { columns, rows })
                    }
                    fastremote::Outcome::Whole(t) => {
                        if let Some(trace) = &opts.trace {
                            let kept = t.columns.iter().filter(|c| !unloaded(c));
                            trace.unread(kept.map(|c| &*c.name), &error_counts(&t));
                        }
                        to_chunk(&t, !opts.strict_errors, packed && !opts.by_rows).map(Chunked::Whole)
                    }
                }
            });
        match handle {
            Ok(h) => h
                .join()
                .unwrap_or_else(|_| Err(Error::LimitExceeded("M evaluation aborted".into()))),
            Err(e) => Err(Error::LimitExceeded(format!(
                "could not start the M evaluation thread: {e}"
            ))),
        }
    })
}

/// [`load_m_chunks`] by the fast paths, or whole: what their tests compare.
#[cfg(test)]
fn fast_chunks(expression: &str, opts: &SourceOptions, sink: ChunkSink<'_>) -> Result<Chunked, Error> {
    chunked(expression, opts, true, false, sink)
}

/// [`load_m_chunked`] by the fast paths, or whole.
#[cfg(test)]
fn fast_chunked(expression: &str, opts: &SourceOptions, sink: fastcsv::Sink<'_>) -> Result<Chunked, Error> {
    let mut cells = |chunk: crate::Chunk| sink(chunk.into_table()?);
    chunked(expression, opts, false, false, &mut cells)
}

/// The rows of `main` handed to `sink` as its files are read (`eval::pieces`); `None`: the evaluator loads it, and the
/// chunks the sink received are void.
fn in_pieces(
    main: &ast::Expr,
    shared: &[(Rc<str>, Rc<ast::Expr>)],
    opts: &SourceOptions,
    sink: fastcsv::CountSink<'_>,
    packed: bool,
) -> Option<Result<(TableData, usize), Error>> {
    if opts.strict_errors || opts.reuse.is_some() {
        return None;
    }
    let mut interp = eval::Interp::new(opts, shared.to_vec());
    settled(opts, sink, packed, &mut interp, |interp, out| {
        eval::pieces::stream(main, interp, out)
    })
}

/// [`in_pieces`] of a query of a connector, its rows read as the source gives them through the steps the source does
/// not take; one whose steps it all takes, as [`fastremote::evaluate`] reads it.
fn of_connector(
    main: &ast::Expr,
    shared: &[(Rc<str>, Rc<ast::Expr>)],
    opts: &SourceOptions,
    sink: fastcsv::CountSink<'_>,
    packed: bool,
) -> Result<Option<fastremote::Outcome>, Error> {
    use eval::pieces::Connected;
    if opts.strict_errors || opts.reuse.is_some() || opts.connectors.is_empty() {
        return Ok(None);
    }
    let mut interp = eval::Interp::new(opts, shared.to_vec());
    let mut value = None;
    let given = settled(
        opts,
        &mut *sink,
        packed,
        &mut interp,
        |interp, out| match eval::pieces::of_connector(main, interp, out)? {
            Connected::Value(v) => {
                value = Some(v);
                None
            }
            Connected::Given(done) => Some(done),
        },
    );
    match (value, given) {
        (Some(v), _) => fastremote::value(&mut interp, v, !opts.strict_errors, Some(sink)).map(Some),
        (None, Some(given)) => given.map(|(t, rows)| Some(fastremote::Outcome::Streamed(t, rows))),
        (None, None) => Ok(None),
    }
}

/// Who takes the pieces of a table.
type Pieces<'p> = &'p mut dyn FnMut(&mut eval::Interp, Rc<value::Table>) -> Result<(), eval::pieces::Halt>;

/// The pieces `stream` gives, on their way to `sink`; `None`: they are void.
fn settled(
    opts: &SourceOptions,
    sink: fastcsv::CountSink<'_>,
    packed: bool,
    interp: &mut eval::Interp,
    stream: impl FnOnce(&mut eval::Interp, Pieces<'_>) -> Option<Result<(), Error>>,
) -> Option<Result<(TableData, usize), Error>> {
    use eval::pieces::Halt;
    use settled::{Refused, Settling};
    let refused = |r: Refused| match r {
        Refused::Back => Halt::Back,
        Refused::Error(e) => Halt::Fail(e),
    };
    // (the pieces kept for the types of their columns are handed over once the evaluation is done)
    let cancel = opts.cancel.clone().unwrap_or_else(|| Cancel::new(Vec::new()));
    let mut sink = |chunk: crate::Chunk, errors: &[usize]| {
        if cancel.is_raised() {
            return Err(Error::LimitExceeded(CANCELLED.into()));
        }
        sink(chunk, errors)
    };
    let mut to = Settling::new(&mut sink, true, packed);
    let most = opts.limits.max_rows;
    let done = stream(interp, &mut |interp, t| {
        to.take(interp, &t).map_err(refused)?;
        if to.rows() > most {
            return Err(Halt::Fail(Error::LimitExceeded(format!("more than {most} rows"))));
        }
        Ok(())
    })?;
    if let Err(e) = done {
        return Some(Err(e));
    }
    match to.finish(interp) {
        Ok(made) => Some(Ok(made)),
        Err(Refused::Back) => None,
        Err(Refused::Error(e)) => Some(Err(e)),
    }
}

/// [`load_m_with`], also counting each column's error values (loaded as blanks, whatever
/// [`SourceOptions::strict_errors`] says): the Power Query editor's column quality. The CSV fast
/// path is not taken, so a value that does not convert is counted as an error.
pub fn load_m_counting_errors(
    expression: &str,
    opts: &SourceOptions,
) -> Result<(TableData, Vec<usize>), Error> {
    opts.limits.check_bytes(expression.len(), "M expression")?;
    for (name, e) in &opts.shared {
        opts.limits
            .check_bytes(e.len(), &format!("M expression `{name}`"))?;
    }
    let expr = expression.to_string();
    let opts = opts.clone();
    on_eval_thread(move || {
        let t = evaluate_table(&expr, &opts)?;
        let errors = error_counts(&t);
        let shown = SourceOptions {
            strict_errors: false,
            ..opts
        };
        Ok((shown_table(&t, &shown)?, errors))
    })
}

/// Receives a query's rows in chunks of consecutive rows (one table of the same columns each)
/// with the error values each column held (loaded as blanks). `restart` is true when the
/// chunks received before are void: the query is read again from its start.
pub type CountingSink<'s> = &'s mut (dyn FnMut(TableData, &[usize], bool) -> Result<(), Error> + Send);

/// Reads every row of a query once, handing them to `sink` in chunks with each column's error
/// count, and returns the query's columns (without rows) and the rows read: the Power Query
/// editor's profile of the entire data set.
///
/// A query the fast paths stream (a CSV file, `docs/formats/data-sources.md` *Fast CSV
/// loading*; a Parquet file, `docs/formats/parquet.md` *Large files*), or a connector's folded
/// query (`Source::fetch_chunked`, as the refresh reads it), is read chunk by chunk and never
/// held: the row cap ([`Limits::max_rows`]) does not apply to it, every other cap and the memory
/// budget do. Any other query is evaluated whole under every cap, as
/// [`load_m_counting_errors`] does, and given as one chunk.
pub fn load_m_streamed_counting(
    expression: &str,
    opts: &SourceOptions,
    sink: CountingSink<'_>,
) -> Result<(TableData, usize), Error> {
    opts.limits.check_bytes(expression.len(), "M expression")?;
    for (name, e) in &opts.shared {
        opts.limits
            .check_bytes(e.len(), &format!("M expression `{name}`"))?;
    }
    let opts = opts.clone();
    let ends = bicraft_env::deadline::here();
    std::thread::scope(|scope| {
        let handle = std::thread::Builder::new()
            .name("bicraft-m".into())
            .stack_size(EVAL_STACK)
            .spawn_scoped(scope, move || {
                let _ends = bicraft_env::deadline::enter(ends.clone());
                let (main, shared) = parsed(expression, &opts)?;
                // nothing is kept: the rows are not capped
                let mut streamed = opts.clone();
                streamed.limits.max_rows = usize::MAX;
                let mut interp = eval::Interp::new(&streamed, shared.clone());
                let mut first = true;
                let mut chunks = |t: crate::Chunk, errors: &[usize]| -> Result<(), Error> {
                    let restart = std::mem::take(&mut first);
                    sink(t.into_table()?, errors, restart)
                };
                if let Some(r) = try_fast(
                    (expression, &main),
                    &mut interp,
                    &streamed,
                    Some(&mut chunks),
                    false,
                ) {
                    return r;
                }
                drop(interp);
                // a connector's folded query streams too, as the refresh reads it (G140): its
                // rows are counted as they arrive, never held
                let mut interp = eval::Interp::new(&opts, shared.clone());
                let v = interp.eval(&main, &None).map_err(flow_error)?;
                if remote::streamable(&v).is_some() {
                    // nothing is kept: the rows are not capped
                    interp.limits.max_rows = usize::MAX;
                }
                let streamed = fastremote::value(&mut interp, v, true, Some(&mut chunks));
                match streamed {
                    Ok(fastremote::Outcome::Streamed(columns, rows)) => Ok((columns, rows)),
                    Ok(fastremote::Outcome::Whole(t)) => {
                        let errors = error_counts(&t);
                        let data = to_table_data(&t, true)?;
                        drop(t);
                        let rows = data.row_count();
                        let columns = without_rows(&data)?;
                        sink(data, &errors, true)?;
                        Ok((columns, rows))
                    }
                    // the streamed rows' conversions are the evaluator's, so is their error
                    Err(e) => Err(e),
                }
            });
        match handle {
            Ok(h) => h
                .join()
                .unwrap_or_else(|_| Err(Error::LimitExceeded("M evaluation aborted".into()))),
            Err(e) => Err(Error::LimitExceeded(format!(
                "could not start the M evaluation thread: {e}"
            ))),
        }
    })
}

/// The columns of `d`, without its rows.
fn without_rows(d: &TableData) -> Result<TableData, Error> {
    let columns = d
        .columns()
        .iter()
        .map(|c| ColumnData {
            name: c.name.clone(),
            data_type: c.data_type,
            values: Vec::new(),
        })
        .collect();
    let mut out = TableData::new(columns)?;
    out.set_date_kinds((0..d.columns().len()).map(|i| d.date_kind(i)).collect());
    out.set_left_out(d.left_out().to_vec());
    Ok(out)
}

/// The error values of each column of `t` that a load keeps.
fn error_counts(t: &Table) -> Vec<usize> {
    t.rows.read_whole();
    if let Some(cols) = t.rows.held_cols() {
        let errors = |c: &cols::Cells| {
            let odd = c.odd().iter().zip(c.odd_rows());
            odd.filter(|(v, _)| matches!(v, Value::Error(_)))
                .map(|(_, n)| n)
                .sum()
        };
        return cols
            .iter()
            .zip(&t.columns)
            .filter(|(_, c)| !unloaded(c))
            .map(|(c, _)| c.cells().map_or(0, |c| errors(&c)))
            .collect();
    }
    t.columns
        .iter()
        .enumerate()
        .filter(|(_, c)| !unloaded(c))
        .map(|(ci, _)| {
            t.rows
                .iter()
                .filter(|r| matches!(r.get(ci), Some(Value::Error(_))))
                .count()
        })
        .collect()
}

/// A fast path: the table of a query of its shape, or `None` for the evaluator.
type FastPath = fn(
    &ast::Expr,
    &mut eval::Interp,
    &SourceOptions,
    Option<fastcsv::CountSink<'_>>,
) -> Option<Result<(TableData, usize), Error>>;

/// The fast paths (CSV, Parquet, Excel, JSON, database files) for `main`, when one has its shape. `packed`:
/// whether the Parquet one may hand packed columns ([`load_m_chunks`]).
fn try_fast(
    (text, main): (&str, &ast::Expr),
    interp: &mut eval::Interp,
    opts: &SourceOptions,
    mut sink: Option<fastcsv::CountSink<'_>>,
    packed: bool,
) -> Option<Result<(TableData, usize), Error>> {
    let csv = fastcsv::try_load_into(
        main,
        interp,
        opts,
        sink.as_mut().map(|s| &mut **s as fastcsv::CountSink<'_>),
        packed,
    );
    if csv.is_some() {
        return csv;
    }
    let parquet = fastparquet::try_load_into(
        main,
        interp,
        opts,
        sink.as_mut().map(|s| &mut **s as fastcsv::CountSink<'_>),
        packed,
    );
    if parquet.is_some() {
        return parquet;
    }
    let combined = fastcombine::try_load_into(
        (text, main),
        interp,
        opts,
        sink.as_mut().map(|s| &mut **s as fastcsv::CountSink<'_>),
        packed,
    );
    if combined.is_some() {
        return combined;
    }
    let delta = fastdelta::try_load_into(
        main,
        interp,
        opts,
        sink.as_mut().map(|s| &mut **s as fastcsv::CountSink<'_>),
        packed,
    );
    if delta.is_some() {
        return delta;
    }
    let paths: [FastPath; 3] = [
        fastexcel::try_load_into,
        fastjson::try_load_into,
        fastdb::try_load_into,
    ];
    paths.iter().find_map(|path| {
        let sink = sink.as_mut().map(|s| &mut **s as fastcsv::CountSink<'_>);
        path(main, interp, opts, sink)
    })
}

/// The longest text, in bytes, whose tree any thread has the stack for: `1+1+1` is half as high as it is long.
const SHORT: usize = 4096;

/// Runs `f`, which parses the expression `text` and goes through its tree: here when the text is short, as nearly all are, else on
/// a thread with a large stack.
fn with_room<T: Send>(text: &str, f: impl FnOnce() -> Result<T, Error> + Send) -> Result<T, Error> {
    if text.len() <= SHORT {
        return f();
    }
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new()
            .name("bicraft-m-text".into())
            .stack_size(EVAL_STACK);
        let failed = |why: String| Err(Error::LimitExceeded(why));
        match thread.spawn_scoped(scope, f) {
            Ok(h) => h
                .join()
                .unwrap_or_else(|_| failed("reading the M expression was aborted".into())),
            Err(e) => failed(format!(
                "could not start the thread that reads the M expression: {e}"
            )),
        }
    })
}

/// Runs `f` on a dedicated evaluation thread with a large stack (a panic there is an error).
fn on_eval_thread<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    let ends = bicraft_env::deadline::here();
    let failed = std::sync::Arc::new(crate::connect::FailureRelay::default());
    let relay = std::sync::Arc::clone(&failed);
    let handle = std::thread::Builder::new()
        .name("bicraft-m".into())
        .stack_size(EVAL_STACK)
        .spawn(move || {
            let _ends = bicraft_env::deadline::enter(ends.clone());
            relay.within(f)
        });
    let made = match handle {
        Ok(h) => h
            .join()
            .unwrap_or_else(|_| Err(Error::LimitExceeded("M evaluation aborted".into()))),
        Err(e) => Err(Error::LimitExceeded(format!(
            "could not start the M evaluation thread: {e}"
        ))),
    };
    failed.arrived();
    made
}

fn evaluate(expression: &str, opts: &SourceOptions) -> Result<TableData, Error> {
    evaluate_with(expression, opts, true)
}

/// The parsed expression and shared queries.
type Parsed = (ast::Expr, Vec<(Rc<str>, Rc<ast::Expr>)>);

fn parsed(expression: &str, opts: &SourceOptions) -> Result<Parsed, Error> {
    let main = mark_step_cycles(parser::parse(expression, &opts.limits)?);
    let mut shared = Vec::with_capacity(opts.shared.len());
    for (name, text) in &opts.shared {
        let e = mark_step_cycles(parse_shared(name, text, &opts.limits)?);
        shared.push((Rc::<str>::from(name.as_str()), Rc::new(e)));
    }
    unnamed_as_null(&main, &mut shared);
    Ok((main, shared))
}

/// The shared queries `main` never names, directly or through the queries it names, as null:
/// Power BI Desktop 2.160.1233.0's refresh gives them, read through `#shared`, `#sections` or an
/// environment record built from them, as null fields (their names stay listed).
fn unnamed_as_null(main: &ast::Expr, shared: &mut [(Rc<str>, Rc<ast::Expr>)]) {
    let mut named = vec![false; shared.len()];
    let mut todo: Vec<Vec<check::Reference>> = vec![check::free_references(main, &[])];
    while let Some(refs) = todo.pop() {
        for r in refs {
            // the first query of that name, as a reference by name finds it
            let hit = shared.iter().position(|(n, _)| **n == *r.name);
            if let Some(i) = hit
                && let Some(seen) = named.get_mut(i)
                && !*seen
            {
                *seen = true;
                if let Some((_, e)) = shared.get(i) {
                    todo.push(check::free_references(e, &[]));
                }
            }
        }
    }
    for ((_, e), named) in shared.iter_mut().zip(named) {
        if !named {
            *e = Rc::new(ast::Expr::Const(Value::Null));
        }
    }
}

/// `e` with each step of its outermost `let` that lies on a cycle of two or more steps (one names
/// another that names it back, through functions too, with `@` or not) made an
/// [`ast::Expr::StepCycle`]: Power BI Desktop 2.160.1233.0 fails a query reading such a step with
/// the cyclic-reference error, which a `try` in another step does not catch, while the same
/// functions in a nested `let` or a record call each other freely (docs/formats/data-sources.md,
/// *Names and scopes in Power BI Desktop*). A step naming only itself is not a cycle here.
fn mark_step_cycles(e: ast::Expr) -> ast::Expr {
    let ast::Expr::Let(bindings, body) = e else {
        return e;
    };
    let index: HashMap<&str, usize> = bindings
        .iter()
        .enumerate()
        .rev()
        .map(|(i, (n, _))| (&**n, i))
        .collect();
    let deps: Vec<Vec<usize>> = bindings
        .iter()
        .enumerate()
        .map(|(i, (_, x))| {
            let mut d: Vec<usize> = check::free_references(x, &[])
                .iter()
                .filter_map(|r| index.get(r.name.as_str()).copied())
                .filter(|&j| j != i)
                .collect();
            d.sort_unstable();
            d.dedup();
            d
        })
        .collect();
    let cyclic = in_cycles(&deps);
    if !cyclic.iter().any(|&c| c) {
        return ast::Expr::Let(bindings, body);
    }
    let marked: Vec<(Rc<str>, Rc<ast::Expr>)> = bindings
        .iter()
        .zip(cyclic)
        .map(|((n, x), c)| {
            let x = if c {
                Rc::new(ast::Expr::StepCycle)
            } else {
                Rc::clone(x)
            };
            (Rc::clone(n), x)
        })
        .collect();
    ast::Expr::Let(Rc::new(marked), body)
}

/// Which nodes of the graph `deps` (each node's successors) lie in a strongly connected component
/// of two or more nodes (Tarjan's algorithm with an explicit stack: no recursion).
fn in_cycles(deps: &[Vec<usize>]) -> Vec<bool> {
    let n = deps.len();
    let mut index = vec![usize::MAX; n];
    let mut low = vec![0usize; n];
    let mut on_stack = vec![false; n];
    let mut stack: Vec<usize> = Vec::new();
    let mut out = vec![false; n];
    let mut next = 0usize;
    for root in 0..n {
        if index.get(root) != Some(&usize::MAX) {
            continue;
        }
        // (node, position of the next successor to visit)
        let mut work: Vec<(usize, usize)> = vec![(root, 0)];
        while let Some(&mut (v, ref mut at)) = work.last_mut() {
            if *at == 0 && index.get(v) == Some(&usize::MAX) {
                if let (Some(iv), Some(lv), Some(sv)) =
                    (index.get_mut(v), low.get_mut(v), on_stack.get_mut(v))
                {
                    *iv = next;
                    *lv = next;
                    *sv = true;
                }
                next = next.saturating_add(1);
                stack.push(v);
            }
            let succ = deps.get(v).and_then(|d| d.get(*at)).copied();
            *at = at.saturating_add(1);
            match succ {
                Some(w) if index.get(w) == Some(&usize::MAX) => work.push((w, 0)),
                Some(w) => {
                    if on_stack.get(w) == Some(&true) {
                        let iw = index.get(w).copied().unwrap_or(usize::MAX);
                        if let Some(lv) = low.get_mut(v) {
                            *lv = (*lv).min(iw);
                        }
                    }
                }
                None => {
                    work.pop();
                    let lv = low.get(v).copied().unwrap_or(0);
                    if let Some(&(u, _)) = work.last()
                        && let Some(lu) = low.get_mut(u)
                    {
                        *lu = (*lu).min(lv);
                    }
                    if index.get(v) == Some(&lv) {
                        let mut members = Vec::new();
                        while let Some(w) = stack.pop() {
                            if let Some(s) = on_stack.get_mut(w) {
                                *s = false;
                            }
                            members.push(w);
                            if w == v {
                                break;
                            }
                        }
                        if members.len() > 1 {
                            for w in members {
                                if let Some(o) = out.get_mut(w) {
                                    *o = true;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

/// The shared query `name`'s text parsed. One that does not parse is an expression raising its
/// syntax error, read only when the query is (Expression.SyntaxError): the queries that do not
/// read it, through `#shared` and `#sections` too, still run. A size cap stays an error at once.
fn parse_shared(name: &str, text: &str, limits: &Limits) -> Result<ast::Expr, Error> {
    match parser::parse(text, limits) {
        Err(e @ Error::LimitExceeded(_)) => Err(e),
        Err(e) => {
            let error = Value::record(vec![
                ("Reason", Value::text("Expression.SyntaxError")),
                ("Message", Value::text(format!("The query `{name}`: {e}"))),
            ]);
            Ok(ast::Expr::Error(Box::new(ast::Expr::Const(error))))
        }
        ok => ok,
    }
}

/// An evaluation's error as [`Error`], as [`finish_table`] says it.
fn flow_error(f: Flow) -> Error {
    match f {
        Flow::Fatal(e) => e,
        Flow::Err(e) => Error::Evaluation {
            reason: e.reason.clone(),
            message: e.told(),
        },
    }
}

/// An evaluation's outcome as a table.
fn finish_table(r: Result<Value, Flow>) -> Result<Rc<Table>, Error> {
    let v = r.map_err(flow_error)?;
    match v {
        Value::Table(t) => Ok(t),
        other => Err(Error::UnsupportedSource(format!(
            "the M expression evaluates to a {} value, not a table",
            other.type_name()
        ))),
    }
}

/// The table an expression evaluates to, without the CSV fast path.
fn evaluate_table(expression: &str, opts: &SourceOptions) -> Result<Rc<Table>, Error> {
    let (main, shared) = parsed(expression, opts)?;
    evaluate_parsed(&main, shared, opts)
}

fn evaluate_parsed(
    main: &ast::Expr,
    shared: Vec<(Rc<str>, Rc<ast::Expr>)>,
    opts: &SourceOptions,
) -> Result<Rc<Table>, Error> {
    let mut interp = eval::Interp::new(opts, shared);
    interp.arm_reuse(main, opts);
    let r = interp
        .eval(main, &None)
        .and_then(|v| remote::force_value(&mut interp, v));
    let t = finish_table(r)?;
    interp.keep_steps();
    Ok(t)
}

/// [`evaluate`], with or without the fast paths (`fastcsv` and the others, the steps on columns);
/// the tests compare both.
fn evaluate_with(expression: &str, opts: &SourceOptions, fast: bool) -> Result<TableData, Error> {
    if fast && let Some(literal) = fastliteral::load(expression, opts, false) {
        return literal.and_then(crate::Chunk::into_table);
    }
    let (main, shared) = parsed(expression, opts)?;
    if fast {
        let mut interp = eval::Interp::new(opts, shared.clone());
        if let Some(r) = try_fast((expression, &main), &mut interp, opts, None, false) {
            let (t, _) = r?;
            let zoned = |i| t.date_kind(i) == Some(crate::DateKind::DateTimeZone);
            if !opts.moments || !(0..t.columns().len()).any(zoned) {
                return Ok(t);
            }
            // the fast paths drop the offsets: the evaluator reads them, or (more rows than it
            // holds) they stay unsaid
            drop(interp);
            return evaluate_parsed(&main, shared, opts)
                .and_then(|whole| shown_table(&whole, opts))
                .or(Ok(t));
        }
        drop(interp);
        let mut interp = eval::Interp::new(opts, shared);
        interp.arm_reuse(&main, opts);
        let out = fastremote::evaluate(&main, &mut interp, !opts.strict_errors, None)?;
        interp.keep_steps();
        return match out {
            fastremote::Outcome::Streamed(t, _) => Ok(t),
            fastremote::Outcome::Whole(t) => shown_table(&t, opts),
        };
    }
    let by_rows = SourceOptions {
        by_rows: true,
        ..opts.clone()
    };
    let t = evaluate_parsed(&main, shared, &by_rows)?;
    shown_table(&t, opts)
}

/// [`to_table_data`] with the errors and the moments as `opts` asks.
fn shown_table(t: &Table, opts: &SourceOptions) -> Result<TableData, Error> {
    let mut data = to_table_data(t, !opts.strict_errors)?;
    if opts.moments {
        data.set_moments(moments(t));
    }
    Ok(data)
}

/// What the numbers of the loaded columns of `t` do not say of their moments ([`TableData::moment`]).
fn moments(t: &Table) -> Vec<Vec<Option<crate::Moment>>> {
    let may = |c: &MType| matches!(c.kind, Kind::DateTimeZone | Kind::Any | Kind::AnyNonNull);
    let of = |v: Option<&Value>| match v {
        Some(Value::DateTimeZone(_, offset)) => Some(crate::Moment::Offset(*offset)),
        Some(Value::Time(_)) => Some(crate::Moment::Time),
        _ => None,
    };
    let loaded = t.columns.iter().enumerate().filter(|(_, c)| !unloaded(c));
    loaded
        .map(|(ci, c)| {
            let says = may(&c.ty) && t.rows.iter().any(|r| of(r.get(ci)).is_some());
            match says {
                true => t.rows.iter().map(|r| of(r.get(ci))).collect(),
                false => Vec::new(),
            }
        })
        .collect()
}

/// Column type for an M column type; `None` means "infer from the values".
fn column_type(t: &MType) -> Result<Option<DataType>, String> {
    Ok(Some(match t.kind {
        Kind::Any | Kind::AnyNonNull => return Ok(None),
        Kind::Text => DataType::String,
        Kind::Number => match t.facet {
            Facet::Int64 | Facet::Int32 | Facet::Int16 | Facet::Int8 | Facet::Byte => DataType::Int64,
            Facet::Currency => DataType::Decimal,
            _ => DataType::Double,
        },
        Kind::Date | Kind::DateTime | Kind::DateTimeZone | Kind::Time => DataType::DateTime,
        Kind::Logical => DataType::Boolean,
        Kind::Duration => DataType::Double,
        // a binary column too: a load leaves it out before asking ([`unloaded`])
        other => {
            return Err(format!(
                "columns of type `{}` cannot be loaded",
                MType::prim(other).name()
            ));
        }
    }))
}

/// The rows of `cells` as VertiPaq cells ([`cell`]), by blocks on the scan pool; the first row that
/// cannot be one, and why.
fn loaded_cells(
    cells: &cols::Cells,
    declared: Option<DataType>,
    errors_as_null: bool,
) -> Result<Vec<CellValue>, (usize, String)> {
    use eval::blocks::BLOCK;
    let (view, rows) = (cells.view(), cells.len());
    // `None`: an odd value, left to this thread
    let block = |b: usize| -> Result<Vec<Option<CellValue>>, (usize, String)> {
        let from = b.saturating_mul(BLOCK);
        let one = |row: usize| match view.cell(row) {
            None => Ok(None),
            Some(cols::Cell::Text(t)) => Ok(Some(CellValue::Text(t.into_owned()))),
            Some(c) => cell(&c.value(), declared, errors_as_null)
                .map(Some)
                .map_err(|m| (row, m)),
        };
        (from..from.saturating_add(BLOCK).min(rows)).map(one).collect()
    };
    let blocks = rows.div_ceil(BLOCK);
    let parts = bicraft_scan::pool::map(blocks, block).unwrap_or_else(|| (0..blocks).map(block).collect());
    let mut out = Vec::with_capacity(rows);
    for part in parts {
        // the odd values before the row a worker stopped at come first
        let (part, stopped) = match part {
            Ok(p) => (p, None),
            Err((row, m)) => ((out.len()..row).map(|_| None).collect(), Some((row, m))),
        };
        for v in part {
            let row = out.len();
            out.push(match v {
                Some(v) => v,
                None => cell(&cells.value(row), declared, errors_as_null).map_err(|m| (row, m))?,
            });
        }
        if let Some(e) = stopped {
            return Err(e);
        }
    }
    Ok(out)
}

/// One M value as a VertiPaq cell (before conversion to the column type).
fn cell(v: &Value, declared: Option<DataType>, errors_as_null: bool) -> Result<CellValue, String> {
    let untyped = declared.is_none();
    Ok(match v {
        Value::Error(_) if errors_as_null => CellValue::Null,
        Value::Null => CellValue::Null,
        Value::Logical(b) => CellValue::Bool(*b),
        // Decimals load exactly into whole-number and currency columns; anything else loads
        // the double (converted as .NET Framework does).
        Value::Number(Num::D(d)) if declared == Some(DataType::Int64) && d.to_i128().is_some() => {
            match d.to_i128().and_then(|i| i64::try_from(i).ok()) {
                Some(i) => CellValue::Int(i),
                None => CellValue::Real(d.to_f64()),
            }
        }
        // Currency: the decimal (doubles converted to 15 digits) rounded half to even.
        Value::Number(n) if declared == Some(DataType::Decimal) && n.dec().is_some() => {
            let d = n.dec().unwrap_or(decimal::Dec::ZERO);
            match convert::dec_round_even(d, 4)
                .and_then(|r| r.mul(decimal::Dec::pow10(4)?).ok())
                .and_then(|r| r.to_i128())
                .and_then(|i| i64::try_from(i).ok())
            {
                Some(i) => CellValue::Decimal(i),
                None => CellValue::Real(n.f()),
            }
        }
        Value::Number(n) => {
            let n = n.f();
            match cv::int_from_f64(n) {
                Some(i) if untyped && n.abs() < 9.0e15 => CellValue::Int(i),
                _ => CellValue::Real(n),
            }
        }
        Value::Text(t) => CellValue::Text(t.to_string()),
        Value::Date(d) => CellValue::DateTime(*d as f64),
        Value::DateTime(t) => {
            let (d, t) = convert::split_ticks(*t);
            CellValue::DateTime(convert::ticks_to_ole(d, t))
        }
        // Desktop loads the local clock time and drops the offset.
        Value::DateTimeZone(t, _) => {
            let (d, t) = convert::split_ticks(*t);
            CellValue::DateTime(convert::ticks_to_ole(d, t))
        }
        Value::Time(t) => CellValue::DateTime(convert::ticks_to_ole(0, *t)),
        Value::Duration(t) => CellValue::Real(convert::ticks_to_days(*t)),
        Value::Error(e) => return Err(format!("{}: {}", e.reason, e.told())),
        Value::QueryRef(_) => {
            return Err(
                "a query of `#shared` or `#sections` that no step read cannot be loaded into a column".into(),
            );
        }
        other => {
            return Err(format!(
                "a {} value cannot be loaded into a column",
                other.type_name()
            ));
        }
    })
}

fn to_table_data(t: &Table, errors_as_null: bool) -> Result<TableData, Error> {
    t.rows.read_whole();
    let shape = Shape::of(t)?;
    let mut columns = Vec::with_capacity(t.columns.len());
    for (ci, c) in t.columns.iter().enumerate().filter(|(_, c)| !unloaded(c)) {
        let declared = column_type(&c.ty).map_err(Error::UnsupportedSource)?;
        columns.push(column_data(t, ci, c, declared, errors_as_null)?);
    }
    let mut data = TableData::new(columns)?;
    data.set_date_kinds(shape.kinds);
    data.set_left_out(shape.left_out);
    if errors_as_null {
        data.set_errors(error_counts(t));
    }
    Ok(data)
}

/// [`to_table_data`] as a chunk; `coded`: the columns held as cells are coded straight from them
/// ([`coded::columns`]).
fn to_chunk(t: &Table, errors_as_null: bool, coded: bool) -> Result<crate::Chunk, Error> {
    if !coded {
        return to_table_data(t, errors_as_null).map(crate::Chunk::from);
    }
    let shape = Shape::of(t)?;
    let types: Vec<_> = t
        .columns
        .iter()
        .map(|c| column_type(&c.ty).ok().filter(|_| !unloaded(c)))
        .collect();
    let mut done = coded::columns(t, &types, errors_as_null).into_iter();
    let mut columns = Vec::with_capacity(t.columns.len());
    for (ci, c) in t.columns.iter().enumerate() {
        let done = done.next().flatten();
        if unloaded(c) {
            continue;
        }
        let declared = column_type(&c.ty).map_err(Error::UnsupportedSource)?;
        columns.push(match done {
            Some((data_type, values)) => crate::ChunkColumn {
                name: c.name.to_string(),
                data_type,
                values,
            },
            None => {
                let c = column_data(t, ci, c, declared, errors_as_null)?;
                crate::ChunkColumn {
                    name: c.name,
                    data_type: c.data_type,
                    values: crate::Values::Cells(c.values),
                }
            }
        });
    }
    let mut data = crate::Chunk::new(columns)?;
    data.set_date_kinds(shape.kinds);
    data.set_left_out(shape.left_out);
    Ok(data)
}

/// Whether the load leaves `c` out, unread: a connector's structured values (OData navigation,
/// complex and collection properties), or a binary column, which a Power BI model does not hold
/// (Microsoft Learn, *Data types in Power BI*, "Binary type").
fn unloaded(c: &value::Column) -> bool {
    c.ty.kind == Kind::Binary || c.ty.ext.as_ref().is_some_and(|e| e.structured)
}

/// What a loaded table says beside its values: the M type of its date and time columns, and the
/// columns left out.
struct Shape {
    kinds: Vec<Option<crate::DateKind>>,
    left_out: Vec<String>,
}

impl Shape {
    /// An error when every column of `t` would be left out.
    fn of(t: &Table) -> Result<Self, Error> {
        let left_out: Vec<String> = t
            .columns
            .iter()
            .filter(|c| unloaded(c))
            .map(|c| c.name.to_string())
            .collect();
        if !left_out.is_empty() && left_out.len() == t.columns.len() {
            return Err(remote::nothing_to_load(&left_out));
        }
        let kinds = t
            .columns
            .iter()
            .filter(|c| !unloaded(c))
            .map(|c| c.ty.date_kind())
            .collect();
        Ok(Self { kinds, left_out })
    }
}

/// Column `ci` of `t`, one cell per row, in its `declared` type or the one its values have.
fn column_data(
    t: &Table,
    ci: usize,
    c: &value::Column,
    declared: Option<DataType>,
    errors_as_null: bool,
) -> Result<ColumnData, Error> {
    let failed = |(row, message): (usize, String)| Error::Value {
        row: row + 1,
        column: c.name.to_string(),
        message,
    };
    let held = t
        .rows
        .held_cols()
        .and_then(|cols| cols.get(ci))
        .and_then(|c| c.cells());
    let values = match held {
        Some(cells) => loaded_cells(&cells, declared, errors_as_null).map_err(failed)?,
        None => (0..t.rows.len())
            .map(|row| cell(&t.rows.value(row, ci), declared, errors_as_null).map_err(|m| (row, m)))
            .collect::<Result<Vec<_>, _>>()
            .map_err(failed)?,
    };
    let (data_type, mode) = match declared {
        Some(t) => (
            t,
            Coercion {
                parse_text: false,
                format_text: false,
            },
        ),
        None => (
            cv::infer_from_values(&values),
            Coercion {
                parse_text: false,
                format_text: true,
            },
        ),
    };
    let mut out = Vec::with_capacity(values.len());
    for (i, v) in values.into_iter().enumerate() {
        out.push(cv::coerce(v, data_type, mode).map_err(|m| failed((i, m)))?);
    }
    Ok(ColumnData {
        name: c.name.to_string(),
        data_type,
        values: out,
    })
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_access;
#[cfg(test)]
mod tests_archives;
#[cfg(test)]
mod tests_check;
#[cfg(test)]
mod tests_columns;
#[cfg(test)]
mod tests_connect;
#[cfg(test)]
mod tests_countries;
#[cfg(test)]
mod tests_criteria;
#[cfg(test)]
mod tests_cube_connect;
#[cfg(test)]
mod tests_deep;
#[cfg(test)]
mod tests_delta;
#[cfg(test)]
mod tests_desktop;
#[cfg(test)]
mod tests_duckdb;
#[cfg(test)]
mod tests_edges;
#[cfg(test)]
mod tests_error_details;
#[cfg(test)]
mod tests_fastcell;
#[cfg(test)]
mod tests_fastcsv;
#[cfg(test)]
mod tests_fastdb;
#[cfg(test)]
mod tests_fastexcel;
#[cfg(test)]
mod tests_fastjson;
#[cfg(test)]
mod tests_fastliteral;
#[cfg(test)]
mod tests_firewall;
#[cfg(test)]
mod tests_format;
#[cfg(test)]
mod tests_forms;
#[cfg(test)]
mod tests_large;
#[cfg(test)]
mod tests_library;
#[cfg(test)]
mod tests_library_lot3;
#[cfg(test)]
mod tests_library_lot4;
#[cfg(test)]
mod tests_library_lot5;
#[cfg(test)]
mod tests_library_lot6;
#[cfg(test)]
mod tests_library_lot7;
#[cfg(test)]
mod tests_library_lot8;
#[cfg(test)]
mod tests_library_lot9;
#[cfg(test)]
mod tests_library_more;
#[cfg(test)]
mod tests_library_types;
#[cfg(test)]
mod tests_lineage;
#[cfg(test)]
mod tests_local_sql;
#[cfg(test)]
mod tests_metadata;
#[cfg(test)]
mod tests_navigate;
#[cfg(test)]
mod tests_parquet;
#[cfg(test)]
mod tests_prefix;
#[cfg(test)]
mod tests_rdata;
#[cfg(test)]
mod tests_real_shapes;
#[cfg(test)]
mod tests_reference;
#[cfg(test)]
mod tests_reuse;
#[cfg(test)]
mod tests_safety;
#[cfg(test)]
mod tests_same;
#[cfg(test)]
mod tests_scan;
#[cfg(test)]
mod tests_script;
#[cfg(test)]
mod tests_shared;
#[cfg(test)]
mod tests_sources;
#[cfg(test)]
mod tests_sqlite;
#[cfg(test)]
mod tests_steps;
#[cfg(test)]
mod tests_table_args;
#[cfg(test)]
mod tests_text_args;
#[cfg(test)]
mod tests_transform_more;
#[cfg(test)]
mod tests_web_page;
#[cfg(test)]
mod tests_workbook_files;
#[cfg(test)]
mod tests_workbooks;
#[cfg(test)]
mod tests_written;
#[cfg(test)]
mod tests_zones;
