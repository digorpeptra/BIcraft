//! The steps of a query in pieces that need every row of their table, when it is more than they may hold: a sort, a
//! rank, a fill upwards, groups by any function, a pivot, a merge of two large tables (G50;
//! docs/formats/data-sources.md, *Rows set aside on the disk*).
//!
//! Role: sort table row (streaming)
//!
//! Each does in parts what the evaluator does at once, with the evaluator's own functions: a sort orders as many rows
//! as it may hold at a time and merges them; what goes by key deals the rows among shelves by the hash of it, works
//! on one after the other, and gives the results in the order of the rows they begin at. A table that is held gives
//! what it did: the step is then called on it whole.

use std::rc::Rc;

use super::shelf::{Held, Shares, Shelf, merged, merged_by_number, numbered, unnumbered};
use super::{Cx, Halt, Joining, Node, Out, Run, Step, columns_named, lib, narrowed, part, table};
use crate::m::cols::bytes::whole_numbers;
use crate::m::cols::{Col, NONE, Rows, own, stack};
use crate::m::eval::Interp;
use crate::m::lib::totals::{Added, Firsts, Totals};
use crate::m::value::{Table, Value};

/// Past the number of any row of a left table: where the rows of the right table that none matches are.
const AFTER: u64 = 1 << 52;

fn arg(step: &Step, i: usize) -> &Value {
    step.args.get(i).unwrap_or(&Value::Null)
}

/// A step that takes every row at once (`plan::WHOLE`).
pub(super) fn whole(cx: &mut Cx<'_>, step: &Step, of: &mut Node, out: Out<'_>) -> Run<()> {
    if let Node::Base { .. } = of {
        return match of.made(cx)? {
            Some(t) => given(cx, step, t, out),
            None => Ok(()),
        };
    }
    match step.name {
        "Table.Sort" => sort(cx, step, of, arg(step, 0).clone(), out),
        "Table.AddRankColumn" => sort(cx, step, of, arg(step, 1).clone(), out),
        "Table.LastN" | "Table.RemoveLastN" => last(cx, step, of, out),
        "Table.FillUp" | "Table.ReverseRows" => backwards(cx, step, of, out),
        "Table.Pivot" => pivot(cx, step, of, out),
        _ => match of.hold(cx, step.stage, None)? {
            Some(t) => given(cx, step, t, out),
            None => Ok(()),
        },
    }
}

/// What the step makes of the whole table `t`.
fn given(cx: &mut Cx<'_>, step: &Step, t: Rc<Table>, out: Out<'_>) -> Run<()> {
    match step.whole(cx, t)? {
        Some(t) => out(cx, t),
        None => Ok(()),
    }
}

/// What the step makes of the rows held in memory.
fn held(cx: &mut Cx<'_>, step: &Step, held: Held, out: Out<'_>) -> Run<()> {
    match held.table()? {
        Some(t) => given(cx, step, t, out),
        None => Ok(()),
    }
}

/// `Table.Sort` and `Table.AddRankColumn` by the criteria `by`.
fn sort(cx: &mut Cx<'_>, step: &Step, of: &mut Node, by: Value, out: Out<'_>) -> Run<()> {
    // (the order a comparer gives is that of the rows it is called with)
    let aside = lib::table::row_comparer(&by).is_none();
    let mut rows = Held::default();
    let mut runs: Vec<Shelf> = Vec::new();
    of.run(cx, &mut |cx, t| {
        if !cx.runs(step.stage) {
            return Ok(());
        }
        rows.push(cx.interp, &t)?;
        if aside && rows.is_much(cx.interp) {
            let one = std::mem::take(&mut rows);
            sorted_run(cx, step, one, &by, &mut runs)?;
        }
        Ok(())
    })?;
    if runs.is_empty() {
        return held(cx, step, rows, out);
    }
    if rows.rows() > 0 {
        sorted_run(cx, step, rows, &by, &mut runs)?;
    }
    let Some(columns) = runs
        .first()
        .map(|r| Rc::clone(r.columns()))
        .filter(|_| cx.runs(step.stage))
    else {
        return Ok(());
    };
    let mut order = |i: &mut Interp, t: &Table| lib::table::sorted(i, t, &by);
    if step.name == "Table.Sort" {
        return merged(cx, step.stage, runs, &mut order, out);
    }
    let Some(ranked) = step.whole(cx, columns)? else {
        return Ok(());
    };
    let Some(mut ranks) = cx.at(step.stage, |_| lib::table_more::Ranks::of(arg(step, 2)))? else {
        return Ok(());
    };
    let mut before: Option<Rc<Table>> = None;
    merged(cx, step.stage, runs, &mut order, &mut |cx, t| {
        let rows = t.rows.len();
        // each row beside the one before
        let both = match &before {
            Some(b) => {
                let both = stack(vec![b.rows.clone(), t.rows.clone()], t.columns.len());
                Rc::new(lib::table::with_rows(&t, both.ok_or(Halt::Back)?))
            }
            None => Rc::clone(&t),
        };
        let first = both.rows.len().saturating_sub(rows);
        let made = cx.at(step.stage, |i| {
            i.tick(rows as u64)?;
            let (_, compared) = lib::table::sorted_rows(i, &both, &by)?;
            let tie = |row: usize| row.checked_sub(1).is_some_and(|b| compared(b, row).is_eq());
            let given = (first..both.rows.len()).map(|row| ranks.next(tie(row)) as u64);
            Ok(whole_numbers(given))
        })?;
        let Some(made) = made else { return Ok(()) };
        let last = own(&t.rows.range(rows.saturating_sub(1)..rows), t.columns.len());
        before = Some(Rc::new(lib::table::with_rows(&t, last.ok_or(Halt::Back)?)));
        let mut cols = t.rows.cols(t.columns.len()).ok_or(Halt::Back)?.to_vec();
        cols.push(Rc::new(Col::Cells(made)));
        out(
            cx,
            Rc::new(lib::table::with_rows(&ranked, Rows::of_cols(rows, cols))),
        )
    })
}

/// Puts the rows held, sorted, on a shelf of their own.
fn sorted_run(cx: &mut Cx<'_>, step: &Step, held: Held, by: &Value, runs: &mut Vec<Shelf>) -> Run<()> {
    let Some(t) = held.table()? else { return Ok(()) };
    let Some(order) = cx.at(step.stage, |i| lib::table::sorted(i, &t, by))? else {
        return Ok(());
    };
    let hold = cx.interp.limits.held_bytes;
    let mut shelf = Shelf::new(&t, hold);
    // (a part at a time: the rows in their order are not held beside themselves)
    for rows in order.chunks(order.len().div_ceil(8).max(1)) {
        shelf.push(cx.interp, &lib::table::sub_table(&t, rows))?;
    }
    shelf.flush(cx.interp)?;
    runs.push(shelf);
    Ok(())
}

/// `Table.LastN` and `Table.RemoveLastN`: a number of rows is all that is held; a condition is asked from the last
/// row back.
fn last(cx: &mut Cx<'_>, step: &Step, of: &mut Node, out: Out<'_>) -> Run<()> {
    let condition = arg(step, 0).clone();
    let keeps = step.name == "Table.LastN";
    let count = match &condition {
        Value::Null => Some(1),
        Value::Number(n) if n.f() >= 0.0 && n.f().fract() == 0.0 => Some(n.f() as usize),
        _ => None,
    };
    let mut rows = Held::default();
    of.run(cx, &mut |cx, t| {
        if !cx.runs(step.stage) {
            return Ok(());
        }
        let Some(n) = count else {
            return rows.push_aside(cx.interp, &t);
        };
        rows.push(cx.interp, &t)?;
        while let Some(before) = rows.first_before(n) {
            if !keeps {
                out(cx, before)?;
            }
        }
        Ok(())
    })?;
    let shelf = match rows.into_shelf(cx.interp)? {
        Ok(shelf) => shelf,
        Err(rows) => return held(cx, step, rows, out),
    };
    // the block the last rows begin in, and where
    let (mut block, mut at) = (0, 0);
    for b in (0..shelf.blocks()).rev() {
        let t = shelf.read(cx.interp, b)?;
        let n = cx.at(step.stage, |i| {
            lib::table::count_or_while(i, &t, &condition, true)
        })?;
        let Some(n) = n else { return Ok(()) };
        if n < t.rows.len() {
            (block, at) = (b, t.rows.len().saturating_sub(n));
            break;
        }
    }
    out(cx, Rc::clone(shelf.columns()))?;
    let blocks = if keeps {
        block..shelf.blocks()
    } else {
        0..block.saturating_add(1)
    };
    for b in blocks {
        let t = shelf.read(cx.interp, b)?;
        let t = match (b == block, keeps) {
            (false, _) => t,
            (true, true) => part(&t, at..t.rows.len()),
            (true, false) => part(&t, 0..at),
        };
        out(cx, t)?;
    }
    Ok(())
}

/// `Table.ReverseRows` and `Table.FillUp`: the pieces from the last one back.
fn backwards(cx: &mut Cx<'_>, step: &Step, of: &mut Node, out: Out<'_>) -> Run<()> {
    let mut rows = Held::default();
    of.run(cx, &mut |cx, t| match cx.runs(step.stage) {
        true => rows.push_aside(cx.interp, &t),
        false => Ok(()),
    })?;
    let shelf = match rows.into_shelf(cx.interp)? {
        Ok(shelf) => shelf,
        Err(rows) => return held(cx, step, rows, out),
    };
    if step.name == "Table.ReverseRows" {
        for b in (0..shelf.blocks()).rev() {
            let t = shelf.read(cx.interp, b)?;
            given(cx, step, t, out)?;
        }
        return Ok(());
    }
    // the first row of each block once it is filled, from the last one back
    let mut firsts: Vec<Option<Rc<Table>>> = vec![None; shelf.blocks().saturating_add(1)];
    let filled = |cx: &mut Cx<'_>, b: usize, next: Option<&Rc<Table>>| -> Run<Option<Rc<Table>>> {
        let t = shelf.read(cx.interp, b)?;
        let t = match next {
            Some(next) => {
                let rows = stack(vec![t.rows.clone(), next.rows.clone()], t.columns.len());
                Rc::new(lib::table::with_rows(&t, rows.ok_or(Halt::Back)?))
            }
            None => t,
        };
        step.whole(cx, t)
    };
    for b in (1..shelf.blocks()).rev() {
        let next = firsts.get(b.saturating_add(1)).cloned().flatten();
        let Some(t) = filled(cx, b, next.as_ref())? else {
            return Ok(());
        };
        let first = own(&t.rows.range(0..1), t.columns.len()).ok_or(Halt::Back)?;
        if let Some(f) = firsts.get_mut(b) {
            *f = Some(Rc::new(lib::table::with_rows(&t, first)));
        }
    }
    for b in 0..shelf.blocks() {
        let next = firsts.get(b.saturating_add(1)).cloned().flatten();
        let Some(t) = filled(cx, b, next.as_ref())? else {
            return Ok(());
        };
        let rows = t.rows.len().saturating_sub(usize::from(next.is_some()));
        out(cx, part(&t, 0..rows))?;
    }
    Ok(())
}

/// Rows held, or once they are more than a step may hold, dealt by the key in their columns `keys`.
struct Keyed {
    keys: Vec<usize>,
    held: Held,
    shares: Option<Shares>,
}

impl Keyed {
    fn new(keys: Vec<usize>) -> Self {
        Self {
            keys,
            held: Held::default(),
            shares: None,
        }
    }

    fn push(&mut self, interp: &Interp, t: &Rc<Table>) -> Run<()> {
        if let Some(shares) = &mut self.shares {
            return shares.push(interp, t, &self.keys);
        }
        self.held.push(interp, t)?;
        if self.held.is_much(interp) {
            let mut shares = Shares::new(lib::columns::Seed::new(), interp.limits.held_bytes);
            for t in self.held.take_parts() {
                shares.push(interp, &t, &self.keys)?;
            }
            self.shares = Some(shares);
        }
        Ok(())
    }

    /// What the step makes of the rows: a row for each key, by first appearance.
    fn finish(self, cx: &mut Cx<'_>, step: &Step, out: Out<'_>) -> Run<()> {
        let Some(shares) = self.shares else {
            return held(cx, step, self.held, out);
        };
        let mut runs = Vec::new();
        for shelf in shares.finish(cx.interp)? {
            let (t, numbers) = unnumbered(&shelf.whole(cx.interp)?)?;
            let first = cx.at(step.stage, |i| Firsts::of(self.keys.clone()).of_piece(i, &t))?;
            let (Some(first), Some(made)) = (first, step.whole(cx, t)?) else {
                return raised(cx);
            };
            let (first, _) = first.ok_or(Halt::Back)?;
            if first.len() != made.rows.len() {
                return Err(Halt::Back);
            }
            let of = first
                .iter()
                .map(|r| numbers.get(*r).copied().flatten().unwrap_or(AFTER));
            let made = numbered(&made, of)?;
            runs.push(shelved(cx, &made)?);
        }
        merged_by_number(cx, step.stage, runs, out)
    }
}

/// A shelf that has the rows of `t`.
fn shelved(cx: &mut Cx<'_>, t: &Table) -> Run<Shelf> {
    let mut shelf = Shelf::new(t, cx.interp.limits.held_bytes);
    shelf.push(cx.interp, t)?;
    shelf.flush(cx.interp)?;
    Ok(shelf)
}

/// A share of the rows raised an error: that of the whole table may be another's, of a row before it. The
/// evaluator says which when it can hold them.
fn raised(cx: &Cx<'_>) -> Run<()> {
    // (tables that were dealt have thousands of times this in tests, and no limit when nothing counts the memory)
    if cfg!(test) || bicraft_mem::limit().is_none() {
        return Err(Halt::Back);
    }
    debug_assert!(cx.failed.is_some());
    Ok(())
}

/// `Table.Pivot`: a row for each value of the columns that are not pivoted.
fn pivot(cx: &mut Cx<'_>, step: &Step, of: &mut Node, out: Out<'_>) -> Run<()> {
    let mut rows: Option<Keyed> = None;
    of.run(cx, &mut |cx, t| {
        if !cx.runs(step.stage) {
            return Ok(());
        }
        let rows = rows.get_or_insert_with(|| {
            let pivoted = |c: &str| {
                let is = |a: &Value| matches!(a, Value::Text(n) if **n == *c);
                is(arg(step, 1)) || is(arg(step, 2))
            };
            let kept = (0..).zip(&t.columns).filter(|(_, c)| !pivoted(&c.name));
            Keyed::new(kept.map(|(i, _)| i).collect())
        });
        rows.push(cx.interp, &t)
    })?;
    match rows {
        Some(rows) => rows.finish(cx, step, out),
        None => Ok(()),
    }
}

// (totals and keys are held once, where rows are sorted, dealt or grouped beside themselves: twice as many bytes)

/// How `Table.Group` groups the rows that come.
enum Grouping {
    /// Totals kept a group; the rows of groups met once they were as many as may be held, dealt by key.
    Totals(Box<Totals>, Option<Shares>),
    /// The columns its functions read, when they do not read all, held.
    Held(Option<Vec<usize>>, Keyed),
    /// `GroupKind.Local`: the columns its functions read too, and the rows of the last run.
    Runs(Option<Vec<usize>>, Vec<usize>, Held),
    /// Only the evaluator tells the groups.
    Whole(Held),
}

impl Grouping {
    fn of(cx: &Cx<'_>, step: &Step, called: &[Value], t: &Table) -> Self {
        if let Some(totals) = Totals::of(cx.interp, t, called) {
            return Self::Totals(Box::new(totals), None);
        }
        let read = lib::totals::columns_read(cx.interp, t, called);
        let keys = |names: &dyn Fn(&str) -> Option<usize>| -> Option<Vec<usize>> {
            lib::names(arg(step, 0)).ok()?.iter().map(|n| names(n)).collect()
        };
        let place = |n: &str| {
            let at = t.index(n)?;
            match &read {
                Some(read) => read.iter().position(|c| *c == at),
                None => Some(at),
            }
        };
        let local = matches!(arg(step, 2), Value::Number(n) if n.f() == 0.0);
        match keys(&place).filter(|k| arg(step, 3).is_null() && !k.is_empty()) {
            Some(keys) if local => Self::Runs(read, keys, Held::default()),
            Some(keys) if !local => Self::Held(read, Keyed::new(keys)),
            _ => Self::Whole(Held::default()),
        }
    }

    fn add(&mut self, cx: &mut Cx<'_>, step: &Step, t: Rc<Table>, out: Out<'_>) -> Run<()> {
        match self {
            Self::Totals(totals, shares) => {
                let others = match cx.at(step.stage, |i| totals.add(i, &t))? {
                    Some(Added::But(others)) => others,
                    Some(Added::Not) => return Err(Halt::Back),
                    None => return Ok(()),
                };
                if let Some(shares) = shares {
                    let t = lib::table::sub_table(&t, &others);
                    return shares.push(cx.interp, &t, totals.keys());
                }
                if totals.bytes() / 2 >= cx.interp.limits.held_bytes {
                    totals.freeze();
                    let by = lib::columns::Seed::new();
                    *shares = Some(Shares::new(by, cx.interp.limits.held_bytes));
                }
                Ok(())
            }
            Self::Held(Some(places), rows) => rows.push(cx.interp, &narrowed(&t, places)?),
            Self::Held(None, rows) => rows.push(cx.interp, &t),
            Self::Runs(read, keys, rows) => {
                match read {
                    Some(places) => rows.push(cx.interp, &narrowed(&t, places)?)?,
                    None => rows.push(cx.interp, &t)?,
                }
                let Some(all) = std::mem::take(rows).table()? else {
                    return Ok(());
                };
                let from = match all.rows.is_empty() {
                    true => 0,
                    false => lib::columns::last_run(cx.interp, &all, keys).ok_or(Halt::Back)?,
                };
                rows.push(cx.interp, &part(&all, from..all.rows.len()))?;
                match from {
                    0 => Ok(()),
                    _ => given(cx, step, part(&all, 0..from), out),
                }
            }
            Self::Whole(rows) => rows.push(cx.interp, &t),
        }
    }
}

/// `Table.Group`.
pub(super) fn group(cx: &mut Cx<'_>, step: &Step, of: &mut Node, out: Out<'_>) -> Run<()> {
    if let Node::Base { .. } = of {
        return match of.made(cx)? {
            Some(t) => given(cx, step, t, out),
            None => Ok(()),
        };
    }
    let mut called = vec![Value::Null];
    called.extend(step.args.iter().cloned());
    let mut groups: Option<Grouping> = None;
    of.run(cx, &mut |cx, t| {
        if !cx.runs(step.stage) {
            return Ok(());
        }
        let groups = groups.get_or_insert_with(|| Grouping::of(cx, step, &called, &t));
        groups.add(cx, step, t, out)
    })?;
    match groups {
        None => Ok(()),
        Some(Grouping::Whole(rows) | Grouping::Runs(.., rows)) => held(cx, step, rows, out),
        Some(Grouping::Held(_, rows)) => rows.finish(cx, step, out),
        Some(Grouping::Totals(totals, shares)) => {
            match cx.at(step.stage, |i| totals.finish(i))? {
                Some((v, _)) => out(cx, table(v)?)?,
                None => return Ok(()),
            }
            let Some(shares) = shares else { return Ok(()) };
            let mut runs = Vec::new();
            for shelf in shares.finish(cx.interp)? {
                let (mut totals, mut numbers) = (None, Vec::new());
                for b in 0..shelf.blocks() {
                    let (t, more) = unnumbered(&shelf.read(cx.interp, b)?)?;
                    numbers.extend(more);
                    if totals.is_none() {
                        totals = Some(Totals::of(cx.interp, &t, &called).ok_or(Halt::Back)?);
                    }
                    let Some(totals) = &mut totals else { continue };
                    match cx.at(step.stage, |i| totals.add(i, &t))? {
                        Some(Added::But(_)) => {}
                        Some(Added::Not) => return Err(Halt::Back),
                        None => return raised(cx),
                    }
                }
                let Some(totals) = totals else { continue };
                let Some((v, firsts)) = cx.at(step.stage, |i| totals.finish(i))? else {
                    return raised(cx);
                };
                let of = |r: &u64| numbers.get(usize::try_from(*r).ok()?).copied().flatten();
                let made = numbered(&*table(v)?, firsts.iter().map(|r| of(r).unwrap_or(AFTER)))?;
                runs.push(shelved(cx, &made)?);
            }
            merged_by_number(cx, step.stage, runs, out)
        }
    }
}

/// `Table.Distinct`: the keys met are held, and the rows given leave as they come; once the keys are as many as may be
/// held, the rows of others are dealt by key.
pub(super) fn distinct(cx: &mut Cx<'_>, step: &Step, of: &mut Node, out: Out<'_>) -> Run<()> {
    let mut firsts: Option<Option<Firsts>> = None;
    let mut shares: Option<Shares> = None;
    let mut rows = Held::default();
    of.run(cx, &mut |cx, t| {
        if !cx.runs(step.stage) {
            return Ok(());
        }
        let on = || lib::table::distinct_on(&t, arg(step, 0)).map(Firsts::of);
        let Some(firsts) = firsts.get_or_insert_with(on) else {
            return rows.push(cx.interp, &t);
        };
        let (new, others) = match cx.at(step.stage, |i| firsts.of_piece(i, &t))? {
            Some(told) => told.ok_or(Halt::Back)?,
            None => return Ok(()),
        };
        if let Some(shares) = &mut shares {
            let others = lib::table::sub_table(&t, &others);
            return shares.push(cx.interp, &others, firsts.keys());
        }
        if firsts.bytes() / 2 >= cx.interp.limits.held_bytes {
            firsts.freeze();
            shares = Some(Shares::new(
                lib::columns::Seed::new(),
                cx.interp.limits.held_bytes,
            ));
        }
        out(cx, Rc::new(lib::table::sub_table(&t, &new)))
    })?;
    let (Some(shares), Some(Some(firsts))) = (shares, firsts) else {
        return held(cx, step, rows, out);
    };
    let keys = firsts.keys().to_vec();
    drop(firsts);
    let mut runs = Vec::new();
    for shelf in shares.finish(cx.interp)? {
        let mut firsts = Firsts::of(keys.clone());
        let mut run = Shelf::new(shelf.columns(), cx.interp.limits.held_bytes);
        for b in 0..shelf.blocks() {
            let t = shelf.read(cx.interp, b)?;
            let Some(told) = cx.at(step.stage, |i| firsts.of_piece(i, &t))? else {
                return Ok(());
            };
            let (new, _) = told.ok_or(Halt::Back)?;
            run.push(cx.interp, &lib::table::sub_table(&t, &new))?;
        }
        run.flush(cx.interp)?;
        runs.push(run);
    }
    merged_by_number(cx, step.stage, runs, out)
}

/// Hands the pieces of a table, one after the other, to what is given.
type Feed<'f> = &'f mut dyn FnMut(&mut Cx<'_>, Out<'_>) -> Run<()>;

/// The right table of a merge.
enum Right {
    Whole(Option<Rc<Table>>),
    /// Dealt by its key, by the seed the left one is to be dealt by too.
    Dealt(Vec<Shelf>, lib::columns::Seed),
}

/// Takes the rows of the right table of a merge.
struct Taking {
    rows: Option<Keyed>,
    by: lib::columns::Seed,
}

impl Taking {
    /// Takes the rows of the piece `t`, the columns `read` alone.
    fn push(&mut self, cx: &mut Cx<'_>, by: &Joining, t: &Rc<Table>, read: Option<&[Rc<str>]>) -> Run<()> {
        let t = match read.and_then(|names| columns_named(t, names)) {
            Some(places) => &narrowed(t, &places)?,
            None => t,
        };
        let rows = match &mut self.rows {
            Some(rows) => rows,
            None => {
                // (a key that is not there is the merge's to say)
                let keys = lib::table::key_cols(t, by.keys(true)).unwrap_or_default();
                self.rows.insert(Keyed::new(keys))
            }
        };
        if !by.shares() || rows.keys.is_empty() {
            return rows.held.push(cx.interp, t);
        }
        if let Some(shares) = &mut rows.shares {
            return shares.push(cx.interp, t, &rows.keys);
        }
        rows.held.push(cx.interp, t)?;
        if rows.held.is_much(cx.interp) {
            let mut shares = Shares::new(self.by, cx.interp.limits.held_bytes);
            for t in rows.held.take_parts() {
                shares.push(cx.interp, &t, &rows.keys)?;
            }
            rows.shares = Some(shares);
        }
        Ok(())
    }

    fn finish(self, cx: &Cx<'_>) -> Run<Right> {
        let Some(rows) = self.rows else {
            return Ok(Right::Whole(None));
        };
        Ok(match rows.shares {
            Some(shares) => Right::Dealt(shares.finish(cx.interp)?, self.by),
            None => Right::Whole(rows.held.table()?),
        })
    }
}

impl Joining {
    /// Whether the merge may be made a share of the keys at a time: its rows can be set aside.
    fn shares(&self) -> bool {
        !self.nested || self.then.is_some()
    }

    /// Whether rows of the right table alone come after the others.
    fn after(&self) -> bool {
        matches!(self.kind, 2 | 3 | 5 | 7)
    }

    /// `made` as the step that takes the place of the column of tables leaves it.
    fn done(&self, cx: &mut Cx<'_>, made: Rc<Table>, out: Out<'_>) -> Run<()> {
        match &self.then {
            Some(then) => given(cx, then, made, out),
            None => out(cx, made),
        }
    }

    /// The merge of the pieces of a left table with the whole right one. `numbers`: those of the right rows, when
    /// the rows are numbered: the left ones by a column of theirs, the right ones that none matches as told here.
    fn over(
        &self,
        cx: &mut Cx<'_>,
        left: Feed<'_>,
        right: &Rc<Table>,
        numbers: Option<&[Option<u64>]>,
        out: Out<'_>,
    ) -> Run<()> {
        let mut seen: Vec<bool> = Vec::new();
        let mut empty = None;
        let after = self.after();
        left(cx, &mut |cx, t| {
            if !cx.runs(self.stage) {
                return Ok(());
            }
            if after && empty.is_none() {
                empty = Some(part(&t, 0..0));
            }
            // what the kind keeps of the left rows
            let kind = match self.kind {
                2 | 5 | 7 => 0,
                3 => 1,
                kind => kind,
            };
            let Some(made) = cx.call(self.stage, &self.f, self.called(t, Rc::clone(right), kind))? else {
                return Ok(());
            };
            if after {
                let cols = made.rows.cols(made.columns.len());
                let hits = cols.and_then(|c| c.last()?.nested()).ok_or(Halt::Back)?;
                for &g in hits.group.iter().filter(|g| **g != NONE) {
                    let g = g as usize;
                    if seen.len() <= g {
                        seen.resize(g.saturating_add(1), false);
                    }
                    if let Some(s) = seen.get_mut(g) {
                        *s = true;
                    }
                }
                if matches!(self.kind, 5 | 7) {
                    // none of these rows is given, but the columns are
                    return self.done(cx, part(&made, 0..0), out);
                }
            }
            self.done(cx, made, out)
        })?;
        let Some(empty) = empty else { return Ok(()) };
        // every right row by key, then those whose key a left row had, or none
        let Some(all) = cx.call(self.stage, &self.f, self.called(empty, Rc::clone(right), 3))? else {
            return Ok(());
        };
        let had = |g: &usize| seen.get(*g).copied().unwrap_or(false) == (self.kind == 7);
        let rows: Vec<usize> = (0..all.rows.len()).filter(had).collect();
        let mut made = lib::table::sub_table(&all, &rows);
        if let Some(numbers) = numbers {
            // where each key begins in the right table
            let mut cols = made.rows.cols(made.columns.len()).ok_or(Halt::Back)?.to_vec();
            let hits = cols.last().and_then(|c| c.nested()).ok_or(Halt::Back)?;
            let first = |row: usize| {
                let first = hits.hits(row).first().map_or(usize::MAX, |r| *r as usize);
                let number = numbers.get(first).copied().flatten().unwrap_or(0);
                AFTER.saturating_add(number)
            };
            let given = Rc::new(Col::Cells(whole_numbers((0..rows.len()).map(first))));
            // (the last column of the left table, before that of the tables)
            let at = cols.len().checked_sub(2).ok_or(Halt::Back)?;
            *cols.get_mut(at).ok_or(Halt::Back)? = given;
            made.rows = Rows::of_cols(rows.len(), cols);
        }
        self.done(cx, Rc::new(made), out)
    }

    /// The merge of two tables, the right one held or dealt by its key.
    fn both(&self, cx: &mut Cx<'_>, left: Feed<'_>, right: Right, out: Out<'_>) -> Run<()> {
        let by = lib::columns::Seed::new();
        let hold = cx.interp.limits.held_bytes;
        let left_keys = |t: &Table| lib::table::key_cols(t, self.keys(false)).map_err(|_| Halt::Back);
        let mut shares = None;
        let (shelves, any) = match right {
            Right::Whole(Some(right)) if self.nested || !self.after() => {
                return self.over(cx, left, &right, None, out);
            }
            Right::Dealt(shelves, by) => {
                shares = Some(Shares::new(by, hold));
                let mut any = false;
                left(cx, &mut |cx, t| {
                    let Some(shares) = shares.as_mut().filter(|_| cx.runs(self.stage)) else {
                        return Ok(());
                    };
                    any = true;
                    shares.push(cx.interp, &t, &left_keys(&t)?)
                })?;
                (shelves, any)
            }
            // the kinds whose rows are those of both tables: the right one is dealt too when the left one has to be
            Right::Whole(right) => {
                let mut rows = Held::default();
                left(cx, &mut |cx, t| {
                    if !cx.runs(self.stage) {
                        return Ok(());
                    }
                    if let Some(shares) = &mut shares {
                        return shares.push(cx.interp, &t, &left_keys(&t)?);
                    }
                    rows.push(cx.interp, &t)?;
                    if rows.is_much(cx.interp) && right.is_some() {
                        let mut dealt = Shares::new(by, hold);
                        for t in rows.take_parts() {
                            dealt.push(cx.interp, &t, &left_keys(&t)?)?;
                        }
                        shares = Some(dealt);
                    }
                    Ok(())
                })?;
                let Some(right) = right else { return Ok(()) };
                if shares.is_none() {
                    let Some(left) = rows.table()? else { return Ok(()) };
                    return match cx.call(self.stage, &self.f, self.called(left, right, self.kind))? {
                        Some(t) => out(cx, t),
                        None => Ok(()),
                    };
                }
                let keys = lib::table::key_cols(&right, self.keys(true)).map_err(|_| Halt::Back)?;
                let mut dealt = Shares::new(by, hold);
                dealt.push(cx.interp, &right, &keys)?;
                (dealt.finish(cx.interp)?, true)
            }
        };
        let Some(shares) = shares.filter(|_| any && cx.runs(self.stage)) else {
            return Ok(());
        };
        let lefts = shares.finish(cx.interp)?;
        let mut runs = Vec::new();
        for (left, right) in lefts.into_iter().zip(shelves) {
            // the index of the right rows is another's from here on
            if let Some(kept) = &cx.interp.indexed {
                kept.borrow_mut().clear();
            }
            let right = right.whole(cx.interp)?;
            let mut run: Option<Shelf> = None;
            let mut take = |cx: &mut Cx<'_>, t: Rc<Table>| {
                let hold = cx.interp.limits.held_bytes;
                run.get_or_insert_with(|| Shelf::new(&t, hold))
                    .push(cx.interp, &t)
            };
            let failed = cx.failed.is_some();
            if self.nested || !self.after() {
                let (plain, numbers) = unnumbered(&right)?;
                let mut feed = |cx: &mut Cx<'_>, out: Out<'_>| -> Run<()> {
                    if left.blocks() == 0 {
                        return out(cx, Rc::clone(left.columns()));
                    }
                    for b in 0..left.blocks() {
                        let t = left.read(cx.interp, b)?;
                        out(cx, t)?;
                    }
                    Ok(())
                };
                self.over(cx, &mut feed, &plain, Some(&numbers), &mut |cx, t| {
                    let (t, numbers) = unnumbered(&t)?;
                    take(cx, numbered(&t, numbers.into_iter().map(|n| n.unwrap_or(AFTER)))?)
                })?;
            } else {
                self.sides(cx, left.whole(cx.interp)?, &right, &mut take)?;
            }
            if cx.failed.is_some() && !failed {
                return raised(cx);
            }
            if let Some(mut run) = run {
                run.flush(cx.interp)?;
                runs.push(run);
            }
        }
        if let Some(kept) = &cx.interp.indexed {
            kept.borrow_mut().clear();
        }
        merged_by_number(cx, self.stage, runs, out)
    }

    /// `Table.Join` of the kinds that give the right rows without a match, of two tables with their numbers.
    fn sides(&self, cx: &mut Cx<'_>, left: Rc<Table>, right: &Rc<Table>, out: Out<'_>) -> Run<()> {
        // (the numbers of the right rows are a column of another name)
        let mut named = Table::clone(right);
        if let Some(c) = named.columns.last_mut() {
            c.name = "\u{1}right row".into();
        }
        let at = |t: &Table| t.columns.len().saturating_sub(1);
        let (of_left, of_right) = (at(&left), at(right));
        let Some(t) = cx.call(self.stage, &self.f, self.called(left, Rc::new(named), self.kind))? else {
            return Ok(());
        };
        // the kinds that keep one side give its columns alone
        let (first, second) = match self.kind {
            5 | 7 => (None, of_right),
            _ => (Some(of_left), of_left.saturating_add(of_right).saturating_add(1)),
        };
        let cols = t.rows.cols(t.columns.len()).ok_or(Halt::Back)?;
        let cells = |c: Option<usize>| cols.get(c?)?.cells();
        let (ls, rs) = (cells(first), cells(Some(second)).ok_or(Halt::Back)?);
        let number = |row: usize| -> u64 {
            let of = |v: Option<f64>| v.map(|n| n as u64);
            let left = ls.as_ref().and_then(|c| of(c.view().cell(row)?.double()));
            left.unwrap_or_else(|| {
                let right = of(rs.view().cell(row).and_then(|c| c.double()));
                AFTER.saturating_add(right.unwrap_or(0))
            })
        };
        let numbers: Vec<u64> = (0..t.rows.len()).map(number).collect();
        let kept: Vec<usize> = (0..t.columns.len())
            .filter(|c| Some(*c) != first && *c != second)
            .collect();
        out(cx, numbered(&*narrowed(&t, &kept)?, numbers.into_iter())?)
    }
}

/// A merge, the right table dealt by its key when it is more than may be held.
pub(super) fn join(join: &mut super::Join, cx: &mut Cx<'_>, out: Out<'_>) -> Run<()> {
    let by = &join.by;
    let mut read: Option<Vec<Rc<str>>> = join.read.clone();
    if let Some(read) = &mut read {
        read.extend(lib::names(by.keys(true)).unwrap_or_default());
    }
    let mut taking = Taking {
        rows: None,
        by: lib::columns::Seed::new(),
    };
    // the first table is held when it is much the smaller, with the rows of the other it matches
    let small = match (join.left.size(), join.right.size()) {
        (Some(l), Some(r)) => r >= super::MIN_BYTES && l.saturating_mul(super::MUCH_LARGER) <= r,
        _ => false,
    };
    if small && matches!(by.kind, 0 | 1 | 4 | 6) {
        let left = join.left.hold(cx, by.stage, None)?;
        join.right.run(cx, &mut |cx, t| {
            let Some(left) = left.as_ref().filter(|_| cx.runs(by.stage)) else {
                return Ok(());
            };
            let keys = (
                lib::table::key_cols(left, by.keys(false)),
                lib::table::key_cols(&t, by.keys(true)),
            );
            let (Ok(lk), Ok(rk)) = keys else {
                return Err(Halt::Back);
            };
            if lk.len() != rk.len() {
                return Err(Halt::Back);
            }
            let rows = lib::columns::rows_matched(cx.interp, &t, &rk, left, &lk).ok_or(Halt::Back)?;
            let rows: Vec<usize> = rows.into_iter().map(|r| r as usize).collect();
            let t = Rc::new(lib::table::sub_table(&t, &rows));
            taking.push(cx, by, &t, read.as_deref())
        })?;
        let Some(left) = left else { return Ok(()) };
        let right = taking.finish(cx)?;
        if matches!(right, Right::Whole(None)) {
            return Ok(());
        }
        return by.both(cx, &mut |cx, out| out(cx, Rc::clone(&left)), right, out);
    }
    if let Node::Base { .. } = join.right {
        let right = Right::Whole(join.right.made(cx)?);
        return by.both(cx, &mut |cx, out| join.left.run(cx, out), right, out);
    }
    join.right.run(cx, &mut |cx, t| match cx.runs(by.stage) {
        true => taking.push(cx, by, &t, read.as_deref()),
        false => Ok(()),
    })?;
    let right = taking.finish(cx)?;
    by.both(cx, &mut |cx, out| join.left.run(cx, out), right, out)
}
