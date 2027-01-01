//! IBM Netezza's wire protocol (docs/formats/netezza.md): the handshake messages, the sign-in
//! answers, the query message, and the server's messages after the handshake, read from IBM's
//! open-source drivers nzpy (Apache-2.0) and nzgo (MIT); BIcraft's code is its own.
//!
//! The handshake sends length-prefixed `(opcode, value)` messages, each answered by one byte. A
//! query is `P`, a command number and the SQL text. Every server message after the handshake is
//! a tag, the command number (4 bytes) and a length (4 bytes) followed by that many bytes, except
//! a sign-in request (`R` and a code) and a binary row (`Y`, whose body is a record length and
//! the record). Rows come in two forms: `D`, PostgreSQL's old text rows (a bitmap of present
//! values, then each value's length and text), and `X` then `Y`, Netezza's own binary records
//! ("dbos" tuples) described by `X` and read with [`DbosDesc::values`]. Big-endian framing,
//! little-endian record values.
//!
//! Role: parse connector

use base64::Engine as _;
use bicraft_data::connect::{ConnectError, ConnectErrorKind, RemoteValue};
use bicraft_locale::calendar::civil_from_days;

use crate::proto::Rd;
use crate::types::below;

/// The connector's name in its errors.
pub const PRODUCT: &str = "Netezza";

/// The handshake versions (`CP_VERSION_n`): BIcraft asks for 6, the newest, and accepts the
/// version the server proposes down to 2.
pub const HANDSHAKE_VERSION: i16 = 6;
pub const OLDEST_HANDSHAKE_VERSION: i16 = 2;

/// Handshake opcodes (`HSV2_*`).
pub mod op {
    pub const CLIENT_BEGIN: i16 = 1;
    pub const DB: i16 = 2;
    pub const USER: i16 = 3;
    pub const REMOTE_PID: i16 = 6;
    pub const CLIENT_TYPE: i16 = 8;
    pub const PROTOCOL: i16 = 9;
    pub const SSL_NEGOTIATE: i16 = 11;
    pub const SSL_CONNECT: i16 = 12;
    pub const APPNAME: i16 = 13;
    pub const CLIENT_OS: i16 = 14;
    pub const CLIENT_HOST_NAME: i16 = 15;
    pub const CLIENT_OS_USER: i16 = 16;
    pub const VARLENA_64BIT: i16 = 17;
    pub const CLIENT_DONE: i16 = 1000;
}

/// The data protocol asked for (`PG_PROTOCOL_3`, `PG_PROTOCOL_5`).
pub const DATA_PROTOCOL: (i16, i16) = (3, 5);
/// The security levels of `SSL_NEGOTIATE`: only unsecured, only secured.
pub const ONLY_UNSECURED: i32 = 1;
pub const ONLY_SECURED: i32 = 3;
/// The client type sent: the one IBM's Go driver sends (nzgo `NPSCLIENT_TYPE_GOLANG`), whose
/// answers are the ones read here.
pub const CLIENT_TYPE: i16 = 12;
/// The value of `64BIT_VARLENA_ENABLED` both drivers send (`IPS_CLIENT`).
pub const IPS_CLIENT: i16 = 1;

/// Sign-in request codes (`AUTH_REQ_*`).
pub mod auth {
    pub const OK: i32 = 0;
    pub const KRB4: i32 = 1;
    pub const KRB5: i32 = 2;
    pub const PASSWORD: i32 = 3;
    pub const CRYPT: i32 = 4;
    pub const MD5: i32 = 5;
    pub const SHA256: i32 = 6;
}

/// The command number of the session's setup statements (nzpy sends `-1` before its first
/// query).
pub const SETUP_COMMAND: i32 = -1;
/// The command number wraps back to 1 past this (both drivers).
pub const MAX_COMMAND: i32 = 100_000;

/// Netezza's type ids of `X` descriptions (`NzType*`).
pub mod nz {
    pub const DOUBLE: i32 = 2;
    pub const INT: i32 = 3;
    pub const FLOAT: i32 = 4;
    pub const DATE: i32 = 6;
    pub const NUMERIC: i32 = 7;
    pub const TIME: i32 = 8;
    pub const TIMESTAMP: i32 = 9;
    pub const INTERVAL: i32 = 10;
    pub const TIMETZ: i32 = 11;
    pub const BOOL: i32 = 12;
    pub const INT1: i32 = 13;
    pub const CHAR: i32 = 15;
    pub const VARCHAR: i32 = 16;
    pub const UNKNOWN: i32 = 18;
    pub const INT2: i32 = 19;
    pub const INT8: i32 = 20;
    pub const VARFIXEDCHAR: i32 = 21;
    pub const GEOMETRY: i32 = 22;
    pub const VARBINARY: i32 = 23;
    pub const NCHAR: i32 = 25;
    pub const NVARCHAR: i32 = 26;
    pub const JSON: i32 = 30;
    pub const JSONB: i32 = 31;
    pub const JSONPATH: i32 = 32;
    pub const VECTOR: i32 = 33;
}

/// Netezza's type object ids of `T` descriptions that are not PostgreSQL's (nzgo `oid/types.go`).
pub mod oid {
    /// `TIMESTAMP`, without a zone, under the id PostgreSQL gives `timestamptz`.
    pub const TIMESTAMP: u32 = 1184;
    pub const TIMETZ: u32 = 1266;
    pub const INT1: u32 = 2500;
    pub const NCHAR: u32 = 2522;
    pub const NVARCHAR: u32 = 2530;
    pub const ST_GEOMETRY: u32 = 2552;
    pub const VARBINARY: u32 = 2568;
    pub const UNKBINARY: u32 = 2569;
    pub const JSON: u32 = 2652;
    pub const JSONB: u32 = 2653;
    pub const JSONPATH: u32 = 2654;
}

/// Most columns of a description.
pub const MAX_COLUMNS: usize = 1600;

pub fn protocol(message: impl Into<String>) -> ConnectError {
    bicraft_data::wire::protocol(PRODUCT, message)
}

/// A limit met on this side, or what the connector does not do: `message` says it whole.
pub fn stopped(message: impl Into<String>) -> ConnectError {
    bicraft_data::wire::stopped(PRODUCT, message)
}

fn refused(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

// ---------------------------------------------------------------------------------------------
// Client messages

/// A handshake message: its length (counting itself), the opcode, the value.
pub fn handshake(opcode: i16, value: &[u8]) -> Vec<u8> {
    let len = i32::try_from(value.len().saturating_add(6)).unwrap_or(i32::MAX);
    let mut out = Vec::with_capacity(value.len() + 6);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&opcode.to_be_bytes());
    out.extend_from_slice(value);
    out
}

/// A handshake message whose value is a C string (refused when it holds a NUL or is longer than
/// 1,024 bytes).
pub fn handshake_text(opcode: i16, text: &str, what: &str) -> Result<Vec<u8>, ConnectError> {
    if text.contains('\0') || text.len() > 1024 {
        return Err(refused(format!(
            "{PRODUCT}: the {what} holds a NUL character or is longer than 1,024 bytes"
        )));
    }
    let mut v = text.as_bytes().to_vec();
    v.push(0);
    Ok(handshake(opcode, &v))
}

/// `PROTOCOL`: the two data protocol numbers.
pub fn handshake_protocol() -> Vec<u8> {
    let mut v = DATA_PROTOCOL.0.to_be_bytes().to_vec();
    v.extend_from_slice(&DATA_PROTOCOL.1.to_be_bytes());
    handshake(op::PROTOCOL, &v)
}

/// The password message: its length (counting itself) and the answer as a C string, without a
/// tag (both drivers).
pub fn password(answer: &str) -> Result<Vec<u8>, ConnectError> {
    if answer.contains('\0') || answer.len() > 16_384 {
        return Err(refused(format!(
            "{PRODUCT}: the password holds a NUL character or is longer than 16,384 bytes"
        )));
    }
    let len = i32::try_from(answer.len() + 5).unwrap_or(i32::MAX);
    let mut out = len.to_be_bytes().to_vec();
    out.extend_from_slice(answer.as_bytes());
    out.push(0);
    Ok(out)
}

/// The answer to an MD5 request: base64 of MD5(salt, password) without padding.
pub fn md5_answer(salt: &[u8], password: &str) -> String {
    let mut ctx = md5::Context::new();
    ctx.consume(salt);
    ctx.consume(password.as_bytes());
    base64::engine::general_purpose::STANDARD_NO_PAD.encode(ctx.compute().0)
}

/// The answer to a SHA-256 request: base64 of SHA-256(salt, password) without padding.
pub fn sha256_answer(salt: &[u8], password: &str) -> String {
    let mut ctx = aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA256);
    ctx.update(salt);
    ctx.update(password.as_bytes());
    base64::engine::general_purpose::STANDARD_NO_PAD.encode(ctx.finish().as_ref())
}

/// A query: `P`, the command number, the SQL text as a C string.
pub fn query(command: i32, sql: &str) -> Result<Vec<u8>, ConnectError> {
    if sql.contains('\0') {
        return Err(refused(format!("{PRODUCT}: the statement holds a NUL character")));
    }
    let mut out = Vec::with_capacity(sql.len() + 6);
    out.push(b'P');
    out.extend_from_slice(&command.to_be_bytes());
    out.extend_from_slice(sql.as_bytes());
    out.push(0);
    Ok(out)
}

/// `X` with its length: the goodbye.
pub fn terminate() -> [u8; 5] {
    [b'X', 0, 0, 0, 4]
}

// ---------------------------------------------------------------------------------------------
// Server messages

/// The text of an error or notice body: up to its first NUL, invalid UTF-8 replaced, trimmed.
pub fn message_text(body: &[u8]) -> String {
    let end = body.iter().position(|b| *b == 0).unwrap_or(body.len());
    let text = String::from_utf8_lossy(body.get(..end).unwrap_or_default());
    text.trim().chars().take(2000).collect()
}

/// A column of a `T` description.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub type_oid: u32,
}

/// A `T` body: the column count (16 bits), then each column's name, type id (32 bits), size (16
/// bits), modifier (32 bits) and format (one byte).
pub fn row_description(body: &[u8]) -> Result<Vec<Field>, ConnectError> {
    let mut r = Rd::new(body);
    let n = usize::try_from(r.i16()?).map_err(|_| protocol("a negative column count"))?;
    if n > MAX_COLUMNS {
        return Err(protocol("a row description with too many columns"));
    }
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let name = r.cstr()?;
        let type_oid = r.u32()?;
        r.bytes(7)?;
        out.push(Field { name, type_oid });
    }
    Ok(out)
}

/// A `D` body of `columns` columns: a bitmap, most significant bit first, whose set bits mark the
/// present values, then each present value's length (counting itself, 32 bits) and bytes.
pub fn text_row<'a>(
    body: &'a [u8],
    columns: usize,
    each: &mut dyn FnMut(Option<&'a [u8]>),
) -> Result<(), ConnectError> {
    let mut r = Rd::new(body);
    let bitmap = r.bytes(columns.div_ceil(8))?;
    for i in 0..columns {
        let byte = bitmap.get(i / 8).copied().unwrap_or_default();
        if byte & (0x80 >> (i % 8)) == 0 {
            each(None);
            continue;
        }
        let len = usize::try_from(r.i32()?)
            .ok()
            .and_then(|n| n.checked_sub(4))
            .ok_or_else(|| protocol("a text value with a bad length"))?;
        each(Some(r.bytes(len)?));
    }
    Ok(())
}

/// A field of an `X` description.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DbosField {
    /// A Netezza type id ([`nz`]).
    pub ty: i32,
    /// Its size in bytes; a numeric's precision (bits 8-14) and scale (bits 0-7).
    pub size: i32,
    pub true_size: i32,
    /// A fixed field's byte offset in the record, a variable field's index among them.
    pub offset: i32,
    /// Its bit in the null bitmap.
    pub phys_field: i32,
    pub fixed_size: i32,
}

/// An `X` body: how the binary records of an answer are laid out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbosDesc {
    pub nulls_allowed: bool,
    /// Where the variable fields begin.
    pub fixed_fields_size: i32,
    pub fields: Vec<DbosField>,
}

/// An `X` body: nine 32-bit header words (version, nulls allowed, size word, its size, fixed and
/// varying field counts, fixed fields' size, largest record, field count), nine words per field,
/// then the date style and European dates flags.
pub fn dbos_description(body: &[u8]) -> Result<DbosDesc, ConnectError> {
    let mut r = Rd::new(body);
    let _version = r.i32()?;
    let nulls_allowed = r.i32()? != 0;
    for _ in 0..4 {
        r.i32()?;
    }
    let fixed_fields_size = r.i32()?;
    let _max_record = r.i32()?;
    let n = usize::try_from(r.i32()?).map_err(|_| protocol("a negative field count"))?;
    if n > MAX_COLUMNS {
        return Err(protocol("a record description with too many fields"));
    }
    let mut fields = Vec::with_capacity(n);
    for _ in 0..n {
        let ty = r.i32()?;
        let size = r.i32()?;
        let true_size = r.i32()?;
        let offset = r.i32()?;
        let phys_field = r.i32()?;
        let _log_field = r.i32()?;
        let _null_allowed = r.i32()?;
        let fixed_size = r.i32()?;
        let _spring_field = r.i32()?;
        fields.push(DbosField {
            ty,
            size,
            true_size,
            offset,
            phys_field,
            fixed_size,
        });
    }
    Ok(DbosDesc {
        nulls_allowed,
        fixed_fields_size,
        fields,
    })
}

/// Microseconds in a day.
const MICROS_PER_DAY: i64 = 86_400_000_000;
/// The Unix day of 2000-01-01, Netezza's epoch.
const EPOCH_DAY: i64 = 10_957;

fn le<const N: usize>(b: &[u8]) -> Result<[u8; N], String> {
    b.get(..N)
        .and_then(|s| <[u8; N]>::try_from(s).ok())
        .ok_or_else(|| "a value is cut short".to_string())
}

fn date(days: i64) -> Result<RemoteValue, String> {
    let (y, m, d) = civil_from_days(days.checked_add(EPOCH_DAY).ok_or("a date out of range")?);
    Ok(RemoteValue::Date {
        year: i32::try_from(y).map_err(|_| "a date out of range")?,
        month: u8::try_from(m).map_err(|_| "a date out of range")?,
        day: u8::try_from(d).map_err(|_| "a date out of range")?,
    })
}

fn millis_of_day(us: i64) -> Result<u32, String> {
    u32::try_from(us.rem_euclid(MICROS_PER_DAY) / 1000).map_err(|_| "a time out of range".to_string())
}

/// `HH:MM:SS[.ffffff]` of microseconds within a day.
fn clock(us: i64) -> String {
    let us = us.rem_euclid(MICROS_PER_DAY);
    let s = us / 1_000_000;
    let frac = us % 1_000_000;
    let mut t = format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
    if frac != 0 {
        t.push_str(&format!(".{frac:06}"));
        while t.ends_with('0') {
            t.pop();
        }
    }
    t
}

/// An interval as PostgreSQL writes it (`1 year 2 mons 3 days 04:05:06`).
fn interval(us: i64, months: i32) -> String {
    let mut parts = Vec::new();
    let (y, m) = (months / 12, months % 12);
    if y != 0 {
        parts.push(format!("{y} year{}", if y.abs() == 1 { "" } else { "s" }));
    }
    if m != 0 {
        parts.push(format!("{m} mon{}", if m.abs() == 1 { "" } else { "s" }));
    }
    let days = us / MICROS_PER_DAY;
    if days != 0 {
        parts.push(format!("{days} day{}", if days.abs() == 1 { "" } else { "s" }));
    }
    let rest = us % MICROS_PER_DAY;
    if rest != 0 || parts.is_empty() {
        let sign = if rest < 0 { "-" } else { "" };
        parts.push(format!("{sign}{}", clock(rest.saturating_abs())));
    }
    parts.join(" ")
}

/// A time with its zone (`seconds` west of UTC, PostgreSQL's sign) as `HH:MM:SS[.f]+hh[:mm]`.
fn time_tz(us: i64, seconds: i32) -> String {
    let east = -i64::from(seconds);
    let sign = if east < 0 { '-' } else { '+' };
    let a = east.abs();
    let mut z = format!("{sign}{:02}", a / 3600);
    if a % 3600 != 0 {
        z.push_str(&format!(":{:02}", a / 60 % 60));
    }
    format!("{}{z}", clock(us))
}

/// The decimal text of a numeric's words (most significant first, each little-endian, two's
/// complement over all of them) at `scale`.
fn numeric(b: &[u8], words: usize, scale: u32) -> Result<String, String> {
    let mut v: u128 = 0;
    for i in 0..words {
        let w = u32::from_le_bytes(le::<4>(b.get(i * 4..).unwrap_or_default())?);
        v = (v << 32) | u128::from(w);
    }
    let bits = u32::try_from(words * 32).map_err(|_| "a numeric too wide")?;
    let negative = bits > 0 && (v >> (bits - 1)) & 1 == 1;
    let magnitude = if negative {
        // two's complement over `bits`
        let full = if bits >= 128 {
            u128::MAX
        } else {
            (1u128 << bits) - 1
        };
        ((!v) & full).wrapping_add(1) & full
    } else {
        v
    };
    let digits = magnitude.to_string();
    let scale = usize::try_from(scale).map_err(|_| "a numeric scale out of range")?;
    let padded = if digits.len() <= scale {
        format!("{}{digits}", "0".repeat(scale + 1 - digits.len()))
    } else {
        digits
    };
    let (int, frac) = padded.split_at(padded.len() - scale);
    let sign = if negative && magnitude != 0 { "-" } else { "" };
    Ok(if frac.is_empty() {
        format!("{sign}{int}")
    } else {
        format!("{sign}{int}.{frac}")
    })
}

/// Latin-1 text (nzpy reads `CHAR` and `VARCHAR` records so).
fn latin1(b: &[u8]) -> String {
    b.iter().map(|c| char::from(*c)).collect()
}

impl DbosDesc {
    /// Where field `i`'s value begins in `record`.
    fn field_at<'a>(&self, record: &'a [u8], f: &DbosField) -> Result<&'a [u8], String> {
        let start = |n: i32| usize::try_from(n).map_err(|_| "a negative field offset".to_string());
        if f.fixed_size != 0 {
            return record
                .get(start(f.offset)?..)
                .ok_or_else(|| "a field past the record's end".to_string());
        }
        let mut at = record
            .get(start(self.fixed_fields_size)?..)
            .ok_or_else(|| "variable fields past the record's end".to_string())?;
        let skip = start(f.offset)?;
        if skip > self.fields.len() {
            return Err("a variable field index out of range".into());
        }
        for _ in 0..skip {
            let len = usize::from(u16::from_le_bytes(le::<2>(at)?));
            let step = len + (len % 2);
            at = at
                .get(step.max(2)..)
                .ok_or("a variable field past the record's end")?;
        }
        Ok(at)
    }

    /// The bytes of a variable field (its 16-bit length counts itself).
    fn varying(at: &[u8]) -> Result<&[u8], String> {
        let len = usize::from(u16::from_le_bytes(le::<2>(at)?));
        at.get(2..len.max(2))
            .ok_or_else(|| "a variable field is cut short".to_string())
    }

    /// The values of a `Y` record, in field order: a value that does not decode is the record's
    /// error.
    pub fn values(&self, record: &[u8]) -> Result<Vec<RemoteValue>, String> {
        let bitmap = record.get(2..).unwrap_or_default();
        let mut out = Vec::with_capacity(self.fields.len());
        for f in &self.fields {
            if self.nulls_allowed {
                let bit = usize::try_from(f.phys_field).map_err(|_| "a negative null bit")?;
                let byte = bitmap.get(bit / 8).ok_or("a null bit past the record's end")?;
                if byte & (1 << (bit % 8)) != 0 {
                    out.push(RemoteValue::Null);
                    continue;
                }
            }
            let at = self.field_at(record, f)?;
            out.push(self.value(f, at)?);
        }
        Ok(out)
    }

    fn value(&self, f: &DbosField, at: &[u8]) -> Result<RemoteValue, String> {
        let size = usize::try_from(f.size).map_err(|_| "a negative field size")?;
        let int = |n: usize| -> Result<RemoteValue, String> {
            let b = at.get(..n).ok_or("a value is cut short")?;
            let mut w = [0u8; 8];
            w.get_mut(..n).ok_or("an integer too wide")?.copy_from_slice(b);
            let negative = b.last().is_some_and(|x| x & 0x80 != 0);
            if negative {
                for x in w.iter_mut().skip(n) {
                    *x = 0xFF;
                }
            }
            Ok(RemoteValue::Int(i64::from_le_bytes(w)))
        };
        Ok(match f.ty {
            nz::INT8 => int(8)?,
            nz::INT => int(4)?,
            nz::INT2 => int(2)?,
            nz::INT1 => int(1)?,
            nz::DOUBLE => RemoteValue::Double(f64::from_le_bytes(le::<8>(at)?)),
            nz::FLOAT => RemoteValue::Double(f64::from(f32::from_le_bytes(le::<4>(at)?))),
            nz::BOOL => RemoteValue::Logical(at.first().ok_or("a value is cut short")? == &1),
            nz::DATE => date(i64::from(i32::from_le_bytes(le::<4>(at)?)))?,
            nz::TIME => {
                let us = i64::from_le_bytes(le::<8>(at)?);
                RemoteValue::Time {
                    millis: millis_of_day(us)?,
                }
                .finer(below(us))
            }
            nz::TIMESTAMP if size == 8 => {
                let us = i64::from_le_bytes(le::<8>(at)?);
                let RemoteValue::Date { year, month, day } = date(us.div_euclid(MICROS_PER_DAY))? else {
                    return Err("a date out of range".into());
                };
                RemoteValue::DateTime {
                    year,
                    month,
                    day,
                    millis: millis_of_day(us)?,
                }
                .finer(below(us))
            }
            nz::INTERVAL => RemoteValue::Text(interval(
                i64::from_le_bytes(le::<8>(at)?),
                i32::from_le_bytes(le::<4>(at.get(8..).unwrap_or_default())?),
            )),
            nz::TIMETZ => RemoteValue::Text(time_tz(
                i64::from_le_bytes(le::<8>(at)?),
                i32::from_le_bytes(le::<4>(at.get(8..).unwrap_or_default())?),
            )),
            nz::NUMERIC => {
                let precision = (f.size >> 8) & 0x7F;
                let scale = u32::try_from(f.size & 0xFF).map_err(|_| "a numeric scale out of range")?;
                let words = match precision {
                    0..=9 => 1,
                    10..=18 => 2,
                    _ => 4,
                };
                RemoteValue::Decimal(numeric(at, words, scale)?)
            }
            nz::CHAR => RemoteValue::Text(latin1(at.get(..size).ok_or("a value is cut short")?)),
            nz::VARCHAR | nz::VARFIXEDCHAR | nz::UNKNOWN => RemoteValue::Text(latin1(Self::varying(at)?)),
            nz::NCHAR | nz::NVARCHAR | nz::JSON | nz::JSONB | nz::JSONPATH | nz::VECTOR => {
                RemoteValue::Text(String::from_utf8_lossy(Self::varying(at)?).into_owned())
            }
            nz::VARBINARY | nz::GEOMETRY => RemoteValue::Binary(Self::varying(at)?.to_vec()),
            other => return Err(format!("Netezza type {other} is not supported")),
        })
    }
}

/// The PostgreSQL type whose column and text values a Netezza type id of a `T` description
/// reads as (`0`: its text).
pub fn pg_type(type_oid: u32) -> u32 {
    use crate::types::oid as pg;
    match type_oid {
        oid::TIMESTAMP => pg::TIMESTAMP,
        oid::INT1 => pg::INT2,
        oid::NCHAR => pg::BPCHAR,
        oid::NVARCHAR => pg::VARCHAR,
        oid::VARBINARY | oid::UNKBINARY | oid::ST_GEOMETRY => pg::BYTEA,
        oid::JSON | oid::JSONB | oid::JSONPATH | oid::TIMETZ => 0,
        other => other,
    }
}

/// The M column of a `T` field: a byte integer is `Int8.Type`, the others as their
/// PostgreSQL type ([`pg_type`]).
pub fn column(f: &Field) -> bicraft_data::connect::RemoteColumn {
    let mut c = crate::types::column(&f.name, pg_type(f.type_oid));
    if f.type_oid == oid::INT1 {
        c.ty = bicraft_data::connect::RemoteType::Int8;
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numerics_read_as_two_complement_words() {
        // 12345 at scale 2, one word
        assert_eq!(numeric(&12345u32.to_le_bytes(), 1, 2).unwrap(), "123.45");
        assert_eq!(numeric(&(-5i32).to_le_bytes(), 1, 3).unwrap(), "-0.005");
        // two words: most significant first
        let v: i64 = -1_234_567_890_123;
        let mut b = ((v >> 32) as u32).to_le_bytes().to_vec();
        b.extend_from_slice(&(v as u32).to_le_bytes());
        assert_eq!(numeric(&b, 2, 0).unwrap(), "-1234567890123");
        assert!(numeric(&[1, 2], 1, 0).is_err());
    }

    #[test]
    fn answers_and_texts() {
        // base64 of a 16-byte digest is 22 characters without padding, of a 32-byte one 43
        assert_eq!(md5_answer(b"ab", "pw").len(), 22);
        assert_eq!(sha256_answer(b"ab", "pw").len(), 43);
        assert_ne!(sha256_answer(b"ab", "pw"), sha256_answer(b"ac", "pw"));
        assert_eq!(interval(90_061_000_000, 14), "1 year 2 mons 1 day 01:01:01");
        assert_eq!(time_tz(3_600_000_000, -3600), "01:00:00+01");
        assert_eq!(message_text(b"ERROR:  no\0junk"), "ERROR:  no");
    }
}
