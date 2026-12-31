//! The columns a connector writes the values of a streamed answer into as it decodes them
//! (`docs/formats/data-sources.md`, *Connectors*, streamed reads; G139).
//!
//! Role: convert connector value (streaming)
//!
//! [`ColumnChunks`] takes each value from the connector's decoder, in row order and column
//! order, and converts it as the streamed load does (`fastremote`: the value as the evaluator
//! sees it, then the load's cell and the column type's coercion, for a plain number, text or
//! date without an M value). A column of a declared type keeps its rows packed
//! ([`crate::Values`]): whole numbers, doubles, currency and dates as one machine number per
//! row, text and logical values as their distinct values and one code per row, a text looked up
//! by its bytes so a repeated one is never copied. The first value of a chunk that does not load
//! that way (an error value, a value the conversion refuses, any other kind) turns its column
//! into one value per row for the general path, for that chunk. Full chunks go to the receiver
//! as the rows arrive. A column of no type is packed too, in the type of its values so far
//! ([`Filled`]): its own is known once every row is read.

use bicraft_vertipaq::{CodedColumn, TextRows};

use super::fastremote;
use super::packed::Filled;
use super::remote;
use crate::connect::{CHUNK_ROWS, ConnectError, ConnectErrorKind, RemoteColumn, RemoteType, RemoteValue};
use crate::value::{self as cv, Coercion};
use crate::{CellValue, DataType, Values};

/// Receives the values a connector decodes, one by one, without a [`RemoteValue`] for a text or a
/// decimal (G139). Implemented by [`ColumnChunks`] (each value into its column), by
/// `Option<RemoteValue>` (the last value written) and by `Vec<RemoteValue>` (each value
/// appended), so one decoder serves every reader.
pub trait ValueWriter {
    /// One value.
    fn value(&mut self, v: RemoteValue);
    /// A text value ([`RemoteValue::Text`]).
    fn text(&mut self, t: &str) {
        self.value(RemoteValue::Text(t.to_string()));
    }
    /// A decimal number as exact text ([`RemoteValue::Decimal`]).
    fn decimal(&mut self, t: &str) {
        self.value(RemoteValue::Decimal(t.to_string()));
    }
    /// The decimal number `units` / 10^`scale`, written without its text; `false` when it is to be given to
    /// [`ValueWriter::decimal`] instead: nothing was written.
    fn scaled(&mut self, _units: i64, _scale: u32) -> bool {
        false
    }
    /// The date and time `millis` milliseconds into the day `day` (counted from 1970-01-01), or that date alone
    /// (0), written without its year and month; `false` when it is to be given to [`ValueWriter::value`]
    /// instead: nothing was written.
    fn moment(&mut self, _day: i64, _millis: u32) -> bool {
        false
    }
}

impl ValueWriter for Option<RemoteValue> {
    fn value(&mut self, v: RemoteValue) {
        *self = Some(v);
    }
}

impl ValueWriter for Vec<RemoteValue> {
    fn value(&mut self, v: RemoteValue) {
        self.push(v);
    }
}

/// What [`crate::connect::Source::fetch_columns`] hands over: rows as
/// [`crate::connect::Source::fetch_chunked`] reads them, or consecutive rows by column.
pub enum Handed {
    Rows(crate::connect::RemoteRows),
    Columns(ColumnChunk),
}

/// Consecutive rows of an answer by column, built by [`ColumnChunks`].
pub struct ColumnChunk {
    pub(crate) columns: Vec<RemoteColumn>,
    pub(crate) values: Vec<Built>,
    pub(crate) rows: usize,
}

impl ColumnChunk {
    /// Rows a connector handed over as values, by column, as [`ColumnChunks`] writes them into
    /// columns of the types `declared`.
    pub(super) fn of_rows(
        rows: crate::connect::RemoteRows,
        declared: &[Option<DataType>],
        steps: &Stepped,
        max_text: usize,
    ) -> Self {
        let count = rows.rows.len();
        let of = |(d, c): (&Option<DataType>, &RemoteColumn)| Col {
            stepped: steps.of(&c.name).is_some(),
            ..Col::new(*d, count)
        };
        let mut cols: Vec<Col> = declared.iter().zip(&rows.columns).map(of).collect();
        for row in rows.rows {
            for (col, v) in cols.iter_mut().zip(row) {
                col.value(v, max_text);
            }
        }
        ColumnChunk {
            columns: rows.columns,
            values: cols.into_iter().map(|c| c.built).collect(),
            rows: count,
        }
    }

    /// The answer's columns.
    pub fn columns(&self) -> &[RemoteColumn] {
        &self.columns
    }

    /// Rows.
    pub fn row_count(&self) -> usize {
        self.rows
    }

    /// Whether column `i` holds its rows packed (every value loaded without the general path).
    pub fn is_packed(&self, i: usize) -> bool {
        matches!(self.values.get(i), Some(Built::Packed(_)))
    }
}

/// The rows of one column of a [`ColumnChunk`].
pub(crate) enum Built {
    /// Converted and coerced to the column's declared type.
    Packed(Values),
    /// Converted, of a column of no type.
    Untyped(Box<Filled>),
    /// One value per row for the general path.
    Mixed(Vec<Pending>),
}

/// A value of a [`Built::Mixed`] column.
pub(crate) enum Pending {
    /// Converted (`fastremote::direct`), not coerced.
    Cell(CellValue),
    /// For the general path (an M value, then the load's cell).
    Raw(RemoteValue),
}

/// The columns M gives no type but the one a step writes (the aggregates of a group, the values of
/// an unpivot): a load takes that one, or the one their values have. One entry for each column,
/// `None` for one of the source's type.
#[derive(Debug, Clone, Default)]
pub(super) struct Untyped(
    pub(super) Vec<Option<Made>>,
    /// The decimal columns read as a currency, to its last digit, where M's number is a double
    /// ([`crate::SourceOptions::currencies`]).
    pub(super) Vec<String>,
);

/// One of them.
#[derive(Debug, Clone, Default)]
pub(super) struct Made {
    /// A sum, a double in M ([`as_sum`]).
    pub(super) sum: bool,
    /// The type a load gives the column; `None`: its values'.
    pub(super) given: Option<DataType>,
}

impl Untyped {
    fn made(&self, i: usize) -> Option<&Made> {
        self.0.get(i).and_then(Option::as_ref)
    }

    /// Whether column `i` is one of them.
    fn holds(&self, i: usize) -> bool {
        self.made(i).is_some()
    }

    fn sum(&self, i: usize) -> bool {
        self.made(i).is_some_and(|m| m.sum)
    }

    /// The type a load gives column `i`, one of them.
    fn declared(&self, i: usize) -> Option<DataType> {
        self.made(i).and_then(|m| m.given)
    }

    fn types(&self, columns: &mut [RemoteColumn]) {
        for (i, c) in columns.iter_mut().enumerate() {
            if self.holds(i) {
                c.ty = RemoteType::Any;
            }
        }
    }

    /// Rows read as values, their columns and sums as [`ColumnChunks`] hands them over.
    pub(super) fn rows(&self, rows: &mut crate::connect::RemoteRows) {
        self.types(&mut rows.columns);
        if self.0.iter().flatten().any(|m| m.sum) {
            for row in &mut rows.rows {
                for (i, v) in row.iter_mut().enumerate() {
                    if self.sum(i) {
                        *v = as_sum(std::mem::replace(v, RemoteValue::Null));
                    }
                }
            }
        }
    }
}

/// The columns a type step of the query converts, by name, and the types a load gives them
/// (`fastremote::typed`): their values are left to the general path, which converts them, but for blanks and
/// for the numbers whose currency is the same number.
#[derive(Debug, Clone, Default)]
pub(crate) struct Stepped(pub(super) std::sync::Arc<Vec<(String, DataType)>>);

impl Stepped {
    fn of(&self, name: &str) -> Option<DataType> {
        self.0.iter().find(|(n, _)| n == name).map(|(_, t)| *t)
    }
}

/// Ten-thousandths past which a currency is left to the conversion, which knows where they end.
const MOST: i64 = 9_000_000_000_000_000_000;

/// The number `units` / 10^`scale` as a currency's ten-thousandths, when it has no more decimals.
fn ten_thousandths(units: i64, scale: u32) -> Option<i64> {
    let more = 10i64.checked_pow(4u32.checked_sub(scale)?)?;
    let cents = units.checked_mul(more)?;
    (-MOST..=MOST).contains(&cents).then_some(cents)
}

/// A sum the source made exactly as M's `List.Sum` gives it, a double.
fn as_sum(v: RemoteValue) -> RemoteValue {
    match v {
        RemoteValue::Int(i) => RemoteValue::Double(i as f64),
        RemoteValue::Decimal(t) => match t.trim().parse::<f64>() {
            Ok(x) => RemoteValue::Double(x),
            Err(_) => RemoteValue::Decimal(t),
        },
        v => v,
    }
}

/// A column being written: its declared type and rows.
struct Col {
    declared: Option<DataType>,
    /// A sum of a group ([`Untyped`]).
    sum: bool,
    /// A type step converts its values ([`Stepped`]).
    stepped: bool,
    built: Built,
}

const STRICT: Coercion = Coercion {
    parse_text: false,
    format_text: false,
};

impl Col {
    /// A column expecting `rows` rows.
    fn new(declared: Option<DataType>, rows: usize) -> Self {
        let packed = match declared {
            Some(DataType::Int64) => Some(Values::Int {
                values: Vec::with_capacity(rows),
                blank: Vec::new(),
            }),
            Some(DataType::Double) => Some(Values::Real {
                values: Vec::with_capacity(rows),
                blank: Vec::new(),
            }),
            Some(DataType::Decimal) => Some(Values::Decimal {
                values: Vec::with_capacity(rows),
                blank: Vec::new(),
            }),
            Some(DataType::DateTime) => Some(Values::DateTime {
                values: Vec::with_capacity(rows),
                blank: Vec::new(),
            }),
            Some(DataType::String) => Some(Values::Texts(TextRows::with_capacity(rows))),
            Some(DataType::Boolean) => Some(Values::Coded(CodedColumn::with_capacity(rows))),
            _ => None,
        };
        Col {
            declared,
            sum: false,
            stepped: false,
            built: match packed {
                Some(p) => Built::Packed(p),
                None if declared.is_none() => Built::Untyped(Box::new(Filled::new(None, true))),
                None => Built::Mixed(Vec::new()),
            },
        }
    }

    fn len(&self) -> usize {
        match &self.built {
            Built::Packed(p) => p.len(),
            Built::Untyped(f) => f.len(),
            Built::Mixed(m) => m.len(),
        }
    }

    /// Appends a value for the general path; the column holds one value per row from now on.
    fn push_pending(&mut self, v: Pending) {
        let cells = match &mut self.built {
            Built::Packed(p) => Some(std::mem::replace(p, Values::Cells(Vec::new())).into_cells()),
            Built::Untyped(f) => Some(std::mem::replace(&mut **f, Filled::new(None, true)).into_cells()),
            Built::Mixed(_) => None,
        };
        if let Some(cells) = cells {
            let mut m = Vec::with_capacity(CHUNK_ROWS.max(cells.len()));
            m.extend(cells.into_iter().map(Pending::Cell));
            self.built = Built::Mixed(m);
        }
        if let Built::Mixed(m) = &mut self.built {
            m.push(v);
        }
    }

    /// A converted value: packed when its coerced value fits the packed rows.
    fn cell(&mut self, c: CellValue) {
        let c = match (&mut self.built, self.declared) {
            (Built::Packed(p), Some(t)) => {
                let coerced = if cv::fits(&c, t) {
                    Ok(c)
                } else {
                    // kept for the general path's error when the coercion refuses it
                    let kept = c.clone();
                    cv::coerce(c, t, STRICT).map_err(|_| kept)
                };
                match coerced.map(|v| pack(p, v)) {
                    Ok(Ok(())) => return,
                    Ok(Err(c)) | Err(c) => c,
                }
            }
            (Built::Untyped(f), _) => return f.push(c),
            _ => c,
        };
        self.push_pending(Pending::Cell(c));
    }

    /// A source's value, a text of at most `max_text` bytes taken as it is.
    fn value(&mut self, v: RemoteValue, max_text: usize) {
        if self.stepped {
            return self.unconverted(v);
        }
        let v = if self.sum { as_sum(v) } else { v };
        // a whole number of at most 15 digits into a whole-number column: the number its
        // conversion (an M double) and the column's coercion give back, without them
        if let RemoteValue::Int(i) = v
            && (-fastremote::WHOLE..=fastremote::WHOLE).contains(&i)
            && self.declared == Some(DataType::Int64)
            && let Built::Packed(Values::Int { values, blank }) = &mut self.built
        {
            values.push(i);
            if !blank.is_empty() {
                blank.push(false);
            }
            return;
        }
        match fastremote::direct(v, self.declared, max_text) {
            Ok(c) => self.cell(c),
            Err(v) => self.raw(v),
        }
    }

    /// A value a type step converts: a blank stays one, a number of at most four decimals is the same
    /// currency, and the general path converts any other.
    fn unconverted(&mut self, v: RemoteValue) {
        let currency = self.declared == Some(DataType::Decimal);
        let same = match &v {
            RemoteValue::Null => Some(CellValue::Null),
            RemoteValue::Int(i) if currency && (-fastremote::WHOLE..=fastremote::WHOLE).contains(i) => {
                ten_thousandths(*i, 0).map(CellValue::Decimal)
            }
            RemoteValue::Decimal(t) if currency => fastremote::decimal_cell(t, self.declared)
                .filter(|c| matches!(c, CellValue::Decimal(n) if (-MOST..=MOST).contains(n))),
            _ => None,
        };
        match same {
            Some(c) => self.cell(c),
            None => self.raw(v),
        }
    }

    fn raw(&mut self, v: RemoteValue) {
        self.push_pending(Pending::Raw(v));
    }
}

/// Appends a coerced value to packed rows; the value back when they hold another kind.
fn pack(p: &mut Values, v: CellValue) -> Result<(), CellValue> {
    fn num<T: Copy + Default>(values: &mut Vec<T>, blank: &mut Vec<bool>, v: Option<T>) {
        match v {
            Some(x) => {
                values.push(x);
                if !blank.is_empty() {
                    blank.push(false);
                }
            }
            None => {
                if blank.is_empty() {
                    blank.resize(values.len(), false);
                }
                values.push(T::default());
                blank.push(true);
            }
        }
    }
    match (p, v) {
        (Values::Int { values, blank }, CellValue::Int(i)) => num(values, blank, Some(i)),
        (Values::Int { values, blank }, CellValue::Null) => num(values, blank, None),
        (Values::Decimal { values, blank }, CellValue::Decimal(i)) => num(values, blank, Some(i)),
        (Values::Decimal { values, blank }, CellValue::Null) => num(values, blank, None),
        (Values::Real { values, blank }, CellValue::Real(x)) => num(values, blank, Some(x)),
        (Values::Real { values, blank }, CellValue::Null) => num(values, blank, None),
        (Values::DateTime { values, blank }, CellValue::DateTime(x)) => num(values, blank, Some(x)),
        (Values::DateTime { values, blank }, CellValue::Null) => num(values, blank, None),
        (Values::Texts(rows), CellValue::Text(t)) => {
            return if rows.push(&t) {
                Ok(())
            } else {
                Err(CellValue::Text(t))
            };
        }
        (Values::Texts(rows), CellValue::Null) => rows.push_blank(),
        (Values::Coded(c), v @ (CellValue::Bool(_) | CellValue::Null)) => {
            return c.push(v.clone()).map_err(|_| v);
        }
        (_, v) => return Err(v),
    }
    Ok(())
}

/// Gathers the values a connector decodes into chunks of [`CHUNK_ROWS`] rows by column, handed
/// to the receiver as they fill (see the module). The connector calls [`ColumnChunks::begin`]
/// with the answer's columns, writes each row's values in column order
/// ([`ValueWriter`]) and ends it with [`ColumnChunks::end_row`] once it counts the row, then
/// [`ColumnChunks::finish`] with the columns it read.
pub struct ColumnChunks<'a> {
    max_text: usize,
    /// The rows a chunk is given room for.
    room: usize,
    out: &'a mut dyn FnMut(Handed) -> Result<(), ConnectError>,
    /// The columns M gives no type ([`ColumnChunks::untyped`]).
    untyped: Untyped,
    /// Those a type step converts ([`ColumnChunks::stepped`]).
    steps: Stepped,
    columns: Vec<RemoteColumn>,
    started: bool,
    cols: Vec<Col>,
    /// The next column of the row being written (past the width: values the row has too many).
    at: usize,
    /// Rows complete in the current chunk.
    rows: usize,
    sent: bool,
    failed: bool,
}

/// Makes the chunks of some rows of an answer on any thread ([`ColumnChunks::maker`]).
#[derive(Clone)]
pub struct ChunkMaker {
    max_text: usize,
    untyped: Untyped,
    steps: Stepped,
    columns: Vec<RemoteColumn>,
}

/// Chunks made by a [`ChunkMaker`], for [`ColumnChunks::hand_made`].
pub struct MadeChunks(Vec<Handed>);

impl MadeChunks {
    /// Their rows.
    pub fn row_count(&self) -> usize {
        let rows = self.0.iter().map(|h| match h {
            Handed::Rows(r) => r.rows.len(),
            Handed::Columns(c) => c.row_count(),
        });
        rows.fold(0, usize::saturating_add)
    }
}

impl ChunkMaker {
    /// Hands `out` each chunk of the rows `write` writes as it fills, on this thread.
    pub fn each(
        &self,
        out: &mut dyn FnMut(MadeChunks) -> Result<(), ConnectError>,
        write: impl FnOnce(&mut ColumnChunks<'_>) -> Result<(), ConnectError>,
    ) -> Result<(), ConnectError> {
        let mut give = |h: Handed| out(MadeChunks(vec![h]));
        let mut rows = ColumnChunks::new(self.max_text, &mut give)
            .untyped(self.untyped.clone())
            .stepped(self.steps.clone());
        rows.begin(&self.columns)?;
        write(&mut rows)?;
        rows.hand_over()
    }

    /// The chunks of the `count` rows `write` writes, each ended ([`ColumnChunks::end_row`]).
    pub fn make(
        &self,
        count: usize,
        write: impl FnOnce(&mut ColumnChunks<'_>) -> Result<(), ConnectError>,
    ) -> Result<MadeChunks, ConnectError> {
        let mut made = Vec::new();
        let mut keep = |h: Handed| {
            made.push(h);
            Ok(())
        };
        let mut rows = ColumnChunks::new(self.max_text, &mut keep)
            .untyped(self.untyped.clone())
            .stepped(self.steps.clone());
        rows.room = count.min(CHUNK_ROWS);
        rows.begin(&self.columns)?;
        write(&mut rows)?;
        rows.finish(Vec::new())?;
        Ok(MadeChunks(made))
    }
}

impl<'a> ColumnChunks<'a> {
    /// What makes the chunks of the rows that follow on other threads, once [`ColumnChunks::begin`] was
    /// called: they are handed over by [`ColumnChunks::hand_made`], in the rows' order.
    pub fn maker(&self) -> ChunkMaker {
        ChunkMaker {
            max_text: self.max_text,
            untyped: self.untyped.clone(),
            steps: self.steps.clone(),
            columns: self.columns.clone(),
        }
    }

    /// Hands `made` over after the rows written so far.
    pub fn hand_made(&mut self, made: MadeChunks) -> Result<(), ConnectError> {
        self.hand_over()?;
        for h in made.0 {
            self.sent = true;
            let r = (self.out)(h);
            self.failed |= r.is_err();
            r?;
        }
        Ok(())
    }

    /// Writes texts of at most `max_text` bytes as they are (a longer one takes the general
    /// path, which refuses it as the evaluator does).
    pub fn new(max_text: usize, out: &'a mut dyn FnMut(Handed) -> Result<(), ConnectError>) -> Self {
        Self {
            max_text,
            room: CHUNK_ROWS,
            out,
            untyped: Untyped::default(),
            steps: Stepped::default(),
            columns: Vec::new(),
            started: false,
            cols: Vec::new(),
            at: 0,
            rows: 0,
            sent: false,
            failed: false,
        }
    }

    /// The columns `of` names are handed over as of no type, their values as an M column of the
    /// type the grouping gives them, or of type `any`, holds them.
    pub(super) fn untyped(mut self, of: Untyped) -> Self {
        self.untyped = of;
        self
    }

    /// The columns a type step of the query converts: of the types it gives them.
    pub(super) fn stepped(mut self, steps: Stepped) -> Self {
        self.steps = steps;
        self
    }

    /// The answer's columns, before its first value. Other columns than before start a new
    /// chunk (the receiver refuses chunks of different columns).
    pub fn begin(&mut self, columns: &[RemoteColumn]) -> Result<(), ConnectError> {
        if self.started && self.columns == columns {
            return Ok(());
        }
        if self.started && self.rows > 0 {
            self.send()?;
        }
        self.columns = columns.to_vec();
        self.cols = self.fresh();
        self.at = 0;
        self.rows = 0;
        self.started = true;
        Ok(())
    }

    fn fresh(&self) -> Vec<Col> {
        self.columns
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let step = self.steps.of(&c.name);
                let declared = if step.is_some() {
                    step
                } else if self.untyped.holds(i) {
                    self.untyped.declared(i)
                } else if c.ty == RemoteType::Decimal && self.untyped.1.contains(&c.name) {
                    Some(DataType::Decimal)
                } else {
                    super::column_type(&remote::column_of(c).ty).ok().flatten()
                };
                Col {
                    sum: self.untyped.sum(i),
                    stepped: step.is_some(),
                    ..Col::new(declared, self.room)
                }
            })
            .collect()
    }

    fn col(&mut self) -> Option<&mut Col> {
        let at = self.at;
        self.at = self.at.saturating_add(1);
        self.cols.get_mut(at)
    }

    /// Ends a row of the columns' width; a full chunk is handed over.
    pub fn end_row(&mut self) -> Result<(), ConnectError> {
        let width = self.columns.len();
        if self.at != width || !self.started {
            return Err(ConnectError::new(
                ConnectErrorKind::Network,
                format!(
                    "the source returned a row of {} values for {width} columns",
                    self.at
                ),
            ));
        }
        self.at = 0;
        self.rows = self.rows.saturating_add(1);
        if self.rows >= CHUNK_ROWS {
            self.send()?;
        }
        Ok(())
    }

    /// Hands the complete rows written so far over now.
    pub fn hand_over(&mut self) -> Result<(), ConnectError> {
        if self.rows > 0 { self.send() } else { Ok(()) }
    }

    /// Rows read whole, as [`crate::connect::Source::fetch_chunked`] hands them over (a
    /// connector that does not write values).
    pub fn rows(&mut self, rows: crate::connect::RemoteRows) -> Result<(), ConnectError> {
        self.sent = true;
        let r = (self.out)(Handed::Rows(rows));
        self.failed |= r.is_err();
        r
    }

    fn send(&mut self) -> Result<(), ConnectError> {
        let fresh = self.fresh();
        let cols = std::mem::replace(&mut self.cols, fresh);
        let rows = std::mem::take(&mut self.rows);
        if cols.iter().any(|c| c.len() != rows) {
            self.failed = true;
            return Err(ConnectError::new(
                ConnectErrorKind::Network,
                "the source returned columns of different lengths",
            ));
        }
        self.sent = true;
        let mut columns = self.columns.clone();
        self.untyped.types(&mut columns);
        let chunk = ColumnChunk {
            columns,
            values: cols.into_iter().map(|c| c.built).collect(),
            rows,
        };
        let r = (self.out)(Handed::Columns(chunk));
        self.failed |= r.is_err();
        r
    }

    /// The last rows (or, when nothing was handed over, the columns alone); `columns` are the
    /// answer's when [`ColumnChunks::begin`] was not called.
    pub fn finish(&mut self, columns: Vec<RemoteColumn>) -> Result<(), ConnectError> {
        if self.at != 0 {
            return Err(ConnectError::new(
                ConnectErrorKind::Network,
                format!(
                    "the source returned a row of {} values for {} columns",
                    self.at,
                    self.columns.len()
                ),
            ));
        }
        if !self.started {
            self.begin(&columns)?;
        }
        if self.rows > 0 || !self.sent {
            self.send()?;
        }
        Ok(())
    }

    /// Whether the receiver refused a chunk (the read was stopped in the middle of an answer).
    pub fn failed(&self) -> bool {
        self.failed
    }
}

/// Whole numbers up to this are doubles, each and exactly.
const EXACT: i64 = 1 << 53;
/// The powers of ten that are doubles exactly, those a scale is.
const TENS: [f64; 19] = [
    1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16, 1e17, 1e18,
];
/// The days, counted from 1970-01-01, of the years 1 to 9999.
const DAYS: std::ops::RangeInclusive<i64> = -719_162..=2_932_896;
/// 1970-01-01 as a cell's day.
const UNIX_DAY: i64 = 25_569;

impl ColumnChunks<'_> {
    /// Appends `v` to the column whose turn it is when it holds packed numbers of the kind `of` finds.
    fn packed(
        &mut self,
        v: f64,
        of: impl FnOnce(&mut Values) -> Option<(&mut Vec<f64>, &mut Vec<bool>)>,
    ) -> bool {
        let Some(Col {
            sum: false,
            stepped: false,
            built: Built::Packed(p),
            ..
        }) = self.cols.get_mut(self.at)
        else {
            return false;
        };
        let Some((values, blank)) = of(p) else {
            return false;
        };
        values.push(v);
        if !blank.is_empty() {
            blank.push(false);
        }
        self.at = self.at.saturating_add(1);
        true
    }
}

impl ValueWriter for ColumnChunks<'_> {
    /// (The quotient of two exact doubles is rounded once, as the text's double is.)
    fn scaled(&mut self, units: i64, scale: u32) -> bool {
        if let Some(Col {
            stepped: true,
            built: Built::Packed(Values::Decimal { values, blank }),
            ..
        }) = self.cols.get_mut(self.at)
        {
            let Some(cents) = ten_thousandths(units, scale) else {
                return false;
            };
            values.push(cents);
            if !blank.is_empty() {
                blank.push(false);
            }
            self.at = self.at.saturating_add(1);
            return true;
        }
        let ten = usize::try_from(scale).ok().and_then(|s| TENS.get(s));
        let Some(ten) = ten.filter(|_| (-EXACT..=EXACT).contains(&units)) else {
            return false;
        };
        self.packed(units as f64 / ten, |p| match p {
            Values::Real { values, blank } => Some((values, blank)),
            _ => None,
        })
    }

    fn moment(&mut self, day: i64, millis: u32) -> bool {
        if !DAYS.contains(&day) || millis >= 86_400_000 {
            return false;
        }
        let cell = cv::ole_value(day.saturating_add(UNIX_DAY), i64::from(millis));
        self.packed(cell, |p| match p {
            Values::DateTime { values, blank } => Some((values, blank)),
            _ => None,
        })
    }

    fn value(&mut self, v: RemoteValue) {
        let max_text = self.max_text;
        let Some(col) = self.col() else {
            return;
        };
        col.value(v, max_text);
    }

    fn text(&mut self, t: &str) {
        let max_text = self.max_text;
        let Some(col) = self.col() else {
            return;
        };
        if col.stepped {
            return col.raw(RemoteValue::Text(t.to_string()));
        }
        if t.len() <= max_text
            && col.declared == Some(DataType::String)
            && let Built::Packed(Values::Texts(rows)) = &mut col.built
            && rows.push(t)
        {
            return;
        }
        match fastremote::direct(RemoteValue::Text(t.to_string()), col.declared, max_text) {
            Ok(c) => col.cell(c),
            Err(v) => col.raw(v),
        }
    }

    fn decimal(&mut self, t: &str) {
        let max_text = self.max_text;
        let Some(col) = self.col() else {
            return;
        };
        if col.sum || col.stepped {
            return col.value(RemoteValue::Decimal(t.to_string()), max_text);
        }
        match fastremote::decimal_cell(t, col.declared) {
            Some(c) => col.cell(c),
            None => col.raw(RemoteValue::Decimal(t.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn describe(b: &Built) -> String {
        match b {
            Built::Packed(p) => format!("packed {p:?}"),
            Built::Untyped(_) => "untyped".into(),
            Built::Mixed(m) => m
                .iter()
                .map(|p| match p {
                    Pending::Cell(c) => format!("cell {c:?}"),
                    Pending::Raw(v) => format!("raw {v:?}"),
                })
                .collect::<Vec<_>>()
                .join(", "),
        }
    }

    /// A decimal's units and scale (`None`: a blank), a day and its milliseconds.
    type Row = (Option<(i64, u32)>, i64, u32);

    /// A decimal written as its units and a moment written as its day are the rows their text and their year,
    /// month and day make, blanks and years no date has among them.
    #[test]
    fn units_and_days_load_as_text_and_dates_do() {
        let column = |name: &str, ty| RemoteColumn {
            name: name.into(),
            ty,
            comparable: true,
            padded_text: false,
            binary_collation: None,
        };
        let columns = [
            column("n", RemoteType::Decimal),
            column("d", RemoteType::Date),
            column("t", RemoteType::DateTime),
        ];
        let rows: Vec<Row> = (0..4_000i64)
            .map(|i| {
                let units = [
                    i,
                    -i * 7,
                    i * 1_234_567_891,
                    -9_007_199_254_740_991 + i,
                    i64::MAX - i,
                ];
                let units = units[usize::try_from(i % 5).unwrap()];
                let scaled = (i % 11 != 0).then_some((units, u32::try_from(i % 13).unwrap()));
                (
                    scaled,
                    if i < 3_998 {
                        -719_162 + i * 913
                    } else {
                        2_928_898 + i
                    },
                    u32::try_from(i * 21_599 % 86_400_000).unwrap(),
                )
            })
            .collect();
        assert!(!DAYS.contains(&rows[3_999].1));
        let load = |rows: &[Row], quick: bool| {
            let mut got = Vec::new();
            let mut out = |h: Handed| -> Result<(), ConnectError> {
                if let Handed::Columns(c) = h {
                    got.extend(c.values.iter().map(describe));
                }
                Ok(())
            };
            let mut quickly = [0usize; 2];
            let mut chunks = ColumnChunks::new(1 << 20, &mut out);
            chunks.begin(&columns).unwrap();
            for (n, day, millis) in rows {
                match n {
                    None => chunks.value(RemoteValue::Null),
                    Some((units, scale)) if quick && chunks.scaled(*units, *scale) => quickly[0] += 1,
                    Some((units, scale)) => {
                        let digits = format!("{:0>20}", units.unsigned_abs());
                        let (whole, part) = digits.split_at(20 - *scale as usize);
                        let sign = if *units < 0 { "-" } else { "" };
                        let whole = whole.trim_start_matches('0');
                        let whole = if whole.is_empty() { "0" } else { whole };
                        let dot = if part.is_empty() { "" } else { "." };
                        chunks.decimal(&format!("{sign}{whole}{dot}{part}"));
                    }
                }
                let (y, month, d) = bicraft_locale::calendar::civil_from_days(*day);
                let (year, month, day_of) = (y as i32, month as u8, d as u8);
                if quick && chunks.moment(*day, 0) {
                    quickly[1] += 1;
                } else {
                    chunks.value(RemoteValue::Date {
                        year,
                        month,
                        day: day_of,
                    });
                }
                if !(quick && chunks.moment(*day, *millis)) {
                    let (day, millis) = (day_of, *millis);
                    chunks.value(RemoteValue::DateTime {
                        year,
                        month,
                        day,
                        millis,
                    });
                }
                chunks.end_row().unwrap();
            }
            chunks.finish(columns.to_vec()).unwrap();
            drop(chunks);
            (got, quickly)
        };
        // (the last day is past the year 9999: it is left to the general path, and so is what follows it)
        let ((quick, quickly), (slow, _)) = (load(&rows, true), load(&rows, false));
        assert_eq!(quick, slow);
        let dates = rows.get(..3_999).unwrap();
        let (quick, slow) = (load(dates, true).0, load(dates, false).0);
        assert_eq!(quick, slow);
        assert!(quick.iter().all(|c| c.starts_with("packed")));
        assert!(quickly[0] > 1_000 && quickly[1] > 3_900, "{quickly:?}");
    }

    /// G141: whole numbers written into a whole-number column are the rows the conversion and
    /// the coercion make of them, packed while every value loads straight (up to 15 digits,
    /// blanks) and one value per row from the first one that does not (16 digits and more go
    /// the general path, as M doubles).
    #[test]
    fn whole_numbers_load_as_their_conversion_does() {
        let edges = [
            0,
            -1,
            7,
            999_999_999_999_999,
            -999_999_999_999_999,
            1_000_000_000_000_000,
            -1_000_000_000_000_000,
            i64::MAX,
            i64::MIN,
        ];
        let column = RemoteColumn {
            name: "n".into(),
            ty: RemoteType::Int32,
            comparable: true,
            padded_text: false,
            binary_collation: None,
        };
        for round in 0..64usize {
            // a row of nulls and edges: from round 32 on, one number past 15 digits
            let values: Vec<RemoteValue> = (0..12usize)
                .map(|i| match (i * 7 + round) % 11 {
                    0 => RemoteValue::Null,
                    k if round >= 32 => RemoteValue::Int(edges[k % edges.len()]),
                    k => RemoteValue::Int(edges[k % 5]),
                })
                .collect();
            let mut got = Vec::new();
            let mut out = |h: Handed| -> Result<(), ConnectError> {
                if let Handed::Columns(c) = h {
                    got.extend(c.values.iter().map(describe));
                }
                Ok(())
            };
            let mut chunks = ColumnChunks::new(1 << 20, &mut out);
            chunks.begin(std::slice::from_ref(&column)).unwrap();
            for v in &values {
                chunks.value(v.clone());
                chunks.end_row().unwrap();
            }
            chunks.finish(vec![column.clone()]).unwrap();
            drop(chunks);
            // what each value's conversion and coercion make of it
            let mut expected = Col::new(Some(DataType::Int64), 0);
            for v in values.clone() {
                match fastremote::direct(v, expected.declared, 1 << 20) {
                    Ok(c) => expected.cell(c),
                    Err(v) => expected.raw(v),
                }
            }
            assert_eq!(got, vec![describe(&expected.built)], "{values:?}");
            assert_eq!(got[0].starts_with("packed"), round < 32, "{got:?}");
        }
    }
}
