//! The values of the local SQL evaluator and each dialect's rules for them: SQLite's storage
//! classes, numeric conversions and comparisons, DuckDB's integer widths, decimals and casts
//! (docs/formats/local-sql.md, *Values* and *Dialects*).
//!
//! Role: evaluate value sql

use std::cmp::Ordering;
use std::rc::Rc;

use super::Dialect;
use crate::m::value::Value;

/// A value's message when an operation fails: the error the statement ends with.
pub(crate) type VRes<T> = Result<T, String>;

/// An integer type: its width and sign (DuckDB's TINYINT to HUGEINT and their unsigned forms;
/// SQLite's integers are all 64-bit).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct IntTy {
    pub bits: u8,
    pub signed: bool,
}

impl IntTy {
    pub const I8: IntTy = IntTy {
        bits: 8,
        signed: true,
    };
    pub const I16: IntTy = IntTy {
        bits: 16,
        signed: true,
    };
    pub const I32: IntTy = IntTy {
        bits: 32,
        signed: true,
    };
    pub const I64: IntTy = IntTy {
        bits: 64,
        signed: true,
    };
    pub const I128: IntTy = IntTy {
        bits: 128,
        signed: true,
    };

    pub fn name(self) -> &'static str {
        match (self.bits, self.signed) {
            (8, true) => "TINYINT",
            (16, true) => "SMALLINT",
            (32, true) => "INTEGER",
            (64, true) => "BIGINT",
            (8, false) => "UTINYINT",
            (16, false) => "USMALLINT",
            (32, false) => "UINTEGER",
            (64, false) => "UBIGINT",
            (_, false) => "UHUGEINT",
            _ => "HUGEINT",
        }
    }

    pub fn fits(self, v: i128) -> bool {
        match (self.bits, self.signed) {
            (128, true) => true,
            (128, false) => v >= 0,
            (b, true) => {
                let half = 1i128 << (b - 1);
                (-half..half).contains(&v)
            }
            (b, false) => (0..(1i128 << b)).contains(&v),
        }
    }

    /// The type DuckDB gives an operation on two integer types: the wider one, or for a signed
    /// and an unsigned type a signed type wide enough for both.
    pub fn combine(a: IntTy, b: IntTy) -> IntTy {
        if a.signed == b.signed {
            return if a.bits >= b.bits { a } else { b };
        }
        let (s, u) = if a.signed { (a, b) } else { (b, a) };
        if s.bits > u.bits {
            s
        } else {
            IntTy {
                bits: u.bits.saturating_mul(2).min(128),
                signed: true,
            }
        }
    }

    /// The smallest of INTEGER, BIGINT and HUGEINT that holds `v` (a DuckDB integer literal).
    pub fn literal(v: i128) -> IntTy {
        if IntTy::I32.fits(v) {
            IntTy::I32
        } else if IntTy::I64.fits(v) {
            IntTy::I64
        } else {
            IntTy::I128
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) enum Val {
    #[default]
    Null,
    /// An integer, its type, and whether it is a literal (DuckDB gives an integer literal the
    /// type of the other operand when it fits).
    Int(i128, IntTy, bool),
    /// SQLite REAL, DuckDB DOUBLE.
    Real(f64),
    /// DuckDB FLOAT.
    Float(f32),
    /// DuckDB DECIMAL: the unscaled value and the scale.
    Dec(i128, u8),
    Text(Rc<str>),
    Blob(Rc<[u8]>),
    Bool(bool),
    /// Days since 1970-01-01.
    Date(i32),
    /// Microseconds since midnight.
    Time(i64),
    /// Microseconds since 1970-01-01 00:00.
    Ts(i64),
    TsTz(i64),
    /// DuckDB INTERVAL: months, days and microseconds.
    Interval([i64; 3]),
    /// A value the evaluator passes through but does not compute with (DuckDB's nested values,
    /// UUIDs, ENUMs, TIMESTAMP_NS, unreadable cells), as its M value.
    Other(Value, &'static str),
}

pub(crate) fn int64(i: i64) -> Val {
    Val::Int(i128::from(i), IntTy::I64, false)
}

impl Val {
    pub fn is_null(&self) -> bool {
        matches!(self, Val::Null)
    }

    /// The type's name, for an error.
    pub fn type_name(&self, d: Dialect) -> &'static str {
        match (self, d) {
            (Val::Null, _) => "NULL",
            (Val::Int(..), Dialect::Sqlite) => "INTEGER",
            (Val::Int(_, t, _), Dialect::Duckdb) => t.name(),
            (Val::Real(_), Dialect::Sqlite) => "REAL",
            (Val::Real(_), Dialect::Duckdb) => "DOUBLE",
            (Val::Float(_), _) => "FLOAT",
            (Val::Dec(..), _) => "DECIMAL",
            (Val::Text(_), Dialect::Sqlite) => "TEXT",
            (Val::Text(_), Dialect::Duckdb) => "VARCHAR",
            (Val::Blob(_), _) => "BLOB",
            (Val::Bool(_), _) => "BOOLEAN",
            (Val::Date(_), _) => "DATE",
            (Val::Time(_), _) => "TIME",
            (Val::Ts(_), _) => "TIMESTAMP",
            (Val::TsTz(_), _) => "TIMESTAMP WITH TIME ZONE",
            (Val::Interval(_), _) => "INTERVAL",
            (Val::Other(_, n), _) => n,
        }
    }
}

pub(crate) fn pow10(n: u32) -> Option<i128> {
    10i128.checked_pow(n)
}

/// DuckDB's largest DECIMAL magnitude, 10^38 - 1.
const DEC_MAX: i128 = 99_999_999_999_999_999_999_999_999_999_999_999_999;

fn dec_checked(v: Option<i128>, what: &str) -> VRes<i128> {
    match v {
        Some(v) if (-DEC_MAX..=DEC_MAX).contains(&v) => Ok(v),
        _ => Err(format!("Overflow in {what} of DECIMAL values.")),
    }
}

/// A decimal's unscaled value at a larger scale.
fn rescale(v: i128, from: u8, to: u8) -> Option<i128> {
    v.checked_mul(pow10(u32::from(to.checked_sub(from)?))?)
}

/// A decimal rounded half away from zero to a smaller scale.
fn round_dec(v: i128, from: u8, to: u8) -> Option<i128> {
    let k = pow10(u32::from(from.checked_sub(to)?))?;
    let q = v / k;
    let r = v % k;
    if r.checked_abs()?.checked_mul(2)? >= k {
        q.checked_add(v.signum())
    } else {
        Some(q)
    }
}

fn dec_f64(v: i128, s: u8) -> f64 {
    v as f64 / 10f64.powi(i32::from(s))
}

/// An exact comparison of an integer and a double (NaN after every number, as DuckDB orders it).
fn cmp_int_f64(i: i128, f: f64) -> Ordering {
    if f.is_nan() {
        return Ordering::Less;
    }
    if f >= 1.7e38 {
        return Ordering::Less;
    }
    if f <= -1.7e38 {
        return Ordering::Greater;
    }
    let t = f.trunc();
    match i.cmp(&(t as i128)) {
        Ordering::Equal => 0.0f64.partial_cmp(&(f - t)).unwrap_or(Ordering::Equal),
        o => o,
    }
}

fn cmp_f64(a: f64, b: f64) -> Ordering {
    match (a.is_nan(), b.is_nan()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        _ => a.partial_cmp(&b).unwrap_or(Ordering::Equal),
    }
}

/// A number's exact comparison: integers, decimals and doubles together.
fn cmp_num(a: &Val, b: &Val) -> Option<Ordering> {
    use Val::*;
    Some(match (a, b) {
        (Int(x, ..), Int(y, ..)) => x.cmp(y),
        (Int(x, ..), Real(y)) => cmp_int_f64(*x, *y),
        (Real(x), Int(y, ..)) => cmp_int_f64(*y, *x).reverse(),
        (Int(x, ..), Float(y)) => cmp_int_f64(*x, f64::from(*y)),
        (Float(x), Int(y, ..)) => cmp_int_f64(*y, f64::from(*x)).reverse(),
        (Real(x), Real(y)) => cmp_f64(*x, *y),
        (Real(x), Float(y)) => cmp_f64(*x, f64::from(*y)),
        (Float(x), Real(y)) => cmp_f64(f64::from(*x), *y),
        (Float(x), Float(y)) => cmp_f64(f64::from(*x), f64::from(*y)),
        (Dec(x, s), Dec(y, t)) => {
            let m = (*s).max(*t);
            match (rescale(*x, *s, m), rescale(*y, *t, m)) {
                (Some(x), Some(y)) => x.cmp(&y),
                _ => cmp_f64(dec_f64(*x, *s), dec_f64(*y, *t)),
            }
        }
        (Int(x, ..), Dec(..)) => cmp_num(&Dec(*x, 0), b)?,
        (Dec(..), Int(y, ..)) => cmp_num(a, &Dec(*y, 0))?,
        (Dec(x, s), Real(y)) => cmp_f64(dec_f64(*x, *s), *y),
        (Real(x), Dec(y, t)) => cmp_f64(*x, dec_f64(*y, *t)),
        (Dec(x, s), Float(y)) => cmp_f64(dec_f64(*x, *s), f64::from(*y)),
        (Float(x), Dec(y, t)) => cmp_f64(f64::from(*x), dec_f64(*y, *t)),
        _ => return None,
    })
}

/// SQLite's storage-class order: NULL, numbers, text, blobs.
fn sqlite_rank(v: &Val) -> u8 {
    match v {
        Val::Null => 0,
        Val::Int(..) | Val::Real(_) => 1,
        Val::Text(_) => 2,
        _ => 3,
    }
}

/// The order of two non-NULL values in `d`: SQLite orders storage classes, numbers by value,
/// text and blobs bytewise (the BINARY collation); DuckDB orders values of one type (numbers of
/// different types by value, text bytewise, NaN last). `None` when DuckDB cannot compare them.
pub(crate) fn compare(a: &Val, b: &Val, d: Dialect) -> VRes<Ordering> {
    if let Some(o) = cmp_num(a, b) {
        return Ok(o);
    }
    use Val::*;
    let o = match (a, b) {
        (Text(x), Text(y)) => x.as_bytes().cmp(y.as_bytes()),
        (Blob(x), Blob(y)) => x.cmp(y),
        (Bool(x), Bool(y)) => x.cmp(y),
        (Date(x), Date(y)) => x.cmp(y),
        (Interval(x), Interval(y)) => interval_order(*x).cmp(&interval_order(*y)),
        (Time(x), Time(y)) | (Ts(x), Ts(y)) | (TsTz(x), TsTz(y)) => x.cmp(y),
        _ if d == Dialect::Sqlite && !matches!(a, Other(..)) && !matches!(b, Other(..)) => {
            sqlite_rank(a).cmp(&sqlite_rank(b))
        }
        _ => {
            return Err(format!(
                "BIcraft's SQL subset does not compare {} with {} values.",
                a.type_name(d),
                b.type_name(d)
            ));
        }
    };
    Ok(o)
}

/// An INTERVAL as DuckDB orders it: 24 hours carried into a day, then 30 days into a month, each
/// toward zero.
fn interval_order([months, days, us]: [i64; 3]) -> [i64; 3] {
    let day = 86_400_000_000;
    let days = days + us / day;
    [months + days / 30, days % 30, us % day]
}

/// A key equal for values that compare equal (DISTINCT, GROUP BY).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    Null,
    Int(i128),
    Real(u64),
    Dec(i128, u8),
    Text(Rc<str>),
    Blob(Rc<[u8]>),
    Bool(bool),
    Time(u8, i64),
    Interval([i64; 3]),
}

/// The kind of a value as comparisons tell them apart, as a bit.
pub(crate) fn compare_class(v: &Val) -> u16 {
    match v {
        Val::Null => 0,
        Val::Int(..) => 1,
        Val::Dec(..) => 1 << 1,
        Val::Real(_) | Val::Float(_) => 1 << 2,
        Val::Text(_) => 1 << 3,
        Val::Blob(_) => 1 << 4,
        Val::Bool(_) => 1 << 5,
        Val::Date(_) => 1 << 6,
        Val::Time(_) => 1 << 7,
        Val::Ts(_) => 1 << 8,
        Val::TsTz(_) => 1 << 9,
        Val::Interval(_) => 1 << 10,
        Val::Other(..) => 1 << 11,
    }
}

/// Whether values of these kinds ([`compare_class`]) compare equal exactly when their keys are ([`key`]), without an
/// error: DuckDB compares values of one kind, and numbers; a decimal and a real are compared as reals.
pub(crate) fn equal_by_key(classes: u16, d: Dialect) -> bool {
    const NUMBERS: u16 = 0b111;
    let has = |bit: u16| classes & bit != 0;
    let one_kind = classes.count_ones() <= 1 || classes & !NUMBERS == 0;
    !has(1 << 11) && !(has(1 << 1) && has(1 << 2)) && (d == Dialect::Sqlite || one_kind)
}

pub(crate) fn key(v: &Val, d: Dialect) -> VRes<Key> {
    let real = |f: f64| {
        if f.is_nan() {
            Key::Real(f64::NAN.to_bits())
        } else if f.fract() == 0.0 && f.abs() < 1.0e38 {
            Key::Int(f as i128)
        } else {
            Key::Real(f.to_bits())
        }
    };
    Ok(match v {
        Val::Null => Key::Null,
        Val::Int(i, ..) => Key::Int(*i),
        Val::Real(f) => real(*f),
        Val::Float(f) => real(f64::from(*f)),
        Val::Dec(x, s) => {
            let (mut x, mut s) = (*x, *s);
            while s > 0 && x % 10 == 0 {
                x /= 10;
                s -= 1;
            }
            if s == 0 { Key::Int(x) } else { Key::Dec(x, s) }
        }
        Val::Text(t) => Key::Text(Rc::clone(t)),
        Val::Blob(b) => Key::Blob(Rc::clone(b)),
        Val::Bool(b) => Key::Bool(*b),
        Val::Date(x) => Key::Time(0, i64::from(*x)),
        Val::Time(x) => Key::Time(1, *x),
        Val::Ts(x) => Key::Time(2, *x),
        Val::TsTz(x) => Key::Time(3, *x),
        Val::Interval(x) => Key::Interval(interval_order(*x)),
        Val::Other(_, n) => {
            return Err(format!(
                "BIcraft's SQL subset does not group or compare {n} values ({} dialect).",
                d.name()
            ));
        }
    })
}

// ---------------------------------------------------------------------------------------------
// SQLite

/// SQLite's leading-number reading of text: the longest prefix (after leading spaces) that is a
/// number, as an INTEGER when it has no point or exponent and fits, else a REAL; 0 when there is
/// none. The flag says whether the whole text (trailing spaces allowed) was the number.
pub(crate) fn sqlite_prefix(s: &str) -> (Val, bool) {
    let b = s.as_bytes();
    let mut i = 0;
    while b.get(i).is_some_and(|c| c.is_ascii_whitespace()) {
        i += 1;
    }
    let start = i;
    if matches!(b.get(i), Some(b'+' | b'-')) {
        i += 1;
    }
    let digits_start = i;
    while b.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    let mut int_digits = i - digits_start;
    let mut real = false;
    if b.get(i) == Some(&b'.') {
        let j = i + 1;
        let mut k = j;
        while b.get(k).is_some_and(u8::is_ascii_digit) {
            k += 1;
        }
        if int_digits > 0 || k > j {
            int_digits += k - j;
            real = true;
            i = k;
        }
    }
    if int_digits == 0 {
        return (int64(0), false);
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(b.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        if b.get(j).is_some_and(u8::is_ascii_digit) {
            while b.get(j).is_some_and(u8::is_ascii_digit) {
                j += 1;
            }
            real = true;
            i = j;
        }
    }
    let text = s.get(start..i).unwrap_or_default();
    let whole = b.get(i..).is_some_and(|r| r.iter().all(u8::is_ascii_whitespace));
    if !real && let Ok(v) = text.parse::<i64>() {
        return (int64(v), whole);
    }
    (Val::Real(text.parse::<f64>().unwrap_or(0.0)), whole)
}

/// A value as a number for SQLite arithmetic: text read by its leading number.
fn sqlite_number(v: &Val) -> VRes<Val> {
    match v {
        Val::Int(..) | Val::Real(_) | Val::Null => Ok(v.clone()),
        Val::Text(t) => Ok(sqlite_prefix(t).0),
        // a number's characters are ASCII, so bytes that are not UTF-8 end the number
        Val::Blob(b) => Ok(sqlite_prefix(&String::from_utf8_lossy(b)).0),
        other => Err(format!(
            "BIcraft's SQL subset does not compute with {} values.",
            other.type_name(Dialect::Sqlite)
        )),
    }
}

/// SQLite's truth of a value: a number other than zero; text by its leading number.
pub(crate) fn sqlite_truth(v: &Val) -> VRes<Option<bool>> {
    Ok(match sqlite_number(v)? {
        Val::Null => None,
        Val::Int(i, ..) => Some(i != 0),
        Val::Real(f) => Some(f != 0.0),
        _ => None,
    })
}

/// SQLite's text of a value (`||`, `LIKE`, string functions): integers in decimal; a REAL's
/// text, which SQLite prints with its own rules, is refused.
pub(crate) fn sqlite_text(v: &Val) -> VRes<Option<Rc<str>>> {
    match v {
        Val::Null => Ok(None),
        Val::Text(t) => Ok(Some(Rc::clone(t))),
        Val::Int(i, ..) => Ok(Some(Rc::from(i.to_string()))),
        Val::Real(_) => Err("BIcraft's SQL subset does not turn a REAL value into text.".into()),
        other => Err(format!(
            "BIcraft's SQL subset does not turn {} values into text.",
            other.type_name(Dialect::Sqlite)
        )),
    }
}

/// SQLite's numeric affinity applied to a value (comparisons with a numeric column): text that
/// is a whole number becomes that number.
pub(crate) fn sqlite_numeric_affinity(v: Val) -> Val {
    match &v {
        Val::Text(t) => match sqlite_prefix(t) {
            (n, true) if !t.trim().is_empty() => n,
            _ => v,
        },
        _ => v,
    }
}

/// SQLite's text affinity applied to a value: a number becomes its text.
pub(crate) fn sqlite_text_affinity(v: Val) -> VRes<Val> {
    match &v {
        Val::Int(..) | Val::Real(_) => Ok(sqlite_text(&v)?.map_or(Val::Null, Val::Text)),
        _ => Ok(v),
    }
}

/// SQLite's affinity of a column (by its letter, [`sqlite_affinity`]) applied to a value stored in
/// it, or computed for it: a text that is a number becomes it in a numeric column, a whole REAL an
/// integer in an INTEGER or NUMERIC one, an integer a REAL in a REAL one, a number its text in a
/// TEXT one.
pub(crate) fn sqlite_column_affinity(v: Val, letter: char) -> VRes<Val> {
    let v = match letter {
        't' => return sqlite_text_affinity(v),
        'i' | 'n' | 'r' => sqlite_numeric_affinity(v),
        _ => return Ok(v),
    };
    Ok(match (letter, v) {
        ('r', Val::Int(i, ..)) => Val::Real(i as f64),
        ('i' | 'n', Val::Real(x)) if x.trunc() == x && x.abs() < 9_007_199_254_740_992.0 => int64(x as i64),
        (_, v) => v,
    })
}

fn sqlite_arith(op: Op, a: &Val, b: &Val) -> VRes<Val> {
    let (a, b) = (sqlite_number(a)?, sqlite_number(b)?);
    if a.is_null() || b.is_null() {
        return Ok(Val::Null);
    }
    let f = |v: &Val| match v {
        Val::Int(i, ..) => *i as f64,
        Val::Real(x) => *x,
        _ => 0.0,
    };
    if let (Val::Int(x, ..), Val::Int(y, ..)) = (&a, &b) {
        let (x, y) = (
            i64::try_from(*x).unwrap_or_default(),
            i64::try_from(*y).unwrap_or_default(),
        );
        let r = match op {
            Op::Add => x.checked_add(y),
            Op::Sub => x.checked_sub(y),
            Op::Mul => x.checked_mul(y),
            Op::Div if y == 0 => return Ok(Val::Null),
            Op::Div => x.checked_div(y),
            Op::Mod if y == 0 => return Ok(Val::Null),
            Op::Mod => Some(x.checked_rem(y).unwrap_or(0)),
            Op::IntDiv => None,
        };
        return match r {
            Some(r) => Ok(int64(r)),
            // an integer overflow gives a REAL
            None => sqlite_real(op, x as f64, y as f64, x, y),
        };
    }
    let (x, y) = (f(&a), f(&b));
    let (ix, iy) = (x as i64, y as i64);
    sqlite_real(op, x, y, ix, iy)
}

fn sqlite_real(op: Op, x: f64, y: f64, ix: i64, iy: i64) -> VRes<Val> {
    let r = match op {
        Op::Add => x + y,
        Op::Sub => x - y,
        Op::Mul => x * y,
        Op::Div if y == 0.0 => return Ok(Val::Null),
        Op::Div => x / y,
        // `%` works on the operands' integer parts, the result a REAL
        Op::Mod => {
            let iy = if iy == -1 { 1 } else { iy };
            if iy == 0 {
                return Ok(Val::Null);
            }
            (ix % iy) as f64
        }
        Op::IntDiv => return Err("BIcraft's SQL subset does not run `//` in SQLite.".into()),
    };
    Ok(if r.is_nan() { Val::Null } else { Val::Real(r) })
}

fn sqlite_affinity_of(type_name: &str) -> char {
    let t = type_name.to_ascii_uppercase();
    if t.contains("INT") {
        'i'
    } else if t.contains("CHAR") || t.contains("CLOB") || t.contains("TEXT") {
        't'
    } else if t.contains("BLOB") || t.is_empty() {
        'b'
    } else if t.contains("REAL") || t.contains("FLOA") || t.contains("DOUB") {
        'r'
    } else {
        'n'
    }
}

/// SQLite's affinity of a declared or cast type name: `i`nteger, `t`ext, `b`lob (none),
/// `r`eal, `n`umeric.
pub(crate) fn sqlite_affinity(type_name: &str) -> char {
    sqlite_affinity_of(type_name)
}

fn real_to_int_saturating(f: f64) -> i64 {
    if f.is_nan() {
        0
    } else if f >= 9.223_372_036_854_776e18 {
        i64::MAX
    } else if f <= -9.223_372_036_854_776e18 {
        i64::MIN
    } else {
        f as i64
    }
}

/// SQLite's integer prefix of text: digits after leading spaces and a sign, the largest value
/// when it does not fit.
fn sqlite_int_prefix(s: &str) -> i64 {
    let t = s.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let (neg, digits) = match t.as_bytes().first() {
        Some(b'-') => (true, t.get(1..).unwrap_or_default()),
        Some(b'+') => (false, t.get(1..).unwrap_or_default()),
        _ => (false, t),
    };
    let mut v: i128 = 0;
    for c in digits.bytes() {
        if !c.is_ascii_digit() {
            break;
        }
        v = (v * 10 + i128::from(c - b'0')).min(i128::from(u64::MAX));
    }
    let v = if neg { -v } else { v };
    i64::try_from(v).unwrap_or(if neg { i64::MIN } else { i64::MAX })
}

fn sqlite_cast(v: &Val, ty: &str) -> VRes<Val> {
    if v.is_null() {
        return Ok(Val::Null);
    }
    let as_text = |v: &Val| -> VRes<Rc<str>> {
        match v {
            Val::Blob(b) => match std::str::from_utf8(b) {
                Ok(s) => Ok(Rc::from(s)),
                Err(_) => Err("BIcraft's SQL subset does not cast a BLOB that is not UTF-8 text.".into()),
            },
            _ => Ok(sqlite_text(v)?.unwrap_or_else(|| Rc::from(""))),
        }
    };
    // a number's characters are ASCII, so bytes that are not UTF-8 end the number
    let as_number_text = |v: &Val| -> VRes<Rc<str>> {
        match v {
            Val::Blob(b) => Ok(Rc::from(String::from_utf8_lossy(b))),
            _ => as_text(v),
        }
    };
    Ok(match sqlite_affinity_of(ty) {
        'i' => match v {
            Val::Int(..) => v.clone(),
            Val::Real(f) => int64(real_to_int_saturating(*f)),
            _ => int64(sqlite_int_prefix(&as_number_text(v)?)),
        },
        'r' => match v {
            Val::Int(i, ..) => Val::Real(*i as f64),
            Val::Real(_) => v.clone(),
            _ => match sqlite_prefix(&as_number_text(v)?).0 {
                Val::Int(i, ..) => Val::Real(i as f64),
                other => other,
            },
        },
        't' => Val::Text(as_text(v)?),
        'b' => match v {
            Val::Blob(_) => v.clone(),
            _ => Val::Blob(Rc::from(as_text(v)?.as_bytes())),
        },
        _ => match v {
            // a number stays as it is, a whole REAL too
            Val::Int(..) | Val::Real(_) => v.clone(),
            _ => match sqlite_prefix(&as_number_text(v)?).0 {
                Val::Real(f) if f.fract() == 0.0 && f.abs() < 9.2e18 => int64(f as i64),
                other => other,
            },
        },
    })
}

// ---------------------------------------------------------------------------------------------
// DuckDB

/// The operations of `+ - * / // %`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    Add,
    Sub,
    Mul,
    Div,
    IntDiv,
    Mod,
}

impl Op {
    fn word(self) -> &'static str {
        match self {
            Op::Add => "addition",
            Op::Sub => "subtraction",
            Op::Mul => "multiplication",
            Op::Div | Op::IntDiv => "division",
            Op::Mod => "modulo",
        }
    }
}

fn duck_arith(op: Op, a: &Val, b: &Val) -> VRes<Val> {
    use Val::*;
    if a.is_null() || b.is_null() {
        return Ok(Null);
    }
    let unsupported = || {
        Err(format!(
            "BIcraft's SQL subset does not compute {} {} {} in DuckDB.",
            a.type_name(Dialect::Duckdb),
            match op {
                Op::Add => "+",
                Op::Sub => "-",
                Op::Mul => "*",
                Op::Div => "/",
                Op::IntDiv => "//",
                Op::Mod => "%",
            },
            b.type_name(Dialect::Duckdb)
        ))
    };
    match (a, b) {
        (Int(x, s, la), Int(y, t, lb)) => {
            let ty = match (la, lb) {
                (true, false) if t.fits(*x) => *t,
                (false, true) if s.fits(*y) => *s,
                _ => IntTy::combine(*s, *t),
            };
            if !ty.signed && ty.bits == 128 {
                return unsupported();
            }
            let r = match op {
                Op::Div => return Ok(Real(*x as f64 / *y as f64)),
                Op::IntDiv | Op::Mod if *y == 0 => return Ok(Null),
                Op::Add => x.checked_add(*y),
                Op::Sub => x.checked_sub(*y),
                Op::Mul => x.checked_mul(*y),
                Op::IntDiv => x.checked_div(*y),
                Op::Mod => x.checked_rem(*y),
            };
            match r {
                Some(r) if ty.fits(r) => Ok(Int(r, ty, false)),
                _ => Err(format!("Overflow in {} of {} values.", op.word(), ty.name())),
            }
        }
        (Int(x, ..), Dec(..)) => duck_arith(op, &Dec(*x, 0), b),
        (Dec(..), Int(y, ..)) => duck_arith(op, a, &Dec(*y, 0)),
        (Dec(x, s), Dec(y, t)) => match op {
            Op::Div => Ok(Real(dec_f64(*x, *s) / dec_f64(*y, *t))),
            Op::IntDiv => unsupported(),
            Op::Mul => {
                let scale = s.checked_add(*t).filter(|&k| k <= 38);
                let Some(scale) = scale else {
                    return Err("Overflow in multiplication of DECIMAL values.".into());
                };
                Ok(Dec(dec_checked(x.checked_mul(*y), op.word())?, scale))
            }
            _ => {
                let m = (*s).max(*t);
                let (x, y) = match (rescale(*x, *s, m), rescale(*y, *t, m)) {
                    (Some(x), Some(y)) => (x, y),
                    _ => return Err(format!("Overflow in {} of DECIMAL values.", op.word())),
                };
                let r = match op {
                    Op::Add => x.checked_add(y),
                    Op::Sub => x.checked_sub(y),
                    _ if y == 0 => return Ok(Null),
                    _ => x.checked_rem(y),
                };
                Ok(Dec(dec_checked(r, op.word())?, m))
            }
        },
        (Real(_) | Int(..) | Dec(..), Real(_) | Int(..) | Dec(..)) => {
            let f = |v: &Val| match v {
                Int(i, ..) => *i as f64,
                Dec(x, s) => dec_f64(*x, *s),
                Real(f) => *f,
                _ => 0.0,
            };
            let (x, y) = (f(a), f(b));
            Ok(Real(match op {
                Op::Add => x + y,
                Op::Sub => x - y,
                Op::Mul => x * y,
                Op::Div => x / y,
                Op::Mod => x % y,
                Op::IntDiv => return unsupported(),
            }))
        }
        _ => unsupported(),
    }
}

/// `a op b` in `d`.
pub(crate) fn arith(op: Op, a: &Val, b: &Val, d: Dialect) -> VRes<Val> {
    match d {
        Dialect::Sqlite => sqlite_arith(op, a, b),
        Dialect::Duckdb => duck_arith(op, a, b),
    }
}

/// Unary minus.
pub(crate) fn negate(v: &Val, d: Dialect) -> VRes<Val> {
    match (v, d) {
        (Val::Null, _) => Ok(Val::Null),
        (Val::Int(i, t, lit), Dialect::Duckdb) => match i.checked_neg() {
            Some(n) if t.fits(n) => Ok(Val::Int(n, *t, *lit)),
            Some(n) if *lit => Ok(Val::Int(n, IntTy::literal(n), true)),
            _ => Err(format!("Overflow in negation of {} values.", t.name())),
        },
        (Val::Real(f), _) => Ok(Val::Real(-f)),
        (Val::Dec(x, s), Dialect::Duckdb) => Ok(Val::Dec(-x, *s)),
        (Val::Interval(_), Dialect::Duckdb) => {
            super::funcs::duck_calendar(super::funcs::Calendar::Spans(true), &Val::Interval([0; 3]), v)
        }
        (_, Dialect::Sqlite) => sqlite_arith(Op::Sub, &int64(0), v),
        _ => Err(format!(
            "BIcraft's SQL subset does not negate {} values.",
            v.type_name(d)
        )),
    }
}

/// DuckDB's text of a value (`||`, `CAST(… AS VARCHAR)`).
pub(crate) fn duck_text(v: &Val) -> VRes<Option<Rc<str>>> {
    Ok(Some(match v {
        Val::Null => return Ok(None),
        Val::Text(t) => Rc::clone(t),
        Val::Int(i, ..) => Rc::from(i.to_string()),
        Val::Bool(b) => Rc::from(if *b { "true" } else { "false" }),
        Val::Dec(x, s) => Rc::from(dec_text(*x, *s)),
        Val::Date(d) => match date_text(*d) {
            Some(t) => Rc::from(t),
            None => return Err("BIcraft's SQL subset does not print this DATE.".into()),
        },
        Val::Time(us) => Rc::from(clock_text(*us)),
        Val::Ts(us) => {
            let day = i32::try_from(us.div_euclid(86_400_000_000)).ok();
            match day.and_then(date_text) {
                Some(d) => Rc::from(format!("{d} {}", clock_text(us.rem_euclid(86_400_000_000)))),
                None => return Err("BIcraft's SQL subset does not print this TIMESTAMP.".into()),
            }
        }
        Val::Interval(x) => Rc::from(interval_shown(*x)),
        Val::Other(Value::Text(t), _) => Rc::clone(t),
        other => {
            return Err(format!(
                "BIcraft's SQL subset does not turn {} values into text.",
                other.type_name(Dialect::Duckdb)
            ));
        }
    }))
}

/// Microseconds as `HH:MM:SS[.ffffff]`, zeros at the end of the fraction left out.
fn clock_text(us: i64) -> String {
    let n = us.unsigned_abs();
    let (s, fraction) = (n / 1_000_000, n % 1_000_000);
    let sign = if us < 0 { "-" } else { "" };
    let mut out = format!("{sign}{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
    if fraction != 0 {
        out.push_str(format!(".{fraction:06}").trim_end_matches('0'));
    }
    out
}

/// An INTERVAL as DuckDB prints it: `1 year 2 months 3 days 04:05:06`.
fn interval_shown([months, days, us]: [i64; 3]) -> String {
    let mut parts = Vec::new();
    for (n, unit) in [(months / 12, "year"), (months % 12, "month"), (days, "day")] {
        if n != 0 {
            let s = if n.unsigned_abs() == 1 { "" } else { "s" };
            parts.push(format!("{n} {unit}{s}"));
        }
    }
    if us != 0 || parts.is_empty() {
        parts.push(clock_text(us));
    }
    parts.join(" ")
}

fn dec_text(x: i128, s: u8) -> String {
    let digits = x.unsigned_abs().to_string();
    let s = usize::from(s);
    let sign = if x < 0 { "-" } else { "" };
    if s == 0 {
        return format!("{sign}{digits}");
    }
    let padded = format!("{digits:0>width$}", width = s + 1);
    let cut = padded.len() - s;
    format!(
        "{sign}{}.{}",
        padded.get(..cut).unwrap_or_default(),
        padded.get(cut..).unwrap_or_default()
    )
}

fn date_text(d: i32) -> Option<String> {
    let (y, m, dd) = bicraft_locale::calendar::civil_from_days(i64::from(d));
    (1..=9999).contains(&y).then(|| format!("{y:04}-{m:02}-{dd:02}"))
}

/// A `YYYY-MM-DD` date as days since 1970.
pub(crate) fn parse_date(s: &str) -> Option<i32> {
    let b = s.as_bytes();
    if b.len() != 10 || b.get(4) != Some(&b'-') || b.get(7) != Some(&b'-') {
        return None;
    }
    let num = |a: usize, z: usize| {
        s.get(a..z)
            .filter(|t| t.bytes().all(|c| c.is_ascii_digit()))?
            .parse::<i64>()
            .ok()
    };
    let (y, m, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    if !(1..=12).contains(&m) || !(1..=bicraft_locale::calendar::days_in_month(y, m)).contains(&d) {
        return None;
    }
    i32::try_from(bicraft_locale::calendar::days_from_civil(y, m, d)).ok()
}

/// A `YYYY-MM-DD[ HH:MM:SS[.ffffff]]` timestamp as microseconds since 1970.
pub(crate) fn parse_timestamp(s: &str) -> Option<i64> {
    let days = i64::from(parse_date(s.get(..10)?)?);
    let rest = s.get(10..)?;
    let micros = if rest.is_empty() {
        0
    } else {
        parse_clock(rest.strip_prefix(' ').or_else(|| rest.strip_prefix('T'))?)?
    };
    days.checked_mul(86_400_000_000)?.checked_add(micros)
}

/// `HH:MM[:SS[.ffffff]]` as microseconds since midnight.
fn parse_clock(t: &str) -> Option<i64> {
    let (hms, frac) = match t.split_once('.') {
        Some((a, f)) => (a, f),
        None => (t, ""),
    };
    let p: Vec<&str> = hms.split(':').collect();
    let (h, m, sec) = match p.as_slice() {
        [h, m, sec] => (h, m, *sec),
        [h, m] if hms.len() == t.len() => (h, m, "00"),
        _ => return None,
    };
    let n = |x: &str| {
        (x.len() == 2 && x.bytes().all(|c| c.is_ascii_digit()))
            .then(|| x.parse::<i64>().ok())
            .flatten()
    };
    let (h, m, sec) = (n(h)?, n(m)?, n(sec)?);
    if h > 23 || m > 59 || sec > 59 || frac.len() > 6 || !frac.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let f = if frac.is_empty() {
        0
    } else {
        format!("{frac:0<6}").parse::<i64>().ok()?
    };
    Some(((h * 60 + m) * 60 + sec) * 1_000_000 + f)
}

/// An exact decimal from text (`-12.50`): the unscaled value and the scale.
pub(crate) fn parse_decimal(s: &str) -> Option<(i128, u8)> {
    let t = s.trim();
    let (neg, t) = match t.as_bytes().first() {
        Some(b'-') => (true, t.get(1..)?),
        Some(b'+') => (false, t.get(1..)?),
        _ => (false, t),
    };
    let (int, frac) = t.split_once('.').unwrap_or((t, ""));
    if int.is_empty() && frac.is_empty() || !int.bytes().chain(frac.bytes()).all(|c| c.is_ascii_digit()) {
        return None;
    }
    let digits = format!("{int}{frac}");
    if digits.trim_start_matches('0').len() > 38 {
        return None;
    }
    let v = if digits.is_empty() {
        0
    } else {
        digits.parse::<i128>().ok()?
    };
    Some((
        if neg { -v } else { v },
        u8::try_from(frac.len()).ok().filter(|&s| s <= 38)?,
    ))
}

/// A DuckDB cast target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum DuckTy {
    Int(IntTy),
    Double,
    Text,
    Bool,
    Dec(u8, u8),
    Date,
    Time,
    Ts,
    Interval,
}

pub(crate) fn duck_type(name: &str, args: &[u32]) -> Option<DuckTy> {
    Some(match name {
        "TINYINT" | "INT1" => DuckTy::Int(IntTy::I8),
        "SMALLINT" | "INT2" | "SHORT" => DuckTy::Int(IntTy::I16),
        "INTEGER" | "INT" | "INT4" | "SIGNED" => DuckTy::Int(IntTy::I32),
        "BIGINT" | "INT8" | "LONG" => DuckTy::Int(IntTy::I64),
        "HUGEINT" | "INT128" => DuckTy::Int(IntTy::I128),
        "DOUBLE" | "FLOAT8" | "DOUBLE PRECISION" => DuckTy::Double,
        "VARCHAR" | "TEXT" | "STRING" | "CHAR" | "BPCHAR" | "NVARCHAR" => DuckTy::Text,
        "BOOLEAN" | "BOOL" | "LOGICAL" => DuckTy::Bool,
        "DATE" => DuckTy::Date,
        "TIME" if args.is_empty() => DuckTy::Time,
        "TIMESTAMP" | "DATETIME" if args.is_empty() => DuckTy::Ts,
        "INTERVAL" => DuckTy::Interval,
        "DECIMAL" | "NUMERIC" | "DEC" => {
            let (p, s) = match args {
                [] => (18, 3),
                [p] => (*p, 0),
                [p, s] => (*p, *s),
                _ => return None,
            };
            if !(1..=38).contains(&p) || s > p {
                return None;
            }
            DuckTy::Dec(u8::try_from(p).ok()?, u8::try_from(s).ok()?)
        }
        _ => return None,
    })
}

fn duck_cast(v: &Val, ty: DuckTy) -> VRes<Val> {
    use Val::*;
    if v.is_null() {
        return Ok(Null);
    }
    let fail = |what: &str| -> VRes<Val> {
        Err(match v {
            Text(t) => format!("Could not convert string '{t}' to {what}."),
            _ => format!(
                "BIcraft's SQL subset does not cast {} values to {what}.",
                v.type_name(Dialect::Duckdb)
            ),
        })
    };
    match ty {
        DuckTy::Int(t) => {
            let n = match v {
                Int(i, ..) => Some(*i),
                Bool(b) => Some(i128::from(*b)),
                Dec(x, s) => round_dec(*x, *s, 0),
                Real(f) if f.is_finite() && f.abs() < 1.7e38 => Some(f.round_ties_even() as i128),
                Float(f) if f.is_finite() => Some(f64::from(*f).round_ties_even() as i128),
                Text(s) => match s.trim().parse::<i128>() {
                    Ok(n) => Some(n),
                    Err(_) => return fail(t.name()),
                },
                _ => return fail(t.name()),
            };
            match n {
                Some(n) if t.fits(n) => Ok(Int(n, t, false)),
                _ => Err(format!("A value is out of range for {}.", t.name())),
            }
        }
        DuckTy::Double => Ok(Real(match v {
            Int(i, ..) => *i as f64,
            Real(f) => *f,
            Float(f) => f64::from(*f),
            Dec(x, s) => dec_f64(*x, *s),
            Bool(b) => f64::from(u8::from(*b)),
            Text(s) => match s.trim().parse::<f64>() {
                Ok(f) => f,
                Err(_) => return fail("DOUBLE"),
            },
            _ => return fail("DOUBLE"),
        })),
        DuckTy::Text => Ok(duck_text(v)?.map_or(Null, Text)),
        DuckTy::Bool => Ok(Bool(match v {
            Bool(b) => *b,
            Int(i, ..) => *i != 0,
            Text(s) => match s.trim().to_ascii_lowercase().as_str() {
                "true" | "t" | "yes" | "y" => true,
                "false" | "f" | "no" | "n" => false,
                _ => return fail("BOOLEAN"),
            },
            _ => return fail("BOOLEAN"),
        })),
        DuckTy::Dec(p, s) => {
            let x = match v {
                Int(i, ..) => rescale(*i, 0, s),
                Dec(x, t) if *t <= s => rescale(*x, *t, s),
                Dec(x, t) => round_dec(*x, *t, s),
                Real(f) => {
                    let scaled = f * 10f64.powi(i32::from(s));
                    (scaled.is_finite() && scaled.abs() < 1e38).then(|| scaled.round() as i128)
                }
                Text(t) => match parse_decimal(t) {
                    Some((x, t)) if t <= s => rescale(x, t, s),
                    Some((x, t)) => round_dec(x, t, s),
                    None => return fail("DECIMAL"),
                },
                _ => return fail("DECIMAL"),
            };
            let limit = pow10(u32::from(p)).unwrap_or(i128::MAX);
            match x {
                Some(x) if x.unsigned_abs() < limit.unsigned_abs() => Ok(Dec(x, s)),
                _ => Err(format!("A value is out of range for DECIMAL({p},{s}).")),
            }
        }
        DuckTy::Date => match v {
            Date(_) => Ok(v.clone()),
            Ts(us) | TsTz(us) => Ok(Date(
                i32::try_from(us.div_euclid(86_400_000_000))
                    .map_err(|_| "A TIMESTAMP is out of range for DATE.".to_string())?,
            )),
            Text(t) => match parse_date(t.trim()) {
                Some(d) => Ok(Date(d)),
                None => fail("DATE"),
            },
            _ => fail("DATE"),
        },
        DuckTy::Time => match v {
            Time(_) => Ok(v.clone()),
            Ts(us) => Ok(Time(us.rem_euclid(86_400_000_000))),
            Text(t) => match parse_clock(t.trim()) {
                Some(us) => Ok(Time(us)),
                None => fail("TIME"),
            },
            _ => fail("TIME"),
        },
        DuckTy::Ts => match v {
            Ts(_) => Ok(v.clone()),
            Date(d) => Ok(Ts(i64::from(*d)
                .checked_mul(86_400_000_000)
                .ok_or("A DATE is out of range for TIMESTAMP.")?)),
            Text(t) => match parse_timestamp(t.trim()) {
                Some(us) => Ok(Ts(us)),
                None => fail("TIMESTAMP"),
            },
            _ => fail("TIMESTAMP"),
        },
        DuckTy::Interval => match v {
            Interval(_) => Ok(v.clone()),
            Text(t) => match super::funcs::interval_text(t) {
                Some(x) => Ok(Interval(x)),
                None => fail("INTERVAL"),
            },
            _ => fail("INTERVAL"),
        },
    }
}

/// `CAST(v AS type)` in `d`.
pub(crate) fn cast(v: &Val, name: &str, args: &[u32], d: Dialect) -> VRes<Val> {
    match d {
        Dialect::Sqlite => sqlite_cast(v, name),
        Dialect::Duckdb => match duck_type(name, args) {
            Some(t) => duck_cast(v, t),
            None => Err(format!("BIcraft's SQL subset does not cast to {name} in DuckDB.")),
        },
    }
}

/// The value a DuckDB string literal compared with a value of `other`'s type stands for.
pub(crate) fn duck_literal_as(text: &str, other: &Val) -> VRes<Val> {
    let s = Val::Text(Rc::from(text));
    match other {
        Val::Int(_, t, _) => duck_cast(&s, DuckTy::Int(IntTy::combine(*t, IntTy::I64))),
        Val::Real(_) | Val::Float(_) => duck_cast(&s, DuckTy::Double),
        Val::Dec(..) => match parse_decimal(text) {
            Some((x, sc)) => Ok(Val::Dec(x, sc)),
            None => Err(format!("Could not convert string '{text}' to DECIMAL.")),
        },
        Val::Bool(_) => duck_cast(&s, DuckTy::Bool),
        Val::Date(_) => duck_cast(&s, DuckTy::Date),
        Val::Time(_) => duck_cast(&s, DuckTy::Time),
        Val::Interval(_) => duck_cast(&s, DuckTy::Interval),
        Val::Ts(_) | Val::TsTz(_) => match parse_timestamp(text.trim()) {
            Some(us) if matches!(other, Val::Ts(_)) => Ok(Val::Ts(us)),
            Some(us) => Ok(Val::TsTz(us)),
            None => Err(format!("Could not convert string '{text}' to TIMESTAMP.")),
        },
        Val::Text(_) | Val::Null => Ok(s),
        other => Err(format!(
            "BIcraft's SQL subset does not compare text with {} values.",
            other.type_name(Dialect::Duckdb)
        )),
    }
}

// ---------------------------------------------------------------------------------------------
// Functions shared by both dialects

/// `LIKE`: `%` any run of characters, `_` one character; SQLite folds ASCII letters only,
/// DuckDB's `LIKE` is exact and `ILIKE` folds case. The character after `escape` stands for itself; an
/// escape at the end matches nothing, and DuckDB raises when a text reaches it.
pub(crate) fn like(text: &str, pattern: &str, fold: Fold, escape: Option<char>, d: Dialect) -> VRes<bool> {
    #[derive(PartialEq)]
    enum P {
        Any,
        One,
        Char(char),
        Cut,
    }
    let folded = |c: char| -> VRes<char> {
        match fold {
            Fold::None => Ok(c),
            Fold::Ascii => Ok(c.to_ascii_lowercase()),
            Fold::Unicode => one_case(c, false),
        }
    };
    let t = text.chars().map(folded).collect::<VRes<Vec<char>>>()?;
    let mut p = Vec::with_capacity(pattern.len());
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        p.push(match c {
            c if Some(c) == escape => match chars.next() {
                Some(c) => P::Char(folded(c)?),
                None => P::Cut,
            },
            '%' => P::Any,
            '_' => P::One,
            c => P::Char(folded(c)?),
        });
    }
    // two-pointer matching with backtracking to the last `%`: O(len(t) * len(p)) at worst
    let (mut ti, mut pi) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        match p.get(pi) {
            Some(P::Any) => {
                star = Some((pi, ti));
                pi += 1;
            }
            Some(P::One) => {
                pi += 1;
                ti += 1;
            }
            Some(P::Char(c)) if Some(c) == t.get(ti) => {
                pi += 1;
                ti += 1;
            }
            Some(P::Cut) if d == Dialect::Duckdb => {
                return Err("A LIKE pattern must not end with its escape character.".into());
            }
            _ => match star {
                Some((sp, st)) => {
                    pi = sp + 1;
                    ti = st + 1;
                    star = Some((sp, st + 1));
                }
                None => return Ok(false),
            },
        }
    }
    while p.get(pi) == Some(&P::Any) {
        pi += 1;
    }
    Ok(pi == p.len())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fold {
    None,
    Ascii,
    Unicode,
}

/// A character's one-character upper or lower case; refused when the case is several
/// characters (`ß` upper-cased), where DuckDB's own tables decide.
fn one_case(c: char, upper: bool) -> VRes<char> {
    let mut it: Box<dyn Iterator<Item = char>> = if upper {
        Box::new(c.to_uppercase())
    } else {
        Box::new(c.to_lowercase())
    };
    match (it.next(), it.next()) {
        (Some(x), None) => Ok(x),
        _ => Err(format!(
            "BIcraft's SQL subset does not change the case of `{c}` in DuckDB."
        )),
    }
}

/// `LOWER` / `UPPER`: SQLite changes ASCII letters only; DuckDB changes every letter.
pub(crate) fn change_case(s: &str, upper: bool, d: Dialect) -> VRes<String> {
    match d {
        Dialect::Sqlite => Ok(if upper {
            s.to_ascii_uppercase()
        } else {
            s.to_ascii_lowercase()
        }),
        Dialect::Duckdb => s.chars().map(|c| one_case(c, upper)).collect(),
    }
}

/// `SUBSTR(s, start [, length])` on characters, 1-based: a negative start counts from the end,
/// a start of 0 stands before the first character, a negative length takes the characters before
/// the start (SQLite's documented rules; DuckDB gives the same on the recorded cases).
pub(crate) fn substr(s: &str, start: i64, len: Option<i64>) -> String {
    let chars: Vec<char> = s.chars().collect();
    let n = i64::try_from(chars.len()).unwrap_or(i64::MAX);
    let (mut p1, mut p2, neg) = match len {
        Some(l) if l < 0 => (start, l.saturating_neg(), true),
        Some(l) => (start, l, false),
        None => (start, n, false),
    };
    if p1 < 0 {
        p1 = p1.saturating_add(n);
        if p1 < 0 {
            p2 = p2.saturating_add(p1).max(0);
            p1 = 0;
        }
    } else if p1 > 0 {
        p1 -= 1;
    } else if p2 > 0 {
        p2 -= 1;
    }
    if neg {
        p1 = p1.saturating_sub(p2);
        if p1 < 0 {
            p2 = p2.saturating_add(p1);
            p1 = 0;
        }
    }
    let a = p1.clamp(0, n);
    let b = p1.saturating_add(p2).clamp(a, n);
    chars
        .get(usize::try_from(a).unwrap_or(0)..usize::try_from(b).unwrap_or(0))
        .map(|c| c.iter().collect())
        .unwrap_or_default()
}

/// `ROUND(x [, n])`.
/// `f` rounded to `digits` decimals from its exact binary value, a tie away from zero.
fn round_half_away(f: f64, digits: usize) -> f64 {
    // Rust prints a finite f64's exact expansion when asked for enough digits (at most 1074)
    let exact = format!("{:.1100}", f.abs());
    let Some((int, frac)) = exact.split_once('.') else {
        return f;
    };
    let (Some(kept), Some(rest)) = (frac.get(..digits), frac.get(digits..)) else {
        return f;
    };
    if !rest.starts_with('5') || !rest.bytes().skip(1).all(|c| c == b'0') {
        // not a tie: Rust's rounding to `digits` decimals is the nearest value
        return format!("{f:.digits$}").parse::<f64>().unwrap_or(f);
    }
    // a tie: add one unit in the last kept place to the truncated digits
    let mut d: Vec<u8> = format!("{int}{kept}").into_bytes();
    let mut carry = true;
    for c in d.iter_mut().rev() {
        if !carry {
            break;
        }
        if *c == b'9' {
            *c = b'0';
        } else {
            *c += 1;
            carry = false;
        }
    }
    if carry {
        d.insert(0, b'1');
    }
    let point = d.len().saturating_sub(digits);
    let text = format!(
        "{}.{}0",
        String::from_utf8_lossy(d.get(..point).unwrap_or_default()),
        String::from_utf8_lossy(d.get(point..).unwrap_or_default())
    );
    let v = text.parse::<f64>().unwrap_or(f.abs());
    if f < 0.0 { -v } else { v }
}

pub(crate) fn round(x: &Val, n: i64, d: Dialect) -> VRes<Val> {
    match d {
        Dialect::Sqlite => {
            let f = match sqlite_number(x)? {
                Val::Null => return Ok(Val::Null),
                Val::Int(i, ..) => i as f64,
                Val::Real(f) => f,
                _ => 0.0,
            };
            let n = n.clamp(0, 30);
            if n == 0 && f.abs() < 9.223_372_036_854_775e18 {
                let r = if f < 0.0 {
                    -((-f + 0.5) as i64 as f64)
                } else {
                    (f + 0.5) as i64 as f64
                };
                return Ok(Val::Real(r));
            }
            // SQLite rounds the number's exact value to n decimals, a tie away from zero
            Ok(Val::Real(round_half_away(f, usize::try_from(n).unwrap_or(0))))
        }
        Dialect::Duckdb => match x {
            Val::Null => Ok(Val::Null),
            Val::Int(i, t, _) if n >= 0 => Ok(Val::Int(*i, *t, false)),
            Val::Int(i, t, _) => {
                let k = u32::try_from(n.unsigned_abs()).ok().and_then(pow10);
                match k.and_then(|k| round_dec(*i, 0, 0).map(|_| (k, *i))) {
                    Some((k, i)) => {
                        let q = i / k;
                        let r = i % k;
                        let q = if r.abs() >= k - r.abs() { q + i.signum() } else { q };
                        match q.checked_mul(k) {
                            Some(v) if t.fits(v) => Ok(Val::Int(v, *t, false)),
                            _ => Err(format!("Overflow in ROUND of {} values.", t.name())),
                        }
                    }
                    None => Ok(Val::Int(0, *t, false)),
                }
            }
            Val::Real(f) => {
                let r = if n >= 0 {
                    let k = 10f64.powi(i32::try_from(n).unwrap_or(i32::MAX));
                    let v = (f * k).round() / k;
                    if v.is_finite() { v } else { *f }
                } else {
                    let k = 10f64.powi(i32::try_from(n.unsigned_abs()).unwrap_or(i32::MAX));
                    if k.is_finite() { (f / k).round() * k } else { 0.0 }
                };
                Ok(Val::Real(r))
            }
            Val::Dec(v, s) => {
                let target = u8::try_from(n.max(0)).unwrap_or(u8::MAX);
                if target >= *s {
                    return Ok(Val::Dec(*v, *s));
                }
                match round_dec(*v, *s, target) {
                    Some(r) => Ok(Val::Dec(r, target)),
                    None => Err("Overflow in ROUND of DECIMAL values.".into()),
                }
            }
            other => Err(format!(
                "BIcraft's SQL subset does not ROUND {} values.",
                other.type_name(d)
            )),
        },
    }
}

/// `ABS(x)`.
pub(crate) fn abs(x: &Val, d: Dialect) -> VRes<Val> {
    let x = match (d, x) {
        // SQLite's abs of text or a blob is a REAL (0.0 when it holds no number)
        (Dialect::Sqlite, Val::Text(_) | Val::Blob(_)) => match sqlite_number(x)? {
            Val::Int(i, ..) => Val::Real(i as f64),
            other => other,
        },
        (Dialect::Sqlite, _) => sqlite_number(x)?,
        (Dialect::Duckdb, _) => x.clone(),
    };
    match x {
        Val::Null => Ok(Val::Null),
        Val::Int(i, t, _) => match i.checked_abs() {
            Some(a) if t.fits(a) => Ok(Val::Int(a, t, false)),
            _ => Err("integer overflow".into()),
        },
        Val::Real(f) => Ok(Val::Real(f.abs())),
        Val::Dec(v, s) => Ok(Val::Dec(v.abs(), s)),
        other => Err(format!(
            "BIcraft's SQL subset does not take ABS of {} values.",
            other.type_name(d)
        )),
    }
}
