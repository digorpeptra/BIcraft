//! The steps that reshape or put tables together, run on columns (G248;
//! docs/formats/data-sources.md, *Steps by blocks*).
//!
//! Role: evaluate table step (fast-path)
//!
//! As in [`super::columns`], each function is the columnar form of the step of the same name in
//! [`super::table`], which tries it first and runs row by row when it returns `None`. Here a step
//! whose result would be past the row limit, or that a value of the table stops, returns `None`
//! before a step is counted: the row form then says so.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use super::columns::{self, Groups, Matched, Seed, by_blocks, on_pool};
use super::grouped::{Agg, Aggregated, runs};
use super::misc::Split;
use super::table::TOO_MANY;
use crate::m::cols::{Cell, Cells, Col, Joined, Lists, NONE, Rows, concat, gather, span, tag};
use crate::m::eval::Interp;
use crate::m::eval::blocks::{BLOCK, Input, Stop, Worker};
use crate::m::value::{Column, Func, Native, Places, Res, Table, Value, expr_err};

/// `n` rows as picked by the steps here; `None` past the limits.
fn fits(interp: &Interp, n: usize) -> Option<()> {
    (n <= interp.limits.max_rows && n < NONE as usize).then_some(())
}

/// `Table.Combine` of `tables` into the columns `made`, matched by name.
pub(super) fn combine(interp: &mut Interp, tables: &[Rc<Table>], made: &[Column]) -> Res<Option<Rows>> {
    if !tables.iter().any(|t| interp.cols(t).is_some()) {
        return Ok(None);
    }
    let rows = tables.iter().fold(0usize, |n, t| n.saturating_add(t.rows.len()));
    let Some(cols) = tables
        .iter()
        .map(|t| interp.all_cols(t))
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(None);
    };
    let nested = cols.iter().flat_map(|c| c.iter()).any(|c| c.is_nested());
    if nested || fits(interp, rows).is_none() {
        return Ok(None);
    }
    interp.tick(rows as u64)?;
    interp.check_room(rows.saturating_mul(made.len()).saturating_mul(9))?;
    tables.iter().for_each(|t| t.rows.read_whole());
    let of = |c: &Column| -> Vec<Option<_>> {
        let each = tables.iter().zip(&cols);
        each.map(|(t, cols)| cols.get(t.index(&c.name)?)?.cells())
            .collect()
    };
    let lens: Vec<usize> = tables.iter().map(|t| t.rows.len()).collect();
    let parts: Vec<Vec<Option<_>>> = made.iter().map(of).collect();
    let parts: Vec<Vec<Option<&Cells>>> = parts
        .iter()
        .map(|p| p.iter().map(Option::as_deref).collect())
        .collect();
    let made = concat(&parts, &lens).into_iter().map(|c| Rc::new(Col::Cells(c)));
    Ok(Some(Rows::of_cols(rows, made.collect())))
}

/// `Table.Unpivot` of the columns `pivot`: the columns `keep`, the name of the column each value is
/// from, the value.
pub(super) fn unpivot(interp: &mut Interp, t: &Table, keep: &[usize], pivot: &[usize]) -> Res<Option<Rows>> {
    let Some(cols) = interp.cols(t) else {
        return Ok(None);
    };
    let of: Option<Vec<_>> = pivot.iter().map(|&p| cols.get(p)?.cells()).collect();
    let rows = t.rows.len();
    let Some(of) = of.filter(|_| rows.saturating_mul(pivot.len()) < NONE as usize) else {
        return Ok(None);
    };
    let views: Vec<_> = of.iter().map(|c| c.view()).collect();
    let (mut from, mut at) = (Vec::new(), Vec::new());
    for row in 0..rows {
        for (p, v) in views.iter().enumerate() {
            if v.tag(row) != tag::NULL {
                from.push(row as u32);
                at.push(p.saturating_mul(rows).saturating_add(row) as u32);
            }
        }
    }
    if fits(interp, from.len()).is_none() {
        return Ok(None);
    }
    interp.tick((rows as u64).saturating_mul(pivot.len() as u64))?;
    // the values of every column in one, then in the order of the rows, and the names
    interp.check_room(from.len().saturating_mul(27))?;
    let mut names = String::new();
    let mut spans = Vec::with_capacity(pivot.len());
    for &p in pivot {
        let name = t.columns.get(p).map_or("", |c| &c.name);
        let Some(s) = span(names.len(), name.len()) else {
            return Ok(None);
        };
        spans.push(s);
        names.push_str(name);
    }
    let name = |i: &u32| {
        (*i as usize)
            .checked_div(rows)
            .and_then(|p| spans.get(p))
            .copied()
    };
    let names = Cells::texts(Arc::new(names), at.iter().filter_map(name).collect());
    // the columns one after the other, then the values in the order of the rows
    let whole: Vec<Option<&Cells>> = of.iter().map(|c| Some(&**c)).collect();
    let values = concat(&[whole], &vec![rows; pivot.len()]);
    let kept: Vec<Rc<Col>> = keep.iter().filter_map(|&c| cols.get(c).cloned()).collect();
    let mut out = gather(&kept, &from);
    out.push(Rc::new(Col::Cells(names)));
    out.extend(values.iter().map(|v| Rc::new(Col::Cells(v.gather(&at)))));
    Ok(Some(Rows::of_cols(from.len(), out)))
}

/// `Table.Pivot`: a row for each group of the columns `keep`, then for each of `values` what `agg`
/// makes of the column `val` over the group's rows whose `attr` is that text.
pub(super) fn pivot(
    interp: &mut Interp,
    t: &Table,
    keep: &[usize],
    values: &[Rc<str>],
    attr: usize,
    val: usize,
    agg: &Value,
) -> Res<Option<Rows>> {
    let mut place: HashMap<&str, usize> = HashMap::new();
    for (i, v) in values.iter().enumerate() {
        if place.insert(v, i).is_some() {
            return Ok(None);
        }
    }
    let Some(cols) = interp.cols(t) else {
        return Ok(None);
    };
    let (Some(attr), Some(val)) = (
        cols.get(attr).and_then(|c| c.cells()),
        cols.get(val).and_then(|c| c.cells()),
    ) else {
        return Ok(None);
    };
    let Some(groups) = columns::groups(interp, t, keep, false)? else {
        return Ok(None);
    };
    // the column each row goes to
    let attr = attr.view();
    let to = by_blocks(t.rows.len(), |r| match attr.cell(r) {
        Some(Cell::Text(name)) => place.get(&*name).map_or(NONE, |&i| i as u32),
        _ => NONE,
    });
    let split = |g: usize, hits: &mut Vec<Vec<u32>>| {
        hits.iter_mut().for_each(Vec::clear);
        for &r in groups.rows(g) {
            if let Some(h) = to.get(r as usize).and_then(|&i| hits.get_mut(i as usize)) {
                h.push(r);
            }
        }
    };
    let (agg_of, view, plain) = (Agg::of_list(agg), val.view(), agg.is_null());
    let (by, stopped) = (Seed::new(), interp.stopped());
    let (runs, width) = (runs(&groups, BLOCK), values.len());
    let blocks: Vec<Vec<Aggregated>> = on_pool(runs.len(), |i| {
        let mut hits: Vec<Vec<u32>> = vec![Vec::new(); width];
        let mut out = Vec::new();
        for g in runs.get(i).cloned().unwrap_or_default() {
            if stopped() {
                // the caller stops there too
                break;
            }
            split(g, &mut hits);
            out.extend(hits.iter().map(|hits| match (hits.as_slice(), agg_of) {
                ([], _) if plain => Aggregated::null(),
                ([r], _) if plain => Aggregated::row(*r),
                (hits, Some(a)) => a.of_rows(view, hits, &by),
                _ => Aggregated::left(),
            }));
        }
        out
    });
    interp.check_stop()?;
    let mut out: Vec<Joined> = values
        .iter()
        .map(|_| Joined::with_capacity(groups.len()))
        .collect();
    let mut hits: Vec<Vec<u32>> = vec![Vec::new(); values.len()];
    let mut made = blocks.into_iter().flatten();
    for g in 0..groups.len() {
        // whether `hits` has the group's rows
        let mut ready = false;
        for (i, out) in out.iter_mut().enumerate() {
            interp.tick(groups.rows(g).len() as u64)?;
            if let Some((v, steps)) = made.next().and_then(|m| m.value(&val)) {
                interp.tick(steps)?;
                out.push(&v);
                continue;
            }
            if plain {
                out.push(&Value::store(expr_err(TOO_MANY))?);
                continue;
            }
            if !std::mem::replace(&mut ready, true) {
                split(g, &mut hits);
            }
            let hits = hits.get(i).map(Vec::as_slice).unwrap_or_default();
            let list = hits.iter().map(|&r| val.value(r as usize)).collect();
            out.push(&Value::store(interp.call(agg, vec![Value::list(list)]))?);
        }
    }
    let kept: Vec<Rc<Col>> = keep.iter().filter_map(|&c| cols.get(c).cloned()).collect();
    let mut made = gather(&kept, &groups.first_rows());
    made.extend(out.into_iter().map(|c| Rc::new(Col::Cells(c.finish()))));
    Ok(Some(Rows::of_cols(groups.len(), made)))
}

/// A block of the texts a splitter makes: one buffer, where each part is in it, and where each
/// row's parts end.
struct Parts {
    text: String,
    spans: Vec<u64>,
    ends: Vec<usize>,
    /// The steps the splitter counts beside the parts.
    steps: u64,
}

/// The parts `Table.SplitColumn` makes of the column `c`: how many a row has at most, and the
/// columns of the parts once it is known how many are asked for.
pub(super) struct Splits {
    blocks: Vec<Parts>,
    /// Each row's cell was null: its first part is.
    null: Vec<bool>,
    pub most: usize,
}

/// The parts of column `c` by the splitter `f`; `each`: called on the nulls too, not only on the texts.
pub(super) fn split(interp: &mut Interp, t: &Table, c: usize, f: &Value, each: bool) -> Res<Option<Splits>> {
    let Value::Function(f) = f else { return Ok(None) };
    let Func::Native(n) = &**f else { return Ok(None) };
    let Some(by) = Split::of(n) else { return Ok(None) };
    let Some(cells) = interp.cols(t).and_then(|cols| cols.get(c)?.cells()) else {
        return Ok(None);
    };
    let (view, rows) = (cells.view(), t.rows.len());
    if !(0..rows).all(|r| matches!(view.tag(r), tag::TEXT | tag::NULL)) {
        return Ok(None);
    }
    let max = interp.limits.max_rows;
    let blocks = on_pool(rows.div_ceil(BLOCK), |b| {
        let from = b.saturating_mul(BLOCK);
        let mut out = Parts {
            text: String::new(),
            spans: Vec::new(),
            ends: Vec::with_capacity(BLOCK),
            steps: 0,
        };
        for row in from..from.saturating_add(BLOCK).min(rows) {
            if let Some(Cell::Text(t)) = view.cell(row) {
                let parts = by.parts(&t);
                out.steps = out.steps.saturating_add(by.steps(&t));
                if parts.len() > max {
                    return None;
                }
                for p in parts {
                    out.spans.push(span(out.text.len(), p.len())?);
                    out.text.push_str(&p);
                }
            }
            out.ends.push(out.spans.len());
        }
        Some(out)
    });
    interp.check_stop()?;
    let Some(blocks) = blocks.into_iter().collect::<Option<Vec<Parts>>>() else {
        return Ok(None);
    };
    let null: Vec<bool> = (0..rows).map(|r| view.tag(r) == tag::NULL).collect();
    // the row; and for a text the call of the splitter and its parts
    let texts = null.iter().filter(|n| each || !**n).count();
    let parts = blocks.iter().fold(0usize, |n, b| n.saturating_add(b.spans.len()));
    if parts >= NONE as usize {
        return Ok(None);
    }
    let read = blocks.iter().fold(0u64, |n, b| n.saturating_add(b.steps));
    interp.tick(
        (rows as u64)
            .saturating_add(read)
            .saturating_add(texts as u64)
            .saturating_add(parts as u64),
    )?;
    let rows_of = |b: &Parts| {
        let mut from = 0;
        let most = b
            .ends
            .iter()
            .map(|&to| to.saturating_sub(std::mem::replace(&mut from, to)));
        most.max().unwrap_or(0)
    };
    let most = blocks.iter().map(rows_of).max().unwrap_or(0);
    Ok(Some(Splits { blocks, null, most }))
}

/// The parts of column `c` by a function of the query, a column each: those of the rows with the most, nulls in
/// the others.
pub(super) fn split_by(interp: &mut Interp, t: &Table, c: usize, f: &Value) -> Res<Option<Vec<Rc<Col>>>> {
    let Value::Function(func) = f else { return Ok(None) };
    let Some(col) = interp.cols(t).and_then(|cols| cols.get(c)) else {
        return Ok(None);
    };
    // the first row that raises an error stops the step: a function the workers do not run stays the
    // evaluator's
    if !matches!(&**func, Func::Closure { .. })
        || col.is_nested()
        || col.has_odd()
        || !interp.runs_by_blocks(f)
    {
        return Ok(None);
    }
    let Some(cells) = col.cells() else { return Ok(None) };
    // a null is its own part, the function not called
    let view = cells.view();
    let texts: Vec<u32> = (0..t.rows.len())
        .filter(|&row| view.tag(row) != tag::NULL)
        .map(|row| row as u32)
        .collect();
    if texts.is_empty() {
        return Ok(None);
    }
    let every = texts.len() == t.rows.len();
    let (col, rows) = match every {
        true => (Rc::clone(col), texts.len()),
        false => (Rc::new(Col::Cells(cells.gather(&texts))), texts.len()),
    };
    let mut slow = |i: &mut Interp, row: usize| {
        i.tick(1)?;
        i.call(f, vec![col.value(row)])
    };
    let made = columns::values_of(interp, f, Input::Cell, &[&*col], rows, &mut slow)?;
    interp.tick(t.rows.len().saturating_sub(rows) as u64)?;
    let mut place = Vec::new();
    if !every {
        place = vec![NONE; t.rows.len()];
        for (i, row) in (0u32..).zip(&texts) {
            if let Some(p) = place.get_mut(*row as usize) {
                *p = i;
            }
        }
    }
    let column = |c: Cells| Rc::new(Col::Cells(if every { c } else { c.gather(&place) }));
    if let Col::Fields(fields) = &made
        && let Some(items) = fields.items()
    {
        return Ok(Some(items.iter().map(|c| column(Cells::clone(c))).collect()));
    }
    let Some(cells) = made.cells() else {
        return Ok(None);
    };
    let parts = |row: usize| match cells.odd_at(row) {
        Some(Value::List(l)) => l.len(),
        _ => 1,
    };
    let width = (0..rows).map(parts).max().unwrap_or(0);
    let mut out: Vec<Joined> = (0..width).map(|_| Joined::with_capacity(rows)).collect();
    for row in 0..rows {
        let whole;
        let items = match cells.odd_at(row) {
            Some(Value::List(l)) => l.as_slice(),
            _ => {
                whole = [cells.value(row)];
                whole.as_slice()
            }
        };
        for (i, out) in out.iter_mut().enumerate() {
            out.push(items.get(i).unwrap_or(&Value::Null));
        }
    }
    Ok(Some(out.into_iter().map(|c| column(c.finish())).collect()))
}

impl Splits {
    /// The parts of each row as a list; a splitter gives the null alone of a null.
    pub fn lists(self) -> Lists {
        let parts = self.blocks.iter().map(|b| b.spans.len()).sum::<usize>();
        let (mut items, mut starts) = (
            Joined::with_capacity(parts.saturating_add(1)),
            Vec::with_capacity(self.null.len().saturating_add(2)),
        );
        starts.push(0u32);
        for b in self.blocks {
            let from = starts.last().copied().unwrap_or(0);
            starts.extend(b.ends.iter().map(|&e| from.saturating_add(e as u32)));
            items.append_texts(b.text, b.spans);
        }
        // the nulls share one list, after the others
        let shared = self.null.len() as u32;
        if self.null.contains(&true) {
            items.push(&Value::Null);
            starts.push(starts.last().copied().unwrap_or(0).saturating_add(1));
        }
        let list = (0u32..)
            .zip(self.null)
            .map(|(l, null)| if null { shared } else { l })
            .collect();
        Lists {
            items: Rc::new(items.finish()),
            starts: Rc::new(starts),
            list,
        }
    }

    /// The parts of each row from the part `from` on, as a list; a null for a row that has none. The cell of
    /// a null is its first part.
    pub fn rest(self, from: usize) -> Lists {
        let null = self.null.clone();
        let mut lists = self.lists();
        let of = |l: usize| {
            let at = |i: usize| lists.starts.get(i).copied().unwrap_or(0) as usize;
            (at(l), at(l.saturating_add(1)))
        };
        let mut pick: Vec<u32> = Vec::with_capacity(lists.items.len());
        let mut starts = vec![0u32];
        let mut list = Vec::with_capacity(null.len());
        for l in &lists.list {
            let (first, end) = of(*l as usize);
            let first = first.saturating_add(from);
            if first >= end {
                list.push(NONE);
                continue;
            }
            pick.extend((first..end).map(|i| i as u32));
            list.push(starts.len().saturating_sub(1) as u32);
            starts.push(pick.len() as u32);
        }
        lists.items = Rc::new(lists.items.gather(&pick));
        lists.starts = Rc::new(starts);
        lists.list = list;
        lists
    }

    /// The first `width` parts of each row, a column each; `default` for those a row has not.
    pub fn columns(&self, width: usize, default: &Value) -> Vec<Rc<Col>> {
        let part = |b: &Parts, row: usize, i: usize| {
            let from = row
                .checked_sub(1)
                .and_then(|r| b.ends.get(r))
                .copied()
                .unwrap_or(0);
            let at = from.checked_add(i)?;
            (at < *b.ends.get(row)?)
                .then(|| b.spans.get(at).copied())
                .flatten()
        };
        let column = |i: usize| {
            let mut out = Joined::with_capacity(self.null.len());
            let mut null = self.null.iter();
            for b in &self.blocks {
                for row in 0..b.ends.len() {
                    match (part(b, row, i), null.next()) {
                        (Some(s), _) => out.push_text(&b.text, s),
                        (None, Some(true)) if i == 0 => out.push(&Value::Null),
                        _ => out.push(default),
                    }
                }
            }
            Rc::new(Col::Cells(out.finish()))
        };
        (0..width).map(column).collect()
    }
}

/// What `Table.CombineColumns` makes of the columns `src` by `f`: `Combiner.CombineTextByDelimiter`, or
/// a function the workers may call.
pub(super) fn combine_columns(
    interp: &mut Interp,
    t: &Table,
    src: &[usize],
    f: &Value,
) -> Res<Option<Rc<Col>>> {
    let Value::Function(func) = f else { return Ok(None) };
    let Some(cols) = interp.cols(t) else {
        return Ok(None);
    };
    let of: Option<Vec<_>> = src.iter().map(|&c| cols.get(c)?.cells()).collect();
    let Some(of) = of else { return Ok(None) };
    let views: Vec<_> = of.iter().map(|c| c.view()).collect();
    let mut slow = |interp: &mut Interp, row: usize| {
        interp.tick(1)?;
        let vals = of.iter().map(|c| c.value(row)).collect();
        Value::store(interp.call(f, vec![Value::list(vals)]))
    };
    let Func::Native(Native::CombineByDelimiter(d, csv)) = &**func else {
        let made = interp.called_on_lists(f, &views, t.rows.len(), &mut slow)?;
        return Ok(made.map(|c| Rc::new(Col::Cells(c))));
    };
    let (d, csv, most): (&str, bool, usize) = (d, *csv, interp.limits.max_cell_bytes);
    let kernel = |w: &mut Worker<'_>, row: usize| {
        // the row, the call and the texts
        w.steps = w.steps.saturating_add(2).saturating_add(views.len() as u64);
        let mut out = String::new();
        for (i, v) in views.iter().enumerate() {
            let t = match v.cell(row) {
                Some(Cell::Null) => "".into(),
                Some(Cell::Text(t)) => t,
                _ => return Err(Stop::Slow),
            };
            if i > 0 {
                out.push_str(d);
            }
            if csv {
                out.push_str(&super::extra::quoted(&t, &[d]));
            } else {
                out.push_str(&t);
            }
        }
        if out.len() > most {
            return Err(Stop::Slow);
        }
        Ok(Cell::Text(out.into()))
    };
    let made = interp.column_by_blocks(t.rows.len(), &kernel, &mut slow)?;
    Ok(Some(Rc::new(Col::Cells(made))))
}

/// `Table.ExpandRecordColumn` of the column `c`: its records' fields `fields` in its place.
pub(super) fn expand_record(
    interp: &mut Interp,
    t: &Table,
    c: usize,
    fields: &[Rc<str>],
) -> Res<Option<Rows>> {
    let Some(cols) = interp.cols(t) else {
        return Ok(None);
    };
    if let Some(Col::Fields(held)) = cols.get(c).map(|c| &**c)
        && held.are_records()
    {
        let rows = t.rows.len();
        interp.tick(rows as u64)?;
        let nulls = Rc::new(Col::Cells(Cells::nulls(rows)));
        let made = fields.iter().map(|f| match held.field(f) {
            Some(c) => Rc::new(Col::Cells(Cells::clone(c))),
            None => Rc::clone(&nulls),
        });
        let made: Vec<Rc<Col>> = made.collect();
        let mut out = cols.to_vec();
        out.splice(c..=c, made);
        return Ok(Some(Rows::of_cols(rows, out)));
    }
    let Some(cells) = cols.get(c).and_then(|c| c.cells()) else {
        return Ok(None);
    };
    let (view, rows) = (cells.view(), t.rows.len());
    // a value that is no record stops the step, a connector's record is read by the evaluator
    let plain = |r: usize| view.tag(r) == tag::NULL || matches!(cells.odd_at(r), Some(Value::Record(_)));
    if !(0..rows).all(plain) {
        return Ok(None);
    }
    interp.tick(rows as u64)?;
    let mut made: Vec<Joined> = fields.iter().map(|_| Joined::with_capacity(rows)).collect();
    let mut places = Places::default();
    for row in 0..rows {
        match cells.odd_at(row) {
            Some(Value::Record(r)) => {
                for (v, out) in places.values(r, fields).zip(&mut made) {
                    out.push(v.unwrap_or(&Value::Null));
                }
            }
            _ => made.iter_mut().for_each(|out| out.push(&Value::Null)),
        }
    }
    let mut out = cols.to_vec();
    out.splice(
        c..c.saturating_add(1),
        made.into_iter().map(|c| Rc::new(Col::Cells(c.finish()))),
    );
    Ok(Some(Rows::of_cols(rows, out)))
}

/// `Table.Join` (`kind` a [`super::table::join_kind`]): the rows of the left columns beside the
/// right ones, or of one side alone.
pub(super) fn join(
    interp: &mut Interp,
    left: &Table,
    lk: &[usize],
    right: &Table,
    rk: &[usize],
    kind: u8,
) -> Res<Option<Rows>> {
    let Some(Matched {
        group,
        groups,
        cols,
        right: right_cols,
    }) = columns::matched(interp, left, lk, right, rk)
    else {
        return Ok(None);
    };
    let hits = |g: u32| {
        if g == NONE {
            &[][..]
        } else {
            groups.rows(g as usize)
        }
    };
    let (mut l, mut r) = (Vec::new(), Vec::new());
    match kind {
        4 | 6 => {
            l = (0u32..)
                .zip(&group)
                .filter(|(_, g)| (**g == NONE) == (kind == 4))
                .map(|(i, _)| i)
                .collect()
        }
        5 | 7 => r = right_rows(&group, &groups, right.rows.len(), kind == 7),
        _ => {
            for (i, &g) in (0u32..).zip(&group) {
                let hits = hits(g);
                // before they are made: two tables of one key each make the product of their rows
                interp.check_rows(l.len().saturating_add(hits.len()))?;
                if hits.is_empty() && matches!(kind, 1 | 3) {
                    l.push(i);
                    r.push(NONE);
                }
                l.extend(std::iter::repeat_n(i, hits.len()));
                r.extend_from_slice(hits);
            }
        }
    }
    let mut steps = columns::match_steps(left, right);
    if !matches!(kind, 5 | 7) {
        steps = steps.saturating_add(left.rows.len() as u64);
    }
    if matches!(kind, 2 | 3) {
        let alone = right_rows(&group, &groups, right.rows.len(), false);
        steps = steps.saturating_add(alone.len() as u64);
        l.extend(std::iter::repeat_n(NONE, alone.len()));
        r.extend(alone);
    }
    // nested tables have no null
    let nested = |cols: &[Rc<Col>], rows: &[u32]| cols.iter().any(|c| c.is_nested()) && rows.contains(&NONE);
    if fits(interp, l.len().max(r.len())).is_none() || nested(&cols, &l) || nested(&right_cols, &r) {
        return Ok(None);
    }
    interp.tick(steps)?;
    Ok(Some(match kind {
        4 | 6 => Rows::of_cols(l.len(), gather(&cols, &l)),
        5 | 7 => Rows::of_cols(r.len(), gather(&right_cols, &r)),
        _ => {
            let mut out = gather(&cols, &l);
            out.extend(gather(&right_cols, &r));
            Rows::of_cols(l.len(), out)
        }
    }))
}

/// The right rows, in order, whose key some left row has (`matched`) or none.
fn right_rows(group: &[u32], groups: &Groups, rows: usize, matched: bool) -> Vec<u32> {
    let seen = columns::seen(group, groups.len());
    let mut pick = vec![false; rows];
    for (g, _) in seen.iter().enumerate().filter(|(_, s)| **s == matched) {
        for &r in groups.rows(g) {
            if let Some(p) = pick.get_mut(r as usize) {
                *p = true;
            }
        }
    }
    (0u32..).zip(pick).filter(|(_, p)| *p).map(|(i, _)| i).collect()
}
