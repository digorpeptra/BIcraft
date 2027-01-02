//! Oracle's type numbers, the column descriptions of a query's answer and the wire form of each
//! value (docs/formats/oracle.md, *Types*), mapped to M types: `NUMBER` and `FLOAT` as exact
//! decimals, `BINARY_FLOAT`/`BINARY_DOUBLE`, the character types (the national ones in the
//! database's national character set), `RAW`, `DATE` and `TIMESTAMP` as date-times,
//! `TIMESTAMP WITH TIME ZONE` with its offset, `BOOLEAN` (23ai), and `CLOB`, `NCLOB` and `BLOB`
//! as long values ([`define`]). Intervals, row ids, JSON,
//! vectors, objects and cursors are refused with the column's name.
//!
//! Role: parse value type

use bicraft_data::connect::{RemoteColumn, RemoteType, RemoteValue};
use bicraft_locale::calendar;

use crate::proto::{self, CHARSET_AL16UTF16, CHARSET_AL32UTF8, CHARSET_UTF8, Fault, Ttc, Wr, bad, ccap};

/// Oracle type numbers.
pub mod ora {
    pub const VARCHAR: u8 = 1;
    pub const NUMBER: u8 = 2;
    pub const BINARY_INTEGER: u8 = 3;
    pub const LONG: u8 = 8;
    pub const ROWID: u8 = 11;
    pub const DATE: u8 = 12;
    pub const RAW: u8 = 23;
    pub const LONG_RAW: u8 = 24;
    pub const CHAR: u8 = 96;
    pub const BINARY_FLOAT: u8 = 100;
    pub const BINARY_DOUBLE: u8 = 101;
    pub const CURSOR: u8 = 102;
    pub const OBJECT: u8 = 109;
    pub const CLOB: u8 = 112;
    pub const BLOB: u8 = 113;
    pub const BFILE: u8 = 114;
    pub const JSON: u8 = 119;
    pub const VECTOR: u8 = 127;
    pub const TIMESTAMP: u8 = 180;
    pub const TIMESTAMP_TZ: u8 = 181;
    pub const INTERVAL_YM: u8 = 182;
    pub const INTERVAL_DS: u8 = 183;
    pub const UROWID: u8 = 208;
    pub const TIMESTAMP_LTZ: u8 = 231;
    pub const BOOLEAN: u8 = 252;
}

/// Character set forms.
pub const CS_IMPLICIT: u8 = 1;
pub const CS_NCHAR: u8 = 2;

/// A column of a query's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub ora: u8,
    pub csfrm: u8,
    pub precision: i8,
    pub scale: i8,
    /// 0: every value is null and none is sent.
    pub buffer_size: u32,
    pub nullable: bool,
}

/// Longest column or schema name read.
const MAX_NAME: usize = 4096;

/// One column description of a describe message, as the TTC field version `fv` lays it out.
pub fn describe_column<T: Ttc + ?Sized>(r: &mut T, fv: u8) -> Result<Column, Fault> {
    let ora = r.u8()?;
    r.u8()?; // flags
    let precision = r.u8()? as i8;
    let scale = r.u8()? as i8;
    let buffer_size = r.ub4()?;
    r.ub4()?; // largest array
    r.ub8()?; // continuation flags
    r.bytes_with_length(MAX_NAME)?; // the type's object id
    r.ub2()?; // version
    r.ub2()?; // character set id
    let csfrm = r.u8()?;
    r.ub4()?; // largest size
    if fv >= ccap::FIELD_VERSION_12_2 {
        r.ub4()?; // column id
    }
    let nullable = r.u8()? != 0;
    r.u8()?; // v7 length of the name
    let name = r.str_with_length(MAX_NAME)?.unwrap_or_default();
    r.str_with_length(MAX_NAME)?; // the type's schema
    r.str_with_length(MAX_NAME)?; // the type's name
    r.ub2()?; // position
    r.ub4()?; // flags (JSON, OSON)
    if fv >= ccap::FIELD_VERSION_23_1 {
        r.str_with_length(MAX_NAME)?; // domain schema
        r.str_with_length(MAX_NAME)?; // domain name
    }
    if fv >= ccap::FIELD_VERSION_23_1_EXT_3 && r.ub4()? > 0 {
        r.u8()?;
        let n = r.ub4()?;
        if n > 4096 {
            return Err(bad("a column with too many annotations"));
        }
        r.u8()?;
        for _ in 0..n {
            r.str_with_length(MAX_NAME)?;
            r.str_with_length(1 << 20)?;
            r.ub4()?;
        }
        r.ub4()?;
    }
    if fv >= ccap::FIELD_VERSION_23_4 {
        r.ub4()?; // vector dimensions
        r.u8()?; // vector format
        r.u8()?; // vector flags
    }
    Ok(Column {
        name,
        ora,
        csfrm,
        precision,
        scale,
        buffer_size,
        nullable,
    })
}

impl Column {
    /// A large object is read as a long value, whole in its row, once the server is told so ([`define`]); as it is, its
    /// row would hold a locator to read it by, a round trip each.
    pub fn is_large(&self) -> bool {
        matches!(self.ora, ora::CLOB | ora::BLOB)
    }

    /// The column as its values come once it is defined.
    #[must_use]
    pub fn defined(mut self) -> Self {
        self.ora = match self.ora {
            ora::CLOB => ora::LONG,
            ora::BLOB => ora::LONG_RAW,
            o => o,
        };
        self
    }
}

/// Writes what a column defined as `c` is read as, in the TTC field version `fv`.
pub fn define(w: &mut Wr, c: &Column, fv: u8) {
    let size = match c.ora {
        ora::LONG | ora::LONG_RAW => proto::MAX_LONG,
        // (the server's bytes may be fewer than those of the same text in UTF-8)
        _ if c.csfrm != 0 => c.buffer_size.saturating_mul(4),
        _ => c.buffer_size,
    };
    w.u8(c.ora)
        .u8(proto::USE_INDICATORS)
        // the precision and the scale, always zero here
        .u8(0)
        .u8(0)
        .ub4(size)
        .ub4(0) // elements of an array
        .ub8(0) // continuation flags
        .ub4(0) // the type's object id
        .ub2(0) // its version
        .ub2(if c.csfrm == 0 { 0 } else { CHARSET_AL32UTF8 })
        .u8(c.csfrm)
        .ub4(0); // characters sent with a locator
    if fv >= ccap::FIELD_VERSION_12_2 {
        w.ub4(0); // collation
    }
}

/// Why BIcraft does not read a column of type `ora`, or `None` when it does.
pub fn refused(ora: u8) -> Option<String> {
    use ora::*;
    let what = match ora {
        VARCHAR | NUMBER | BINARY_INTEGER | LONG | DATE | RAW | LONG_RAW | CHAR | BINARY_FLOAT
        | BINARY_DOUBLE | TIMESTAMP | TIMESTAMP_TZ | TIMESTAMP_LTZ | BOOLEAN | CLOB | BLOB => return None,
        BFILE => "a file locator (BFILE)",
        JSON => "JSON",
        VECTOR => "a VECTOR",
        OBJECT => "an object type (or XMLTYPE)",
        CURSOR => "a cursor",
        ROWID => "a ROWID",
        UROWID => "a UROWID",
        INTERVAL_YM => "an INTERVAL YEAR TO MONTH",
        INTERVAL_DS => "an INTERVAL DAY TO SECOND",
        c => return Some(format!("of Oracle type number {c}")),
    };
    Some(what.to_string())
}

/// The M type of a column and whether Oracle compares its values as M does (folded filters and
/// sorts): numbers and dates do; text does not (BIcraft does not know the session's linguistic
/// sort), nor single floats. A type BIcraft does not read ([`refused`]) is `any`, but for the
/// large objects of bytes, `binary` as Oracle documents them.
pub fn remote(ora: u8) -> (RemoteType, bool) {
    use ora::*;
    match ora {
        NUMBER | BINARY_INTEGER => (RemoteType::Decimal, true),
        BINARY_FLOAT => (RemoteType::Single, false),
        BINARY_DOUBLE => (RemoteType::Double, true),
        VARCHAR | CHAR | LONG | CLOB => (RemoteType::Text, false),
        RAW | LONG_RAW | BLOB | BFILE => (RemoteType::Binary, false),
        DATE | TIMESTAMP | TIMESTAMP_LTZ => (RemoteType::DateTime, false),
        TIMESTAMP_TZ => (RemoteType::DateTimeZone, false),
        BOOLEAN => (RemoteType::Logical, false),
        _ => (RemoteType::Any, false),
    }
}

/// The column of a description.
pub fn column(c: &Column) -> RemoteColumn {
    let (ty, comparable) = remote(c.ora);
    RemoteColumn {
        name: c.name.clone(),
        ty,
        comparable,
        padded_text: false,
        binary_collation: None,
    }
}

/// The exact decimal text of an Oracle `NUMBER` (an exponent byte, then base-100 digits).
pub fn number(b: &[u8]) -> Result<String, String> {
    let (&first, digits) = b.split_first().ok_or("an empty NUMBER")?;
    if b.len() > 21 {
        return Err(format!("a NUMBER of {} bytes", b.len()));
    }
    let positive = first & 0x80 != 0;
    if digits.is_empty() {
        return if positive {
            Ok("0".into())
        } else {
            Err("a NUMBER that is negative infinity".into())
        };
    }
    let exponent = i32::from(if positive { first } else { !first }) - 193;
    let digits = if !positive && digits.last() == Some(&102) {
        digits.get(..digits.len() - 1).unwrap_or_default()
    } else {
        digits
    };
    let mut text = String::with_capacity(digits.len() * 2);
    for &d in digits {
        let v = if positive {
            d.checked_sub(1).filter(|v| *v < 100)
        } else {
            101u8.checked_sub(d).filter(|v| *v < 100)
        }
        .ok_or("a NUMBER digit out of range")?;
        text.push(char::from(b'0' + v / 10));
        text.push(char::from(b'0' + v % 10));
    }
    // the digits stand for 0.d1d2… × 100^(exponent + 1)
    let point = (exponent + 1) * 2;
    let len = i32::try_from(text.len()).unwrap_or(0);
    let (int, frac) = if point <= 0 {
        let zeros = usize::try_from(-point).unwrap_or(0);
        (String::new(), format!("{}{text}", "0".repeat(zeros)))
    } else if point >= len {
        let zeros = usize::try_from(point - len).unwrap_or(0);
        (format!("{text}{}", "0".repeat(zeros)), String::new())
    } else {
        let p = usize::try_from(point).unwrap_or(0);
        (
            text.get(..p).unwrap_or_default().to_string(),
            text.get(p..).unwrap_or_default().to_string(),
        )
    };
    let int = int.trim_start_matches('0');
    let frac = frac.trim_end_matches('0');
    let mut out = String::with_capacity(int.len() + frac.len() + 3);
    if !positive {
        out.push('-');
    }
    out.push_str(if int.is_empty() { "0" } else { int });
    if !frac.is_empty() {
        out.push('.');
        out.push_str(frac);
    }
    Ok(out)
}

/// The bits of a `BINARY_DOUBLE` or `BINARY_FLOAT` (the sign bit flipped for positive values, every
/// bit for negative ones, so the bytes sort as the numbers).
fn canonical(b: &[u8]) -> Vec<u8> {
    let mut v = b.to_vec();
    if let Some(first) = v.first_mut() {
        if *first & 0x80 != 0 {
            *first &= 0x7f;
        } else {
            v.iter_mut().for_each(|x| *x = !*x);
        }
    }
    v
}

pub fn binary_double(b: &[u8]) -> Result<f64, String> {
    let a: [u8; 8] = canonical(b)
        .try_into()
        .map_err(|_| "a BINARY_DOUBLE that is not 8 bytes")?;
    Ok(f64::from_be_bytes(a))
}

pub fn binary_float(b: &[u8]) -> Result<f64, String> {
    let a: [u8; 4] = canonical(b)
        .try_into()
        .map_err(|_| "a BINARY_FLOAT that is not 4 bytes")?;
    Ok(f64::from(f32::from_be_bytes(a)))
}

/// A `DATE` (7 bytes) or `TIMESTAMP` (11 bytes, with nanoseconds; 13 with a time zone): the
/// date-time, and the offset in minutes when the value has one. A time zone's date-time is in UTC on
/// the wire; it comes back as the local time at its offset.
pub fn datetime(b: &[u8]) -> Result<RemoteValue, String> {
    if b.len() < 7 {
        return Err(format!("a date of {} bytes", b.len()));
    }
    let century = i64::from(b[0]) - 100;
    let year = i64::from(b[1]) - 100;
    let year = century * 100 + year;
    let (month, day) = (i64::from(b[2]), i64::from(b[3]));
    let (hour, minute, second) = (i64::from(b[4]) - 1, i64::from(b[5]) - 1, i64::from(b[6]) - 1);
    if !(1..=9999).contains(&year) {
        return Err(format!("the year {year}, outside 1 to 9999"));
    }
    if !(1..=12).contains(&month) || day < 1 || day > calendar::days_in_month(year, month) {
        return Err(format!(
            "a date {year:04}-{month:02}-{day:02} that does not exist"
        ));
    }
    if !(0..24).contains(&hour) || !(0..60).contains(&minute) || !(0..60).contains(&second) {
        return Err(format!("a time {hour}:{minute}:{second} out of range"));
    }
    let nanos = match b.get(7..11) {
        Some(n) => i64::from(u32::from_be_bytes([n[0], n[1], n[2], n[3]])),
        None => 0,
    };
    if nanos >= 1_000_000_000 {
        return Err("fractional seconds out of range".into());
    }
    let mut millis = ((hour * 60 + minute) * 60 + second) * 1000 + nanos / 1_000_000;
    let mut days = calendar::days_from_civil(year, month, day);
    let offset = match (b.get(11), b.get(12)) {
        (Some(&h), Some(&m)) if h != 0 && m != 0 => {
            if h & 0x80 != 0 {
                return Err(
                    "a time zone given by region name, which BIcraft does not read (only offsets)".into(),
                );
            }
            let offset = (i64::from(h) - 20) * 60 + (i64::from(m) - 60);
            if !(-15 * 60..=15 * 60).contains(&offset) {
                return Err(format!("a time zone offset of {offset} minutes"));
            }
            Some(offset)
        }
        _ => None,
    };
    if let Some(o) = offset {
        millis += o * 60_000;
        days += millis.div_euclid(86_400_000);
        millis = millis.rem_euclid(86_400_000);
    }
    let (y, m, d) = calendar::civil_from_days(days);
    let (year, month, day) = (
        i32::try_from(y).map_err(|_| "a year out of range")?,
        u8::try_from(m).map_err(|_| "a month out of range")?,
        u8::try_from(d).map_err(|_| "a day out of range")?,
    );
    let millis = u32::try_from(millis).map_err(|_| "a time out of range")?;
    let whole = match offset {
        Some(o) => RemoteValue::DateTimeZone {
            year,
            month,
            day,
            millis,
            offset_minutes: i16::try_from(o).unwrap_or(0),
        },
        None => RemoteValue::DateTime {
            year,
            month,
            day,
            millis,
        },
    };
    Ok(whole.finer(u16::try_from(nanos % 1_000_000 / 100).unwrap_or(0)))
}

/// Text in the national character set `ncharset` (`NCHAR`, `NVARCHAR2`).
fn national(b: &[u8], ncharset: u16) -> Result<String, String> {
    match ncharset {
        CHARSET_AL16UTF16 => {
            if !b.len().is_multiple_of(2) {
                return Err("UTF-16 text of an odd length".into());
            }
            let units: Vec<u16> = b
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| u16::from_be_bytes(*p))
                .collect();
            String::from_utf16(&units).map_err(|_| "text that is not UTF-16".into())
        }
        CHARSET_UTF8 | CHARSET_AL32UTF8 => {
            String::from_utf8(b.to_vec()).map_err(|_| "text that is not UTF-8".into())
        }
        c => Err(format!(
            "national text in character set {c}, which BIcraft does not read (AL16UTF16 and UTF8 only)"
        )),
    }
}

/// One value of column `c`: `ncharset` is the database's national character set, `max` the
/// longest value read.
pub fn value<T: Ttc + ?Sized>(
    r: &mut T,
    c: &Column,
    ncharset: u16,
    max: usize,
) -> Result<RemoteValue, Fault> {
    use ora::*;
    if c.buffer_size == 0 && !matches!(c.ora, LONG | LONG_RAW) {
        // a column that is always null (`SELECT NULL …`): nothing is sent
        return Ok(RemoteValue::Null);
    }
    let Some(b) = r.bytes(max)? else {
        if matches!(c.ora, LONG | LONG_RAW) {
            r.sb4()?;
            r.ub4()?;
        }
        return Ok(RemoteValue::Null);
    };
    let fail = |e: String| bad(format!("column `{}`: {e}", c.name));
    let v = match c.ora {
        NUMBER | BINARY_INTEGER => RemoteValue::Decimal(number(&b).map_err(fail)?),
        BINARY_DOUBLE => RemoteValue::Double(binary_double(&b).map_err(fail)?),
        BINARY_FLOAT => RemoteValue::Double(binary_float(&b).map_err(fail)?),
        VARCHAR | CHAR | LONG => RemoteValue::Text(if c.csfrm == CS_NCHAR {
            national(&b, ncharset).map_err(fail)?
        } else {
            String::from_utf8(b).map_err(|_| fail("text that is not UTF-8".into()))?
        }),
        RAW | LONG_RAW => RemoteValue::Binary(b),
        DATE | TIMESTAMP | TIMESTAMP_TZ | TIMESTAMP_LTZ => datetime(&b).map_err(fail)?,
        BOOLEAN => RemoteValue::Logical(b.first() == Some(&1)),
        other => return Err(fail(format!("a value of Oracle type number {other}"))),
    };
    if matches!(c.ora, LONG | LONG_RAW) {
        r.sb4()?; // null indicator
        r.ub4()?; // return code
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `NUMBER` bytes of a decimal text (the fake server's encoder is the reference too).
    fn enc(t: &str) -> Vec<u8> {
        crate::fake::encode_number(t).unwrap()
    }

    #[test]
    fn numbers_round_trip_exactly() {
        for t in [
            "0",
            "1",
            "-1",
            "100",
            "-100",
            "123.45",
            "-123.45",
            "0.001",
            "-0.001",
            "1000000",
            "12345678901234567890123456789012345678",
            "0.5",
            "-7.25",
            "99",
            "101",
        ] {
            assert_eq!(number(&enc(t)).unwrap(), t, "{t}");
        }
        // Oracle's own bytes: 1 is C1 02, -1 is 3E 64 66, 0 is 80
        assert_eq!(number(&[0xC1, 0x02]).unwrap(), "1");
        assert_eq!(number(&[0x3E, 0x64, 0x66]).unwrap(), "-1");
        assert_eq!(number(&[0x80]).unwrap(), "0");
        assert!(number(&[0x00]).is_err());
        assert!(number(&[0xC1, 0x00]).is_err());
        assert!(number(&[]).is_err());
    }

    #[test]
    fn dates_and_time_zones() {
        // 2026-12-15 13:45:30.250123456
        let mut ts = vec![120, 126, 12, 15, 14, 46, 31];
        ts.extend_from_slice(&250_123_456u32.to_be_bytes());
        assert_eq!(
            datetime(&ts).unwrap(),
            RemoteValue::DateTime {
                year: 2026,
                month: 12,
                day: 15,
                millis: 49_530_250
            }
            .finer(1234)
        );
        // the same instant in UTC at +02:00 is 15:45:30.250123456 local
        let mut tz = ts.clone();
        tz.extend_from_slice(&[22, 60]);
        assert_eq!(
            datetime(&tz).unwrap(),
            RemoteValue::DateTimeZone {
                year: 2026,
                month: 12,
                day: 15,
                millis: 56_730_250,
                offset_minutes: 120
            }
            .finer(1234)
        );
        // at -05:00 the local time is the day before
        let mut west = vec![120, 126, 12, 15, 2, 1, 1, 0, 0, 0, 0];
        west.extend_from_slice(&[15, 60]);
        assert!(matches!(
            datetime(&west).unwrap(),
            RemoteValue::DateTimeZone {
                day: 14,
                offset_minutes: -300,
                ..
            }
        ));
        let mut region = ts.clone();
        region.extend_from_slice(&[0x81, 0x10]);
        assert!(datetime(&region).is_err());
        assert!(datetime(&[120, 126, 2, 30, 1, 1, 1]).is_err());
        assert!(datetime(&[99, 100, 1, 1, 1, 1, 1]).is_err());
    }

    #[test]
    fn floats_and_refusals() {
        let f = |x: f64| {
            let mut b = x.to_be_bytes();
            if x.is_sign_negative() {
                b.iter_mut().for_each(|v| *v = !*v);
            } else {
                b[0] |= 0x80;
            }
            b
        };
        for x in [0.0, 1.5, -2.25, 1e300, -1e-300] {
            assert_eq!(binary_double(&f(x)).unwrap(), x);
        }
        assert!(binary_double(&[1, 2]).is_err());
        assert!(refused(ora::BFILE).is_some_and(|w| w.contains("BFILE")));
        assert!(refused(ora::NUMBER).is_none());
        assert_eq!(national(&[0, 0x41, 0, 0xE9], CHARSET_AL16UTF16).unwrap(), "Aé");
        assert!(national(b"x", 31).is_err());
    }
}
