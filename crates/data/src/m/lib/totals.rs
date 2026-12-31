//! `Table.Group` and `Table.Distinct` of a table that comes in pieces: what is held is a group's key and its
//! totals, never its rows (G1074; docs/formats/data-sources.md, *Tables read in pieces*).
//!
//! Role: group table row (streaming)
//!
//! The groups are shared among the workers by the hash of their key, so each adds up its own, row after row in
//! the table's order: a sum of doubles is the one the evaluator makes, to the last bit. What the usual
//! aggregations ([`Agg`]) are not made of, a value only the evaluator compares or adds, is left to it: the caller
//! then holds the rows.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Mutex;

use super::columns::{Dict, Keys, Seed, by_blocks, compare_cells, hash, on_pool, same_cell};
use super::grouped::Agg;
use super::table::{aggregated, index_of, make_rows, pairs};
use super::{arg, names, opt_number};
use crate::m::cols::{Builder, Cell, Col, Joined, NONE, Rows, View};
use crate::m::eval::Interp;
use crate::m::eval::blocks::fields_read;
use crate::m::value::{Column, Res, Table, Value};

/// The groups a worker adds up, at most: more parts than threads, for none to wait long for another's.
fn parts() -> usize {
    match bicraft_scan::configured_threads() {
        0 | 1 => 1,
        n => n.saturating_mul(2).min(64),
    }
}

/// An aggregation's totals, one a group.
enum Kept {
    /// The group's rows, counted once for all.
    Rows,
    NonNull(Vec<u64>),
    /// The sum, and whether a number was added.
    Sum(Vec<(f64, bool)>),
    /// The first number, how far the others are from it in all, and how many there are.
    Average(Vec<(f64, f64, u64)>),
    /// The least value, or the greatest.
    Best(Vec<Cell<'static>>, bool),
    Distinct(Distinct),
}

/// The distinct values of each group.
struct Distinct {
    /// The column's distinct values, numbered.
    met: Dict,
    values: Builder,
    /// The numbers of the values each group has.
    pairs: Pairs,
    count: Vec<u64>,
}

impl Distinct {
    /// The number of the value `c`, of hash `hash`.
    fn number(&mut self, hash: u64, c: &Cell<'_>) -> Option<u32> {
        let next = u32::try_from(self.met.len()).ok()?;
        let values = &self.values;
        let same = |i: usize| values.cell(i).is_some_and(|v| same_cell(&v, c));
        let value = self.met.number(hash, next, same);
        if value == next {
            self.values.push(c).then_some(())?;
        }
        Some(value)
    }

    /// Counts the value `value` of group `g`, unless it was.
    fn count(&mut self, g: u32, value: u32, by: &Seed) -> Option<()> {
        if self.pairs.insert(g, value, by) {
            *self.count.get_mut(g as usize)? += 1;
        }
        Some(())
    }

    /// Adds the cells of `rows`, each of the group beside it: one thing after the other over all of them, as what
    /// is looked up is far apart in memory. The places of those without a cell are given back.
    fn add(&mut self, v: &View<'_>, rows: &[usize], groups: &[u32], by: &Seed) -> Option<Vec<usize>> {
        let mut odd = Vec::new();
        for ((n, rows), groups) in (0..)
            .step_by(BATCH)
            .zip(rows.chunks(BATCH))
            .zip(groups.chunks(BATCH))
        {
            let hashes: Vec<Option<u64>> = rows.iter().map(|r| v.cell(*r).map(|c| by.cell(&c))).collect();
            let mut values = Vec::with_capacity(rows.len());
            for ((at, row), hash) in (n..).zip(rows).zip(&hashes) {
                match hash {
                    Some(h) => values.push(self.number(*h, &v.cell(*row)?)?),
                    None => {
                        odd.push(at);
                        values.push(NONE);
                    }
                }
            }
            for (g, value) in groups.iter().zip(&values).filter(|(_, v)| **v != NONE) {
                self.count(*g, *value, by)?;
            }
        }
        Some(odd)
    }
}

/// Rows whose values are looked up together.
const BATCH: usize = 1 << 12;

/// A set of pairs of numbers, open addressing.
struct Pairs {
    slots: Vec<u64>,
    len: usize,
}

impl Pairs {
    const FREE: u64 = u64::MAX;

    fn new() -> Self {
        Self {
            slots: vec![Self::FREE; 1 << 10],
            len: 0,
        }
    }

    /// Where `pair` is, or the free slot where it goes.
    fn find(slots: &[u64], pair: u64, by: &Seed) -> usize {
        let mask = slots.len().saturating_sub(1);
        let mut at = by.with(0, pair) as usize & mask;
        while slots.get(at).is_some_and(|s| *s != pair && *s != Self::FREE) {
            at = at.wrapping_add(1) & mask;
        }
        at
    }

    /// Puts `(a, b)` in; whether it was not there.
    fn insert(&mut self, a: u32, b: u32, by: &Seed) -> bool {
        let pair = u64::from(a) << 32 | u64::from(b);
        let at = Self::find(&self.slots, pair, by);
        let Some(slot) = self.slots.get_mut(at).filter(|s| **s != pair) else {
            return false;
        };
        *slot = pair;
        self.len += 1;
        if self.len > self.slots.len() / 2 {
            let mut slots = vec![Self::FREE; self.slots.len().saturating_mul(4)];
            for pair in self.slots.iter().filter(|s| **s != Self::FREE) {
                let at = Self::find(&slots, *pair, by);
                if let Some(slot) = slots.get_mut(at) {
                    *slot = *pair;
                }
            }
            self.slots = slots;
        }
        true
    }
}

impl Kept {
    fn of(agg: Agg) -> Option<Self> {
        Some(match agg {
            Agg::Rows(_) | Agg::Count => Kept::Rows,
            Agg::NonNull(_) => Kept::NonNull(Vec::new()),
            Agg::Sum(_) => Kept::Sum(Vec::new()),
            Agg::Average(_) => Kept::Average(Vec::new()),
            Agg::Min(_) | Agg::Max(_) => Kept::Best(Vec::new(), matches!(agg, Agg::Max(_))),
            Agg::Distinct(_) => Kept::Distinct(Distinct {
                met: Dict::new(1 << 16),
                values: Builder::default(),
                pairs: Pairs::new(),
                count: Vec::new(),
            }),
            Agg::DistinctRows => return None,
        })
    }

    /// Makes room for `n` groups.
    fn grow(&mut self, n: usize) {
        match self {
            Kept::Rows => {}
            Kept::NonNull(v) => v.resize(n, 0),
            Kept::Sum(v) => v.resize(n, (std::iter::empty::<f64>().sum(), false)),
            Kept::Average(v) => v.resize(n, (0.0, std::iter::empty::<f64>().sum(), 0)),
            Kept::Best(v, _) => v.resize(n, Cell::Null),
            Kept::Distinct(d) => d.count.resize(n, 0),
        }
    }

    /// Adds the cell `c` of a row to group `g`; `None`: only the evaluator does.
    fn add(&mut self, g: usize, c: &Cell<'_>) -> Option<()> {
        let null = matches!(c, Cell::Null);
        match self {
            Kept::Rows => {}
            Kept::NonNull(v) => *v.get_mut(g)? += u64::from(!null),
            Kept::Sum(_) | Kept::Average(_) | Kept::Best(..) if null => {}
            Kept::Sum(v) => {
                let (sum, some) = v.get_mut(g)?;
                *sum += c.double()?;
                *some = true;
            }
            Kept::Average(v) => {
                let x = c.double()?;
                let (first, far, n) = v.get_mut(g)?;
                if *n == 0 {
                    *first = x;
                }
                *far += x - *first;
                *n += 1;
            }
            Kept::Best(v, max) => {
                let best = v.get_mut(g)?;
                let better = match (&*best, compare_cells(c, best)) {
                    (Cell::Null, _) => true,
                    (_, o) if *max => o.is_gt(),
                    (_, o) => o.is_lt(),
                };
                if better {
                    *best = c.clone().into_owned();
                }
            }
            // (added all at once)
            Kept::Distinct(_) => return None,
        }
        Some(())
    }

    /// The value of group `g`, of `rows` rows.
    fn value(&self, g: usize, rows: u64) -> Option<Cell<'_>> {
        let number = |n: u64| Cell::Double(n as f64);
        Some(match self {
            Kept::Rows => number(rows),
            Kept::NonNull(v) => number(*v.get(g)?),
            Kept::Sum(v) => match v.get(g)? {
                (sum, true) => Cell::Double(*sum),
                (_, false) => Cell::Null,
            },
            Kept::Average(v) => match v.get(g)? {
                (.., 0) => Cell::Null,
                (first, far, n) => Cell::Double(first + far / *n as f64),
            },
            Kept::Best(v, _) => v.get(g)?.clone(),
            Kept::Distinct(d) => number(*d.count.get(g)?),
        })
    }
}

/// The groups of one worker.
struct Part {
    dict: Dict,
    /// The key of each group, a column a key.
    keys: Vec<Builder>,
    /// The table's row each group begins at, and how many it has.
    first: Vec<u64>,
    rows: Vec<u64>,
    kept: Vec<Kept>,
}

/// A value without a cell met by an aggregation: which, its part, its group and its row.
type Odd = (usize, usize, usize, usize);

/// What a part gives back of a piece: the values without a cell, and the rows of new groups when it takes no more.
type Left = (Vec<Odd>, Vec<usize>);

/// What became of the rows of a piece.
pub(crate) enum Added {
    /// They are added, but for these, of groups that are not held ([`Totals::freeze`]).
    But(Vec<usize>),
    /// Only the evaluator groups them, all of them.
    Not,
}

impl Part {
    /// Adds the rows of a piece whose hashes are this part's, the first being the table's row `from`; `None`: only
    /// the evaluator does. The values without a cell are given back.
    fn add(
        &mut self,
        me: (usize, usize),
        hashes: &[u64],
        keys: &[View<'_>],
        read: &[Option<View<'_>>],
        from: u64,
        (by, frozen): (&Seed, bool),
    ) -> Option<Left> {
        let (me, parts) = me;
        let (mut rows, mut groups, mut others) = (Vec::new(), Vec::new(), Vec::new());
        for (row, &h) in hashes.iter().enumerate() {
            if part_of(h, parts) != me {
                continue;
            }
            let next = u32::try_from(self.first.len()).ok()?;
            let known = &self.keys;
            let same = |g: usize| {
                let mut on = known.iter().zip(keys);
                on.all(|(k, v)| match (k.cell(g), v.cell(row)) {
                    (Some(a), Some(b)) => same_cell(&a, &b),
                    _ => false,
                })
            };
            let g = match frozen {
                false => self.dict.number(h, next, same),
                true => match self.dict.find(h, same) {
                    Ok(g) => g,
                    Err(_) => {
                        others.push(row);
                        continue;
                    }
                },
            };
            if g == next {
                for (k, v) in self.keys.iter_mut().zip(keys) {
                    k.push(&v.cell(row)?).then_some(())?;
                }
                self.first.push(from.saturating_add(row as u64));
                self.rows.push(0);
            }
            *self.rows.get_mut(g as usize)? += 1;
            rows.push(row);
            groups.push(g);
        }
        let mut odd = Vec::new();
        for (a, (kept, v)) in self.kept.iter_mut().zip(read).enumerate() {
            kept.grow(self.first.len());
            let Some(v) = v else { continue };
            if let Kept::Distinct(d) = kept {
                for at in d.add(v, &rows, &groups, by)? {
                    odd.push((a, me, *groups.get(at)? as usize, *rows.get(at)?));
                }
                continue;
            }
            for (&row, &g) in rows.iter().zip(&groups) {
                match v.cell(row) {
                    Some(c) => kept.add(g as usize, &c)?,
                    None => odd.push((a, me, g as usize, row)),
                }
            }
        }
        Some((odd, others))
    }

    /// The bytes it takes, about.
    fn bytes(&self) -> usize {
        // (a group's hash, its place among them, its first row and its count)
        let each = 48usize.saturating_add(self.kept.len().saturating_mul(16));
        let keys = self
            .keys
            .iter()
            .map(Builder::bytes)
            .fold(0, usize::saturating_add);
        self.first.len().saturating_mul(each).saturating_add(keys)
    }
}

/// The part a hash belongs to.
fn part_of(hash: u64, parts: usize) -> usize {
    ((hash >> 48) as usize).checked_rem(parts).unwrap_or(0)
}

/// The groups of a table that comes in pieces.
pub(crate) struct Totals {
    by: Seed,
    keys: Vec<usize>,
    aggs: Vec<Agg>,
    columns: Vec<Column>,
    parts: Vec<Mutex<Part>>,
    /// The first error each group gives an aggregation, by aggregation, part and group: its value.
    errors: HashMap<(usize, usize, usize), Value>,
    rows: u64,
    /// Whether no other group is taken.
    frozen: bool,
}

impl Totals {
    /// Those of `Table.Group(t, …)`, `a` its arguments and `t` a piece of the table; `None`: only the evaluator
    /// makes them, of all the rows.
    pub(crate) fn of(interp: &Interp, t: &Table, a: &[Value]) -> Option<Self> {
        if interp.by_rows || !arg(a, 4).is_null() || opt_number(arg(a, 3)).ok()? == Some(0.0) {
            return None;
        }
        let keys = names(arg(a, 1)).ok()?;
        let keys = keys
            .iter()
            .map(|n| index_of(t, n))
            .collect::<Res<Vec<_>>>()
            .ok()?;
        let aggs = match arg(a, 2) {
            Value::List(l) if l.is_empty() => Vec::new(),
            v => pairs(v).ok()?,
        };
        let (columns, fns) = aggregated(t, &keys, &aggs).ok()?;
        let aggs: Vec<Agg> = fns.iter().map(|f| Agg::of(interp, f, t)).collect::<Option<_>>()?;
        let new = || -> Option<Mutex<Part>> {
            Some(Mutex::new(Part {
                dict: Dict::new(1 << 16),
                keys: keys.iter().map(|_| Builder::default()).collect(),
                first: Vec::new(),
                rows: Vec::new(),
                kept: aggs.iter().map(|a| Kept::of(*a)).collect::<Option<_>>()?,
            }))
        };
        Some(Self {
            by: Seed::new(),
            parts: (0..parts()).map(|_| new()).collect::<Option<_>>()?,
            keys,
            aggs,
            columns,
            errors: HashMap::new(),
            rows: 0,
            frozen: false,
        })
    }

    /// The columns of the keys.
    pub(crate) fn keys(&self) -> &[usize] {
        &self.keys
    }

    /// The bytes the groups take, about.
    pub(crate) fn bytes(&self) -> usize {
        let of = |p: &Mutex<Part>| p.lock().map_or(0, |p| p.bytes());
        self.parts.iter().map(of).fold(0, usize::saturating_add)
    }

    /// From now on the rows of groups not met yet are given back: they begin after all those held.
    pub(crate) fn freeze(&mut self) {
        self.frozen = true;
    }

    /// Adds the rows of the piece `t`.
    pub(crate) fn add(&mut self, interp: &mut Interp, t: &Table) -> Res<Added> {
        let Some(cols) = interp.all_cols(t) else {
            return Ok(Added::Not);
        };
        let Some(keys) = Keys::of(cols, &self.keys) else {
            return Ok(Added::Not);
        };
        crate::m::cols::ready(self.aggs.iter().filter_map(|a| cols.get(a.column()?)));
        let mut read = Vec::with_capacity(self.aggs.len());
        for a in &self.aggs {
            read.push(match a.column() {
                None => None,
                Some(c) => match cols.get(c).and_then(|c| c.cells()) {
                    Some(c) => Some(c),
                    // the tables of a join
                    None => return Ok(Added::Not),
                },
            });
        }
        interp.tick(t.rows.len() as u64)?;
        // a hash, a row and a group a row, for the piece alone
        interp.check_room(t.rows.len().saturating_mul(24))?;
        let keys = keys.views();
        let views: Vec<Option<View<'_>>> = read.iter().map(|c| c.as_ref().map(|c| c.view())).collect();
        let (by, n, from, frozen) = (self.by, self.parts.len(), self.rows, self.frozen);
        let hashes = by_blocks(t.rows.len(), |row| hash(&keys, row, &by));
        let parts = &self.parts;
        let odd = on_pool(n, |p| {
            let mut part = parts.get(p)?.lock().ok()?;
            part.add((p, n), &hashes, &keys, &views, from, (&by, frozen))
        });
        interp.check_stop()?;
        let mut others = Vec::new();
        for left in odd {
            let Some((odd, more)) = left else {
                return Ok(Added::Not);
            };
            others.extend(more);
            for (a, p, g, row) in odd {
                let v = read.get(a).and_then(Option::as_ref).and_then(|c| c.odd_at(row));
                match v {
                    // the first one is what the aggregation raises
                    Some(e @ Value::Error(_)) => {
                        self.errors.entry((a, p, g)).or_insert_with(|| e.clone());
                    }
                    _ => return Ok(Added::Not),
                }
            }
        }
        self.rows = self.rows.saturating_add(t.rows.len() as u64);
        others.sort_unstable();
        Ok(Added::But(others))
    }

    /// The groups, by first appearance, and the row each begins at.
    pub(crate) fn finish(self, interp: &mut Interp) -> Res<(Value, Vec<u64>)> {
        let parts: Vec<Part> = self
            .parts
            .into_iter()
            .map(|p| p.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner))
            .collect();
        let mut order: Vec<(u64, u32, u32)> = Vec::new();
        for (p, part) in (0u32..).zip(&parts) {
            order.extend((0u32..).zip(&part.first).map(|(g, row)| (*row, p, g)));
        }
        order.sort_unstable();
        let groups = order.len();
        let steps = |rows: u64| -> u64 {
            let rows = usize::try_from(rows).unwrap_or(usize::MAX);
            self.aggs
                .iter()
                .map(|a| a.steps(rows))
                .fold(0, u64::saturating_add)
        };
        for (_, p, g) in &order {
            let rows = parts.get(*p as usize).and_then(|p| p.rows.get(*g as usize));
            interp.tick(steps(rows.copied().unwrap_or(0)))?;
        }
        let mut cols: Vec<Rc<Col>> = Vec::with_capacity(self.columns.len());
        for k in 0..self.keys.len() {
            let mut out = Joined::with_capacity(groups);
            for (_, p, g) in &order {
                let key = parts.get(*p as usize).and_then(|p| p.keys.get(k));
                out.push_cell(&key.and_then(|k| k.cell(*g as usize)).unwrap_or(Cell::Null));
            }
            cols.push(Rc::new(Col::Cells(out.finish())));
        }
        for a in 0..self.aggs.len() {
            let mut out = Joined::with_capacity(groups);
            for (_, p, g) in &order {
                let (p, g) = (*p as usize, *g as usize);
                if let Some(e) = self.errors.get(&(a, p, g)) {
                    out.push(e);
                    continue;
                }
                let made = parts.get(p).and_then(|part| {
                    let rows = part.rows.get(g).copied()?;
                    part.kept.get(a)?.value(g, rows)
                });
                out.push_cell(&made.unwrap_or(Cell::Null));
            }
            cols.push(Rc::new(Col::Cells(out.finish())));
        }
        let firsts = order.iter().map(|(row, ..)| *row).collect();
        Ok((
            make_rows(interp, self.columns, Rows::of_cols(groups, cols))?,
            firsts,
        ))
    }
}

/// The columns `Table.Group(t, …)` reads, `a` its arguments: its keys and those its functions may; `None`: it may
/// read them all.
pub(crate) fn columns_read(interp: &Interp, t: &Table, a: &[Value]) -> Option<Vec<usize>> {
    let mut used = vec![false; t.columns.len()];
    for n in names(arg(a, 1)).ok()? {
        *used.get_mut(t.index(&n)?)? = true;
    }
    let aggs = match arg(a, 2) {
        Value::List(l) if l.is_empty() => Vec::new(),
        v => pairs(v).ok()?,
    };
    for agg in &aggs {
        let f = agg.get(1)?;
        // the number of the rows, whatever they hold
        if let Some(Agg::Rows(_)) = Agg::of(interp, f, t) {
            continue;
        }
        for (u, read) in used.iter_mut().zip(fields_read(f, t)?) {
            *u |= read;
        }
    }
    let kept: Vec<usize> = (0..).zip(&used).filter(|(_, u)| **u).map(|(c, _)| c).collect();
    (!kept.is_empty() && kept.len() < used.len()).then_some(kept)
}

/// The distinct keys of a table that comes in pieces.
pub(crate) struct Firsts {
    by: Seed,
    dict: Dict,
    keys: Vec<usize>,
    met: Vec<Builder>,
    /// Whether no other key is taken.
    frozen: bool,
}

/// The rows of a piece whose key no row had before them, and those a [`Firsts`] that takes no more does not tell.
pub(crate) type New = (Vec<usize>, Vec<usize>);

impl Firsts {
    /// Those of the columns `keys`.
    pub(crate) fn of(keys: Vec<usize>) -> Self {
        Self {
            by: Seed::new(),
            dict: Dict::new(1 << 16),
            met: keys.iter().map(|_| Builder::default()).collect(),
            keys,
            frozen: false,
        }
    }

    pub(crate) fn keys(&self) -> &[usize] {
        &self.keys
    }

    /// The bytes the keys take, about.
    pub(crate) fn bytes(&self) -> usize {
        let keys = self.met.iter().map(Builder::bytes).fold(0, usize::saturating_add);
        self.dict.len().saturating_mul(32).saturating_add(keys)
    }

    /// From now on the rows of keys not met yet are given back.
    pub(crate) fn freeze(&mut self) {
        self.frozen = true;
    }

    /// The rows of the piece `t` whose key no row had before them; `None`: only the evaluator tells.
    pub(crate) fn of_piece(&mut self, interp: &mut Interp, t: &Table) -> Res<Option<New>> {
        let Some(keys) = interp.all_cols(t).and_then(|cols| Keys::of(cols, &self.keys)) else {
            return Ok(None);
        };
        interp.tick(t.rows.len() as u64)?;
        let (keys, by) = (keys.views(), self.by);
        let hashes = by_blocks(t.rows.len(), |row| hash(&keys, row, &by));
        let (mut out, mut others) = (Vec::new(), Vec::new());
        for (row, &h) in hashes.iter().enumerate() {
            let Ok(next) = u32::try_from(self.dict.len()) else {
                return Ok(None);
            };
            let met = &self.met;
            let same = |g: usize| {
                let mut on = met.iter().zip(&keys);
                on.all(|(k, v)| match (k.cell(g), v.cell(row)) {
                    (Some(a), Some(b)) => same_cell(&a, &b),
                    _ => false,
                })
            };
            if self.frozen {
                if self.dict.find(h, same).is_err() {
                    others.push(row);
                }
            } else if self.dict.number(h, next, same) == next {
                for (k, v) in self.met.iter_mut().zip(&keys) {
                    if !v.cell(row).is_some_and(|c| k.push(&c)) {
                        return Ok(None);
                    }
                }
                out.push(row);
            }
        }
        interp.check_room(out.len().saturating_mul(32))?;
        Ok(Some((out, others)))
    }
}
