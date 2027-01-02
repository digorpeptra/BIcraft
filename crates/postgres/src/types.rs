//! PostgreSQL column types → the M types the connector gives a column, and the values of a
//! `DataRow` in text or binary format → [`RemoteValue`]s.
//!
//! Types are known by their object ids, fixed for the built-in types (PostgreSQL's `pg_type`
//! catalogue). The binary formats are those of the type's send/receive functions, described in
//! the PostgreSQL documentation ("Message Data Types" and each type's chapter): integers and
//! floats big-endian, `date` as days and `timestamp`/`timestamptz`/`time` as microseconds from
//! 2000-01-01 (`timestamptz` in UTC), `numeric` as base-10000 digits, `uuid` as 16 bytes, `jsonb`
//! as a version byte then its text. Text values follow `DateStyle = ISO` and `bytea_output = hex`,
//! which the connection sets at startup; a `bytea` in the escape format (a backslash doubled,
//! other bytes as themselves or `\ooo` octal) is read too.
//!
//! Vertica numbers its types apart ([`vertica`], vertica-python's `VerticaType`, Apache-2.0); a
//! Vertica row description is read as the PostgreSQL types whose text values read the same, so
//! the rest of the module serves both.

use bicraft_data::connect::{RemoteColumn, RemoteType, RemoteValue, ValueWriter, ticks_below};
use bicraft_locale::calendar::civil_from_days;

/// Object ids of the built-in types BIcraft reads.
pub mod oid {
    pub const BOOL: u32 = 16;
    pub const BYTEA: u32 = 17;
    pub const CHAR: u32 = 18;
    pub const NAME: u32 = 19;
    pub const INT8: u32 = 20;
    pub const INT2: u32 = 21;
    pub const INT4: u32 = 23;
    pub const TEXT: u32 = 25;
    pub const OID: u32 = 26;
    pub const JSON: u32 = 114;
    pub const XML: u32 = 142;
    pub const FLOAT4: u32 = 700;
    pub const FLOAT8: u32 = 701;
    pub const BPCHAR: u32 = 1042;
    pub const VARCHAR: u32 = 1043;
    pub const DATE: u32 = 1082;
    pub const TIME: u32 = 1083;
    pub const TIMESTAMP: u32 = 1114;
    pub const TIMESTAMPTZ: u32 = 1184;
    pub const INTERVAL: u32 = 1186;
    pub const NUMERIC: u32 = 1700;
    pub const UUID: u32 = 2950;
    pub const JSONB: u32 = 3802;
}

/// Vertica's type id (vertica-python, `datatypes.py`, `VerticaType`) → the PostgreSQL type whose
/// text values read the same: `INTEGER` is 64 bits, `LONG VARCHAR` a `varchar`, the binary types
/// a `bytea` (their text is the escape format). Intervals, `TIMETZ`, arrays, sets, rows and maps
/// (JSON text) are read as their text (`0`).
pub fn vertica(type_id: u32) -> u32 {
    match type_id {
        5 => oid::BOOL,
        6 => oid::INT8,
        7 => oid::FLOAT8,
        8 => oid::BPCHAR,
        9 | 115 => oid::VARCHAR,
        10 => oid::DATE,
        11 => oid::TIME,
        12 => oid::TIMESTAMP,
        13 => oid::TIMESTAMPTZ,
        16 => oid::NUMERIC,
        17 | 116 | 117 => oid::BYTEA,
        20 => oid::UUID,
        _ => 0,
    }
}

/// Unix day of 2000-01-01, PostgreSQL's epoch.
const PG_EPOCH_DAY: i64 = 10_957;
const MICROS_PER_DAY: i64 = 86_400_000_000;

/// The M type of a column of type `type_oid`, whether SQL compares its values as M does
/// (equality of text under `COLLATE "C"`, numbers, logical values, dates), and whether it is text
/// compared up to trailing spaces (`character(n)`).
pub fn remote(type_oid: u32) -> (RemoteType, bool, bool) {
    use oid::*;
    match type_oid {
        BOOL => (RemoteType::Logical, true, false),
        INT2 => (RemoteType::Int16, true, false),
        INT4 => (RemoteType::Int32, true, false),
        INT8 | OID => (RemoteType::Int64, true, false),
        // single precision: equality with a double literal is not M's
        FLOAT4 => (RemoteType::Single, false, false),
        FLOAT8 => (RemoteType::Double, true, false),
        NUMERIC => (RemoteType::Decimal, true, false),
        TEXT | VARCHAR => (RemoteType::Text, true, false),
        BPCHAR => (RemoteType::Text, false, true),
        DATE => (RemoteType::Date, true, false),
        TIME => (RemoteType::Time, false, false),
        TIMESTAMP => (RemoteType::DateTime, false, false),
        TIMESTAMPTZ => (RemoteType::DateTimeZone, false, false),
        BYTEA => (RemoteType::Binary, false, false),
        // name, "char", uuid, json, jsonb, xml, interval, arrays, enums, …: their text
        _ => (RemoteType::Text, false, false),
    }
}

/// The column of a row description.
pub fn column(name: &str, type_oid: u32) -> RemoteColumn {
    let (ty, comparable, padded_text) = remote(type_oid);
    RemoteColumn {
        name: name.to_string(),
        ty,
        comparable,
        padded_text,
        binary_collation: None,
    }
}

/// The text column `c`, whose own collation finds unlike texts equal, compared under `COLLATE "C"`
/// where it folds ([`RemoteColumn::binary_collation`]).
pub fn under_c(mut c: RemoteColumn) -> RemoteColumn {
    if c.ty == RemoteType::Text && (c.comparable || c.padded_text) {
        c.comparable = false;
        c.padded_text = false;
        c.binary_collation = Some("\"C\"");
    }
    c
}

/// Whether BIcraft asks for the values of `type_oid` in binary format (else text).
pub fn binary(type_oid: u32) -> bool {
    use oid::*;
    matches!(
        type_oid,
        BOOL | BYTEA
            | CHAR
            | NAME
            | INT8
            | INT2
            | INT4
            | TEXT
            | OID
            | JSON
            | FLOAT4
            | FLOAT8
            | BPCHAR
            | VARCHAR
            | DATE
            | TIME
            | TIMESTAMP
            | TIMESTAMPTZ
            | NUMERIC
            | UUID
            | JSONB
    )
}

/// The value `bytes` of a column of type `type_oid` in `format` (0 text, 1 binary).
pub fn decode(type_oid: u32, format: i16, bytes: &[u8]) -> Result<RemoteValue, String> {
    let mut out: Option<RemoteValue> = None;
    decode_into(type_oid, format, bytes, &mut out, &mut String::new())?;
    out.ok_or_else(|| "a value was not decoded".to_string())
}

/// [`decode`] written to `out`: a text or a decimal as borrowed text, without a
/// [`RemoteValue`] (`scratch` holds a binary `numeric`'s digits).
pub fn decode_into(
    type_oid: u32,
    format: i16,
    bytes: &[u8],
    out: &mut dyn ValueWriter,
    scratch: &mut String,
) -> Result<(), String> {
    if format == 1 {
        decode_binary(type_oid, bytes, out, scratch)
    } else if type_oid == oid::BYTEA && !bytes.starts_with(b"\\x") {
        // the escape format, whose bytes need not be UTF-8
        let v = escaped_bytes(bytes).ok_or_else(|| "a binary value in an unknown text format".to_string())?;
        out.value(RemoteValue::Binary(v));
        Ok(())
    } else {
        let text = std::str::from_utf8(bytes).map_err(|_| "a text value is not UTF-8".to_string())?;
        decode_text(type_oid, text, out)
    }
}

fn short(t: &str) -> String {
    t.chars().take(40).collect()
}

fn utf8(bytes: &[u8]) -> Result<&str, String> {
    std::str::from_utf8(bytes).map_err(|_| "a text value is not UTF-8".to_string())
}

fn fixed<const N: usize>(bytes: &[u8], what: &str) -> Result<[u8; N], String> {
    <[u8; N]>::try_from(bytes).map_err(|_| format!("a binary {what} of {} bytes", bytes.len()))
}

fn date_of_days(days_since_2000: i64) -> Result<RemoteValue, String> {
    let (y, m, d) = civil_from_days(days_since_2000.saturating_add(PG_EPOCH_DAY));
    Ok(RemoteValue::Date {
        year: i32::try_from(y).map_err(|_| "a date out of range".to_string())?,
        month: u8::try_from(m).map_err(|_| "a date out of range".to_string())?,
        day: u8::try_from(d).map_err(|_| "a date out of range".to_string())?,
    })
}

/// (date, milliseconds of the day) of microseconds since 2000-01-01.
fn split_micros(us: i64) -> Result<(RemoteValue, u32), String> {
    if us == i64::MAX || us == i64::MIN {
        return Err("an infinite timestamp cannot be read".into());
    }
    let days = us.div_euclid(MICROS_PER_DAY);
    let millis =
        u32::try_from(us.rem_euclid(MICROS_PER_DAY) / 1000).map_err(|_| "a time out of range".to_string())?;
    Ok((date_of_days(days)?, millis))
}

/// The ticks of 100 ns that `us` microseconds have below their millisecond.
pub(crate) fn below(us: i64) -> u16 {
    u16::try_from(us.rem_euclid(1000) * 10).unwrap_or(0)
}

fn date_time(us: i64) -> Result<RemoteValue, String> {
    let (date, millis) = split_micros(us)?;
    let RemoteValue::Date { year, month, day } = date else {
        return Err("a date out of range".into());
    };
    Ok(RemoteValue::DateTime {
        year,
        month,
        day,
        millis,
    }
    .finer(below(us)))
}

fn with_zone(v: RemoteValue, offset_minutes: i16) -> RemoteValue {
    match v {
        RemoteValue::DateTime {
            year,
            month,
            day,
            millis,
        } => RemoteValue::DateTimeZone {
            year,
            month,
            day,
            millis,
            offset_minutes,
        },
        RemoteValue::Ticks { date, ticks, .. } => RemoteValue::Ticks {
            date,
            ticks,
            offset_minutes: Some(offset_minutes),
        },
        other => other,
    }
}

/// The decimal text of a binary `numeric`.
pub fn numeric_text(bytes: &[u8]) -> Result<String, String> {
    let mut out = String::new();
    numeric_text_into(bytes, &mut out)?;
    Ok(out)
}

/// Four decimal digits of a digit group (0..10,000), or only its significant ones.
fn push_group(out: &mut String, g: i16, padded: bool) {
    let g = u16::try_from(g).unwrap_or(0).min(9_999);
    let digits = [g / 1000, g / 100 % 10, g / 10 % 10, g % 10];
    let skip = if padded {
        0
    } else {
        digits.iter().take(3).take_while(|d| **d == 0).count()
    };
    for d in digits.iter().skip(skip) {
        out.push(char::from(b'0' + (*d as u8)));
    }
}

/// A binary `numeric` as a whole number of units of its last decimal, and how many decimals it has; `None` for
/// one that is no plain number of at most 18 digits (its text says it, or why there is none).
fn numeric_units(bytes: &[u8]) -> Option<(i64, u32)> {
    let (head, digits) = bytes.split_first_chunk::<8>()?;
    let [n0, n1, w0, w1, s0, s1, d0, d1] = *head;
    let ndigits = usize::try_from(i16::from_be_bytes([n0, n1])).ok()?;
    let weight = i64::from(i16::from_be_bytes([w0, w1]));
    let negative = match u16::from_be_bytes([s0, s1]) {
        0x0000 => false,
        0x4000 => true,
        _ => return None,
    };
    let scale = u32::try_from(i16::from_be_bytes([d0, d1])).ok()?;
    // groups of four digits: those before the point, and those that hold the decimals
    let after = scale.div_ceil(4);
    let before = weight.saturating_add(1).max(0);
    if digits.len() != ndigits.checked_mul(2)? || before.saturating_add(i64::from(after)) > 4 {
        return None;
    }
    let mut groups = digits
        .as_chunks::<2>()
        .0
        .iter()
        .map(|g| i64::from(i16::from_be_bytes(*g)));
    let mut units = 0i64;
    // (zero groups between the point and the first digit are not sent)
    for place in (-i64::from(after)..before).rev() {
        let group = if place <= weight {
            groups.next().unwrap_or(0)
        } else {
            0
        };
        if !(0..10_000).contains(&group) {
            return None;
        }
        units = units.checked_mul(10_000)?.checked_add(group)?;
    }
    if groups.any(|g| !(0..10_000).contains(&g)) {
        return None;
    }
    let units = units / 10i64.pow(after * 4 - scale);
    Some((if negative { -units } else { units }, scale))
}

/// [`numeric_text`] written to `out` (cleared first).
pub fn numeric_text_into(bytes: &[u8], out: &mut String) -> Result<(), String> {
    out.clear();
    let at = |i: usize| -> Result<i16, String> {
        match bytes.get(i..i + 2) {
            Some([a, b]) => Ok(i16::from_be_bytes([*a, *b])),
            _ => Err("a binary numeric is cut short".into()),
        }
    };
    let ndigits =
        usize::try_from(at(0)?).map_err(|_| "a binary numeric has a negative length".to_string())?;
    let weight = i64::from(at(2)?);
    let sign = at(4)?.cast_unsigned();
    let dscale = usize::try_from(at(6)?).map_err(|_| "a binary numeric has a negative scale".to_string())?;
    match sign {
        0x0000 | 0x4000 => {}
        0xC000 => {
            out.push_str("NaN");
            return Ok(());
        }
        0xD000 => {
            out.push_str("Infinity");
            return Ok(());
        }
        0xF000 => {
            out.push_str("-Infinity");
            return Ok(());
        }
        _ => return Err(format!("a binary numeric has the sign 0x{sign:04X}")),
    }
    if bytes.len() != 8 + 2 * ndigits {
        return Err("a binary numeric's length does not match its digits".into());
    }
    for i in 0..ndigits {
        let d = at(8 + 2 * i)?;
        if !(0..10_000).contains(&d) {
            return Err(format!("a binary numeric has the digit group {d}"));
        }
    }
    let group = |i: i64| -> i16 {
        usize::try_from(i)
            .ok()
            .filter(|i| *i < ndigits)
            .and_then(|i| at(8 + 2 * i).ok())
            .unwrap_or(0)
    };
    if sign == 0x4000 {
        out.push('-');
    }
    if weight < 0 {
        out.push('0');
    } else {
        push_group(out, group(0), false);
        for i in 1..=weight {
            push_group(out, group(i), true);
        }
    }
    if dscale > 0 {
        out.push('.');
        let start = out.len();
        let mut i = weight + 1;
        while out.len() - start < dscale {
            push_group(out, group(i), true);
            i += 1;
        }
        out.truncate(start + dscale);
    }
    Ok(())
}

fn uuid_text(b: &[u8]) -> Result<String, String> {
    let b: [u8; 16] = fixed(b, "uuid")?;
    let hex = bicraft_env::encode::hex(&b);
    Ok(format!(
        "{}-{}-{}-{}-{}",
        hex.get(0..8).unwrap_or_default(),
        hex.get(8..12).unwrap_or_default(),
        hex.get(12..16).unwrap_or_default(),
        hex.get(16..20).unwrap_or_default(),
        hex.get(20..32).unwrap_or_default()
    ))
}

fn decode_binary(
    type_oid: u32,
    b: &[u8],
    out: &mut dyn ValueWriter,
    scratch: &mut String,
) -> Result<(), String> {
    use oid::*;
    let v = match type_oid {
        BOOL => RemoteValue::Logical(fixed::<1>(b, "boolean")?[0] != 0),
        INT2 => RemoteValue::Int(i64::from(i16::from_be_bytes(fixed(b, "smallint")?))),
        INT4 => RemoteValue::Int(i64::from(i32::from_be_bytes(fixed(b, "integer")?))),
        INT8 => RemoteValue::Int(i64::from_be_bytes(fixed(b, "bigint")?)),
        OID => RemoteValue::Int(i64::from(u32::from_be_bytes(fixed(b, "oid")?))),
        FLOAT4 => RemoteValue::Double(f64::from(f32::from_be_bytes(fixed(b, "real")?))),
        FLOAT8 => RemoteValue::Double(f64::from_be_bytes(fixed(b, "double precision")?)),
        NUMERIC => {
            if let Some((units, scale)) = numeric_units(b)
                && out.scaled(units, scale)
            {
                return Ok(());
            }
            numeric_text_into(b, scratch)?;
            out.decimal(scratch);
            return Ok(());
        }
        DATE => {
            let d = i32::from_be_bytes(fixed(b, "date")?);
            if d == i32::MAX || d == i32::MIN {
                return Err("an infinite date cannot be read".into());
            }
            if out.moment(i64::from(d).saturating_add(PG_EPOCH_DAY), 0) {
                return Ok(());
            }
            date_of_days(i64::from(d))?
        }
        TIME => {
            let us = i64::from_be_bytes(fixed(b, "time")?);
            if !(0..=MICROS_PER_DAY).contains(&us) {
                return Err(format!("a time of {us} microseconds"));
            }
            // 24:00:00 is a valid PostgreSQL time; M's day ends just before it
            let us = if us == MICROS_PER_DAY { us - 1000 } else { us };
            let millis = u32::try_from(us / 1000).map_err(|_| "a time out of range".to_string())?;
            RemoteValue::Time { millis }.finer(below(us))
        }
        TIMESTAMP => {
            let us = i64::from_be_bytes(fixed(b, "timestamp")?);
            let day = us.div_euclid(MICROS_PER_DAY).saturating_add(PG_EPOCH_DAY);
            // (an infinite one is a day no date has)
            if u32::try_from(us.rem_euclid(MICROS_PER_DAY) / 1000).is_ok_and(|ms| out.moment(day, ms)) {
                return Ok(());
            }
            date_time(us)?
        }
        TIMESTAMPTZ => with_zone(date_time(i64::from_be_bytes(fixed(b, "timestamptz")?))?, 0),
        UUID => {
            out.text(&uuid_text(b)?);
            return Ok(());
        }
        BYTEA => RemoteValue::Binary(b.to_vec()),
        JSONB => match b.split_first() {
            Some((1, text)) => {
                out.text(utf8(text)?);
                return Ok(());
            }
            _ => return Err("a binary jsonb value of an unknown version".into()),
        },
        // text, varchar, character, name, "char", json: the text itself
        _ => {
            out.text(utf8(b)?);
            return Ok(());
        }
    };
    out.value(v);
    Ok(())
}

fn num<T: std::str::FromStr>(t: &str) -> Option<T> {
    t.parse::<T>().ok()
}

/// `YYYY-MM-DD` (years may be longer, ` BC` after them).
fn parse_date(t: &str) -> Option<RemoteValue> {
    let (t, bc) = match t.strip_suffix(" BC") {
        Some(rest) => (rest, true),
        None => (t, false),
    };
    let mut it = t.rsplitn(3, '-');
    let d: u8 = num(it.next()?)?;
    let m: u8 = num(it.next()?)?;
    let y: i32 = num(it.next()?)?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || y < 1 {
        return None;
    }
    Some(RemoteValue::Date {
        year: if bc { 1 - y } else { y },
        month: m,
        day: d,
    })
}

/// `HH:MM:SS[.ffffff]` → milliseconds.
fn parse_time(t: &str) -> Option<u32> {
    let mut it = t.splitn(3, ':');
    let h: u32 = num(it.next()?)?;
    let m: u32 = num(it.next()?)?;
    let s = it.next()?;
    let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
    let sec: u32 = num(whole)?;
    if h > 24 || m > 59 || sec > 60 || !frac.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let ms: u32 = format!("{frac:0<3}").get(..3).and_then(num)?;
    Some((h * 3_600_000 + m * 60_000 + sec * 1000 + ms).min(86_399_999))
}

/// The digits below the millisecond of a time as [`parse_time`] reads it, which has none at the end of the day.
fn below_text(t: &str) -> u16 {
    if t.starts_with("24") { 0 } else { ticks_below(t) }
}

/// A UTC offset `+HH[:MM[:SS]]` → minutes.
fn parse_offset(t: &str) -> Option<i16> {
    let (sign, rest) = match t.split_at_checked(1)? {
        ("+", r) => (1, r),
        ("-", r) => (-1, r),
        _ => return None,
    };
    let mut it = rest.split(':');
    let h: i16 = num(it.next()?)?;
    let m: i16 = match it.next() {
        Some(m) => num(m)?,
        None => 0,
    };
    if h > 15 || m > 59 {
        return None;
    }
    Some(sign * (h * 60 + m))
}

fn parse_timestamp(t: &str, zoned: bool) -> Option<RemoteValue> {
    let (t, bc) = match t.strip_suffix(" BC") {
        Some(rest) => (rest, true),
        None => (t, false),
    };
    let (date, time) = t.split_once(' ')?;
    let (time, offset) = if zoned {
        let at = time.rfind(['+', '-'])?;
        (time.get(..at)?, parse_offset(time.get(at..)?)?)
    } else {
        (time, 0)
    };
    let date = if bc {
        format!("{date} BC")
    } else {
        date.to_string()
    };
    let RemoteValue::Date { year, month, day } = parse_date(&date)? else {
        return None;
    };
    let millis = parse_time(time)?;
    let whole = if zoned {
        RemoteValue::DateTimeZone {
            year,
            month,
            day,
            millis,
            offset_minutes: offset,
        }
    } else {
        RemoteValue::DateTime {
            year,
            month,
            day,
            millis,
        }
    };
    Some(whole.finer(below_text(time)))
}

fn hex_bytes(t: &str) -> Option<Vec<u8>> {
    bicraft_env::encode::unhex(t.strip_prefix("\\x")?)
}

/// A binary value in the escape format: `\\` is a backslash, `\ooo` the byte of three octal
/// digits, any other byte itself.
fn escaped_bytes(t: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(t.len());
    let mut rest = t;
    while let Some((&b, tail)) = rest.split_first() {
        if b != b'\\' {
            out.push(b);
            rest = tail;
            continue;
        }
        match tail {
            [b'\\', more @ ..] => {
                out.push(b'\\');
                rest = more;
            }
            [d0 @ b'0'..=b'3', d1 @ b'0'..=b'7', d2 @ b'0'..=b'7', more @ ..] => {
                out.push(((d0 - b'0') << 6) | ((d1 - b'0') << 3) | (d2 - b'0'));
                rest = more;
            }
            _ => return None,
        }
    }
    Some(out)
}

fn decode_text(type_oid: u32, t: &str, out: &mut dyn ValueWriter) -> Result<(), String> {
    use oid::*;
    let bad = || format!("unexpected value `{}` for the type {type_oid}", short(t));
    let v = match type_oid {
        BOOL => match t {
            "t" | "true" => RemoteValue::Logical(true),
            "f" | "false" => RemoteValue::Logical(false),
            _ => return Err(bad()),
        },
        INT2 | INT4 | INT8 | OID => RemoteValue::Int(num(t).ok_or_else(bad)?),
        // (the number that the binary format gives: 0.1 of a `real` is 0.10000000149011612)
        FLOAT4 => RemoteValue::Double(f64::from(num::<f32>(t).ok_or_else(bad)?)),
        FLOAT8 => RemoteValue::Double(num(t).ok_or_else(bad)?),
        NUMERIC => {
            let ok = t
                .strip_prefix('-')
                .unwrap_or(t)
                .bytes()
                .all(|c| c.is_ascii_digit() || c == b'.')
                || matches!(t, "NaN" | "Infinity" | "-Infinity");
            if !ok || t.is_empty() {
                return Err(bad());
            }
            out.decimal(t);
            return Ok(());
        }
        DATE => parse_date(t).ok_or_else(bad)?,
        TIME => RemoteValue::Time {
            millis: parse_time(t).ok_or_else(bad)?,
        }
        .finer(below_text(t)),
        TIMESTAMP => parse_timestamp(t, false).ok_or_else(bad)?,
        TIMESTAMPTZ => parse_timestamp(t, true).ok_or_else(bad)?,
        BYTEA => RemoteValue::Binary(hex_bytes(t).ok_or_else(bad)?),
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

    fn numeric(ndigits: i16, weight: i16, sign: u16, dscale: i16, digits: &[i16]) -> Vec<u8> {
        let mut v = Vec::new();
        for x in [ndigits, weight, sign.cast_signed(), dscale].iter().chain(digits) {
            v.extend_from_slice(&x.to_be_bytes());
        }
        v
    }

    /// A `real` is one number whichever way it is sent: its bytes, or its text (through a pooler, say).
    #[test]
    fn a_real_is_the_same_number_in_both_formats() {
        for x in [0.1f32, -2.5, 16_777_216.0, 1e-40, 3.402_823_5e38, f32::INFINITY] {
            let text = if x.is_infinite() {
                "Infinity".to_string()
            } else {
                format!("{x:?}")
            };
            assert_eq!(
                decode(oid::FLOAT4, 0, text.as_bytes()).unwrap(),
                decode(oid::FLOAT4, 1, &x.to_be_bytes()).unwrap(),
                "{x}"
            );
        }
    }

    #[test]
    fn binary_numerics() {
        // 12345.678 = [1][2345].[6780], weight 1, scale 3
        assert_eq!(
            numeric_text(&numeric(3, 1, 0, 3, &[1, 2345, 6780])).unwrap(),
            "12345.678"
        );
        // -0.00012 = [0001][2000] at weight -1, scale 5
        assert_eq!(
            numeric_text(&numeric(2, -1, 0x4000, 5, &[1, 2000])).unwrap(),
            "-0.00012"
        );
        // 1e8: one group at weight 2, trailing zero groups dropped
        assert_eq!(numeric_text(&numeric(1, 2, 0, 0, &[1])).unwrap(), "100000000");
        assert_eq!(numeric_text(&numeric(0, 0, 0, 2, &[])).unwrap(), "0.00");
        assert_eq!(numeric_text(&numeric(0, 0, 0xC000, 0, &[])).unwrap(), "NaN");
        assert!(numeric_text(&numeric(1, 0, 0, 0, &[10_000])).is_err());
        assert!(numeric_text(&numeric(2, 0, 0, 0, &[1])).is_err());
        assert!(numeric_text(&numeric(1, 0, 0x1234, 0, &[1])).is_err());
        assert!(numeric_text(&[0, 1]).is_err());
    }

    /// The units are the text's number, for every shape a server sends; what is no plain number has none.
    #[test]
    fn numeric_units_are_those_of_the_text() {
        let mut some = 0;
        for weight in -3i16..=4 {
            for scale in 0i16..=9 {
                for digits in [&[][..], &[1], &[9999], &[1, 2345], &[12, 0, 6780], &[1, 2, 3, 4]] {
                    for sign in [0u16, 0x4000, 0xC000] {
                        let n = i16::try_from(digits.len()).unwrap();
                        let b = numeric(n, weight, sign, scale, digits);
                        let Some((units, decimals)) = numeric_units(&b) else {
                            continue;
                        };
                        some += 1;
                        let text = numeric_text(&b).unwrap();
                        let places = text.split_once('.').map_or(0, |(_, d)| d.len());
                        assert_eq!(places, decimals as usize, "{text}");
                        assert_eq!(text.replace('.', "").parse::<i64>().unwrap(), units, "{text}");
                    }
                }
            }
        }
        assert!(some > 300, "{some}");
        assert_eq!(numeric_units(&numeric(1, 0, 0xC000, 0, &[1])), None);
        assert_eq!(numeric_units(&numeric(1, 0, 0, 0, &[10_000])), None);
        assert_eq!(numeric_units(&numeric(2, 0, 0, 0, &[1])), None);
        assert_eq!(numeric_units(&[0, 1]), None);
    }

    #[test]
    fn binary_dates_and_times() {
        let d = |v: i32| decode(oid::DATE, 1, &v.to_be_bytes()).unwrap();
        assert_eq!(
            d(0),
            RemoteValue::Date {
                year: 2000,
                month: 1,
                day: 1
            }
        );
        assert_eq!(
            d(-1),
            RemoteValue::Date {
                year: 1999,
                month: 12,
                day: 31
            }
        );
        assert!(decode(oid::DATE, 1, &i32::MAX.to_be_bytes()).is_err());
        // 2026-12-02 13:45:30.123456 UTC
        let us: i64 = (9832 * 86_400 + 13 * 3600 + 45 * 60 + 30) * 1_000_000 + 123_456;
        assert_eq!(
            decode(oid::TIMESTAMPTZ, 1, &us.to_be_bytes()).unwrap(),
            RemoteValue::DateTimeZone {
                year: 2026,
                month: 12,
                day: 2,
                millis: 49_530_123,
                offset_minutes: 0
            }
            .finer(4560)
        );
        // before 2000: the day below, the time of day positive
        assert_eq!(
            decode(oid::TIMESTAMP, 1, &(-1i64).to_be_bytes()).unwrap(),
            RemoteValue::DateTime {
                year: 1999,
                month: 12,
                day: 31,
                millis: 86_399_999
            }
            .finer(9990)
        );
        assert!(decode(oid::TIMESTAMP, 1, &i64::MAX.to_be_bytes()).is_err());
        assert!(decode(oid::TIMESTAMP, 1, &[1, 2, 3]).is_err());
        assert_eq!(
            decode(oid::UUID, 1, &[0xA0; 16]).unwrap(),
            RemoteValue::Text("a0a0a0a0-a0a0-a0a0-a0a0-a0a0a0a0a0a0".into())
        );
        assert_eq!(
            decode(oid::JSONB, 1, b"\x01{}").unwrap(),
            RemoteValue::Text("{}".into())
        );
        assert!(decode(oid::JSONB, 1, b"\x02{}").is_err());
    }

    #[test]
    fn text_values() {
        let t = |o: u32, s: &str| decode(o, 0, s.as_bytes());
        assert_eq!(t(oid::BOOL, "t").unwrap(), RemoteValue::Logical(true));
        assert_eq!(t(oid::INT8, "-9").unwrap(), RemoteValue::Int(-9));
        assert_eq!(
            t(oid::NUMERIC, "-1.50").unwrap(),
            RemoteValue::Decimal("-1.50".into())
        );
        assert!(t(oid::NUMERIC, "1e5").is_err());
        assert_eq!(
            t(oid::DATE, "0044-03-15 BC").unwrap(),
            RemoteValue::Date {
                year: -43,
                month: 3,
                day: 15
            }
        );
        assert_eq!(
            t(oid::TIMESTAMPTZ, "2026-12-02 13:45:30.5+05:30").unwrap(),
            RemoteValue::DateTimeZone {
                year: 2026,
                month: 12,
                day: 2,
                millis: 49_530_500,
                offset_minutes: 330
            }
        );
        assert_eq!(
            t(oid::TIMESTAMPTZ, "2026-12-02 01:00:00.000123-08").unwrap(),
            RemoteValue::DateTimeZone {
                year: 2026,
                month: 12,
                day: 2,
                millis: 3_600_000,
                offset_minutes: -480
            }
            .finer(1230)
        );
        assert_eq!(
            t(oid::TIME, "24:00:00").unwrap(),
            RemoteValue::Time { millis: 86_399_999 }
        );
        assert_eq!(
            t(oid::BYTEA, "\\x00ff").unwrap(),
            RemoteValue::Binary(vec![0, 255])
        );
        assert!(t(oid::BYTEA, "\\x0").is_err());
        // the escape format (Vertica's binary types, PostgreSQL's `bytea_output = escape`): a
        // doubled backslash, octal bytes, other bytes as they are, even outside UTF-8
        assert_eq!(
            decode(oid::BYTEA, 0, b"a\\\\\\000\\377\xC3").unwrap(),
            RemoteValue::Binary(vec![b'a', b'\\', 0, 255, 0xC3])
        );
        for bad in [&b"\\"[..], b"\\8", b"\\400", b"\\01"] {
            assert!(decode(oid::BYTEA, 0, bad).is_err(), "{bad:?}");
        }
        assert_eq!(vertica(6), oid::INT8);
        assert_eq!(vertica(117), oid::BYTEA);
        assert_eq!(vertica(14), 0);
        assert!(t(oid::DATE, "2026-13-01").is_err());
        assert!(t(oid::TIMESTAMP, "2026-12-02").is_err());
        assert!(decode(oid::TEXT, 0, &[0xFF]).is_err());
    }

    #[test]
    fn types_map_to_m() {
        assert_eq!(remote(oid::INT4), (RemoteType::Int32, true, false));
        assert_eq!(remote(oid::BPCHAR), (RemoteType::Text, false, true));
        assert_eq!(remote(oid::UUID), (RemoteType::Text, false, false));
        assert_eq!(remote(9999), (RemoteType::Text, false, false));
        assert!(binary(oid::NUMERIC) && !binary(oid::INTERVAL));
    }
}
