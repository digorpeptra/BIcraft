//! SAP HANA's type codes, result-set metadata and the encoding of each value in a result set
//! (SAP HANA SQL Command Network Protocol Reference, "Type Codes", "Result Set Metadata", "Data
//! Types"), mapped to M types. Large objects and spatial values are refused with the column's
//! name. See docs/formats/hana.md, *Types*.
//!
//! Role: parse value type

use bicraft_data::connect::{RemoteColumn, RemoteType, RemoteValue};
use bicraft_locale::calendar;

use crate::cesu;
use crate::proto::Rd;

/// Type codes.
pub mod code {
    pub const TINYINT: u8 = 1;
    pub const SMALLINT: u8 = 2;
    pub const INT: u8 = 3;
    pub const BIGINT: u8 = 4;
    pub const DECIMAL: u8 = 5;
    pub const REAL: u8 = 6;
    pub const DOUBLE: u8 = 7;
    pub const CHAR: u8 = 8;
    pub const VARCHAR: u8 = 9;
    pub const NCHAR: u8 = 10;
    pub const NVARCHAR: u8 = 11;
    pub const BINARY: u8 = 12;
    pub const VARBINARY: u8 = 13;
    pub const DATE: u8 = 14;
    pub const TIME: u8 = 15;
    pub const TIMESTAMP: u8 = 16;
    pub const CLOB: u8 = 25;
    pub const NCLOB: u8 = 26;
    pub const BLOB: u8 = 27;
    pub const BOOLEAN: u8 = 28;
    pub const STRING: u8 = 29;
    pub const NSTRING: u8 = 30;
    pub const BLOCATOR: u8 = 31;
    pub const NLOCATOR: u8 = 32;
    pub const BSTRING: u8 = 33;
    pub const SMALLDECIMAL: u8 = 47;
    pub const TEXT: u8 = 51;
    pub const SHORTTEXT: u8 = 52;
    pub const BINTEXT: u8 = 53;
    pub const ALPHANUM: u8 = 55;
    pub const LONGDATE: u8 = 61;
    pub const SECONDDATE: u8 = 62;
    pub const DAYDATE: u8 = 63;
    pub const SECONDTIME: u8 = 64;
    pub const ST_GEOMETRY: u8 = 74;
    pub const ST_POINT: u8 = 75;
}

/// The null values of the date and time types counted from 0001-01-01.
pub const LONGDATE_NULL: i64 = 3_155_380_704_000_000_001;
pub const SECONDDATE_NULL: i64 = 315_538_070_401;
pub const DAYDATE_NULL: i32 = 3_652_062;
pub const SECONDTIME_NULL: i32 = 86_402;

/// A column of a result set's metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Meta {
    /// The display name (the alias), else the column name.
    pub name: String,
    pub code: u8,
    pub nullable: bool,
    /// The scale of a decimal.
    pub fraction: i16,
    pub length: i16,
}

/// The `count` column descriptors of a `RESULTSETMETADATA` part and the name area after them.
pub fn metadata(b: &[u8], count: i32) -> Result<Vec<Meta>, String> {
    let n = usize::try_from(count).map_err(|_| "a negative column count")?;
    let descriptors = n.checked_mul(24).ok_or("too many columns")?;
    let names = b
        .get(descriptors..)
        .ok_or("column descriptors past the end of their part")?;
    let name_at = |offset: u32| -> Result<Option<String>, String> {
        if offset == u32::MAX {
            return Ok(None);
        }
        let mut r = Rd::new(names);
        r.skip(usize::try_from(offset).map_err(|_| "a name offset too large")?)?;
        let len = usize::from(r.u8()?);
        cesu::decode(r.bytes(len)?).map(Some)
    };
    let mut r = Rd::new(b);
    let mut out = Vec::with_capacity(n.min(4096));
    for i in 0..n {
        let options = r.u8()?;
        let code = r.u8()?;
        let fraction = r.i16()?;
        let length = r.i16()?;
        let _ = r.i16()?;
        let _table = r.u32()?;
        let _schema = r.u32()?;
        let column = r.u32()?;
        let display = r.u32()?;
        let name = match name_at(display)? {
            Some(n) => n,
            None => name_at(column)?.unwrap_or_else(|| format!("Column{}", i + 1)),
        };
        out.push(Meta {
            name,
            code,
            nullable: options & 0x02 != 0,
            fraction,
            length,
        });
    }
    Ok(out)
}

/// Why BIcraft does not read a column of `code`, or `None` when it does.
pub fn refused(code: u8) -> Option<String> {
    use code::*;
    let what = match code {
        TINYINT | SMALLINT | INT | BIGINT | DECIMAL | SMALLDECIMAL | REAL | DOUBLE | CHAR | VARCHAR
        | NCHAR | NVARCHAR | STRING | NSTRING | SHORTTEXT | ALPHANUM | BINARY | VARBINARY | BSTRING
        | DATE | TIME | TIMESTAMP | LONGDATE | SECONDDATE | DAYDATE | SECONDTIME | BOOLEAN => return None,
        CLOB => "a large object (CLOB)".to_string(),
        NCLOB => "a large object (NCLOB)".to_string(),
        BLOB => "a large object (BLOB)".to_string(),
        TEXT => "a large object (TEXT)".to_string(),
        BINTEXT => "a large object (BINTEXT)".to_string(),
        BLOCATOR | NLOCATOR => "a large object locator".to_string(),
        ST_GEOMETRY => "a spatial value (ST_GEOMETRY)".to_string(),
        ST_POINT => "a spatial value (ST_POINT)".to_string(),
        c => format!("of type code {c}"),
    };
    Some(what)
}

/// The M type of a column and whether HANA compares its values as M does (folded filters, sorts
/// and groups). A column BIcraft does not read ([`refused`]) is `any`, but for the large objects
/// of bytes and the spatial values, `binary`.
pub fn remote(code: u8) -> (RemoteType, bool) {
    use code::*;
    match code {
        TINYINT | SMALLINT => (RemoteType::Int16, true),
        INT => (RemoteType::Int32, true),
        BIGINT => (RemoteType::Int64, true),
        DECIMAL | SMALLDECIMAL => (RemoteType::Decimal, true),
        REAL => (RemoteType::Single, false),
        DOUBLE => (RemoteType::Double, true),
        CHAR | VARCHAR | NCHAR | NVARCHAR | STRING | NSTRING | SHORTTEXT | ALPHANUM => {
            (RemoteType::Text, false)
        }
        BINARY | VARBINARY | BSTRING | BLOB | ST_GEOMETRY | ST_POINT => (RemoteType::Binary, false),
        DATE | DAYDATE => (RemoteType::Date, true),
        TIME | SECONDTIME => (RemoteType::Time, false),
        TIMESTAMP | LONGDATE | SECONDDATE => (RemoteType::DateTime, false),
        BOOLEAN => (RemoteType::Logical, true),
        _ => (RemoteType::Any, false),
    }
}

/// The column of a descriptor.
pub fn column(m: &Meta) -> RemoteColumn {
    let (ty, comparable) = remote(m.code);
    RemoteColumn {
        name: m.name.clone(),
        ty,
        comparable,
        padded_text: false,
        binary_collation: None,
    }
}

/// The days since 0001-01-01 of the Unix epoch.
fn epoch_days() -> i64 {
    -calendar::days_from_civil(1, 1, 1)
}

/// A date `days` after 0001-01-01.
fn date_after(days: i64) -> RemoteValue {
    let (y, m, d) = calendar::civil_from_days(days - epoch_days());
    RemoteValue::Date {
        year: i32::try_from(y).unwrap_or(1),
        month: u8::try_from(m).unwrap_or(1),
        day: u8::try_from(d).unwrap_or(1),
    }
}

/// A date and time `millis` milliseconds after 0001-01-01 00:00.
fn datetime_after(millis: i64) -> RemoteValue {
    let days = millis.div_euclid(86_400_000);
    let ms = millis.rem_euclid(86_400_000);
    match date_after(days) {
        RemoteValue::Date { year, month, day } => RemoteValue::DateTime {
            year,
            month,
            day,
            millis: u32::try_from(ms).unwrap_or(0),
        },
        v => v,
    }
}

/// Days since 0001-01-01 of a civil date (`None` for a day that does not exist).
pub fn days_of(year: i64, month: i64, day: i64) -> Option<i64> {
    if !(1..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || day < 1
        || day > calendar::days_in_month(year, month)
    {
        return None;
    }
    Some(calendar::days_from_civil(year, month, day) + epoch_days())
}

fn civil_date(year: i64, month: i64, day: i64) -> Result<RemoteValue, String> {
    days_of(year, month, day)
        .map(date_after)
        .ok_or_else(|| format!("a date {year:04}-{month:02}-{day:02} that does not exist"))
}

/// A length indicator (0–245; 246 int2; 247 int4; 255 null), the bytes after it.
fn var<'a>(r: &mut Rd<'a>, max: usize) -> Result<Option<&'a [u8]>, String> {
    let len = match r.u8()? {
        n @ 0..=245 => usize::from(n),
        246 => usize::try_from(r.i16()?).map_err(|_| "a negative length")?,
        247 => usize::try_from(r.i32()?).map_err(|_| "a negative length")?,
        255 => return Ok(None),
        n => return Err(format!("a length indicator {n}")),
    };
    if len > max {
        return Err(format!("a value longer than {max} bytes"));
    }
    r.bytes(len).map(Some)
}

/// The largest decimal128 exponent field (6111 + 6176); a larger field is the other form of
/// the encoding, which HANA does not write except as its null.
const DECIMAL_MAX_BIASED: u128 = 12_287;
/// Exponents written out in plain digits; beyond them a decimal is written `digitsE±n`, so a
/// 16-byte value never becomes thousands of zeros.
const DECIMAL_PLAIN: i64 = 64;

/// The exact decimal text of an IEEE 754 decimal128 in binary integer form, `None` for HANA's
/// null.
pub fn decimal(b: &[u8; 16]) -> Result<Option<String>, String> {
    if b[15] & 0x70 == 0x70 {
        return Ok(None);
    }
    let v = u128::from_le_bytes(*b);
    let negative = v >> 127 != 0;
    let biased = (v >> 113) & 0x3FFF;
    if biased > DECIMAL_MAX_BIASED {
        return Err("a decimal outside decimal128's exponent range".into());
    }
    let exponent = i64::try_from(biased).unwrap_or(0) - 6176;
    let coefficient = v & ((1u128 << 113) - 1);
    if coefficient >= 10u128.pow(34) {
        return Err("a decimal whose coefficient has more than 34 digits".into());
    }
    let digits = coefficient.to_string();
    let mut text = String::with_capacity(digits.len() + 8);
    if negative && coefficient != 0 {
        text.push('-');
    }
    if !(-DECIMAL_PLAIN..=DECIMAL_PLAIN).contains(&exponent) {
        text.push_str(&digits);
        text.push_str(&format!("E{exponent}"));
    } else if exponent >= 0 {
        text.push_str(&digits);
        for _ in 0..exponent {
            text.push('0');
        }
    } else {
        let scale = usize::try_from(-exponent).unwrap_or(0);
        if digits.len() > scale {
            let (int, frac) = digits.split_at(digits.len() - scale);
            text.push_str(int);
            text.push('.');
            text.push_str(frac);
        } else {
            text.push_str("0.");
            for _ in digits.len()..scale {
                text.push('0');
            }
            text.push_str(&digits);
        }
    }
    Ok(Some(text))
}

/// One value of type `code`.
pub fn value(r: &mut Rd<'_>, code: u8, max: usize) -> Result<RemoteValue, String> {
    use code::*;
    let int = |r: &mut Rd<'_>, read: fn(&mut Rd<'_>) -> Result<i64, String>| -> Result<RemoteValue, String> {
        if r.u8()? == 0 {
            return Ok(RemoteValue::Null);
        }
        read(r).map(RemoteValue::Int)
    };
    Ok(match code {
        TINYINT => int(r, |r| r.u8().map(i64::from))?,
        SMALLINT => int(r, |r| r.i16().map(i64::from))?,
        INT => int(r, |r| r.i32().map(i64::from))?,
        BIGINT => int(r, |r| r.i64())?,
        DECIMAL | SMALLDECIMAL => match decimal(&r.array()?)? {
            Some(t) => RemoteValue::Decimal(t),
            None => RemoteValue::Null,
        },
        REAL => {
            let b: [u8; 4] = r.array()?;
            if b == [0xFF; 4] {
                RemoteValue::Null
            } else {
                RemoteValue::Double(f64::from(f32::from_le_bytes(b)))
            }
        }
        DOUBLE => {
            let b: [u8; 8] = r.array()?;
            if b == [0xFF; 8] {
                RemoteValue::Null
            } else {
                RemoteValue::Double(f64::from_le_bytes(b))
            }
        }
        CHAR | VARCHAR | NCHAR | NVARCHAR | STRING | NSTRING | SHORTTEXT | ALPHANUM => match var(r, max)? {
            Some(b) => RemoteValue::Text(cesu::decode(b)?),
            None => RemoteValue::Null,
        },
        BINARY | VARBINARY | BSTRING => match var(r, max)? {
            Some(b) => RemoteValue::Binary(b.to_vec()),
            None => RemoteValue::Null,
        },
        DATE => date(r)?,
        TIME => match time(r)? {
            Some(ms) => RemoteValue::Time { millis: ms },
            None => RemoteValue::Null,
        },
        TIMESTAMP => {
            let d = date(r)?;
            let t = time(r)?.unwrap_or(0);
            match d {
                RemoteValue::Date { year, month, day } => RemoteValue::DateTime {
                    year,
                    month,
                    day,
                    millis: t,
                },
                _ => RemoteValue::Null,
            }
        }
        LONGDATE => match r.i64()? {
            LONGDATE_NULL => RemoteValue::Null,
            n if (1..LONGDATE_NULL).contains(&n) => {
                datetime_after((n - 1) / 10_000).finer(u16::try_from((n - 1) % 10_000).unwrap_or(0))
            }
            n => return Err(format!("a LONGDATE {n} out of range")),
        },
        SECONDDATE => match r.i64()? {
            SECONDDATE_NULL => RemoteValue::Null,
            n if (1..SECONDDATE_NULL).contains(&n) => datetime_after((n - 1) * 1000),
            n => return Err(format!("a SECONDDATE {n} out of range")),
        },
        DAYDATE => match r.i32()? {
            DAYDATE_NULL => RemoteValue::Null,
            n if (1..DAYDATE_NULL).contains(&n) => date_after(i64::from(n) - 1),
            n => return Err(format!("a DAYDATE {n} out of range")),
        },
        SECONDTIME => match r.i32()? {
            SECONDTIME_NULL => RemoteValue::Null,
            n if (1..=86_400).contains(&n) => RemoteValue::Time {
                millis: u32::try_from(n - 1).unwrap_or(0) * 1000,
            },
            n => return Err(format!("a SECONDTIME {n} out of range")),
        },
        BOOLEAN => match r.u8()? {
            0 => RemoteValue::Logical(false),
            1 => RemoteValue::Null,
            2 => RemoteValue::Logical(true),
            b => return Err(format!("a BOOLEAN byte {b}")),
        },
        c => return Err(format!("a value of type code {c}, which BIcraft does not read")),
    })
}

/// A `DATE`: the year with its not-null bit, the month from 0, the day.
fn date(r: &mut Rd<'_>) -> Result<RemoteValue, String> {
    let year = r.u16()?;
    let month = r.u8()?;
    let day = r.u8()?;
    if year & 0x8000 == 0 {
        return Ok(RemoteValue::Null);
    }
    civil_date(i64::from(year & 0x3FFF), i64::from(month) + 1, i64::from(day))
}

/// A `TIME` in milliseconds: the hour with its not-null bit, the minute, the milliseconds.
fn time(r: &mut Rd<'_>) -> Result<Option<u32>, String> {
    let hour = r.u8()?;
    let minute = r.u8()?;
    let ms = r.u16()?;
    if hour & 0x80 == 0 {
        return Ok(None);
    }
    let hour = u32::from(hour & 0x7F);
    if hour > 23 || minute > 59 || ms > 59_999 {
        return Err(format!("a time {hour}:{minute}:{ms} out of range"));
    }
    Ok(Some(
        hour * 3_600_000 + u32::from(minute) * 60_000 + u32::from(ms),
    ))
}

/// One row of `columns`.
pub fn row(r: &mut Rd<'_>, columns: &[Meta], max_value: usize) -> Result<Vec<RemoteValue>, String> {
    columns
        .iter()
        .map(|c| value(r, c.code, max_value).map_err(|e| format!("column `{}`: {e}", c.name)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dec(coefficient: u128, exponent: i64, negative: bool) -> [u8; 16] {
        let e = u128::try_from(exponent + 6176).unwrap();
        (coefficient | (e << 113) | (u128::from(negative) << 127)).to_le_bytes()
    }

    #[test]
    fn decimals_are_read_exactly() {
        assert_eq!(decimal(&dec(1250, -2, false)).unwrap().unwrap(), "12.50");
        assert_eq!(decimal(&dec(325, -2, true)).unwrap().unwrap(), "-3.25");
        assert_eq!(decimal(&dec(5, -3, false)).unwrap().unwrap(), "0.005");
        assert_eq!(decimal(&dec(7, 2, false)).unwrap().unwrap(), "700");
        assert_eq!(decimal(&dec(0, 0, true)).unwrap().unwrap(), "0");
        let mut null = [0u8; 16];
        null[15] = 0x70;
        assert_eq!(decimal(&null).unwrap(), None);
        assert!(decimal(&dec(10u128.pow(34), 0, false)).is_err());
        // exponents far from zero stay short text that still reads as a number
        let big = decimal(&dec(7, 6111, false)).unwrap().unwrap();
        assert!(big.len() < 16 && big.parse::<f64>().is_ok(), "{big}");
        let small = decimal(&dec(125, -6176, true)).unwrap().unwrap();
        assert!(
            small.len() < 16 && small.starts_with('-') && small.parse::<f64>().is_ok(),
            "{small}"
        );
        // the other form of the encoding (exponent field past decimal128's range) is refused
        assert!(decimal(&dec(1, 12_288 - 6176, false)).is_err());
    }

    #[test]
    fn dates_count_from_year_one() {
        assert_eq!(
            date_after(0),
            RemoteValue::Date {
                year: 1,
                month: 1,
                day: 1
            }
        );
        let d = days_of(2026, 12, 13).unwrap();
        assert_eq!(
            date_after(d),
            RemoteValue::Date {
                year: 2026,
                month: 12,
                day: 13
            }
        );
        assert!(days_of(9999, 12, 31).is_some_and(|d| d + 1 < i64::from(DAYDATE_NULL)));
        assert_eq!(days_of(10_000, 1, 1), None);
        assert_eq!(days_of(2026, 2, 29), None);
        assert!(refused(code::NCLOB).is_some_and(|w| w.contains("NCLOB")));
        assert!(refused(code::NVARCHAR).is_none());
    }
}
