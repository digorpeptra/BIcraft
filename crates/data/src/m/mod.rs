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
mod catalog;
mod check;
mod coltypes;
mod convert;
mod decimal;
pub mod entered;
mod eval;
mod fastcsv;
pub use fastcsv::Sink;
mod fastexcel;
mod fastjson;
mod fastload;
mod fastparquet;
mod fastremote;
mod firewall;
pub mod folding;
mod format;
mod json;
mod lexer;
mod lib;
pub mod lineage;
pub mod navigate;
mod parser;
mod remote;
pub mod scan;
pub mod sources;
pub mod step_names;
pub mod steps;
pub mod transform;
pub mod transform_more;
pub mod transform_parse;
mod value;
mod wire;
pub use wire::{ColumnChunk, ColumnChunks, Handed, ValueWriter};
mod xml;

use std::rc::Rc;

pub use catalog::{LibraryName, identifier, library_name};
pub use check::{Analysis, Reference, SyntaxError, analyze, analyze_all};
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
    on_eval_thread(move || evaluate(&expr, &opts))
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
            let e = parser::parse(text, &opts.limits)?;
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

/// What [`load_m_chunked`] did with a query's rows.
#[derive(Debug)]
pub enum Chunked {
    /// The rows went to the sink in chunks (the CSV fast path region by region, the Parquet one
    /// row group by row group): the table's columns without rows, and how many rows the chunks
    /// held.
    Streamed { columns: TableData, rows: usize },
    /// The query was evaluated whole: its table. Any chunk the sink received before is void.
    Whole(TableData),
}

/// [`load_m_with`] that hands the rows to `sink` in chunks of consecutive rows (one table of
/// the same columns each) when the query takes the CSV fast path
/// (`docs/formats/data-sources.md`, *Fast CSV loading*) or the Parquet one
/// (`docs/formats/parquet.md`, *Large files*), so a large file is never held whole; other
/// queries are evaluated whole. The result, errors included, is [`load_m_with`]'s: an
/// error found after some chunks (a value error, a limit) fails the whole load, and the caller
/// drops what its sink kept. An error the sink returns stops the load.
pub fn load_m_chunked(
    expression: &str,
    opts: &SourceOptions,
    sink: fastcsv::Sink<'_>,
) -> Result<Chunked, Error> {
    let mut cells = |chunk: crate::Chunk| sink(chunk.into_table()?);
    chunked(expression, opts, false, &mut cells)
}

/// Receives the rows of a table in consecutive chunks whose columns may be packed
/// ([`crate::Values`]).
pub type ChunkSink<'s> = &'s mut (dyn FnMut(crate::Chunk) -> Result<(), Error> + Send);

/// [`load_m_chunked`] whose chunks may hold packed columns: the Parquet fast path hands a text
/// column read as a dictionary as its distinct values and codes, and whole numbers, currency,
/// doubles and dates as one machine number per row, built on its worker threads. Everything
/// else is [`load_m_chunked`]'s.
pub fn load_m_chunks(expression: &str, opts: &SourceOptions, sink: ChunkSink<'_>) -> Result<Chunked, Error> {
    chunked(expression, opts, true, sink)
}

/// [`load_m_chunks`]; `packed`: whether the Parquet fast path may pack its columns.
fn chunked(
    expression: &str,
    opts: &SourceOptions,
    packed: bool,
    sink: ChunkSink<'_>,
) -> Result<Chunked, Error> {
    opts.limits.check_bytes(expression.len(), "M expression")?;
    for (name, e) in &opts.shared {
        opts.limits
            .check_bytes(e.len(), &format!("M expression `{name}`"))?;
    }
    let opts = opts.clone();
    std::thread::scope(|scope| {
        let handle = std::thread::Builder::new()
            .name("bicraft-m".into())
            .stack_size(EVAL_STACK)
            .spawn_scoped(scope, move || {
                let (main, shared) = parsed(expression, &opts)?;
                let mut interp = eval::Interp::new(&opts, shared.clone());
                let mut counted = |t: crate::Chunk, _: &[usize]| sink(t);
                if let Some(r) = try_fast(&main, &mut interp, &opts, Some(&mut counted), packed) {
                    let (columns, rows) = r?;
                    return Ok(Chunked::Streamed { columns, rows });
                }
                drop(interp);
                // a connector's folded query streams too
                let mut interp = eval::Interp::new(&opts, shared);
                match fastremote::evaluate(&main, &mut interp, !opts.strict_errors, Some(&mut counted))? {
                    fastremote::Outcome::Streamed(columns, rows) => Ok(Chunked::Streamed { columns, rows }),
                    fastremote::Outcome::Whole(t) => {
                        to_table_data(&t, !opts.strict_errors).map(Chunked::Whole)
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
        Ok((to_table_data(&t, true)?, errors))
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
    std::thread::scope(|scope| {
        let handle = std::thread::Builder::new()
            .name("bicraft-m".into())
            .stack_size(EVAL_STACK)
            .spawn_scoped(scope, move || {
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
                if let Some(r) = try_fast(&main, &mut interp, &streamed, Some(&mut chunks), false) {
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
    Ok(out)
}

/// The error values of each column of `t`.
fn error_counts(t: &Table) -> Vec<usize> {
    (0..t.columns.len())
        .map(|ci| {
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

/// The fast paths (CSV, Parquet, Excel, JSON) for `main`, when one has its shape. `packed`:
/// whether the Parquet one may hand packed columns ([`load_m_chunks`]).
fn try_fast(
    main: &ast::Expr,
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
    let paths: [FastPath; 2] = [fastexcel::try_load_into, fastjson::try_load_into];
    paths.iter().find_map(|path| {
        let sink = sink.as_mut().map(|s| &mut **s as fastcsv::CountSink<'_>);
        path(main, interp, opts, sink)
    })
}

/// Runs `f` on a dedicated evaluation thread with a large stack (a panic there is an error).
fn on_eval_thread<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    let handle = std::thread::Builder::new()
        .name("bicraft-m".into())
        .stack_size(EVAL_STACK)
        .spawn(f);
    match handle {
        Ok(h) => h
            .join()
            .unwrap_or_else(|_| Err(Error::LimitExceeded("M evaluation aborted".into()))),
        Err(e) => Err(Error::LimitExceeded(format!(
            "could not start the M evaluation thread: {e}"
        ))),
    }
}

fn evaluate(expression: &str, opts: &SourceOptions) -> Result<TableData, Error> {
    evaluate_with(expression, opts, true)
}

/// The parsed expression and shared queries.
type Parsed = (ast::Expr, Vec<(Rc<str>, Rc<ast::Expr>)>);

fn parsed(expression: &str, opts: &SourceOptions) -> Result<Parsed, Error> {
    let main = parser::parse(expression, &opts.limits)?;
    let mut shared = Vec::with_capacity(opts.shared.len());
    for (name, text) in &opts.shared {
        let e = parser::parse(text, &opts.limits)?;
        shared.push((Rc::<str>::from(name.as_str()), Rc::new(e)));
    }
    Ok((main, shared))
}

/// An evaluation's error as [`Error`], as [`finish_table`] says it.
fn flow_error(f: Flow) -> Error {
    match f {
        Flow::Fatal(e) => e,
        Flow::Err(e) => Error::Evaluation {
            reason: e.reason.clone(),
            message: e.message.clone(),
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
    let r = interp
        .eval(main, &None)
        .and_then(|v| remote::force_value(&mut interp, v));
    finish_table(r)
}

/// [`evaluate`], with or without the CSV fast path (`fastcsv`; the tests compare both).
fn evaluate_with(expression: &str, opts: &SourceOptions, fast: bool) -> Result<TableData, Error> {
    let (main, shared) = parsed(expression, opts)?;
    if fast {
        let mut interp = eval::Interp::new(opts, shared.clone());
        if let Some(r) = try_fast(&main, &mut interp, opts, None, false) {
            return r.map(|(t, _)| t);
        }
        drop(interp);
        let mut interp = eval::Interp::new(opts, shared);
        return match fastremote::evaluate(&main, &mut interp, !opts.strict_errors, None)? {
            fastremote::Outcome::Streamed(t, _) => Ok(t),
            fastremote::Outcome::Whole(t) => to_table_data(&t, !opts.strict_errors),
        };
    }
    let t = evaluate_parsed(&main, shared, opts)?;
    to_table_data(&t, !opts.strict_errors)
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
        Kind::Binary => DataType::Binary,
        other => {
            return Err(format!(
                "columns of type `{}` cannot be loaded",
                MType::prim(other).name()
            ));
        }
    }))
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
        Value::DateTime(ms) => {
            let (d, t) = convert::split_ms(*ms);
            CellValue::DateTime(cv::ole_value(d, t))
        }
        // Desktop loads the local clock time and drops the offset.
        Value::DateTimeZone(ms, _) => {
            let (d, t) = convert::split_ms(*ms);
            CellValue::DateTime(cv::ole_value(d, t))
        }
        Value::Time(ms) => CellValue::DateTime(cv::ole_value(0, *ms)),
        Value::Duration(ms) => CellValue::Real(*ms as f64 / eval::MS_PER_DAY as f64),
        Value::Error(e) => return Err(format!("{}: {}", e.reason, e.message)),
        other => {
            return Err(format!(
                "a {} value cannot be loaded into a column",
                other.type_name()
            ));
        }
    })
}

fn to_table_data(t: &Table, errors_as_null: bool) -> Result<TableData, Error> {
    let mut columns = Vec::with_capacity(t.columns.len());
    let kinds = t
        .columns
        .iter()
        .map(|c| match c.ty.kind {
            Kind::Date => Some(crate::DateKind::Date),
            Kind::Time => Some(crate::DateKind::Time),
            Kind::DateTime => Some(crate::DateKind::DateTime),
            Kind::DateTimeZone => Some(crate::DateKind::DateTimeZone),
            Kind::Duration => Some(crate::DateKind::Duration),
            _ => None,
        })
        .collect();
    for (ci, c) in t.columns.iter().enumerate() {
        let declared = column_type(&c.ty).map_err(Error::UnsupportedSource)?;
        let mut values = Vec::with_capacity(t.rows.len());
        for (ri, row) in t.rows.iter().enumerate() {
            let v = row.get(ci).unwrap_or(&Value::Null);
            values.push(cell(v, declared, errors_as_null).map_err(|message| Error::Value {
                row: ri + 1,
                column: c.name.to_string(),
                message,
            })?);
        }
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
            out.push(cv::coerce(v, data_type, mode).map_err(|message| Error::Value {
                row: i + 1,
                column: c.name.to_string(),
                message,
            })?);
        }
        columns.push(ColumnData {
            name: c.name.to_string(),
            data_type,
            values: out,
        });
    }
    let mut data = TableData::new(columns)?;
    data.set_date_kinds(kinds);
    Ok(data)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_access;
#[cfg(test)]
mod tests_check;
#[cfg(test)]
mod tests_connect;
#[cfg(test)]
mod tests_desktop;
#[cfg(test)]
mod tests_fastcsv;
#[cfg(test)]
mod tests_fastexcel;
#[cfg(test)]
mod tests_fastjson;
#[cfg(test)]
mod tests_firewall;
#[cfg(test)]
mod tests_format;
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
mod tests_navigate;
#[cfg(test)]
mod tests_parquet;
#[cfg(test)]
mod tests_prefix;
#[cfg(test)]
mod tests_rdata;
#[cfg(test)]
mod tests_safety;
#[cfg(test)]
mod tests_scan;
#[cfg(test)]
mod tests_script;
#[cfg(test)]
mod tests_sources;
#[cfg(test)]
mod tests_steps;
#[cfg(test)]
mod tests_transform_more;
#[cfg(test)]
mod tests_web_page;
