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

use super::columns::{self, Groups, Matched, on_pool};
use super::grouped::Agg;
use super::misc::Split;
use super::table::TOO_MANY;
use crate::m::cols::{Cell, Cells, Col, Joined, NONE, Rows, concat, gather, span, tag};
use crate::m::eval::Interp;
use crate::m::eval::blocks::{BLOCK, Stop, Worker};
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
    let attr = attr.view();
    let agg_of = Agg::of_list(agg);
    let by = std::hash::RandomState::new();
    let mut out: Vec<Joined> = values
        .iter()
        .map(|_| Joined::with_capacity(groups.len()))
        .collect();
    let mut hits: Vec<Vec<u32>> = vec![Vec::new(); values.len()];
    for g in 0..groups.len() {
        let rows = groups.rows(g);
        hits.iter_mut().for_each(Vec::clear);
        for &r in rows {
            if let Some(Cell::Text(name)) = attr.cell(r as usize)
                && let Some(h) = place.get(&*name).and_then(|&i| hits.get_mut(i))
            {
                h.push(r);
            }
        }
        for (hits, out) in hits.iter().zip(&mut out) {
            interp.tick(rows.len() as u64)?;
            let made = match (agg, hits.as_slice()) {
                (Value::Null, []) => Value::Null,
                (Value::Null, [r]) => val.value(*r as usize),
                (Value::Null, _) => Value::store(expr_err(TOO_MANY))?,
                _ => match agg_of.and_then(|a| a.of_values(&val, hits, &by)) {
                    Some((v, steps)) => {
                        interp.tick(steps)?;
                        v
                    }
                    None => {
                        let list = hits.iter().map(|&r| val.value(r as usize)).collect();
                        Value::store(interp.call(agg, vec![Value::list(list)]))?
                    }
                },
            };
            out.push(&made);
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

/// The parts of column `c` by the splitter `f`.
pub(super) fn split(interp: &mut Interp, t: &Table, c: usize, f: &Value) -> Res<Option<Splits>> {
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
    let texts = null.iter().filter(|n| !**n).count();
    let parts = blocks.iter().fold(0usize, |n, b| n.saturating_add(b.spans.len()));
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

impl Splits {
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
                if hits.is_empty() && matches!(kind, 1 | 3) {
                    l.push(i);
                    r.push(NONE);
                }
                l.extend(std::iter::repeat_n(i, hits.len()));
                r.extend_from_slice(hits);
                if fits(interp, l.len()).is_none() {
                    return Ok(None);
                }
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
