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
//! record, the file is read row group by row group and each column's values are converted
//! straight into the loaded column, with the conversions `Parquet.Document` and the load make
//! (`lib::parquet::m_value`, then `super::cell` and the coercion). With a sink, each row group
//! goes to the sink and is dropped, so the file is never held whole; without one, the rows are
//! kept, under the evaluator's row and cell caps.
//!
//! The result is the evaluator's: same names, types, values, error values loaded as blanks (or
//! the first one with `strict_errors`), the same row cap. Anything else (another shape, a file in
//! memory, an error the evaluator reports) returns `None` and the evaluator runs the query.

use bicraft_parquet::{Budget, ColumnType, Value as PqValue};

use super::convert::CultureInfo;
use super::eval::Interp;
use super::fastcsv::{CountSink, Steps};
use super::fastload::{Conv, Types, fail, table, types_step};
use super::lib::parquet as pq;
use super::value::Value;
use crate::{CellValue, DataType, Error, SourceOptions, TableData};

/// Loads `main` by the fast path when it has the shape; `None` otherwise (the caller evaluates
/// it). With a sink, the rows go to it row group by row group (see `fastcsv::try_load_into`).
pub(super) fn try_load_into(
    main: &super::ast::Expr,
    interp: &mut Interp,
    opts: &SourceOptions,
    sink: Option<CountSink<'_>>,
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
    bin.file_path()?;
    // a file the evaluator would refuse or report on: it does
    let reader = pq::open(interp, &content).ok()?;
    load(reader, types.as_ref(), interp, opts, sink)
}

fn load(
    mut reader: bicraft_parquet::Reader<pq::Source>,
    types: Option<&Types>,
    interp: &mut Interp,
    opts: &SourceOptions,
    mut sink: Option<CountSink<'_>>,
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
    let culture = types.map_or_else(|| interp.culture.clone(), |t| t.culture.clone());
    let caps = pq::caps(&interp.limits);
    let nulls = !opts.strict_errors;
    let groups: Vec<usize> = reader.groups().to_vec();
    // the texts kept: the whole file's without a sink, one row group's with one
    let mut budget = Budget::new(caps.max_value_bytes, caps.max_value_total);
    let mut kept: Vec<Vec<CellValue>> = cols.iter().map(|_| Vec::new()).collect();
    let mut rows = 0usize;
    for (gi, &n) in groups.iter().enumerate() {
        rows = rows.saturating_add(n);
        if let Err(e) = interp.check_rows(rows) {
            return fail(e);
        }
        if let Err(e) = interp.tick((n as u64).saturating_mul(cols.len() as u64 + 1)) {
            return fail(e);
        }
        if sink.is_some() {
            budget = Budget::new(caps.max_value_bytes, caps.max_value_total);
        }
        let group = match reader.read_group(gi, n, &mut budget) {
            Ok(g) => g,
            Err(e) => {
                return match pq::pq_err::<()>(e) {
                    Err(f) => fail(f),
                    Ok(()) => None,
                };
            }
        };
        let mut errors = vec![0usize; cols.len()];
        let mut converted = Vec::with_capacity(cols.len());
        for (((c, ty), values), errs) in cols.iter().zip(&tys).zip(group).zip(errors.iter_mut()) {
            let mut out = Vec::new();
            if out.try_reserve_exact(values.len()).is_err() {
                return Some(Err(Error::LimitExceeded(format!("cannot hold {n} rows"))));
            }
            for v in values {
                // a value the evaluator raises on or refuses to load: it reports it, at the row
                // and column it finds first
                out.push(convert(v, *ty, c, &culture, nulls, errs)?);
            }
            converted.push(out);
        }
        match sink.as_mut() {
            Some(sink) => {
                let chunk = match table(&cols, converted) {
                    Ok(t) => t,
                    Err(e) => return Some(Err(e)),
                };
                if let Err(e) = sink(chunk, &errors) {
                    return Some(Err(e));
                }
            }
            None => {
                for (k, mut c) in kept.iter_mut().zip(converted) {
                    k.append(&mut c);
                }
            }
        }
    }
    let t = match table(&cols, kept) {
        Ok(t) => t,
        Err(e) => return Some(Err(e)),
    };
    Some(Ok((t, rows)))
}

/// One value as the evaluator loads it; `None` when `Parquet.Document` would raise or the load
/// refuses it (the evaluator reports it).
fn convert(
    v: PqValue,
    ty: ColumnType,
    c: &Conv,
    culture: &CultureInfo,
    nulls: bool,
    errors: &mut usize,
) -> Option<CellValue> {
    let cell = match (v, c.declared) {
        (PqValue::Null, _) => CellValue::Null,
        (PqValue::Text(t), Some(DataType::String)) if c.to.is_none() => CellValue::Text(t),
        (v, _) => {
            let m = pq::m_value(v, ty).ok()?;
            let mut erred = false;
            let cell = c.load(m, culture, nulls, &mut erred)?;
            if erred {
                *errors += 1;
            }
            return Some(cell);
        }
    };
    c.coerce(cell)
}
