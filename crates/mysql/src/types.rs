//! MySQL column types → the M types the connector gives a column, and the values of a text row
//! → [`RemoteValue`]s.
//!
//! A column is known by its column definition (MySQL Source Code Documentation,
//! `enum_field_types` and the *Column Definition Flags*): the type code, the `UNSIGNED` and
//! `BINARY` flags, the collation id (63 is binary: bytes, not text) and the length (the display
//! width of `TINYINT(1)`, the bits of `BIT(n)`). Text rows carry every value as its text form
//! (MySQL Reference Manual, *Data Types*: `YYYY-MM-DD`, `YYYY-MM-DD hh:mm:ss[.fraction]`,
//! `[-]hhh:mm:ss[.fraction]`, decimals as digits), except `BIT`, sent as its bytes, big-endian.

use bicraft_data::connect::{RemoteColumn, RemoteType, RemoteValue, ValueWriter};

use crate::proto::Column;

/// `enum_field_types`.
pub mod field {
    pub const DECIMAL: u8 = 0;
    pub const TINY: u8 = 1;
    pub const SHORT: u8 = 2;
    pub const LONG: u8 = 3;
    pub const FLOAT: u8 = 4;
    pub const DOUBLE: u8 = 5;
    pub const NULL: u8 = 6;
    pub const TIMESTAMP: u8 = 7;
    pub const LONGLONG: u8 = 8;
    pub const INT24: u8 = 9;
    pub const DATE: u8 = 10;
    pub const TIME: u8 = 11;
    pub const DATETIME: u8 = 12;
    pub const YEAR: u8 = 13;
    pub const NEWDATE: u8 = 14;
    pub const VARCHAR: u8 = 15;
    pub const BIT: u8 = 16;
    pub const TIMESTAMP2: u8 = 17;
    pub const DATETIME2: u8 = 18;
    pub const TIME2: u8 = 19;
    pub const VECTOR: u8 = 242;
    pub const JSON: u8 = 245;
    pub const NEWDECIMAL: u8 = 246;
    pub const ENUM: u8 = 247;
    pub const SET: u8 = 248;
    pub const TINY_BLOB: u8 = 249;
    pub const MEDIUM_BLOB: u8 = 250;
    pub const LONG_BLOB: u8 = 251;
    pub const BLOB: u8 = 252;
    pub const VAR_STRING: u8 = 253;
    pub const STRING: u8 = 254;
    pub const GEOMETRY: u8 = 255;
}

/// Column definition flags.
pub mod flag {
    pub const UNSIGNED: u16 = 32;
    pub const BINARY: u16 = 128;
    pub const ENUM: u16 = 256;
    pub const SET: u16 = 2048;
}

/// The collation id of binary strings.
pub const BINARY_CHARSET: u16 = 63;

/// How values are read, from the options of `MySQL.Database`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadOptions {
    /// `TreatTinyAsBoolean` (default true): `TINYINT(1)` is `logical`.
    pub tiny_as_logical: bool,
}

impl Default for ReadOptions {
    fn default() -> Self {
        Self {
            tiny_as_logical: true,
        }
    }
}

/// What a column holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `TINYINT(1)` read as `logical` (any value but 0 is true).
    TinyLogical,
    /// `BIT(1)`.
    Bit1,
    /// `BIT(n)`, n from 2 to 63: a whole number.
    BitInt,
    /// `BIT(64)`: a decimal (it may exceed `Int64`).
    BitWide,
    Int(RemoteType),
    /// `BIGINT UNSIGNED`: a decimal (it may exceed `Int64`).
    BigUnsigned,
    Single,
    Double,
    Decimal,
    Date,
    DateTime,
    Time,
    Text,
    Binary,
    Null,
}

fn is_binary(c: &Column) -> bool {
    c.charset == BINARY_CHARSET && c.flags & (flag::ENUM | flag::SET) == 0
}

/// What the column `c` holds.
pub fn kind(c: &Column, o: ReadOptions) -> Kind {
    use field::*;
    let unsigned = c.flags & flag::UNSIGNED != 0;
    match c.ty {
        TINY if o.tiny_as_logical && c.length == 1 => Kind::TinyLogical,
        TINY if unsigned => Kind::Int(RemoteType::Int16),
        TINY => Kind::Int(RemoteType::Int8),
        SHORT if unsigned => Kind::Int(RemoteType::Int32),
        SHORT | YEAR => Kind::Int(RemoteType::Int16),
        INT24 => Kind::Int(RemoteType::Int32),
        LONG if unsigned => Kind::Int(RemoteType::Int64),
        LONG => Kind::Int(RemoteType::Int32),
        LONGLONG if unsigned => Kind::BigUnsigned,
        LONGLONG => Kind::Int(RemoteType::Int64),
        FLOAT => Kind::Single,
        DOUBLE => Kind::Double,
        DECIMAL | NEWDECIMAL => Kind::Decimal,
        DATE | NEWDATE => Kind::Date,
        DATETIME | DATETIME2 | TIMESTAMP | TIMESTAMP2 => Kind::DateTime,
        TIME | TIME2 => Kind::Time,
        BIT if c.length <= 1 => Kind::Bit1,
        BIT if c.length < 64 => Kind::BitInt,
        BIT => Kind::BitWide,
        NULL => Kind::Null,
        GEOMETRY | VECTOR => Kind::Binary,
        JSON | ENUM | SET => Kind::Text,
        VARCHAR | VAR_STRING | STRING | TINY_BLOB | MEDIUM_BLOB | LONG_BLOB | BLOB if is_binary(c) => {
            Kind::Binary
        }
        _ => Kind::Text,
    }
}

/// The M type of a column, whether MySQL compares its values as M does (folded filters, sorts
/// and groups) and whether it is text compared up to trailing spaces. Text is never comparable:
/// MySQL's usual collations ignore case and accents, and its `_bin` collations trailing spaces.
pub fn remote(k: Kind) -> (RemoteType, bool, bool) {
    match k {
        Kind::TinyLogical | Kind::Bit1 => (RemoteType::Logical, false, false),
        Kind::BitInt => (RemoteType::Int64, false, false),
        Kind::BitWide => (RemoteType::Decimal, false, false),
        Kind::Int(t) => (t, true, false),
        Kind::BigUnsigned | Kind::Decimal => (RemoteType::Decimal, true, false),
        // single precision: equality with a double literal is not M's
        Kind::Single => (RemoteType::Single, false, false),
        Kind::Double => (RemoteType::Double, true, false),
        Kind::Date => (RemoteType::Date, true, false),
        Kind::DateTime => (RemoteType::DateTime, false, false),
        Kind::Time => (RemoteType::Time, false, false),
        Kind::Text => (RemoteType::Text, false, false),
        Kind::Binary => (RemoteType::Binary, false, false),
        Kind::Null => (RemoteType::Any, false, false),
    }
}

/// The column of a column definition.
pub fn column(c: &Column, o: ReadOptions) -> RemoteColumn {
    let (ty, comparable, padded_text) = remote(kind(c, o));
    RemoteColumn {
        name: c.name.clone(),
        ty,
        comparable,
        padded_text,
    }
}

fn short(b: &[u8]) -> String {
    String::from_utf8_lossy(b).chars().take(40).collect()
}

fn num<T: std::str::FromStr>(t: &str) -> Option<T> {
    t.parse::<T>().ok()
}

fn digits(t: &str) -> bool {
    !t.is_empty() && t.bytes().all(|c| c.is_ascii_digit())
}

/// `YYYY-MM-DD`; `Ok(None)` for a zero date (a zero month or day).
fn parse_date(t: &str) -> Option<Option<RemoteValue>> {
    let mut it = t.splitn(3, '-');
    let (y, m, d) = (it.next()?, it.next()?, it.next()?);
    if !(digits(y) && digits(m) && digits(d)) {
        return None;
    }
    let (y, m, d): (i32, u8, u8) = (num(y)?, num(m)?, num(d)?);
    if m == 0 || d == 0 {
        return Some(None);
    }
    if m > 12 || d > 31 || y > 9999 {
        return None;
    }
    Some(Some(RemoteValue::Date {
        year: y,
        month: m,
        day: d,
    }))
}

/// `[-]h…h:mm:ss[.ffffff]` → (negative, milliseconds), the hours unbounded (MySQL's `TIME`
/// spans ±838 hours).
fn parse_duration(t: &str) -> Option<(bool, u64)> {
    let (neg, t) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t),
    };
    let mut it = t.splitn(3, ':');
    let (h, m, s) = (it.next()?, it.next()?, it.next()?);
    let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
    if !(digits(h) && digits(m) && digits(whole)) || !frac.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let (h, m, sec): (u64, u64, u64) = (num(h)?, num(m)?, num(whole)?);
    if m > 59 || sec > 59 || h > 1_000_000 {
        return None;
    }
    let ms: u64 = format!("{frac:0<3}").get(..3).and_then(num)?;
    Some((neg, h * 3_600_000 + m * 60_000 + sec * 1000 + ms))
}

fn parse_time(t: &str) -> Result<RemoteValue, String> {
    match parse_duration(t) {
        Some((false, ms)) if ms < 86_400_000 => Ok(RemoteValue::Time {
            millis: u32::try_from(ms).map_err(|_| "a time out of range".to_string())?,
        }),
        Some(_) => Err(format!(
            "the TIME value `{}` is not a time of day (00:00:00 to 23:59:59); CAST it in the query",
            short(t.as_bytes())
        )),
        None => Err(format!("unexpected TIME value `{}`", short(t.as_bytes()))),
    }
}

fn parse_datetime(t: &str) -> Option<RemoteValue> {
    let (date, time) = t.split_once([' ', 'T']).unwrap_or((t, "00:00:00"));
    let date = parse_date(date)?;
    let (neg, millis) = parse_duration(time)?;
    if neg || millis >= 86_400_000 {
        return None;
    }
    let Some(RemoteValue::Date { year, month, day }) = date else {
        // a zero date
        return Some(RemoteValue::Null);
    };
    Some(RemoteValue::DateTime {
        year,
        month,
        day,
        millis: u32::try_from(millis).ok()?,
    })
}

fn decimal(t: &str) -> bool {
    let body = t.strip_prefix('-').unwrap_or(t);
    let (int, frac) = body.split_once('.').unwrap_or((body, "0"));
    digits(int) && digits(frac)
}

/// The value `bytes` of a column of kind `k` in a text row.
pub fn decode(k: Kind, bytes: &[u8]) -> Result<RemoteValue, String> {
    let mut out: Option<RemoteValue> = None;
    decode_into(k, bytes, &mut out)?;
    out.ok_or_else(|| "a value was not decoded".to_string())
}

/// [`decode`] written to `out`: a text or a decimal as borrowed text, without a
/// [`RemoteValue`].
pub fn decode_into(k: Kind, bytes: &[u8], out: &mut dyn ValueWriter) -> Result<(), String> {
    if matches!(k, Kind::Binary) {
        out.value(RemoteValue::Binary(bytes.to_vec()));
        return Ok(());
    }
    if matches!(k, Kind::Bit1 | Kind::BitInt | Kind::BitWide) {
        if bytes.len() > 8 {
            return Err(format!("a BIT value of {} bytes", bytes.len()));
        }
        let v = bytes.iter().fold(0u64, |acc, x| (acc << 8) | u64::from(*x));
        out.value(match k {
            Kind::Bit1 => RemoteValue::Logical(v != 0),
            Kind::BitInt => {
                RemoteValue::Int(i64::try_from(v).map_err(|_| "a BIT value out of range".to_string())?)
            }
            _ => RemoteValue::Decimal(v.to_string()),
        });
        return Ok(());
    }
    let t = std::str::from_utf8(bytes).map_err(|_| "a text value is not UTF-8".to_string())?;
    let bad = || format!("unexpected value `{}`", short(bytes));
    let v = match k {
        Kind::TinyLogical => RemoteValue::Logical(num::<i64>(t).ok_or_else(bad)? != 0),
        Kind::Int(_) => RemoteValue::Int(num(t).ok_or_else(bad)?),
        Kind::BigUnsigned => {
            num::<u64>(t).ok_or_else(bad)?;
            out.decimal(t);
            return Ok(());
        }
        Kind::Decimal => {
            if !decimal(t) {
                return Err(bad());
            }
            out.decimal(t);
            return Ok(());
        }
        Kind::Single | Kind::Double => {
            let v: f64 = num(t).ok_or_else(bad)?;
            if !v.is_finite() {
                return Err(bad());
            }
            RemoteValue::Double(v)
        }
        Kind::Date => parse_date(t).ok_or_else(bad)?.unwrap_or(RemoteValue::Null),
        Kind::DateTime => parse_datetime(t).ok_or_else(bad)?,
        Kind::Time => parse_time(t)?,
        _ => {
            out.text(t);
            return Ok(());
        }
    };
    out.value(v);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn col(ty: u8, flags: u16, charset: u16, length: u32) -> Column {
        Column {
            name: "c".into(),
            charset,
            length,
            ty,
            flags,
            decimals: 0,
        }
    }

    #[test]
    fn kinds_follow_flags_and_lengths() {
        let o = ReadOptions::default();
        let k = |ty, flags, charset, length| kind(&col(ty, flags, charset, length), o);
        assert_eq!(k(field::TINY, 0, 63, 1), Kind::TinyLogical);
        assert_eq!(
            kind(
                &col(field::TINY, 0, 63, 1),
                ReadOptions {
                    tiny_as_logical: false
                }
            ),
            Kind::Int(RemoteType::Int8)
        );
        assert_eq!(
            k(field::TINY, flag::UNSIGNED, 63, 3),
            Kind::Int(RemoteType::Int16)
        );
        assert_eq!(
            k(field::LONG, flag::UNSIGNED, 63, 10),
            Kind::Int(RemoteType::Int64)
        );
        assert_eq!(k(field::LONGLONG, flag::UNSIGNED, 63, 20), Kind::BigUnsigned);
        assert_eq!(k(field::BIT, flag::UNSIGNED, 63, 1), Kind::Bit1);
        assert_eq!(k(field::BIT, flag::UNSIGNED, 63, 12), Kind::BitInt);
        assert_eq!(k(field::BIT, flag::UNSIGNED, 63, 64), Kind::BitWide);
        assert_eq!(k(field::VAR_STRING, 0, 45, 40), Kind::Text);
        assert_eq!(k(field::VAR_STRING, flag::BINARY, 63, 16), Kind::Binary);
        assert_eq!(k(field::BLOB, 0, 45, 65535), Kind::Text);
        assert_eq!(k(field::BLOB, flag::BINARY, 63, 65535), Kind::Binary);
        assert_eq!(k(field::STRING, flag::ENUM, 63, 4), Kind::Text);
        assert_eq!(k(field::JSON, flag::BINARY, 63, 0), Kind::Text);
        assert_eq!(remote(Kind::Text), (RemoteType::Text, false, false));
        assert_eq!(
            remote(Kind::Int(RemoteType::Int32)),
            (RemoteType::Int32, true, false)
        );
    }

    #[test]
    fn values_decode() {
        let d = |k, s: &str| decode(k, s.as_bytes());
        assert_eq!(d(Kind::TinyLogical, "2").unwrap(), RemoteValue::Logical(true));
        assert_eq!(
            d(Kind::Int(RemoteType::Int64), "-9").unwrap(),
            RemoteValue::Int(-9)
        );
        assert_eq!(
            d(Kind::BigUnsigned, "18446744073709551615").unwrap(),
            RemoteValue::Decimal("18446744073709551615".into())
        );
        assert!(d(Kind::BigUnsigned, "-1").is_err());
        assert_eq!(
            d(Kind::Decimal, "-0.0012").unwrap(),
            RemoteValue::Decimal("-0.0012".into())
        );
        assert!(
            d(Kind::Decimal, "1e5").is_err()
                && d(Kind::Decimal, "").is_err()
                && d(Kind::Decimal, "1.").is_err()
        );
        assert_eq!(d(Kind::Double, "1e300").unwrap(), RemoteValue::Double(1e300));
        assert!(d(Kind::Double, "inf").is_err());
        assert_eq!(
            d(Kind::Date, "2026-12-02").unwrap(),
            RemoteValue::Date {
                year: 2026,
                month: 12,
                day: 2
            }
        );
        assert_eq!(d(Kind::Date, "0000-00-00").unwrap(), RemoteValue::Null);
        assert!(d(Kind::Date, "2026-13-01").is_err() && d(Kind::Date, "2026-1x-01").is_err());
        assert_eq!(
            d(Kind::DateTime, "2026-12-02 13:45:30.123456").unwrap(),
            RemoteValue::DateTime {
                year: 2026,
                month: 12,
                day: 2,
                millis: 49_530_123
            }
        );
        assert_eq!(
            d(Kind::DateTime, "0000-00-00 00:00:00").unwrap(),
            RemoteValue::Null
        );
        assert!(d(Kind::DateTime, "2026-12-02 25:00:00").is_err());
        assert_eq!(
            d(Kind::Time, "10:20:30.5").unwrap(),
            RemoteValue::Time { millis: 37_230_500 }
        );
        assert!(d(Kind::Time, "-01:00:00").is_err() && d(Kind::Time, "838:59:59").is_err());
        assert_eq!(decode(Kind::Bit1, &[1]).unwrap(), RemoteValue::Logical(true));
        assert_eq!(decode(Kind::BitInt, &[1, 2]).unwrap(), RemoteValue::Int(258));
        assert_eq!(
            decode(Kind::BitWide, &[0xFF; 8]).unwrap(),
            RemoteValue::Decimal(u64::MAX.to_string())
        );
        assert!(decode(Kind::BitInt, &[0x80, 0, 0, 0, 0, 0, 0, 0]).is_err());
        assert!(decode(Kind::BitWide, &[0; 9]).is_err());
        assert_eq!(
            decode(Kind::Binary, &[0, 0xFF]).unwrap(),
            RemoteValue::Binary(vec![0, 0xFF])
        );
        assert!(decode(Kind::Text, &[0xFF]).is_err());
        assert_eq!(
            d(Kind::Text, "{\"a\": 1}").unwrap(),
            RemoteValue::Text("{\"a\": 1}".into())
        );
    }
}
