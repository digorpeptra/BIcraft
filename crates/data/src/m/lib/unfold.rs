//! The steps that read the tables and lists held by a column, and those that change a few of a table's
//! cells, run on columns (G248; docs/formats/data-sources.md, *Steps by blocks*).
//!
//! Role: evaluate table step (fast-path)
//!
//! As in [`super::columns`], each function is the columnar form of the step of the same name in
//! [`super::table`] and [`super::table_more`], which try it first and run row by row when it returns
//! `None`: a cell that is no plain table or list, whose error or reading is the evaluator's.

use std::borrow::Cow;
use std::rc::Rc;

use super::columns::{Seed, on_pool};
use super::grouped::{Agg, Aggregated};
use crate::m::cols::{Cells, Col, Joined, Lists, NONE, Rows, concat, gather, tag};
use crate::m::eval::Interp;
use crate::m::eval::blocks::BLOCK;
use crate::m::value::{Res, Table, Value};

/// `Table.ReplaceErrorValues`: the errors of each column of `ops` replaced by its value.
pub(super) fn replace_errors(interp: &Interp, t: &Table, ops: &[(usize, Value)]) -> Option<Rows> {
    let held = interp.cols(t)?;
    let mut cols = held.to_vec();
    for (c, new) in ops {
        // the tables of a join are no error
        let Some(cells) = held.get(*c).filter(|c| c.has_odd()).and_then(|c| c.cells()) else {
            continue;
        };
        if !cells.odd().iter().any(|v| matches!(v, Value::Error(_))) {
            continue;
        }
        let view = cells.view();
        let mut out = Joined::with_capacity(cells.len());
        for row in 0..cells.len() {
            match (view.cell(row), cells.odd_at(row)) {
                (Some(c), _) => out.push_cell(&c),
                (None, Some(Value::Error(_))) => out.push(new),
                (None, v) => out.push(v.unwrap_or(&Value::Null)),
            }
        }
        let made = Rc::new(Col::Cells(out.finish()));
        if let Some(c) = cols.get_mut(*c) {
            *c = made;
        }
    }
    Some(Rows::of_cols(t.rows.len(), cols))
}

/// `Table.DemoteHeaders`: the names of the columns, then the rows.
pub(super) fn demote(interp: &Interp, t: &Table) -> Option<Rows> {
    let cols = interp.cols(t)?;
    let rows = t.rows.len().checked_add(1).filter(|n| *n < NONE as usize)?;
    let names: Vec<Cells> = t
        .columns
        .iter()
        .map(|c| {
            let mut name = Joined::default();
            name.push(&Value::Text(Rc::clone(&c.name)));
            name.finish()
        })
        .collect();
    t.rows.read_whole();
    let cells = cols.iter().map(|c| c.cells()).collect::<Option<Vec<_>>>()?;
    let parts: Vec<Vec<Option<&Cells>>> = names
        .iter()
        .zip(&cells)
        .map(|(name, c)| vec![Some(name), Some(&**c)])
        .collect();
    let made = concat(&parts, &[1, t.rows.len()]).into_iter();
    Some(Rows::of_cols(
        rows,
        made.map(|c| Rc::new(Col::Cells(c))).collect(),
    ))
}

/// The columns of a table but `c`, each row as many times as `times` says, and `made` in its place.
fn around(cols: &[Rc<Col>], c: usize, times: &[usize], rows: usize, made: Vec<Rc<Col>>) -> Rows {
    let others: Vec<Rc<Col>> = (0..)
        .zip(cols)
        .filter(|(i, _)| *i != c)
        .map(|(_, c)| Rc::clone(c))
        .collect();
    let mut out = if times.iter().all(|n| *n == 1) {
        others
    } else {
        let mut from = Vec::with_capacity(rows);
        for (row, n) in (0u32..).zip(times) {
            from.extend(std::iter::repeat_n(row, *n));
        }
        gather(&others, &from)
    };
    out.splice(c..c, made);
    Rows::of_cols(rows, out)
}

/// The rows named of one column by all of `parts`, as the groups of a `Table.Group` are; `None` when they
/// are not.
fn picked(parts: &[Option<Rc<Col>>], lens: &[usize]) -> Option<(Rc<Col>, Vec<u32>)> {
    let mut base: Option<&Rc<Col>> = None;
    let mut rows = Vec::with_capacity(lens.iter().sum());
    for (p, len) in parts.iter().zip(lens) {
        match p.as_deref() {
            None => rows.extend(std::iter::repeat_n(NONE, *len)),
            Some(Col::Pick(of, pick)) if Rc::ptr_eq(base.get_or_insert(of), of) => {
                rows.extend_from_slice(pick);
            }
            Some(_) => return None,
        }
    }
    Some((Rc::clone(base?), rows))
}

/// `Table.ExpandTableColumn` of a column of tables other than a join's: their columns `fields` in its
/// place, null where a table lacks one.
pub(super) fn expand_tables(
    interp: &mut Interp,
    t: &Table,
    c: usize,
    fields: &[Rc<str>],
) -> Res<Option<Rows>> {
    // a few files of a folder may hold millions of rows
    let Some(cols) = interp.all_cols(t) else {
        return Ok(None);
    };
    let Some(cells) = cols.get(c).and_then(|c| c.cells()) else {
        return Ok(None);
    };
    let view = cells.view();
    let mut tables: Vec<Option<&Rc<Table>>> = Vec::with_capacity(t.rows.len());
    for row in 0..t.rows.len() {
        tables.push(match (view.tag(row), cells.odd_at(row)) {
            (tag::NULL, _) => None,
            (_, Some(Value::Table(nt))) => Some(nt),
            _ => return Ok(None),
        });
    }
    // a row without a table, or whose table is empty, has nulls
    let lens: Vec<usize> = tables
        .iter()
        .map(|t| t.map_or(1, |t| t.rows.len().max(1)))
        .collect();
    let rows = lens.iter().fold(0usize, |n, l| n.saturating_add(*l));
    if rows >= NONE as usize || rows > interp.limits.max_rows {
        return Ok(None);
    }
    let mut parts: Vec<Vec<Option<Rc<Col>>>> = fields.iter().map(|_| Vec::new()).collect();
    for nt in &tables {
        let of = match nt.filter(|t| !t.rows.is_empty()) {
            Some(nt) => match interp.all_cols(nt) {
                Some(cols) => Some((nt, cols)),
                None => return Ok(None),
            },
            None => None,
        };
        for (f, parts) in fields.iter().zip(&mut parts) {
            let col = of.and_then(|(nt, cols)| cols.get(nt.index(f)?));
            if col.is_some_and(|c| c.is_nested()) {
                return Ok(None);
            }
            parts.push(col.cloned());
        }
    }
    interp.tick(t.rows.len() as u64)?;
    interp.check_room(rows.saturating_mul(fields.len()).saturating_mul(9))?;
    let mut made: Vec<Rc<Col>> = Vec::with_capacity(fields.len());
    for parts in &parts {
        if let Some((base, rows)) = picked(parts, &lens) {
            made.extend(gather(&[base], &rows));
            continue;
        }
        let held: Vec<Option<Cow<'_, Cells>>> = parts.iter().map(|p| p.as_ref()?.cells()).collect();
        let held: Vec<Option<&Cells>> = held.iter().map(Option::as_deref).collect();
        made.extend(concat(&[held], &lens).into_iter().map(|c| Rc::new(Col::Cells(c))));
    }
    Ok(Some(around(cols, c, &lens, rows, made)))
}

/// `Table.ExpandListColumn` of a column of lists: a row for each item.
pub(super) fn expand_lists(interp: &mut Interp, t: &Table, c: usize) -> Res<Option<Rows>> {
    let Some(cols) = interp.cols(t) else {
        return Ok(None);
    };
    if let Some(Col::Lists(l)) = cols.get(c).map(|c| &**c) {
        return expand_held(interp, t, cols, c, l);
    }
    if let Some(Col::Fields(held)) = cols.get(c).map(|c| &**c)
        && let Some(items) = held.items().filter(|i| !i.is_empty())
        && let Some(rows) = t.rows.len().checked_mul(items.len())
        && rows < NONE as usize
        && rows <= interp.limits.max_rows
    {
        interp.tick(t.rows.len() as u64)?;
        // the first items of every row, then the second ones: put in the rows' order
        let every: Vec<Option<&Cells>> = items.iter().map(|c| Some(&**c)).collect();
        let one = concat(&[every], &vec![t.rows.len(); items.len()]);
        let of =
            |row: usize| (0..items.len()).map(move |i| i.saturating_mul(t.rows.len()).saturating_add(row));
        let pick: Vec<u32> = (0..t.rows.len()).flat_map(of).map(|i| i as u32).collect();
        let made = one.iter().map(|c| Rc::new(Col::Cells(c.gather(&pick)))).collect();
        let times = vec![items.len(); t.rows.len()];
        return Ok(Some(around(cols, c, &times, rows, made)));
    }
    let Some(cells) = cols.get(c).and_then(|c| c.cells()) else {
        return Ok(None);
    };
    let view = cells.view();
    let mut times = Vec::with_capacity(t.rows.len());
    for row in 0..t.rows.len() {
        times.push(match (view.tag(row), cells.odd_at(row)) {
            (tag::NULL, _) => 1,
            // an empty list gives a null
            (_, Some(Value::List(l))) => l.len().max(1),
            _ => return Ok(None),
        });
    }
    let rows = times.iter().fold(0usize, |n, l| n.saturating_add(*l));
    if rows >= NONE as usize || rows > interp.limits.max_rows {
        return Ok(None);
    }
    interp.tick(t.rows.len() as u64)?;
    let mut items = Joined::with_capacity(rows);
    for row in 0..t.rows.len() {
        match cells.odd_at(row) {
            Some(Value::List(l)) if !l.is_empty() => l.iter().for_each(|v| items.push(v)),
            _ => items.push(&Value::Null),
        }
    }
    let made = vec![Rc::new(Col::Cells(items.finish()))];
    Ok(Some(around(cols, c, &times, rows, made)))
}

/// [`expand_lists`] of lists held as cells.
fn expand_held(interp: &mut Interp, t: &Table, cols: &[Rc<Col>], c: usize, l: &Lists) -> Res<Option<Rows>> {
    let times: Vec<usize> = (0..t.rows.len())
        .map(|row| l.of(row).map_or(1, |items| items.len().max(1)))
        .collect();
    let rows = times.iter().fold(0usize, |n, l| n.saturating_add(*l));
    if rows >= NONE as usize || rows > interp.limits.max_rows {
        return Ok(None);
    }
    interp.tick(t.rows.len() as u64)?;
    let mut pick: Vec<u32> = Vec::with_capacity(rows);
    for row in 0..t.rows.len() {
        match l.of(row).filter(|items| !items.is_empty()) {
            Some(items) => pick.extend(items.map(|i| i as u32)),
            None => pick.push(NONE),
        }
    }
    let every = pick.len() == l.items.len() && (0u32..).zip(&pick).all(|(i, p)| i == *p);
    let items = if every {
        Cells::clone(&l.items)
    } else {
        l.items.gather(&pick)
    };
    Ok(Some(around(
        cols,
        c,
        &times,
        rows,
        vec![Rc::new(Col::Cells(items))],
    )))
}

/// `Table.AggregateTableColumn` of the column `c` a join made: for each of `specs`, what its function
/// gives of the list of a column of each row's tables, or of a null alone where there is no row.
pub(super) fn aggregate_join(
    interp: &mut Interp,
    t: &Table,
    c: usize,
    specs: &[(Rc<str>, Value)],
) -> Res<Option<Rows>> {
    let Some(cols) = interp.cols(t) else {
        return Ok(None);
    };
    let Some(Col::Nested(n)) = cols.get(c).map(|c| &**c) else {
        return Ok(None);
    };
    let Some(right) = interp.all_cols(&n.right) else {
        return Ok(None);
    };
    // the column of each; one the tables lack is an error, which the row form gives
    let mut of = Vec::with_capacity(specs.len());
    for (name, _) in specs {
        match n
            .right
            .index(name)
            .and_then(|i| right.get(i))
            .and_then(|c| c.cells())
        {
            Some(c) => of.push(c),
            None => return Ok(None),
        }
    }
    let rows = t.rows.len();
    let aggs: Vec<Option<Agg>> = specs.iter().map(|(_, f)| Agg::of_list(f)).collect();
    let views: Vec<_> = of.iter().map(|c| c.view()).collect();
    let (by, stopped) = (Seed::new(), interp.stopped());
    let matches = n.all_hits();
    let blocks: Vec<Vec<Aggregated>> = on_pool(rows.div_ceil(BLOCK), |b| {
        let from = b.saturating_mul(BLOCK);
        let mut out = Vec::new();
        for row in from..from.saturating_add(BLOCK).min(rows) {
            let hits = matches.of(row);
            for (agg, v) in aggs.iter().zip(&views) {
                out.push(match agg {
                    Some(a) if !hits.is_empty() && !stopped() => a.of_rows(*v, hits, &by),
                    _ => Aggregated::left(),
                });
            }
        }
        out
    });
    interp.check_stop()?;
    let mut out: Vec<Joined> = specs.iter().map(|_| Joined::with_capacity(rows)).collect();
    let mut made = blocks.into_iter().flatten();
    for row in 0..rows {
        interp.tick(specs.len().max(1) as u64)?;
        for (((_, f), cells), out) in specs.iter().zip(&of).zip(&mut out) {
            if let Some((v, steps)) = made.next().and_then(|m| m.value(cells)) {
                interp.tick(steps)?;
                out.push(&v);
                continue;
            }
            let list = match n.hits(row) {
                [] => vec![Value::Null],
                hits => hits.iter().map(|&r| cells.value(r as usize)).collect(),
            };
            out.push(&Value::store(interp.call(f, vec![Value::list(list)]))?);
        }
    }
    let mut cols = cols.to_vec();
    let made = out.into_iter().map(|c| Rc::new(Col::Cells(c.finish())));
    cols.splice(c..c.saturating_add(1), made);
    Ok(Some(Rows::of_cols(rows, cols)))
}
