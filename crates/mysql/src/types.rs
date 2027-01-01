//! MySQL column types → the M types the connector gives a column, and the values of a text row
//! → [`RemoteValue`]s.
//!
//! A text column's collation comes from `information_schema.COLUMNS` ([`collated`]): a result's
//! column descriptions give the collation the values were sent in, not the column's.
//!
//! A column is known by its column definition (MySQL Source Code Documentation,
//! `enum_field_types` and the *Column Definition Flags*): the type code, the `UNSIGNED` and
//! `BINARY` flags, the collation id (63 is binary: bytes, not text) and the length (the display
//! width of `TINYINT(1)`, the bits of `BIT(n)`). Text rows carry every value as its text form
//! (MySQL Reference Manual, *Data Types*: `YYYY-MM-DD`, `YYYY-MM-DD hh:mm:ss[.fraction]`,
//! `[-]hhh:mm:ss[.fraction]`, decimals as digits), except `BIT`, sent as its bytes, big-endian.
//! Binary rows (a prepared statement's) carry numbers, dates and times in fixed fields (MySQL
//! Source Code Documentation, *Binary Protocol Value*): each is written in the text form a text
//! row would carry and read by the same decoder, so both protocols give the same values.

use std::fmt::Write as _;

use bicraft_data::connect::{RemoteColumn, RemoteType, RemoteValue, ValueWriter, ticks_below};

use crate::proto::{Column, Rd};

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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
        binary_collation: None,
    }
}

/// The [`RemoteColumn::binary_collation`] of a text column in another character set than
/// utf8mb4: not a collation of its own, but the column converted to utf8mb4 and compared under
/// `utf8mb4_bin` (`CONVERT(c USING utf8mb4) COLLATE utf8mb4_bin`, the dialect's `collate`).
pub const CONVERTED_BIN: &str = "utf8mb4_bin (converted)";

/// The text column `c` as MySQL compares it under its character set `charset` and collation
/// `collation` (from `information_schema.COLUMNS`). In utf8mb4, the character set every value
/// BIcraft sends and receives is in: `utf8mb4_0900_bin` (MariaDB's `utf8mb4_nopad_bin`), `NO
/// PAD`, compares the bytes, so exactly; `utf8mb4_bin`, `PAD SPACE`, the bytes up to trailing
/// spaces ([`RemoteColumn::padded_text`]); any other utf8mb4 collation, whose comparison may
/// ignore case, accents or trailing spaces, exactly up to trailing spaces under an explicit
/// `COLLATE utf8mb4_bin` ([`RemoteColumn::binary_collation`]) (MySQL Reference Manual, *The
/// binary Collation Compared to _bin Collations*, *Trailing Space Handling in Comparisons*,
/// *Collation Coercibility in Expressions*). In another character set (latin1, utf8mb3, …),
/// whatever its collation, a comparison with a utf8mb4 literal would follow the column's
/// collation, the literal converted to the column's character set (a character it lacks
/// becoming `?`): such a column is compared converted to utf8mb4, the text the connection
/// receives, under `utf8mb4_bin` ([`CONVERTED_BIN`]), exactly up to trailing spaces too (MySQL
/// Reference Manual, *CONVERT*). The binary character set (bytes) leaves the column as it is.
pub fn collated(c: &mut RemoteColumn, charset: &str, collation: &str) {
    if c.ty != RemoteType::Text || charset.eq_ignore_ascii_case("binary") {
        return;
    }
    if !charset.eq_ignore_ascii_case("utf8mb4") {
        c.binary_collation = Some(CONVERTED_BIN);
        return;
    }
    let collation = collation.to_ascii_lowercase();
    match collation.as_str() {
        "utf8mb4_0900_bin" | "utf8mb4_nopad_bin" => c.comparable = true,
        "utf8mb4_bin" => c.padded_text = true,
        _ => c.binary_collation = Some("utf8mb4_bin"),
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
        }
        .finer(ticks_below(t))),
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
    let whole = RemoteValue::DateTime {
        year,
        month,
        day,
        millis: u32::try_from(millis).ok()?,
    };
    Some(whole.finer(ticks_below(time)))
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

/// A binary value's text form, on the stack: the longest (a `TIME` of 2^32 days, a double in
/// exponent form) fits in 64 bytes.
struct Text {
    b: [u8; 64],
    n: usize,
}

impl std::fmt::Write for Text {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let end = self
            .n
            .checked_add(s.len())
            .filter(|e| *e <= self.b.len())
            .ok_or(std::fmt::Error)?;
        self.b
            .get_mut(self.n..end)
            .ok_or(std::fmt::Error)?
            .copy_from_slice(s.as_bytes());
        self.n = end;
        Ok(())
    }
}

impl Text {
    fn bytes(&self) -> &[u8] {
        self.b.get(..self.n).unwrap_or_default()
    }
}

/// A little-endian integer of 1, 2, 4 or 8 bytes, signed unless `unsigned`.
fn int_le(b: &[u8], unsigned: bool) -> Result<i128, String> {
    if !matches!(b.len(), 1 | 2 | 4 | 8) {
        return Err(format!("an integer of {} bytes", b.len()));
    }
    let negative = !unsigned && b.last().is_some_and(|x| x & 0x80 != 0);
    let mut a = [if negative { 0xFF } else { 0 }; 8];
    a.get_mut(..b.len())
        .ok_or_else(|| "an integer out of range".to_string())?
        .copy_from_slice(b);
    Ok(if unsigned {
        i128::from(u64::from_le_bytes(a))
    } else {
        i128::from(i64::from_le_bytes(a))
    })
}

/// A binary `DATE`, `DATETIME` or `TIMESTAMP` (its fields after the length byte: none for a zero
/// value, the date, then the time, then microseconds) as `YYYY-MM-DD[ hh:mm:ss[.ffffff]]`.
fn date_text(b: &[u8], t: &mut Text) -> Result<(), String> {
    let mut r = Rd(b);
    let cut = |_| "a date cut short".to_string();
    if !matches!(b.len(), 0 | 4 | 7 | 11) {
        return Err(format!("a date of {} bytes", b.len()));
    }
    if b.is_empty() {
        return write!(t, "0000-00-00").map_err(|_| "a date too long".to_string());
    }
    let (y, m, d) = (r.u16().map_err(cut)?, r.u8().map_err(cut)?, r.u8().map_err(cut)?);
    write!(t, "{y:04}-{m:02}-{d:02}").map_err(|_| "a date too long".to_string())?;
    if !r.is_empty() {
        let (h, mi, s) = (r.u8().map_err(cut)?, r.u8().map_err(cut)?, r.u8().map_err(cut)?);
        write!(t, " {h:02}:{mi:02}:{s:02}").map_err(|_| "a date too long".to_string())?;
    }
    if !r.is_empty() {
        write!(t, ".{}", micros(&mut r)?).map_err(|_| "a date too long".to_string())?;
    }
    Ok(())
}

/// The microseconds of a binary date or time, as 6 digits.
fn micros(r: &mut Rd<'_>) -> Result<String, String> {
    let us = r.u32().map_err(|_| "a time cut short".to_string())?;
    if us > 999_999 {
        return Err(format!("{us} microseconds"));
    }
    Ok(format!("{us:06}"))
}

/// A binary `TIME` (none for zero, or the sign, days, hours, minutes, seconds, then
/// microseconds) as `[-]h…h:mm:ss[.ffffff]`, the days counted in the hours.
fn time_text(b: &[u8], t: &mut Text) -> Result<(), String> {
    let mut r = Rd(b);
    let cut = |_| "a time cut short".to_string();
    if !matches!(b.len(), 0 | 8 | 12) {
        return Err(format!("a time of {} bytes", b.len()));
    }
    if b.is_empty() {
        return write!(t, "00:00:00").map_err(|_| "a time too long".to_string());
    }
    let sign = match r.u8().map_err(cut)? {
        0 => "",
        1 => "-",
        n => return Err(format!("a time with the sign byte {n}")),
    };
    let days = u64::from(r.u32().map_err(cut)?);
    let (h, m, s) = (r.u8().map_err(cut)?, r.u8().map_err(cut)?, r.u8().map_err(cut)?);
    // at most 2^32 days of 24 hours: no overflow
    let hours = days.saturating_mul(24).saturating_add(u64::from(h));
    write!(t, "{sign}{hours:02}:{m:02}:{s:02}").map_err(|_| "a time too long".to_string())?;
    if !r.is_empty() {
        write!(t, ".{}", micros(&mut r)?).map_err(|_| "a time too long".to_string())?;
    }
    Ok(())
}

/// The value `bytes` of column `c` (of kind `k`) in a binary row, as [`parse_binary_row`] gives
/// it.
///
/// [`parse_binary_row`]: crate::proto::parse_binary_row
pub fn decode_binary(k: Kind, c: &Column, bytes: &[u8]) -> Result<RemoteValue, String> {
    let mut out: Option<RemoteValue> = None;
    decode_binary_into(k, c, bytes, &mut out)?;
    out.ok_or_else(|| "a value was not decoded".to_string())
}

/// [`decode_binary`] written to `out`: a number, a date or a time written in its text-row form
/// and read by [`decode_into`]; a string's content read by it as it is.
pub fn decode_binary_into(
    k: Kind,
    c: &Column,
    bytes: &[u8],
    out: &mut dyn ValueWriter,
) -> Result<(), String> {
    use field::*;
    let mut t = Text { b: [0; 64], n: 0 };
    let long = |_| "a number too long".to_string();
    match c.ty {
        TINY | SHORT | YEAR | LONG | INT24 | LONGLONG => {
            let n = int_le(bytes, c.flags & flag::UNSIGNED != 0)?;
            write!(t, "{n}").map_err(long)?;
        }
        FLOAT => {
            let a: [u8; 4] = bytes
                .try_into()
                .map_err(|_| format!("a FLOAT of {} bytes", bytes.len()))?;
            // its shortest form, as a text row writes it, then read as a double
            write!(t, "{:e}", f32::from_le_bytes(a)).map_err(long)?;
        }
        DOUBLE => {
            let a: [u8; 8] = bytes
                .try_into()
                .map_err(|_| format!("a DOUBLE of {} bytes", bytes.len()))?;
            write!(t, "{:e}", f64::from_le_bytes(a)).map_err(long)?;
        }
        DATE | NEWDATE | DATETIME | DATETIME2 | TIMESTAMP | TIMESTAMP2 => date_text(bytes, &mut t)?,
        TIME | TIME2 => time_text(bytes, &mut t)?,
        _ => return decode_into(k, bytes, out),
    }
    decode_into(k, t.bytes(), out)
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

    /// Each binary value decodes to the value of its text form in a text row.
    #[test]
    fn binary_values_decode_as_their_text() {
        let o = ReadOptions::default();
        let same = |c: Column, bin: &[u8], text: &str| {
            let k = kind(&c, o);
            let want = decode(k, text.as_bytes());
            assert_eq!(decode_binary(k, &c, bin), want, "{} {text}", c.ty);
            want.unwrap()
        };
        same(col(field::TINY, 0, 63, 1), &[0xFF], "-1");
        same(col(field::TINY, 0, 63, 4), &[0xFE], "-2");
        same(col(field::TINY, flag::UNSIGNED, 63, 3), &[0xFE], "254");
        same(col(field::SHORT, 0, 63, 6), &[0x00, 0x80], "-32768");
        same(col(field::YEAR, flag::UNSIGNED, 63, 4), &[0xEA, 0x07], "2026");
        same(col(field::INT24, 0, 63, 9), &[0xFF, 0xFF, 0xFF, 0xFF], "-1");
        same(col(field::LONG, flag::UNSIGNED, 63, 10), &[0xFF; 4], "4294967295");
        same(
            col(field::LONGLONG, 0, 63, 20),
            &i64::MIN.to_le_bytes(),
            &i64::MIN.to_string(),
        );
        same(
            col(field::LONGLONG, flag::UNSIGNED, 63, 20),
            &[0xFF; 8],
            "18446744073709551615",
        );
        same(col(field::FLOAT, 0, 63, 12), &0.1f32.to_le_bytes(), "0.1");
        same(
            col(field::DOUBLE, 0, 63, 22),
            &(-1e300f64).to_le_bytes(),
            "-1e300",
        );
        same(col(field::NEWDECIMAL, 0, 63, 10), b"-12.50", "-12.50");
        same(col(field::DATE, 0, 63, 10), &[0xEA, 0x07, 12, 2], "2026-12-02");
        same(col(field::DATE, 0, 63, 10), &[], "0000-00-00");
        same(
            col(field::DATETIME, 0, 63, 26),
            &[0xEA, 0x07, 12, 2, 13, 45, 30, 0x90, 0xD0, 0x03, 0],
            "2026-12-02 13:45:30.250000",
        );
        same(
            col(field::TIMESTAMP, 0, 63, 19),
            &[0xEA, 0x07, 12, 2, 13, 45, 30],
            "2026-12-02 13:45:30",
        );
        same(
            col(field::DATETIME, 0, 63, 19),
            &[0xEA, 0x07, 12, 2],
            "2026-12-02",
        );
        same(col(field::DATETIME, 0, 63, 19), &[], "0000-00-00 00:00:00");
        same(
            col(field::TIME, 0, 63, 10),
            &[0, 0, 0, 0, 0, 10, 20, 30],
            "10:20:30",
        );
        same(
            col(field::TIME, 0, 63, 10),
            &[0, 0, 0, 0, 0, 10, 20, 30, 0x20, 0xA1, 0x07, 0],
            "10:20:30.5",
        );
        same(col(field::TIME, 0, 63, 10), &[], "00:00:00");
        // past a day, or negative: refused as in a text row
        assert!(
            decode_binary(
                Kind::Time,
                &col(field::TIME, 0, 63, 10),
                &[0, 1, 0, 0, 0, 0, 0, 0]
            )
            .is_err()
        );
        assert!(
            decode_binary(
                Kind::Time,
                &col(field::TIME, 0, 63, 10),
                &[1, 0, 0, 0, 0, 1, 0, 0]
            )
            .is_err()
        );
        same(col(field::BIT, flag::UNSIGNED, 63, 12), &[1, 2], "\u{1}\u{2}");
        same(col(field::VAR_STRING, 0, 45, 40), "héllo".as_bytes(), "héllo");
        same(col(field::BLOB, flag::BINARY, 63, 255), &[0, 0x7F], "\0\u{7F}");
    }

    #[test]
    fn hostile_binary_values_are_errors() {
        let bad = |ty: u8, b: &[u8]| {
            let c = col(ty, 0, 63, 11);
            decode_binary(kind(&c, ReadOptions::default()), &c, b)
        };
        for (ty, b) in [
            (field::LONG, &[1, 2, 3][..]),
            (field::LONGLONG, &[1; 9][..]),
            (field::FLOAT, &[0; 8][..]),
            (field::DOUBLE, &[0; 4][..]),
            (field::DOUBLE, &f64::NAN.to_le_bytes()[..]),
            (field::DOUBLE, &f64::INFINITY.to_le_bytes()[..]),
            (field::DATE, &[0xEA, 0x07, 13, 1][..]),
            (field::DATE, &[0xEA, 0x07, 12][..]),
            (field::DATETIME, &[0xEA, 0x07, 12, 2, 24, 0, 0][..]),
            (
                field::DATETIME,
                &[0xEA, 0x07, 12, 2, 1, 2, 3, 0x40, 0x42, 0x0F, 0][..],
            ),
            (field::DATETIME, &[0xEA, 0x07, 12, 2, 1][..]),
            (field::TIME, &[2, 0, 0, 0, 0, 1, 0, 0][..]),
            (field::TIME, &[0, 0, 0, 0, 0, 1, 60, 0][..]),
            (field::TIME, &[0xFF; 13][..]),
            (field::TIME, &[0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF][..]),
        ] {
            assert!(bad(ty, b).is_err(), "{ty} {b:?}");
        }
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
            .finer(4560)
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

    /// The collations `information_schema.COLUMNS` gives a utf8mb4 text column: `NO PAD`
    /// binary ones compare exactly, `PAD SPACE` binary ones up to trailing spaces, others under
    /// an explicit `utf8mb4_bin`; other character sets converted to utf8mb4 under it, whatever
    /// their collation; the binary character set and other types stay as they are.
    #[test]
    fn utf8mb4_collations_say_how_text_compares() {
        let text = || RemoteColumn {
            name: "r".into(),
            ty: RemoteType::Text,
            comparable: false,
            padded_text: false,
            binary_collation: None,
        };
        let of = |charset: &str, collation: &str| {
            let mut c = text();
            collated(&mut c, charset, collation);
            (c.comparable, c.padded_text, c.binary_collation)
        };
        assert_eq!(of("utf8mb4", "utf8mb4_0900_bin"), (true, false, None));
        assert_eq!(of("UTF8MB4", "utf8mb4_nopad_bin"), (true, false, None));
        assert_eq!(of("utf8mb4", "utf8mb4_bin"), (false, true, None));
        for ci in ["utf8mb4_0900_ai_ci", "utf8mb4_general_ci", "utf8mb4_0900_as_cs"] {
            assert_eq!(of("utf8mb4", ci), (false, false, Some("utf8mb4_bin")), "{ci}");
        }
        for other in [
            ("utf8mb3", "utf8mb3_bin"),
            ("latin1", "latin1_bin"),
            ("LATIN1", "latin1_swedish_ci"),
        ] {
            assert_eq!(
                of(other.0, other.1),
                (false, false, Some(CONVERTED_BIN)),
                "{other:?}"
            );
        }
        assert_eq!(of("binary", "binary"), (false, false, None));
        let mut number = RemoteColumn {
            ty: RemoteType::Int64,
            ..text()
        };
        collated(&mut number, "utf8mb4", "utf8mb4_general_ci");
        assert_eq!(number.binary_collation, None);
    }
}
