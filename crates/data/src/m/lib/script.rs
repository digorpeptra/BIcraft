//! `Python.Execute(script, arguments)` and `R.Execute(script, arguments)`: a script run by the
//! user's own interpreter through the script connector the caller registered
//! ([`crate::connect::Connector::run_script`]; `docs/formats/scripts.md`).
//!
//! Role: convert table
//!
//! Each field of the arguments record must be a table: it reaches the script as a data frame of
//! that name (`dataset` in the step the Power Query editor writes). The result is a navigation
//! table with a row per data frame the script leaves: `Name` (text) and `Value` (the table),
//! looked up as `Source{[Name = "dataset"]}[Value]`. Columns travel with their type: whole numbers,
//! other numbers, text, logicals, dates, date-times, date-times with an offset and times; an
//! untyped column takes the kind its values share.

use super::table::{col, make};
use super::{conv_err, tbl};
use crate::connect::{Connector, RemoteColumn, RemoteRows, RemoteType, RemoteValue, ScriptRun};
use crate::m::eval::{Interp, TICKS_PER_DAY, TICKS_PER_MS, arity_text};
use crate::m::remote::{column_of, flow, force_value, m_value};
use crate::m::value::{Facet, Kind, MType, Res, Value, expr_err};

/// Runs `name(args)` with `connector`, which runs scripts.
pub(crate) fn execute(
    interp: &mut Interp,
    connector: &dyn Connector,
    name: &str,
    args: &[Value],
) -> Res<Value> {
    if args.is_empty() || args.len() > 2 {
        return expr_err(format!(
            "{} arguments were passed to {name}, which expects {}.",
            args.len(),
            arity_text(1, 2)
        ));
    }
    let script = match args.first().cloned().unwrap_or(Value::Null).check()? {
        Value::Text(t) => t,
        other => return conv_err(&other, "Text"),
    };
    let mut inputs = Vec::new();
    match args.get(1).cloned().unwrap_or(Value::Null).check()? {
        Value::Null => {}
        Value::Record(r) => {
            for (field, v) in r.names.iter().zip(&r.values) {
                let v = force_value(interp, v.clone().check()?)?;
                if !matches!(v, Value::Table(_)) {
                    return expr_err(format!(
                        "{name} passes only tables to the script: the argument `{field}` is a {}.",
                        v.type_name()
                    ));
                }
                let t = tbl(&v)?;
                inputs.push((field.to_string(), rows_of(interp, name, field, t)?));
            }
        }
        other => return conv_err(&other, "Record"),
    }
    let run = ScriptRun {
        max_rows: interp.limits.max_rows,
        max_bytes: interp.limits.max_bytes,
        timeout: interp.time_left(),
    };
    let frames = connector.run_script(name, &script, &inputs, &run).map_err(flow)?;
    let mut rows = Vec::with_capacity(frames.len());
    for (frame, data) in frames {
        let table = table_of(interp, connector.name(), data)?;
        rows.push(vec![Value::text(frame.as_str()), table]);
    }
    make(
        interp,
        vec![
            col("Name", MType::prim(Kind::Text)),
            col("Value", MType::prim(Kind::Table)),
        ],
        rows,
    )
}

/// The type a column reaches the script with, from its M type, else from its values.
fn column_type(t: &MType, values: impl Iterator<Item = Kind>) -> Option<RemoteType> {
    Some(match t.kind {
        Kind::Number => match t.facet {
            Facet::Int64 | Facet::Int32 | Facet::Int16 | Facet::Int8 | Facet::Byte => RemoteType::Int64,
            _ => RemoteType::Double,
        },
        Kind::Text => RemoteType::Text,
        Kind::Logical => RemoteType::Logical,
        Kind::Date => RemoteType::Date,
        Kind::DateTime => RemoteType::DateTime,
        Kind::DateTimeZone => RemoteType::DateTimeZone,
        Kind::Time => RemoteType::Time,
        Kind::Any | Kind::AnyNonNull | Kind::Null => {
            let mut shared = None;
            for k in values.filter(|k| *k != Kind::Null) {
                match shared {
                    None => shared = Some(k),
                    Some(s) if s == k => {}
                    Some(_) => return None,
                }
            }
            let any = MType::prim(shared.unwrap_or(Kind::Text));
            return column_type(&any, std::iter::empty());
        }
        _ => return None,
    })
}

/// A table argument as the rows the connector writes for the script.
fn rows_of(interp: &mut Interp, name: &str, field: &str, t: &crate::m::value::Table) -> Res<RemoteRows> {
    interp.tick((t.rows.len() as u64).saturating_mul(t.columns.len().max(1) as u64))?;
    let mut columns = Vec::with_capacity(t.columns.len());
    for (i, c) in t.columns.iter().enumerate() {
        let kinds = t.rows.iter().map(|r| r.get(i).map_or(Kind::Null, Value::kind));
        let Some(mut ty) = column_type(&c.ty, kinds) else {
            return expr_err(format!(
                "{name}: the column `{}` of `{field}` is neither a number, text, logical, date nor \
                 time column (or mixes kinds); give it one of those types before the script.",
                c.name
            ));
        };
        // a whole-number column holding fractions or huge numbers travels as numbers
        if ty == RemoteType::Int64
            && t.rows.iter().any(|r| match r.get(i) {
                Some(Value::Number(n)) => whole(n.f()).is_none(),
                _ => false,
            })
        {
            ty = RemoteType::Double;
        }
        columns.push(RemoteColumn {
            name: c.name.to_string(),
            ty,
            comparable: true,
            padded_text: false,
            binary_collation: None,
        });
    }
    let mut rows = Vec::with_capacity(t.rows.len());
    for r in &t.rows {
        let mut row = Vec::with_capacity(columns.len());
        for (i, c) in columns.iter().enumerate() {
            let v = r.get(i).cloned().unwrap_or(Value::Null).check()?;
            let Some(x) = remote_value(c.ty, &v) else {
                return expr_err(format!(
                    "{name}: the column `{}` of `{field}` holds a {} value, which does not fit its \
                     type.",
                    c.name,
                    v.type_name()
                ));
            };
            row.push(x);
        }
        rows.push(row);
    }
    Ok(RemoteRows { columns, rows })
}

/// A whole number that fits 64 bits.
fn whole(x: f64) -> Option<i64> {
    // 2^63 is exact as a double; every double below it in magnitude converts exactly
    const LIMIT: f64 = 9_223_372_036_854_775_808.0;
    (x.fract() == 0.0 && x.abs() < LIMIT).then_some(x as i64)
}

/// The date of a day number (days since 1899-12-30).
fn ymd(days: i64) -> Option<(i32, u8, u8)> {
    let (y, m, d) = crate::value::civil_from_days(days.checked_add(crate::value::OLE_EPOCH)?);
    Some((
        i32::try_from(y).ok()?,
        u8::try_from(m).ok()?,
        u8::try_from(d).ok()?,
    ))
}

/// The ticks of `ticks` below its millisecond.
fn below_a_millisecond(ticks: i64) -> u16 {
    u16::try_from(ticks.rem_euclid(TICKS_PER_MS)).unwrap_or(0)
}

/// `v` as a value of a column of type `ty`; `None`: it does not fit.
fn remote_value(ty: RemoteType, v: &Value) -> Option<RemoteValue> {
    Some(match (ty, v) {
        (_, Value::Null) => RemoteValue::Null,
        (RemoteType::Int64, Value::Number(n)) => RemoteValue::Int(whole(n.f())?),
        (RemoteType::Double, Value::Number(n)) => RemoteValue::Double(n.f()),
        (RemoteType::Text, Value::Text(t)) => RemoteValue::Text(t.to_string()),
        (RemoteType::Logical, Value::Logical(b)) => RemoteValue::Logical(*b),
        (RemoteType::Date, Value::Date(d)) => {
            let (year, month, day) = ymd(*d)?;
            RemoteValue::Date { year, month, day }
        }
        (RemoteType::DateTime, Value::DateTime(t)) => {
            let (year, month, day) = ymd(t.div_euclid(TICKS_PER_DAY))?;
            let millis = u32::try_from(t.rem_euclid(TICKS_PER_DAY) / TICKS_PER_MS).ok()?;
            let whole = RemoteValue::DateTime {
                year,
                month,
                day,
                millis,
            };
            whole.finer(below_a_millisecond(*t))
        }
        (RemoteType::DateTimeZone, Value::DateTimeZone(t, offset)) => {
            let (year, month, day) = ymd(t.div_euclid(TICKS_PER_DAY))?;
            let whole = RemoteValue::DateTimeZone {
                year,
                month,
                day,
                millis: u32::try_from(t.rem_euclid(TICKS_PER_DAY) / TICKS_PER_MS).ok()?,
                offset_minutes: i16::try_from(*offset).ok()?,
            };
            whole.finer(below_a_millisecond(*t))
        }
        (RemoteType::Time, Value::Time(t)) => {
            let whole = RemoteValue::Time {
                millis: u32::try_from(t / TICKS_PER_MS).ok()?,
            };
            whole.finer(below_a_millisecond(*t))
        }
        _ => return None,
    })
}

/// A data frame the script left, as an M table.
fn table_of(interp: &mut Interp, connector: &'static str, data: RemoteRows) -> Res<Value> {
    interp.check_rows(data.rows.len())?;
    interp.tick((data.rows.len() as u64).saturating_mul(data.columns.len().max(1) as u64))?;
    let columns = data.columns.iter().map(column_of).collect();
    let mut rows = Vec::with_capacity(data.rows.len());
    for r in data.rows {
        let mut row = Vec::with_capacity(r.len());
        for v in r {
            row.push(Value::store(m_value(interp, connector, v))?);
        }
        rows.push(row);
    }
    make(interp, columns, rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_numbers_fit_64_bits() {
        assert_eq!(whole(3.0), Some(3));
        assert_eq!(whole(-2.0), Some(-2));
        assert_eq!(whole(2.5), None);
        assert_eq!(whole(9.3e18), None);
        assert_eq!(whole(f64::NAN), None);
    }

    #[test]
    fn untyped_columns_take_their_values_kind() {
        let any = MType::any();
        let t = column_type(&any, [Kind::Null, Kind::Number, Kind::Number].into_iter());
        assert_eq!(t, Some(RemoteType::Double));
        let t = column_type(&any, [Kind::Text, Kind::Number].into_iter());
        assert_eq!(t, None);
        let t = column_type(&any, [Kind::Null].into_iter());
        assert_eq!(t, Some(RemoteType::Text));
    }
}
