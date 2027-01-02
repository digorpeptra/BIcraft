//! The result files of a statement asked for as `ARROW_STREAM` → the values the connector gives:
//! the same as by `JSON_ARRAY`, whatever the type (`docs/formats/databricks-results.md`).
//!
//! Role: convert arrow value
//!
//! The file is read by `bicraft-data`'s own Arrow reader. A type the documentation does not say
//! how Arrow holds as the JSON text does (nested values, intervals, `VARIANT`) is not read here:
//! the statement is asked again as JSON ([`Unread::Shape`]).

use std::fmt::Write as _;

use bicraft_data::arrow::{ArrowError, ArrowType, BatchView, Caps, CellRef, Field, read_batches};
use bicraft_data::connect::{
    ColumnChunks, ConnectError, ConnectErrorKind, RemoteColumn, RemoteType, RemoteValue, ValueWriter,
};
use bicraft_locale::calendar::civil_from_days;
use serde_json::Value;

use crate::types;

/// The ticks of 100 ns, which an Arrow moment is read in, of a millisecond.
const TICKS_PER_MS: i64 = 10_000;
const MS_PER_DAY: i64 = 86_400_000;

/// Why a file was not read.
#[derive(Debug)]
pub(crate) enum Unread {
    /// Arrow holds the values in a way this reader does not take for the JSON ones: they are to
    /// be asked for as JSON.
    Shape(String),
    Error(ConnectError),
}

impl From<ConnectError> for Unread {
    fn from(e: ConnectError) -> Self {
        Unread::Error(e)
    }
}

impl From<ArrowError> for Unread {
    fn from(e: ArrowError) -> Self {
        let kind = match e {
            ArrowError::Unsupported(m) => return Unread::Shape(m),
            ArrowError::Limit(_) => ConnectErrorKind::Limit,
            ArrowError::Malformed(_) => ConnectErrorKind::Network,
        };
        Unread::Error(ConnectError::new(kind, format!("Databricks: a result file: {e}")))
    }
}

/// Where the rows of a file go: its values in column order, then the row's end.
pub(crate) trait RowWriter: ValueWriter {
    fn row_done(&mut self) -> Result<(), ConnectError>;
}

impl RowWriter for ColumnChunks<'_> {
    fn row_done(&mut self) -> Result<(), ConnectError> {
        self.end_row()
    }
}

/// Rows kept as values.
#[derive(Default)]
pub(crate) struct Kept {
    pub rows: Vec<Vec<RemoteValue>>,
    row: Vec<RemoteValue>,
}

impl ValueWriter for Kept {
    fn value(&mut self, v: RemoteValue) {
        self.row.push(v);
    }
}

impl RowWriter for Kept {
    fn row_done(&mut self) -> Result<(), ConnectError> {
        let next = Vec::with_capacity(self.row.len());
        self.rows.push(std::mem::replace(&mut self.row, next));
        Ok(())
    }
}

/// Most decimal places of an amount: `DECIMAL` has 38 digits at most.
const MOST_PLACES: i32 = 38;

/// Whether Arrow holds the values of type `ty` in columns of type `t`, or their text.
fn holds(t: &ArrowType, ty: RemoteType) -> bool {
    match t {
        ArrowType::Null => true,
        // a binary value's text could be of several forms
        ArrowType::Utf8 { .. } => ty != RemoteType::Binary,
        ArrowType::Bool => ty == RemoteType::Logical,
        ArrowType::Int { .. } => matches!(
            ty,
            RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32 | RemoteType::Int64
        ),
        ArrowType::Float { bits: 32 } => ty == RemoteType::Single,
        ArrowType::Float { bits: 64 } => ty == RemoteType::Double,
        // (each value is written with every one of its places)
        ArrowType::Decimal { scale, .. } => ty == RemoteType::Decimal && *scale <= MOST_PLACES,
        ArrowType::Date { .. } => ty == RemoteType::Date,
        ArrowType::Timestamp { .. } => ty == RemoteType::DateTime,
        ArrowType::Binary { .. } | ArrowType::FixedBinary { .. } => ty == RemoteType::Binary,
        ArrowType::Float { .. } | ArrowType::Time { .. } | ArrowType::Duration { .. } => false,
    }
}

fn check(fields: &[Field], columns: &[RemoteColumn]) -> Result<(), Unread> {
    if fields.len() != columns.len() {
        return Err(Unread::Error(ConnectError::new(
            ConnectErrorKind::Network,
            format!(
                "Databricks: a result file has {} columns, the statement {}",
                fields.len(),
                columns.len()
            ),
        )));
    }
    match fields.iter().zip(columns).find(|(f, c)| !holds(&f.ty, c.ty)) {
        Some((_, c)) => Err(Unread::Shape(format!(
            "column `{}` has another type in the result file than in the statement",
            c.name
        ))),
        None => Ok(()),
    }
}

/// Writes the rows of the Arrow stream `bytes` to `out`, at most `max_rows`, their texts and
/// binary values at most `max_bytes` in all; how many rows. `offset`: the rows of the result
/// before them, for the errors.
pub(crate) fn write_rows(
    bytes: &[u8],
    columns: &[RemoteColumn],
    offset: u64,
    max_rows: usize,
    max_bytes: usize,
    out: &mut dyn RowWriter,
) -> Result<usize, Unread> {
    let caps = Caps {
        max_rows,
        max_columns: columns.len().max(1),
        max_bytes,
    };
    let mut rows = 0usize;
    let mut spent = 0usize;
    let mut scratch = String::new();
    let mut checked = false;
    let fields = read_batches(bytes, &caps, |fields, batch: &BatchView<'_>| {
        if !checked {
            check(fields, columns)?;
            checked = true;
        }
        for row in 0..batch.rows() {
            for (i, c) in columns.iter().enumerate() {
                let cell = batch.cell(i, row)?;
                spent = spent.saturating_add(match cell {
                    CellRef::Text(t) => t.len(),
                    CellRef::Bytes(b) => b.len(),
                    _ => 0,
                });
                if spent > max_bytes {
                    return Err(Unread::Error(ConnectError::new(
                        ConnectErrorKind::Limit,
                        format!("Databricks: a result file holds more than {max_bytes} bytes of texts"),
                    )));
                }
                write(cell, c.ty, out, &mut scratch).map_err(|e| {
                    let at = offset.saturating_add(u64::try_from(rows).unwrap_or(u64::MAX));
                    ConnectError::new(
                        ConnectErrorKind::DataSource,
                        format!(
                            "Databricks: column `{}`, row {}: {e}",
                            c.name,
                            at.saturating_add(1)
                        ),
                    )
                })?;
            }
            out.row_done()?;
            rows = rows.saturating_add(1);
        }
        Ok::<(), Unread>(())
    })?;
    if !checked {
        check(&fields, columns)?;
    }
    Ok(rows)
}

/// Writes one value of a column of type `ty`, as [`types::value`] reads its JSON text.
fn write(
    cell: CellRef<'_>,
    ty: RemoteType,
    out: &mut dyn RowWriter,
    scratch: &mut String,
) -> Result<(), String> {
    let bad = |cell: CellRef<'_>| {
        let shown = format!("{cell:?}");
        format!(
            "unexpected {ty:?} value `{}`",
            bicraft_data::remote_sql::short(&shown)
        )
    };
    let v = match (cell, ty) {
        (CellRef::Null, _) => RemoteValue::Null,
        (CellRef::Text(t), RemoteType::Text | RemoteType::Any) => {
            out.text(t);
            return Ok(());
        }
        (CellRef::Text(t), _) => types::value(&Value::String(t.to_string()), ty)?,
        (CellRef::Bool(b), RemoteType::Logical) => RemoteValue::Logical(b),
        (CellRef::Int(i), RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32 | RemoteType::Int64) => {
            RemoteValue::Int(i64::try_from(i).map_err(|_| bad(cell))?)
        }
        (CellRef::Float(x), RemoteType::Double) => RemoteValue::Double(x),
        (CellRef::Float(x), RemoteType::Single) => RemoteValue::Double(single(x, scratch)),
        (CellRef::Decimal { unscaled, scale }, RemoteType::Decimal) => {
            decimal(unscaled, scale, scratch);
            out.decimal(scratch);
            return Ok(());
        }
        (CellRef::Date(d), RemoteType::Date) => {
            let (year, month, day) = civil(d).ok_or_else(|| bad(cell))?;
            RemoteValue::Date { year, month, day }
        }
        (CellRef::Timestamp(ticks), RemoteType::DateTime) => {
            let ms = ticks.div_euclid(TICKS_PER_MS);
            let (year, month, day) = civil(ms.div_euclid(MS_PER_DAY)).ok_or_else(|| bad(cell))?;
            RemoteValue::DateTime {
                year,
                month,
                day,
                millis: u32::try_from(ms.rem_euclid(MS_PER_DAY)).map_err(|_| bad(cell))?,
            }
            .finer(u16::try_from(ticks.rem_euclid(TICKS_PER_MS)).unwrap_or(0))
        }
        (CellRef::Bytes(b), RemoteType::Binary) => RemoteValue::Binary(b.to_vec()),
        _ => return Err(bad(cell)),
    };
    out.value(v);
    Ok(())
}

/// The day `days` after 1970-01-01, of the years a JSON date can be written with (four digits).
fn civil(days: i64) -> Option<(i32, u8, u8)> {
    // years 0 to 9999, before any arithmetic on a hostile number
    if !(-719_528..=2_932_896).contains(&days) {
        return None;
    }
    let (y, m, d) = civil_from_days(days);
    Some((
        i32::try_from(y).ok()?,
        u8::try_from(m).ok()?,
        u8::try_from(d).ok()?,
    ))
}

/// The double a `FLOAT`'s shortest text reads as (0.1, not 0.10000000149011612): what its JSON
/// text gives.
fn single(x: f64, scratch: &mut String) -> f64 {
    // whole numbers a single holds exactly have the same text in both
    if !x.is_finite() || (x.fract() == 0.0 && x.abs() < 16_777_216.0) {
        return x;
    }
    scratch.clear();
    let _ = write!(scratch, "{}", x as f32);
    scratch.parse().unwrap_or(x)
}

/// `unscaled / 10^scale` as text with `scale` decimal places.
fn decimal(unscaled: i128, scale: u32, scratch: &mut String) {
    scratch.clear();
    if unscaled < 0 {
        scratch.push('-');
    }
    let scale = usize::try_from(scale).unwrap_or(usize::MAX).min(10_000);
    // at least one digit before the point
    let _ = write!(
        scratch,
        "{:0width$}",
        unscaled.unsigned_abs(),
        width = scale.saturating_add(1)
    );
    if scale > 0 {
        scratch.insert(scratch.len().saturating_sub(scale), '.');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_and_singles_have_the_text_of_their_json() {
        let mut s = String::new();
        for (unscaled, scale, text) in [
            (-1250i128, 2, "-12.50"),
            (1, 2, "0.01"),
            (0, 0, "0"),
            (-7, 0, "-7"),
            (
                99_999_999_999_999_999_999_999_999_999_999_999_999,
                38,
                "0.99999999999999999999999999999999999999",
            ),
            (i128::MIN, 1, "-17014118346046923173168730371588410572.8"),
        ] {
            decimal(unscaled, scale, &mut s);
            assert_eq!(s, text);
        }
        for x in [0.1f32, -3.4028235e38, 1.0e-45, 16_777_216.0, 1.5, 0.0] {
            let json: f64 = x.to_string().parse().unwrap();
            assert_eq!(single(f64::from(x), &mut s), json, "{x}");
        }
        assert_eq!(civil(-719_528), Some((0, 1, 1)));
        assert_eq!(civil(2_932_896), Some((9999, 12, 31)));
        assert_eq!((civil(2_932_897), civil(i64::MIN)), (None, None));
    }
}
