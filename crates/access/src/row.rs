//! Rows: a table's data pages in usage-map order, each row's null mask, fixed and variable-length
//! parts, and the values of each column type, long values (memos) followed across pages
//! (`docs/formats/access.md`, *Rows*, *Values*, *Long values*).
//!
//! Role: parse access row

use crate::page::{self, DATA_PAGE, Pages, u16_at, u32_at};
use crate::tdef::{ColumnDef, ColumnType, TableDef};
use crate::{Caps, Error, Result, Value, malformed};

const MS_PER_DAY: f64 = 86_400_000.0;

/// The bytes of a long-value reference in a row.
const LONG_VALUE_DEF: usize = 12;
/// Its length's two high bits: the value follows inline, or fills one row elsewhere; neither
/// set, it is a chain of rows each starting with the next one's pointer.
const LONG_VALUE_INLINE: u32 = 0x8000_0000;
const LONG_VALUE_ONE_ROW: u32 = 0x4000_0000;
const LONG_VALUE_LENGTH: u32 = 0x3FFF_FFFF;

/// The rows of a table, with the values of the columns `which` (indexes into the definition's
/// columns), in the order of the pages the table owns and of the rows on each page.
pub(crate) fn rows(
    pages: &Pages<'_>,
    def: &TableDef,
    which: &[usize],
    caps: &Caps,
) -> Result<Vec<Vec<Value>>> {
    let mut out = Vec::new();
    let mut budget = caps.max_total_bytes;
    for &n in &def.owned {
        let p = pages.get(n)?;
        // only the table's own data pages: long values and other tables' rows are not rows here
        if p.first() != Some(&DATA_PAGE) || u32_at(p, 4) != Some(def.page) {
            continue;
        }
        for r in 0..page::row_count(p) {
            let Some(row) = pages.data_row(p, r)? else {
                continue;
            };
            if out.len() >= caps.max_rows {
                return Err(Error::Limit(format!(
                    "the table has more than {} rows",
                    caps.max_rows
                )));
            }
            let layout = Layout::new(row)?;
            let mut values = Vec::with_capacity(which.len());
            for &c in which {
                let v = match def.columns.get(c) {
                    Some(col) => value(pages, &layout, col, caps)?,
                    None => Value::Null,
                };
                let size = match &v {
                    Value::Text(t) => t.len(),
                    Value::Binary(b) => b.len(),
                    _ => 0,
                };
                budget = match budget.checked_sub(size) {
                    Some(b) => b,
                    None => {
                        return Err(Error::Limit(format!(
                            "the table's texts take more than {} bytes",
                            caps.max_total_bytes
                        )));
                    }
                };
                values.push(v);
            }
            out.push(values);
        }
    }
    Ok(out)
}

/// A row's layout: the column count first, the null mask last, before it the variable-length
/// column count and offsets (the first at the end, going back).
struct Layout<'r> {
    row: &'r [u8],
    columns: usize,
    mask: &'r [u8],
    /// The end of the offsets' table: the null mask's start.
    mask_at: usize,
    var_count: usize,
}

impl<'r> Layout<'r> {
    fn new(row: &'r [u8]) -> Result<Self> {
        let broken = || malformed("a row is shorter than its column count and null mask");
        let Some(columns) = u16_at(row, 0).map(usize::from) else {
            return broken();
        };
        let Some(mask_at) = row.len().checked_sub(columns.div_ceil(8)).filter(|m| *m >= 2) else {
            return broken();
        };
        let mask = row.get(mask_at..).unwrap_or_default();
        let var_count = mask_at
            .checked_sub(2)
            .and_then(|at| u16_at(row, at))
            .map_or(0, usize::from);
        Ok(Layout {
            row,
            columns,
            mask,
            mask_at,
            var_count,
        })
    }

    /// Whether the column's bit is set (not null; for yes/no columns, yes).
    fn bit(&self, number: usize) -> bool {
        number < self.columns
            && self
                .mask
                .get(number / 8)
                .is_some_and(|b| b & (1 << (number % 8)) != 0)
    }

    fn fixed(&self, col: &ColumnDef, size: usize) -> Result<&'r [u8]> {
        let start = 2 + col.fixed_offset;
        match self.row.get(start..start + size) {
            Some(b) if start + size <= self.mask_at => Ok(b),
            _ => malformed(format!("the value of `{}` lies outside its row", col.name)),
        }
    }

    /// A variable-length value; `None` for a column the row was written without.
    fn variable(&self, col: &ColumnDef) -> Result<Option<&'r [u8]>> {
        if col.var_index >= self.var_count {
            return Ok(None);
        }
        // offsets[i] at mask_at - 4 - 2i; the value ends where offsets[i + 1] says
        let at = self
            .mask_at
            .checked_sub(4)
            .and_then(|a| a.checked_sub(2 * col.var_index));
        let bounds = at.and_then(|a| Some((u16_at(self.row, a)?, u16_at(self.row, a.checked_sub(2)?)?)));
        let Some((start, end)) = bounds.map(|(s, e)| (usize::from(s), usize::from(e))) else {
            return malformed(format!("the offsets of `{}` lie outside its row", col.name));
        };
        match self.row.get(start..end) {
            Some(b) => Ok(Some(b)),
            None => malformed(format!("the value of `{}` lies outside its row", col.name)),
        }
    }
}

/// The value of a column in a row.
fn value(pages: &Pages<'_>, layout: &Layout<'_>, col: &ColumnDef, caps: &Caps) -> Result<Value> {
    if col.ty == ColumnType::Bool {
        return Ok(Value::Bool(layout.bit(col.number)));
    }
    if !layout.bit(col.number) {
        return Ok(Value::Null);
    }
    match col.ty {
        ColumnType::Ole => return Ok(unsupported("OLE Object")),
        ColumnType::Complex => return Ok(unsupported("Attachment and multi-value")),
        ColumnType::ExtendedDateTime => return Ok(unsupported("Date/Time Extended")),
        ColumnType::Unknown(code) => {
            return Ok(Value::Error(format!(
                "BIcraft does not read Access columns of type code 0x{code:02X}"
            )));
        }
        _ => {}
    }
    let bytes = if col.fixed {
        let size = col.ty.fixed_size().unwrap_or(col.length);
        layout.fixed(col, size)?
    } else {
        match layout.variable(col)? {
            Some(b) => b,
            None => return Ok(Value::Null),
        }
    };
    Ok(match col.ty {
        ColumnType::Byte => Value::Byte(bytes.first().copied().unwrap_or_default()),
        ColumnType::Int16 => Value::Int16(i16::from_le_bytes(array(bytes))),
        ColumnType::Int32 => Value::Int32(i32::from_le_bytes(array(bytes))),
        ColumnType::Int64 => Value::Int64(i64::from_le_bytes(array(bytes))),
        ColumnType::Single => Value::Single(f32::from_le_bytes(array(bytes))),
        ColumnType::Double => Value::Double(f64::from_le_bytes(array(bytes))),
        ColumnType::Currency => Value::Currency(i64::from_le_bytes(array(bytes))),
        ColumnType::DateTime => date_time(f64::from_le_bytes(array(bytes))),
        ColumnType::Guid => {
            let b: [u8; 16] = array(bytes);
            // the first three parts are little-endian numbers
            let mut g = b;
            g[..4].reverse();
            g[4..6].reverse();
            g[6..8].reverse();
            Value::Guid(g)
        }
        ColumnType::Decimal { scale, .. } => decimal(bytes, scale),
        ColumnType::Text => Value::Text(text(bytes)),
        ColumnType::Binary => Value::Binary(bytes.to_vec()),
        ColumnType::Memo => match long_value(pages, bytes, caps)? {
            Ok(b) => Value::Text(text(&b)),
            Err(why) => Value::Error(why),
        },
        _ => Value::Null,
    })
}

fn unsupported(what: &str) -> Value {
    Value::Error(format!("BIcraft does not read Access {what} columns"))
}

/// The first `N` bytes (zeros past the end: the callers' slices have the type's size).
fn array<const N: usize>(b: &[u8]) -> [u8; N] {
    let mut out = [0u8; N];
    for (o, v) in out.iter_mut().zip(b) {
        *o = *v;
    }
    out
}

/// An Access date: whole days since 1899-12-30, the fraction's absolute value the time of day.
pub(crate) fn date_time(days: f64) -> Value {
    // years 100 to 9999, as Access allows
    if !days.is_finite() || days.abs() > 3_000_000.0 {
        return Value::Error(format!("The Access date {days} is out of range."));
    }
    let whole = days.trunc();
    let time = ((days.abs() % 1.0) * MS_PER_DAY).round();
    Value::DateTime(whole as i64 * 86_400_000 + time as i64)
}

/// A decimal: a sign byte, then the 96-bit (stored as 128-bit) magnitude as four little-endian
/// 32-bit words, the most significant first.
fn decimal(b: &[u8], scale: u8) -> Value {
    let negative = b.first().is_some_and(|s| *s != 0);
    let mut magnitude = 0u128;
    for w in 0..4 {
        let word = u32_at(b, 1 + 4 * w).unwrap_or_default();
        magnitude = (magnitude << 32) | u128::from(word);
    }
    Value::Decimal {
        magnitude,
        scale,
        negative,
    }
}

/// UTF-16LE text (an odd last byte ignored, broken surrogates replaced).
pub(crate) fn utf16(b: &[u8]) -> String {
    let units: Vec<u16> = b
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    String::from_utf16_lossy(&units)
}

/// A text value: UTF-16LE, or after the marker `FF FE` the engine's Unicode compression, where a
/// zero byte switches between one byte per character (the low byte, high byte zero) and two.
pub(crate) fn text(b: &[u8]) -> String {
    let Some(rest) = b.strip_prefix(&[0xFF, 0xFE]) else {
        return utf16(b);
    };
    let mut out = String::with_capacity(rest.len());
    let mut compressed = true;
    for segment in rest.split(|byte| *byte == 0) {
        if compressed {
            out.extend(segment.iter().map(|c| char::from(*c)));
        } else {
            out.push_str(&utf16(segment));
        }
        compressed = !compressed;
    }
    out
}

/// The bytes of a long value from its 12-byte reference: inline, one row elsewhere, or a chain
/// of rows. The inner `Err` is a cell-level reason (a value over the cap stops the read).
fn long_value(pages: &Pages<'_>, def: &[u8], caps: &Caps) -> Result<std::result::Result<Vec<u8>, String>> {
    let Some(head) = u32_at(def, 0) else {
        return Ok(Err("A long value's reference is shorter than its length.".into()));
    };
    let len = (head & LONG_VALUE_LENGTH) as usize;
    if len > caps.max_value_bytes {
        return Err(Error::Limit(format!(
            "a long value takes {len} bytes, more than {}",
            caps.max_value_bytes
        )));
    }
    if head & LONG_VALUE_INLINE != 0 {
        let data = def.get(LONG_VALUE_DEF..).unwrap_or_default();
        return Ok(Ok(data.get(..len).unwrap_or(data).to_vec()));
    }
    if def.len() != LONG_VALUE_DEF {
        return Ok(Err("A long value's reference has the wrong size.".into()));
    }
    let Some((mut page, mut r)) = page::row_pointer(def, 4) else {
        return Ok(Err("A long value's reference is cut.".into()));
    };
    if head & LONG_VALUE_ONE_ROW != 0 {
        let row = pages.row(page, r)?;
        return Ok(Ok(row.get(..len).unwrap_or(row).to_vec()));
    }
    let mut out = Vec::with_capacity(len.min(1 << 20));
    let mut hops = 0usize;
    while out.len() < len {
        hops += 1;
        if hops > pages.count() || page == 0 {
            return Ok(Err("A long value's chain of pages ends before its length.".into()));
        }
        let row = pages.row(page, r)?;
        let Some((next_page, next_r)) = page::row_pointer(row, 0) else {
            return Ok(Err("A long value's row is shorter than its pointer.".into()));
        };
        let chunk = row.get(4..).unwrap_or_default();
        let take = chunk.len().min(len - out.len());
        out.extend_from_slice(chunk.get(..take).unwrap_or_default());
        (page, r) = (next_page, next_r);
    }
    Ok(Ok(out))
}
