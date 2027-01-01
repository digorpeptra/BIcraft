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
//! read yet, such as a `Folder.Files` item, and followed by
//! steps that only choose, order, rename or type columns, in any order: `Table.SelectColumns`,
//! `Table.RemoveColumns`, `Table.ReorderColumns`, `Table.RenameColumns` and
//! `Table.TransformColumnTypes(…, {{name, type}, …}[, culture])`: only the columns kept are read). Instead of
//! building an M row of values per record, each range of rows of each column is decoded straight into
//! typed buffers (`bicraft_parquet::Reader::read_piece`: integers, doubles, dates, decimals, text as a
//! dictionary and one code per row or as offsets and bytes) and converted straight into the loaded
//! column, with the conversions `Parquet.Document` and the load make (`lib::parquet::m_value`, then
//! `super::cell` and the coercion), on whatever thread is free (`parquetwork.rs`). A plain integer,
//! double, text, date or currency is loaded without the M value, its cell the one the general path
//! makes of it. A sink that takes packed chunks (`super::load_m_chunks`) gets a column whose rows all
//! load straight packed (`pack`): texts and truth values as distinct values and codes, whole numbers,
//! doubles, dates, times, timestamps and exact currency as one number per row, or as distinct values
//! and codes too when the file has a small dictionary of them. With a sink, each range goes to the
//! sink and is dropped, so the file is never held whole; without one, the rows are kept, under the
//! evaluator's row and cell caps.
//!
//! The result is the evaluator's: same names, types, values, error values loaded as blanks (or
//! the first one with `strict_errors`), the same row cap. Anything else (another shape, a file in
//! memory, a type step a thread cannot carry, an error the evaluator reports) returns `None` and
//! the evaluator runs the query.

use bicraft_parquet::{
    Budget, ColumnType, ColumnValues, Few, FileSource, Of, Over, Reader, TextPart, TextValues, Texts,
    Validity, Value as PqValue, Wholes,
};

use super::convert::{CultureInfo, ticks_to_ole};
use super::csvrows::Column;
use super::eval::{Interp, MAX_DAY, MIN_DAY, TICKS_PER_DAY, TICKS_PER_MS};
use super::fastcell::Direct;
use super::fastcsv::{CountSink, Steps};
use super::fastload::{Columns, Conv, Shaped, Shaping, Step, chunk, table};
use super::lib::parquet as pq;
use super::parquetwork::{self, Stop, Work};
use super::value::{Facet, Flow, Kind, MType, Value};
use crate::csvscan;
use crate::stamp::Losing;
use crate::value as cv;
use crate::{CellValue, Chunk, DataType, DateKind, Error, Indexed, SourceOptions, TableData, Values};
use bicraft_vertipaq::{KeptRows, NumberKind, OverLeast, TextRows, Utf8};

/// The bytes of the file that `main` reads and the columns it gives when it has the shape of a query read here and a load leaves
/// none of them out.
pub(super) fn columns(
    main: &super::ast::Expr,
    interp: &mut Interp,
    opts: &SourceOptions,
) -> Option<(u64, Columns)> {
    let Query {
        reader,
        path,
        shaping,
    } = query(main, interp, opts)?;
    let (kept, left) = picked(&reader, &shaping)?;
    let all = reader.columns();
    let typed = |c: Shaped<usize>| {
        let (_, ty) = all.get(c.column)?;
        let to = c.to.unwrap_or_else(|| pq::m_type(*ty));
        Some((c.name, to.kind, to.facet))
    };
    let typed = kept.into_iter().map(typed).collect::<Option<_>>()?;
    let bytes = std::fs::metadata(path).ok()?.len();
    left.is_empty().then_some((bytes, typed))
}

/// A query of the shape read here.
struct Query {
    reader: Reader<FileSource>,
    path: std::path::PathBuf,
    shaping: Shaping,
}

/// `main` when it has the shape: its file opened, and what the steps after it keep.
fn query(main: &super::ast::Expr, interp: &mut Interp, opts: &SourceOptions) -> Option<Query> {
    let (steps, body) = Steps::of(main, interp, opts);
    let top = steps.resolve(body);
    let (shaping, source) = Shaping::of_steps(&steps, interp, top)?;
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
    Some(Query {
        reader,
        path: path.to_path_buf(),
        shaping,
    })
}

/// The columns the query keeps, by their places among [`Reader::columns`], and the names of those of them a
/// load leaves out; `None` when the evaluator must read the file.
fn picked(reader: &Reader<FileSource>, shaping: &Shaping) -> Option<(Vec<Shaped<usize>>, Vec<String>)> {
    let read = reader.columns();
    let named = |c: &Result<usize, String>| match c {
        Ok(at) => read.get(*at).map_or_else(String::new, |(name, _)| name.clone()),
        Err(name) => name.clone(),
    };
    let order = reader.order().into_iter();
    let all: Vec<_> = order.map(|c| Shaped::new(named(&c), c)).collect();
    // two columns of one name: the evaluator reports them
    let mut names = std::collections::HashSet::with_capacity(all.len());
    if !all.iter().all(|c| names.insert(c.name.as_str())) {
        return None;
    }
    let mut left: Vec<String> = Vec::new();
    let mut kept: Vec<Shaped<usize>> = Vec::new();
    for Shaped { column, name, to } in shaping.of(all)? {
        match column {
            Ok(column) => kept.push(Shaped { column, name, to }),
            // a type step does not make a column loadable that the load leaves out: the evaluator reports it
            Err(_) if to.is_some() => return None,
            Err(_) => left.push(name),
        }
    }
    Some((kept, left))
}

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
    let Query {
        mut reader,
        path,
        shaping,
    } = query(main, interp, opts)?;
    // the columns kept, and those of them a load leaves out
    let (kept, left) = picked(&reader, &shaping)?;
    if !shaping.keeps_all() {
        reader.select(&kept.iter().map(|c| c.column).collect::<Vec<usize>>());
    }
    let culture = shaping.culture_or(&interp.culture);
    let read = Read {
        reader,
        path,
        kept,
        left,
        culture,
    };
    load(read, interp, opts, sink, packed)
}

/// A file whose columns are chosen.
pub(super) struct Read {
    pub(super) reader: Reader<FileSource>,
    pub(super) path: std::path::PathBuf,
    /// The columns the reader gives, in its order.
    pub(super) kept: Vec<Shaped<usize>>,
    /// The names of those a load leaves out.
    pub(super) left: Vec<String>,
    /// That of the type steps.
    pub(super) culture: CultureInfo,
}

/// The columns of some rows, converted: in column order to keep (no sink), or the chunk the sink
/// takes, built on the thread that made the last one.
enum Body {
    Columns(Vec<Vec<CellValue>>),
    Chunk(Chunk),
}

pub(super) fn load(
    read: Read,
    interp: &mut Interp,
    opts: &SourceOptions,
    mut sink: Option<CountSink<'_>>,
    packed: bool,
) -> Option<Result<(TableData, usize), Error>> {
    let Read {
        mut reader,
        path,
        kept,
        left,
        culture,
    } = read;
    let mut cols: Vec<Conv> = Vec::new();
    let mut tys: Vec<ColumnType> = Vec::new();
    let read = reader.columns();
    if read.len() != kept.len() {
        return None;
    }
    for ((_, ty), Shaped { name, to, .. }) in read.into_iter().zip(kept) {
        let mut conv = Conv::new(name, &pq::m_type(ty), to)?;
        if conv.to.as_ref().is_some_and(|to| loads_alike(ty, to)) {
            conv.to = None;
        }
        cols.push(conv.noted(opts));
        tys.push(ty);
    }
    if packed && sink.is_some() {
        reader.mark_texts(bicraft_vertipaq::page_marks, opts.later);
    }
    // the type of an untyped column comes from all its values, not from those of some rows: with a
    // sink, the evaluator reads the file
    if sink.is_some() && cols.iter().any(|c| c.declared.is_none()) {
        return None;
    }
    // no column to load: the evaluator says so
    if cols.is_empty() && !left.is_empty() {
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
            losing: c.losing.clone(),
            ty: *ty,
        });
    }
    if packed && sink.is_some() && opts.later {
        reader.keep_few(cols.iter().zip(&tys).map(|(c, ty)| few_of(c, *ty)).collect());
    }
    let caps = pq::caps(&interp.limits);
    let nulls = !opts.strict_errors;
    let chunks = sink.is_some();
    let packed = packed && chunks;
    // the texts held: without a sink the rows are kept, so those of the whole file; with one, a row
    // group's are dropped with it
    let whole = Budget::shared(caps.max_value_bytes, caps.max_value_total);
    let budget = || {
        if chunks {
            Budget::shared(caps.max_value_bytes, caps.max_value_total)
        } else {
            whole.share()
        }
    };
    let later = packed && opts.later;
    let convert = |column: usize, values: ColumnValues| match jobs.get(column) {
        Some(job) => match column_values(values, job, &culture, nulls, (packed, later)) {
            // (by the thread that made them, which has them at hand)
            Some(Ok((values, erred))) => Ok(match job.declared.filter(|_| later) {
                Some(data_type) => (values.kept(data_type), erred),
                None => (values, erred),
            }),
            Some(Err(e)) => Err(Stop::Failed(e)),
            None => Err(Stop::Evaluator),
        },
        None => Err(Stop::Evaluator),
    };
    let finish = |columns: Vec<Values>| {
        if !chunks {
            let cells = columns.into_iter().map(Values::into_cells).collect();
            return Ok(Body::Columns(cells));
        }
        let convs: Vec<Conv> = jobs.iter().map(Job::conv).collect();
        let mut chunk = chunk(&convs, columns)?;
        chunk.set_left_out(left.clone());
        Ok(Body::Chunk(chunk))
    };
    let work = Work {
        reader: &reader,
        path: &path,
        threads: csvscan::threads(),
        budget: &budget,
        coded: packed,
        convert: &convert,
        finish: &finish,
    };
    let mut kept: Vec<Vec<CellValue>> = cols.iter().map(|_| Vec::new()).collect();
    let mut failed = Vec::new();
    let mut rows = 0usize;
    let mut stopped: Option<Option<Error>> = None;
    let total: u64 = reader.groups().iter().map(|n| *n as u64).sum();
    let done = parquetwork::each(&work, |(n, body, errors)| {
        rows = rows.saturating_add(n);
        let cells = (n as u64).saturating_mul(cols.len() as u64 + 1);
        // rows given on are read by blocks, as many as the file has, and none is held: like the bytes of a
        // text, no step for each cell
        let steps = if chunks { 1 + cells / 64 } else { cells };
        if let Err(e) = interp.check_rows(rows).and_then(|()| interp.tick(steps)) {
            stopped = Some(match e {
                Flow::Fatal(e) => Some(e),
                Flow::Err(_) => None,
            });
            return false;
        }
        match (sink.as_mut(), body) {
            (Some(sink), Body::Chunk(mut chunk)) => {
                chunk.set_read((rows as u64).min(total), total);
                if let Err(e) = sink(chunk, &errors) {
                    stopped = Some(Some(e));
                    return false;
                }
            }
            (_, Body::Columns(columns)) => {
                crate::tally(&mut failed, &errors);
                for (k, mut c) in kept.iter_mut().zip(columns) {
                    k.append(&mut c);
                }
            }
            // (a chunk is made when there is a sink only)
            (None, Body::Chunk(_)) => {
                stopped = Some(None);
                return false;
            }
        }
        true
    });
    match (done, stopped) {
        (Err(Stop::Failed(e)), _) | (Ok(()), Some(Some(e))) => return Some(Err(e)),
        (Err(Stop::Evaluator), _) | (Ok(()), Some(None)) => return None,
        (Ok(()), None) => {}
    }
    let mut t = match table(&cols, std::mem::take(&mut kept)) {
        Ok(t) => t,
        Err(e) => return Some(Err(e)),
    };
    t.set_left_out(left);
    t.set_errors(failed);
    Some(Ok((t, rows)))
}

/// One column's conversion, as a thread carries it: the column's name and type in the table,
/// the type step (`Step` is what a thread can hold of an `MType`) and the Parquet column type.
struct Job {
    name: String,
    declared: Option<DataType>,
    step: Option<Step>,
    kind: Option<DateKind>,
    losing: Option<Losing>,
    ty: ColumnType,
}

/// Whether a column of type `ty` loads the same cells with a type step to `to` as without one: the
/// step names the type the file gives, as Power Query's detected types do, or a wider one.
fn loads_alike(ty: ColumnType, to: &MType) -> bool {
    use ColumnType as T;
    match (to.kind, to.facet) {
        (Kind::Logical, _) => ty == T::Logical,
        (Kind::Number, Facet::Int64) => {
            matches!(ty, T::Int64 | T::Int32 | T::Int16 | T::Int8 | T::Byte)
        }
        (Kind::Number, Facet::None | Facet::Double) => matches!(ty, T::Double | T::Single),
        (Kind::Date, _) => ty == T::Date,
        (Kind::DateTime, _) => matches!(ty, T::DateTime | T::Date),
        (Kind::Time, _) => ty == T::Time,
        (Kind::Text, Facet::None) => ty == T::Text,
        _ => false,
    }
}

/// A column's cells while they are made, with where a value the typed path does not load goes.
struct Cells<'a> {
    out: Column,
    errors: usize,
    c: &'a Conv,
    culture: &'a CultureInfo,
    nulls: bool,
    ty: ColumnType,
    /// The type step's conversions made without the evaluator's values.
    direct: Direct<'a>,
}

impl<'a> Cells<'a> {
    fn new(
        rows: usize,
        c: &'a Conv,
        ty: ColumnType,
        (culture, nulls, packed): (&'a CultureInfo, bool, bool),
    ) -> Result<Self, Error> {
        let mut cells = Vec::new();
        if !packed && cells.try_reserve_exact(rows).is_err() {
            return Err(Error::LimitExceeded(format!("cannot hold {rows} rows")));
        }
        let out = match c.declared {
            Some(t) if packed => {
                let mut out = Column::new(t, true);
                out.reserve(rows);
                out
            }
            _ => Column {
                values: Values::Cells(cells),
            },
        };
        Ok(Self {
            out,
            errors: 0,
            c,
            culture,
            nulls,
            ty,
            direct: Direct::new(c, culture),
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
    mut fast: impl FnMut(&T, &mut Direct<'_>) -> Option<CellValue>,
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
        let cell = match fast(v, &mut cells.direct) {
            Some(cell) => cell,
            None => cells.general(value(v))?,
        };
        cells.push(cell);
    }
    Some(())
}

/// One typed column as the load holds it, with the values the typed path does not convert put
/// through the general one, `packed` as a CSV file's columns are or one cell per row, and how many
/// were error values loaded as blanks: `None` when the evaluator must run the query, `Err` when the
/// cells cannot be held.
fn convert_column(
    column: ColumnValues,
    ty: ColumnType,
    c: &Conv,
    how @ (culture, nulls, packed): (&CultureInfo, bool, bool),
) -> Loaded {
    if let ColumnValues::Coded { entries, codes } = &column
        && packed
        && let Some(Ok((values, 0))) = convert_column((**entries).clone(), ty, c, (culture, nulls, false))
        && let Ok(coded) = bicraft_vertipaq::CodedColumn::from_codes(values.into_cells(), codes.to_wide())
    {
        // each entry converted once; with one that is an error, or the evaluator's to report, by
        // the rows, which may not use it
        return Some(Ok((Values::Coded(coded), 0)));
    }
    let column = match column.decode() {
        ColumnValues::Text(text) => ColumnValues::Text(text.without_gaps().ok()?),
        column => column,
    };
    let rows = column.rows();
    let mut cells = match Cells::new(rows, c, ty, how) {
        Ok(cells) => cells,
        Err(e) => return Some(Err(e)),
    };
    // what the type step asks for, when it is one of the conversions made here
    let step = c.to.as_ref().map(|to| (to.kind, to.facet));
    let number = matches!(step, Some((Kind::Number, Facet::None | Facet::Double)));
    let money = step == Some((Kind::Number, Facet::Currency));
    let ints = c.declared == Some(DataType::Int64) && c.to.is_none();
    let doubles = c.declared == Some(DataType::Double) && c.to.is_none();
    let texts = c.declared == Some(DataType::String) && c.to.is_none();
    let dates = c.declared == Some(DataType::DateTime) && c.to.is_none();
    let done = match column {
        // decoded above
        ColumnValues::Coded { .. } | ColumnValues::Few { .. } => None,
        ColumnValues::Null { .. } => {
            for _ in 0..rows {
                cells.blank();
            }
            Some(())
        }
        ColumnValues::Bool { values, valid } => {
            let flags = c.declared == Some(DataType::Boolean) && c.to.is_none();
            compact(
                &mut cells,
                &values,
                &valid,
                rows,
                |v, to| {
                    if flags {
                        Some(CellValue::Bool(*v))
                    } else {
                        to.flag(*v)
                    }
                },
                |v| PqValue::Bool(*v),
            )
        }
        ColumnValues::Int { values, valid } => compact(
            &mut cells,
            &values,
            &valid,
            rows,
            |v, to| match step {
                None if ints => Some(CellValue::Int(*v)),
                Some(_) if number => Some(CellValue::Real(*v as f64)),
                Some(_) if money => v.checked_mul(10_000).map(CellValue::Decimal),
                _ => to.whole(*v),
            },
            |v| PqValue::Int(*v),
        ),
        ColumnValues::Double { values, valid } => compact(
            &mut cells,
            &values,
            &valid,
            rows,
            |v, to| {
                if doubles {
                    Some(super::fastremote::number(*v, c.declared))
                } else if money {
                    cents(*v).map(CellValue::Decimal).or_else(|| to.real(*v))
                } else {
                    to.real(*v)
                }
            },
            |v| PqValue::Double(*v),
        ),
        ColumnValues::Date { days, valid } => compact(
            &mut cells,
            &days,
            &valid,
            rows,
            |d, to| {
                let day = i64::from(*d).saturating_add(pq::UNIX_DAY);
                if !dates {
                    return to.day(day);
                }
                (MIN_DAY..=MAX_DAY)
                    .contains(&day)
                    .then_some(CellValue::DateTime(day as f64))
            },
            |d| PqValue::Date(*d),
        ),
        ColumnValues::Time { ticks, valid } => compact(
            &mut cells,
            &ticks,
            &valid,
            rows,
            |t, _| dates.then(|| CellValue::DateTime(ticks_to_ole(0, *t))),
            |t| PqValue::Time(*t),
        ),
        ColumnValues::Timestamp { ticks, valid } => compact(
            &mut cells,
            &ticks,
            &valid,
            rows,
            |t, to| {
                match step {
                    None if dates => serial(*t).map(CellValue::DateTime),
                    // (one with an offset is read in the caller's time zone)
                    Some(_) if ty == ColumnType::DateTime => {
                        moment(*t).and_then(|(day, ticks)| to.moment(day, ticks))
                    }
                    _ => None,
                }
            },
            |t| PqValue::Timestamp(*t),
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
            |_, _| None,
            |b| PqValue::Bytes(b.clone()),
        ),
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
            // put in the form above
            TextValues::Pages { .. } | TextValues::Few { .. } => None,
        },
    };
    done?;
    cells.out.finish();
    Some(Ok((cells.out.values, cells.errors)))
}

/// A double as a currency's ten-thousandths, when it is the double nearest to an amount of at most
/// four decimals and 15 digits: the evaluator, which rounds it to 15 digits, then to four decimals,
/// gives that amount.
pub(super) fn cents(x: f64) -> Option<i64> {
    let whole = (x * 10_000.0).round();
    (whole.abs() < 1e15 && whole / 10_000.0 == x).then_some(whole as i64)
}

/// A text column held as a dictionary and one code per row: each cell owns a copy of its entry,
/// as the `Value` decode's text does, or its conversion, made when a row first uses it.
fn dictionary_text(
    cells: &mut Cells<'_>,
    entries: &Texts,
    codes: &[u32],
    valid: &Validity,
    rows: usize,
    fast: bool,
) -> Option<()> {
    // each entry's cell, and how many errors it is
    let mut made: Vec<Option<(CellValue, usize)>> = vec![None; if fast { 0 } else { entries.len() }];
    for row in 0..rows {
        if !valid.is_valid(row) {
            cells.blank();
            continue;
        }
        let code = usize::try_from(*codes.get(row)?).ok()?;
        let entry = entries.get(code)?;
        if fast {
            cells.push(CellValue::Text(entry.to_string()));
            continue;
        }
        let slot = made.get_mut(code)?;
        let (cell, errors) = match slot {
            Some(made) => made.clone(),
            None => {
                let before = cells.errors;
                let cell = match cells.direct.text(entry) {
                    Some(cell) => cell,
                    None => cells.general(PqValue::Text(entry.to_string()))?,
                };
                let errors = std::mem::replace(&mut cells.errors, before).saturating_sub(before);
                slot.insert((cell, errors)).clone()
            }
        };
        cells.errors = cells.errors.saturating_add(errors);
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
        let text = String::from_utf8_lossy(bicraft_parquet::plain_at(offsets, bytes, row)?);
        let cell = if fast {
            CellValue::Text(text.into_owned())
        } else {
            match cells.direct.text(&text) {
                Some(cell) => cell,
                None => cells.general(PqValue::Text(text.into_owned()))?,
            }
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
            _ => match cells.direct.decimal(v, scale) {
                Some(cell) => cell,
                None => cells.general(PqValue::Decimal { unscaled: v, scale })?,
            },
        };
        cells.push(cell);
    }
    Some(())
}

/// A column's loaded values and how many were error values loaded as blanks; `None` when one needs
/// the evaluator, `Err` when the cells cannot be held.
type Loaded = Option<Result<(Values, usize), Error>>;

/// One column's values: packed when `packed` and every row loads straight ([`pack`]), else its
/// cells ([`convert_column`]).
fn column_values(
    column: ColumnValues,
    job: &Job,
    culture: &CultureInfo,
    nulls: bool,
    (packed, later): (bool, bool),
) -> Loaded {
    let c = job.conv();
    let column = if packed {
        match pack(column, &c, later) {
            Ok(Ok(values)) => return Some(Ok((values, 0))),
            Ok(Err(e)) => return Some(Err(e)),
            Err(column) => column,
        }
    } else {
        column
    };
    convert_column(column, job.ty, &c, (culture, nulls, packed))
}

/// The day and the ticks of the day of a timestamp `ticks` after 1970, in years 100 to 9999.
fn moment(ticks: i64) -> Option<(i64, i64)> {
    let day = ticks.div_euclid(TICKS_PER_DAY).checked_add(pq::UNIX_DAY)?;
    let time = ticks.rem_euclid(TICKS_PER_DAY);
    (MIN_DAY..=MAX_DAY).contains(&day).then_some((day, time))
}

/// The date serial of a timestamp `ticks` after 1970, in years 100 to 9999: a model's datetime holds milliseconds.
fn serial(ticks: i64) -> Option<f64> {
    moment(ticks).map(|(day, time)| ticks_to_ole(day, time))
}

/// A column packed for the chunk when every row takes a branch of [`convert_column`] that loads
/// the value straight, with the same cells: whole numbers, doubles, dates, times and decimals of a
/// column loaded as they are, a currency's exact ten-thousandths, and truth values and texts, or a
/// column of these numbers left as a dictionary, as distinct values and one code per row. The column
/// back when a row would go through the general path (or the evaluator); `Err`
/// inside when the rows cannot be held. `later`: of a column that may never be read, its truth values and moments
/// in few bytes at once.
fn pack(column: ColumnValues, c: &Conv, later: bool) -> Result<Result<Values, Error>, ColumnValues> {
    let plain = |t: DataType| c.declared == Some(t) && c.to.is_none();
    let rows = column.rows();
    // the compact values are enough for the valid rows (else the general path reports it)
    let enough = |len: usize, valid: &Validity| len >= rows.saturating_sub(valid.nulls());
    match column {
        ColumnValues::Few { numbers, of, valid } => {
            match few_kind(of, &numbers, c, rows).filter(|_| enough(numbers.len(), &valid)) {
                Some((kind, data_type)) => {
                    Ok(kept_few(numbers, kind, &valid).map(|rows| Values::of_kept(rows, data_type)))
                }
                None => pack(ColumnValues::Few { numbers, of, valid }.decode(), c, later),
            }
        }
        ColumnValues::Coded { entries, codes } => match pack(*entries, c, false) {
            Ok(Ok(entries)) if later && !entries.is_empty() => Ok(few_indexed(entries, codes, c.declared)),
            Ok(Ok(entries)) => Ok(Ok(Values::Indexed(Box::new(Indexed::new(
                entries,
                codes.to_wide(),
            ))))),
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
        ColumnValues::Timestamp { mut ticks, valid }
            if plain(DataType::DateTime) && enough(ticks.len(), &valid) =>
        {
            ticks.truncate(rows.saturating_sub(valid.nulls()));
            // (those of whole seconds, as the first ones say)
            let seconds = |t: &i64| *t % (1_000 * TICKS_PER_MS) == 0;
            if later && valid.nulls() == 0 && ticks.iter().take(64).all(seconds) {
                let millis: Vec<i64> = ticks.iter().map(|t| t.div_euclid(TICKS_PER_MS)).collect();
                let from = pq::UNIX_DAY * cv::MS_PER_DAY;
                if let Some(kept) = KeptRows::of_moments(&millis, &[], from, MAX_DAY + 1) {
                    return Ok(Ok(Values::of_kept(kept, DataType::DateTime)));
                }
            }
            // (those between two dates that are read are)
            let ends = [ticks.iter().min(), ticks.iter().max()];
            if ends.into_iter().flatten().any(|t| serial(*t).is_none()) {
                return Err(ColumnValues::Timestamp { ticks, valid });
            }
            // (counted from the first day there may be, all are positive, which divides faster)
            const FROM: i64 = (pq::UNIX_DAY - MIN_DAY) * TICKS_PER_DAY;
            let serials = ticks.iter().map(|t| {
                let millis = t.wrapping_add(FROM) as u64 / TICKS_PER_MS as u64;
                let day = millis / cv::MS_PER_DAY as u64;
                let time = millis - day * cv::MS_PER_DAY as u64;
                cv::ole_value(day as i64 + MIN_DAY, time as i64)
            });
            let serials = serials.collect();
            Ok(spread(serials, &valid, rows).map(|(values, blank)| Values::DateTime { values, blank }))
        }
        ColumnValues::Time { ticks, valid } if plain(DataType::DateTime) && enough(ticks.len(), &valid) => {
            let serials = ticks.into_iter().map(|t| ticks_to_ole(0, t)).collect();
            Ok(spread(serials, &valid, rows).map(|(values, blank)| Values::DateTime { values, blank }))
        }
        ColumnValues::Bool { values, valid } if plain(DataType::Boolean) && enough(values.len(), &valid) => {
            Ok(coded_flags(&values, &valid, rows, later))
        }
        ColumnValues::Decimal {
            unscaled,
            wide,
            scale,
            valid,
        } if plain(DataType::Double) && wide.is_empty() && enough(unscaled.len(), &valid) => {
            if later
                && scale <= 4
                && let Some(wholes) = unscaled
                    .iter()
                    .map(|v| i64::try_from(*v).ok())
                    .collect::<Option<_>>()
            {
                let (wholes, blank) = match spread(wholes, &valid, rows) {
                    Ok(rows) => rows,
                    Err(e) => return Ok(Err(e)),
                };
                // (what a decimal is as a double: its mantissa divided by this power)
                if let Some(kept) = KeptRows::of_parts(&wholes, &blank, 10u32.pow(scale)) {
                    return Ok(Ok(Values::of_kept(kept, DataType::Double)));
                }
            }
            let doubles = pq::doubles(&unscaled, scale);
            Ok(spread(doubles, &valid, rows).map(|(values, blank)| Values::Real { values, blank }))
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
            && enough(unscaled.len(), &valid) =>
        {
            let own = unscaled.iter().take(rows.saturating_sub(valid.nulls()));
            // (every amount that fits is read once; one that does not leaves them all to the general path)
            let factor = 10i64.pow(4u32.saturating_sub(scale));
            let mut exact = true;
            let cents = own.map(|v| {
                let cents = i64::try_from(*v).ok().and_then(|v| v.checked_mul(factor));
                exact &= cents.is_some();
                cents.unwrap_or(0)
            });
            let cents = cents.collect();
            match exact {
                true => {
                    Ok(spread(cents, &valid, rows).map(|(values, blank)| Values::Decimal { values, blank }))
                }
                false => Err(ColumnValues::Decimal {
                    unscaled,
                    wide,
                    scale,
                    valid,
                }),
            }
        }
        ColumnValues::Text(TextValues::Few {
            entries,
            used,
            codes,
            valid,
        }) => {
            // (blanks alone are of any type)
            let own = later && plain(DataType::String) && !used.is_empty();
            let texts: Option<Vec<&str>> = used.iter().map(|at| entries.get(*at as usize)).collect();
            let kept = texts
                .filter(|_| own)
                .and_then(|texts| KeptRows::of_few_texts(texts.into_iter(), over_least(codes.clone())));
            if let Some(kept) = kept {
                return Ok(Ok(Values::of_kept(kept, DataType::String)));
            }
            let few = TextValues::Few {
                entries,
                used,
                codes,
                valid,
            };
            match few.clone().without_gaps() {
                Ok(text) => pack(ColumnValues::Text(text), c, later),
                Err(_) => Err(ColumnValues::Text(few)),
            }
        }
        ColumnValues::Text(TextValues::Pages { parts, valid }) if later && plain(DataType::String) => {
            match parted_rows(parts, &valid) {
                Ok(rows) => Ok(Ok(Values::of_kept(KeptRows::of_texts(rows), DataType::String))),
                Err(parts) => Err(ColumnValues::Text(TextValues::Pages { parts, valid })),
            }
        }
        ColumnValues::Text(text) if plain(DataType::String) => match text_rows(text, rows) {
            // (by the thread that decoded them: the column takes every thread's rows in turn)
            Ok(rows) => Ok(Ok(Values::Texts(rows.shared()))),
            Err(text) => Err(ColumnValues::Text(text)),
        },
        other => Err(other),
    }
}

/// The most digits after the point of the decimals kept in few bytes: those of a currency.
const FEW_DECIMALS: u32 = 4;

/// What the reader is asked of a column that may never be read, of type `ty`: the numbers that load as they are in few bytes, those of
/// a currency with its four decimals.
fn few_of(c: &Conv, ty: ColumnType) -> Option<Few> {
    let few = |scale| Few {
        scale,
        most_scale: FEW_DECIMALS,
        parts: &bicraft_vertipaq::PARTS,
    };
    let decimals = ty == ColumnType::Decimal;
    match c.declared? {
        DataType::Decimal if decimals && currency(c.to.as_ref()) => Some(few(Some(FEW_DECIMALS))),
        DataType::Int64 | DataType::Double | DataType::DateTime if c.to.is_none() => Some(few(None)),
        _ => None,
    }
}

/// The kind of numbers, and how many of them make one, that numbers in few bytes load as, with the column's type; `None`: they do not
/// load as they are.
fn few_kind(of: Of, numbers: &Wholes, c: &Conv, rows: usize) -> Option<((NumberKind, f64, i64), DataType)> {
    let plain = c.to.is_none();
    let (kind, parts, from) = match (of, c.declared?) {
        (Of::Whole, DataType::Int64) if plain => (NumberKind::Int, 1.0, 0),
        (Of::Part(parts), DataType::Double) if plain => (NumberKind::Real, parts, 0),
        // (what a decimal is as a double: its mantissa divided by this power)
        (Of::Decimal { scale, .. }, DataType::Double) if plain && scale <= FEW_DECIMALS => {
            (NumberKind::Real, 10f64.powi(i32::try_from(scale).ok()?), 0)
        }
        (Of::Decimal { scale, .. }, DataType::Decimal)
            if currency(c.to.as_ref()) && scale == FEW_DECIMALS =>
        {
            (NumberKind::Decimal, 1.0, 0)
        }
        (Of::Day, DataType::DateTime) if plain => (NumberKind::DateTime, 1.0, pq::UNIX_DAY),
        (Of::Moment(unit), DataType::DateTime) if plain => {
            let a_day = cv::MS_PER_DAY.checked_div(unit)?;
            (
                NumberKind::DateTime,
                a_day as f64,
                pq::UNIX_DAY.checked_mul(a_day)?,
            )
        }
        _ => return None,
    };
    let ends = (numbers.least.checked_add(from)?, numbers.most.checked_add(from)?);
    // (those of the first day and of the last there may be)
    let days = |n: i64| (n as f64 / parts).floor() as i64;
    if kind == NumberKind::DateTime && (days(ends.0) < MIN_DAY || days(ends.1) > MAX_DAY) {
        return None;
    }
    KeptRows::takes_wholes(kind, parts, ends, rows).then_some(((kind, parts, from), c.declared?))
}

/// Codes as the column takes them.
fn over_least(codes: Over) -> OverLeast {
    match codes {
        Over::One(o) => OverLeast::One(o),
        Over::Two(o) => OverLeast::Two(o),
        Over::Four(o) => OverLeast::Four(o),
    }
}

/// The rows that `codes` give among `entries`, numbers of a column of type `declared`, the codes as they are.
fn few_indexed(entries: Values, codes: Over, declared: Option<DataType>) -> Result<Values, Error> {
    let refused = || Error::LimitExceeded("a code out of range".into());
    match (entries.into_rows(), declared) {
        (Ok(entries), Some(data_type)) => {
            let kept = KeptRows::of_few_indexed(entries, over_least(codes)).ok_or_else(refused)?;
            Ok(Values::of_kept(kept, data_type))
        }
        (Ok(entries), None) => Ok(Values::Indexed(Box::new(Indexed::new(
            entries.into(),
            codes.to_wide(),
        )))),
        (Err(entries), _) => Ok(Values::Indexed(Box::new(Indexed::new(*entries, codes.to_wide())))),
    }
}

/// Compact numbers in few bytes as the rows of a column, those that `valid` says hold none being blank.
fn kept_few(
    numbers: Wholes,
    (kind, parts, from): (NumberKind, f64, i64),
    valid: &Validity,
) -> Result<KeptRows, Error> {
    let rows = valid.rows();
    let ends = (
        numbers.least.saturating_add(from),
        numbers.most.saturating_add(from),
    );
    let (over, blank) = match numbers.over {
        Over::One(o) => spread(o, valid, rows).map(|(o, blank)| (OverLeast::One(o), blank)),
        Over::Two(o) => spread(o, valid, rows).map(|(o, blank)| (OverLeast::Two(o), blank)),
        Over::Four(o) => spread(o, valid, rows).map(|(o, blank)| (OverLeast::Four(o), blank)),
    }?;
    Ok(KeptRows::of_wholes((kind, parts), ends, over, blank))
}

/// A text column's rows ([`TextRows`]): each distinct text once, or the column's own buffer when most rows
/// have a text of their own. The column back when a row is out of its buffers (the evaluator reports the
/// file) or the texts are too long to be held so.
fn text_rows(text: TextValues, rows: usize) -> Result<TextRows, TextValues> {
    let text = match text {
        pages @ TextValues::Pages { .. } => match paged_rows(pages, rows) {
            Ok(out) => return Ok(out),
            Err(pages) => pages.clone().without_gaps().map_err(|_| pages)?,
        },
        other => other,
    };
    let TextValues::Plain {
        offsets,
        bytes,
        valid,
    } = text
    else {
        return coded_rows(&text, rows).ok_or(text);
    };
    // the whole buffer is checked at once; else each text, what is not UTF-8 replaced
    let whole = String::from_utf8(bytes);
    let looked = match &whole {
        Ok(text) => looked_up((Some(text), text.as_bytes()), &offsets, &valid, rows),
        Err(e) => looked_up((None, e.as_bytes()), &offsets, &valid, rows),
    };
    let (offsets, bytes) = match (looked, whole) {
        (Looked::Up(out), _) => return Ok(*out),
        (Looked::Apart, Ok(text)) => {
            match TextRows::of_buffer(text.into(), offsets, |row| valid.is_valid(row)) {
                Ok(out) => return Ok(out),
                Err((text, offsets)) => (offsets, text.into_bytes()),
            }
        }
        (_, Ok(text)) => (offsets, text.into_bytes()),
        (_, Err(e)) => (offsets, e.into_bytes()),
    };
    Err(TextValues::Plain {
        offsets,
        bytes,
        valid,
    })
}

/// The rows of texts kept as the file's pages have them ([`TextValues::Pages`]), their buffer the column's
/// when most have a text of their own. The column back when a text is not UTF-8 or out of its buffer.
fn paged_rows(pages: TextValues, rows: usize) -> Result<TextRows, TextValues> {
    const GAP: u32 = bicraft_parquet::GAP as u32;
    let TextValues::Pages { mut parts, valid } = pages else {
        return Err(pages);
    };
    let (Some(part), true) = (parts.pop(), parts.is_empty()) else {
        return Err(TextValues::Pages { parts, valid });
    };
    let back = |part| {
        Err(TextValues::Pages {
            parts: vec![part],
            valid: valid.clone(),
        })
    };
    let TextPart {
        start,
        ends,
        marks,
        bytes,
    } = part;
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => {
            let bytes = e.into_bytes();
            return back(TextPart {
                start,
                ends,
                marks,
                bytes,
            });
        }
    };
    let mut out = TextRows::with_capacity(rows);
    let (mut from, mut next) = (start, ends.iter());
    for row in 0..rows {
        if !valid.is_valid(row) {
            out.push_blank();
            continue;
        }
        let to = next.next().copied().unwrap_or(0);
        let t = text.get(from.saturating_add(GAP) as usize..to as usize);
        if !t.is_some_and(|t| out.push(t)) || (out.is_apart() && row < rows / 4) {
            break;
        }
        from = to;
    }
    if out.len() == rows {
        return Ok(out);
    }
    match TextRows::of_pages(text.into(), (ends, marks), (start, GAP), rows, |row| {
        valid.is_valid(row)
    }) {
        Ok(out) => Ok(out),
        Err((text, ends)) => back(TextPart {
            start,
            ends,
            marks,
            bytes: text.into_bytes(),
        }),
    }
}

/// The rows of texts kept as the file's pages have them, each part's in its own buffer, those of `valid` in all. The parts
/// back when one is not UTF-8, or does not have the texts its rows hold.
fn parted_rows(parts: Vec<TextPart>, valid: &Validity) -> Result<Vec<TextRows>, Vec<TextPart>> {
    const GAP: u32 = bicraft_parquet::GAP as u32;
    let texts: usize = parts.iter().map(|p| p.ends.len()).sum();
    if texts != valid.rows().saturating_sub(valid.nulls()) {
        return Err(parts);
    }
    // (texts that come again)
    let pages: Vec<(&[u8], u32, &[u32])> = parts.iter().map(|p| (&*p.bytes, p.start, &*p.ends)).collect();
    let marks = parts.iter().fold(0, |all, p| all | p.marks);
    let all = (&*pages, marks);
    if let Some(rows) = TextRows::shared_pages(all, GAP, valid.rows(), |row| valid.is_valid(row)) {
        return Ok(vec![rows]);
    }
    let mut all: Vec<(Utf8, TextPart)> = Vec::with_capacity(parts.len());
    let mut parts = parts.into_iter();
    while let Some(mut part) = parts.next() {
        match Utf8::marked(std::mem::take(&mut part.bytes), part.marks) {
            Ok(text) => all.push((text, part)),
            Err(bytes) => {
                part.bytes = bytes;
                let read = all.into_iter().map(|(text, mut part)| {
                    part.bytes = text.into_bytes();
                    part
                });
                return Err(read.chain([part]).chain(parts).collect());
            }
        }
    }
    let (mut from, count) = (0usize, all.len());
    let mut rows = Vec::with_capacity(count);
    for (k, (text, part)) in all.into_iter().enumerate() {
        // the rows up to that of its last text, the last part's up to the end
        let to = match (valid.nulls(), count.saturating_sub(1) == k) {
            (_, true) => valid.rows(),
            (0, _) => from.saturating_add(part.ends.len()),
            _ => {
                let held = (from..valid.rows()).filter(|row| valid.is_valid(*row));
                held.take(part.ends.len())
                    .last()
                    .map_or(from, |row| row.saturating_add(1))
            }
        };
        let own = |row: usize| valid.is_valid(from.saturating_add(row));
        let ends = (part.ends, part.marks);
        // (the bytes between two texts being ASCII, a buffer that is UTF-8 has no text that is not)
        let made = TextRows::of_pages(text, ends, (part.start, GAP), to.saturating_sub(from), own);
        rows.push(made.map_err(|_| Vec::new())?);
        from = to;
    }
    Ok(rows)
}

/// What looking a column's texts up gave.
enum Looked {
    Up(Box<TextRows>),
    /// Among the first rows, most have a text of their own.
    Apart,
    /// A row is out of the buffer, or the texts are too long.
    Refused,
}

/// The rows of a buffer of texts, each looked up among those before it; `whole`: the buffer when it is
/// all UTF-8.
fn looked_up(
    (whole, bytes): (Option<&str>, &[u8]),
    offsets: &[u32],
    valid: &Validity,
    rows: usize,
) -> Looked {
    let mut out = TextRows::with_capacity(rows);
    let held = whole.is_some() && offsets.first() == Some(&0) && offsets.len() == rows.saturating_add(1);
    for (row, at) in offsets.windows(2).enumerate().take(rows) {
        if !valid.is_valid(row) {
            out.push_blank();
            continue;
        }
        let &[start, end] = at else { return Looked::Refused };
        let (start, end) = (start as usize, end as usize);
        let pushed = match whole.and_then(|t| t.get(start..end)) {
            Some(t) => out.push(t),
            None => match bytes.get(start..end) {
                Some(b) => out.push(&String::from_utf8_lossy(b)),
                None => return Looked::Refused,
            },
        };
        if !pushed {
            return Looked::Refused;
        }
        if held && out.is_apart() && row < rows / 4 {
            return Looked::Apart;
        }
    }
    if out.len() == rows {
        Looked::Up(Box::new(out))
    } else {
        Looked::Refused
    }
}

/// The rows of a text column given by a dictionary, each entry looked up once, when a row first uses it.
fn coded_rows(text: &TextValues, rows: usize) -> Option<TextRows> {
    let TextValues::Dictionary {
        entries,
        codes,
        valid,
    } = text
    else {
        return None;
    };
    let codes = codes.get(..rows)?;
    let text = |at| entries.get(at);
    match valid.nulls() {
        0 => TextRows::of_dictionary(entries.len(), text, codes, |_| true),
        _ => TextRows::of_dictionary(entries.len(), text, codes, |row| valid.is_valid(row)),
    }
}

/// Compact flags (one per valid row) as their distinct values and one code per row, `later` in few bytes.
fn coded_flags(values: &[bool], valid: &Validity, rows: usize, later: bool) -> Result<Values, Error> {
    // the codes in the order the rows first use them
    let first = values.first().copied().unwrap_or(false);
    let entries = vec![CellValue::Bool(first), CellValue::Bool(!first)];
    let code = |v: &bool| 1 + u8::from(*v != first);
    let codes: Vec<u8> = if valid.nulls() == 0 {
        values.iter().take(rows).map(code).collect()
    } else {
        let mut it = values.iter();
        (0..rows)
            .map(|row| valid.is_valid(row).then(|| it.next()).flatten().map_or(0, code))
            .collect()
    };
    // (blanks alone are of any type)
    if later && !values.is_empty() {
        let kept = KeptRows::of_few(entries, codes);
        let kept = kept.ok_or_else(|| Error::LimitExceeded("a code out of range".into()))?;
        return Ok(Values::of_kept(kept, DataType::Boolean));
    }
    let codes = codes.into_iter().map(u32::from).collect();
    bicraft_vertipaq::CodedColumn::from_codes(entries, codes)
        .map(Values::Coded)
        .map_err(|e| Error::LimitExceeded(e.to_string()))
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
    let mut next = 0usize;
    for (word, from) in valid.words().iter().zip((0..rows).step_by(64)) {
        for row in 0..rows.saturating_sub(from).min(64) {
            let held = word >> row & 1 == 1;
            // (the next value is looked at whether it is this row's or not: no branch to guess)
            let v = values.get(next).copied().unwrap_or_default();
            out.push(if held { v } else { T::default() });
            blank.push(!held);
            next += usize::from(held);
        }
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
            losing: self.losing.clone(),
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
