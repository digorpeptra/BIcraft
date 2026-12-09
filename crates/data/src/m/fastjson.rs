//! The fast path of the Navigator's query of a JSON list of records
//! (`docs/formats/data-sources.md`, *Fast Excel and JSON loading*):
//!
//! Role: load json (fast-path)
//!
//! ```text
//! let
//!     Source = Json.Document(File.Contents("…")),
//!     #"Converted to Table" = Table.FromRecords(Source),
//!     #"Changed Type" = Table.TransformColumnTypes(#"Converted to Table", {{"Date", type date}, …})
//! in
//!     #"Changed Type"
//! ```
//!
//! (with or without the type step, also as nested calls). Instead of a record of M values per
//! item, a table of them and the load's conversion of each, the document is read record by
//! record (`json::Records`) and each field is converted straight into its column with the
//! conversions `Table.TransformColumnTypes` and the load make (`fastload::Conv`), with exact
//! fast forms for whole numbers, amounts, ISO dates and texts. The columns are the first
//! record's fields, as `Table.FromRecords` takes them.
//!
//! The result is the evaluator's: same names, types, values, errors loaded as blanks, the same
//! row cap. A field holding an object or a list, a record without one of the columns, an empty
//! list, a document `Json.Document` refuses, or anything else the evaluator reports returns
//! `None`: the evaluator runs the query.

use std::borrow::Cow;

use super::ast::Expr;
use super::convert::CultureInfo;
use super::eval::Interp;
use super::fastcsv::{CountSink, Steps};
use super::fastload::{Conv, Types, fail, table, types_step};
use super::json::{Records, Scalar, Stop};
use super::value::{Facet, Kind, MType, Num, Value};
use crate::value as cv;
use crate::{CellValue, Error, SourceOptions, TableData};

/// Loads `main` by the fast path when it has the shape; `None` otherwise (the caller evaluates
/// it). With a sink, the rows go to it in one chunk.
pub(super) fn try_load_into(
    main: &Expr,
    interp: &mut Interp,
    opts: &SourceOptions,
    sink: Option<CountSink<'_>>,
) -> Option<Result<(TableData, usize), Error>> {
    let (steps, body) = Steps::of(main, interp, opts);
    let top = steps.resolve(body);
    let (types, after) = types_step(&steps, interp, top)?;
    let fr = steps.call(interp, after, "Table.FromRecords")?;
    if fr.len() != 1 {
        return None;
    }
    let doc = steps.call(interp, steps.resolve(fr.first()?), "Json.Document")?;
    let content = steps.value(interp, doc.first())?;
    let encoding = super::lib::opt_number(&steps.value(interp, doc.get(1))?).ok()?;
    let Value::Binary(bin) = &content else {
        return None;
    };
    bin.file_path()?;
    let text = match super::lib::source::source_text(interp, &content, encoding) {
        Ok(t) => t,
        Err(f) => return fail(f),
    };
    if let Err(f) = interp.tick((text.len() / 16) as u64) {
        return fail(f);
    }
    let max_items = interp.limits.max_rows.saturating_mul(16);
    let depth = interp.limits.max_eval_depth.min(512);
    let records = Records::new(text.trim_start_matches('\u{feff}'), depth, max_items).ok()?;
    load(interp, opts, records, types.as_ref(), sink)
}

/// A column's fast form.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fast {
    None,
    Text,
    Int,
    Currency,
    Date,
}

struct Out {
    conv: Conv,
    fast: Fast,
    values: Vec<CellValue>,
    errors: usize,
}

fn load(
    interp: &mut Interp,
    opts: &SourceOptions,
    mut records: Records<'_>,
    types: Option<&Types>,
    sink: Option<CountSink<'_>>,
) -> Option<Result<(TableData, usize), Error>> {
    let nulls = !opts.strict_errors;
    let culture = types.map_or_else(|| interp.culture.clone(), |t| t.culture.clone());
    // the first record: the columns, its fields in order (a repeated key keeps the last value
    // in the first key's place)
    let mut names: Vec<Cow<'_, str>> = Vec::new();
    let mut vals: Vec<Option<Scalar<'_>>> = Vec::new();
    let more = records
        .next(|k, v| {
            match names.iter().position(|n| *n == k) {
                Some(i) => {
                    if let Some(slot) = vals.get_mut(i) {
                        *slot = Some(v);
                    }
                }
                None => {
                    names.push(k);
                    vals.push(Some(v));
                }
            }
            Ok(())
        })
        .ok()?;
    // an empty list: a table without columns
    if !more || names.is_empty() {
        return None;
    }
    if names.len() > interp.limits.max_columns {
        return None;
    }
    // a type step naming a column the records do not have: the evaluator reports it
    if let Some(t) = types
        && t.ops.iter().any(|(n, _)| !names.iter().any(|m| m == n))
    {
        return None;
    }
    let mut cols = Vec::with_capacity(names.len());
    for n in &names {
        let to = Types::of(types, n);
        let fast = match &to {
            Some(MType {
                kind: Kind::Number,
                facet: Facet::Int64,
                ..
            }) => Fast::Int,
            Some(MType {
                kind: Kind::Number,
                facet: Facet::Currency,
                ..
            }) => Fast::Currency,
            Some(MType {
                kind: Kind::Date | Kind::DateTime,
                ..
            }) => Fast::Date,
            Some(MType { kind: Kind::Text, .. }) => Fast::Text,
            _ => Fast::None,
        };
        cols.push(Out {
            conv: Conv::new(n.to_string(), &MType::any(), to)?,
            fast,
            values: Vec::new(),
            errors: 0,
        });
    }
    let mut rows = 0usize;
    loop {
        rows += 1;
        // past a cap: the evaluator reads the whole document first, and may refuse it for
        // another reason (its number of values); it reports it
        if interp.check_rows(rows).is_err()
            || interp.tick(1 + types.map_or(0, |t| t.ops.len() as u64)).is_err()
        {
            return None;
        }
        for (out, v) in cols.iter_mut().zip(vals.iter_mut()) {
            // a record without one of the columns: the evaluator reports it
            let v = v.take()?;
            let cell = convert(v, out, &culture, nulls)?;
            out.values.push(cell);
        }
        let mut hint = 0usize;
        let more = records.next(|k, v| {
            // the fields usually come in the columns' order
            let i = match names.get(hint) {
                Some(n) if *n == k => Some(hint),
                _ => names.iter().position(|n| *n == k),
            };
            hint = hint.saturating_add(1);
            // a field that is not a column is left out
            if let Some(slot) = i.and_then(|i| vals.get_mut(i)) {
                *slot = Some(v);
            }
            Ok(())
        });
        match more {
            Ok(true) => {}
            Ok(false) => break,
            Err(Stop::Shape | Stop::Bad) => return None,
        }
    }
    let errors: Vec<usize> = cols.iter().map(|c| c.errors).collect();
    let mut values = Vec::with_capacity(cols.len());
    let mut convs = Vec::with_capacity(cols.len());
    for c in cols {
        values.push(c.values);
        convs.push(c.conv);
    }
    let t = match table(&convs, values) {
        Ok(t) => t,
        Err(e) => return Some(Err(e)),
    };
    match sink {
        None => Some(Ok((t, rows))),
        Some(sink) => {
            let columns = match super::without_rows(&t) {
                Ok(c) => c,
                Err(e) => return Some(Err(e)),
            };
            if let Err(e) = sink(t.into(), &errors) {
                return Some(Err(e));
            }
            Some(Ok((columns, rows)))
        }
    }
}

/// One field's value as the evaluator loads it; `None` when `Json.Document` refuses it or the
/// load does (the evaluator reports it).
fn convert(v: Scalar<'_>, out: &mut Out, culture: &CultureInfo, nulls: bool) -> Option<CellValue> {
    let fast = match (&v, out.fast) {
        (Scalar::Num(t), Fast::Int) => cv::fast_int(t).map(CellValue::Int),
        (Scalar::Num(t), Fast::Currency) => cv::fast_fixed(t, b'.').map(CellValue::Decimal),
        (Scalar::Str(s), Fast::Date) => cv::fast_iso_day(s).map(|d| CellValue::DateTime(d as f64)),
        (Scalar::Str(_), Fast::Text) => match v {
            Scalar::Str(s) => return Some(CellValue::Text(s.into_owned())),
            _ => None,
        },
        _ => None,
    };
    if let Some(c) = fast {
        return Some(c);
    }
    let m = match v {
        Scalar::Null => Value::Null,
        Scalar::Bool(b) => Value::Logical(b),
        Scalar::Num(t) => Value::Number(Num::parse(t)?),
        Scalar::Str(s) => Value::text(&*s),
    };
    let mut erred = false;
    let cell = out.conv.load(m, culture, nulls, &mut erred)?;
    if erred {
        out.errors += 1;
    }
    Some(cell)
}
