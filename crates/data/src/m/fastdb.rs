//! The fast path of a table of a DuckDB or SQLite database file
//! (docs/formats/data-sources.md, *Fast loading of database files*):
//!
//! Role: load duckdb sqlite table (fast-path)
//!
//! ```text
//! let
//!     Source = Odbc.DataSource("driver={DuckDB Driver};database=…", [HierarchicalNavigation=true]),
//!     shop_Database = Source{[Name="shop",Kind="Database"]}[Data],
//!     main_Schema = shop_Database{[Name="main",Kind="Schema"]}[Data],
//!     sales_Table = main_Schema{[Name="sales",Kind="Table"]}[Data]
//! in
//!     sales_Table
//! ```
//!
//! (the Navigator's query, over a SQLite file too, and followed by one
//! `Table.TransformColumnTypes` step, columns chosen before or after it by `Table.SelectColumns` or
//! `Table.RemoveColumns`). The evaluator navigates as it always does, so the sandbox,
//! the privacy firewall and the refresh stamps are its own; the table it reaches is then read by
//! blocks (a DuckDB row group, a few megabytes of SQLite leaf pages) on the scan pool, each block
//! converted straight into columns, packed where every row loads straight: whole numbers,
//! doubles and dates as one number per row, texts as their distinct values and codes. A block's
//! chunk goes to the sink and is dropped, so the table's cells are never held whole.
//!
//! The result is the evaluator's: same names, types, values, error values loaded as blanks, the
//! same row cap. A column without a type of its own (SQLite keeps dates and undeclared columns
//! as they were stored) takes the one its values give, found in a first pass over the blocks. A
//! view, a nested column no step removes, a value the load refuses or a damaged file gives `None`
//! and the evaluator runs the query. The columns SQLite computes when it reads a row (`VIRTUAL`)
//! are computed for each block's rows, by the thread that reads it.

use std::borrow::Cow;
use std::collections::HashMap;
use std::rc::Rc;

use bicraft_duckdb::{Column, ColumnValues, Groups};
use bicraft_scan::pool;
use bicraft_sqlite::{Blocks, ValueRef};
use bicraft_vertipaq::{CodedColumn, TextRows};

use super::ast::Expr;
use super::convert::CultureInfo;
use super::decimal::Dec;
use super::eval::{Interp, MAX_DAY, MIN_DAY};
use super::fastcell::Direct;
use super::fastcsv::{CountSink, Steps};
use super::fastload::{Conv, Shaped, Shaping, Step, chunk, fail, table};
use super::fastparquet::cents;
use super::lib::parquet::UNIX_DAY;
use super::lib::{duckdb, odbc};
use super::local_sql::exec::m_value;
use super::local_sql::val::{Val, int64};
use super::value::{Facet, Kind, MType, Num, Stored, Value};
use crate::csvscan;
use crate::stamp::Losing;
use crate::value::{self as cv, Coercion};
use crate::{CellValue, Chunk, DataType, DateKind, Error, SourceOptions, TableData, Values};

/// Loads `main` by the fast path when it has the shape; `None` otherwise (the caller evaluates
/// it). With a sink, the rows go to it block by block (see `fastcsv::try_load_into`).
pub(super) fn try_load_into(
    main: &Expr,
    interp: &mut Interp,
    opts: &SourceOptions,
    sink: Option<CountSink<'_>>,
) -> Option<Result<(TableData, usize), Error>> {
    let (steps, body) = Steps::of(main, interp, opts);
    let top = steps.resolve(body);
    let (shaping, table) = Shaping::of_steps(&steps, interp, top)?;
    if !navigates(&steps, interp, table) {
        return None;
    }
    let Value::Lazy(lazy) = steps.value(interp, Some(table))? else {
        return None;
    };
    match lazy.stored()? {
        Stored::Duckdb { db, schema, name } => {
            let t = db.table(schema, name).ok()?;
            let columns = t.columns.iter().enumerate().map(|(at, c)| {
                let ty = duckdb::m_type(&c.ty);
                let unread = !duckdb::has_values(c);
                Shaped::new(c.name.clone(), Source { at, ty, unread })
            });
            let columns = shaping.of(columns.collect())?;
            let computed = |c: &Shaped<Source>| {
                let info = t.columns.get(c.column.at);
                info.is_some_and(|c| c.generated.is_some() && duckdb::has_values(c))
            };
            if columns.iter().any(computed) {
                let stored = duckdb::stored(t);
                return load(interp, opts, columns, &shaping, sink, || {
                    Some(ComputedGroups {
                        groups: db.groups(t, &stored).ok()?,
                        info: t,
                        opts,
                    })
                });
            }
            let wanted: Vec<usize> = columns
                .iter()
                .map(|c| &c.column)
                .filter(|c| !c.unread)
                .map(|c| c.at)
                .collect();
            // the rows are counted by a column that is read
            if wanted.is_empty() {
                return None;
            }
            load(interp, opts, columns, &shaping, sink, || {
                db.groups(t, &wanted).ok()
            })
        }
        Stored::Sqlite { db, name } => {
            let t = db.table(name)?;
            let columns = t.columns.iter().enumerate().map(|(at, c)| {
                let (ty, unread) = (odbc::m_type(c), false);
                Shaped::new(c.name.clone(), Source { at, ty, unread })
            });
            let columns = shaping.of(columns.collect())?;
            let computed = |c: &Shaped<Source>| {
                let info = t.columns.get(c.column.at);
                info.is_some_and(|c| c.generated == Some(bicraft_sqlite::Generated::Virtual))
            };
            if columns.iter().any(computed) {
                return load(interp, opts, columns, &shaping, sink, || {
                    let blocks = db.blocks(name).ok()??;
                    Some(Computed {
                        blocks,
                        info: t,
                        opts,
                    })
                });
            }
            load(interp, opts, columns, &shaping, sink, || db.blocks(name).ok()?)
        }
    }
}

/// A column of the file's table.
struct Source {
    /// Its place in the table.
    at: usize,
    ty: MType,
    /// BIcraft does not read it: each of its cells is an error.
    unread: bool,
}

/// Whether `e` is `Odbc.DataSource(…)` navigated by items and their `Data` only: evaluating it
/// reads no table.
fn navigates<'e>(steps: &Steps<'e>, interp: &mut Interp, e: &'e Expr) -> bool {
    let mut e = e;
    // the table, its schema, its database
    for _ in 0..3 {
        let Expr::Field(item, name, false) = e else {
            return false;
        };
        let Expr::Item(base, key, false) = steps.resolve(item) else {
            return false;
        };
        if &**name != "Data" || !matches!(&**key, Expr::Record(_)) {
            return false;
        }
        e = steps.resolve(base);
        if steps.call(interp, e, "Odbc.DataSource").is_some() {
            return true;
        }
    }
    false
}

/// A database table read by blocks, each by whatever thread takes it.
trait Table: Sync {
    fn blocks(&self) -> usize;
    /// Block `i`'s columns converted; `None` when the evaluator must run the query.
    fn read(&self, i: usize, cols: &[Col], culture: &CultureInfo, nulls: bool) -> Option<Block>;
}

/// A block's rows and columns, and the error values loaded as blanks in each column.
struct Block {
    rows: usize,
    values: Vec<Values>,
    errors: Vec<usize>,
}

/// A column as a thread carries it.
struct Col {
    /// Its place in the file's table.
    at: usize,
    unread: bool,
    name: String,
    /// The type it loads as; `None` while a column without one of its own is inferred.
    declared: Option<DataType>,
    /// Whether that type comes from its values.
    inferred: bool,
    step: Option<Step>,
    kind: Option<DateKind>,
    /// [`Conv::losing`].
    losing: Option<Losing>,
}

impl Col {
    /// The conversion of one value: an inferred column's values are taken as they are first.
    fn conv(&self) -> Conv {
        Conv {
            name: self.name.clone(),
            declared: self.declared.filter(|_| !self.inferred),
            to: self.step.map(Step::mtype),
            kind: self.kind,
            losing: self.losing.clone(),
        }
    }

    /// The column as the loaded table has it.
    fn loaded(&self) -> Conv {
        Conv {
            declared: self.declared,
            ..self.conv()
        }
    }

    /// Whether values load into type `t` as they are.
    fn plain(&self, t: DataType) -> bool {
        self.declared == Some(t) && self.step.is_none()
    }
}

/// How many blocks each thread gets in one round: the chunks a round makes are held until the
/// sink has taken them.
const ROUND: usize = 2;

fn load<T: Table>(
    interp: &mut Interp,
    opts: &SourceOptions,
    columns: Vec<Shaped<Source>>,
    shaping: &Shaping,
    mut sink: Option<CountSink<'_>>,
    open: impl Fn() -> Option<T>,
) -> Option<Result<(TableData, usize), Error>> {
    let mut cols = Vec::with_capacity(columns.len());
    for Shaped { column, name, to } in columns {
        let Source { at, ty, unread } = column;
        let step = match &to {
            None => None,
            Some(t) => Some(Step::of(t)?),
        };
        let c = Conv::new(name, &ty, to)?.noted(opts);
        // (a step to the type the column has changes nothing)
        let step = step.filter(|_| c.to.is_some());
        cols.push(Col {
            at,
            unread,
            name: c.name,
            declared: c.declared,
            inferred: false,
            step,
            kind: c.kind,
            losing: c.losing,
        });
    }
    let culture = shaping.culture_or(&interp.culture);
    let nulls = !opts.strict_errors;
    infer(interp, &open, &mut cols, &culture, nulls)?;
    let source = open()?;
    let convs: Vec<Conv> = cols.iter().map(Col::loaded).collect();
    let chunks = sink.is_some();
    let read = |i: usize| -> Option<Result<Ready, Error>> {
        let b = source.read(i, &cols, &culture, nulls)?;
        let body = if chunks {
            let convs: Vec<Conv> = cols.iter().map(Col::loaded).collect();
            match chunk(&convs, b.values) {
                Ok(c) => Body::Chunk(c),
                Err(e) => return Some(Err(e)),
            }
        } else {
            Body::Columns(b.values.into_iter().map(Values::into_cells).collect())
        };
        Some(Ok(Ready {
            rows: b.rows,
            body,
            errors: b.errors,
        }))
    };
    let mut kept: Vec<Vec<CellValue>> = cols.iter().map(|_| Vec::new()).collect();
    let mut failed = Vec::new();
    let mut rows = 0usize;
    for from in (0..source.blocks()).step_by(round()) {
        for ready in in_parallel(from, source.blocks(), &read)? {
            let ready = match ready? {
                Ok(r) => r,
                Err(e) => return Some(Err(e)),
            };
            rows = rows.saturating_add(ready.rows);
            if let Err(e) = interp.check_rows(rows) {
                return fail(e);
            }
            let cells = (ready.rows as u64).saturating_mul(cols.len() as u64 + 1);
            // (as a Parquet file's: blocks given on are as many as the file has, and none is held)
            let steps = if chunks { 1 + cells / 64 } else { cells };
            if let Err(e) = interp.tick(steps) {
                return fail(e);
            }
            match (sink.as_mut(), ready.body) {
                (Some(sink), Body::Chunk(c)) => {
                    if let Err(e) = sink(c, &ready.errors) {
                        return Some(Err(e));
                    }
                }
                (None, Body::Columns(columns)) => {
                    crate::tally(&mut failed, &ready.errors);
                    for (k, mut c) in kept.iter_mut().zip(columns) {
                        k.append(&mut c);
                    }
                }
                // a block is a chunk exactly when there is a sink
                _ => return None,
            }
        }
    }
    Some(table(&convs, kept).map(|mut t| {
        t.set_errors(failed);
        (t, rows)
    }))
}

/// A block ready for the main thread.
struct Ready {
    rows: usize,
    body: Body,
    errors: Vec<usize>,
}

enum Body {
    Columns(Vec<Vec<CellValue>>),
    Chunk(Chunk),
}

fn round() -> usize {
    csvscan::threads().saturating_mul(ROUND).max(1)
}

/// `one` of the blocks of the round that starts at `from`, in order; `None` when one panicked
/// (the evaluator runs the query).
fn in_parallel<R: Send>(from: usize, blocks: usize, one: &(impl Fn(usize) -> R + Sync)) -> Option<Vec<R>> {
    let n = blocks.saturating_sub(from).min(round());
    pool::map(n, |k| one(from.saturating_add(k)))
}

/// Gives each column without a type of its own the one its values have, as the load of a whole
/// table infers it, reading the blocks once for it. `None` past a limit too: the evaluator, which
/// stops at it, says so.
fn infer<T: Table>(
    interp: &mut Interp,
    open: &impl Fn() -> Option<T>,
    cols: &mut [Col],
    culture: &CultureInfo,
    nulls: bool,
) -> Option<()> {
    if cols.iter().all(|c| c.declared.is_some()) {
        return Some(());
    }
    let source = open()?;
    let mut kinds: Vec<Option<DataType>> = cols.iter().map(|_| None).collect();
    let mut rows = 0usize;
    for from in (0..source.blocks()).step_by(round()) {
        let read = |i: usize| -> Option<(usize, Vec<Option<DataType>>)> {
            let b = source.read(i, cols, culture, nulls)?;
            Some((
                b.rows,
                b.values.into_iter().zip(cols.iter()).map(kind_of).collect(),
            ))
        };
        for block in in_parallel(from, source.blocks(), &read)? {
            let (count, block) = block?;
            rows = rows.saturating_add(count);
            interp.check_rows(rows).ok()?;
            interp.tick(1 + count as u64 / 64).ok()?;
            for (acc, k) in kinds.iter_mut().zip(block) {
                *acc = k.map_or(*acc, |k| cv::with_kind(*acc, k));
            }
        }
    }
    for (c, k) in cols.iter_mut().zip(kinds) {
        if c.declared.is_none() {
            c.declared = Some(k.unwrap_or(DataType::String));
            c.inferred = true;
        }
    }
    Some(())
}

/// The type of an untyped column's values in one block; `None` for a typed column.
fn kind_of((values, c): (Values, &Col)) -> Option<DataType> {
    match values {
        Values::Cells(cells) if c.declared.is_none() => cells.iter().fold(None, cv::with_value),
        _ => None,
    }
}

/// A column's cells while a block is read, in the closest packed form its type has; the cells
/// themselves from the first value that does not load straight on.
struct Build<'c> {
    col: &'c Col,
    conv: Conv,
    direct: Direct<'c>,
    culture: &'c CultureInfo,
    nulls: bool,
    /// The rows while every one loaded straight.
    packed: Option<Values>,
    /// The rows once one did not.
    cells: Vec<CellValue>,
    errors: usize,
    /// The dates and times of the texts met, a column of them having few that differ.
    moments: HashMap<String, f64>,
}

/// The most texts [`Build::moments`] holds.
const MOMENTS: usize = 1 << 14;

impl<'c> Build<'c> {
    fn new(col: &'c Col, culture: &'c CultureInfo, nulls: bool) -> Self {
        let packed = match col.declared {
            Some(DataType::Int64) if col.step.is_none() => Some(Values::Int {
                values: Vec::new(),
                blank: Vec::new(),
            }),
            Some(DataType::Double) if col.step.is_none() => Some(Values::Real {
                values: Vec::new(),
                blank: Vec::new(),
            }),
            Some(DataType::String) if col.step.is_none() => Some(Values::Texts(TextRows::default())),
            Some(DataType::Decimal) if currency(col) => Some(Values::Decimal {
                values: Vec::new(),
                blank: Vec::new(),
            }),
            Some(DataType::DateTime) if !col.inferred => Some(Values::DateTime {
                values: Vec::new(),
                blank: Vec::new(),
            }),
            _ => None,
        };
        Build {
            col,
            direct: Direct::new(&col.conv(), culture),
            conv: col.conv(),
            culture,
            nulls,
            packed,
            cells: Vec::new(),
            errors: 0,
            moments: HashMap::new(),
        }
    }

    /// The date or time of a text, converted once.
    fn moment(&mut self, t: &str) -> Option<()> {
        if let (Some(Values::DateTime { values, blank }), Some(x)) = (&mut self.packed, self.moments.get(t)) {
            number(values, blank, Some(*x));
            return Some(());
        }
        match (self.general(Value::text(t))?, &mut self.packed) {
            (CellValue::DateTime(x), Some(Values::DateTime { values, blank })) => {
                number(values, blank, Some(x));
                if self.moments.len() < MOMENTS {
                    self.moments.insert(t.to_string(), x);
                }
            }
            (cell, _) => self.add(cell),
        }
        Some(())
    }

    /// Adds a value of a SQLite row; `None` when the evaluator must run the query.
    fn push(&mut self, v: &ValueRef<'_>) -> Option<()> {
        // amounts the evaluator gives as they are; the others are the general path's
        if let Some(Values::Decimal { values, blank }) = &mut self.packed {
            let amount = match v {
                ValueRef::Null => Some(None),
                ValueRef::Integer(i) => i.checked_mul(10_000).map(Some),
                ValueRef::Real(x) => cents(*x).map(Some),
                _ => None,
            };
            if let Some(amount) = amount {
                number(values, blank, amount);
                return Some(());
            }
        }
        match (&mut self.packed, v) {
            // an inferred column with a whole number past 9e15 loads as doubles (`super::cell`), so
            // it is not packed as whole numbers
            (Some(Values::Int { values, blank }), ValueRef::Integer(i)) => {
                number(values, blank, Some(*i));
            }
            (Some(Values::Int { values, blank }), ValueRef::Null) => number(values, blank, None),
            (Some(Values::Real { values, blank }), ValueRef::Real(r)) if r.is_finite() => {
                // an inferred column's values pass through whole numbers, which have no -0
                number(values, blank, Some(if self.col.inferred { *r + 0.0 } else { *r }));
            }
            (Some(Values::Real { values, blank }), ValueRef::Integer(i)) => {
                number(values, blank, Some(*i as f64));
            }
            (Some(Values::Real { values, blank }), ValueRef::Null) => number(values, blank, None),
            // (a block's texts are far from the 4 GiB rows can hold)
            (Some(Values::Texts(rows)), ValueRef::Text(t)) => rows.push(t).then_some(())?,
            (Some(Values::Texts(rows)), ValueRef::Null) => rows.push_blank(),
            (Some(Values::DateTime { values, blank }), ValueRef::Null) => number(values, blank, None),
            (Some(Values::DateTime { .. }), ValueRef::Text(t)) => self.moment(t)?,
            _ => {
                let cell = self.general(match v {
                    ValueRef::Null => Value::Null,
                    ValueRef::Integer(i) => Value::Number(Num::int(i128::from(*i))),
                    ValueRef::Real(r) => Value::num(*r),
                    ValueRef::Text(t) => Value::text(&**t),
                    ValueRef::Blob(b) => Value::bytes(b.to_vec()),
                })?;
                self.add(cell);
            }
        }
        Some(())
    }

    /// Adds a loaded cell, the rows before it made cells when they were packed.
    fn add(&mut self, cell: CellValue) {
        if let Some(packed) = self.packed.take() {
            self.cells = packed.into_cells();
        }
        self.cells.push(cell);
    }

    /// One value through the M value and the load's conversion, as the evaluator loads it.
    fn general(&mut self, m: Value) -> Option<CellValue> {
        if let Some(cell) = self.direct.value(&m) {
            return Some(cell);
        }
        let mut erred = false;
        let cell = self.conv.load(m, self.culture, self.nulls, &mut erred)?;
        if erred {
            self.errors = self.errors.saturating_add(1);
        }
        match self.col.declared {
            Some(t) if self.col.inferred => {
                let mode = Coercion {
                    parse_text: false,
                    format_text: true,
                };
                cv::coerce(cell, t, mode).ok()
            }
            _ => Some(cell),
        }
    }

    fn done(self) -> Option<(Values, usize)> {
        let values = match (self.packed, self.col.declared) {
            (Some(packed), _) => packed,
            (None, Some(t)) => pack(self.cells, t)?,
            (None, None) => Values::Cells(self.cells),
        };
        Some((values, self.errors))
    }
}

/// Adds a number, or a blank, to a packed column whose flags are kept from its first blank on.
fn number<T: Copy + Default>(values: &mut Vec<T>, blank: &mut Vec<bool>, v: Option<T>) {
    if v.is_none() && blank.is_empty() {
        blank.resize(values.len(), false);
    }
    if v.is_none() || !blank.is_empty() {
        blank.push(v.is_none());
    }
    values.push(v.unwrap_or_default());
}

/// Loaded cells of a column of type `t`, packed: numbers and dates as one number per row, others as
/// their distinct values and codes.
fn pack(cells: Vec<CellValue>, t: DataType) -> Option<Values> {
    fn numbers<T: Copy + Default>(
        cells: &[CellValue],
        of: impl Fn(&CellValue) -> Option<T>,
    ) -> Option<(Vec<T>, Vec<bool>)> {
        let (mut values, mut blank) = (Vec::with_capacity(cells.len()), Vec::new());
        for c in cells {
            match c {
                CellValue::Null => number(&mut values, &mut blank, None),
                c => number(&mut values, &mut blank, Some(of(c)?)),
            }
        }
        Some((values, blank))
    }
    let packed = match t {
        DataType::Int64 => numbers(&cells, |c| match c {
            CellValue::Int(i) => Some(*i),
            _ => None,
        })
        .map(|(values, blank)| Values::Int { values, blank }),
        DataType::Decimal => numbers(&cells, |c| match c {
            CellValue::Decimal(i) => Some(*i),
            _ => None,
        })
        .map(|(values, blank)| Values::Decimal { values, blank }),
        DataType::Double => numbers(&cells, |c| match c {
            CellValue::Real(x) => Some(*x),
            _ => None,
        })
        .map(|(values, blank)| Values::Real { values, blank }),
        DataType::DateTime => numbers(&cells, |c| match c {
            CellValue::DateTime(x) => Some(*x),
            _ => None,
        })
        .map(|(values, blank)| Values::DateTime { values, blank }),
        _ => None,
    };
    match packed {
        Some(v) => Some(v),
        None => CodedColumn::from_values(cells).ok().map(Values::Coded),
    }
}

impl Table for Blocks<'_> {
    fn blocks(&self) -> usize {
        self.len()
    }

    fn read(&self, i: usize, cols: &[Col], culture: &CultureInfo, nulls: bool) -> Option<Block> {
        let mut builds: Vec<Build<'_>> = cols.iter().map(|c| Build::new(c, culture, nulls)).collect();
        let mut rows = 0usize;
        let mut whole = true;
        Blocks::read(self, i, |row| {
            rows = rows.saturating_add(1);
            whole = builds
                .iter_mut()
                .all(|b| row.get(b.col.at).and_then(|v| b.push(v)).is_some());
            whole
        })
        .ok()?;
        if !whole {
            return None;
        }
        block(rows, builds.into_iter().map(Build::done))
    }
}

/// A SQLite table with `VIRTUAL` columns: each block's rows, then those columns computed for them
/// as the evaluator computes them for the whole table (their expressions read their own row only).
struct Computed<'a> {
    blocks: Blocks<'a>,
    info: &'a bicraft_sqlite::TableInfo,
    opts: &'a SourceOptions,
}

impl Table for Computed<'_> {
    fn blocks(&self) -> usize {
        self.blocks.len()
    }

    fn read(&self, i: usize, cols: &[Col], culture: &CultureInfo, nulls: bool) -> Option<Block> {
        let mut rows = Vec::new();
        self.blocks
            .read(i, |row| {
                rows.push(row.iter().map(stored).collect());
                true
            })
            .ok()?;
        let mut interp = Interp::new(self.opts, Vec::new());
        let rel = odbc::computed_rows(&mut interp, self.info, rows).ok()?;
        let mut builds: Vec<Build<'_>> = cols.iter().map(|c| Build::new(c, culture, nulls)).collect();
        for row in rel.rows.iter() {
            for b in &mut builds {
                match row.get(b.col.at)? {
                    Val::Null => b.push(&ValueRef::Null)?,
                    Val::Int(n, ..) => b.push(&ValueRef::Integer(i64::try_from(*n).ok()?))?,
                    Val::Real(x) => b.push(&ValueRef::Real(*x))?,
                    Val::Text(t) => b.push(&ValueRef::Text(Cow::Borrowed(t)))?,
                    other => {
                        let cell = b.general(m_value(other.clone()).ok()?)?;
                        b.add(cell);
                    }
                }
            }
        }
        block(rel.rows.len(), builds.into_iter().map(Build::done))
    }
}

/// A DuckDB table with generated columns: each row group's rows, then those columns computed for them, as
/// [`Computed`] does.
struct ComputedGroups<'a> {
    groups: Groups<'a>,
    info: &'a bicraft_duckdb::TableInfo,
    opts: &'a SourceOptions,
}

impl Table for ComputedGroups<'_> {
    fn blocks(&self) -> usize {
        self.groups.len()
    }

    fn read(&self, i: usize, cols: &[Col], culture: &CultureInfo, nulls: bool) -> Option<Block> {
        let group = self.groups.read(i).ok()?;
        let count = group.first().map_or(0, Column::len);
        let mut rows: Vec<Vec<bicraft_duckdb::Value>> =
            (0..count).map(|_| Vec::with_capacity(group.len())).collect();
        for column in group {
            for (row, v) in rows.iter_mut().zip(column.into_values()) {
                row.push(v);
            }
        }
        let mut interp = Interp::new(self.opts, Vec::new());
        let rel = duckdb::computed_rows(&mut interp, self.info, rows).ok()?;
        let mut builds: Vec<Build<'_>> = cols.iter().map(|c| Build::new(c, culture, nulls)).collect();
        for mut row in rel.rows.iter() {
            for b in &mut builds {
                let v = std::mem::replace(row.get_mut(b.col.at)?, Val::Null);
                let cell = b.general(m_value(v).ok()?)?;
                b.add(cell);
            }
        }
        block(count, builds.into_iter().map(Build::done))
    }
}

/// A stored value as the SQL evaluator has it.
fn stored(v: &ValueRef<'_>) -> Val {
    match v {
        ValueRef::Null => Val::Null,
        ValueRef::Integer(i) => int64(*i),
        ValueRef::Real(x) => Val::Real(*x),
        ValueRef::Text(t) => Val::Text(Rc::from(&**t)),
        ValueRef::Blob(b) => Val::Blob(Rc::from(&**b)),
    }
}

/// The block of `rows` rows its converted columns make.
fn block(rows: usize, columns: impl Iterator<Item = Option<(Values, usize)>>) -> Option<Block> {
    let (values, errors) = columns.collect::<Option<Vec<_>>>()?.into_iter().unzip();
    Some(Block { rows, values, errors })
}

impl Table for Groups<'_> {
    fn blocks(&self) -> usize {
        self.len()
    }

    fn read(&self, i: usize, cols: &[Col], culture: &CultureInfo, nulls: bool) -> Option<Block> {
        let group = Groups::read(self, i).ok()?;
        let rows = group.first().map_or(0, Column::len);
        let mut group = group.into_iter();
        // the columns that are read, in the order asked for; the others' cells are errors
        block(
            rows,
            cols.iter().map(|c| {
                if !c.unread {
                    return column_of(group.next()?, c, culture, nulls);
                }
                let mut b = Build::new(c, culture, nulls);
                for _ in 0..rows {
                    let cell = b.general(duckdb::cell_error(String::new()))?;
                    b.add(cell);
                }
                b.done()
            }),
        )
    }
}

/// A row group's column as it loads: moved or converted at once where every row loads straight,
/// a text column's distinct texts converted once each, any other value by value.
fn column_of(column: Column, c: &Col, culture: &CultureInfo, nulls: bool) -> Option<(Values, usize)> {
    let rows = column.len();
    let valid = column.valid;
    let holds = |row: usize| valid.get(row).copied().unwrap_or(true);
    let blank = || valid.iter().map(|v| !v).collect::<Vec<bool>>();
    let mut b = Build::new(c, culture, nulls);
    match column.data {
        ColumnValues::Int(values) if c.plain(DataType::Int64) => {
            return Some((
                Values::Int {
                    values,
                    blank: blank(),
                },
                0,
            ));
        }
        ColumnValues::Double(values) if c.plain(DataType::Double) => {
            return Some((
                Values::Real {
                    values,
                    blank: blank(),
                },
                0,
            ));
        }
        ColumnValues::Decimal { values, scale } if c.plain(DataType::Double) => {
            let values = values
                .into_iter()
                .map(|v| Dec::of_small(v, scale).to_f64())
                .collect();
            return Some((
                Values::Real {
                    values,
                    blank: blank(),
                },
                0,
            ));
        }
        ColumnValues::Decimal { values, scale } if scale <= 4 && currency(c) => {
            let factor = 10i64.checked_pow(u32::from(4 - scale))?;
            // a value past the currency's range is the general path's
            if let Some(values) = values
                .iter()
                .enumerate()
                .map(|(row, v)| {
                    if holds(row) {
                        v.checked_mul(factor)
                    } else {
                        Some(0)
                    }
                })
                .collect::<Option<Vec<i64>>>()
            {
                return Some((
                    Values::Decimal {
                        values,
                        blank: blank(),
                    },
                    0,
                ));
            }
            for (row, v) in values.into_iter().enumerate() {
                let m = Value::dec(Dec::of_small(v, scale));
                let cell = b.general(if holds(row) { m } else { Value::Null })?;
                b.add(cell);
            }
        }
        ColumnValues::Date(days)
            if c.plain(DataType::DateTime)
                && days
                    .iter()
                    .enumerate()
                    .all(|(row, d)| !holds(row) || (MIN_DAY..=MAX_DAY).contains(&day(*d))) =>
        {
            let values = days.into_iter().map(|d| day(d) as f64).collect();
            return Some((
                Values::DateTime {
                    values,
                    blank: blank(),
                },
                0,
            ));
        }
        ColumnValues::Text { entries, codes } => {
            // each distinct text converted once, its error counted for every row that has it
            let mut cells = Vec::with_capacity(entries.len());
            let mut erred = Vec::with_capacity(entries.len());
            for t in entries {
                if c.plain(DataType::String) {
                    cells.push(CellValue::Text(t));
                    continue;
                }
                let before = b.errors;
                cells.push(b.general(Value::text(t))?);
                erred.push(b.errors != before);
            }
            let errors = codes
                .iter()
                .flatten()
                .filter(|k| erred.get(**k as usize).copied().unwrap_or(false))
                .count();
            // a NULL is what the general path makes of it
            let null = if c.plain(DataType::String) {
                CellValue::Null
            } else {
                b.general(Value::Null)?
            };
            if null != CellValue::Null {
                return None;
            }
            let mut out = CodedColumn::with_capacity(rows);
            out.extend_dictionary(cells, codes).ok()?;
            return Some((Values::Coded(out), errors));
        }
        data => {
            let values = values_of(data);
            for (row, v) in values.into_iter().enumerate() {
                let m = if holds(row) { v? } else { Value::Null };
                let cell = b.general(m)?;
                b.add(cell);
            }
        }
    }
    b.done()
}

/// The M values of a column loaded value by value; `None` for one the evaluator reports.
fn values_of(data: ColumnValues) -> Vec<Option<Value>> {
    use bicraft_duckdb::Value as D;
    let m = |v: D| duckdb::m_value(v).ok();
    match data {
        ColumnValues::Int(v) => v.into_iter().map(|i| m(D::Int(i))).collect(),
        ColumnValues::Double(v) => v.into_iter().map(|x| m(D::Double(x))).collect(),
        ColumnValues::Date(v) => v.into_iter().map(|d| m(D::Date(d))).collect(),
        ColumnValues::Decimal { values, scale } => values
            .into_iter()
            .map(|v| {
                m(D::Decimal {
                    value: i128::from(v),
                    scale,
                })
            })
            .collect(),
        // read by its distinct texts above
        ColumnValues::Text { entries, codes } => codes
            .into_iter()
            .map(|k| match k {
                None => Some(Value::Null),
                Some(k) => entries.get(k as usize).map(|t| Value::text(t.as_str())),
            })
            .collect(),
        ColumnValues::Values(v) => v.into_iter().map(m).collect(),
    }
}

/// A DuckDB date as M's day.
fn day(d: i32) -> i64 {
    i64::from(d).saturating_add(UNIX_DAY)
}

/// Whether the type step makes the column a currency.
fn currency(c: &Col) -> bool {
    c.declared == Some(DataType::Decimal)
        && c.step
            .map(Step::mtype)
            .is_some_and(|t| t.kind == Kind::Number && t.facet == Facet::Currency)
}
