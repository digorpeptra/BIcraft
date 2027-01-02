//! Column types of `COLMETADATA` (`TYPE_INFO`, [MS-TDS] 2.2.5.4–2.2.5.6) and the values of
//! `ROW`/`NBCROW` (`TYPE_VARBYTE`, 2.2.5.2), as M values (`RemoteType`, `RemoteValue`).
//!
//! The M types are those Power Query gives SQL Server columns (docs/formats/tds.md, *Types*):
//! integers keep their width, `decimal`/`numeric`/`money` are exact decimals, `real` is
//! single, `float` double, the character types text, `date`/`datetime*`/`time` their M kinds
//! (`datetimeoffset` a datetimezone), `uniqueidentifier` text, the binary types binary. Times
//! keep milliseconds (the evaluator's resolution): finer digits are dropped.

use std::io::Read;

use bicraft_data::connect::{ConnectError, ConnectErrorKind, RemoteType, RemoteValue};

use crate::codepage;
use crate::wire::{Rd, protocol, utf16};

/// The [`TypeInfo::binary_twin`] of code-page text no binary collation of its own code page
/// compares as BIcraft reads it: not a collation name, but the text cast to `nvarchar(max)`
/// under `Latin1_General_100_BIN2` (the T-SQL dialect's `collate`).
pub const UNICODE_BIN2: &str = "Latin1_General_100_BIN2 (as nvarchar)";

/// A column's type as `TYPE_INFO` describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeInfo {
    /// The TDS type byte.
    pub code: u8,
    /// The declared length in bytes (fixed types: their size; `0xFFFF` with `plp`: `max`).
    pub len: u32,
    pub precision: u8,
    pub scale: u8,
    pub collation: Option<[u8; 5]>,
    /// Values are partially length-prefixed (`varchar(max)`, `nvarchar(max)`, `varbinary(max)`,
    /// `xml`, CLR types).
    pub plp: bool,
}

// Fixed-length types.
const NULLTYPE: u8 = 0x1F;
const INT1: u8 = 0x30;
const BIT: u8 = 0x32;
const INT2: u8 = 0x34;
const INT4: u8 = 0x38;
const DATETIM4: u8 = 0x3A;
const FLT4: u8 = 0x3B;
const MONEY: u8 = 0x3C;
const DATETIME: u8 = 0x3D;
const FLT8: u8 = 0x3E;
const MONEY4: u8 = 0x7A;
const INT8: u8 = 0x7F;
// One-byte length types.
const GUID: u8 = 0x24;
const INTN: u8 = 0x26;
const DECIMAL: u8 = 0x37;
const NUMERIC: u8 = 0x3F;
const BITN: u8 = 0x68;
const DECIMALN: u8 = 0x6A;
const NUMERICN: u8 = 0x6C;
const FLTN: u8 = 0x6D;
const MONEYN: u8 = 0x6E;
const DATETIMN: u8 = 0x6F;
const DATEN: u8 = 0x28;
const TIMEN: u8 = 0x29;
const DATETIME2N: u8 = 0x2A;
const DATETIMEOFFSETN: u8 = 0x2B;
// Two-byte length types.
const BIGVARBIN: u8 = 0xA5;
const BIGVARCHR: u8 = 0xA7;
const BIGBINARY: u8 = 0xAD;
const BIGCHAR: u8 = 0xAF;
const NVARCHAR: u8 = 0xE7;
const NCHAR: u8 = 0xEF;
// Four-byte length types.
const IMAGE: u8 = 0x22;
const TEXT: u8 = 0x23;
const NTEXT: u8 = 0x63;
const XML: u8 = 0xF1;
const UDT: u8 = 0xF0;
const SSVARIANT: u8 = 0x62;

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::DataSource, message.into())
}

/// The size of a fixed-length type.
fn fixed_len(code: u8) -> Option<u32> {
    Some(match code {
        NULLTYPE => 0,
        INT1 | BIT => 1,
        INT2 => 2,
        INT4 | DATETIM4 | FLT4 | MONEY4 => 4,
        MONEY | DATETIME | FLT8 | INT8 => 8,
        _ => return None,
    })
}

/// The bytes of a `time` value of scale `s`.
fn time_len(scale: u8) -> u8 {
    match scale {
        0..=2 => 3,
        3..=4 => 4,
        _ => 5,
    }
}

impl TypeInfo {
    fn of(code: u8) -> Self {
        Self {
            code,
            len: 0,
            precision: 0,
            scale: 0,
            collation: None,
            plp: false,
        }
    }

    /// Reads a `TYPE_INFO` (the type byte included).
    pub fn read<R: Read>(r: &mut Rd<R>) -> Result<Self, ConnectError> {
        let code = r.u8()?;
        let mut t = Self::of(code);
        if let Some(len) = fixed_len(code) {
            t.len = len;
            return Ok(t);
        }
        match code {
            GUID | INTN | BITN | FLTN | MONEYN | DATETIMN => t.len = u32::from(r.u8()?),
            DECIMAL | NUMERIC | DECIMALN | NUMERICN => {
                t.len = u32::from(r.u8()?);
                t.precision = r.u8()?;
                t.scale = r.u8()?;
                if !(1..=38).contains(&t.precision) || t.scale > t.precision || !(1..=17).contains(&t.len) {
                    return Err(protocol("a decimal column has an invalid precision"));
                }
            }
            DATEN => t.len = 3,
            TIMEN | DATETIME2N | DATETIMEOFFSETN => {
                t.scale = r.u8()?;
                if t.scale > 7 {
                    return Err(protocol("a time column has a scale above 7"));
                }
            }
            BIGVARBIN | BIGBINARY | BIGVARCHR | BIGCHAR | NVARCHAR | NCHAR => {
                t.len = u32::from(r.u16()?);
                t.plp = t.len == 0xFFFF;
                if t.plp && !matches!(code, BIGVARBIN | BIGVARCHR | NVARCHAR) {
                    return Err(protocol("a fixed-length column declares `max`"));
                }
                if matches!(code, BIGVARCHR | BIGCHAR | NVARCHAR | NCHAR) {
                    t.collation = Some(r.array()?);
                }
            }
            IMAGE | TEXT | NTEXT => {
                t.len = r.u32()?;
                if code != IMAGE {
                    t.collation = Some(r.array()?);
                }
            }
            XML => {
                t.plp = true;
                if r.u8()? != 0 {
                    r.b_varchar()?;
                    r.b_varchar()?;
                    r.us_varchar()?;
                }
            }
            UDT => {
                t.len = u32::from(r.u16()?);
                // whatever its longest length ([MS-TDS] 2.2.5.4.3): `hierarchyid`'s is 892
                t.plp = true;
                r.b_varchar()?;
                r.b_varchar()?;
                r.b_varchar()?;
                r.us_varchar()?;
            }
            SSVARIANT => t.len = r.u32()?,
            other => return Err(protocol(format!("unknown column type 0x{other:02X}"))),
        }
        Ok(t)
    }

    /// Whether `COLMETADATA` names the table after this type (`text`, `ntext`, `image`).
    pub fn has_table_name(&self) -> bool {
        matches!(self.code, IMAGE | TEXT | NTEXT)
    }

    /// Character data under a binary collation (`_BIN`, `_BIN2`; [MS-TDS] 2.2.5.1.2: the
    /// collation's `fBinary` or `fBinary2` flag, bits 24 and 25 after the 20-bit LCID, and no
    /// SQL collation sort id): the server compares such values exactly, except that trailing
    /// spaces are ignored (SQL's padded comparison). `char`, `varchar`, `nchar`, `nvarchar` only
    /// (`text` and `ntext` do not compare).
    pub fn padded_text(&self) -> bool {
        let Some(c) = self.collation else {
            return false;
        };
        let [a, b, x, d, sort_id] = c;
        let info = u32::from_le_bytes([a, b, x, d]);
        matches!(self.code, BIGVARCHR | BIGCHAR | NVARCHAR | NCHAR)
            && sort_id == 0
            && info & (0b11 << 24) != 0
    }

    /// Whether the collation is of a language whose capital of `i` is `İ`: Turkish or Azeri, by the
    /// primary language of its LCID ([MS-LCID] 2.2).
    fn dotted_i(&self) -> bool {
        let Some([a, b, ..]) = self.collation else {
            return false;
        };
        matches!(u16::from_le_bytes([a, b]) & 0x3FF, 0x1F | 0x2C)
    }

    /// The binary collation under which the server compares this column's values exactly (up
    /// to trailing spaces), for character data under a collation that does not (`_CI_AS`, a SQL
    /// collation, …): `Latin1_General_100_BIN2`, whose comparison is by code point for Unicode
    /// data and by bytes for code-page data (Microsoft Learn, "Collation and Unicode support",
    /// *Binary collations*), for `nchar` and `nvarchar` (a collation does not change Unicode
    /// values) and for `char` and `varchar` in Windows-1252, the code page of that collation, so
    /// `COLLATE` converts no character; `Latin1_General_100_BIN2_UTF8` for `char` and `varchar`
    /// under a UTF-8 collation; for `char` and `varchar` in another single-byte Windows code page
    /// ([`codepage::of`]), a `_100_BIN2` Windows collation of that same code page, so `COLLATE` again
    /// converts no character (Microsoft Learn, "Windows collation name"): `Czech_100_BIN2` (1250),
    /// `Cyrillic_General_100_BIN2` (1251), `Greek_100_BIN2` (1253), `Hebrew_100_BIN2` (1255),
    /// `Arabic_100_BIN2` (1256), `Lithuanian_100_BIN2` (1257), `Vietnamese_100_BIN2` (1258),
    /// `Thai_100_BIN2` (874). Other `char` and `varchar` (Turkish, 1254, whose collations
    /// upper-case `i` to `İ`; the double-byte code pages 932, 936, 949 and 950, where two byte
    /// sequences may decode to one character; a code page BIcraft does not know) are compared as
    /// the Unicode text they are read as, `CAST(… AS nvarchar(max))` under
    /// `Latin1_General_100_BIN2` ([`UNICODE_BIN2`]). `None` for a binary collation
    /// ([`Self::padded_text`]), but for a Turkish or Azeri one, under which `UPPER` of `i` is `İ`
    /// too, and for other types.
    pub fn binary_twin(&self) -> Option<&'static str> {
        if self.padded_text() && !self.dotted_i() {
            return None;
        }
        self.collation?;
        match self.code {
            NVARCHAR | NCHAR => Some("Latin1_General_100_BIN2"),
            BIGVARCHR | BIGCHAR => Some(match self.collation.and_then(codepage::of) {
                Some(65001) => "Latin1_General_100_BIN2_UTF8",
                Some(1252) => "Latin1_General_100_BIN2",
                Some(1250) => "Czech_100_BIN2",
                Some(1251) => "Cyrillic_General_100_BIN2",
                Some(1253) => "Greek_100_BIN2",
                Some(1255) => "Hebrew_100_BIN2",
                Some(1256) => "Arabic_100_BIN2",
                Some(1257) => "Lithuanian_100_BIN2",
                Some(1258) => "Vietnamese_100_BIN2",
                Some(874) => "Thai_100_BIN2",
                _ => UNICODE_BIN2,
            }),
            _ => None,
        }
    }

    /// A decimal without a digit after the point.
    pub fn is_whole_decimal(&self) -> bool {
        matches!(self.code, DECIMAL | NUMERIC | DECIMALN | NUMERICN) && self.scale == 0
    }

    /// A `decimal` of at most four decimals, or an amount of money.
    pub fn is_cents(&self) -> bool {
        match self.code {
            DECIMAL | NUMERIC | DECIMALN | NUMERICN => self.scale <= 4,
            MONEY | MONEY4 | MONEYN => true,
            _ => false,
        }
    }

    /// A character type read in a code page (`char`, `varchar`, `text`).
    pub fn is_ansi_text(&self) -> bool {
        matches!(self.code, BIGVARCHR | BIGCHAR | TEXT)
    }

    /// Whether the type is `datetime`, which counts 300ths of a second.
    pub fn counts_300ths(&self) -> bool {
        self.code == DATETIME || (self.code == DATETIMN && self.len == 8)
    }

    /// The type of a text the query itself writes as `nvarchar`.
    pub fn unicode_text() -> Self {
        Self {
            code: NVARCHAR,
            len: 0xFFFF,
            precision: 0,
            scale: 0,
            collation: None,
            plp: true,
        }
    }

    /// The type of a total that is a number of type `ty` (a decimal one's scale is not told).
    pub fn number(ty: RemoteType) -> Self {
        let (code, len) = match ty {
            RemoteType::Double => (FLTN, 8),
            RemoteType::Decimal => (DECIMALN, 17),
            _ => (INTN, 8),
        };
        Self {
            code,
            len,
            precision: if code == DECIMALN { 38 } else { 0 },
            scale: 0,
            collation: None,
            plp: false,
        }
    }

    /// The type a derived table gives a column of this one: code-page text is read as `nvarchar`, under
    /// the same collation.
    pub fn as_unicode(&self) -> Self {
        if self.is_ansi_text() {
            let long = self.plp || self.len == 0 || self.len > 4000;
            Self {
                collation: self.collation,
                plp: long,
                len: if long { 0xFFFF } else { self.len.saturating_mul(2) },
                ..Self::unicode_text()
            }
        } else {
            self.clone()
        }
    }

    /// The M type of the column, and whether the server compares its values as M does (folds
    /// filters and sorts on it). `Err`: a type the connector does not read.
    pub fn remote(&self) -> Result<(RemoteType, bool), ConnectError> {
        Ok(match (self.code, self.len) {
            (NULLTYPE, _) => (RemoteType::Any, false),
            (INT1, _) | (INTN, 1) => (RemoteType::Int8, true),
            (INT2, _) | (INTN, 2) => (RemoteType::Int16, true),
            (INT4, _) | (INTN, 4) => (RemoteType::Int32, true),
            (INT8, _) | (INTN, 8) => (RemoteType::Int64, true),
            (BIT | BITN, _) => (RemoteType::Logical, true),
            (FLT4, _) | (FLTN, 4) => (RemoteType::Single, false),
            (FLT8, _) | (FLTN, 8) => (RemoteType::Double, true),
            (MONEY | MONEY4 | MONEYN | DECIMAL | NUMERIC | DECIMALN | NUMERICN, _) => {
                (RemoteType::Decimal, true)
            }
            (DATEN, _) => (RemoteType::Date, true),
            (DATETIME | DATETIM4 | DATETIMN | DATETIME2N, _) => (RemoteType::DateTime, true),
            (DATETIMEOFFSETN, _) => (RemoteType::DateTimeZone, false),
            (TIMEN, _) => (RemoteType::Time, false),
            (GUID | BIGVARCHR | BIGCHAR | NVARCHAR | NCHAR | TEXT | NTEXT | XML, _) => {
                (RemoteType::Text, false)
            }
            (BIGVARBIN | BIGBINARY | IMAGE | UDT, _) => (RemoteType::Binary, false),
            // each value has a type of its own
            (SSVARIANT, _) => (RemoteType::Any, false),
            (code, len) => return Err(protocol(format!("type 0x{code:02X} of length {len} is invalid"))),
        })
    }

    /// Reads one value of this type.
    pub fn value<R: Read>(&self, r: &mut Rd<R>, cap: usize) -> Result<RemoteValue, ConnectError> {
        if let Some(n) = fixed_len(self.code) {
            if self.code == NULLTYPE {
                return Ok(RemoteValue::Null);
            }
            let b = r.bytes(u64::from(n), 8)?;
            return self.decode(&b);
        }
        match self.code {
            GUID | INTN | BITN | FLTN | MONEYN | DATETIMN | DECIMAL | NUMERIC | DECIMALN | NUMERICN
            | DATEN | TIMEN | DATETIME2N | DATETIMEOFFSETN => {
                let n = r.u8()?;
                if n == 0 {
                    return Ok(RemoteValue::Null);
                }
                let b = r.bytes(u64::from(n), 17)?;
                self.decode(&b)
            }
            _ if self.plp => match plp(r, cap)? {
                None => Ok(RemoteValue::Null),
                Some(b) => self.decode(&b),
            },
            BIGVARBIN | BIGBINARY | BIGVARCHR | BIGCHAR | NVARCHAR | NCHAR => {
                let n = r.u16()?;
                if n == 0xFFFF {
                    return Ok(RemoteValue::Null);
                }
                let b = r.bytes(u64::from(n), cap)?;
                self.decode(&b)
            }
            IMAGE | TEXT | NTEXT => {
                let ptr = r.u8()?;
                if ptr == 0 {
                    return Ok(RemoteValue::Null);
                }
                r.skip(u64::from(ptr) + 8)?;
                let n = r.u32()?;
                let b = r.bytes(u64::from(n), cap)?;
                self.decode(&b)
            }
            SSVARIANT => {
                let n = r.u32()?;
                if n == 0 {
                    return Ok(RemoteValue::Null);
                }
                variant(&r.bytes(u64::from(n), cap)?)
            }
            other => Err(protocol(format!("values of type 0x{other:02X} are not read"))),
        }
    }

    /// The value of the bytes `b` (not null).
    fn decode(&self, b: &[u8]) -> Result<RemoteValue, ConnectError> {
        let bad = || {
            protocol(format!(
                "a value of type 0x{:02X} has {} bytes",
                self.code,
                b.len()
            ))
        };
        Ok(match self.code {
            INT1 | INT2 | INT4 | INT8 | INTN => RemoteValue::Int(match *b {
                [x] => i64::from(x),
                [a, c] => i64::from(i16::from_le_bytes([a, c])),
                [a, c, d, e] => i64::from(i32::from_le_bytes([a, c, d, e])),
                [a, c, d, e, f, g, h, i] => i64::from_le_bytes([a, c, d, e, f, g, h, i]),
                _ => return Err(bad()),
            }),
            BIT | BITN => match *b {
                [x] => RemoteValue::Logical(x != 0),
                _ => return Err(bad()),
            },
            FLT4 | FLT8 | FLTN => RemoteValue::Double(match *b {
                [a, c, d, e] => f64::from(f32::from_le_bytes([a, c, d, e])),
                [a, c, d, e, f, g, h, i] => f64::from_le_bytes([a, c, d, e, f, g, h, i]),
                _ => return Err(bad()),
            }),
            MONEY | MONEY4 | MONEYN => {
                let units: i64 = match *b {
                    [a, c, d, e] => i64::from(i32::from_le_bytes([a, c, d, e])),
                    // the high 32 bits first, then the low ones
                    [a, c, d, e, f, g, h, i] => {
                        let hi = i64::from(i32::from_le_bytes([a, c, d, e]));
                        let lo = i64::from(u32::from_le_bytes([f, g, h, i]));
                        (hi << 32) | lo
                    }
                    _ => return Err(bad()),
                };
                RemoteValue::Decimal(scaled(i128::from(units), 4))
            }
            DECIMAL | NUMERIC | DECIMALN | NUMERICN => {
                let (sign, digits) = b.split_first().ok_or_else(bad)?;
                if digits.len() > 16 || digits.is_empty() {
                    return Err(bad());
                }
                let mut le = [0u8; 16];
                le.get_mut(..digits.len())
                    .ok_or_else(bad)?
                    .copy_from_slice(digits);
                let n = u128::from_le_bytes(le);
                if n >= 10u128.pow(38) {
                    return Err(protocol("a decimal value has more than 38 digits"));
                }
                // n < 10^38 < i128::MAX
                let v = i128::try_from(n).map_err(|_| bad())?;
                RemoteValue::Decimal(scaled(if *sign == 0 { -v } else { v }, u32::from(self.scale)))
            }
            DATETIME | DATETIM4 | DATETIMN => match *b {
                [a, c, d, e, f, g, h, i] => {
                    let days = i64::from(i32::from_le_bytes([a, c, d, e]));
                    let ticks = u64::from(u32::from_le_bytes([f, g, h, i]));
                    // 1/300 s, rounded to the millisecond
                    let ms = (ticks * 10 + 1) / 3;
                    if ms >= 86_400_000 {
                        return Err(protocol("a datetime value has an invalid time"));
                    }
                    datetime(DAYS_1900 + days, ms)?
                }
                [a, c, d, e] => {
                    let days = i64::from(u16::from_le_bytes([a, c]));
                    let minutes = u64::from(u16::from_le_bytes([d, e]));
                    if minutes >= 1440 {
                        return Err(protocol("a smalldatetime value has an invalid time"));
                    }
                    datetime(DAYS_1900 + days, minutes * 60_000)?
                }
                _ => return Err(bad()),
            },
            DATEN => match *b {
                [a, c, d] => {
                    let (year, month, day) = civil(DAYS_0001 + i64::from(u24([a, c, d])));
                    RemoteValue::Date { year, month, day }
                }
                _ => return Err(bad()),
            },
            TIMEN => {
                let (ms, below) = time(b, self.scale).ok_or_else(bad)?;
                RemoteValue::Time {
                    millis: u32::try_from(ms).map_err(|_| bad())?,
                }
                .finer(below)
            }
            DATETIME2N => {
                let t = time_len(self.scale) as usize;
                let (tb, db) = (b.get(..t).ok_or_else(bad)?, b.get(t..).ok_or_else(bad)?);
                let (ms, below) = time(tb, self.scale).ok_or_else(bad)?;
                let days = match *db {
                    [a, c, d] => DAYS_0001 + i64::from(u24([a, c, d])),
                    _ => return Err(bad()),
                };
                datetime(days, ms)?.finer(below)
            }
            DATETIMEOFFSETN => {
                let t = time_len(self.scale) as usize;
                let tb = b.get(..t).ok_or_else(bad)?;
                let (ms, below) = time(tb, self.scale).ok_or_else(bad)?;
                let (days, offset) = match *b.get(t..).ok_or_else(bad)? {
                    [a, c, d, e, f] => (DAYS_0001 + i64::from(u24([a, c, d])), i16::from_le_bytes([e, f])),
                    _ => return Err(bad()),
                };
                if !(-840..=840).contains(&offset) {
                    return Err(protocol("a datetimeoffset value has an invalid offset"));
                }
                // the value is UTC: the local time is UTC plus the offset
                let local =
                    days * 86_400_000 + i64::try_from(ms).map_err(|_| bad())? + i64::from(offset) * 60_000;
                let (year, month, day) = civil(local.div_euclid(86_400_000));
                RemoteValue::DateTimeZone {
                    year,
                    month,
                    day,
                    millis: u32::try_from(local.rem_euclid(86_400_000)).map_err(|_| bad())?,
                    offset_minutes: offset,
                }
                .finer(below)
            }
            GUID => match *b {
                [a0, a1, a2, a3, b0, b1, c0, c1, d0, d1, e0, e1, e2, e3, e4, e5] => {
                    RemoteValue::Text(format!(
                        "{:08x}-{:04x}-{:04x}-{d0:02x}{d1:02x}-{e0:02x}{e1:02x}{e2:02x}{e3:02x}{e4:02x}{e5:02x}",
                        u32::from_le_bytes([a0, a1, a2, a3]),
                        u16::from_le_bytes([b0, b1]),
                        u16::from_le_bytes([c0, c1]),
                    ))
                }
                _ => return Err(bad()),
            },
            NVARCHAR | NCHAR | NTEXT | XML => {
                if !b.len().is_multiple_of(2) {
                    return Err(bad());
                }
                RemoteValue::Text(utf16(b))
            }
            BIGVARCHR | BIGCHAR | TEXT => RemoteValue::Text(ansi(b, self.collation)?),
            BIGVARBIN | BIGBINARY | IMAGE | UDT => RemoteValue::Binary(b.to_vec()),
            other => return Err(protocol(format!("values of type 0x{other:02X} are not read"))),
        })
    }
}

/// A `sql_variant` value ([MS-TDS] 2.2.5.5.4) after its length: the base type, the count of its
/// property bytes, those properties (a scale, a precision and a scale, a collation and a longest
/// length, a longest length), then the value without a length of its own.
fn variant(b: &[u8]) -> Result<RemoteValue, ConnectError> {
    let bad = || protocol("a sql_variant value is not valid");
    let (code, count, rest) = match b {
        [code, count, rest @ ..] => (*code, usize::from(*count), rest),
        _ => return Err(bad()),
    };
    let (props, data) = rest.split_at_checked(count).ok_or_else(bad)?;
    let mut t = TypeInfo::of(code);
    match (code, props) {
        (INT1 | BIT | INT2 | INT4 | INT8 | DATETIM4 | DATETIME | FLT4 | FLT8 | MONEY | MONEY4, [])
        | (GUID | DATEN, []) => {}
        (TIMEN | DATETIME2N | DATETIMEOFFSETN, [scale]) if *scale <= 7 => t.scale = *scale,
        (DECIMAL | NUMERIC | DECIMALN | NUMERICN, [_, scale]) if *scale <= 38 => t.scale = *scale,
        (BIGVARBIN | BIGBINARY, [_, _]) => {}
        (BIGVARCHR | BIGCHAR | NVARCHAR | NCHAR, [c0, c1, c2, c3, c4, _, _]) => {
            t.collation = Some([*c0, *c1, *c2, *c3, *c4]);
        }
        _ => return Err(bad()),
    }
    if fixed_len(code).is_some_and(|n| usize::try_from(n) != Ok(data.len())) {
        return Err(bad());
    }
    t.decode(data)
}

/// A `PLP_BODY` ([MS-TDS] 2.2.5.2.3): `None` for null.
fn plp<R: Read>(r: &mut Rd<R>, cap: usize) -> Result<Option<Vec<u8>>, ConnectError> {
    const PLP_NULL: u64 = u64::MAX;
    const UNKNOWN: u64 = u64::MAX - 1;
    let total = r.u64()?;
    if total == PLP_NULL {
        return Ok(None);
    }
    if total != UNKNOWN && total > cap as u64 {
        return Err(protocol(format!(
            "a value of {total} bytes exceeds the {cap}-byte limit"
        )));
    }
    let mut out = Vec::new();
    loop {
        let n = r.u32()?;
        if n == 0 {
            break;
        }
        let room = cap.saturating_sub(out.len());
        let chunk = r.bytes(u64::from(n), room)?;
        out.extend_from_slice(&chunk);
    }
    if total != UNKNOWN && out.len() as u64 != total {
        return Err(protocol("a value's length does not match its chunks"));
    }
    Ok(Some(out))
}

/// Days from 1970-01-01 to 1900-01-01 and to 0001-01-01.
const DAYS_1900: i64 = -25_567;
const DAYS_0001: i64 = -719_162;

fn u24([a, b, c]: [u8; 3]) -> u32 {
    u32::from_le_bytes([a, b, c, 0])
}

/// Milliseconds since midnight of a `time` of scale `scale` (at most 7: a tick of 100 ns), and the ticks below them.
fn time(b: &[u8], scale: u8) -> Option<(u64, u16)> {
    if b.len() != usize::from(time_len(scale)) {
        return None;
    }
    let mut le = [0u8; 8];
    le.get_mut(..b.len())?.copy_from_slice(b);
    let units = u64::from_le_bytes(le);
    let ticks = units.checked_mul(10u64.checked_pow(7u32.checked_sub(u32::from(scale))?)?)?;
    let ms = ticks / 10_000;
    (ms < 86_400_000).then_some((ms, u16::try_from(ticks % 10_000).ok()?))
}

fn datetime(days: i64, ms: u64) -> Result<RemoteValue, ConnectError> {
    let (year, month, day) = civil(days);
    Ok(RemoteValue::DateTime {
        year,
        month,
        day,
        millis: u32::try_from(ms).map_err(|_| protocol("a time of day is out of range"))?,
    })
}

/// The civil date of a day count from 1970-01-01 (proleptic Gregorian; H. Hinnant's
/// `civil_from_days`, public domain).
pub(crate) fn civil(z: i64) -> (i32, u8, u8) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (
        i32::try_from(y).unwrap_or(i32::MAX),
        u8::try_from(m).unwrap_or(1),
        u8::try_from(d).unwrap_or(1),
    )
}

/// `v / 10^scale` as exact decimal text.
fn scaled(v: i128, scale: u32) -> String {
    let neg = v < 0;
    let digits = v.unsigned_abs().to_string();
    let s = scale as usize;
    let text = if s == 0 {
        digits
    } else if digits.len() > s {
        let (a, b) = digits.split_at(digits.len() - s);
        format!("{a}.{b}")
    } else {
        format!("0.{}{digits}", "0".repeat(s - digits.len()))
    };
    if neg { format!("-{text}") } else { text }
}

/// Windows-1252's characters 0x80–0x9F (the Unicode mapping of the code page).
const CP1252_HIGH: [u16; 32] = [
    0x20AC, 0xFFFD, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152,
    0xFFFD, 0x017D, 0xFFFD, 0xFFFD, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122,
    0x0161, 0x203A, 0x0153, 0xFFFD, 0x017E, 0x0178,
];

/// Text of a code-page column.
fn ansi(b: &[u8], collation: Option<[u8; 5]>) -> Result<String, ConnectError> {
    if b.is_ascii() {
        return Ok(b.iter().map(|&x| char::from(x)).collect());
    }
    let text = match collation.and_then(codepage::of) {
        Some(65001) => Some(String::from_utf8_lossy(b).into_owned()),
        Some(1252) => Some(
            b.iter()
                .map(|&x| match x {
                    0x80..=0x9F => CP1252_HIGH
                        .get(usize::from(x - 0x80))
                        .and_then(|&u| char::from_u32(u32::from(u)))
                        .unwrap_or('\u{FFFD}'),
                    _ => char::from(x),
                })
                .collect(),
        ),
        Some(page) => bicraft_data::codepage::decode(b, i64::from(page)),
        None => None,
    };
    text.ok_or_else(|| {
        unsupported(
            "a char/varchar value whose collation has no code page bicraft knows: CAST the column to \
             nvarchar in the query",
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn val(t: &TypeInfo, bytes: &[u8]) -> RemoteValue {
        let mut r = Rd::new(bytes);
        t.value(&mut r, 1 << 20).unwrap()
    }

    fn ty(bytes: &[u8]) -> TypeInfo {
        TypeInfo::read(&mut Rd::new(bytes)).unwrap()
    }

    #[test]
    fn numbers() {
        assert_eq!(val(&ty(&[INT4]), &(-5i32).to_le_bytes()), RemoteValue::Int(-5));
        assert_eq!(
            val(&ty(&[INTN, 8]), &[8, 1, 0, 0, 0, 0, 0, 0, 0x80]),
            RemoteValue::Int(i64::MIN + 1)
        );
        assert_eq!(val(&ty(&[INTN, 1]), &[1, 0xFF]), RemoteValue::Int(255));
        assert_eq!(val(&ty(&[INTN, 4]), &[0]), RemoteValue::Null);
        assert_eq!(val(&ty(&[BITN, 1]), &[1, 1]), RemoteValue::Logical(true));
        assert_eq!(
            val(&ty(&[FLTN, 8]), &[&[8][..], &1.5f64.to_le_bytes()].concat()),
            RemoteValue::Double(1.5)
        );
        // decimal(10,2) -123.45
        let d = ty(&[DECIMALN, 5, 10, 2]);
        assert_eq!(
            val(&d, &[5, 0, 0x39, 0x30, 0, 0]),
            RemoteValue::Decimal("-123.45".into())
        );
        assert_eq!(val(&d, &[5, 1, 5, 0, 0, 0]), RemoteValue::Decimal("0.05".into()));
        assert_eq!(d.remote().unwrap(), (RemoteType::Decimal, true));
        // money 12.3456: 123456 units, high half first
        let mut m = vec![8];
        m.extend_from_slice(&0i32.to_le_bytes());
        m.extend_from_slice(&123_456u32.to_le_bytes());
        assert_eq!(val(&ty(&[MONEYN, 8]), &m), RemoteValue::Decimal("12.3456".into()));
        assert_eq!(
            val(&ty(&[MONEY4]), &(-1i32).to_le_bytes()),
            RemoteValue::Decimal("-0.0001".into())
        );
    }

    #[test]
    fn dates_and_times() {
        // date 2026-11-18: 739937 days after 0001-01-01
        let days = 739_937u32.to_le_bytes();
        assert_eq!(
            val(&ty(&[DATEN]), &[3, days[0], days[1], days[2]]),
            RemoteValue::Date {
                year: 2026,
                month: 11,
                day: 18
            }
        );
        // datetime 1900-01-02 00:00:01.003 (301 ticks of 1/300 s)
        let mut dt = 1i32.to_le_bytes().to_vec();
        dt.extend_from_slice(&301u32.to_le_bytes());
        assert_eq!(
            val(&ty(&[DATETIME]), &dt),
            RemoteValue::DateTime {
                year: 1900,
                month: 1,
                day: 2,
                millis: 1003
            }
        );
        // time(7) 12:00:00.1234567
        let t = ty(&[TIMEN, 7]);
        let units = (12u64 * 3600 * 10_000_000 + 1_234_567).to_le_bytes();
        assert_eq!(
            val(&t, &[&[5][..], &units[..5]].concat()),
            RemoteValue::Time { millis: 43_200_123 }.finer(4567)
        );
        // the same moment as datetime2(7) and, in microseconds, datetime2(6)
        for (scale, units, below) in [(7, 432_001_234_567u64, 4567), (6, 43_200_123_456, 4560)] {
            let v = [&[8][..], &units.to_le_bytes()[..5], &days[..3]].concat();
            assert_eq!(
                val(&ty(&[DATETIME2N, scale]), &v),
                RemoteValue::DateTime {
                    year: 2026,
                    month: 11,
                    day: 18,
                    millis: 43_200_123
                }
                .finer(below)
            );
        }
        // datetimeoffset(0) 2026-01-01T00:30:00 UTC at +01:00 → 01:30 local
        let o = ty(&[DATETIMEOFFSETN, 0]);
        let mut v = vec![8];
        v.extend_from_slice(&1800u32.to_le_bytes()[..3]);
        v.extend_from_slice(&739_616u32.to_le_bytes()[..3]);
        v.extend_from_slice(&60i16.to_le_bytes());
        assert_eq!(
            val(&o, &v),
            RemoteValue::DateTimeZone {
                year: 2026,
                month: 1,
                day: 1,
                millis: 5_400_000,
                offset_minutes: 60
            }
        );
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(DAYS_0001), (1, 1, 1));
    }

    #[test]
    fn texts_and_binary() {
        let latin1 = [0x09, 0x04, 0xD0, 0x00, 0x34];
        let mut t = vec![BIGVARCHR, 10, 0];
        t.extend_from_slice(&latin1);
        let t = ty(&t);
        assert_eq!(
            val(&t, &[3, 0, b'a', 0x80, 0xE9]),
            RemoteValue::Text("a€é".into())
        );
        assert_eq!(val(&t, &[0xFF, 0xFF]), RemoteValue::Null);
        let n = ty(&[NVARCHAR, 0xFF, 0xFF, 0x09, 0x04, 0xD0, 0x00, 0x34]);
        assert!(n.plp);
        // PLP "hé" in two chunks
        let mut v = 4u64.to_le_bytes().to_vec();
        v.extend_from_slice(&2u32.to_le_bytes());
        v.extend_from_slice(&[b'h', 0]);
        v.extend_from_slice(&2u32.to_le_bytes());
        v.extend_from_slice(&[0xE9, 0]);
        v.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(val(&n, &v), RemoteValue::Text("hé".into()));
        assert_eq!(val(&n, &u64::MAX.to_le_bytes()), RemoteValue::Null);
        let g = ty(&[GUID, 16]);
        let mut b = vec![16];
        b.extend_from_slice(&[
            0x33, 0x22, 0x11, 0x00, 0x55, 0x44, 0x77, 0x66, 0x88, 0x99, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF,
        ]);
        assert_eq!(
            val(&g, &b),
            RemoteValue::Text("00112233-4455-6677-8899-aabbccddeeff".into())
        );
        // two bytes a character (Japanese_CI_AS, LCID 0x0411)
        let mut j = vec![BIGVARCHR, 10, 0];
        j.extend_from_slice(&[0x11, 0x04, 0xD0, 0x00, 0x00]);
        let j = ty(&j);
        assert_eq!(val(&j, &[2, 0, 0x82, 0xA0]), RemoteValue::Text("あ".into()));
        assert_eq!(val(&j, &[2, 0, b'o', b'k']), RemoteValue::Text("ok".into()));
        assert_eq!(j.binary_twin(), Some(UNICODE_BIN2));
        // a collation without a code page (Bosnian, written in two scripts)
        let mut two = vec![BIGVARCHR, 10, 0];
        two.extend_from_slice(&[0x1A, 0x14, 0xD0, 0x00, 0x00]);
        let two = ty(&two);
        assert!(two.value(&mut Rd::new(&[1u8, 0, 0xE6][..]), 100).is_err());
    }

    /// A `varchar` under a case-insensitive Windows collation is compared exactly under the
    /// `_100_BIN2` collation of its own code page; Turkish (whose `UPPER` of `i` is `İ`) and a
    /// code page without a known one as Unicode text; a binary collation itself has none.
    #[test]
    fn varchar_columns_have_the_binary_collation_of_their_code_page() {
        let twin = |lcid: [u8; 2], flags: [u8; 2]| {
            let mut t = vec![BIGVARCHR, 10, 0];
            t.extend_from_slice(&[lcid[0], lcid[1], flags[0], flags[1], 0x00]);
            ty(&t).binary_twin()
        };
        // _CI_AS: IgnoreCase, IgnoreKana, IgnoreWidth
        let ci = [0xD0, 0x00];
        assert_eq!(twin([0x09, 0x04], ci), Some("Latin1_General_100_BIN2"));
        assert_eq!(twin([0x19, 0x04], ci), Some("Cyrillic_General_100_BIN2"));
        assert_eq!(twin([0x15, 0x04], ci), Some("Czech_100_BIN2"));
        assert_eq!(twin([0x08, 0x04], ci), Some("Greek_100_BIN2"));
        assert_eq!(twin([0x1E, 0x04], ci), Some("Thai_100_BIN2"));
        // Turkish, Japanese, Chinese (PRC, Taiwan), Korean, Serbian
        for lcid in [
            [0x1F, 0x04],
            [0x11, 0x04],
            [0x04, 0x08],
            [0x04, 0x04],
            [0x12, 0x04],
            [0x1A, 0x0C],
        ] {
            assert_eq!(twin(lcid, ci), Some(UNICODE_BIN2), "{lcid:?}");
        }
        // Cyrillic_General_BIN2 (fBinary2): padded, compared as it is
        assert_eq!(twin([0x19, 0x04], [0x00, 0x02]), None);
        // Turkish_BIN2, Azeri_Latin_100_BIN2: `UPPER` of `i` is `İ` there too
        assert_eq!(twin([0x1F, 0x04], [0x00, 0x02]), Some(UNICODE_BIN2));
        assert_eq!(twin([0x2C, 0x04], [0x00, 0x02]), Some(UNICODE_BIN2));
    }

    #[test]
    fn hostile_values_are_errors() {
        // length beyond the cap
        let n = ty(&[NVARCHAR, 0xFF, 0xFF, 0, 0, 0, 0, 0]);
        let mut v = u64::from(u32::MAX).to_le_bytes().to_vec();
        v.extend_from_slice(&u32::MAX.to_le_bytes());
        assert!(n.value(&mut Rd::new(v.as_slice()), 1000).is_err());
        // a decimal of 17 bytes over 38 digits
        let d = ty(&[DECIMALN, 17, 38, 0]);
        let mut v = vec![17, 1];
        v.extend_from_slice(&[0xFF; 16]);
        assert!(d.value(&mut Rd::new(v.as_slice()), 100).is_err());
        // an INTN of length 3
        assert!(
            ty(&[INTN, 4])
                .value(&mut Rd::new(&[3u8, 1, 2, 3][..]), 100)
                .is_err()
        );
        // bad TYPE_INFO
        for bad in [
            &[0x99u8][..],
            &[DECIMALN, 5, 0, 0],
            &[TIMEN, 9],
            &[NCHAR, 0xFF, 0xFF, 0, 0, 0, 0, 0],
        ] {
            assert!(TypeInfo::read(&mut Rd::new(bad)).is_err());
        }
        // sql_variant values: no base type, an unknown one, properties cut short, a wrong length
        let v = ty(&[SSVARIANT, 0x49, 0x1F, 0, 0]);
        for bad in [
            &[INT4][..],
            &[SSVARIANT, 0, 1],
            &[NVARCHAR, 7, 9, 4],
            &[INT4, 0, 1, 2],
            &[TIMEN, 1, 9, 0, 0, 0],
        ] {
            let mut b = u32::try_from(bad.len()).unwrap().to_le_bytes().to_vec();
            b.extend_from_slice(bad);
            assert!(v.value(&mut Rd::new(b.as_slice()), 100).is_err(), "{bad:?}");
        }
    }

    /// `hierarchyid` (longest value 892 bytes, below `max`) sends its values in chunks.
    #[test]
    fn a_clr_type_value_is_partially_length_prefixed() {
        let mut t = vec![UDT, 0x7C, 0x03, 0];
        for name in ["sys", "hierarchyid"] {
            t.push(u8::try_from(name.len()).unwrap());
            t.extend_from_slice(&crate::wire::to_utf16(name));
        }
        t.extend_from_slice(&[0, 0]);
        let t = ty(&t);
        assert_eq!(
            val(&t, &[2, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0x5B, 0x40, 0, 0, 0, 0]),
            RemoteValue::Binary(vec![0x5B, 0x40])
        );
        assert_eq!(val(&t, &[0xFF; 8]), RemoteValue::Null);
    }

    #[test]
    fn a_sql_variant_value_reads_as_its_own_type() {
        let v = ty(&[SSVARIANT, 0x49, 0x1F, 0, 0]);
        assert_eq!(v.remote().unwrap(), (RemoteType::Any, false));
        let read = |body: &[u8]| {
            let mut b = u32::try_from(body.len()).unwrap().to_le_bytes().to_vec();
            b.extend_from_slice(body);
            val(&v, &b)
        };
        assert_eq!(read(&[]), RemoteValue::Null);
        assert_eq!(read(&[INT4, 0, 5, 0, 0, 0]), RemoteValue::Int(5));
        // decimal(5,2) 1.50, nvarchar "é", varchar "é" (Windows-1252), date 0001-01-02
        assert_eq!(
            read(&[NUMERICN, 2, 5, 2, 1, 150, 0, 0, 0]),
            RemoteValue::Decimal("1.50".into())
        );
        assert_eq!(
            read(&[NVARCHAR, 7, 9, 4, 0xD0, 0, 52, 100, 0, 0xE9, 0]),
            RemoteValue::Text("é".into())
        );
        assert_eq!(
            read(&[BIGVARCHR, 7, 9, 4, 0xD0, 0, 52, 100, 0, 0xE9]),
            RemoteValue::Text("é".into())
        );
        assert_eq!(
            read(&[DATEN, 0, 1, 0, 0]),
            RemoteValue::Date {
                year: 1,
                month: 1,
                day: 2
            }
        );
    }
}
