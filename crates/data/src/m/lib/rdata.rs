//! `RData.FromBinary`: the data frames of an R workspace (`.RData`, `.rda`) or single-object
//! file (`.rds`), read by `bicraft-rdata`, as a record of typed tables
//! (`docs/formats/rdata.md`, *In Power Query*).
//!
//! Role: convert rdata table

use std::rc::Rc;

use bicraft_rdata::{ColumnData, Entry, Error as RError};

use super::misc::binary;
use super::parquet::{UNIX_DAY, ranged};
use super::table::{UniqueNames, col, make};
use super::{Builtin, arg, b, conv_err};
use crate::m::eval::{Interp, TICKS_PER_DAY, TICKS_PER_MS};
use crate::m::value::{Column, Facet, Flow, Kind, MType, Num, Record, Res, Value, err, fatal, unsupported};

pub(crate) static FUNCS: &[Builtin] = &[b("RData.FromBinary", 1, 1, rdata_from_binary)];

/// The field name of a single-object file's data frame, which has no name of its own
/// (BIcraft's reading: Learn describes only workspaces).
const SINGLE: &str = "Data";

fn rdata_err<T>(e: RError) -> Res<T> {
    match e {
        RError::Limit(m) => fatal(crate::Error::LimitExceeded(m)),
        RError::Unsupported(m) => unsupported(format!("R data files: {m}")),
        e @ RError::Malformed(_) => err("DataFormat.Error", format!("The file is {e}.")),
    }
}

/// An error kept as a value (reading it raises it).
fn error_value(reason: &str, message: impl Into<String>) -> Res<Value> {
    match err::<Value>(reason, message) {
        Err(Flow::Err(e)) => Ok(Value::Error(e)),
        other => other,
    }
}

/// A `Date` cell: whole days since 1970-01-01 (a fraction of a day dropped, as R prints it).
fn date(days: f64) -> Res<Value> {
    if !days.is_finite() || days.abs() > 1e8 {
        return error_value("DataFormat.Error", format!("The R date {days} is not a date."));
    }
    ranged(Value::Date(days.floor() as i64 + UNIX_DAY))
}

/// A `POSIXct` cell: seconds since 1970-01-01T00:00:00 UTC, as a datetimezone at +00:00 to the
/// millisecond.
fn datetime(seconds: f64) -> Res<Value> {
    if !seconds.is_finite() || seconds.abs() > 3e11 {
        return error_value("DataFormat.Error", format!("The R time {seconds} is not a time."));
    }
    let ms = (seconds * 1000.0).round() as i64;
    ranged(Value::DateTimeZone(
        ms * TICKS_PER_MS + UNIX_DAY * TICKS_PER_DAY,
        0,
    ))
}

fn opt<T>(v: &[Option<T>], f: impl Fn(&T) -> Res<Value>) -> Res<Vec<Value>> {
    v.iter().map(|x| x.as_ref().map_or(Ok(Value::Null), &f)).collect()
}

/// A column's M type and values.
fn column(data: &ColumnData, rows: usize) -> Res<(MType, Vec<Value>)> {
    let num = |f| MType::facet(Kind::Number, f);
    Ok(match data {
        ColumnData::Logical(v) => (MType::prim(Kind::Logical), opt(v, |&b| Ok(Value::Logical(b)))?),
        ColumnData::Integer(v) => (
            num(Facet::Int32),
            opt(v, |&i| Ok(Value::Number(Num::int(i128::from(i)))))?,
        ),
        ColumnData::Double(v) => (num(Facet::Double), opt(v, |&x| Ok(Value::num(x)))?),
        ColumnData::Text(v) => (MType::prim(Kind::Text), opt(v, |s| Ok(Value::text(s.as_str())))?),
        ColumnData::Date(v) => (MType::prim(Kind::Date), opt(v, |&d| date(d))?),
        ColumnData::DateTime(v) => (MType::prim(Kind::DateTimeZone), opt(v, |&s| datetime(s))?),
        ColumnData::Error(why) => {
            let cell = error_value(
                "DataSource.Error",
                format!("BIcraft does not read this column: {why}."),
            )?;
            (MType::any(), vec![cell; rows])
        }
    })
}

/// A data frame as a table, or the error saying why it does not read.
fn table(interp: &mut Interp, entry: &Entry) -> Res<Value> {
    let frame = match &entry.frame {
        Ok(f) => f,
        Err(why) => {
            return error_value(
                "DataFormat.Error",
                format!("The data frame `{}` does not read: {why}.", entry.name),
            );
        }
    };
    interp.tick((frame.rows as u64).saturating_mul(frame.columns.len() as u64))?;
    let mut columns: Vec<Column> = Vec::with_capacity(frame.columns.len());
    let mut values = Vec::with_capacity(frame.columns.len());
    let mut names = UniqueNames::default();
    for c in &frame.columns {
        let (ty, v) = column(&c.data, frame.rows)?;
        // R allows repeated names; M does not
        columns.push(col(names.name(&c.name), ty));
        values.push(v.into_iter());
    }
    let rows = (0..frame.rows)
        .map(|_| {
            values
                .iter_mut()
                .map(|v| v.next().unwrap_or(Value::Null))
                .collect()
        })
        .collect();
    make(interp, columns, rows)
}

/// `RData.FromBinary(stream)`: a record with a field per data frame of the file, named as the
/// object is in the workspace, each a table typed from its columns (logical, `Int32.Type`,
/// `Double.Type`, text and factors as text, `Date` as date, `POSIXct` as datetimezone at UTC).
/// Objects that are not data frames are left out; a data frame that does not read is an error
/// in its field. A single-object file's data frame is the field `Data`.
fn rdata_from_binary(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    if !matches!(arg(a, 0), Value::Binary(_)) {
        return conv_err(arg(a, 0), "Binary");
    }
    let bytes = binary(arg(a, 0))?;
    interp.tick((bytes.len() / 64) as u64)?;
    let caps = bicraft_rdata::Caps {
        max_bytes: interp.limits.max_bytes.saturating_mul(4),
        max_rows: interp.limits.max_rows,
        ..bicraft_rdata::Caps::default()
    };
    let file = match bicraft_rdata::read(&bytes, &caps) {
        Ok(f) => f,
        Err(e) => return rdata_err(e),
    };
    let mut fields: Vec<(Rc<str>, Value)> = Vec::with_capacity(file.frames.len());
    for entry in &file.frames {
        let name: Rc<str> = match file.kind {
            bicraft_rdata::Kind::Single => Rc::from(SINGLE),
            bicraft_rdata::Kind::Workspace => Rc::from(entry.name.as_str()),
        };
        if fields.iter().any(|(n, _)| *n == name) {
            continue;
        }
        fields.push((name, table(interp, entry)?));
    }
    Ok(Value::Record(Rc::new(Record::new(fields))))
}
