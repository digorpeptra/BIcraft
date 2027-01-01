//! Athena's type names → the M types the connector gives a column, and the text values of
//! `GetQueryResults` (`Datum.VarCharValue`) → [`RemoteValue`]s.
//!
//! Athena names a type two ways (AWS, *Data types in Amazon Athena*): the Hive names of table
//! metadata (`string`, `int`, `float`, `binary`, `array<…>`, `struct<…>`) and the Trino names of
//! query results (`varchar`, `integer`, `real`, `varbinary`, `array(…)`, `row(…)`). Both map the
//! same way: `varchar`, `string` text, `char(n)` text compared padded (so not as M does),
//! `boolean` logical, `tinyint`, `smallint`, `int`/`integer`, `bigint` whole numbers of their
//! width, `double` double, `float`/`real` single, `decimal(p, s)` an exact decimal, `date` a
//! date, `timestamp` a date-time; `unknown` (a `NULL` column) no type. Any other type (`time`,
//! `timestamp with time zone`, intervals, `varbinary`, `array`, `map`, `row`/`struct`, `json`,
//! `uuid`, `ipaddress`, the sketch types) is refused by name when a query returns it
//! ([`refused`]): AWS does not document how GetQueryResults writes those values.
//!
//! Values come as text; a missing `VarCharValue` is a null. The shapes read (`2026-01-05`,
//! `2026-01-05 10:20:30.123`, `true`, `-12.30`, `1.5E10`, `NaN`, `Infinity`) are BIcraft's reading
//! of Athena's answers, checked against BIcraft's fake endpoint only.
//!
//! Role: parse value type

use bicraft_data::connect::{RemoteColumn, RemoteType, RemoteValue, ticks_below};

/// The base of a type name: lower case, the name before `(`, `<` or a space.
fn base(type_name: &str) -> String {
    let t = type_name.trim().to_ascii_lowercase();
    if t.starts_with("timestamp") && t.ends_with("with time zone") {
        return "timestamp with time zone".into();
    }
    t.split(['(', '<', ' ']).next().unwrap_or_default().to_string()
}

/// The M type of a column of Athena type `type_name`, whether SQL compares its values as M does;
/// `None` for a type BIcraft does not read.
fn mapped(type_name: &str) -> Option<(RemoteType, bool)> {
    Some(match base(type_name).as_str() {
        "varchar" | "string" => (RemoteType::Text, true),
        // padded with spaces to its length and compared so
        "char" => (RemoteType::Text, false),
        "boolean" => (RemoteType::Logical, true),
        "tinyint" => (RemoteType::Int8, true),
        "smallint" => (RemoteType::Int16, true),
        "int" | "integer" => (RemoteType::Int32, true),
        "bigint" => (RemoteType::Int64, true),
        "decimal" => (RemoteType::Decimal, true),
        "double" => (RemoteType::Double, true),
        // SQL compares a real with a constant in single precision; M in double
        "float" | "real" => (RemoteType::Single, false),
        "date" => (RemoteType::Date, true),
        // a date constant is compared at midnight by SQL; M compares a date-time with a date not
        // at all
        "timestamp" => (RemoteType::DateTime, false),
        "unknown" => (RemoteType::Any, false),
        _ => return None,
    })
}

/// The column `name` of Athena type `type_name`. A type BIcraft does not read is `any` here,
/// `binary` for a binary one (the table still lists it, and a query that leaves it out runs); a query returning it fails
/// ([`refused`]).
pub fn column(name: &str, type_name: &str) -> RemoteColumn {
    let unread = match base(type_name).as_str() {
        "varbinary" | "binary" => RemoteType::Binary,
        _ => RemoteType::Any,
    };
    let (ty, comparable) = mapped(type_name).unwrap_or((unread, false));
    RemoteColumn {
        name: name.to_string(),
        ty,
        comparable,
        padded_text: false,
        binary_collation: None,
    }
}

/// Why a query's column `name` of type `type_name` is not read, if it is not.
pub fn refused(name: &str, type_name: &str) -> Option<String> {
    mapped(type_name).is_none().then(|| {
        format!(
            "Amazon Athena: the column `{}` is of type {}, which BIcraft does not read (it reads varchar, char, \
             boolean, the integer types, double, real, decimal, date and timestamp); remove the column or cast \
             it in a view",
            name.chars().take(128).collect::<String>(),
            type_name.chars().take(128).collect::<String>()
        )
    })
}

/// A cell's text (`None`: null) as a value of type `ty`.
pub fn value(cell: Option<&str>, ty: RemoteType) -> Result<RemoteValue, String> {
    let Some(t) = cell else {
        return Ok(RemoteValue::Null);
    };
    let bad = || format!("unexpected {ty:?} value `{}`", bicraft_data::remote_sql::short(t));
    Ok(match ty {
        RemoteType::Logical => match t {
            "true" => RemoteValue::Logical(true),
            "false" => RemoteValue::Logical(false),
            _ => return Err(bad()),
        },
        RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32 | RemoteType::Int64 => {
            RemoteValue::Int(t.parse::<i64>().map_err(|_| bad())?)
        }
        RemoteType::Single | RemoteType::Double => RemoteValue::Double(float(t).ok_or_else(bad)?),
        RemoteType::Decimal => {
            let digits = t.strip_prefix('-').unwrap_or(t);
            let ok = !digits.is_empty()
                && digits.len() <= 80
                && digits.bytes().filter(|b| *b == b'.').count() <= 1
                && digits.bytes().all(|b| b.is_ascii_digit() || b == b'.')
                && digits.bytes().any(|b| b.is_ascii_digit());
            if !ok {
                return Err(bad());
            }
            RemoteValue::Decimal(t.to_string())
        }
        RemoteType::Date => {
            let (year, month, day) = date(t).ok_or_else(bad)?;
            RemoteValue::Date { year, month, day }
        }
        RemoteType::DateTime => {
            let (d, clock) = t.split_once(' ').ok_or_else(bad)?;
            let (year, month, day) = date(d).ok_or_else(bad)?;
            RemoteValue::DateTime {
                year,
                month,
                day,
                millis: time(clock).ok_or_else(bad)?,
            }
            .finer(ticks_below(clock))
        }
        _ => RemoteValue::Text(t.to_string()),
    })
}

/// A float as text: a decimal or scientific number, `NaN`, `Infinity` or `-Infinity`.
fn float(t: &str) -> Option<f64> {
    match t {
        "NaN" => Some(f64::NAN),
        "Infinity" => Some(f64::INFINITY),
        "-Infinity" => Some(f64::NEG_INFINITY),
        s if s.len() <= 64 && s.bytes().all(|b| b.is_ascii_digit() || b"+-.eE".contains(&b)) => {
            s.parse::<f64>().ok().filter(|x| x.is_finite())
        }
        _ => None,
    }
}

fn num<T: std::str::FromStr>(s: &str, len: usize) -> Option<T> {
    if s.len() != len || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// `YYYY-MM-DD` (years 0000–9999).
fn date(s: &str) -> Option<(i32, u8, u8)> {
    let mut it = s.split('-');
    let y: i32 = num(it.next()?, 4)?;
    let m: u8 = num(it.next()?, 2)?;
    let d: u8 = num(it.next()?, 2)?;
    if it.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some((y, m, d))
}

/// `hh:mm:ss[.f…]` (up to 12 fractional digits) as milliseconds since midnight (fractions past
/// milliseconds truncated).
fn time(s: &str) -> Option<u32> {
    let (clock, frac) = match s.split_once('.') {
        Some((c, f)) if !f.is_empty() && f.len() <= 12 && f.bytes().all(|b| b.is_ascii_digit()) => (c, f),
        Some(_) => return None,
        None => (s, ""),
    };
    let mut it = clock.split(':');
    let h: u32 = num(it.next()?, 2)?;
    let m: u32 = num(it.next()?, 2)?;
    let sec: u32 = num(it.next()?, 2)?;
    if it.next().is_some() || h > 23 || m > 59 || sec > 59 {
        return None;
    }
    let ms: u32 = format!("{frac:0<3}").get(..3)?.parse().ok()?;
    Some(((h * 60 + m) * 60 + sec) * 1000 + ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_names_of_both_spellings() {
        let ty = |t: &str| {
            let c = column("c", t);
            (c.ty, c.comparable)
        };
        assert_eq!(ty("varchar"), (RemoteType::Text, true));
        assert_eq!(ty("string"), (RemoteType::Text, true));
        assert_eq!(ty("char(3)"), (RemoteType::Text, false));
        assert_eq!(ty("int"), (RemoteType::Int32, true));
        assert_eq!(ty("INTEGER"), (RemoteType::Int32, true));
        assert_eq!(ty("decimal(18,4)"), (RemoteType::Decimal, true));
        assert_eq!(ty("float"), (RemoteType::Single, false));
        assert_eq!(ty("timestamp(3)"), (RemoteType::DateTime, false));
        for refused_type in [
            "array<string>",
            "array(varchar)",
            "map(varchar, bigint)",
            "struct<a:int>",
            "row(a integer)",
            "timestamp(3) with time zone",
            "time",
            "varbinary",
            "binary",
            "json",
            "interval day to second",
        ] {
            // a model load leaves a binary column out by its type
            let listed = match refused_type {
                "varbinary" | "binary" => RemoteType::Binary,
                _ => RemoteType::Any,
            };
            assert_eq!(ty(refused_type).0, listed, "{refused_type}");
            assert!(refused("c", refused_type).is_some_and(|m| m.contains(refused_type)));
        }
        assert!(refused("c", "bigint").is_none());
    }

    #[test]
    fn values() {
        assert_eq!(value(None, RemoteType::Int64).unwrap(), RemoteValue::Null);
        assert_eq!(
            value(Some(""), RemoteType::Text).unwrap(),
            RemoteValue::Text(String::new())
        );
        assert_eq!(
            value(Some("2026-01-05 10:20:30.123456"), RemoteType::DateTime).unwrap(),
            RemoteValue::DateTime {
                year: 2026,
                month: 1,
                day: 5,
                millis: 37_230_123
            }
            .finer(4560)
        );
        assert_eq!(
            value(Some("1.5E10"), RemoteType::Double).unwrap(),
            RemoteValue::Double(1.5e10)
        );
        assert!(
            value(Some("NaN"), RemoteType::Double)
                .is_ok_and(|v| matches!(v, RemoteValue::Double(d) if d.is_nan()))
        );
        for (bad, t) in [
            ("1.5", RemoteType::Int64),
            ("yes", RemoteType::Logical),
            ("2026-13-01", RemoteType::Date),
            ("2026-01-01T00:00:00", RemoteType::DateTime),
            ("1.2.3", RemoteType::Decimal),
            ("inf", RemoteType::Double),
        ] {
            assert!(value(Some(bad), t).is_err(), "{bad} {t:?}");
        }
    }
}
