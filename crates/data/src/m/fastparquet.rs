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
//! `Table.TransformColumnTypes(…, {{name, type}, …}[, culture])` step, with columns chosen before or
//! after it by `Table.SelectColumns` or `Table.RemoveColumns`: only those kept are read). Instead of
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
    Budget, ColumnType, ColumnValues, FileSource, Reader, TextValues, Texts, Validity, Value as PqValue,
};

use super::convert::CultureInfo;
use super::csvrows::Column;
use super::eval::{Interp, MAX_DAY, MIN_DAY};
use super::fastcsv::{CountSink, Steps};
use super::fastload::{Chosen, Columns, Conv, Step, Types, chosen_step, chunk, table};
use super::lib::parquet as pq;
use super::parquetwork::{self, Stop, Work};
use super::value::{Facet, Flow, Kind, MType, Value};
use crate::csvscan;
use crate::value as cv;
use crate::{CellValue, Chunk, DataType, DateKind, Error, SourceOptions, TableData, Values};
use bicraft_vertipaq::TextRows;

/// The columns `main` gives when it has the shape of a query read here and a load leaves none of them out.
pub(super) fn columns(main: &super::ast::Expr, interp: &mut Interp, opts: &SourceOptions) -> Option<Columns> {
    let Query {
        reader,
        chosen,
        types,
        ..
    } = query(main, interp, opts)?;
    let (places, left) = picked(&reader, &chosen, types.as_ref())?;
    let all = reader.columns();
    let kept = places.iter().filter_map(|at| all.get(*at));
    let typed = |(name, ty): &(String, ColumnType)| {
        let to = Types::of(types.as_ref(), name).unwrap_or_else(|| pq::m_type(*ty));
        (name.clone(), to.kind, to.facet)
    };
    left.is_empty().then(|| kept.map(typed).collect())
}

/// A query of the shape read here.
struct Query {
    reader: Reader<FileSource>,
    path: std::path::PathBuf,
    chosen: Chosen,
    types: Option<Types>,
}

/// `main` when it has the shape: its file opened, and what the steps after it keep.
fn query(main: &super::ast::Expr, interp: &mut Interp, opts: &SourceOptions) -> Option<Query> {
    let (steps, body) = Steps::of(main, interp, opts);
    let top = steps.resolve(body);
    let (chosen, types, source) = chosen_step(&steps, interp, top)?;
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
        chosen,
        types,
    })
}

/// The places among [`Reader::columns`] of the columns the query keeps, and the names of those of them a
/// load leaves out; `None` when the evaluator must read the file.
fn picked(
    reader: &Reader<FileSource>,
    chosen: &Chosen,
    types: Option<&Types>,
) -> Option<(Vec<usize>, Vec<String>)> {
    // two columns of one name: the evaluator reports them
    let read = reader.columns();
    let named = |c: &Result<usize, String>| match c {
        Ok(at) => read.get(*at).map_or_else(String::new, |(name, _)| name.clone()),
        Err(name) => name.clone(),
    };
    let all: Vec<(String, Result<usize, String>)> =
        reader.order().into_iter().map(|c| (named(&c), c)).collect();
    let mut names = std::collections::HashSet::with_capacity(all.len());
    if !all.iter().all(|(name, _)| names.insert(name.clone())) {
        return None;
    }
    let mut left: Vec<String> = Vec::new();
    let mut places: Vec<usize> = Vec::new();
    for (_, column) in chosen.of(all, Types::ops(types), |(name, _)| name)? {
        match column {
            Ok(at) => places.push(at),
            Err(name) => left.push(name),
        }
    }
    // a type step does not make a column loadable that the load leaves out: the evaluator reports it
    let refused = Types::ops(types).iter().any(|(name, _)| left.contains(name));
    (!refused).then_some((places, left))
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
    let query = query(main, interp, opts)?;
    load(query, interp, opts, sink, packed)
}

/// The columns of some rows, converted: in column order to keep (no sink), or the chunk the sink
/// takes, built on the thread that made the last one.
enum Body {
    Columns(Vec<Vec<CellValue>>),
    Chunk(Chunk),
}

fn load(
    query: Query,
    interp: &mut Interp,
    opts: &SourceOptions,
    mut sink: Option<CountSink<'_>>,
    packed: bool,
) -> Option<Result<(TableData, usize), Error>> {
    let mut reader = query.reader;
    let types = query.types.as_ref();
    // the columns kept, and those of them a load leaves out
    let (places, left) = picked(&reader, &query.chosen, types)?;
    if !query.chosen.is_all() {
        reader.select(&places);
    }
    let mut cols: Vec<Conv> = Vec::new();
    let mut tys: Vec<ColumnType> = Vec::new();
    for (name, ty) in reader.columns() {
        let to = Types::of(types, &name);
        let mut conv = Conv::new(name, &pq::m_type(ty), to)?;
        if conv.to.as_ref().is_some_and(|to| loads_alike(ty, to)) {
            conv.to = None;
        }
        cols.push(conv);
        tys.push(ty);
    }
    if packed && sink.is_some() {
        reader.tag_texts(bicraft_vertipaq::text_tag);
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
            ty: *ty,
        });
    }
    let culture = types.map_or_else(|| interp.culture.clone(), |t| t.culture.clone());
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
    let convert = |column: usize, values: ColumnValues| match jobs.get(column) {
        Some(job) => match column_values(values, job, &culture, nulls, packed) {
            Some(Ok(values)) => Ok(values),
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
        path: &query.path,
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
    let done = parquetwork::each(&work, |(n, body, errors)| {
        rows = rows.saturating_add(n);
        let cells = (n as u64).saturating_mul(cols.len() as u64 + 1);
        if let Err(e) = interp.check_rows(rows).and_then(|()| interp.tick(cells)) {
            stopped = Some(match e {
                Flow::Fatal(e) => Some(e),
                Flow::Err(_) => None,
            });
            return false;
        }
        match (sink.as_mut(), body) {
            (Some(sink), Body::Chunk(chunk)) => {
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
        && let Ok(coded) = bicraft_vertipaq::CodedColumn::from_codes(values.into_cells(), codes.clone())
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
        ColumnValues::Coded { .. } => None,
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
                |v| flags.then_some(CellValue::Bool(*v)),
                |v| PqValue::Bool(*v),
            )
        }
        ColumnValues::Int { values, valid } => compact(
            &mut cells,
            &values,
            &valid,
            rows,
            |v| match step {
                None if ints => Some(CellValue::Int(*v)),
                Some(_) if number => Some(CellValue::Real(*v as f64)),
                Some(_) if money => v.checked_mul(10_000).map(CellValue::Decimal),
                _ => None,
            },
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
                } else if money {
                    cents(*v).map(CellValue::Decimal)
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
            |ms| dates.then(|| CellValue::DateTime(cv::ole_value(0, *ms))),
            |ms| PqValue::Time(*ms),
        ),
        ColumnValues::Timestamp { millis, valid } => compact(
            &mut cells,
            &millis,
            &valid,
            rows,
            |ms| {
                match step {
                    None if dates => serial(*ms).map(CellValue::DateTime),
                    // (one with an offset is read in the caller's time zone)
                    Some((Kind::Date, _)) if ty == ColumnType::DateTime => {
                        moment(*ms).map(|(day, _)| CellValue::DateTime(day as f64))
                    }
                    _ => None,
                }
            },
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
            TextValues::Pages { .. } => None,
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
                let cell = cells.general(PqValue::Text(entry.to_string()))?;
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
        let text = String::from_utf8_lossy(bicraft_parquet::plain_at(offsets, bytes, row)?).into_owned();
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
    convert_column(column, job.ty, &c, (culture, nulls, packed))
}

/// The day and the millisecond of the day of a timestamp `millis` after 1970, in years 100 to 9999.
fn moment(millis: i64) -> Option<(i64, i64)> {
    let day = millis.div_euclid(cv::MS_PER_DAY).checked_add(pq::UNIX_DAY)?;
    let time = millis.rem_euclid(cv::MS_PER_DAY);
    (MIN_DAY..=MAX_DAY).contains(&day).then_some((day, time))
}

/// The date serial of a timestamp `millis` after 1970, in years 100 to 9999.
fn serial(millis: i64) -> Option<f64> {
    moment(millis).map(|(day, time)| cv::ole_value(day, time))
}

/// A column packed for the chunk when every row takes a branch of [`convert_column`] that loads
/// the value straight, with the same cells: whole numbers, doubles, dates, times and decimals of a
/// column loaded as they are, a currency's exact ten-thousandths, and truth values and texts, or a
/// column of these numbers left as a dictionary, as distinct values and one code per row. The column
/// back when a row would go through the general path (or the evaluator); `Err`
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
        ColumnValues::Timestamp { mut millis, valid }
            if plain(DataType::DateTime) && enough(millis.len(), &valid) =>
        {
            millis.truncate(rows.saturating_sub(valid.nulls()));
            // (those between two dates that are read are)
            let ends = [millis.iter().min(), millis.iter().max()];
            if ends.into_iter().flatten().any(|ms| serial(*ms).is_none()) {
                return Err(ColumnValues::Timestamp { millis, valid });
            }
            let serials = millis.iter().map(|ms| {
                let (day, time) = (ms.div_euclid(cv::MS_PER_DAY), ms.rem_euclid(cv::MS_PER_DAY));
                cv::ole_value(day + pq::UNIX_DAY, time)
            });
            let serials = serials.collect();
            Ok(spread(serials, &valid, rows).map(|(values, blank)| Values::DateTime { values, blank }))
        }
        ColumnValues::Time { millis, valid } if plain(DataType::DateTime) && enough(millis.len(), &valid) => {
            let serials = millis.into_iter().map(|ms| cv::ole_value(0, ms)).collect();
            Ok(spread(serials, &valid, rows).map(|(values, blank)| Values::DateTime { values, blank }))
        }
        ColumnValues::Bool { values, valid } if plain(DataType::Boolean) && enough(values.len(), &valid) => {
            Ok(coded_flags(&values, &valid, rows))
        }
        ColumnValues::Decimal {
            unscaled,
            wide,
            scale,
            valid,
        } if plain(DataType::Double) && wide.is_empty() && enough(unscaled.len(), &valid) => {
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
        ColumnValues::Text(text) if plain(DataType::String) => match text_rows(text, rows) {
            // (by the thread that decoded them: the column takes every thread's rows in turn)
            Ok(rows) => Ok(Ok(Values::Texts(rows.shared()))),
            Err(text) => Err(ColumnValues::Text(text)),
        },
        other => Err(other),
    }
}

/// A text column's rows ([`TextRows`]): each distinct text once, or the column's own buffer when most rows
/// have a text of their own. The column back when a row is out of its buffers (the evaluator reports the
/// file) or the texts are too long to be held so.
fn text_rows(text: TextValues, rows: usize) -> Result<TextRows, TextValues> {
    let text = match text {
        TextValues::Pages {
            ends,
            tags,
            bytes,
            valid,
        } => match paged_rows((ends, tags), bytes, valid, rows) {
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
    let (offsets, whole) = match (looked, whole) {
        (Looked::Up(out), _) => return Ok(out),
        (Looked::Apart, Ok(text)) => match TextRows::of_buffer(text, offsets, |row| valid.is_valid(row)) {
            Ok(out) => return Ok(out),
            Err((text, offsets)) => (offsets, Ok(text)),
        },
        (_, whole) => (offsets, whole),
    };
    Err(TextValues::Plain {
        offsets,
        bytes: whole.map_or_else(std::string::FromUtf8Error::into_bytes, String::into_bytes),
        valid,
    })
}

/// The rows of texts kept as the file's pages have them ([`TextValues::Pages`]), their buffer the column's
/// when most have a text of their own. The column back when a text is not UTF-8 or out of its buffer.
fn paged_rows(
    (ends, tags): (Vec<u32>, Vec<u32>),
    bytes: Vec<u8>,
    valid: Validity,
    rows: usize,
) -> Result<TextRows, TextValues> {
    const GAP: u32 = bicraft_parquet::GAP as u32;
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => {
            let bytes = e.into_bytes();
            return Err(TextValues::Pages {
                ends,
                tags,
                bytes,
                valid,
            });
        }
    };
    let mut out = TextRows::with_capacity(rows);
    let (mut from, mut next) = (0u32, ends.iter().zip(&tags));
    for row in 0..rows {
        if !valid.is_valid(row) {
            out.push_blank();
            continue;
        }
        let (to, tag) = next.next().map_or((0, 0), |(to, tag)| (*to, *tag));
        let t = text.get(from.saturating_add(GAP) as usize..to as usize);
        if !t.is_some_and(|t| out.push_tagged(tag, t)) || (out.is_apart() && row < rows / 4) {
            break;
        }
        from = to;
    }
    if out.len() == rows {
        return Ok(out);
    }
    let made = TextRows::of_pages(text, (ends, tags), GAP, rows, |row| valid.is_valid(row));
    made.map_err(|(text, ends)| TextValues::Pages {
        ends,
        tags: Vec::new(),
        bytes: text.into_bytes(),
        valid,
    })
}

/// What looking a column's texts up gave.
enum Looked {
    Up(TextRows),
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
        Looked::Up(out)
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
    TextRows::of_dictionary(
        entries.len(),
        |at| entries.get(at),
        codes,
        |row| valid.is_valid(row),
    )
}

/// Compact flags (one per valid row) as their distinct values and one code per row.
fn coded_flags(values: &[bool], valid: &Validity, rows: usize) -> Result<Values, Error> {
    // the codes in the order the rows first use them
    let first = values.first().copied().unwrap_or(false);
    let code = |v: &bool| 1 + u32::from(*v != first);
    let codes = if valid.nulls() == 0 {
        values.iter().take(rows).map(code).collect()
    } else {
        let mut it = values.iter();
        (0..rows)
            .map(|row| valid.is_valid(row).then(|| it.next()).flatten().map_or(0, code))
            .collect()
    };
    let entries = vec![CellValue::Bool(first), CellValue::Bool(!first)];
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
