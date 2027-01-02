//! The table steps run on columns (G248; docs/formats/data-sources.md, *Steps by blocks*).
//!
//! Role: evaluate table step (fast-path)
//!
//! Each function is the columnar form of the step of the same name in [`super::table`], which
//! tries it first and runs row by row when it returns `None`: a small table held as values, nested
//! or odd values where the step compares cells, an option without a columnar form. Values, errors,
//! the row that raises one first and the steps counted are those of the row form, which the
//! differential tests (`m::tests_columns`) compare.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::hash::BuildHasher as _;
use std::rc::Rc;
use std::sync::Arc;

use bicraft_scan::pool;

use super::sorting::Packed;
use super::table::Key;
use crate::m::cols::{Builder, Cell, Cells, Col, Cols, Joined, NONE, Nested, Rows, View, gather, ready, tag};
use crate::m::convert::{self, CultureInfo};
use crate::m::eval::Interp;
use crate::m::eval::blocks::{BLOCK, ByField, ByRow, Input, Stop, Want, Worker, fields_read, row_of};
use crate::m::eval::{TICKS_PER_DAY, cmp_text};
use crate::m::value::{Facet, Func, Kind, MType, Res, Table, Value};
use crate::stamp::Losing;
use crate::value as cv;

/// The columns `src` names of `t`, in its order; `None` in it is a column of nulls.
pub(super) fn select(interp: &Interp, t: &Table, src: &[Option<usize>]) -> Option<Rows> {
    let cols = interp.cols(t)?;
    let mut nulls = None;
    let mut out = Vec::with_capacity(src.len());
    for s in src {
        out.push(match s {
            Some(i) => Rc::clone(cols.get(*i)?),
            None => Rc::clone(nulls.get_or_insert_with(|| Rc::new(Col::Cells(Cells::nulls(t.rows.len()))))),
        });
    }
    Some(Rows::of_cols(t.rows.len(), out))
}

/// `t` with a last column whose value in row `i` is `at(i)`.
pub(super) fn push(interp: &Interp, t: &Table, at: impl Fn(usize) -> Value) -> Option<Rows> {
    let cols = interp.cols(t)?;
    let mut out = Joined::with_capacity(t.rows.len());
    for i in 0..t.rows.len() {
        out.push(&at(i));
    }
    let mut cols = cols.to_vec();
    cols.push(Rc::new(Col::Cells(out.finish())));
    Some(Rows::of_cols(t.rows.len(), cols))
}

/// `Table.SelectRows(t, f)`.
pub(super) fn filter(interp: &mut Interp, t: &Table, f: &Value) -> Res<Option<Rows>> {
    let Some(cols) = interp.cols(t).or_else(|| interp.cols_here(t)) else {
        return Ok(None);
    };
    let (names, used) = (t.names(), fields_read(f, t));
    let mut slow = |i: &mut Interp, row: usize| {
        i.tick(1)?;
        let r = i.call(f, vec![row_of(t, &names, used.as_deref(), row)]);
        super::table::truthy(r).map(Value::Logical)
    };
    let of: Vec<&Col> = cols.iter().map(|c| &**c).collect();
    let kept = interp.each_column(f, Input::Row(t), &of, t.rows.len(), true, &mut slow)?;
    let v = kept.view();
    let pick: Vec<u32> = (0..t.rows.len())
        .filter(|&i| v.tag(i) == tag::LOGICAL && v.bits(i) != 0)
        .map(|i| i as u32)
        .collect();
    if pick.len() == t.rows.len() {
        return Ok(Some(Rows::of_cols(t.rows.len(), cols.to_vec())));
    }
    Ok(Some(Rows::of_cols(pick.len(), gather(cols, &pick))))
}

/// `Table.AddColumn(t, _, f)`.
pub(super) fn add(interp: &mut Interp, t: &Table, f: &Value) -> Res<Option<Rows>> {
    let Some(made) = transform_rows(interp, t, f)? else {
        return Ok(None);
    };
    let mut out = interp.cols(t).map_or_else(Vec::new, |c| c.to_vec());
    out.push(Rc::new(made));
    Ok(Some(Rows::of_cols(t.rows.len(), out)))
}

/// What `f` gives of each row of `t`, as `Table.TransformRows(t, f)` lists it.
pub(super) fn transform_rows(interp: &mut Interp, t: &Table, f: &Value) -> Res<Option<Col>> {
    let Some(cols) = interp.cols(t) else {
        return Ok(None);
    };
    let (names, used) = (t.names(), fields_read(f, t));
    let mut slow = |i: &mut Interp, row: usize| {
        i.tick(1)?;
        Value::store(i.call(f, vec![row_of(t, &names, used.as_deref(), row)]))
    };
    let of: Vec<&Col> = cols.iter().map(|c| &**c).collect();
    values_of(interp, f, Input::Row(t), &of, t.rows.len(), &mut slow).map(Some)
}

/// The column of the values of `f` over the `rows` rows of `input`, held by field when they are records or
/// lists written in `f`.
pub(super) fn values_of(
    interp: &mut Interp,
    f: &Value,
    input: Input<'_>,
    cols: &[&Col],
    rows: usize,
    slow: ByRow<'_>,
) -> Res<Col> {
    let first = match interp.each_fields(f, input, cols, rows, slow)? {
        ByField::Made(fields) => return Ok(Col::Fields(fields)),
        ByField::Not(first) => first,
    };
    let made = interp.each_wanted(Want::Values(first), f, input, cols, rows, slow)?;
    Ok(Col::Cells(made))
}

/// `Table.TransformColumns` of the columns `ops` names, by their functions, and of the others by
/// `default`.
pub(super) fn transform(
    interp: &mut Interp,
    t: &Table,
    ops: &[(usize, Value)],
    default: Option<&Value>,
) -> Res<Option<Rows>> {
    let Some(cols) = interp.cols(t) else {
        return Ok(None);
    };
    let mut todo = Vec::new();
    for i in 0..cols.len() {
        // the first of a column named twice, as the evaluator takes it
        if let Some(f) = ops.iter().find(|(j, _)| *j == i).map(|(_, f)| f).or(default) {
            todo.push((i, f));
        }
    }
    // a function the workers do not run may be anything: its calls stay in row order
    if todo.len() > 1 && !todo.iter().all(|(_, f)| interp.runs_by_blocks(f)) {
        return Ok(None);
    }
    let before = interp.steps();
    let mut out = cols.to_vec();
    for &(i, f) in &todo {
        let Some(col) = cols.get(i) else { return Ok(None) };
        if todo.len() == 1
            && let Some(split) = super::reshape::split(interp, t, i, f, true)?
        {
            if let Some(o) = out.get_mut(i) {
                *o = Rc::new(Col::Lists(split.lists()));
            }
            continue;
        }
        let mut slow = |interp: &mut Interp, row: usize| {
            interp.tick(1)?;
            match col.value(row) {
                e @ Value::Error(_) => Ok(e),
                v => Value::store(interp.call(f, vec![v])),
            }
        };
        match interp.each_column(f, Input::Cell, &[col], t.rows.len(), false, &mut slow) {
            Ok(made) => {
                if let Some(o) = out.get_mut(i) {
                    *o = Rc::new(Col::Cells(made));
                }
            }
            Err(e) if todo.len() > 1 => return interp.back_to_rows(before, e).map(|()| None),
            Err(e) => return Err(e),
        }
    }
    Ok(Some(Rows::of_cols(t.rows.len(), out)))
}

/// What `Table.TransformColumnTypes` converts a column to, as a worker needs it.
#[derive(Clone, Copy)]
struct To<'a> {
    kind: Kind,
    nullable: bool,
    facet: Facet,
    culture: &'a CultureInfo,
    /// The culture's decimal separator, when it is ASCII.
    sep: Option<u8>,
    /// Where the numbers it changes are noted.
    losing: Option<&'a Losing>,
}

/// Longest text of digits, a sign and a separator that is always at most 15 digits, so a double.
const SHORT: usize = 15;

impl To<'_> {
    /// `c` converted ([`convert::convert_to`]): the usual texts here, the others by it.
    fn convert<'c>(&self, w: &mut Worker<'_>, c: Cell<'c>) -> Result<Cell<'c>, Stop> {
        if let (Cell::Text(s), Some(l)) = (&c, self.losing) {
            l.note_zeros(s.as_bytes());
        }
        let fast = match (&c, self.kind, self.facet) {
            (Cell::Null, ..) => Some(Cell::Null),
            (Cell::Text(_), Kind::Text, _) => return Ok(c),
            (Cell::Text(s), kind, _) if s.is_empty() && convert::empty_is_null(kind) => Some(Cell::Null),
            (Cell::Text(s), Kind::Number, Facet::Int64) => cv::fast_int(s).map(|i| Cell::Decimal(i, 0)),
            (Cell::Text(s), Kind::Number, Facet::Currency) if s.len() <= SHORT => {
                self.sep.and_then(|sep| cv::fast_fixed(s, sep)).map(|v| {
                    // the decimal of the double read: no zero at its end
                    let (mut v, mut scale) = (v, 4);
                    while scale > 0 && v % 10 == 0 {
                        v /= 10;
                        scale -= 1;
                    }
                    Cell::Decimal(v, scale)
                })
            }
            (Cell::Text(s), Kind::Number, Facet::None | Facet::Double) if s.len() <= SHORT => self
                .sep
                .and_then(|sep| cv::fast_plain_number(s, sep, &mut w.buf))
                .and_then(|n| n.parse().ok())
                .map(Cell::Double),
            (Cell::Text(s), Kind::Date, _) => cv::fast_iso_day(s).map(Cell::Date),
            (Cell::Text(s), Kind::DateTime, _) => cv::fast_iso_day(s)
                .and_then(|d| d.checked_mul(TICKS_PER_DAY))
                .map(Cell::DateTime),
            _ => None,
        };
        if let Some(c) = fast {
            return Ok(c);
        }
        let v = c.value();
        convert::note_changed(self.losing, &v, self.culture);
        w.general(|_| convert::convert_to(&v, &self.ty(), self.culture))
    }

    fn ty(&self) -> MType {
        MType {
            nullable: self.nullable,
            ..MType::facet(self.kind, self.facet)
        }
    }
}

/// Where the type step to `ty` of the column `i` of `t` notes the numbers it changes, when it makes any.
pub(super) fn losing(interp: &Interp, t: &Table, i: usize, ty: &MType) -> Option<Losing> {
    interp.losing(&t.columns.get(i)?.name, ty)
}

/// `Table.TransformColumnTypes`: the columns `ops` names converted to its types.
pub(super) fn convert(
    interp: &mut Interp,
    t: &Table,
    ops: &[(usize, MType)],
    culture: &CultureInfo,
) -> Res<Option<Rows>> {
    let Some(cols) = interp.cols(t) else {
        return Ok(None);
    };
    let twice = |i: usize| {
        ops.iter()
            .skip(i + 1)
            .any(|(c, _)| ops.get(i).is_some_and(|o| o.0 == *c))
    };
    let plain = |ty: &MType| ty.fields.is_none() && ty.ext.is_none();
    if !ops
        .iter()
        .enumerate()
        .all(|(i, (_, ty))| plain(ty) && crate::m::fastcsv::supported(ty) && !twice(i))
    {
        return Ok(None);
    }
    let before = interp.steps();
    let rows = t.rows.len();
    let mut out = cols.to_vec();
    if ops
        .iter()
        .any(|(i, _)| cols.get(*i).is_none_or(|c| c.is_nested()))
    {
        return Ok(None);
    }
    ready(ops.iter().filter_map(|(i, _)| cols.get(*i)));
    for (i, ty) in ops {
        let (Some(cells), Some(made)) = (cols.get(*i).and_then(|c| c.cells()), out.get_mut(*i)) else {
            continue;
        };
        let same = matches!(ty.kind, Kind::Any | Kind::AnyNonNull)
            || cells.is_all(tag::NULL)
            || (ty.kind == Kind::Text && cells.is_all(tag::TEXT));
        if same {
            interp.tick(rows as u64)?;
            continue;
        }
        let losing = losing(interp, t, *i, ty);
        let to = To {
            kind: ty.kind,
            nullable: ty.nullable,
            facet: ty.facet,
            culture,
            sep: u8::try_from(culture.decimal).ok().filter(u8::is_ascii),
            losing: losing.as_ref(),
        };
        let view = cells.view();
        let kernel = |w: &mut Worker<'_>, row: usize| {
            w.steps += 1;
            to.convert(w, view.cell(row).ok_or(Stop::Slow)?)
        };
        let mut slow = |interp: &mut Interp, row: usize| {
            interp.tick(1)?;
            match cells.value(row) {
                e @ Value::Error(_) => Ok(e),
                v => {
                    convert::note_changed(losing.as_ref(), &v, culture);
                    Value::store(convert::convert_to(&v, ty, culture))
                }
            }
        };
        match interp.column_by_blocks(rows, &kernel, &mut slow) {
            Ok(c) => *made = Rc::new(Col::Cells(c)),
            Err(e) => return interp.back_to_rows(before, e).map(|()| None),
        }
    }
    Ok(Some(Rows::of_cols(rows, out)))
}

/// What a `Table.ReplaceValue` looks for, or puts in its place: the same for every row, or a function of
/// the row.
enum Given<'v> {
    One(Cell<'v>),
    Each(Cells),
}

impl Given<'_> {
    fn view(&self) -> Result<View<'_>, &Cell<'_>> {
        match self {
            Given::One(c) => Err(c),
            Given::Each(c) => Ok(c.view()),
        }
    }
}

/// `Table.ReplaceValue` of `old` by `new` in the columns `at`, by a replacer of the library.
pub(super) fn replace(
    interp: &mut Interp,
    t: &Table,
    at: &[usize],
    replacer: &Value,
    old: &Value,
    new: &Value,
) -> Res<Option<Rows>> {
    let Value::Function(f) = replacer else {
        return Ok(None);
    };
    let Func::Builtin(b) = **f else { return Ok(None) };
    let of_row = |v: &Value| matches!(v, Value::Function(_));
    let given = |v: &Value| of_row(v) || Cell::of(v).is_some();
    if !given(old) || !given(new) {
        return Ok(None);
    }
    let Some(cols) = interp.cols(t).filter(|_| b.name.starts_with("Replacer.")) else {
        return Ok(None);
    };
    let nested = |i: &usize| cols.get(*i).is_none_or(|c| c.is_nested());
    // a column named twice is replaced twice
    if at.iter().any(nested)
        || at
            .iter()
            .enumerate()
            .any(|(i, c)| at.iter().skip(i + 1).any(|d| d == c))
    {
        return Ok(None);
    }
    // two functions called for a row, one after the other: those the workers do not run stay so
    if of_row(old) && of_row(new) && !(interp.runs_on_rows(old, t) && interp.runs_on_rows(new, t)) {
        return Ok(None);
    }
    let before = interp.steps();
    let mut out = cols.to_vec();
    let mut both = Vec::with_capacity(2);
    for v in [old, new] {
        if let Some(c) = Cell::of(v) {
            both.push(Given::One(c));
            continue;
        }
        let (names, used) = (t.names(), fields_read(v, t));
        let mut slow = |i: &mut Interp, row: usize| {
            i.tick(1)?;
            i.call(v, vec![row_of(t, &names, used.as_deref(), row)])
        };
        let of: Vec<&Col> = cols.iter().map(|c| &**c).collect();
        match interp.each_column(v, Input::Row(t), &of, t.rows.len(), false, &mut slow) {
            Ok(made) => {
                // the calls are counted, not the rows
                interp.uncount(t.rows.len());
                both.push(Given::Each(made));
            }
            Err(e) => return interp.back_to_rows(before, e).map(|()| None),
        }
    }
    let [o, n] = both.as_slice() else { return Ok(None) };
    let (of_old, of_new) = (o.view(), n.view());
    let whole = b.name == "Replacer.ReplaceValue";
    for &c in at {
        let (Some(cells), Some(made)) = (cols.get(c).and_then(|c| c.cells()), out.get_mut(c)) else {
            continue;
        };
        let view = cells.view();
        let of = |v: &Result<View<'_>, &Cell<'_>>, row: usize| match v {
            Ok(v) => v.cell(row).map(|c| c.value()),
            Err(c) => Some(c.value()),
        };
        let kernel = |w: &mut Worker<'_>, row: usize| {
            // the cell, and calling the replacer
            w.steps += 2;
            let cell = view.cell(row).ok_or(Stop::Slow)?;
            if whole && let Ok(old) = &of_old {
                let old = old.cell(row).ok_or(Stop::Slow)?;
                if !cell.equals(&old) {
                    return Ok(cell);
                }
            }
            let old = of(&of_old, row).ok_or(Stop::Slow)?;
            let args = [cell.value(), old, of(&of_new, row).ok_or(Stop::Slow)?];
            w.general(|i| {
                super::check_args(b, &args)?;
                (b.f)(i, &args)
            })
        };
        let given = |v: &Given<'_>, row: usize| match v {
            Given::One(c) => c.value(),
            Given::Each(c) => c.value(row),
        };
        let mut slow = |interp: &mut Interp, row: usize| {
            interp.tick(1)?;
            match cells.value(row) {
                e @ Value::Error(_) => Ok(e),
                v => Value::store(interp.call(replacer, vec![v, given(o, row), given(n, row)])),
            }
        };
        match interp.column_by_blocks(t.rows.len(), &kernel, &mut slow) {
            Ok(c) => *made = Rc::new(Col::Cells(c)),
            Err(e) => return interp.back_to_rows(before, e).map(|()| None),
        }
    }
    Ok(Some(Rows::of_cols(t.rows.len(), out)))
}

/// `Table.FillDown` (`up`: `Table.FillUp`) of the columns `at`: a null row takes the row of the last
/// value before it.
pub(super) fn fill(interp: &mut Interp, t: &Table, at: &[usize], up: bool) -> Res<Option<Rows>> {
    let Some(cols) = interp.cols(t) else {
        return Ok(None);
    };
    let rows = t.rows.len();
    let mut out = cols.to_vec();
    for &c in at {
        interp.tick(rows as u64)?;
        // nested tables are never null
        let Some(col) = out.get(c).cloned() else { continue };
        let Some(cells) = col.cells() else { continue };
        let view = cells.view();
        let mut last = None;
        let mut take = |row: usize| {
            if view.tag(row) != tag::NULL {
                last = Some(row);
            }
            last.unwrap_or(row) as u32
        };
        let pick: Vec<u32> = if up {
            let mut p: Vec<u32> = (0..rows).rev().map(&mut take).collect();
            p.reverse();
            p
        } else {
            (0..rows).map(&mut take).collect()
        };
        if let Some(o) = out.get_mut(c) {
            *o = Rc::new(col.gather(&pick));
        }
    }
    Ok(Some(Rows::of_cols(rows, out)))
}

/// The rows of `t` that hold an error in one of the columns `at` (`with`), or in none.
pub(super) fn error_rows(interp: &Interp, t: &Table, at: &[usize], with: bool) -> Option<Vec<usize>> {
    let cols = interp.cols(t)?;
    // the columns that may hold one
    let some = || at.iter().filter_map(|&c| cols.get(c)).filter(|c| c.has_odd());
    ready(some());
    let cells: Vec<Cow<'_, Cells>> = some().filter_map(|c| c.cells()).collect();
    let error = |row: usize| {
        cells
            .iter()
            .any(|c| matches!(c.odd_at(row), Some(Value::Error(_))))
    };
    Some((0..t.rows.len()).filter(|&row| error(row) == with).collect())
}

/// The order `compare_values` puts two cells of a key column in; neither is odd.
pub(super) fn compare(v: View<'_>, x: usize, y: usize) -> Ordering {
    match (v.cell(x), v.cell(y)) {
        (Some(Cell::Text(a)), Some(Cell::Text(b))) => cmp_text(&a, &b, false),
        (Some(a), Some(b)) => match (a.double(), b.double()) {
            (Some(a), Some(b)) => crate::m::eval::cmp_number(a, b),
            // a null first, then the kinds in their order
            _ if v.tag(x) != v.tag(y) => {
                (!matches!(a, Cell::Null), a.kind() as u8).cmp(&(!matches!(b, Cell::Null), b.kind() as u8))
            }
            _ => (v.bits(x) as i64).cmp(&(v.bits(y) as i64)),
        },
        _ => Ordering::Equal,
    }
}

/// The 64 bits of a value that is no text nor number, as its column holds them.
fn raw(c: &Cell<'_>) -> i64 {
    match c {
        Cell::Logical(b) => i64::from(*b),
        Cell::Date(x) | Cell::DateTime(x) | Cell::Time(x) | Cell::Duration(x) | Cell::Utc(x) => *x,
        Cell::Null | Cell::Double(_) | Cell::Decimal(..) | Cell::Text(_) => 0,
    }
}

/// [`compare`] of two cells, of one column or not.
pub(super) fn compare_cells(a: &Cell<'_>, b: &Cell<'_>) -> Ordering {
    if let (Cell::Text(a), Cell::Text(b)) = (a, b) {
        return cmp_text(a, b, false);
    }
    match (a.double(), b.double()) {
        (Some(a), Some(b)) => crate::m::eval::cmp_number(a, b),
        _ if a.kind() != b.kind() => {
            (!matches!(a, Cell::Null), a.kind() as u8).cmp(&(!matches!(b, Cell::Null), b.kind() as u8))
        }
        _ => raw(a).cmp(&raw(b)),
    }
}

/// Whether two cells are the same key, as [`same_key`] tells it.
pub(super) fn same_cell(a: &Cell<'_>, b: &Cell<'_>) -> bool {
    match (a, b) {
        (Cell::Text(a), Cell::Text(b)) => a == b,
        (a, b) => match (number_bits(a), number_bits(b)) {
            (Some(a), Some(b)) => a == b,
            (None, None) => a.kind() == b.kind() && !matches!(a, Cell::Text(_)) && raw(a) == raw(b),
            _ => false,
        },
    }
}

/// The key columns of the sort criteria `crit`, each descending or not; `None` when one is a function or
/// holds a value only the evaluator compares.
fn sort_keys<'t>(interp: &Interp, t: &'t Table, crit: &[(Key, bool)]) -> Option<Keys<'t>> {
    let on = crit.iter().map(|(k, _)| match k {
        Key::Col(i) => Some(*i),
        Key::Fn(_) => None,
    });
    Keys::of(interp.cols(t)?, &on.collect::<Option<Vec<_>>>()?)
}

/// The first `n` rows in the order of `keys`.
fn first_in_order(
    interp: &mut Interp,
    keys: &Keys<'_>,
    crit: &[(Key, bool)],
    rows: usize,
    n: usize,
) -> Res<Vec<usize>> {
    // a number and a row each, in the runs and in those they are merged into
    interp.check_room(rows.min(n).saturating_mul(2 * size_of::<(u128, u32)>()))?;
    let by = keys.views().into_iter().zip(crit.iter().map(|c| c.1)).collect();
    let order = Packed::of(by, rows).first(rows, n, &interp.stopped());
    interp.check_stop()?;
    Ok(order
        .unwrap_or_default()
        .into_iter()
        .map(|i| i as usize)
        .collect())
}

/// The rows of `t` by the sort criteria `crit`, ties in row order ([`super::table::sorted_rows`]).
pub(super) fn order(interp: &mut Interp, t: &Table, crit: &[(Key, bool)]) -> Res<Option<Vec<usize>>> {
    let Some(keys) = sort_keys(interp, t, crit) else {
        return Ok(None);
    };
    let rows = t.rows.len();
    let n = rows as u64;
    interp.tick(n.saturating_mul(crit.len() as u64))?;
    interp.tick(n.saturating_mul(64 - u64::from(n.leading_zeros())))?;
    first_in_order(interp, &keys, crit, rows, rows).map(Some)
}

/// The first `n` rows of `t` by the sort criteria `crit`, as [`super::table::TopRows`] finds them.
pub(super) fn first_rows(
    interp: &mut Interp,
    t: &Table,
    crit: &[(Key, bool)],
    n: usize,
) -> Res<Option<Vec<usize>>> {
    let Some(keys) = sort_keys(interp, t, crit) else {
        return Ok(None);
    };
    let log = 64 - u64::from((n as u64).leading_zeros());
    let each = (crit.len() as u64).saturating_add(log);
    interp.tick((t.rows.len() as u64).saturating_mul(each))?;
    first_in_order(interp, &keys, crit, t.rows.len(), n).map(Some)
}

// ---------------------------------------------------------------------------
// Keys: grouping, joins and sorting.

/// The key columns of a table; the classes of equal keys are those of [`super::table::hash_key`].
pub(super) struct Keys<'a>(Vec<Cow<'a, Cells>>);

impl<'a> Keys<'a> {
    /// `None` when a key may be a value only the evaluator compares.
    pub fn of(cols: &'a [Rc<Col>], keys: &[usize]) -> Option<Self> {
        ready(keys.iter().filter_map(|&c| cols.get(c)));
        let cells = keys
            .iter()
            .map(|&c| cols.get(c)?.cells().filter(|c| c.odd().is_empty()));
        cells.collect::<Option<Vec<_>>>().map(Keys)
    }

    pub fn views(&self) -> Vec<View<'_>> {
        self.0.iter().map(|c| c.view()).collect()
    }

    /// The texts of the keys in upper case, so that equal ones differ in nothing; `false` when some
    /// text has no cell once it is.
    fn fold(&mut self) -> bool {
        self.0.iter_mut().all(|c| match upper(c) {
            Some(made) => {
                *c = Cow::Owned(made);
                true
            }
            None => false,
        })
    }
}

/// `c` with its texts in upper case, on the workers; `None` when one has no cell.
fn upper(c: &Cells) -> Option<Cells> {
    let (view, rows) = (c.view(), c.len());
    let parts = on_pool(rows.div_ceil(BLOCK), |b| {
        let from = b.saturating_mul(BLOCK);
        let to = from.saturating_add(BLOCK).min(rows);
        let mut out = Builder::with_capacity(to.saturating_sub(from));
        (from..to)
            .all(|row| match view.cell(row) {
                Some(Cell::Text(t)) => out.push(&Cell::Text(t.to_uppercase().into())),
                Some(c) => out.push(&c),
                None => false,
            })
            .then_some(out)
    });
    let mut out = Joined::with_capacity(rows);
    for p in parts {
        out.append(p?, &mut std::iter::empty());
    }
    Some(out.finish())
}

/// A number as keys compare it: by the bits of its double, the two zeros alike.
fn number_bits(c: &Cell<'_>) -> Option<u64> {
    c.double().map(|x| if x == 0.0 { 0 } else { x.to_bits() })
}

/// The secret the hashes of keys start from: another each time, so that no file can choose keys that all
/// meet in one place.
#[derive(Clone, Copy)]
pub(crate) struct Seed(u64, u64);

impl Seed {
    pub fn new() -> Self {
        let by = std::hash::RandomState::new();
        Self(by.hash_one(1u8), by.hash_one(2u8) | 1)
    }

    /// `h` with `bits` mixed in: both halves of a product by the secret.
    fn mix(&self, h: u64, bits: u64) -> u64 {
        let wide = u128::from(h ^ bits) * u128::from(self.1);
        (wide as u64 ^ (wide >> 64) as u64)
            .wrapping_add(self.0)
            .rotate_left(23)
    }

    /// The hash of `c`: that of every value equal to it.
    pub fn cell(&self, c: &Cell<'_>) -> u64 {
        let h = match c {
            Cell::Text(t) => self.text(self.0, t.as_bytes()),
            Cell::Logical(b) => self.mix(self.0, u64::from(*b)),
            Cell::Date(x) | Cell::DateTime(x) | Cell::Time(x) | Cell::Duration(x) | Cell::Utc(x) => {
                self.mix(self.mix(self.0, c.kind() as u64), *x as u64)
            }
            c => self.mix(self.0, number_bits(c).unwrap_or(1)),
        };
        self.mix(h, 0)
    }

    /// `h` with `more` mixed in.
    pub fn with(&self, h: u64, more: u64) -> u64 {
        self.mix(h, more)
    }

    fn text(&self, mut h: u64, t: &[u8]) -> u64 {
        let (words, rest) = t.as_chunks::<8>();
        for w in words {
            h = self.mix(h, u64::from_le_bytes(*w));
        }
        let last = rest.iter().fold(0u64, |n, b| n << 8 | u64::from(*b));
        // its length too: what follows is another key
        self.mix(self.mix(h, last), t.len() as u64)
    }
}

pub(super) fn hash(keys: &[View<'_>], row: usize, by: &Seed) -> u64 {
    let mut h = by.0;
    for k in keys {
        h = match k.cell(row) {
            Some(Cell::Text(s)) => by.text(h, s.as_bytes()),
            Some(c) => match number_bits(&c) {
                Some(bits) => by.mix(h, bits),
                None => by.mix(by.mix(h, u64::from(k.tag(row))), k.bits(row)),
            },
            None => h,
        };
    }
    by.mix(h, 0)
}

/// The rows of `t` shared among `parts` by the hash of the columns `keys`, each part's in their order; `None` when
/// only the evaluator compares some key.
pub(crate) fn shared_out(
    interp: &Interp,
    t: &Table,
    keys: &[usize],
    by: &Seed,
    parts: usize,
) -> Option<Vec<Vec<usize>>> {
    let keys = Keys::of(interp.all_cols(t)?, keys)?;
    let keys = keys.views();
    let part = |row: usize| {
        (hash(&keys, row, by) >> 48)
            .checked_rem(parts as u64)
            .unwrap_or(0) as usize
    };
    let mut out = vec![Vec::new(); parts];
    for (row, p) in by_blocks(t.rows.len(), part).into_iter().enumerate() {
        out.get_mut(p)?.push(row);
    }
    Some(out)
}

/// The first row of the last run of `t`: rows one after the other whose columns `keys` equal those of the first of
/// them ([`runs`]). `None` when only the evaluator tells, or there is no row.
pub(crate) fn last_run(interp: &Interp, t: &Table, keys: &[usize]) -> Option<usize> {
    interp.all_cols(t)?;
    let runs = runs(interp, t, keys, false)?;
    let last = runs.len().checked_sub(1)?;
    runs.rows(last).first().map(|r| *r as usize)
}

/// Whether row `i` of `a` and row `j` of `b` have equal keys.
pub(super) fn same_key(a: &[View<'_>], i: usize, b: &[View<'_>], j: usize) -> bool {
    a.iter().zip(b).all(|(a, b)| match (a.cell(i), b.cell(j)) {
        (Some(Cell::Text(x)), Some(Cell::Text(y))) => x == y,
        (Some(x), Some(y)) => match (number_bits(&x), number_bits(&y)) {
            (Some(x), Some(y)) => x == y,
            (None, None) => a.tag(i) == b.tag(j) && a.bits(i) == b.bits(j),
            _ => false,
        },
        _ => false,
    })
}

/// The slots a [`Dict`] starts with at most.
const SLOTS: usize = if cfg!(test) { 4 } else { 1 << 12 };

/// The distinct keys of a table, each a group numbered by first appearance.
pub(crate) struct Dict {
    /// Group numbers by hash, open addressing; [`NONE`] is free.
    slots: Vec<u32>,
    /// Each group's hash and first row.
    groups: Vec<(u64, u32)>,
}

impl Dict {
    /// The bytes it takes.
    pub fn bytes(&self) -> usize {
        let slots = self.slots.capacity().saturating_mul(size_of::<u32>());
        slots.saturating_add(self.groups.capacity().saturating_mul(size_of::<(u64, u32)>()))
    }

    /// For the keys of `rows` rows: small at first, for keys that repeat to stay close to each other in
    /// memory.
    pub fn new(rows: usize) -> Self {
        Self {
            slots: vec![NONE; rows.saturating_mul(2).clamp(2, SLOTS).next_power_of_two()],
            groups: Vec::new(),
        }
    }

    /// Twice the slots or more, once half of them are taken.
    fn grow(&mut self) {
        let len = self.slots.len().saturating_mul(4);
        let mask = len.saturating_sub(1);
        let mut slots = vec![NONE; len];
        for (g, (hash, _)) in (0u32..).zip(&self.groups) {
            let mut at = *hash as usize & mask;
            while slots.get(at).is_some_and(|&s| s != NONE) {
                at = at.wrapping_add(1) & mask;
            }
            if let Some(s) = slots.get_mut(at) {
                *s = g;
            }
        }
        self.slots = slots;
    }

    /// The group of a key of hash `hash`, `same(first row)` telling an equal key; or the free slot
    /// where it goes.
    pub fn find(&self, hash: u64, same: impl Fn(usize) -> bool) -> Result<u32, usize> {
        let mask = self.slots.len().saturating_sub(1);
        let mut at = hash as usize & mask;
        loop {
            match self.slots.get(at) {
                Some(&g) if g != NONE => {
                    if self
                        .groups
                        .get(g as usize)
                        .is_some_and(|&(h, row)| h == hash && same(row as usize))
                    {
                        return Ok(g);
                    }
                }
                _ => return Err(at),
            }
            at = at.wrapping_add(1) & mask;
        }
    }

    /// The group of row `row`'s key ([`Self::find`]), the next one when the key is new.
    pub fn number(&mut self, hash: u64, row: u32, same: impl Fn(usize) -> bool) -> u32 {
        match self.find(hash, same) {
            Ok(g) => g,
            Err(slot) => {
                let g = self.groups.len() as u32;
                if let Some(s) = self.slots.get_mut(slot) {
                    *s = g;
                }
                self.groups.push((hash, row));
                if self.groups.len() > self.slots.len() / 2 {
                    self.grow();
                }
                g
            }
        }
    }

    /// How many groups there are.
    pub fn len(&self) -> usize {
        self.groups.len()
    }
}

/// The rows of a table by group of equal keys, the groups by first appearance.
#[derive(Debug, Clone)]
pub(crate) struct Groups {
    /// Group `g` is `rows[starts[g]..starts[g + 1]]`, in row order.
    starts: Arc<Vec<u32>>,
    rows: Arc<Vec<u32>>,
}

/// `make(i)` for every `i` in `0..n`, on the workers (here when one of them failed).
pub(super) fn on_pool<T: Send>(n: usize, make: impl Fn(usize) -> T + Sync) -> Vec<T> {
    pool::map(n, &make).unwrap_or_else(|| (0..n).map(&make).collect())
}

/// `make(row)` for every row of `0..rows`, by blocks on the workers.
pub(super) fn by_blocks<T: Send + Copy>(rows: usize, make: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let parts = on_pool(rows.div_ceil(BLOCK), |b| {
        let from = b.saturating_mul(BLOCK);
        let to = from.saturating_add(BLOCK).min(rows);
        (from..to).map(&make).collect::<Vec<T>>()
    });
    parts.concat()
}

fn dictionary(keys: &[View<'_>], rows: usize, by: &Seed) -> (Dict, Groups) {
    let hashes = by_blocks(rows, |row| hash(keys, row, by));
    grouped(&hashes, |a, b| same_key(keys, a, keys, b))
}

/// Rows of these hashes by group of the same key, `same` telling whether two rows have it.
pub(super) fn grouped(hashes: &[u64], same: impl Fn(usize, usize) -> bool) -> (Dict, Groups) {
    let rows = hashes.len();
    let mut dict = Dict::new(rows);
    let mut of_row = Vec::with_capacity(rows);
    let mut sizes: Vec<u32> = Vec::new();
    for (row, &h) in hashes.iter().enumerate() {
        let g = dict.number(h, row as u32, |first| same(first, row));
        if g as usize == sizes.len() {
            sizes.push(0);
        }
        if let Some(n) = sizes.get_mut(g as usize) {
            *n += 1;
        }
        of_row.push(g);
    }
    let mut starts = Vec::with_capacity(sizes.len().saturating_add(1));
    let mut at = 0u32;
    starts.push(0);
    for n in sizes {
        at = at.saturating_add(n);
        starts.push(at);
    }
    let mut next = starts.clone();
    let mut out = vec![0; rows];
    for (row, g) in of_row.into_iter().enumerate() {
        if let Some(n) = next.get_mut(g as usize) {
            if let Some(o) = out.get_mut(*n as usize) {
                *o = row as u32;
            }
            *n = n.saturating_add(1);
        }
    }
    let (starts, rows) = (Arc::new(starts), Arc::new(out));
    (dict, Groups { starts, rows })
}

/// The rows of `t` grouped by the columns `keys` ([`super::table::group_rows`]).
pub(super) fn groups(
    interp: &mut Interp,
    t: &Table,
    keys: &[usize],
    ignore_case: bool,
) -> Res<Option<Groups>> {
    let Some(cols) = interp.cols(t) else {
        return Ok(None);
    };
    let Some(mut keys) = Keys::of(cols, keys) else {
        return Ok(None);
    };
    interp.tick(t.rows.len() as u64)?;
    if ignore_case && !keys.fold() {
        return Ok(None);
    }
    // a hash, a group and two places a row, before the groups themselves
    interp.check_room(t.rows.len().saturating_mul(24))?;
    let (_, groups) = dictionary(&keys.views(), t.rows.len(), &Seed::new());
    Ok(Some(groups))
}

/// The runs of rows of `t` whose columns `keys` equal those of the run's first row, as `=` compares
/// them (`GroupKind.Local`).
pub(super) fn runs(interp: &Interp, t: &Table, keys: &[usize], ignore_case: bool) -> Option<Groups> {
    let mut keys = Keys::of(interp.cols(t)?, keys)?;
    if ignore_case && !keys.fold() {
        return None;
    }
    let (keys, rows) = (keys.views(), t.rows.len());
    let mut starts = vec![0u32];
    let mut first = 0;
    for row in 1..rows {
        if !keys.iter().all(|k| equal(*k, first, row)) {
            starts.push(row as u32);
            first = row;
        }
    }
    if rows > 0 {
        starts.push(rows as u32);
    }
    Some(Groups {
        starts: Arc::new(starts),
        rows: Arc::new((0..rows as u32).collect()),
    })
}

/// Whether two cells of a column are equal as `=` compares them: a NaN is not itself.
fn equal(v: View<'_>, x: usize, y: usize) -> bool {
    match (v.cell(x), v.cell(y)) {
        (Some(Cell::Text(a)), Some(Cell::Text(b))) => a == b,
        (Some(a), Some(b)) => match (a.double(), b.double()) {
            (Some(a), Some(b)) => a == b,
            (None, None) => v.tag(x) == v.tag(y) && v.bits(x) == v.bits(y),
            _ => false,
        },
        _ => false,
    }
}

impl Groups {
    /// The bytes it takes.
    pub fn bytes(&self) -> usize {
        let places = self.starts.len().saturating_add(self.rows.len());
        places.saturating_mul(size_of::<u32>())
    }

    pub fn len(&self) -> usize {
        self.starts.len().saturating_sub(1)
    }

    /// The rows of group `g`.
    pub fn rows(&self, g: usize) -> &[u32] {
        let at = |g: usize| self.starts.get(g).map(|&s| s as usize);
        match (at(g), at(g.saturating_add(1))) {
            (Some(a), Some(z)) => self.rows.get(a..z).unwrap_or_default(),
            _ => &[],
        }
    }

    /// The first row of each group.
    pub fn first_rows(&self) -> Vec<u32> {
        (0..self.len())
            .filter_map(|g| self.rows(g).first().copied())
            .collect()
    }

    /// The table of group `g`'s rows of `t`, whose columns `cols` are only read where they are used.
    pub fn table(&self, t: &Table, cols: &[Rc<Col>], g: usize) -> Table {
        let rows = Rc::new(self.rows(g).to_vec());
        let cols = cols
            .iter()
            .map(|c| Rc::new(Col::Pick(Rc::clone(c), Rc::clone(&rows))))
            .collect();
        super::table::with_rows(t, Rows::of_cols(rows.len(), cols))
    }
}

/// The left rows of a join matched to the right ones.
pub(super) struct Matched {
    /// Each left row's group of right rows; [`NONE`]: no match.
    pub group: Vec<u32>,
    /// The right rows by key.
    pub groups: Groups,
    pub cols: Cols,
    pub right: Cols,
}

/// The rows of `left` and `right` whose keys `lk` and `rk` are equal; `None` when the evaluator
/// matches them.
pub(super) fn matched(
    interp: &Interp,
    left: &Table,
    lk: &[usize],
    right: &Table,
    rk: &[usize],
) -> Option<Matched> {
    if lk.len() != rk.len() {
        return None;
    }
    let right_cols = interp.all_cols(right)?;
    // the rows of a large table are never gone through for the few of the other
    let many = !right_cols.is_empty() && interp.cols(right).is_some();
    let cols = match interp.cols(left) {
        Some(cols) => cols,
        None if many => interp.all_cols(left)?,
        None => return None,
    };
    let l = Keys::of(cols, lk)?;
    let l = l.views();
    let index = Index::of(interp, right_cols, right.rows.len(), rk)?;
    let r = index.views();
    let (dict, by) = (&index.dict, &index.by);
    let group = by_blocks(left.rows.len(), |row| {
        dict.find(hash(&l, row, by), |first| same_key(&r, first, &l, row))
            .unwrap_or(NONE)
    });
    Some(Matched {
        group,
        groups: index.groups.clone(),
        cols: Rc::clone(cols),
        right: Rc::clone(right_cols),
    })
}

/// The rows of a join's right table by key.
pub(crate) struct Index {
    /// The key columns, kept: they tell the index from another's.
    of: Vec<Rc<Col>>,
    keys: Vec<Cells>,
    by: Seed,
    dict: Dict,
    groups: Groups,
}

impl std::fmt::Debug for Index {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Index").finish_non_exhaustive()
    }
}

impl Index {
    /// That of the columns `keys` of a table of `rows` rows: the one of the step before when the tables
    /// joined come in pieces ([`Interp::indexed`]).
    fn of(interp: &Interp, cols: &[Rc<Col>], rows: usize, keys: &[usize]) -> Option<Rc<Self>> {
        let of: Vec<Rc<Col>> = keys
            .iter()
            .map(|&k| cols.get(k).cloned())
            .collect::<Option<_>>()?;
        let mut kept = interp.indexed.as_ref().map(|k| k.borrow_mut());
        if let Some(kept) = &kept {
            let same =
                |i: &&Rc<Self>| i.of.len() == of.len() && i.of.iter().zip(&of).all(|(a, b)| Rc::ptr_eq(a, b));
            if let Some(i) = kept.iter().find(same) {
                return Some(Rc::clone(i));
            }
        }
        let cells: Vec<Cells> = Keys::of(cols, keys)?.0.into_iter().map(Cow::into_owned).collect();
        let by = Seed::new();
        let views: Vec<View<'_>> = cells.iter().map(Cells::view).collect();
        let (dict, groups) = dictionary(&views, rows, &by);
        let made = Rc::new(Self {
            of,
            keys: cells,
            by,
            dict,
            groups,
        });
        if let Some(kept) = &mut kept {
            kept.push(Rc::clone(&made));
        }
        Some(made)
    }

    fn views(&self) -> Vec<View<'_>> {
        self.keys.iter().map(Cells::view).collect()
    }
}

/// Which rows of `t` have the keys `keys` of some row of `other` by its columns `others`: the numbers of
/// those rows; `None` when only the evaluator compares them.
pub(crate) fn rows_matched(
    interp: &Interp,
    t: &Table,
    keys: &[usize],
    other: &Table,
    others: &[usize],
) -> Option<Vec<u32>> {
    let (cols, other_cols) = (interp.all_cols(t)?, interp.all_cols(other)?);
    let l = Keys::of(cols, keys)?;
    let l = l.views();
    let index = Index::of(interp, other_cols, other.rows.len(), others)?;
    let r = index.views();
    let (dict, by) = (&index.dict, &index.by);
    let is = by_blocks(t.rows.len(), |row| {
        dict.find(hash(&l, row, by), |first| same_key(&r, first, &l, row))
            .is_ok()
    });
    Some(
        (0u32..)
            .zip(is)
            .filter(|(_, is)| *is)
            .map(|(row, _)| row)
            .collect(),
    )
}

/// The steps the evaluator counts to match the rows of `left` and `right`.
pub(super) fn match_steps(left: &Table, right: &Table) -> u64 {
    (right.rows.len() as u64).saturating_add(left.rows.len() as u64)
}

/// Which of `n` groups some row of `group` has.
pub(crate) fn seen(group: &[u32], n: usize) -> Vec<bool> {
    let mut seen = vec![false; n];
    for &g in group {
        if let Some(s) = seen.get_mut(g as usize) {
            *s = true;
        }
    }
    seen
}

/// `Table.NestedJoin` (`kind` a [`super::table::join_kind`]): the left columns, and the matching
/// right rows as a nested column; then a row for each key of the right rows the right and full
/// kinds add, its left columns null.
pub(super) fn nested_join(
    interp: &mut Interp,
    left: &Table,
    lk: &[usize],
    right: &Rc<Table>,
    rk: &[usize],
    kind: u8,
) -> Res<Option<Rows>> {
    let Some(m) = matched(interp, left, lk, right, rk) else {
        return Ok(None);
    };
    let added: Vec<u32> = match kind {
        2 | 3 | 5 | 7 => {
            let seen = seen(&m.group, m.groups.len());
            (0u32..)
                .zip(seen)
                .filter(|(_, s)| *s == (kind == 7))
                .map(|(g, _)| g)
                .collect()
        }
        _ => Vec::new(),
    };
    if !added.is_empty() && m.cols.iter().any(|c| c.is_nested()) {
        return Ok(None);
    }
    // the rows matched, the left rows again to make theirs, the right rows added by key
    interp.tick(match_steps(left, right))?;
    interp.tick(left.rows.len() as u64)?;
    interp.tick(
        added
            .iter()
            .map(|&g| m.groups.rows(g as usize).len() as u64)
            .sum(),
    )?;
    let keep = |g: u32| match kind {
        0 | 2 | 6 => g != NONE,
        4 => g == NONE,
        1 | 3 => true,
        _ => false,
    };
    let mut group = m.group;
    let mut out = if matches!(kind, 1 | 3) && added.is_empty() {
        m.cols.to_vec()
    } else {
        let mut pick: Vec<u32> = (0u32..)
            .zip(&group)
            .filter(|(_, g)| keep(**g))
            .map(|(i, _)| i)
            .collect();
        pick.extend(added.iter().map(|_| NONE));
        group.retain(|g| keep(*g));
        group.extend(added);
        gather(&m.cols, &pick)
    };
    let rows = group.len();
    out.push(Rc::new(Col::Nested(Nested {
        right: Rc::clone(right),
        group,
        starts: m.groups.starts,
        rows: m.groups.rows,
    })));
    Ok(Some(Rows::of_cols(rows, out)))
}

/// `Table.ExpandTableColumn` of the column `c` that `Table.NestedJoin` made: its right rows' columns
/// `fields` in its place.
pub(super) fn expand(interp: &mut Interp, t: &Table, c: usize, fields: &[Rc<str>]) -> Res<Option<Rows>> {
    let Some(cols) = interp.cols(t) else {
        return Ok(None);
    };
    let Some(Col::Nested(n)) = cols.get(c).map(|c| &**c) else {
        return Ok(None);
    };
    let Some(right) = interp.all_cols(&n.right) else {
        return Ok(None);
    };
    let mut wanted = Vec::with_capacity(fields.len());
    for f in fields {
        match n.right.index(f).and_then(|i| right.get(i)) {
            Some(c) => wanted.push(Rc::clone(c)),
            // a column the tables lack is null: row by row
            None => return Ok(None),
        }
    }
    // a row without a match has nulls, which a column of nested tables cannot hold
    if wanted.iter().any(|c| c.is_nested()) {
        return Ok(None);
    }
    let rows = (0..t.rows.len()).fold(0usize, |sum, i| sum.saturating_add(n.hits(i).len().max(1)));
    interp.tick(t.rows.len() as u64)?;
    interp.check_rows(rows)?;
    if rows >= NONE as usize {
        return Ok(None);
    }
    let (mut left_rows, mut right_rows) = (Vec::with_capacity(rows), Vec::with_capacity(rows));
    for i in 0..t.rows.len() {
        let hits = n.hits(i);
        if hits.is_empty() {
            left_rows.push(i as u32);
            right_rows.push(NONE);
        }
        for &r in hits {
            left_rows.push(i as u32);
            right_rows.push(r);
        }
    }
    let others: Vec<Rc<Col>> = (0..)
        .zip(cols.iter())
        .filter(|(i, _)| *i != c)
        .map(|(_, c)| Rc::clone(c))
        .collect();
    // each left row once, in order: its columns stay
    let mut out = if rows == t.rows.len() {
        others
    } else {
        gather(&others, &left_rows)
    };
    let made = gather(&wanted, &right_rows);
    out.splice(c..c, made);
    Ok(Some(Rows::of_cols(rows, out)))
}
