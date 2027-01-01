//! The rows of a Delta Lake table, read data file by data file, a row group at a time
//! (`docs/formats/data-sources.md`, *Delta Lake tables*).
//!
//! Role: convert parquet table
//!
//! A column of the table is one of the file, found by its name or its number, a value the log gives for the
//! whole file (a partition column), or null when the file lacks it. The rows a deletion vector names are
//! dropped once read. A column of values of one type goes into the table as it is decoded; the others, and
//! nested ones, through the evaluator's values.

use std::rc::Rc;
use std::sync::Arc;

use bicraft_parquet::nested::{Kind as NodeKind, Nested, Node, Reader as NestedReader};
use bicraft_parquet::{Budget, Caps, ColumnType, ColumnValues, Error as PqError, Reader, Value as PqValue};

use super::columns::on_pool;
use super::delta_log::{DataFile, DeltaColumn, DeltaType, Snapshot, Tree, bad, widens};
use super::delta_vector::{Mask, mask};
use super::parquet::{Source, UNIX_DAY, caps, cells, item_of, m_type, m_value, pq_err, source};
use crate::m::cols::{Builder, Cells, Col, Joined, Rows, span};
use crate::m::decimal::Dec;
use crate::m::eval::{Interp, TICKS_PER_DAY, TICKS_PER_MS};
use crate::m::value::{Column, MType, Num, Record, Res, Value, fatal, unsupported};

/// The Parquet type a column's values have, which gives its M type.
fn file_type(t: &DeltaType) -> ColumnType {
    match t {
        DeltaType::Text => ColumnType::Text,
        DeltaType::Int(8) => ColumnType::Int8,
        DeltaType::Int(16) => ColumnType::Int16,
        DeltaType::Int(32) => ColumnType::Int32,
        DeltaType::Int(_) => ColumnType::Int64,
        DeltaType::Float => ColumnType::Single,
        DeltaType::Double => ColumnType::Double,
        DeltaType::Decimal => ColumnType::Decimal,
        DeltaType::Logical => ColumnType::Logical,
        DeltaType::Binary => ColumnType::Binary,
        DeltaType::Date => ColumnType::Date,
        DeltaType::Timestamp => ColumnType::DateTimeZone,
        DeltaType::TimestampNtz => ColumnType::DateTime,
        // (nested ones hold no value of their own)
        DeltaType::Void | DeltaType::Struct(_) | DeltaType::Array(_) | DeltaType::Map(_) => ColumnType::Null,
    }
}

/// The Delta type a file's values of type `t` would have, for what type widening makes of them.
fn written(t: ColumnType) -> Option<DeltaType> {
    Some(match t {
        ColumnType::Int8 => DeltaType::Int(8),
        ColumnType::Int16 => DeltaType::Int(16),
        ColumnType::Int32 => DeltaType::Int(32),
        ColumnType::Int64 => DeltaType::Int(64),
        ColumnType::Single => DeltaType::Float,
        ColumnType::Decimal => DeltaType::Decimal,
        ColumnType::Date => DeltaType::Date,
        _ => return None,
    })
}

/// Whether a file's column of type `file` may hold a column of type `ty`. Integers may be
/// annotated with another width (each value is checked); an `INT96` timestamp, UTC in a Delta
/// table, is read without a zone.
fn holds(ty: &DeltaType, file: ColumnType, widened: bool) -> bool {
    use ColumnType as C;
    let same = match ty {
        DeltaType::Int(_) => matches!(file, C::Int8 | C::Int16 | C::Int32 | C::Int64),
        DeltaType::Timestamp => matches!(file, C::DateTimeZone | C::DateTime),
        DeltaType::Struct(_) | DeltaType::Array(_) | DeltaType::Map(_) => false,
        _ => file == file_type(ty),
    };
    same || widened && written(file).is_some_and(|from| widens(&from, ty))
}

fn fits(i: i64, bits: u32) -> bool {
    let shift = 64u32.saturating_sub(bits).min(63);
    (i << shift) >> shift == i
}

/// A partition value (*Partition Value Serialization*); `None` when it is not one of its type.
pub(super) fn partition_value(s: &str, ty: &DeltaType) -> Res<Option<Value>> {
    let zoned = s
        .split_once(['T', ' '])
        .is_some_and(|(_, time)| time.ends_with('Z') || time.contains(['+', '-']));
    let moment = || {
        let (day, ms) = crate::value::split_ole(crate::value::parse_iso_datetime(s)?)?;
        day.checked_mul(TICKS_PER_DAY)?
            .checked_add(ms.checked_mul(TICKS_PER_MS)?)
    };
    Ok(match ty {
        // an empty text is null whatever the type
        _ if s.is_empty() => Some(Value::Null),
        DeltaType::Text => Some(Value::text(s)),
        DeltaType::Int(bits) => {
            let i = s.parse::<i64>().ok().filter(|i| fits(*i, *bits));
            i.map(|i| Value::Number(Num::int(i128::from(i))))
        }
        DeltaType::Float => s.parse::<f32>().ok().map(|x| Value::num(f64::from(x))),
        DeltaType::Double => s.parse().ok().map(Value::num),
        DeltaType::Decimal => Dec::parse(s).map(Value::dec),
        DeltaType::Logical => match s {
            "true" => Some(Value::Logical(true)),
            "false" => Some(Value::Logical(false)),
            _ => None,
        },
        DeltaType::Binary if s.is_ascii() => Some(Value::bytes(s.as_bytes().to_vec())),
        DeltaType::Binary => {
            return unsupported("Delta Lake tables: a binary partition value with bytes over 127");
        }
        DeltaType::Date => {
            let mut parts = s.splitn(3, '-').map(|p| {
                let digits = p.len() <= 4 && p.bytes().all(|b| b.is_ascii_digit());
                p.parse::<i64>().ok().filter(|_| digits)
            });
            match (
                parts.next().flatten(),
                parts.next().flatten(),
                parts.next().flatten(),
            ) {
                (Some(y), Some(m), Some(d)) => crate::value::ole_date(y, m, d).ok().map(Value::Date),
                _ => None,
            }
        }
        DeltaType::Timestamp if zoned => moment().map(|t| Value::DateTimeZone(t, 0)),
        DeltaType::Timestamp if moment().is_some() => {
            return unsupported(format!(
                "Delta Lake tables: the partition timestamp `{s}` has no time zone (it is in the one of \
                 the system that wrote the table, which the table does not name)"
            ));
        }
        DeltaType::TimestampNtz if !zoned => moment().map(Value::DateTime),
        _ => None,
    })
}

/// Where a column's values come from in one data file.
enum From {
    /// The same value in every row: a partition value, or null for a column the file lacks.
    Constant(Value),
    /// A flat column of the file, by its place among those read, and its type there.
    Flat(usize, ColumnType),
    /// A nested column, by its place among those read.
    Tree(usize),
}

/// The place of `column` among the fields of a file, each a name and the number its writer gave it.
fn place<'a>(
    fields: impl Iterator<Item = (&'a str, Option<i32>)> + Clone,
    column: &DeltaColumn,
) -> Option<usize> {
    if column.id.is_some() {
        return fields.clone().position(|(_, id)| id == column.id);
    }
    // column names are unique whatever their case
    let same = fields.clone().position(|(name, _)| name == &*column.physical);
    same.or_else(|| {
        let lower = column.physical.to_lowercase();
        fields.clone().position(|(name, _)| name.to_lowercase() == lower)
    })
}

/// What a data file holds of a column of the table.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Held {
    /// Values of this type.
    As(ColumnType),
    /// Groups of values.
    Nested,
}

impl Held {
    pub(super) fn of(ty: &DeltaType) -> Self {
        match ty {
            DeltaType::Struct(_) | DeltaType::Array(_) | DeltaType::Map(_) => Held::Nested,
            ty => Held::As(file_type(ty)),
        }
    }
}

/// Where the values of a flat column are in a data file.
pub(crate) enum Found {
    /// The column at a place among the flat ones a load reads.
    At(usize),
    /// The same value in every row.
    Given(Value),
}

/// A data file being read.
pub(super) struct Open {
    path: String,
    flat: Reader<Source>,
    nested: Option<NestedReader<Source>>,
    from: Vec<From>,
    deleted: Option<Mask>,
    /// The row group read next, and the rows before it.
    group: usize,
    before: usize,
}

impl Open {
    pub fn rows(&self) -> usize {
        self.flat.rows()
    }
}

/// The files of a table being read.
pub(super) struct Reading<'t> {
    table: &'t Snapshot,
    /// The columns read of it.
    columns: Vec<&'t DeltaColumn>,
    caps: Caps,
    /// One total of text for all the files.
    budget: Budget,
}

impl<'t> Reading<'t> {
    pub fn new(interp: &Interp, table: &'t Snapshot) -> Self {
        let caps = caps(&interp.limits);
        Self {
            table,
            columns: table.columns.iter().collect(),
            budget: Budget::shared(caps.max_value_bytes, caps.max_value_total),
            caps,
        }
    }

    /// The columns at `keep` alone (`None`: all), the rows given on and not held together: they have no cap.
    pub fn in_pieces(mut self, keep: Option<&[usize]>) -> Self {
        if let Some(keep) = keep {
            self.columns = keep.iter().filter_map(|at| self.table.columns.get(*at)).collect();
        }
        self.caps.max_rows = usize::MAX;
        self.caps.max_cells = u64::MAX;
        self
    }

    /// The columns, typed.
    pub fn columns(&self) -> Vec<Column> {
        let of = |c: &DeltaColumn| Column {
            name: Rc::clone(&c.name),
            ty: match &c.ty {
                // a model load leaves such a column out, as a Parquet file's nested one
                DeltaType::Struct(_) | DeltaType::Array(_) | DeltaType::Map(_) => {
                    MType::any().with_ext(|e| e.structured = true)
                }
                ty => m_type(file_type(ty)),
            },
        };
        self.columns.iter().copied().map(of).collect()
    }

    /// Checks that `rows` rows of the table may be held.
    pub fn count(&self, interp: &Interp, rows: usize) -> Res<()> {
        interp.check_rows(rows)?;
        let width = self.columns.len().max(1) as u64;
        if (rows as u64).saturating_mul(width) > self.caps.max_cells {
            return fatal(crate::Error::LimitExceeded(format!(
                "more than {} cells",
                self.caps.max_cells
            )));
        }
        Ok(())
    }

    /// Opens a data file and finds the table's columns in it.
    pub fn open(&self, interp: &mut Interp, tree: &mut Tree, file: &DataFile) -> Res<Open> {
        let content = tree.file(interp, &file.path)?;
        let wrong = |e: PqError| pq_err(named(e, &file.path));
        let mut flat = match Reader::open_some(source(&content)?, &self.caps, &|_| true) {
            Ok(r) => r,
            Err(e) => return wrong(e),
        };
        let numbers = flat.numbers();
        if self.table.by_id && !numbers.iter().any(|(_, id)| id.is_some()) && !numbers.is_empty() {
            return bad(format!("the columns of the file `{}` have no number", file.path));
        }
        let mut from = Vec::with_capacity(self.columns.len());
        let mut found: Vec<&str> = Vec::new();
        let mut places: Vec<usize> = Vec::new();
        let mut trees: Vec<String> = Vec::new();
        let kinds = flat.columns();
        for c in self.columns.iter().copied() {
            if c.partition {
                from.push(From::Constant(given(c, file)?));
                continue;
            }
            let at = place(numbers.iter().copied(), c);
            let Some((name, _)) = at
                .and_then(|at| numbers.get(at))
                .filter(|_| c.ty != DeltaType::Void)
            else {
                from.push(From::Constant(Value::Null));
                continue;
            };
            if found.contains(name) {
                return bad(format!(
                    "the column `{}` is read from a column of its files that another one is",
                    c.name
                ));
            }
            found.push(name);
            let nested = matches!(
                c.ty,
                DeltaType::Struct(_) | DeltaType::Array(_) | DeltaType::Map(_)
            );
            from.push(match kinds.iter().position(|(n, _)| n == name) {
                None if nested => {
                    trees.push((*name).to_string());
                    From::Tree(trees.len() - 1)
                }
                Some(at) if !nested => {
                    let ty = kinds.get(at).map_or(ColumnType::Null, |(_, ty)| *ty);
                    if !holds(&c.ty, ty, self.table.widened) {
                        return other_type(c, &file.path, &format!("{ty:?}"));
                    }
                    places.push(at);
                    From::Flat(places.len() - 1, ty)
                }
                None => return other_type(c, &file.path, "nested"),
                Some(_) => return other_type(c, &file.path, "not nested"),
            });
        }
        let nested = if trees.is_empty() {
            None
        } else {
            let select = |path: &[&str]| path.first().is_some_and(|name| trees.iter().any(|t| t == name));
            let mut reader = match NestedReader::open(source(&content)?, &self.caps, &select) {
                Ok(r) => r,
                Err(e) => return wrong(e),
            };
            reader.count_in(self.budget.share());
            // the file gives them in its own order
            let order: Vec<Option<usize>> = trees
                .iter()
                .map(|t| reader.fields().iter().position(|f| f.name() == t))
                .collect();
            for f in &mut from {
                if let From::Tree(at) = f {
                    match order.get(*at).copied().flatten() {
                        Some(place) => *at = place,
                        None => return bad(format!("the file `{}` has a column of no field", file.path)),
                    }
                }
            }
            Some(reader)
        };
        flat.select(&places);
        let deleted = match &file.deleted {
            Some(d) => Some(mask(interp, tree, &file.path, d, flat.rows())?),
            None => None,
        };
        Ok(Open {
            path: file.path.clone(),
            flat,
            nested,
            from,
            deleted,
            group: 0,
            before: 0,
        })
    }

    /// Where the columns are in the data file `file` of these bytes; `None` when one is of another type there than the table's.
    pub fn found(&self, content: &Value, file: &DataFile) -> Option<Vec<Found>> {
        let reader = Reader::open_some(source(content).ok()?, &self.caps, &super::parquet::loaded).ok()?;
        let numbers = reader.numbers();
        if self.table.by_id && !numbers.iter().any(|(_, id)| id.is_some()) {
            return None;
        }
        let kinds = reader.columns();
        let mut taken: Vec<usize> = Vec::new();
        let mut one = |c: &DeltaColumn| {
            if c.partition {
                return given(c, file).ok().map(Found::Given);
            }
            let Some((name, _)) = place(numbers.iter().copied(), c).and_then(|at| numbers.get(at)) else {
                return Some(Found::Given(Value::Null));
            };
            let at = kinds.iter().position(|(n, _)| n == name)?;
            let (_, ty) = kinds.get(at)?;
            // (narrower numbers are compared with their range by the evaluator)
            let same = *ty == file_type(&c.ty) && !matches!(c.ty, DeltaType::Int(8 | 16));
            if !same || taken.contains(&at) {
                return None;
            }
            taken.push(at);
            Some(Found::At(at))
        };
        self.columns.iter().map(|c| one(c)).collect()
    }

    /// The rows of the file's next row group, those deleted dropped; `None` after the last.
    pub fn next(&mut self, interp: &mut Interp, open: &mut Open) -> Res<Option<Rows>> {
        let Some(rows) = open.flat.groups().get(open.group).copied() else {
            return Ok(None);
        };
        let width = self.columns.len().max(1);
        interp.check_stop()?;
        if self.caps.max_rows == usize::MAX {
            // the texts of the pieces before are dropped with them
            self.budget = Budget::shared(self.caps.max_value_bytes, self.caps.max_value_total);
        }
        interp.check_room(rows.saturating_mul(width).saturating_mul(9))?;
        interp.tick((rows as u64).saturating_mul(width as u64))?;
        let wrong = |e: PqError| pq_err(named(e, &open.path));
        let flat = match open.flat.read_group_typed(open.group, rows, &mut self.budget) {
            Ok(columns) => columns,
            Err(e) => return wrong(e),
        };
        let mut trees: Vec<Vec<Nested>> = Vec::new();
        if let Some(reader) = &mut open.nested {
            let read = match reader.read_group(open.group) {
                Ok(rows) => rows,
                Err(e) => return wrong(e),
            };
            trees = reader.fields().iter().map(|_| Vec::with_capacity(rows)).collect();
            for row in read {
                let Nested::Group(fields) = row else { continue };
                for (out, (_, v)) in trees.iter_mut().zip(fields) {
                    out.push(v);
                }
            }
        }
        // the type each flat column's values are given as
        let types: Vec<Option<How>> = (0..flat.len())
            .map(|at| {
                let mut columns = open.from.iter().zip(&self.columns);
                columns.find_map(|(f, c)| match f {
                    From::Flat(k, ty) if *k == at => Some(How::of(*ty, &c.ty)),
                    _ => None,
                })
            })
            .collect();
        let made = on_pool(flat.len(), |at| {
            let (values, how) = flat.get(at).zip(types.get(at).copied().flatten())?;
            how.cells(values)
        });
        let mut made: Vec<Option<Builder>> = made;
        let mut cols: Vec<Rc<Col>> = Vec::with_capacity(width);
        for (from, c) in open.from.iter().zip(self.columns.iter().copied()) {
            let mut out = Joined::with_capacity(rows);
            match from {
                From::Constant(v) => {
                    cols.push(Rc::new(Col::Cells(repeated(v, rows))));
                    continue;
                }
                From::Flat(at, file) => match (made.get_mut(*at).and_then(Option::take), flat.get(*at)) {
                    (Some(cells), _) => out.append(cells, &mut std::iter::empty()),
                    (None, Some(values)) => {
                        for v in values.to_values() {
                            out.push(&converted(v, *file, &c.ty, c, &open.path)?);
                        }
                    }
                    (None, None) => return bad(format!("the file `{}` lacks a column", open.path)),
                },
                From::Tree(at) => {
                    let node = open.nested.as_ref().and_then(|r| r.fields().get(*at));
                    let (Some(node), Some(values)) = (node, trees.get_mut(*at)) else {
                        return bad(format!("the file `{}` lacks a column", open.path));
                    };
                    let shape = Shape {
                        column: c,
                        path: &open.path,
                        widened: self.table.widened,
                    };
                    for v in values.drain(..) {
                        out.push(&shape.value(v, node, &c.ty)?);
                    }
                }
            }
            let cells = out.finish();
            if cells.len() != rows {
                return bad(format!("the file `{}` lacks a value", open.path));
            }
            cols.push(Rc::new(Col::Cells(cells)));
        }
        let all = Rows::of_cols(rows, cols);
        let kept = match &open.deleted {
            None => all,
            Some(mask) => {
                let left = |row: &usize| !mask.is_deleted(open.before.saturating_add(*row));
                all.gather(&(0..rows).filter(left).collect::<Vec<usize>>())
            }
        };
        open.group = open.group.saturating_add(1);
        open.before = open.before.saturating_add(rows);
        Ok(Some(kept))
    }
}

/// An error of a data file, which it names.
fn named(e: PqError, path: &str) -> PqError {
    let of = |m: String| format!("{m} (the file `{path}` of the Delta table)");
    match e {
        PqError::Malformed(m) => PqError::Malformed(of(m)),
        PqError::Unsupported(m) => PqError::Unsupported(of(m)),
        PqError::Limit(m) => PqError::Limit(m),
    }
}

fn other_type<T>(c: &DeltaColumn, path: &str, held: &str) -> Res<T> {
    bad(format!(
        "the column `{}` of the file `{path}` is of another type ({held}) than the table's",
        c.name
    ))
}

/// The value the log gives the partition column `c` in every row of `file`.
pub(super) fn given(c: &DeltaColumn, file: &DataFile) -> Res<Value> {
    let value = match file.partition.get(&c.physical) {
        Some(Value::Null) => Some(Value::Null),
        Some(Value::Text(s)) => partition_value(s, &c.ty)?,
        _ => None,
    };
    match value {
        Some(v) => Ok(v),
        None => bad(format!(
            "the file `{}` has no valid value of the partition column `{}`",
            file.path, c.name
        )),
    }
}

/// A column of one value.
fn repeated(v: &Value, rows: usize) -> Cells {
    match v {
        Value::Null => return Cells::nulls(rows),
        // the text is held once
        Value::Text(t) => {
            if let Some(at) = span(0, t.len()) {
                return Cells::texts(Arc::new(t.to_string()), vec![at; rows]);
            }
        }
        _ => {}
    }
    let mut out = Joined::with_capacity(rows);
    out.extend(std::iter::repeat_n(v, rows));
    out.finish()
}

/// How a file's column becomes the table's cells.
#[derive(Clone, Copy)]
enum How {
    /// Whole numbers of this many bits.
    Whole(ColumnType, u32),
    /// The values of this type.
    As(ColumnType),
    /// Value by value ([`converted`]).
    Each,
}

impl How {
    fn of(file: ColumnType, ty: &DeltaType) -> Self {
        match ty {
            DeltaType::Int(bits) => How::Whole(file, *bits),
            DeltaType::Timestamp => How::Each,
            DeltaType::TimestampNtz if file != ColumnType::DateTime => How::Each,
            _ => How::As(file),
        }
    }

    /// The cells; `None` when a value has none, or is not one of the type.
    fn cells(self, values: &ColumnValues) -> Option<Builder> {
        match (self, values) {
            (How::Whole(file, bits), ColumnValues::Int { values: all, .. }) => {
                all.iter().all(|i| fits(*i, bits)).then(|| cells(values, file))?
            }
            (How::As(file), _) => cells(values, file),
            _ => None,
        }
    }
}

/// A file's value, of type `file` there, as one of type `ty` in the column `c`.
fn converted(v: PqValue, file: ColumnType, ty: &DeltaType, c: &DeltaColumn, path: &str) -> Res<Value> {
    match (&v, ty) {
        (PqValue::Int(i), DeltaType::Int(bits)) if !fits(*i, *bits) => bad(format!(
            "the file `{path}` holds {i}, out of the range of the column `{}`",
            c.name
        )),
        (PqValue::Date(days), DeltaType::TimestampNtz) => {
            let day = i64::from(*days).saturating_add(UNIX_DAY);
            super::parquet::ranged(Value::DateTime(day.saturating_mul(TICKS_PER_DAY)))
        }
        (_, DeltaType::Timestamp) => m_value(v, ColumnType::DateTimeZone),
        _ => m_value(v, file),
    }
}

/// Makes the values of a nested column.
struct Shape<'a> {
    column: &'a DeltaColumn,
    path: &'a str,
    widened: bool,
}

impl Shape<'_> {
    fn wrong<T>(&self, held: &str) -> Res<T> {
        other_type(self.column, self.path, held)
    }

    /// One value of the field `node`, as `ty` says it is: a struct as a record, an array as a list, a map as a
    /// list of records of a key and a value.
    fn value(&self, v: Nested, node: &Node, ty: &DeltaType) -> Res<Value> {
        if *ty == DeltaType::Void {
            return Ok(Value::Null);
        }
        match (v, ty, node.kind()) {
            // (a field that repeats, without the groups of a list around it, is one too)
            (Nested::List(items), DeltaType::Array(item), _) if node.is_repeated() => {
                self.list(items, |v| self.item(v, node, item))
            }
            (Nested::Null, _, _) => Ok(Value::Null),
            (v, _, _) => self.item(v, node, ty),
        }
    }

    fn list(&self, items: Vec<Nested>, of: impl Fn(Nested) -> Res<Value>) -> Res<Value> {
        Ok(Value::list(items.into_iter().map(of).collect::<Res<_>>()?))
    }

    /// One occurrence of a field.
    fn item(&self, v: Nested, node: &Node, ty: &DeltaType) -> Res<Value> {
        let (mut fields, kind) = match (v, node.kind()) {
            (Nested::Null, _) => return Ok(Value::Null),
            (Nested::Value(PqValue::Null), NodeKind::Value(_)) => return Ok(Value::Null),
            (Nested::Value(v), NodeKind::Value(file)) if holds(ty, file, self.widened) => {
                return converted(v, file, ty, self.column, self.path);
            }
            (Nested::Group(fields), kind) => (fields, kind),
            (_, kind) => return self.wrong(&format!("{kind:?}")),
        };
        let mut items = || match fields.pop() {
            Some((_, Nested::List(items))) => Ok(items),
            _ => self.wrong("nested"),
        };
        match (ty, kind, node.fields()) {
            (DeltaType::Array(ty), NodeKind::List, [inner]) => {
                let items = items()?;
                match item_of(node, inner) {
                    Some(item) => self.list(items, |v| match v {
                        Nested::Group(mut only) => match only.pop() {
                            Some((_, v)) => self.value(v, item, ty),
                            None => self.wrong("nested"),
                        },
                        _ => self.wrong("nested"),
                    }),
                    None => self.list(items, |v| self.item(v, inner, ty)),
                }
            }
            (DeltaType::Map(types), NodeKind::Map, [inner]) => {
                let [key, value] = inner.fields() else {
                    return self.wrong("nested");
                };
                let items = items()?;
                self.list(items, |v| match v {
                    Nested::Group(pair) => {
                        let mut pair = pair.into_iter().map(|(_, v)| v);
                        let (Some(k), Some(v)) = (pair.next(), pair.next()) else {
                            return self.wrong("nested");
                        };
                        let k = self.value(k, key, &types.0)?;
                        let v = self.value(v, value, &types.1)?;
                        let pair = vec![("key".into(), k), ("value".into(), v)];
                        Ok(Value::Record(Rc::new(Record::new(pair))))
                    }
                    _ => self.wrong("nested"),
                })
            }
            (DeltaType::Struct(columns), _, held) => {
                let mut out = Vec::with_capacity(columns.len());
                for c in columns {
                    let at = place(held.iter().map(|n| (n.name(), n.id())), c);
                    let v = match at.and_then(|at| held.get(at).zip(fields.get_mut(at))) {
                        Some((node, (_, v))) => {
                            self.value(std::mem::replace(v, Nested::Null), node, &c.ty)?
                        }
                        None => Value::Null,
                    };
                    out.push((Rc::clone(&c.name), v));
                }
                Ok(Value::Record(Rc::new(Record::new(out))))
            }
            _ => self.wrong(&format!("{kind:?}")),
        }
    }
}
