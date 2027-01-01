//! The fast path of a Delta Lake table (`docs/formats/data-sources.md`, *Delta Lake tables*).
//!
//! Role: load table (fast-path)
//!
//! ```text
//! let
//!     Source = DeltaLake.Table(Folder.Contents("…"))
//! in
//!     Source
//! ```
//!
//! and the steps after it that only choose, order, rename or type columns ([`Shaping`]). Each data file is read by the fast
//! path of a Parquet file (`fastparquet`) into the same sink, in the order of the log: a large one by every thread, small ones
//! side by side, one a thread (`fastcombine`). The columns the log gives for a whole file, or that the file lacks, are added to each
//! chunk as one value and its rows. A table with rows deleted, a file whose types are not the table's, another step: the evaluator
//! runs the query, a piece at a time.

use std::path::PathBuf;

use bicraft_parquet::Reader;
use bicraft_vertipaq::CodedColumn;

use super::ast::Expr;
use super::convert::CultureInfo;
use super::eval::Interp;
use super::fastcombine::{Made, SMALL, held, side_by_side};
use super::fastcsv::{CountSink, Steps};
use super::fastload::{Conv, Shaped, Shaping, Step, fail, table};
use super::fastparquet::{self, Read};
use super::lib::delta::Opened;
use super::lib::delta_rows::{Found, Held};
use super::lib::parquet as pq;
use crate::{CellValue, Chunk, ChunkColumn, Error, SourceOptions, TableData, Values, csvscan};

/// Where a column's values come from in a file.
enum From {
    /// The same in every row, an error or not.
    One(CellValue, bool),
    /// The column at a place among those of the file.
    File(usize),
}

/// A data file, as any thread reads it.
struct File {
    path: PathBuf,
    bytes: u64,
    /// One for each column of the query.
    from: Vec<From>,
}

/// A column of the query, as any thread makes it: its name and the types of the table and of the type step.
struct Making {
    name: String,
    held: bicraft_parquet::ColumnType,
    to: Option<Step>,
}

/// What every thread reads the files by.
struct Plan {
    files: Vec<File>,
    columns: Vec<Making>,
    left: Vec<String>,
    culture: CultureInfo,
}

/// Loads `main` data file by data file when it has the shape and there is a sink for the rows; `None` otherwise (the
/// caller evaluates it, and the chunks the sink received are void).
pub(super) fn try_load_into(
    main: &Expr,
    interp: &mut Interp,
    opts: &SourceOptions,
    sink: Option<CountSink<'_>>,
    packed: bool,
) -> Option<Result<(TableData, usize), Error>> {
    let sink = sink?;
    let plan = plan(main, interp, opts)?;
    let sizes: Vec<u64> = plan.files.iter().map(|f| f.bytes).collect();
    let total = sizes.iter().fold(0u64, |n, b| n.saturating_add(*b));
    let (mut before, mut rows, mut at) = (0u64, 0usize, 0usize);
    while let Some(file) = plan.files.get(at) {
        // how far the load is, in the bytes of the files
        let mut placed = |mut chunk: Chunk, errors: &[usize], bytes: u64, before: u64| {
            if let Some((done, all)) = chunk.read() {
                let done = u128::from(bytes) * u128::from(done) / u128::from(all.max(1));
                let done = before.saturating_add(u64::try_from(done).unwrap_or(bytes));
                chunk.set_read(done.min(total), total);
            }
            sink(chunk, errors)
        };
        let small = sizes.iter().skip(at).take_while(|b| **b < SMALL).count();
        if small > 1 && csvscan::threads() > 1 {
            let mut given = |i: usize, made: Made| -> Option<Result<(), Error>> {
                let (chunks, _, n) = match made? {
                    Ok(made) => made,
                    Err(Error::Value { .. }) => return None,
                    Err(e) => return Some(Err(e)),
                };
                let bytes = sizes.get(i).copied().unwrap_or(0);
                for (chunk, errors) in chunks {
                    if let Err(e) = placed(chunk, &errors, bytes, before) {
                        return Some(Err(e));
                    }
                }
                before = before.saturating_add(bytes);
                rows = rows.saturating_add(n);
                if let Err(e) = interp.check_rows(rows).and_then(|()| interp.tick(n as u64)) {
                    return fail(e);
                }
                Some(Ok(()))
            };
            let run = at..at.saturating_add(small);
            let start = || {
                let mut own = Interp::new(opts, super::parsed("0", opts).map(|p| p.1).unwrap_or_default());
                let plan = &plan;
                let read = move |at: usize| {
                    let file = plan.files.get(at)?;
                    held(|sink| read(plan, file, &mut own, opts, sink, packed))
                };
                Box::new(read) as super::fastcombine::Reads<'_>
            };
            if let Err(e) = side_by_side(&sizes, run.clone(), &start, &mut given)? {
                return Some(Err(e));
            }
            at = run.end;
            continue;
        }
        let bytes = file.bytes;
        let mut into = |chunk: Chunk, errors: &[usize]| placed(chunk, errors, bytes, before);
        let (_, n) = match read(&plan, file, interp, opts, &mut into, packed)? {
            Ok(read) => read,
            // the evaluator says which row of them all an error is at
            Err(Error::Value { .. }) => return None,
            Err(e) => return Some(Err(e)),
        };
        rows = rows.saturating_add(n);
        if let Err(e) = interp.check_rows(rows) {
            return fail(e);
        }
        before = before.saturating_add(bytes);
        at = at.saturating_add(1);
    }
    let convs: Vec<Conv> = plan.columns.iter().map(Making::conv).collect::<Option<_>>()?;
    let mut made = match table(&convs, convs.iter().map(|_| Vec::new()).collect()) {
        Ok(t) => t,
        Err(e) => return Some(Err(e)),
    };
    made.set_left_out(plan.left);
    Some(Ok((made, rows)))
}

impl Making {
    fn conv(&self) -> Option<Conv> {
        Conv::new(
            self.name.clone(),
            &pq::m_type(self.held),
            self.to.map(Step::mtype),
        )
    }
}

/// `main` when it has the shape: its data files, each with where the columns of the query are in it.
fn plan(main: &Expr, interp: &mut Interp, opts: &SourceOptions) -> Option<Plan> {
    let (steps, body) = Steps::of(main, interp, opts);
    let top = steps.resolve(body);
    let (shaping, source) = Shaping::of_steps(&steps, interp, top)?;
    let args = steps.call(interp, source, "DeltaLake.Table")?;
    let args = vec![
        steps.value(interp, args.first())?,
        steps.value(interp, args.get(1))?,
    ];
    // (what is wrong with it is the evaluator's to say)
    let opened = Opened::of(interp, &args).ok()?;
    let all = opened.held()?;
    let mut names = std::collections::HashSet::new();
    if !all.iter().all(|(name, _)| names.insert(name.clone())) {
        return None;
    }
    let shaped = (0..)
        .zip(&all)
        .map(|(at, (name, _))| Shaped::new(name.clone(), at));
    let (mut left, mut columns, mut places) = (Vec::new(), Vec::new(), Vec::new());
    for Shaped { column, name, to } in shaping.of(shaped.collect::<Vec<Shaped<usize>>>())? {
        match all.get(column)? {
            (_, Held::Nested) if to.is_some() => return None,
            (_, Held::Nested) => left.push(name),
            (_, Held::As(held)) if !pq::loaded(*held) && to.is_none() => left.push(name),
            (_, Held::As(held)) => {
                let step = match &to {
                    Some(to) => Some(Step::of(to)?),
                    None => None,
                };
                // (a column without a type takes that of all its values)
                Conv::new(name.clone(), &pq::m_type(*held), to)?.declared?;
                let held = *held;
                columns.push(Making { name, held, to: step });
                places.push(column);
            }
        }
    }
    if columns.is_empty() {
        return None;
    }
    let culture = shaping.culture_or(&interp.culture);
    let mut files = Vec::new();
    for (path, bytes, found) in opened.found(interp, &places)? {
        let mut from = Vec::with_capacity(columns.len());
        for (found, column) in found.into_iter().zip(&columns) {
            from.push(match found {
                Found::At(at) => From::File(at),
                Found::Given(v) => {
                    let mut erred = false;
                    let conv = column.conv()?;
                    let cell = conv.load(v, &culture, !opts.strict_errors, &mut erred)?;
                    From::One(cell, erred)
                }
            });
        }
        // (without a column of the file its rows are not known here)
        if !from.iter().any(|f| matches!(f, From::File(_))) {
            return None;
        }
        files.push(File { path, bytes, from });
    }
    (!files.is_empty()).then_some(Plan {
        files,
        columns,
        left,
        culture,
    })
}

/// Reads a data file into `sink`.
fn read(
    plan: &Plan,
    file: &File,
    interp: &mut Interp,
    opts: &SourceOptions,
    sink: CountSink<'_>,
    packed: bool,
) -> Option<Result<(TableData, usize), Error>> {
    let mut reader: Reader<_> = pq::open_file(interp, &file.path).ok()?;
    let mut kept = Vec::new();
    let mut places = Vec::new();
    for (from, column) in file.from.iter().zip(&plan.columns) {
        if let From::File(at) = from {
            let to = column.to.map(Step::mtype);
            let name = column.name.clone();
            kept.push(Shaped {
                column: places.len(),
                name,
                to,
            });
            places.push(*at);
        }
    }
    reader.select(&places);
    let kinds = plan.columns.iter().map(|c| Some(c.conv()?.kind));
    let kinds: Vec<_> = kinds.collect::<Option<_>>()?;
    let mut whole = |chunk: Chunk, errors: &[usize]| {
        let rows = chunk.row_count();
        let read = chunk.read();
        let mut given = chunk.into_columns().into_iter().zip(errors.iter().copied());
        let mut columns = Vec::with_capacity(plan.columns.len());
        let mut all = Vec::with_capacity(plan.columns.len());
        for (from, column) in file.from.iter().zip(&plan.columns) {
            let lacks = || Error::InvalidTable(format!("column `{}` was not loaded", column.name));
            let (made, erred) = match from {
                From::File(_) => given.next().ok_or_else(lacks)?,
                From::One(cell, erred) => {
                    let conv = column.conv().and_then(|c| c.declared).ok_or_else(lacks)?;
                    let made = ChunkColumn {
                        name: column.name.clone(),
                        data_type: conv,
                        values: repeated(cell, rows)?,
                    };
                    (made, if *erred { rows } else { 0 })
                }
            };
            columns.push(made);
            all.push(erred);
        }
        let mut chunk = Chunk::new(columns)?;
        chunk.set_date_kinds(kinds.clone());
        chunk.set_left_out(plan.left.clone());
        if let Some((done, total)) = read {
            chunk.set_read(done, total);
        }
        sink(chunk, &all)
    };
    let read = Read {
        reader,
        path: file.path.clone(),
        kept,
        left: Vec::new(),
        culture: plan.culture.clone(),
    };
    fastparquet::load(read, interp, opts, Some(&mut whole), packed)
}

/// `cell` in every one of `rows` rows.
fn repeated(cell: &CellValue, rows: usize) -> Result<Values, Error> {
    let (entries, code) = match cell {
        CellValue::Null => (Vec::new(), 0),
        cell => (vec![cell.clone()], 1),
    };
    let coded = CodedColumn::from_codes(entries, vec![code; rows]);
    coded
        .map(Values::Coded)
        .map_err(|e| Error::LimitExceeded(e.to_string()))
}
