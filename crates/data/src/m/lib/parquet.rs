//! `Parquet.Document`: Parquet files read by `bicraft-parquet` and typed as `docs/formats/parquet.md`
//! (*Types*, *Nested columns*) says.

use std::rc::Rc;

use bicraft_parquet::nested::{Kind as NodeKind, Nested, Node, Reader as NestedReader};
use bicraft_parquet::{ColumnType, ColumnValues, Error as PqError, TextValues, Validity};

use super::columns::on_pool;
use super::misc::binary;
use super::table::{MANY_RECORDS, make, make_rows};
use super::{Builtin, arg, b, conv_err};
use crate::m::cols::{Builder, Cell, Col, Joined, Rows, put_together};
use crate::m::decimal::Dec;
use crate::m::eval::{Interp, TICKS_PER_DAY, in_range};
use crate::m::value::{Column, Facet, Flow, Kind, MType, Num, Record, Res, Value, err, fatal, unsupported};

pub(crate) static FUNCS: &[Builtin] = &[b("Parquet.Document", 1, 2, parquet_document)];

/// Days from 1899-12-30 (M's day 0) to 1970-01-01 (Parquet's).
pub(crate) const UNIX_DAY: i64 = 25_569;

pub(crate) fn m_type(t: ColumnType) -> MType {
    let num = |f| MType::facet(Kind::Number, f);
    match t {
        ColumnType::Logical => MType::prim(Kind::Logical),
        ColumnType::Int8 => num(Facet::Int8),
        ColumnType::Int16 => num(Facet::Int16),
        ColumnType::Int32 => num(Facet::Int32),
        ColumnType::Int64 => num(Facet::Int64),
        ColumnType::Byte => num(Facet::Byte),
        ColumnType::Decimal => num(Facet::Decimal),
        ColumnType::Single => num(Facet::Single),
        ColumnType::Double => num(Facet::Double),
        ColumnType::Date => MType::prim(Kind::Date),
        ColumnType::Time => MType::prim(Kind::Time),
        ColumnType::DateTime => MType::prim(Kind::DateTime),
        ColumnType::DateTimeZone => MType::prim(Kind::DateTimeZone),
        ColumnType::Text => MType::prim(Kind::Text),
        ColumnType::Binary => MType::prim(Kind::Binary),
        ColumnType::Null => MType::any(),
    }
}

/// A decimal as an exact number where it fits one, else its double.
pub(crate) fn decimal(unscaled: i128, scale: u32) -> Num {
    match Dec::from_parts(unscaled.unsigned_abs(), scale, unscaled < 0) {
        Some(d) => Num::D(d),
        None => Num::F(unscaled as f64 / 10f64.powi(i32::try_from(scale).unwrap_or(i32::MAX))),
    }
}

/// [`decimal`]'s doubles.
pub(crate) fn doubles(unscaled: &[i128], scale: u32) -> Vec<f64> {
    // what `Dec::to_f64` divides a mantissa of at most 64 bits by
    let power = (scale <= 28).then(|| super::super::decimal::pow10_f64(scale));
    let one = |v: &i128| match (power, u64::try_from(v.unsigned_abs())) {
        (Some(power), Ok(mantissa)) => {
            let x = mantissa as f64 / power;
            if *v < 0 { -x } else { x }
        }
        _ => decimal(*v, scale).f(),
    };
    unscaled.iter().map(one).collect()
}

/// A date or datetime outside years 100–9999 becomes an error in its cell.
pub(crate) fn ranged(v: Value) -> Res<Value> {
    in_cell(in_range(v))
}

/// A value error as the cell's value.
pub(super) fn in_cell(v: Res<Value>) -> Res<Value> {
    match v {
        Ok(v) => Ok(v),
        Err(Flow::Err(e)) => Ok(Value::Error(e)),
        Err(f) => Err(f),
    }
}

pub(crate) fn m_value(v: bicraft_parquet::Value, t: ColumnType) -> Res<Value> {
    use bicraft_parquet::Value as P;
    let epoch = UNIX_DAY * TICKS_PER_DAY;
    Ok(match v {
        P::Null => Value::Null,
        P::Bool(b) => Value::Logical(b),
        P::Int(i) => Value::Number(Num::int(i128::from(i))),
        P::Double(x) => Value::num(x),
        P::Decimal { unscaled, scale } => Value::Number(decimal(unscaled, scale)),
        P::Date(d) => ranged(Value::Date(i64::from(d) + UNIX_DAY))?,
        P::Time(t) => Value::Time(t),
        P::Timestamp(since) => {
            // (past the ticks an integer holds, far out of range: an error in its cell too)
            let local = since.saturating_add(epoch);
            ranged(if t == ColumnType::DateTimeZone {
                Value::DateTimeZone(local, 0)
            } else {
                Value::DateTime(local)
            })?
        }
        P::Text(s) => Value::text(s),
        P::Bytes(b) => Value::bytes(b),
    })
}

/// The reader's caps from the evaluator's: rows and columns as the evaluator's, a page at most
/// [`crate::Limits::max_bytes`], the texts kept at most four times that. The file's own size is
/// not capped: it is read column chunk by column chunk.
pub(crate) fn caps(limits: &crate::Limits) -> bicraft_parquet::Caps {
    bicraft_parquet::Caps {
        max_rows: limits.max_rows,
        max_columns: limits.max_columns,
        max_page_bytes: limits.max_bytes,
        max_value_bytes: limits.max_cell_bytes,
        max_value_total: limits.max_bytes.saturating_mul(4),
        ..bicraft_parquet::Caps::default()
    }
}

/// A reader error as the evaluator's.
pub(crate) fn pq_err<T>(e: PqError) -> Res<T> {
    match e {
        PqError::Limit(m) => fatal(crate::Error::LimitExceeded(m)),
        PqError::Unsupported(m) => unsupported(format!("Parquet files: {m}")),
        e @ PqError::Malformed(_) => err("DataFormat.Error", format!("The file is {e}.")),
    }
}

/// The bytes of a Parquet file: in memory, or a file not read yet, read range by range.
pub(crate) enum Source {
    Memory(Rc<Vec<u8>>),
    File(bicraft_parquet::FileSource),
}

impl bicraft_parquet::Source for Source {
    fn size(&self) -> u64 {
        match self {
            Source::Memory(b) => b.len() as u64,
            Source::File(f) => f.size(),
        }
    }

    fn read_at(&mut self, offset: u64, len: usize) -> bicraft_parquet::Result<std::borrow::Cow<'_, [u8]>> {
        match self {
            Source::Memory(b) => {
                let range = usize::try_from(offset)
                    .ok()
                    .and_then(|start| Some(start..start.checked_add(len)?));
                range
                    .and_then(|r| b.get(r))
                    .map(std::borrow::Cow::Borrowed)
                    .ok_or_else(|| PqError::Malformed("a range lies outside the file".into()))
            }
            Source::File(f) => f.read_at(offset, len),
        }
    }
}

/// The bytes of a binary value: a file read range by range, or the bytes in memory.
pub(crate) fn source(v: &Value) -> Res<Source> {
    let Value::Binary(bin) = v else {
        return conv_err(v, "Binary");
    };
    let src = match bin.file_path() {
        Some(path) => match bicraft_parquet::FileSource::open(path) {
            Ok(f) => Source::File(f),
            Err(e) => {
                return err(
                    "DataSource.Error",
                    format!("Could not read file '{}': {e}.", path.display()),
                );
            }
        },
        None => Source::Memory(binary(v)?),
    };
    Ok(src)
}

/// Opens the Parquet file of a binary value; its nested columns are left aside.
pub(crate) fn open(interp: &Interp, v: &Value) -> Res<bicraft_parquet::Reader<Source>> {
    match bicraft_parquet::Reader::open_some(source(v)?, &caps(&interp.limits), &|_| true) {
        Ok(r) => Ok(r),
        Err(e) => pq_err(e),
    }
}

/// Whether a load holds a column's values: a model has no binary column (`m::unloaded`).
pub(crate) fn loaded(t: ColumnType) -> bool {
    t != ColumnType::Binary
}

/// Opens the file a binary value names, for the fast path (`fastparquet`): a file read range by
/// range, never a binary already in memory (whose bytes the evaluator reads). The columns a load
/// leaves out are not read.
pub(crate) fn open_file(
    interp: &Interp,
    path: &std::path::Path,
) -> Res<bicraft_parquet::Reader<bicraft_parquet::FileSource>> {
    let src = match bicraft_parquet::FileSource::open(path) {
        Ok(f) => f,
        Err(e) => {
            return err(
                "DataSource.Error",
                format!("Could not read file '{}': {e}.", path.display()),
            );
        }
    };
    match bicraft_parquet::Reader::open_some(src, &caps(&interp.limits), &loaded) {
        Ok(r) => Ok(r),
        Err(e) => pq_err(e),
    }
}

/// `Parquet.Document`'s options: none is read.
pub(crate) fn check_options(v: &Value) -> Res<()> {
    super::arrow::check_options("Parquet.Document", v)
}

/// The M columns of a file's flat columns.
pub(crate) fn m_columns(cols: &[(String, ColumnType)]) -> Vec<Column> {
    cols.iter()
        .map(|(name, ty)| Column {
            name: Rc::from(name.as_str()),
            ty: m_type(*ty),
        })
        .collect()
}

/// A nested column's value: a repeated field as a list, a group as a record.
fn tree(v: Nested, node: &Node) -> Res<Value> {
    match v {
        Nested::List(items) if node.is_repeated() => {
            let items = items.into_iter().map(|v| content(v, node));
            Ok(Value::list(items.collect::<Res<_>>()?))
        }
        v => content(v, node),
    }
}

/// One occurrence of a field: a `LIST` as the list of its items, a `MAP` as a list of records of a key
/// and a value.
fn content(v: Nested, node: &Node) -> Res<Value> {
    let other = || {
        err(
            "DataFormat.Error",
            "A nested Parquet value has another shape than its column.",
        )
    };
    let mut fields = match (v, node.kind()) {
        (Nested::Null, _) => return Ok(Value::Null),
        (Nested::Value(v), NodeKind::Value(t)) => return m_value(v, t),
        (Nested::Group(fields), _) => fields,
        _ => return other(),
    };
    if let (NodeKind::List | NodeKind::Map, [inner]) = (node.kind(), node.fields()) {
        let Some((_, Nested::List(items))) = fields.pop() else {
            return other();
        };
        let item = item_of(node, inner);
        let items = items.into_iter().map(|v| match (item, v) {
            (Some(item), Nested::Group(mut only)) => match only.pop() {
                Some((_, v)) => tree(v, item),
                None => other(),
            },
            (_, v) => content(v, inner),
        });
        return Ok(Value::list(items.collect::<Res<_>>()?));
    }
    let mut out = Vec::with_capacity(fields.len());
    for ((name, v), node) in fields.into_iter().zip(node.fields()) {
        out.push((Rc::from(&*name), tree(v, node)?));
    }
    Ok(Value::Record(Rc::new(Record::new(out))))
}

/// The field that is the item of `list`, whose repeated field is `inner`; `None`: `inner` is itself the item.
pub(super) fn item_of<'n>(list: &Node, inner: &'n Node) -> Option<&'n Node> {
    match inner.fields() {
        // the item is the repeated group's one field, unless that repeats or the group has a name older
        // writers gave one that is itself the item (LogicalTypes.md of apache/parquet-format, "Lists")
        [item]
            if list.kind() == NodeKind::List
                && !item.is_repeated()
                && !is_item(inner.name(), list.name()) =>
        {
            Some(item)
        }
        _ => None,
    }
}

/// Whether the repeated group `name` of the list `list` is itself the item.
fn is_item(name: &str, list: &str) -> bool {
    name == "array" || name.strip_suffix("_tuple") == Some(list)
}

/// The first `rows` values of each nested column of `file`, one list per column.
fn nested(interp: &mut Interp, file: &Value, names: &[&str], rows: usize) -> Res<Vec<Vec<Value>>> {
    let select = |path: &[&str]| path.first().is_some_and(|c| names.contains(c));
    let mut reader = match NestedReader::open(source(file)?, &caps(&interp.limits), &select) {
        Ok(r) => r,
        Err(e) => return pq_err(e),
    };
    // a group without fields has no column of the file to say which rows hold it
    if reader.fields().len() != names.len() {
        return pq_err(PqError::Unsupported("a group without fields".into()));
    }
    let mut out: Vec<Vec<Value>> = names.iter().map(|_| Vec::new()).collect();
    for i in 0..reader.groups() {
        let have = out.first().map_or(rows, Vec::len);
        if have >= rows {
            break;
        }
        let group = match reader.read_first(i, rows - have) {
            Ok(g) => g,
            Err(e) => return pq_err(e),
        };
        interp.tick((group.len() as u64).saturating_mul(names.len() as u64))?;
        for row in group.into_iter().take(rows - have) {
            let Nested::Group(fields) = row else { continue };
            for ((column, (_, v)), node) in out.iter_mut().zip(fields).zip(reader.fields()) {
                column.push(tree(v, node)?);
            }
        }
    }
    Ok(out)
}

/// One column of a row group as cells; `None` when a value of it has none.
pub(super) fn cells(values: &ColumnValues, ty: ColumnType) -> Option<Builder> {
    let rows = values.rows();
    let mut out = Builder::with_capacity(rows);
    // a row's cell from the next value of the column, or a null
    fn each<T: Copy>(
        out: &mut Builder,
        values: &[T],
        valid: &Validity,
        cell: impl Fn(T) -> Option<Cell<'static>>,
    ) -> Option<()> {
        let mut values = values.iter();
        for row in 0..valid.rows() {
            let c = if valid.is_valid(row) {
                cell(*values.next()?)?
            } else {
                Cell::Null
            };
            out.push(&c);
        }
        Some(())
    }
    // any other value as the row form makes it
    let made = |v: bicraft_parquet::Value| Cell::of(&m_value(v, ty).ok()?).map(Cell::into_owned);
    match values {
        ColumnValues::Null { rows } => (0..*rows).for_each(|_| {
            out.push(&Cell::Null);
        }),
        ColumnValues::Bool { values, valid } => each(&mut out, values, valid, |b| Some(Cell::Logical(b)))?,
        ColumnValues::Int { values, valid } => each(&mut out, values, valid, |i| match i {
            // what `Num::int` makes a double
            -999_999_999_999_999..=999_999_999_999_999 => Some(Cell::Double(i as f64)),
            i => made(bicraft_parquet::Value::Int(i)),
        })?,
        ColumnValues::Double { values, valid } => each(&mut out, values, valid, |x| Some(Cell::Double(x)))?,
        ColumnValues::Date { days, valid } => {
            each(&mut out, days, valid, |d| made(bicraft_parquet::Value::Date(d)))?;
        }
        ColumnValues::Time { ticks, valid } => {
            each(&mut out, ticks, valid, |t| made(bicraft_parquet::Value::Time(t)))?;
        }
        ColumnValues::Timestamp { ticks, valid } if ty != ColumnType::DateTimeZone => {
            each(&mut out, ticks, valid, |t| {
                made(bicraft_parquet::Value::Timestamp(t))
            })?;
        }
        ColumnValues::Decimal {
            unscaled,
            wide,
            scale,
            valid,
        } if wide.is_empty() => each(&mut out, unscaled, valid, |v| {
            made(bicraft_parquet::Value::Decimal {
                unscaled: v,
                scale: *scale,
            })
        })?,
        ColumnValues::Text(TextValues::Dictionary {
            entries,
            codes,
            valid,
        }) => {
            // a text of the dictionary is held once
            let placed = (0..entries.len())
                .map(|i| out.place(entries.get(i)?))
                .collect::<Option<Vec<_>>>()?;
            for (row, code) in codes.iter().enumerate() {
                if valid.is_valid(row) {
                    out.push_placed(*placed.get(*code as usize)?);
                } else {
                    out.push(&Cell::Null);
                }
            }
        }
        ColumnValues::Text(TextValues::Plain {
            offsets,
            bytes,
            valid,
        }) => {
            for (row, at) in offsets.windows(2).enumerate() {
                let [from, to] = at else { return None };
                let c = if valid.is_valid(row) {
                    Cell::Text(String::from_utf8_lossy(bytes.get(*from as usize..*to as usize)?))
                } else {
                    Cell::Null
                };
                if !out.push(&c) {
                    return None;
                }
            }
        }
        _ => return None,
    }
    Some(out)
}

/// A file without nested columns, its row groups read one after the other straight into columns.
pub(crate) struct Columnar {
    reader: bicraft_parquet::Reader<Source>,
    kinds: Vec<(String, ColumnType)>,
    caps: bicraft_parquet::Caps,
    /// The row group read next.
    next: usize,
}

impl Columnar {
    /// The file of a binary value, of which `most` rows at a time are held; `None` when the row form reads it,
    /// which gives the error if there is one.
    pub(crate) fn of(interp: &Interp, file: &Value, most: Option<usize>) -> Res<Option<Self>> {
        if interp.by_rows {
            return Ok(None);
        }
        // a cell takes nine bytes here: the memory a load may take is the limit
        let cells = interp.limits.max_load_bytes / 9;
        let caps = bicraft_parquet::Caps {
            max_cells: cells as u64,
            ..caps(&interp.limits)
        };
        // (only the rows held count)
        let given = match most {
            Some(_) => bicraft_parquet::Caps {
                max_rows: usize::MAX,
                max_cells: u64::MAX,
                ..caps.clone()
            },
            None => caps.clone(),
        };
        let Ok(reader) = bicraft_parquet::Reader::open_some(source(file)?, &given, &|_| true) else {
            return Ok(None);
        };
        let kinds = reader.columns();
        let rows = most.map_or(reader.rows(), |m| m.min(reader.rows()));
        if reader.rows().min(rows) < MANY_RECORDS
            || rows > interp.limits.max_rows
            || rows.saturating_mul(kinds.len()) > cells
            || reader.order().iter().any(std::result::Result::is_err)
        {
            return Ok(None);
        }
        Ok(Some(Self {
            reader,
            kinds,
            caps,
            next: 0,
        }))
    }

    pub(crate) fn rows(&self) -> usize {
        self.reader.rows()
    }

    /// The names of the file's columns.
    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.kinds.iter().map(|(n, _)| n.as_str())
    }

    /// The bytes the cells of the file take, about, before their texts.
    pub(crate) fn bytes(&self) -> usize {
        self.rows().saturating_mul(self.kinds.len()).saturating_mul(9)
    }

    /// Reads the columns at these places alone.
    pub(crate) fn select(&mut self, places: &[usize]) {
        self.reader.select(places);
        self.kinds = self.reader.columns();
    }

    /// The next row groups, of `rows` rows or some more, or fewer at the end; at most `rows` when it is `exact`.
    /// `Some(None)`: there is none left. `None`: the row form reads the file.
    pub(crate) fn read(
        &mut self,
        interp: &mut Interp,
        rows: usize,
        exact: bool,
    ) -> Res<Option<Option<Value>>> {
        let sizes = self.reader.groups().to_vec();
        let mut count = 0usize;
        for n in sizes.iter().skip(self.next) {
            if count >= rows {
                break;
            }
            count = count.saturating_add(*n);
        }
        if self.next > 0 && self.next >= sizes.len() {
            return Ok(Some(None));
        }
        let rows = if exact { count.min(rows) } else { count };
        let kinds = &self.kinds;
        interp.check_room(rows.saturating_mul(kinds.len()).saturating_mul(9))?;
        let mut budget = bicraft_parquet::Budget::new(self.caps.max_value_bytes, self.caps.max_value_total);
        let mut parts: Vec<Vec<Builder>> = kinds.iter().map(|_| Vec::new()).collect();
        // the columns with a value that has no cell (a date with a time zone, an error), made here
        let mut odd: Vec<Option<Joined>> = kinds.iter().map(|_| None).collect();
        let mut left = rows;
        // (a file without a row group is read once)
        self.next = self.next.max(usize::from(sizes.is_empty()));
        while left > 0 {
            let Some(n) = sizes.get(self.next) else { break };
            interp.check_stop()?;
            let Ok(group) = self.reader.read_group_typed(self.next, left, &mut budget) else {
                return Ok(None);
            };
            self.next = self.next.saturating_add(1);
            let made = on_pool(group.len(), |c| {
                group
                    .get(c)
                    .zip(kinds.get(c))
                    .and_then(|(v, (_, ty))| cells(v, *ty))
            });
            let columns = parts.iter_mut().zip(&mut odd).zip(group.iter().zip(kinds));
            for (((before, odd), (values, (_, ty))), part) in columns.zip(made) {
                match (part, odd.as_mut()) {
                    (Some(part), None) => before.push(part),
                    (Some(part), Some(out)) => out.append(part, &mut std::iter::empty()),
                    (None, _) => {
                        let out = odd.get_or_insert_with(|| {
                            let mut out = Joined::with_capacity(rows);
                            for part in std::mem::take(before) {
                                out.append(part, &mut std::iter::empty());
                            }
                            out
                        });
                        for v in values.to_values() {
                            match m_value(v, *ty) {
                                Ok(v) => out.push(&v),
                                // an error of the whole read
                                Err(_) => return Ok(None),
                            }
                        }
                    }
                }
            }
            left = left.saturating_sub(*n);
        }
        let kept = (0..)
            .zip(parts)
            .filter(|(c, _)| odd.get(*c).is_some_and(Option::is_none));
        let Some(made) = put_together(kept.map(|(_, p)| p).collect(), rows) else {
            return Ok(None);
        };
        let mut made = made.into_iter();
        let cols: Vec<Rc<Col>> = odd
            .into_iter()
            .filter_map(|odd| match odd {
                Some(out) => Some(Rc::new(Col::Cells(out.finish()))),
                None => made.next(),
            })
            .collect();
        interp.tick((rows as u64).saturating_mul(kinds.len() as u64))?;
        make_rows(interp, m_columns(kinds), Rows::of_cols(rows, cols)).map(|t| Some(Some(t)))
    }
}

/// The first `max` rows of a file without nested columns; `None` when the row form reads it.
fn columnar(interp: &mut Interp, file: &Value, max: Option<usize>) -> Res<Option<Value>> {
    let Some(mut reader) = Columnar::of(interp, file, None)? else {
        return Ok(None);
    };
    let rows = max.map_or(reader.rows(), |m| m.min(reader.rows()));
    if rows < MANY_RECORDS {
        return Ok(None);
    }
    Ok(reader.read(interp, rows, true)?.flatten())
}

fn parquet_document(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    // the first rows only under `Table.FirstN` (`eval::prefix`): the first row groups
    let max = interp.row_hint.take();
    if !matches!(arg(a, 0), Value::Binary(_)) {
        return conv_err(arg(a, 0), "Binary");
    }
    check_options(arg(a, 1))?;
    if let Some(t) = columnar(interp, arg(a, 0), max)? {
        return Ok(t);
    }
    let mut reader = open(interp, arg(a, 0))?;
    let order = reader.order();
    let flat = m_columns(&reader.columns());
    let doc = match reader.read_rows(max) {
        Ok(d) => d,
        Err(e) => return pq_err(e),
    };
    interp.tick((doc.rows as u64).saturating_mul(doc.columns.len() as u64))?;
    let names: Vec<&str> = order
        .iter()
        .filter_map(|c| c.as_ref().err().map(String::as_str))
        .collect();
    let mut trees = if names.is_empty() {
        Vec::new()
    } else {
        nested(interp, arg(a, 0), &names, doc.rows)?
    }
    .into_iter();
    // a model load leaves such a column out, as a connector's structured one
    let structured = |name: &str| Column {
        name: Rc::from(name),
        ty: MType::any().with_ext(|e| e.structured = true),
    };
    let columns: Vec<Column> = order
        .iter()
        .filter_map(|c| match c {
            Ok(i) => flat.get(*i).cloned(),
            Err(name) => Some(structured(name)),
        })
        .collect();
    // the values of the file's columns, in the same order
    let mut read = doc.columns.into_iter();
    let mut values = order.iter().map(|c| match c {
        Ok(_) => read.next().map(|c| (c.ty, c.values)).ok_or(()),
        Err(_) => Err(()),
    });
    if doc.rows >= MANY_RECORDS && !interp.by_rows {
        let mut cols = Vec::with_capacity(columns.len());
        for c in &mut values {
            let mut out = Joined::with_capacity(doc.rows);
            match c {
                Ok((ty, values)) => {
                    for v in values {
                        match v {
                            bicraft_parquet::Value::Text(s) => out.push_cell(&Cell::Text(s.into())),
                            v => out.push(&m_value(v, ty)?),
                        }
                    }
                }
                Err(()) => trees.next().unwrap_or_default().iter().for_each(|v| out.push(v)),
            }
            cols.push(out);
        }
        return make_rows(interp, columns, Rows::of_joined(doc.rows, cols));
    }
    let mut rows: Vec<Vec<Value>> = (0..doc.rows).map(|_| Vec::with_capacity(columns.len())).collect();
    for c in &mut values {
        match c {
            Ok((ty, values)) => {
                for (row, v) in rows.iter_mut().zip(values) {
                    row.push(m_value(v, ty)?);
                }
            }
            Err(()) => {
                for (row, v) in rows.iter_mut().zip(trees.next().unwrap_or_default()) {
                    row.push(v);
                }
            }
        }
    }
    make(interp, columns, rows)
}
