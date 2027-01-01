//! Rows a step of a query in pieces sets aside in a temporary file, and reads back a block at a time (G50;
//! docs/formats/data-sources.md, *Rows set aside on the disk*).
//!
//! Role: store table row (streaming)
//!
//! A [`Shelf`] has the rows of one table, in blocks written as their cells are held
//! ([`crate::m::cols::bytes`]). [`Held`] keeps rows in memory up to what a step may hold, then puts them on a shelf;
//! [`Shares`] deals them among shelves by the hash of their key, each with its number; [`merged`] gives back the rows
//! of shelves that are each in order, in the order of all.

use std::rc::Rc;
use std::sync::Arc;

use bicraft_env::aside::{FileBytes, SetAside, spill_dir};
use bicraft_scan::pool;

use super::{Cx, Halt, Interp, Out, Run, lib, narrowed, part, same_columns};
use crate::Error;
use crate::m::cols::bytes::whole_numbers;
use crate::m::cols::{Cells, Col, Flat, Rows, own, ready, stack};
use crate::m::value::{Column, Flow, Kind, MType, Res, Table};

/// The shelves the rows of a table are dealt among by their key: each is then worked on alone, in memory.
const SHARES: usize = if cfg!(test) { 3 } else { 64 };
/// The fewest bytes of a block, whatever a step may hold.
const LEAST_BLOCK: usize = if cfg!(test) { 400 } else { 256 << 10 };
/// Rows given on at a time.
const GIVEN: usize = if cfg!(test) { 23 } else { 1 << 20 };
/// The column added to rows on a shelf that says where they were in their table. (No column of a file is named so:
/// one that is gives the query back to the evaluator, which refuses two columns of a name.)
const NUMBER: &str = "\u{1}row";

fn failed(e: &std::io::Error) -> Halt {
    Halt::Fail(Error::LimitExceeded(format!(
        "the rows a step of the query set aside in a temporary file could not be read back: {e}"
    )))
}

/// The error `e` of the evaluator's own checks.
fn stopped(e: Flow) -> Halt {
    match e {
        Flow::Fatal(e) => Halt::Fail(e),
        Flow::Err(_) => Halt::Back,
    }
}

struct Block {
    rows: usize,
    /// Its columns' bytes one after the other, and where each ends.
    bytes: FileBytes,
    ends: Vec<usize>,
    /// The values of each column that no cell holds.
    odd: Vec<Cells>,
}

#[cfg(test)]
thread_local! {
    /// The blocks this thread wrote.
    pub(in crate::m) static WRITTEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// See the module.
pub(in crate::m) struct Shelf {
    aside: SetAside,
    /// Its columns, without a row.
    columns: Rc<Table>,
    /// The bytes of a block, about.
    block: usize,
    waiting: Vec<Rows>,
    waiting_bytes: usize,
    blocks: Vec<Block>,
    rows: usize,
    /// The bytes its rows take in memory.
    bytes: usize,
}

impl Shelf {
    /// One for tables of the columns of `like`, of a step that may hold `hold` bytes.
    pub(in crate::m) fn new(like: &Table, hold: usize) -> Self {
        Self {
            aside: SetAside::new(spill_dir(), 0),
            columns: part(like, 0..0),
            block: (hold / 128).max(LEAST_BLOCK),
            waiting: Vec::new(),
            waiting_bytes: 0,
            blocks: Vec::new(),
            rows: 0,
            bytes: 0,
        }
    }

    pub(super) fn columns(&self) -> &Rc<Table> {
        &self.columns
    }

    pub(in crate::m) fn blocks(&self) -> usize {
        self.blocks.len()
    }

    /// Puts the rows of `t` after the others.
    pub(in crate::m) fn push(&mut self, interp: &Interp, t: &Table) -> Run<()> {
        if !same_columns(&self.columns.columns, &t.columns) {
            return Err(Halt::Back);
        }
        if t.rows.is_empty() {
            return Ok(());
        }
        let rows = own(&t.rows, t.columns.len()).ok_or(Halt::Back)?;
        self.rows = self.rows.saturating_add(rows.len());
        let bytes = rows.held_bytes();
        self.bytes = self.bytes.saturating_add(bytes);
        self.waiting_bytes = self.waiting_bytes.saturating_add(bytes);
        self.waiting.push(rows);
        match self.waiting_bytes >= self.block {
            true => self.flush(interp),
            false => Ok(()),
        }
    }

    /// Writes the rows that wait: to call once the last ones are there.
    pub(in crate::m) fn flush(&mut self, interp: &Interp) -> Run<()> {
        let width = self.columns.columns.len();
        let mut waiting = std::mem::take(&mut self.waiting);
        let bytes = std::mem::take(&mut self.waiting_bytes);
        let rows = match waiting.len() {
            0 => return Ok(()),
            1 => waiting.pop().unwrap_or_default(),
            _ => stack(waiting, width).ok_or(Halt::Back)?,
        };
        let blocks = (bytes / self.block.max(1)).max(1);
        let each = rows.len().div_ceil(blocks).max(1);
        for from in (0..rows.len()).step_by(each) {
            interp.check_stop().map_err(stopped)?;
            let some = rows.range(from..from.saturating_add(each));
            self.write(&some, width)?;
        }
        // (a disk that takes no more leaves them in memory)
        let held = self.blocks.iter().map(|b| b.bytes.held());
        interp
            .check_room(held.fold(0, usize::saturating_add) / 4)
            .map_err(stopped)
    }

    fn write(&mut self, rows: &Rows, width: usize) -> Run<()> {
        let cols = rows.cols(width).ok_or(Halt::Back)?;
        ready(cols.iter());
        let cells: Vec<_> = cols
            .iter()
            .map(|c| c.cells())
            .collect::<Option<_>>()
            .ok_or(Halt::Back)?;
        let flats: Vec<&Arc<Flat>> = cells.iter().map(|c| c.flat()).collect();
        let one = |i: usize| flats.get(i).map(|f| f.to_bytes()).unwrap_or_default();
        let made = pool::map(flats.len(), one).unwrap_or_else(|| (0..flats.len()).map(one).collect());
        let mut bytes = Vec::with_capacity(made.iter().map(Vec::len).fold(0, usize::saturating_add));
        let mut ends = Vec::with_capacity(width);
        for b in made {
            bytes.extend_from_slice(&b);
            ends.push(bytes.len());
        }
        #[cfg(test)]
        WRITTEN.with(|w| w.set(w.get().saturating_add(1)));
        self.blocks.push(Block {
            rows: rows.len(),
            bytes: self.aside.keep(bytes),
            ends,
            odd: cells.iter().map(|c| c.odd_alone()).collect(),
        });
        Ok(())
    }

    /// The rows of block `b`.
    pub(in crate::m) fn read(&self, interp: &Interp, b: usize) -> Run<Rc<Table>> {
        interp.check_stop().map_err(stopped)?;
        let block = self.blocks.get(b).ok_or(Halt::Back)?;
        let bytes = block.bytes.read().map_err(|e| failed(&e))?;
        let (ends, rows) = (&block.ends, block.rows);
        let one = |i: usize| {
            let from = match i.checked_sub(1) {
                Some(before) => *ends.get(before)?,
                None => 0,
            };
            Flat::from_bytes(bytes.get(from..*ends.get(i)?)?, rows)
        };
        let n = ends.len();
        let made = pool::map(n, one).unwrap_or_else(|| (0..n).map(one).collect());
        let mut cols = Vec::with_capacity(n);
        for (flat, odd) in made.into_iter().zip(&block.odd) {
            let flat = flat.ok_or_else(|| failed(&std::io::ErrorKind::InvalidData.into()))?;
            cols.push(Rc::new(Col::Cells(odd.with_flat(flat))));
        }
        let rows = Rows::of_cols(block.rows, cols);
        Ok(Rc::new(lib::table::with_rows(&self.columns, rows)))
    }

    /// All its rows in memory; its blocks are let go.
    pub(super) fn whole(self, interp: &Interp) -> Run<Rc<Table>> {
        let mut parts = Vec::with_capacity(self.blocks.len());
        for b in 0..self.blocks.len() {
            parts.push(self.read(interp, b)?.rows.clone());
        }
        let columns = Rc::clone(&self.columns);
        drop(self);
        let rows = match parts.len() {
            0 => return Ok(columns),
            1 => parts.pop().unwrap_or_default(),
            _ => stack(parts, columns.columns.len()).ok_or(Halt::Back)?,
        };
        Ok(Rc::new(lib::table::with_rows(&columns, rows)))
    }
}

/// Rows held until the last piece: in memory, or once they are more than a step may hold, on a shelf.
#[derive(Default)]
pub(super) struct Held {
    columns: Option<Rc<Table>>,
    parts: Vec<Rows>,
    bytes: usize,
    shelf: Option<Shelf>,
}

impl Held {
    /// Holds the rows of `t` in memory.
    pub(super) fn push(&mut self, interp: &Interp, t: &Rc<Table>) -> Run<()> {
        let first = self.columns.get_or_insert_with(|| part(t, 0..0));
        if !same_columns(&first.columns, &t.columns) {
            return Err(Halt::Back);
        }
        if t.rows.is_empty() {
            return Ok(());
        }
        let rows = own(&t.rows, t.columns.len()).ok_or(Halt::Back)?;
        self.bytes = self.bytes.saturating_add(rows.held_bytes());
        interp.check_room(self.bytes / 4).map_err(stopped)?;
        self.parts.push(rows);
        Ok(())
    }

    /// [`Self::push`], on a shelf when they are many.
    pub(super) fn push_aside(&mut self, interp: &Interp, t: &Rc<Table>) -> Run<()> {
        if let Some(shelf) = &mut self.shelf {
            return shelf.push(interp, t);
        }
        self.push(interp, t)?;
        if self.is_much(interp) {
            let mut shelf = Shelf::new(t, interp.limits.held_bytes);
            for t in self.take_parts() {
                shelf.push(interp, &t)?;
            }
            self.shelf = Some(shelf);
        }
        Ok(())
    }

    /// Whether they are more than a step may hold.
    pub(super) fn is_much(&self, interp: &Interp) -> bool {
        self.bytes >= interp.limits.held_bytes
    }

    /// The tables pushed, which are held no more.
    pub(super) fn take_parts(&mut self) -> Vec<Rc<Table>> {
        self.bytes = 0;
        let parts = std::mem::take(&mut self.parts);
        let Some(t) = &self.columns else { return Vec::new() };
        let table = |rows| Rc::new(lib::table::with_rows(t, rows));
        parts.into_iter().map(table).collect()
    }

    /// How many rows are in memory.
    pub(super) fn rows(&self) -> usize {
        self.parts.iter().map(Rows::len).fold(0, usize::saturating_add)
    }

    /// The first of the tables pushed, when at least `n` rows are held after it.
    pub(super) fn first_before(&mut self, n: usize) -> Option<Rc<Table>> {
        let first = self.parts.first()?.len();
        if self.rows().saturating_sub(first) < n {
            return None;
        }
        let rows = self.parts.remove(0);
        self.bytes = self.bytes.saturating_sub(rows.held_bytes());
        Some(Rc::new(lib::table::with_rows(self.columns.as_ref()?, rows)))
    }

    /// The shelf, when the rows went there.
    pub(super) fn into_shelf(mut self, interp: &Interp) -> Run<Result<Shelf, Self>> {
        match self.shelf.take() {
            Some(mut shelf) => {
                shelf.flush(interp)?;
                Ok(Ok(shelf))
            }
            None => Ok(Err(self)),
        }
    }

    /// The table of the rows held; `None` when no piece came: a step before failed.
    pub(super) fn table(self) -> Run<Option<Rc<Table>>> {
        let Some(t) = self.columns else { return Ok(None) };
        let mut parts = self.parts;
        let rows = match parts.len() {
            0 => t.rows.clone(),
            1 => parts.pop().unwrap_or_default(),
            _ => stack(parts, t.columns.len()).ok_or(Halt::Back)?,
        };
        Ok(Some(Rc::new(lib::table::with_rows(&t, rows))))
    }
}

/// `t` with the numbers `numbers` of its rows after its columns.
pub(super) fn numbered(t: &Table, numbers: impl Iterator<Item = u64>) -> Run<Rc<Table>> {
    let mut cols = t.rows.cols(t.columns.len()).ok_or(Halt::Back)?.to_vec();
    cols.push(Rc::new(Col::Cells(whole_numbers(numbers))));
    let mut columns = t.columns.clone();
    if t.index(NUMBER).is_some() {
        return Err(Halt::Back);
    }
    columns.push(Column {
        name: NUMBER.into(),
        ty: MType::prim(Kind::Number),
    });
    Ok(Rc::new(Table {
        columns,
        rows: Rows::of_cols(t.rows.len(), cols),
        keys: Vec::new(),
        partition: None,
        cube: None,
    }))
}

/// `t` without the numbers of its rows, and these; one that has none is past all the others.
pub(super) fn unnumbered(t: &Rc<Table>) -> Run<(Rc<Table>, Vec<Option<u64>>)> {
    let at = t.index(NUMBER).ok_or(Halt::Back)?;
    let places: Vec<usize> = (0..t.columns.len()).filter(|c| *c != at).collect();
    let cols = t.rows.cols(t.columns.len()).ok_or(Halt::Back)?;
    let cells = cols.get(at).and_then(|c| c.cells()).ok_or(Halt::Back)?;
    let view = cells.view();
    let number = |row| view.cell(row).and_then(|c| c.double()).map(|n| n as u64);
    let numbers = (0..t.rows.len()).map(number).collect();
    Ok((narrowed(t, &places)?, numbers))
}

/// The rows of a table dealt among shelves by their key, in their order on each.
pub(super) struct Shares {
    by: lib::columns::Seed,
    shelves: Vec<Shelf>,
    /// The rows dealt.
    rows: u64,
    hold: usize,
}

impl Shares {
    pub(super) fn new(by: lib::columns::Seed, hold: usize) -> Self {
        Self {
            by,
            shelves: Vec::new(),
            rows: 0,
            hold,
        }
    }

    /// Deals the rows of `t`, the next ones of the table.
    pub(super) fn push(&mut self, interp: &Interp, t: &Table, keys: &[usize]) -> Run<()> {
        let from = self.rows;
        self.rows = from.saturating_add(t.rows.len() as u64);
        self.push_numbered(interp, &*numbered(t, from..self.rows)?, keys)
    }

    /// Deals the rows of `t`, whose last column says their numbers.
    pub(super) fn push_numbered(&mut self, interp: &Interp, t: &Table, keys: &[usize]) -> Run<()> {
        if self.shelves.is_empty() {
            self.shelves = (0..SHARES).map(|_| Shelf::new(t, self.hold)).collect();
        }
        let shared = lib::columns::shared_out(interp, t, keys, &self.by, SHARES).ok_or(Halt::Back)?;
        for (shelf, rows) in self.shelves.iter_mut().zip(shared) {
            interp.check_stop().map_err(stopped)?;
            shelf.push(interp, &lib::table::sub_table(t, &rows))?;
        }
        Ok(())
    }

    /// The shelves, once every row is dealt.
    pub(super) fn finish(mut self, interp: &Interp) -> Run<Vec<Shelf>> {
        for shelf in &mut self.shelves {
            shelf.flush(interp)?;
        }
        Ok(self.shelves)
    }
}

/// The order of a table's rows by the numbers in their last column.
fn by_number(_: &mut Interp, t: &Table) -> Res<Vec<usize>> {
    let last = t.columns.len().saturating_sub(1);
    let cells = t.rows.cols(t.columns.len()).and_then(|c| c.get(last)?.cells());
    let mut order: Vec<usize> = (0..t.rows.len()).collect();
    if let Some(cells) = &cells {
        // (doubles that are no less than 0 are in the order of their bits)
        order.sort_by_key(|row| cells.view().bits(*row));
    }
    Ok(order)
}

/// [`merged`] of rows by their numbers, which they lose.
pub(super) fn merged_by_number(cx: &mut Cx<'_>, stage: usize, runs: Vec<Shelf>, out: Out<'_>) -> Run<()> {
    merged(cx, stage, runs, &mut by_number, &mut |cx, t| {
        out(cx, unnumbered(&t)?.0)
    })
}

/// The rows of one shelf not given yet.
struct Head {
    shelf: Shelf,
    /// The next block to read.
    next: usize,
    /// Those read.
    rows: Rc<Table>,
}

/// Hands the rows of `runs`, each in the order `order` gives, to `out` in the order of all, those equal by the run
/// they are of.
pub(super) fn merged(
    cx: &mut Cx<'_>,
    stage: usize,
    runs: Vec<Shelf>,
    order: &mut dyn FnMut(&mut Interp, &Table) -> Res<Vec<usize>>,
    out: Out<'_>,
) -> Run<()> {
    let columns = runs.first().map(|r| Rc::clone(&r.columns));
    let mut runs: Vec<Shelf> = runs.into_iter().filter(|r| r.rows > 0).collect();
    if let Some(columns) = columns.filter(|_| runs.is_empty()) {
        return out(cx, columns);
    }
    match in_turn(cx, stage, &runs, order)? {
        Some(true) => {}
        Some(false) => runs.reverse(),
        None => return interleaved(cx, stage, runs, order, out),
    }
    for run in runs {
        for b in 0..run.blocks() {
            out(cx, run.read(cx.interp, b)?)?;
        }
    }
    Ok(())
}

/// Whether the runs are in order one after the other, as they are or (`false`) the last one first.
fn in_turn(
    cx: &mut Cx<'_>,
    stage: usize,
    runs: &[Shelf],
    order: &mut dyn FnMut(&mut Interp, &Table) -> Res<Vec<usize>>,
) -> Run<Option<bool>> {
    let mut ends = Vec::with_capacity(runs.len());
    for run in runs {
        let first = part(&*run.read(cx.interp, 0)?, 0..1);
        let last = run.read(cx.interp, run.blocks().saturating_sub(1))?;
        ends.push((
            first,
            part(&last, last.rows.len().saturating_sub(1)..last.rows.len()),
        ));
    }
    let mut are = |forward: bool| -> Run<bool> {
        for pair in ends.windows(2) {
            let [(a_first, a_last), (b_first, b_last)] = pair else {
                continue;
            };
            // (rows that are equal stay in the order of their runs)
            let (one, two) = if forward {
                (a_last, b_first)
            } else {
                (a_first, b_last)
            };
            let both =
                stack(vec![one.rows.clone(), two.rows.clone()], one.columns.len()).ok_or(Halt::Back)?;
            let both = lib::table::with_rows(one, both);
            let first = cx
                .at(stage, |i| order(i, &both))?
                .and_then(|o| o.first().copied());
            if first != Some(usize::from(!forward)) {
                return Ok(false);
            }
        }
        Ok(true)
    };
    if are(true)? {
        return Ok(Some(true));
    }
    Ok(are(false)?.then_some(false))
}

fn interleaved(
    cx: &mut Cx<'_>,
    stage: usize,
    runs: Vec<Shelf>,
    order: &mut dyn FnMut(&mut Interp, &Table) -> Res<Vec<usize>>,
    out: Out<'_>,
) -> Run<()> {
    let share = cx.interp.limits.held_bytes.checked_div(runs.len()).unwrap_or(0);
    let head = |shelf: Shelf| Head {
        next: 0,
        rows: Rc::clone(&shelf.columns),
        shelf,
    };
    let mut heads: Vec<Head> = runs.into_iter().map(head).collect();
    while !heads.is_empty() {
        for h in &mut heads {
            h.fill(cx.interp, share)?;
        }
        heads.retain(|h| !h.rows.rows.is_empty());
        let Some(like) = heads.first().map(|h| Rc::clone(&h.rows)) else {
            break;
        };
        let lens: Vec<usize> = heads.iter().map(|h| h.rows.rows.len()).collect();
        let rows = stack(
            heads.iter().map(|h| h.rows.rows.clone()).collect(),
            like.columns.len(),
        );
        let all = lib::table::with_rows(&like, rows.ok_or(Halt::Back)?);
        let Some(sorted) = cx.at(stage, |i| order(i, &all))? else {
            return Ok(());
        };
        // the rows up to the last one read of a run that has others: those come after it
        let mut place = vec![0usize; all.rows.len()];
        for (at, row) in sorted.iter().enumerate() {
            *place.get_mut(*row).ok_or(Halt::Back)? = at;
        }
        let (mut end, mut most) = (0usize, sorted.len());
        for (h, len) in heads.iter().zip(&lens) {
            end = end.saturating_add(*len);
            if h.next < h.shelf.blocks() {
                let last = place.get(end.saturating_sub(1)).copied().unwrap_or(0);
                most = most.min(last.saturating_add(1));
            }
        }
        let given = sorted.get(..most).unwrap_or_default();
        for rows in given.chunks(GIVEN) {
            out(cx, Rc::new(lib::table::sub_table(&all, rows)))?;
        }
        let (mut from, mut rest) = (0usize, 0usize);
        for (h, len) in heads.iter_mut().zip(&lens) {
            // (a run is in order: the rows given are its first ones)
            let of = place.get(from..from.saturating_add(*len)).unwrap_or_default();
            let gone = of.partition_point(|at| *at < most);
            // (without the texts of the rows gone)
            let left = own(&h.rows.rows.range(gone..*len), like.columns.len()).ok_or(Halt::Back)?;
            h.rows = Rc::new(lib::table::with_rows(&h.rows, left));
            rest = rest.saturating_add(len.saturating_sub(gone));
            from = from.saturating_add(*len);
        }
        if rest >= all.rows.len() {
            // (an order that is not the same each time it is asked: never the rows of a run)
            return Err(Halt::Back);
        }
    }
    Ok(())
}

impl Head {
    /// Reads blocks until there are `share` bytes of rows, one at least, or no block is left.
    fn fill(&mut self, interp: &Interp, share: usize) -> Run<()> {
        let mut parts = Vec::new();
        let mut held = 0;
        if !self.rows.rows.is_empty() {
            held = self.rows.rows.held_bytes();
            parts.push(self.rows.rows.clone());
        }
        let before = self.next;
        while self.next < self.shelf.blocks() && held <= share / 2 {
            let read = self.shelf.read(interp, self.next)?;
            held = held.saturating_add(read.rows.held_bytes());
            parts.push(read.rows.clone());
            self.next = self.next.saturating_add(1);
        }
        if self.next > before {
            let rows = stack(parts, self.shelf.columns.columns.len()).ok_or(Halt::Back)?;
            self.rows = Rc::new(lib::table::with_rows(&self.shelf.columns, rows));
        }
        Ok(())
    }
}
