//! The fast path of the Navigator's query of a workbook item (`docs/formats/data-sources.md`,
//! *Fast Excel and JSON loading*):
//!
//! Role: load excel (fast-path)
//!
//! ```text
//! let
//!     Source = Excel.Workbook(File.Contents("…"), null, true),
//!     Ventes_Sheet = Source{[Item="Ventes",Kind="Sheet"]}[Data],
//!     #"Promoted Headers" = Table.PromoteHeaders(Ventes_Sheet, [PromoteAllScalars=true]),
//!     #"Changed Type" = Table.TransformColumnTypes(#"Promoted Headers", {{"Date", type date}, …})
//! in
//!     #"Changed Type"
//! ```
//!
//! (a sheet or an Excel table, with or without the header and type steps, also as nested
//! calls). Instead of a grid of M values, a table of them per step and the load's conversion
//! of each, the item's worksheet is read once, cell by cell, and each cell is converted straight
//! into its packed column (`packed::Filled`) with the conversions `Excel.Workbook`,
//! `Table.TransformColumnTypes` and the load make (`source::cell_value`, then `fastload::Conv`),
//! with exact fast forms for whole numbers, amounts, doubles, date serials and texts. The header
//! rows are promoted by the evaluator's own functions, and the workbook's other items are read for their header rows, for the errors
//! `Excel.Workbook` would raise on them. The worksheet part stays in the file and is inflated on
//! another thread while its cells are read; with a sink, the rows go to it [`CHUNK_ROWS`] at a
//! time when every column has its type (G137).
//!
//! The result is the evaluator's: same names, types, values, errors loaded as blanks, the same
//! row cap. A sheet whose rows are not written in order, whose cells reach past the columns of
//! its first row, or anything the evaluator reports returns `None`: the evaluator runs the
//! query. Not checked: a row cap or step limit the workbook's other items would hit when read
//! whole.

use std::rc::Rc;

use super::ast::Expr;
use super::convert::CultureInfo;
use super::eval::{Interp, values_equal};
use super::fastcsv::{CountSink, Steps};
use super::fastload::{Conv, Types, fail, types_step};
use super::fastremote::number;
use super::lib::source::{self, Book, BookFrom, CellRef, SheetEv, Walker, Wanted};
use super::packed::{Filled, Part, Parts};
use super::value::{Column, Facet, Kind, MType, Value, plain_real};
use crate::value as cv;
use crate::{CellValue, Error, SourceOptions, TableData};

/// Loads `main` by the fast path when it has the shape; `None` otherwise (the caller evaluates
/// it).
pub(super) fn try_load_into(
    main: &Expr,
    interp: &mut Interp,
    opts: &SourceOptions,
    sink: Option<CountSink<'_>>,
) -> Option<Result<(TableData, usize), Error>> {
    let (steps, body) = Steps::of(main, interp, opts);
    let top = steps.resolve(body);
    let (types, after) = types_step(&steps, interp, top)?;
    let (promote, item) = match steps.call(interp, after, "Table.PromoteHeaders") {
        Some(pa) => (Some(steps.value(interp, pa.get(1))?), steps.resolve(pa.first()?)),
        None => (None, after),
    };
    let Expr::Field(target, field, false) = item else {
        return None;
    };
    let Expr::Item(nav, key, false) = &**target else {
        return None;
    };
    if &**field != "Data" {
        return None;
    }
    let wb = steps.call(interp, steps.resolve(nav), "Excel.Workbook")?;
    let content = steps.value(interp, wb.first())?;
    let use_headers = source::use_headers(&steps.value(interp, wb.get(1))?).ok()?;
    steps.value(interp, wb.get(2))?;
    let key = steps.value(interp, Some(key))?;
    if !matches!(content, Value::Binary(_)) {
        return None;
    }
    // a file not read yet: its worksheet is inflated as it is read
    let path = match source::unread_file(&content) {
        Ok(p) => p?,
        Err(f) => return fail(f),
    };
    let book = match source::open_book(interp, BookFrom::File(path)) {
        Ok(b) => b,
        Err(f) => return fail(f),
    };
    // names whose first row is promoted: the evaluator reads them all for their errors
    if use_headers && !book.names.is_empty() {
        return None;
    }
    let wanted = find(&book, &key)?;
    if let Err(f) = source::check_other_items(interp, &book, use_headers, wanted) {
        return fail(f);
    }
    let (sheet, area) = match wanted {
        Wanted::Sheet(i) => (book.sheets.get(i)?, None),
        Wanted::Table(i, k) => {
            let s = book.sheets.get(i)?;
            let t = book.tables(s).into_iter().nth(k)?;
            if t.headless.is_some() || t.to.0 < t.from.0 || t.to.1 < t.from.1 {
                return None;
            }
            (s, Some((t.from, t.to)))
        }
        // (whole columns or rows: the sheet's used range is known only once it is read)
        Wanted::Name(i) => {
            let n = book.names.get(i)?;
            (book.sheets.get(n.sheet)?, Some(n.area.corners()?))
        }
    };
    let w = book.walk_whole(sheet)?;
    // the rows promoted: a table's header row or a sheet's first row with `useHeaders`, then
    // the header step's
    let first_promoted = matches!(wanted, Wanted::Table(..)) || use_headers;
    let item = Item {
        book: &book,
        area,
        first_promoted,
        k: usize::from(first_promoted) + usize::from(promote.is_some()),
        promote,
        opts,
    };
    load(interp, opts, w, &item, types.as_ref(), sink)
}

/// The item a navigation key names: exactly one item whose `Name`, `Item`, `Kind` and `Hidden`
/// equal the key's fields (a key of other fields: `None`).
fn find(book: &Book, key: &Value) -> Option<Wanted> {
    let Value::Record(key) = key else { return None };
    let mut hit = None;
    for (name, kind, hidden, which) in source::book_items(book) {
        let mut all = true;
        for (n, v) in key.names.iter().zip(key.values.iter()) {
            let cell = match &**n {
                "Name" | "Item" => Value::text(name.as_str()),
                "Kind" => Value::text(kind),
                "Hidden" => Value::Logical(hidden),
                _ => return None,
            };
            all &= values_equal(&cell, v);
        }
        if all {
            if hit.is_some() {
                return None;
            }
            hit = Some(which);
        }
    }
    hit
}

/// The item read.
struct Item<'b> {
    book: &'b Book,
    /// An Excel table's or a defined name's corners; `None`: the sheet's used range.
    area: Option<((usize, usize), (usize, usize))>,
    /// The grid's first row is promoted (an Excel table's header row; a sheet's first row with
    /// `useHeaders`).
    first_promoted: bool,
    /// The `Table.PromoteHeaders` step's options, when there is one.
    promote: Option<Value>,
    /// The rows promoted.
    k: usize,
    opts: &'b SourceOptions,
}

/// A column's fast form.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fast {
    None,
    /// No type: the value as it is.
    Any,
    Text,
    Int,
    Real,
    Currency,
    Date,
}

/// The column being loaded.
struct Out {
    conv: Conv,
    fast: Fast,
    values: Filled,
    errors: usize,
}

/// The columns, once the header rows are read.
struct Body {
    /// Sheet coordinates of the first data row and the first column.
    row0: usize,
    col0: usize,
    /// The header rows, a cell per column.
    header: Vec<Vec<Value>>,
    cols: Vec<Out>,
    culture: CultureInfo,
    /// Rows to the last data row seen.
    rows: usize,
    /// The data row the columns' values start at: the rows before are among the parts.
    base: usize,
    /// Columns are packed (for a sink).
    packed: bool,
}

/// Data rows a sink is handed at a time (G137); few in tests, so that small sheets are cut.
const CHUNK_ROWS: usize = if cfg!(test) { 40 } else { 1 << 16 };

impl Body {
    /// The rows from [`Body::base`] up to data row `to`, padded with blanks; the columns then start
    /// at `to`.
    fn take(&mut self, to: usize) -> Part {
        let rows = to.saturating_sub(self.base);
        let mut part = Part {
            rows,
            cols: Vec::with_capacity(self.cols.len()),
            errors: Vec::with_capacity(self.cols.len()),
        };
        for c in &mut self.cols {
            c.values.pad(rows);
            let next = Filled::new(c.conv.declared, self.packed);
            part.cols.push(std::mem::replace(&mut c.values, next));
            part.errors.push(std::mem::take(&mut c.errors));
        }
        self.base = to;
        part
    }

    fn convs(&self) -> Vec<Conv> {
        self.cols.iter().map(|c| c.conv.clone()).collect()
    }
}

fn load(
    interp: &mut Interp,
    opts: &SourceOptions,
    mut w: Walker<'_>,
    item: &Item<'_>,
    types: Option<&Types>,
    sink: Option<CountSink<'_>>,
) -> Option<Result<(TableData, usize), Error>> {
    let book = item.book;
    let shared = book.shared.as_slice();
    let parts = (shared, book.dates.as_slice(), book.shift);
    let nulls = !opts.strict_errors;
    // the grid's first row, once known; the cells of its first rows (the header rows, and a
    // sheet's first row, whose cells give the columns) are read before the columns are made
    let mut row0 = item.area.map(|(from, _)| from.0);
    let buffered = item.k.max(1);
    let mut first: Vec<(usize, usize, Value)> = Vec::new();
    let mut body: Option<Body> = None;
    let mut last_row = 0usize;
    let mut table = Parts::new(sink);
    while let Some(ev) = w.next() {
        let SheetEv::Cell(c) = ev else { continue };
        if !c.holds(shared.len()) {
            continue;
        }
        // rows are read in order (ECMA-376 Part 1, 18.3.1.73); a sheet written otherwise is
        // the evaluator's
        if c.row < last_row {
            return None;
        }
        last_row = c.row;
        if let Some((from, to)) = item.area
            && (c.row < from.0 || c.row > to.0 || c.col < from.1 || c.col > to.1)
        {
            continue;
        }
        let r0 = *row0.get_or_insert(c.row);
        let b = match &mut body {
            Some(b) => b,
            None if c.row < r0.saturating_add(buffered) => {
                first.push((c.row, c.col, source::cell_value(&c, parts, &interp.culture)));
                if let Err(e) = interp.tick(1) {
                    return fail(e);
                }
                continue;
            }
            None => match start(
                interp,
                item,
                &mut table,
                types,
                (std::mem::take(&mut first), r0, true),
                nulls,
            ) {
                Ok(b) => body.insert(b),
                Err(o) => return o,
            },
        };
        // the rows before this one are whole: they go to the load a chunk at a time
        if let Some(d) = c.row.checked_sub(b.row0)
            && d >= b.base.saturating_add(CHUNK_ROWS)
        {
            let part = b.take(d);
            if let Err(e) = table.add(&b.convs(), part) {
                // the column the rows lack may be one a later cell adds: the evaluator's
                let ends = b.col0..b.col0.saturating_add(b.cols.len());
                let mut wider = item.area.is_none() && !ends.contains(&c.col);
                while !wider
                    && item.area.is_none()
                    && let Some(ev) = w.next()
                {
                    if let SheetEv::Cell(c) = ev {
                        wider = c.holds(shared.len()) && (!ends.contains(&c.col) || c.row < last_row);
                    }
                }
                return (!wider).then_some(Err(e));
            }
        }
        let v = match fast(&c, b, parts) {
            Some(v) => v,
            None => Put::Value(source::cell_value(&c, parts, &interp.culture)),
        };
        if let Err(o) = put(interp, b, &mut table, (item, types, nulls), (c.row, c.col), v) {
            return o;
        }
    }
    // the sheet's text not UTF-8 or its part unreadable: the evaluator reports it
    if w.error().is_some() {
        return None;
    }
    drop(w);
    let mut b = match body {
        Some(b) => b,
        // no data cell after the first rows
        None => match start(interp, item, &mut table, types, (first, row0?, false), nulls) {
            Ok(b) => b,
            Err(o) => return o,
        },
    };
    let rows = match item.area {
        Some((from, to)) => (to.0 - from.0 + 1).saturating_sub(item.k),
        None => b.rows,
    };
    if let Err(e) = interp.check_rows(rows) {
        return fail(e);
    }
    // a type step naming a column the item does not have: the evaluator reports it
    if let Some(ty) = types
        && ty
            .ops
            .iter()
            .any(|(n, _)| !b.cols.iter().any(|c| c.conv.name == *n))
    {
        return None;
    }
    // (an Excel table's rows after the last one read are blank)
    let part = b.take(rows.max(b.base));
    let convs = b.convs();
    if let Err(e) = table.add(&convs, part) {
        return Some(Err(e));
    }
    Some(table.finish(&convs))
}

/// How the fast path stops: `None` (the evaluator runs the query) or its result.
type Stop = Option<Result<(TableData, usize), Error>>;

/// The names and types of the columns, the header rows (`width` cells each) promoted as the
/// evaluator promotes them.
fn header_names(
    interp: &mut Interp,
    item: &Item<'_>,
    header: &[Vec<Value>],
    width: usize,
) -> Result<Vec<Column>, Stop> {
    let flow = |f| Err(fail(f));
    let mut t =
        super::lib::table::make(interp, source::default_cols(width), header.to_vec()).or_else(flow)?;
    if item.first_promoted {
        t = super::lib::table::promote_all(interp, &t).or_else(flow)?;
    }
    if let Some(o) = &item.promote {
        t = super::lib::table::promote_headers(interp, &[t, o.clone()]).or_else(flow)?;
    }
    let Value::Table(t) = t else { return Err(None) };
    if !t.rows.is_empty() || t.columns.len() != width {
        return Err(None);
    }
    Ok(t.columns.clone())
}

/// A column named `c`, converted as the type step says.
fn column(c: &Column, types: Option<&Types>, packed: bool, opts: &SourceOptions) -> Result<Out, Stop> {
    let to = Types::of(types, &c.name);
    let fast = match to.as_ref().unwrap_or(&c.ty) {
        MType {
            kind: Kind::Any | Kind::AnyNonNull,
            ..
        } => Fast::Any,
        MType { kind: Kind::Text, .. } => Fast::Text,
        MType {
            kind: Kind::Date | Kind::DateTime,
            ..
        } => Fast::Date,
        MType {
            kind: Kind::Number,
            facet,
            ..
        } => match facet {
            Facet::Int64 => Fast::Int,
            Facet::Currency => Fast::Currency,
            Facet::None | Facet::Double => Fast::Real,
            _ => Fast::None,
        },
        _ => Fast::None,
    };
    let conv = Conv::new(c.name.to_string(), &c.ty, to).ok_or(None)?.noted(opts);
    Ok(Out {
        values: Filled::new(conv.declared, packed),
        conv,
        fast,
        errors: 0,
    })
}

/// The header rows promoted, the columns they name, and the first rows' other cells put in
/// them. `more`: data cells come after.
fn start(
    interp: &mut Interp,
    item: &Item<'_>,
    table: &mut Parts<'_>,
    types: Option<&Types>,
    (first, r0, more): (Vec<(usize, usize, Value)>, usize, bool),
    nulls: bool,
) -> Result<Body, Stop> {
    // a sheet's columns: those of its first row, widened by the cells of later rows to the right
    let (c0, c1) = match item.area {
        Some((from, to)) => (from.1, to.1),
        None => {
            let row = first.iter().filter(|(r, _, _)| *r == r0);
            let c0 = row.clone().map(|(_, c, _)| *c).min().ok_or(None)?;
            let c1 = first.iter().map(|(_, c, _)| *c).max().ok_or(None)?;
            (c0, c1)
        }
    };
    let width = c1 - c0 + 1;
    // a cell left of the first row's: the columns move, the evaluator's
    if width > interp.limits.max_columns || first.iter().any(|(_, c, _)| *c < c0) {
        return Err(None);
    }
    // the grid's first `k` rows (fewer when it has fewer rows), blank rows included
    let height = match item.area {
        Some((from, to)) => (to.0 - from.0 + 1).min(item.k),
        None if more => item.k,
        None => first
            .iter()
            .map(|(r, _, _)| r - r0 + 1)
            .max()
            .unwrap_or(0)
            .min(item.k),
    };
    let mut header = vec![vec![Value::Null; width]; height];
    let mut data = Vec::new();
    for (r, c, v) in first {
        match header.get_mut(r - r0) {
            Some(row) => {
                if let Some(slot) = row.get_mut(c - c0) {
                    *slot = v;
                }
            }
            None => data.push((r, c, v)),
        }
    }
    let names = header_names(interp, item, &header, width)?;
    let packed = table.has_sink();
    let culture = types.map_or_else(|| interp.culture.clone(), |t| t.culture.clone());
    let cols = names
        .iter()
        .map(|c| column(c, types, packed, item.opts))
        .collect::<Result<Vec<_>, _>>()?;
    let mut b = Body {
        row0: r0 + item.k,
        col0: c0,
        cols,
        header,
        culture,
        rows: 0,
        base: 0,
        packed,
    };
    for (r, c, v) in data {
        put(interp, &mut b, table, (item, types, nulls), (r, c), Put::Value(v))?;
    }
    Ok(b)
}

/// Widens the columns to `width`: a sheet's cell right of its first row's. The columns on the
/// left keep their names (a promoted name depends on the columns before it only).
fn widen(
    interp: &mut Interp,
    b: &mut Body,
    table: &mut Parts<'_>,
    (item, types): (&Item<'_>, Option<&Types>),
    width: usize,
) -> Result<(), Stop> {
    // (rows the sink took had fewer columns)
    if item.area.is_some() || table.is_sunk() || width > interp.limits.max_columns {
        return Err(None);
    }
    for row in &mut b.header {
        row.resize(width, Value::Null);
    }
    let names = header_names(interp, item, &b.header, width)?;
    if names.iter().zip(&b.cols).any(|(n, c)| *n.name != *c.conv.name) {
        return Err(None);
    }
    for c in names.get(b.cols.len()..).unwrap_or_default() {
        let out = column(c, types, b.packed, item.opts)?;
        // blank in the rows before
        for part in table.held() {
            let mut blank = Filled::new(out.conv.declared, b.packed);
            blank.pad(part.rows);
            part.cols.push(blank);
            part.errors.push(0);
        }
        b.cols.push(out);
    }
    Ok(())
}

/// A data cell's value.
enum Put<'a> {
    /// As the column holds it.
    Cell(CellValue),
    Text(&'a str),
    /// To convert.
    Value(Value),
}

/// One data cell into its column.
fn put(
    interp: &mut Interp,
    b: &mut Body,
    table: &mut Parts<'_>,
    (item, types, nulls): (&Item<'_>, Option<&Types>, bool),
    (row, col): (usize, usize),
    v: Put<'_>,
) -> Result<(), Stop> {
    let (Some(d), Some(j)) = (row.checked_sub(b.row0), col.checked_sub(b.col0)) else {
        return Err(None);
    };
    if j >= b.cols.len() {
        widen(interp, b, table, (item, types), j + 1)?;
    }
    if d >= b.rows {
        b.rows = d + 1;
        interp.check_rows(b.rows).map_err(fail)?;
    }
    interp.tick(1).map_err(fail)?;
    let out = b.cols.get_mut(j).ok_or(None)?;
    // its place in the values held (a row before them: given twice, the evaluator's)
    let i = d.checked_sub(b.base).ok_or(None)?;
    // a cell given twice: the evaluator's
    if out.values.len() > i {
        return Err(None);
    }
    out.values.pad(i);
    match v {
        Put::Cell(v) => out.values.push(v),
        Put::Text(t) => out.values.push_text(t),
        Put::Value(m) => {
            let mut erred = false;
            let v = out.conv.load(m, &b.culture, nulls, &mut erred).ok_or(None)?;
            out.errors += usize::from(erred);
            out.values.push(v);
        }
    }
    Ok(())
}

/// A cell's value as its column holds it, when its text has a plain form that converts exactly so
/// (`None`: the general conversion).
fn fast<'c>(
    c: &CellRef<'c>,
    b: &Body,
    (shared, dates, shift): (&'c [Rc<str>], &[bool], i64),
) -> Option<Put<'c>> {
    let f = b.cols.get(c.col.checked_sub(b.col0)?)?.fast;
    match (c.ctype, f) {
        (_, Fast::None) | ("b" | "e" | "d", _) => return None,
        ("s", Fast::Text | Fast::Any) => {
            let i = c.val?.trim().parse::<usize>().ok()?;
            return shared.get(i).map(|t| Put::Text(t));
        }
        ("str", Fast::Text | Fast::Any) => return c.val.map(Put::Text),
        ("inlineStr", Fast::Text | Fast::Any) => return Some(Put::Text(c.inline)),
        ("s" | "str" | "inlineStr", _) => return None,
        _ => {}
    }
    let v = c.val?;
    let date = dates.get(c.style).copied().unwrap_or(false);
    let cell = match f {
        Fast::Int if !date => cv::fast_int(v).map(CellValue::Int),
        Fast::Currency if !date => cv::fast_fixed(v, b'.').map(CellValue::Decimal),
        Fast::Real if !date => plain_real(v).map(CellValue::Real),
        Fast::Any if !date => plain_real(v).map(|x| number(x, None)),
        // a whole serial past Excel's phantom 1900-02-29, up to 9999-12-31
        Fast::Date | Fast::Any if date => {
            let n = cv::fast_int(v)?;
            let days = n.checked_add(shift)?;
            (n >= 61 && days <= 2_958_465).then_some(CellValue::DateTime(days as f64))
        }
        _ => None,
    };
    cell.map(Put::Cell)
}
