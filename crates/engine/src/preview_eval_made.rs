//! Columns made of an expression of one other column (`docs/dev/storage-engine.md`, "Columns made of an
//! expression"): `SELECTCOLUMNS(Sales, "start", LEFT(Sales[Order], 2))`, `ADDCOLUMNS(…, "hour",
//! HOUR(Sales[At]))`. The expression has one answer for each different value of the column: it is computed once
//! for each of those the rows hold, by blocks on the worker pool ([`super::ofone`]), the answers are numbered as
//! the values of a loaded column are, and each row has a number instead of a value of its own. What groups,
//! filters or counts the rows reads the numbers.
//!
//! The values are taken in the order the rows first have them, so that of texts the store holds as one the
//! first row's is kept, as in a column written row by row.
//!
//! Role: create column (fast-path)

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use bicraft_dax::ast::Expr;
use bicraft_scan::pool;
use bicraft_vertipaq::system::TextStorage;
use bicraft_vertipaq::{CellValue, GrowingColumn, Rows as Grown, TextRows};

use super::super::store::{Codes, ColData, Values};
use super::super::{Fail, limit};
use super::ofone::{Item, OfOne};
use super::once::Bound;
use super::storage::blocks::stops;
use super::tuples::{Held, Numbers};
use super::{ColId, Engine, NONE, Scope, Tab, TabId, V, subset};
use crate::preview::bound;

/// Values a task computes.
const BLOCK: usize = limit(1 << 15, 16);

/// Fewest rows whose columns are made this way.
pub(super) const MIN_ROWS: usize = limit(4096, 4);

/// Values tried first: an expression left to the evaluator for half of them is left to it for all.
const TRIED: usize = limit(1 << 10, 16);

/// Whole numbers below this are numbered through a table.
const SMALL: usize = 1 << 16;

/// The column an expression reads in the rows of a table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Read {
    /// One of the table's own.
    Own(ColId),
    /// `RELATED`.
    Related(ColId),
    /// That at a place of a table of values, or among those added to rows.
    At(usize),
}

/// What the values of a block are, blanks aside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Num,
    Date,
    Text,
    /// Others, or several.
    Cells,
}

/// The values of a block, in turn.
struct Block {
    /// `None`: blanks alone so far, that many.
    kind: Option<Kind>,
    blanks: usize,
    texts: TextRows,
    /// Numbers, a blank being [`Numbers::BLANK`].
    nums: Vec<f64>,
    cells: Vec<CellValue>,
    /// The places of the values the evaluator is to be asked for (a blank stands there).
    asked: Vec<usize>,
}

impl Block {
    fn new() -> Block {
        Block {
            kind: None,
            blanks: 0,
            texts: TextRows::default(),
            nums: Vec::new(),
            cells: Vec::new(),
            asked: Vec::new(),
        }
    }

    fn len(&self) -> usize {
        match self.kind {
            None => self.blanks,
            Some(Kind::Num | Kind::Date) => self.nums.len(),
            Some(Kind::Text) => self.texts.len(),
            Some(Kind::Cells) => self.cells.len(),
        }
    }

    fn blank(&mut self) {
        match self.kind {
            None => self.blanks = self.blanks.saturating_add(1),
            Some(Kind::Num | Kind::Date) => self.nums.push(f64::from_bits(Numbers::BLANK)),
            Some(Kind::Text) => self.texts.push_blank(),
            Some(Kind::Cells) => self.cells.push(CellValue::Null),
        }
    }

    /// The next value; `false`: it cannot be held.
    #[inline]
    fn push(&mut self, v: Item<'_>) -> bool {
        match (v, self.kind) {
            (Item::Num(x), Some(Kind::Num)) | (Item::Date(x), Some(Kind::Date)) => {
                self.nums.push(x);
                x.to_bits() != Numbers::BLANK
            }
            (Item::Text(t), Some(Kind::Text)) => self.texts.push(&t),
            (Item::Blank, _) => {
                self.blank();
                true
            }
            (v, Some(Kind::Cells)) => {
                self.cells.push(v.cell());
                true
            }
            (v, None) => {
                let kind = match v {
                    Item::Num(_) => Kind::Num,
                    Item::Date(_) => Kind::Date,
                    Item::Text(_) => Kind::Text,
                    _ => Kind::Cells,
                };
                self.kind = Some(kind);
                for _ in 0..self.blanks {
                    self.blank_of(kind);
                }
                self.push(v)
            }
            (v, Some(_)) => {
                self.as_cells();
                self.cells.push(v.cell());
                true
            }
        }
    }

    /// The next value, as the evaluator gives it.
    fn push_given(&mut self, v: &V) -> bool {
        match Item::of_value(v) {
            Some(v) => self.push(v),
            // (an amount past what a column holds: refused where each row is read)
            None if matches!(v, V::Large(_)) => false,
            // (a whole number a double may not hold)
            None => {
                self.as_cells();
                self.cells.push(v.to_cell());
                true
            }
        }
    }

    fn as_cells(&mut self) {
        if self.kind != Some(Kind::Cells) {
            self.cells = self.to_cells();
            self.kind = Some(Kind::Cells);
        }
    }

    fn blank_of(&mut self, kind: Kind) {
        match kind {
            Kind::Num | Kind::Date => self.nums.push(f64::from_bits(Numbers::BLANK)),
            Kind::Text => self.texts.push_blank(),
            Kind::Cells => self.cells.push(CellValue::Null),
        }
    }

    /// Its values one by one.
    fn to_cells(&self) -> Vec<CellValue> {
        let number = |x: &f64| match self.kind {
            _ if x.to_bits() == Numbers::BLANK => CellValue::Null,
            Some(Kind::Date) => CellValue::DateTime(*x),
            _ => CellValue::Real(*x),
        };
        match self.kind {
            None => vec![CellValue::Null; self.blanks],
            Some(Kind::Num | Kind::Date) => self.nums.iter().map(number).collect(),
            Some(Kind::Text) => self.texts.to_vec(),
            Some(Kind::Cells) => self.cells.clone(),
        }
    }
}

/// The values the rows hold, each once in the order the rows first have them; of two columns, the pairs.
struct Met<'a> {
    columns: Vec<(&'a Values, Arc<Vec<u32>>)>,
    len: usize,
    /// The place of the value of each row, or of each code of the one column, and the first row of each;
    /// `None`: each row has its own, in turn.
    place: Option<(Place, Vec<u32>)>,
}

enum Place {
    /// Each code has the place before it: the rows have the codes from 1 on in turn (and no first row is told).
    Next,
    ByCode(Vec<u32>),
    ByRow(Vec<u32>),
}

/// The largest of `codes` when the rows have each code from 1 on before any larger one, and no blank: a column's
/// codes are given in the order of its rows.
fn in_turn(codes: &[u32]) -> Option<u32> {
    let blocks = codes.len().div_ceil(BLOCK);
    let block = |b: usize| codes.chunks(BLOCK).nth(b).unwrap_or(&[]);
    let largest = pool::map(blocks, |b| block(b).iter().copied().max().unwrap_or(0))?;
    // (the largest before each block)
    let mut before = Vec::with_capacity(blocks);
    let mut most = 0u32;
    for l in largest {
        before.push(most);
        most = most.max(l);
    }
    let odd = AtomicBool::new(false);
    let ran = pool::run(blocks, |b| {
        let mut most = before.get(b).copied().unwrap_or(0);
        let mut fits = !odd.load(Relaxed);
        for c in block(b) {
            fits &= *c != 0 && *c <= most.saturating_add(1);
            most = most.max(*c);
        }
        if !fits {
            odd.store(true, Relaxed);
        }
    });
    (ran && !odd.into_inner()).then_some(most)
}

impl Met<'_> {
    /// The values of the places `from..to` of the one column, doubles read together where codes that follow one another
    /// have them (a blank is [`Numbers::BLANK`]), and whether they are dates.
    fn doubles(&self, from: usize, to: usize) -> Option<(Vec<f64>, bool)> {
        let [(values, codes)] = self.columns.as_slice() else {
            return None;
        };
        let codes = codes.get(from..to)?;
        let first = *codes.first()? as usize;
        let follow = codes.iter().zip(first..).all(|(c, at)| *c as usize == at);
        if !follow {
            return None;
        }
        let mut out = vec![f64::from_bits(Numbers::BLANK); codes.len()];
        values.doubles(first, &mut out).map(|date| (out, date))
    }

    /// Gives `f` the value at the place `i` of the first column, then of the second.
    #[inline]
    fn with<R>(&self, i: usize, f: impl FnOnce(Option<Item<'_>>, Option<Item<'_>>) -> R) -> R {
        let code = |at: usize| {
            let (values, codes) = self.columns.get(at)?;
            Some((*values, codes.get(i).copied()? as usize))
        };
        match (code(0), code(1)) {
            (Some((values, c)), None) => read(values, c, |a| f(a, Some(Item::Blank))),
            (Some((values, c)), Some((others, d))) => read(values, c, |a| read(others, d, |b| f(a, b))),
            _ => f(None, None),
        }
    }
}

/// The values the `n` rows whose columns are `columns` hold. Two columns whose pairs may be nearly as many as the
/// rows are read row by row: numbering the pairs would cost more than computing some twice.
fn values_met(columns: &[(Arc<ColData>, Arc<Vec<u32>>)], n: usize) -> Met<'_> {
    let rows = |place| Met {
        columns: columns.iter().map(|(d, c)| (&d.values, Arc::clone(c))).collect(),
        len: n,
        place,
    };
    match columns {
        [(data, codes)] if !rising(codes) => {
            if let Some(most) = in_turn(codes) {
                return Met {
                    len: most as usize,
                    columns: vec![(&data.values, Arc::new((1..=most).collect()))],
                    place: Some((Place::Next, Vec::new())),
                };
            }
            let (met, first, place) = first_met(codes, data.values.len());
            Met {
                len: met.len(),
                columns: vec![(&data.values, Arc::new(met))],
                place: Some((Place::ByCode(place), first)),
            }
        }
        [(a, x), (b, y)] => {
            let (cards, width) = (a.values.len().checked_mul(b.values.len()), b.values.len());
            let Some(pairs) = cards.filter(|c| *c <= (n / 4).max(bound(SMALL, 1))) else {
                return rows(None);
            };
            let pair = |i: usize| {
                let (x, y) = (x.get(i).copied().unwrap_or(0), y.get(i).copied().unwrap_or(0));
                (x as usize).saturating_mul(width).saturating_add(y as usize) as u32
            };
            let of = pool::table(n, pair);
            let (met, first, place) = first_met(&of, pairs);
            let code = |of: &dyn Fn(u32) -> u32| Arc::new(met.iter().map(|p| of(*p)).collect::<Vec<u32>>());
            let width = width.max(1) as u32;
            Met {
                len: met.len(),
                columns: vec![
                    (&a.values, code(&|p| p / width)),
                    (&b.values, code(&|p| p % width)),
                ],
                place: Some((Place::ByRow(through(&of, &place)), first)),
            }
        }
        _ => rows(None),
    }
}

/// Gives `f` the value of `code`, a text where it is stored.
#[inline]
fn read<R>(values: &Values, code: usize, f: impl FnOnce(Option<Item<'_>>) -> R) -> R {
    match values.text_in_place(code) {
        Some(t) => f(Some(Item::stored(t))),
        None => values.with(code, |v| f(Item::of_cell(v))),
    }
}

/// Whether each of `codes` is larger than the one before it.
pub(super) fn rising(codes: &[u32]) -> bool {
    let falls = AtomicBool::new(false);
    let ran = pool::run(codes.len().div_ceil(BLOCK), |b| {
        let from = b.saturating_mul(BLOCK);
        // (one more: the first of the next block)
        let to = from.saturating_add(BLOCK).saturating_add(1).min(codes.len());
        if falls.load(Relaxed) {
            return;
        }
        let some = codes.get(from..to).unwrap_or(&[]);
        if !some.iter().zip(some.iter().skip(1)).all(|(a, b)| a < b) {
            falls.store(true, Relaxed);
        }
    });
    ran && !falls.into_inner()
}

/// The codes met in `codes`, all below `card`, in the order they are first met, each with its first place, and
/// the number of each code in that order ([`NONE`]: not met).
pub(super) fn first_met(codes: &[u32], card: usize) -> (Vec<u32>, Vec<u32>, Vec<u32>) {
    let mut place = vec![NONE; card];
    let (mut met, mut first) = (Vec::new(), Vec::new());
    // (few values: each block says those it has, the blocks one after the other)
    if card <= bound(SMALL, 1) && codes.len() > BLOCK.saturating_mul(2) {
        let found = pool::map(codes.len().div_ceil(BLOCK), |b| {
            let from = b.saturating_mul(BLOCK);
            let mut seen = vec![false; card];
            let mut out: Vec<(u32, u32)> = Vec::new();
            for (i, c) in (from..).zip(codes.iter().skip(from).take(BLOCK)) {
                if let Some(s) = seen.get_mut(*c as usize)
                    && !*s
                {
                    *s = true;
                    out.push((*c, u32::try_from(i).unwrap_or(NONE)));
                }
            }
            out
        });
        if let Some(found) = found {
            for (c, i) in found.into_iter().flatten() {
                if let Some(p) = place.get_mut(c as usize).filter(|p| **p == NONE) {
                    *p = met.len() as u32;
                    met.push(c);
                    first.push(i);
                }
            }
            return (met, first, place);
        }
    }
    for (i, c) in (0u32..).zip(codes) {
        if let Some(p) = place.get_mut(*c as usize)
            && *p == NONE
        {
            *p = met.len() as u32;
            met.push(*c);
            first.push(i);
        }
    }
    (met, first, place)
}

/// `to` of each of `codes` ([`NONE`] past its end).
pub(super) fn through(codes: &[u32], to: &[u32]) -> Vec<u32> {
    pool::filled(codes.len(), |from, out: &mut [u32]| {
        for (o, c) in out.iter_mut().zip(codes.iter().skip(from)) {
            *o = to.get(*c as usize).copied().unwrap_or(NONE);
        }
    })
}

/// The values of `of` for the first `n` values `met`, by blocks of [`BLOCK`], those of `blocks`; `given`: those the
/// evaluator gave, by place. `None`: a worker failed, or a value cannot be held.
fn computed(
    of: &OfOne,
    met: &Met<'_>,
    n: usize,
    given: &HashMap<usize, V>,
    blocks: &[usize],
) -> Option<Vec<Block>> {
    let made = pool::map(blocks.len(), |b| {
        let from = blocks.get(b).copied().unwrap_or(0).saturating_mul(BLOCK);
        let mut out = Block::new();
        let mut room = String::new();
        let to = from.saturating_add(BLOCK).min(n);
        let doubles = if given.is_empty() {
            met.doubles(from, to)
        } else {
            None
        };
        if let Some((nums, date)) = doubles {
            for (i, x) in (from..).zip(&nums) {
                let v = match x.to_bits() {
                    Numbers::BLANK => Item::Blank,
                    _ => Item::double(*x, date),
                };
                match of.of(v, &mut room, |v| out.push(v)) {
                    Some(true) => {}
                    Some(false) => return None,
                    None => {
                        out.asked.push(i);
                        out.blank();
                    }
                }
            }
            return Some(out);
        }
        for i in from..to {
            if !given.is_empty()
                && let Some(v) = given.get(&i)
            {
                if !out.push_given(v) {
                    return None;
                }
                continue;
            }
            let kept = met.with(i, |a, b| of.of_both(a?, b?, &mut room, |v| out.push(v)));
            match kept {
                Some(true) => {}
                Some(false) => return None,
                None => {
                    out.asked.push(i);
                    out.blank();
                }
            }
        }
        Some(out)
    })?;
    made.into_iter().collect()
}

/// The code of each number of `blocks` and the values, when all are whole and small ([`SMALL`]): the hours of a
/// day, the length of a text.
fn small_numbers(blocks: &[Block], date: bool) -> Option<(Vec<CellValue>, Vec<u32>)> {
    // 0: a blank; else 1 + the number
    let slot = |x: f64| -> Option<usize> {
        if x.to_bits() == Numbers::BLANK {
            return Some(0);
        }
        let n = x as u32;
        // (a zero with a sign is another number for who writes it)
        let whole = f64::from(n).to_bits() == x.to_bits() && (n as usize) < SMALL;
        whole.then(|| (n as usize).saturating_add(1))
    };
    let seen = pool::map(blocks.len(), |b| {
        let mut seen = vec![false; SMALL.saturating_add(1)];
        let mut out = Vec::new();
        for x in blocks.get(b).map_or(&[][..], |b| b.nums.as_slice()) {
            let at = slot(*x)?;
            if let Some(s) = seen.get_mut(at)
                && !*s
            {
                *s = true;
                out.push(at);
            }
        }
        Some(out)
    })?;
    let mut code = vec![NONE; SMALL.saturating_add(1)];
    if let Some(blank) = code.first_mut() {
        *blank = 0;
    }
    let mut values = vec![CellValue::Null];
    for of in seen {
        for at in of? {
            if let Some(c) = code.get_mut(at).filter(|c| **c == NONE) {
                *c = values.len() as u32;
                let x = at.saturating_sub(1) as f64;
                values.push(match date {
                    true => CellValue::DateTime(x),
                    false => CellValue::Real(x),
                });
            }
        }
    }
    let codes = pool::map(blocks.len(), |b| {
        let nums = blocks.get(b).map_or(&[][..], |b| b.nums.as_slice());
        let of = |x: &f64| slot(*x).and_then(|s| code.get(s).copied()).unwrap_or(0);
        nums.iter().map(of).collect::<Vec<u32>>()
    })?;
    Some((values, pool::joined(codes)))
}

/// The column of the values of `blocks`, the texts the store holds as one written as the first of them, and the
/// code of each; `None`: they cannot be numbered.
fn numbered(mut blocks: Vec<Block>, keys: &TextStorage) -> Option<(Values, Vec<u32>)> {
    let mut kinds = blocks.iter().filter_map(|b| b.kind);
    let kind = kinds.next().unwrap_or(Kind::Num);
    let one = kinds.all(|k| k == kind) && kind != Kind::Cells;
    // (the blanks of a block that has nothing else)
    if one {
        for b in blocks.iter_mut().filter(|b| b.kind.is_none()) {
            b.kind = Some(kind);
            for _ in 0..b.blanks {
                b.blank_of(kind);
            }
        }
    }
    let of = |d: ColData| match d.codes {
        Codes::Plain(codes) => Some((d.values, codes)),
        Codes::Packed { .. } => None,
    };
    if !one {
        let mut cells = Vec::with_capacity(blocks.iter().map(Block::len).sum());
        cells.extend(blocks.iter().flat_map(Block::to_cells));
        return of(ColData::from_stored(keys.canonicalize(&cells)).ok()?);
    }
    if kind != Kind::Text
        && let Some((values, codes)) = small_numbers(&blocks, kind == Kind::Date)
    {
        return Some((values.into(), codes));
    }
    let run = |n: usize, task: &(dyn Fn(usize) + Sync)| pool::run(n, task);
    let mut column = GrowingColumn::default();
    for b in blocks {
        let rows = match kind {
            Kind::Text => Grown::Texts(b.texts),
            _ => {
                let mut blank: Vec<bool> = b.nums.iter().map(|x| x.to_bits() == Numbers::BLANK).collect();
                if !blank.contains(&true) {
                    blank = Vec::new();
                }
                match kind {
                    Kind::Date => Grown::DateTime(b.nums, blank),
                    _ => Grown::Real(b.nums, blank),
                }
            }
        };
        column.append(rows, &run).ok()?;
    }
    let column = column.finish(&run).ok()?.canonicalize(keys).ok()?;
    of(ColData::of_made(column).ok()?)
}

impl Engine<'_, '_> {
    /// The column of the rows of `t` that `e` is, when it is one.
    fn read_of(&mut self, t: &Tab, e: &Expr) -> Option<Read> {
        match t {
            Tab::Tuples { .. } => self.column_at(t, e).map(Read::At),
            Tab::Rows { table, ext, .. } => {
                if let Expr::Column {
                    table: None,
                    name,
                    variation: None,
                    ..
                } = e
                {
                    if self.measure_def(None, name).is_some() {
                        return None;
                    }
                    let own = self.own_column(e, *table);
                    let added = ext.as_ref().and_then(|ext| {
                        let named = |c: &super::TCol| self.tcol_name(c).eq_ignore_ascii_case(name);
                        ext.cols.iter().position(named)
                    });
                    return match (own, added) {
                        (Some(c), None) => Some(Read::Own(c)),
                        (None, Some(at)) => Some(Read::At(at)),
                        _ => None,
                    };
                }
                if let Expr::Call { name, args, .. } = e
                    && name.eq_ignore_ascii_case("RELATED")
                    && let [Some(of)] = args.as_slice()
                {
                    let c = self.col_ref(of)?;
                    return self
                        .col_table(c)
                        .is_ok_and(|t| t != *table)
                        .then_some(Read::Related(c));
                }
                self.own_column(e, *table).map(Read::Own)
            }
        }
    }

    /// That column, held by the codes of its values or as what it is held as.
    fn held_read(&mut self, t: &Tab, read: Read, s: &Scope) -> Result<Option<Held>, Fail> {
        Ok(match (read, t) {
            (Read::At(at), Tab::Tuples { rows, .. }) => rows.held(at).cloned(),
            (Read::At(at), Tab::Rows { ext, .. }) => ext.as_ref().and_then(|ext| ext.vals.held(at).cloned()),
            (Read::Own(c), Tab::Rows { table, rows, .. }) => {
                self.codes_of_rows((*table, rows), c, false, s.fc)?
            }
            (Read::Related(c), Tab::Rows { table, rows, .. }) => {
                self.codes_of_rows((*table, rows), c, true, s.fc)?
            }
            _ => None,
        })
    }

    /// The column of the rows of `t` that `e` gives, held by column: one of theirs, a constant, or one made of
    /// an expression of one of them. `None`: `e` is to be evaluated row by row.
    #[track_caller]
    pub(super) fn held_column(&mut self, t: &Tab, e: &Expr, s: &Scope) -> Result<Option<Held>, Fail> {
        let door = self.enter();
        let r = self.held_column_inside(t, e, s);
        self.leave(door);
        r
    }

    fn held_column_inside(&mut self, t: &Tab, e: &Expr, s: &Scope) -> Result<Option<Held>, Fail> {
        if off() || self.store.is_none() || t.len() < MIN_ROWS {
            return Ok(None);
        }
        if matches!(t, Tab::Tuples { levels: Some(_), .. }) {
            return Ok(None);
        }
        if let Some(read) = self.read_of(t, e) {
            return self.held_read(t, read, s);
        }
        if self.reads_no_row(e, s.env, &Bound::default(), 0) {
            return match self.once_for_all(e, s) {
                Ok(v) => Ok(Some(Held::One(v, t.len()))),
                Err(f) if stops(&f) => Err(f),
                // (the rows say so)
                Err(_) => Ok(None),
            };
        }
        self.made_column(t, e, s)
    }

    /// [`Engine::held_column`] of an expression of one column, or of two.
    fn made_column(&mut self, t: &Tab, e: &Expr, s: &Scope) -> Result<Option<Held>, Fail> {
        let mut found: Vec<Read> = Vec::new();
        let of = self.of_one_column(e, s, &mut |eng, x| {
            let read = eng.read_of(t, x)?;
            match found.iter().position(|f| *f == read) {
                Some(at) => Some(at > 0),
                None => {
                    found.push(read);
                    (found.len() <= 2).then_some(found.len() > 1)
                }
            }
        })?;
        let Some(of) = of.filter(|of| found.len() == 1 + usize::from(of.of_two())) else {
            return Ok(None);
        };
        let mut columns = Vec::with_capacity(found.len());
        for read in found {
            match self.held_read(t, read, s)? {
                Some(Held::Codes { data, codes, .. } | Held::Made { data, codes }) if data.values.ready() => {
                    columns.push((data, codes));
                }
                _ => return Ok(None),
            }
        }
        let n = t.len();
        let what = move || format!("a column made for {n} rows");
        let _held = self.charge_bytes(&what, n.saturating_mul(12))?;
        self.tick_scan(n)?;
        let met = values_met(&columns, n);
        let codes = columns.first().map(|(_, codes)| codes.as_slice()).unwrap_or(&[]);
        let Some((values, made)) = self.values_made((t, codes), e, s, &of, &met)? else {
            return Ok(None);
        };
        hit();
        let codes = match (met.place, columns.first()) {
            (None, _) => made,
            (Some((Place::Next, _)), Some((_, codes))) => {
                let mut by_code = Vec::with_capacity(made.len().saturating_add(1));
                by_code.push(0);
                by_code.extend_from_slice(&made);
                through(codes, &by_code)
            }
            (Some((Place::ByCode(place), _)), Some((_, codes))) => through(codes, &through(&place, &made)),
            (Some((Place::ByRow(place), _)), _) => through(&place, &made),
            _ => return Ok(None),
        };
        let data = Arc::new(ColData {
            codes: Codes::Plain(Vec::new()),
            values,
            derived: Default::default(),
        });
        Ok(Some(Held::Made {
            data,
            codes: Arc::new(codes),
        }))
    }

    /// The answers of `of`, the expression `e` in the rows of `t`, the first column read having `codes`, for the values
    /// `met`, and the code of each.
    fn values_made(
        &mut self,
        (t, codes): (&Tab, &[u32]),
        e: &Expr,
        s: &Scope,
        of: &OfOne,
        met: &Met<'_>,
    ) -> Result<Option<(Values, Vec<u32>)>, Fail> {
        let none = HashMap::new();
        let n = met.len;
        let some = TRIED.min(n);
        let first: Vec<usize> = (0..some.div_ceil(BLOCK)).collect();
        let Some(tried) = computed(of, met, some, &none, &first) else {
            return Ok(None);
        };
        let asked = |blocks: &[Block]| blocks.iter().map(|b| b.asked.len()).sum::<usize>();
        if asked(&tried) > some / 2 {
            return Ok(None);
        }
        let all: Vec<usize> = (0..n.div_ceil(BLOCK)).collect();
        let Some(mut blocks) = computed(of, met, n, &none, &all) else {
            return Ok(None);
        };
        self.tick(n.div_ceil(BLOCK))?;
        if asked(&blocks) > 0 {
            // the evaluator, on the first row of each value left to it, in the order of the rows
            let places: Vec<usize> = blocks.iter().flat_map(|b| b.asked.iter().copied()).collect();
            let firsts = match &met.place {
                Some((Place::Next, _)) => first_met(codes, n.saturating_add(1)).1,
                _ => Vec::new(),
            };
            let row = |i: &usize| match &met.place {
                None => *i,
                Some((Place::Next, _)) => firsts.get(*i).map_or(*i, |r| *r as usize),
                Some((_, first)) => first.get(*i).map_or(*i, |r| *r as usize),
            };
            let rows = subset(t, &places.iter().map(row).collect::<Vec<_>>());
            let vals = self.each_scalar(&rows, e, s)?;
            let given: HashMap<usize, V> = places.into_iter().zip(vals).collect();
            let again: Vec<usize> = (0..blocks.len())
                .filter(|b| blocks.get(*b).is_some_and(|b| !b.asked.is_empty()))
                .collect();
            let Some(made) = computed(of, met, n, &given, &again) else {
                return Ok(None);
            };
            for (at, b) in again.into_iter().zip(made) {
                if let Some(slot) = blocks.get_mut(at) {
                    *slot = b;
                }
            }
        }
        let numbered = numbered(blocks, &self.text_keys());
        self.tick(0)?;
        Ok(numbered)
    }

    /// `e` as an expression of one column of the table `t`, and that column.
    fn of_one_of(&mut self, e: &Expr, t: TabId, s: &Scope) -> Result<Option<(OfOne, ColId)>, Fail> {
        if off() || self.store.is_none() {
            return Ok(None);
        }
        let mut found = None;
        let of = self.of_one_column(e, s, &mut |eng, x| {
            let c = eng.own_column(x, t)?;
            (*found.get_or_insert(c) == c).then_some(false)
        })?;
        Ok(of.zip(found))
    }

    /// Whether `e` in the rows of the table `t` is computed from the values of one column where they are stored.
    pub(super) fn is_of_one(&mut self, e: &Expr, t: TabId, s: &Scope) -> Result<bool, Fail> {
        Ok(self.of_one_of(e, t, s)?.is_some())
    }

    /// What `keep` makes of the value of `e` in the rows of the table `t` for each code of the one column it reads,
    /// `None` where the evaluator is to be asked for it; `None`: it is no expression of one column, or is left to the
    /// evaluator for most of them.
    pub(super) fn answers_by_code<T: Copy + Send>(
        &mut self,
        e: &Expr,
        t: TabId,
        s: &Scope,
        keep: impl Fn(Item<'_>) -> Option<T> + Sync,
    ) -> Result<Option<Vec<Option<T>>>, Fail> {
        let Some((of, c)) = self.of_one_of(e, t, s)? else {
            return Ok(None);
        };
        let d = self.col(c)?;
        let n = d.values.len();
        if n < MIN_ROWS || !d.values.ready() {
            return Ok(None);
        }
        self.tick_scan(n)?;
        let codes: Vec<u32> = (0..n).filter_map(|c| u32::try_from(c).ok()).collect();
        let met = Met {
            columns: vec![(&d.values, Arc::new(codes))],
            len: n,
            place: None,
        };
        let answers = |from: usize, to: usize| {
            let mut room = String::new();
            let mut out = Vec::with_capacity(to.saturating_sub(from));
            if let Some((nums, date)) = met.doubles(from, to) {
                for x in &nums {
                    let v = match x.to_bits() {
                        Numbers::BLANK => Item::Blank,
                        _ => Item::double(*x, date),
                    };
                    out.push(of.of(v, &mut room, &keep).flatten());
                }
                return out;
            }
            for i in from..to {
                out.push(met.with(i, |v, _| of.of(v?, &mut room, &keep).flatten()));
            }
            out
        };
        let some = TRIED.min(n);
        if answers(0, some).iter().filter(|v| v.is_none()).count() > some / 2 {
            return Ok(None);
        }
        let parts = pool::map(n.div_ceil(BLOCK), |b| {
            let from = b.saturating_mul(BLOCK);
            answers(from, from.saturating_add(BLOCK).min(n))
        });
        self.tick(0)?;
        Ok(parts.map(|parts| {
            let mut all = Vec::with_capacity(n);
            for p in parts {
                all.extend_from_slice(&p);
            }
            all
        }))
    }

    /// Whether the condition `e` in the rows of the table `t` holds for each code of the one column it reads; `None`:
    /// the evaluator is to be asked for some of them.
    pub(super) fn truths_by_code(
        &mut self,
        e: &Expr,
        t: TabId,
        s: &Scope,
    ) -> Result<Option<Vec<bool>>, Fail> {
        let told = self.answers_by_code(e, t, s, |v| v.truth())?;
        Ok(told.and_then(|t| t.into_iter().collect()))
    }

    /// The places of the rows of `t` where the condition `pred`, of one of their columns, holds.
    pub(super) fn held_true(&mut self, t: &Tab, pred: &Expr, s: &Scope) -> Result<Option<Vec<usize>>, Fail> {
        let Some(Held::Made { data, codes }) = self.held_column(t, pred, s)? else {
            return Ok(None);
        };
        let mut holds = Vec::with_capacity(data.values.len());
        for v in data.values.cells() {
            // (a text that says no truth is an error)
            holds.push(super::truth(&V::of_cell(&v))?);
        }
        let of = |(i, c): (usize, &u32)| holds.get(*c as usize).is_some_and(|h| *h).then_some(i);
        let parts = pool::map(codes.len().div_ceil(BLOCK), |b| {
            let from = b.saturating_mul(BLOCK);
            let some = (from..).zip(codes.iter().skip(from).take(BLOCK));
            some.filter_map(of).collect::<Vec<usize>>()
        });
        Ok(parts.map(pool::joined))
    }

    /// The columns `items` of the rows of `t`, each held by column where it can be and its values one by one
    /// where not; `None`: none can be.
    pub(super) fn held_columns(
        &mut self,
        t: &Tab,
        items: &[&Expr],
        s: &Scope,
    ) -> Result<Option<Vec<Held>>, Fail> {
        let mut out = Vec::with_capacity(items.len());
        let mut some = false;
        // (an error is the evaluator's to say: which one comes first depends on the order it goes in)
        let told = |f: Fail| if stops(&f) { Err(f) } else { Ok(None) };
        for e in items {
            let held = match self.held_column(t, e, s) {
                Ok(held) => held,
                Err(f) => return told(f),
            };
            some |= held.as_ref().is_some_and(|h| !matches!(h, Held::One(..)));
            out.push(held);
        }
        if !some {
            return Ok(None);
        }
        let mut whole = Vec::with_capacity(items.len());
        for (held, e) in out.into_iter().zip(items) {
            whole.push(match held {
                Some(held) => held,
                None => {
                    let mut vals = match self.each(t, e, s) {
                        Ok(vals) => vals,
                        Err(f) => return told(f),
                    };
                    let keys = self.text_keys();
                    let texts = vals.iter_mut().filter_map(|v| match v {
                        V::Text(t) => Some(t),
                        _ => None,
                    });
                    super::spell_once(texts, &keys);
                    Held::Vals(Arc::new(vals))
                }
            });
        }
        Ok(Some(whole))
    }
}

#[cfg(test)]
thread_local! {
    static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Turns the path off (`true`) or on, on this thread (tests).
#[cfg(test)]
pub(super) fn set_made_off(off: bool) {
    OFF.with(|o| o.set(off));
}

/// Columns made so far on this thread.
#[cfg(test)]
pub(super) fn made_hits() -> usize {
    HITS.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(super) fn off() -> bool {
    OFF.with(std::cell::Cell::get)
}

#[cfg(not(test))]
pub(super) fn off() -> bool {
    false
}

fn hit() {
    #[cfg(test)]
    HITS.with(|c| c.set(c.get().saturating_add(1)));
}
