//! `DeltaLake.Table`: the rows of a Delta Lake table's last version, from the listing of its
//! folder (`docs/formats/data-sources.md`, *Delta Lake tables*). The log is replayed by
//! [`super::delta_log`], the data files read by `bicraft-parquet`.
//!
//! Role: convert parquet table

use bicraft_parquet::{Budget, ColumnType, Error as PqError, Reader, Value as PqValue};

use super::delta_log::{DataFile, DeltaColumn, DeltaType, Tree, bad, snapshot};
use super::parquet::{caps, m_type, m_value, pq_err, source};
use super::table::{col, make};
use super::{Builtin, arg, b, conv_err, tbl};
use crate::m::decimal::Dec;
use crate::m::eval::{Interp, TICKS_PER_DAY, TICKS_PER_MS};
use crate::m::remote::force_value;
use crate::m::value::{Num, Res, Value, fatal, unsupported};

pub(crate) static FUNCS: &[Builtin] = &[b("DeltaLake.Table", 1, 2, delta_table)];

/// The Parquet type a column's values have, which gives its M type.
fn file_type(t: DeltaType) -> ColumnType {
    match t {
        DeltaType::Text => ColumnType::Text,
        DeltaType::Int(8) => ColumnType::Int8,
        DeltaType::Int(16) => ColumnType::Int16,
        DeltaType::Int(32) => ColumnType::Int32,
        DeltaType::Int(_) => ColumnType::Int64,
        DeltaType::Float => ColumnType::Single,
        DeltaType::Double => ColumnType::Double,
        DeltaType::Decimal => ColumnType::Decimal,
        DeltaType::Logical => ColumnType::Logical,
        DeltaType::Binary => ColumnType::Binary,
        DeltaType::Date => ColumnType::Date,
        DeltaType::Timestamp => ColumnType::DateTimeZone,
        DeltaType::TimestampNtz => ColumnType::DateTime,
        DeltaType::Void => ColumnType::Null,
    }
}

/// Whether a file's column of type `file` may hold a column of type `ty`. Integers may be
/// annotated with another width (each value is checked); an `INT96` timestamp, UTC in a Delta
/// table, is read without a zone.
fn holds(ty: DeltaType, file: ColumnType) -> bool {
    use ColumnType as C;
    match ty {
        DeltaType::Int(_) => matches!(file, C::Int8 | C::Int16 | C::Int32 | C::Int64),
        DeltaType::Timestamp => matches!(file, C::DateTimeZone | C::DateTime),
        _ => file == file_type(ty),
    }
}

fn fits(i: i64, bits: u32) -> bool {
    let shift = 64u32.saturating_sub(bits).min(63);
    (i << shift) >> shift == i
}

/// A partition value (*Partition Value Serialization*); `None` when it is not one of its type.
fn partition_value(s: &str, ty: DeltaType) -> Res<Option<Value>> {
    let zoned = s
        .split_once(['T', ' '])
        .is_some_and(|(_, time)| time.ends_with('Z') || time.contains(['+', '-']));
    let moment = || {
        let (day, ms) = crate::value::split_ole(crate::value::parse_iso_datetime(s)?)?;
        day.checked_mul(TICKS_PER_DAY)?
            .checked_add(ms.checked_mul(TICKS_PER_MS)?)
    };
    Ok(match ty {
        // an empty text is null whatever the type
        _ if s.is_empty() => Some(Value::Null),
        DeltaType::Text => Some(Value::text(s)),
        DeltaType::Int(bits) => {
            let i = s.parse::<i64>().ok().filter(|i| fits(*i, bits));
            i.map(|i| Value::Number(Num::int(i128::from(i))))
        }
        DeltaType::Float => s.parse::<f32>().ok().map(|x| Value::num(f64::from(x))),
        DeltaType::Double => s.parse().ok().map(Value::num),
        DeltaType::Decimal => Dec::parse(s).map(Value::dec),
        DeltaType::Logical => match s {
            "true" => Some(Value::Logical(true)),
            "false" => Some(Value::Logical(false)),
            _ => None,
        },
        DeltaType::Binary if s.is_ascii() => Some(Value::bytes(s.as_bytes().to_vec())),
        DeltaType::Binary => {
            return unsupported("Delta Lake tables: a binary partition value with bytes over 127");
        }
        DeltaType::Date => {
            let mut parts = s.splitn(3, '-').map(|p| {
                let digits = p.len() <= 4 && p.bytes().all(|b| b.is_ascii_digit());
                p.parse::<i64>().ok().filter(|_| digits)
            });
            match (
                parts.next().flatten(),
                parts.next().flatten(),
                parts.next().flatten(),
            ) {
                (Some(y), Some(m), Some(d)) => crate::value::ole_date(y, m, d).ok().map(Value::Date),
                _ => None,
            }
        }
        DeltaType::Timestamp if zoned => moment().map(|t| Value::DateTimeZone(t, 0)),
        DeltaType::Timestamp if moment().is_some() => {
            return unsupported(format!(
                "Delta Lake tables: the partition timestamp `{s}` has no time zone (it is in the one of \
                 the system that wrote the table, which the table does not name)"
            ));
        }
        DeltaType::TimestampNtz if !zoned => moment().map(Value::DateTime),
        DeltaType::Timestamp | DeltaType::TimestampNtz | DeltaType::Void => None,
    })
}

/// Where a column's values come from in one data file.
enum From {
    /// The same value in every row: a partition value, or null for a column the file lacks.
    Constant(Value),
    /// A column of the file.
    Column(usize),
}

fn sources(columns: &[DeltaColumn], file: &DataFile, held: &[(String, ColumnType)]) -> Res<Vec<From>> {
    let mut out = Vec::with_capacity(columns.len());
    for c in columns {
        if c.partition {
            let value = match file.partition.get(&c.physical) {
                Some(Value::Null) => Some(Value::Null),
                Some(Value::Text(s)) => partition_value(s, c.ty)?,
                _ => None,
            };
            let Some(value) = value else {
                return bad(format!(
                    "the file `{}` has no valid value of the partition column `{}`",
                    file.path, c.name
                ));
            };
            out.push(From::Constant(value));
            continue;
        }
        // column names are unique whatever their case
        let same = held.iter().position(|(n, _)| **n == *c.physical);
        let lower = c.physical.to_lowercase();
        let place = same.or_else(|| held.iter().position(|(n, _)| n.to_lowercase() == lower));
        let found = place.and_then(|i| held.get(i).map(|(_, ty)| (i, *ty)));
        out.push(match found {
            Some((i, _)) if out.iter().any(|f| matches!(f, From::Column(k) if *k == i)) => {
                return bad(format!(
                    "the column `{}` is read from a column of its files that another one is",
                    c.name
                ));
            }
            Some((i, ty)) if holds(c.ty, ty) => From::Column(i),
            Some((_, ty)) => {
                return bad(format!(
                    "the column `{}` of the file `{}` is of another type ({ty:?}) than the table's",
                    c.name, file.path
                ));
            }
            None => From::Constant(Value::Null),
        });
    }
    Ok(out)
}

fn cell(v: PqValue, c: &DeltaColumn, file: &DataFile) -> Res<Value> {
    if let (PqValue::Int(i), DeltaType::Int(bits)) = (&v, c.ty)
        && !fits(*i, bits)
    {
        return bad(format!(
            "the file `{}` holds {i}, out of the range of the column `{}`",
            file.path, c.name
        ));
    }
    m_value(v, file_type(c.ty))
}

/// `DeltaLake.Table(directory, options)`: the rows of the last version of the Delta table whose
/// folder `directory` lists as a tree, as `Folder.Contents` does.
fn delta_table(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let root = force_value(interp, arg(a, 0).clone())?;
    match arg(a, 1) {
        Value::Null => {}
        Value::Record(r) => {
            if let Some(name) = r.names.first() {
                return unsupported(format!("`DeltaLake.Table` option `{name}`"));
            }
        }
        other => return conv_err(other, "Record"),
    }
    let mut tree = Tree::new(tbl(&root)?)?;
    let table = snapshot(interp, &mut tree)?;
    let caps = caps(&interp.limits);
    // one total of text for all the files
    let mut budget = Budget::new(caps.max_value_bytes, caps.max_value_total);
    let mut rows: Vec<Vec<Value>> = Vec::new();
    for file in &table.files {
        let named = |e: PqError| {
            let of = |m: String| format!("{m} (the file `{}` of the Delta table)", file.path);
            match e {
                PqError::Malformed(m) => PqError::Malformed(of(m)),
                PqError::Unsupported(m) => PqError::Unsupported(of(m)),
                PqError::Limit(m) => PqError::Limit(m),
            }
        };
        let content = tree.file(interp, &file.path)?;
        let mut reader = match Reader::open(source(&content)?, &caps) {
            Ok(r) => r,
            Err(e) => return pq_err(named(e)),
        };
        let from = sources(&table.columns, file, &reader.columns())?;
        let total = rows.len().saturating_add(reader.rows());
        interp.check_rows(total)?;
        let width = table.columns.len().max(1) as u64;
        if (total as u64).saturating_mul(width) > caps.max_cells {
            return fatal(crate::Error::LimitExceeded(format!(
                "more than {} cells",
                caps.max_cells
            )));
        }
        for (i, n) in reader.groups().to_vec().into_iter().enumerate() {
            interp.tick((n as u64).saturating_mul(width))?;
            let mut held = match reader.read_group(i, n, &mut budget) {
                Ok(columns) => columns,
                Err(e) => return pq_err(named(e)),
            };
            for row in 0..n {
                let mut out = Vec::with_capacity(table.columns.len());
                for (c, from) in table.columns.iter().zip(&from) {
                    out.push(match from {
                        From::Constant(v) => v.clone(),
                        From::Column(k) => match held.get_mut(*k).and_then(|c| c.get_mut(row)) {
                            Some(v) => cell(std::mem::replace(v, PqValue::Null), c, file)?,
                            None => return bad(format!("the file `{}` lacks a value", file.path)),
                        },
                    });
                }
                rows.push(out);
            }
        }
    }
    let columns = table
        .columns
        .iter()
        .map(|c| col(std::rc::Rc::clone(&c.name), m_type(file_type(c.ty))))
        .collect();
    make(interp, columns, rows)
}
