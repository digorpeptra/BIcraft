//! A level of subtotals added up from a finer one in the plan by blocks (`docs/dev/engine.md`, "Levels made of finer
//! ones"): the cells of each level are asked the same expressions. What an expression depends on is compared between
//! the cells of the
//! level and those of a finer one: where only the columns rolled up differ, and each row the expression goes through is
//! in one of the finer cells, its value is made of theirs, before they were rounded; where nothing differs, it is theirs. No row is read
//! again.
//!
//! Role: aggregate measure cell (fast-path)

use super::group::{Whole, real_told, units_told};
use super::*;

/// Least work, in rows visited, that is spared: under it a level costs no more than comparing the cells.
const LEAST_WORK: u64 = crate::preview::limit(1 << 12, 1) as u64;

/// Readings of a table that the cells of a level are to have taken for the coarser ones to be added up from them: that every row is in one
/// of them is told by counting the rows of both, two readings.
const READINGS: u64 = crate::preview::limit(3, 0) as u64;

/// Rows of the largest table for each cell of a level, at least, for its values to be kept: to add up nearly as many cells as there are
/// rows costs as much as reading them.
const ROWS_A_CELL: usize = crate::preview::limit(4, 0);

/// Most cells of a level whose values are kept for the coarser ones, and most values kept.
const MOST_CELLS: usize = 1 << 21;
const MOST_KEPT: usize = 256;

#[cfg(test)]
thread_local! {
    /// Values of a level made of those of a finer one, on this thread: the same, or added up.
    static FROM_FINER: std::cell::Cell<[usize; 2]> = const { std::cell::Cell::new([0; 2]) };
}

/// Values of a level made of those of a finer one so far on this thread: the same, then added up.
#[cfg(test)]
pub(in super::super) fn from_finer_hits() -> [usize; 2] {
    FROM_FINER.with(std::cell::Cell::get)
}

#[cfg(test)]
fn hit(i: usize) {
    FROM_FINER.with(|h| {
        let mut all = h.get();
        if let Some(n) = all.get_mut(i) {
            *n = n.saturating_add(1);
        }
        h.set(all);
    });
}

/// What is asked in the cells: an expression, by where it is in the plan, or a column added up.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Of {
    At(usize),
    Agg(Agg, ColId),
}

/// How the values of an expression add up: the iterator it is, whether it gives whole numbers by its expression, the table whose rows it goes
/// through, and whether the row that those without a match lead to is one of them.
struct Sums {
    of: &'static str,
    whole: bool,
    home: TabId,
    blank: bool,
}

/// The levels of a grouping, made one after the other, and what the finer ones gave.
pub(super) struct Finer {
    /// The row the grouping is made in.
    home: Rc<Frame>,
    /// The expressions of the values, by where they are: they stay there until the last level is made.
    pub(super) fixed: HashSet<usize>,
    /// Levels to come after the one being made.
    left: usize,
    now: Option<Now>,
    kept: Vec<Kept>,
}

/// The cells of a level: a code of each of its columns.
#[derive(Clone)]
struct Now {
    cells: Rc<Frame>,
    cols: Vec<ColId>,
    codes: Vec<Codes>,
}

/// The values of an expression in the cells of a level.
struct Kept {
    of: Of,
    level: Now,
    /// Where it was asked: the cells, under what a `CALCULATE` around it does.
    at: Rc<Frame>,
    told: Told,
    made: Column,
    partial: Option<Partial>,
    /// The rows visited for it, or for the finer one it was made of.
    work: u64,
}

/// The rows of a table that an expression goes through, each seen by the cell it is in: where the row becomes a filter, that says all that the
/// cell's filters on what the row leads to do.
pub(super) struct Within {
    rows: HashSet<Rows>,
    home: TabId,
    /// The columns whose values are one row's each.
    keys: Vec<ColId>,
    pub(super) implied: Vec<ColId>,
}

impl Within {
    /// Whether the row that becomes a filter is one of these.
    pub(super) fn is(&self, r: &super::super::plan::Turned) -> bool {
        let key = |(_, c): &(usize, ColId)| self.keys.contains(c);
        self.rows.contains(&r.rows) && (r.model == Some(self.home) || r.cols.iter().any(key))
    }
}

/// Lists of values of a column that the cells see, and that of each cell; the columns the filter is on, and whether the lists are of what
/// rows lead to.
struct Listed {
    col: ColId,
    of: Codes,
    lists: Rc<lists::Listed>,
    cols: Rc<HashSet<ColId>>,
    led: bool,
}

/// All that the values of an expression in the rows of a frame depend on.
struct Told {
    by: Vec<(ColId, Codes)>,
    among: Vec<Listed>,
    when: Vec<(ColId, &'static str, Column)>,
    slots: Vec<(Slot, Column)>,
    /// The filters common to the rows, the relationships turned on and the calculation items applied.
    base: (Vec<u64>, RelKey, super::super::super::calc::Spent),
}

/// Every table (`true`), or those told.
struct TablesTold(bool, Vec<bool>);

/// What an aggregation added up in each cell, before it was rounded.
#[derive(Clone)]
pub(super) enum Partial {
    /// Numbers (`true`: dates): their sum, how many, and the ends.
    Real(bool, Vec<(scan::RealSum, u64, Bounds)>),
    /// Amounts, in units, and the end that was asked for.
    Units(Vec<(i128, u64, Option<i64>)>),
    /// Whole numbers (`true`: by their expression).
    Wholes(bool, Vec<Whole>),
}

impl Partial {
    fn len(&self) -> usize {
        match self {
            Partial::Real(_, v) => v.len(),
            Partial::Units(v) => v.len(),
            Partial::Wholes(_, v) => v.len(),
        }
    }

    fn at(&self, rows: &[u32]) -> Partial {
        fn picked<S: Clone + Default>(of: &[S], rows: &[u32]) -> Vec<S> {
            rows.iter()
                .map(|r| of.get(*r as usize).cloned().unwrap_or_default())
                .collect()
        }
        match self {
            Partial::Real(dates, v) => {
                let none = || (scan::RealSum::NEW, 0, Bounds::NONE);
                let one = |r: &u32| v.get(*r as usize).cloned().unwrap_or_else(none);
                Partial::Real(*dates, rows.iter().map(one).collect())
            }
            Partial::Units(v) => Partial::Units(picked(v, rows)),
            Partial::Wholes(whole, v) => Partial::Wholes(*whole, picked(v, rows)),
        }
    }

    /// Those of the cells of `self`, then of `other`; `None`: they are of two kinds.
    pub(super) fn then(self, other: Partial) -> Option<Partial> {
        Some(match (self, other) {
            (Partial::Real(a, mut x), Partial::Real(b, y)) if a == b => {
                x.extend(y);
                Partial::Real(a, x)
            }
            (Partial::Units(mut x), Partial::Units(y)) => {
                x.extend(y);
                Partial::Units(x)
            }
            (Partial::Wholes(a, mut x), Partial::Wholes(b, y)) if a == b => {
                x.extend(y);
                Partial::Wholes(a, x)
            }
            _ => return None,
        })
    }

    /// The cells `to` of `n`, each made of those that are in it (`NONE`: in none).
    fn merged(&self, of: &str, to: &[u32], n: usize) -> Partial {
        fn all<S: Clone>(of: &[S], to: &[u32], n: usize, none: S, merge: impl Fn(&mut S, &S)) -> Vec<S> {
            let mut made = vec![none; n];
            for (x, t) in of.iter().zip(to) {
                if let Some(slot) = made.get_mut(*t as usize) {
                    merge(slot, x);
                }
            }
            made
        }
        match self {
            Partial::Real(dates, v) => {
                let none = (scan::RealSum::NEW, 0u64, Bounds::NONE);
                Partial::Real(
                    *dates,
                    all(v, to, n, none, |a, b| {
                        a.0.merge(&b.0);
                        a.1 = a.1.saturating_add(b.1);
                        a.2.merge(&b.2);
                    }),
                )
            }
            Partial::Units(v) => Partial::Units(all(v, to, n, (0, 0, None), |a, b| {
                a.0 = a.0.saturating_add(b.0);
                a.1 = a.1.saturating_add(b.1);
                a.2 = match (a.2, b.2) {
                    (Some(x), Some(y)) if of == "MINX" => Some(x.min(y)),
                    (Some(x), Some(y)) => Some(x.max(y)),
                    (x, y) => x.or(y),
                };
            })),
            Partial::Wholes(whole, v) => {
                Partial::Wholes(*whole, all(v, to, n, Whole::default(), Whole::merge))
            }
        }
    }

    /// What `of` gives in each cell.
    fn told(&self, of: &str) -> Column {
        let counts = matches!(of, "COUNTX" | "COUNTAX");
        built(self.len(), |i| match self {
            Partial::Real(dates, v) => Ok(match v.get(i) {
                None | Some((_, 0, _)) => V::Blank,
                Some((_, k, _)) if counts => V::Num(*k as f64),
                Some((sum, k, b)) => real_told(of, *dates, (*b, *k), || sum.value()),
            }),
            Partial::Units(v) => match v.get(i) {
                None | Some((_, 0, _)) => Ok(V::Blank),
                Some((_, k, _)) if counts => Ok(V::Num(*k as f64)),
                Some((sum, k, end)) => units_told(of, *sum, *k, *end),
            },
            Partial::Wholes(whole, v) => Ok(v.get(i).and_then(|w| w.told(of, *whole)).unwrap_or(V::Blank)),
        })
    }
}

/// The values `made` that `of` gave in some cells, given for the cells `to` of `n` that these are in: counts, ends, amounts and whole
/// numbers, which are not rounded. `None`: others.
fn added(of: &str, whole: bool, made: &Column, to: &[u32], n: usize) -> Option<Column> {
    let mut all: Vec<V> = vec![V::Blank; n];
    // (what the sums of doubles hold without an error)
    let small = |x: f64| x.fract() == 0.0 && !whole::is_past(x.abs());
    let counts = matches!(of, "COUNTROWS" | "COUNTX" | "COUNTAX");
    for (i, t) in to.iter().enumerate().filter(|(_, t)| **t != NONE) {
        let slot = all.get_mut(*t as usize)?;
        let new = made.read(i).ok()?.into_owned();
        let one = match (&*slot, new) {
            (_, V::Blank) => continue,
            (V::Blank, new @ (V::Num(_) | V::Cur(_) | V::Date(_))) => new,
            (V::Num(a), V::Num(b)) => match of {
                "MINX" => V::Num(a.min(b)),
                "MAXX" => V::Num(a.max(b)),
                _ => V::Num(a + b),
            },
            (V::Date(a), V::Date(b)) if of == "MINX" => V::Date(a.min(b)),
            (V::Date(a), V::Date(b)) if of == "MAXX" => V::Date(a.max(b)),
            (V::Cur(a), V::Cur(b)) => V::Cur(match of {
                "MINX" => (*a).min(b),
                "MAXX" => (*a).max(b),
                _ => a.checked_add(b)?,
            }),
            _ => return None,
        };
        let sure = match (&one, of) {
            (V::Num(x) | V::Date(x), "MINX" | "MAXX") => !x.is_nan(),
            (V::Cur(_), "MINX" | "MAXX" | "SUMX") => true,
            (V::Num(x), "SUMX") => whole && small(*x),
            (V::Num(x), _) => counts && small(*x),
            _ => false,
        };
        if !sure {
            return None;
        }
        *slot = one;
    }
    Some(built(n, |i| Ok(all.get(i).cloned().unwrap_or(V::Blank))))
}

/// Whether the values of `a` in the cells of a level are those of `b` in the cells `to` they are in.
fn same_values(a: &Column, b: &Column, to: &[u32]) -> bool {
    let same = |(i, t): (usize, &u32)| match (a.read(i), b.read(*t as usize)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    };
    to.iter().enumerate().filter(|(_, t)| **t != NONE).all(same)
}

fn same_codes(a: &Codes, b: &Codes, to: &[u32]) -> bool {
    let all = to.iter().zip(a.iter()).filter(|(t, _)| **t != NONE);
    a.len() == to.len() && { all }.all(|(t, k)| b.get(*t as usize) == Some(k))
}

/// Whether the lists of values that the cells of `a` see are those of the cells `to` of `b` they are in.
fn same_lists(a: &Listed, b: &Listed, to: &[u32]) -> bool {
    if a.col != b.col || a.led != b.led || a.cols != b.cols || a.lists.order != b.lists.order {
        return false;
    }
    let mut met = HashSet::new();
    let all = to.iter().zip(a.of.iter()).filter(|(t, _)| **t != NONE);
    a.of.len() == to.len() && { all }.all(|(t, k)| {
        let Some(own) = b.of.get(*t as usize) else {
            return false;
        };
        !met.insert((*k, *own)) || a.lists.runs_of(*k as usize) == b.lists.runs_of(*own as usize)
    })
}

impl Run<'_, '_, '_> {
    /// Before the `left` levels of a grouping whose values are `xs` are made in the row `f`, the finest first: what there was, for
    /// [`Run::levels_end`].
    pub(super) fn levels_of(&mut self, xs: &[&X], left: usize, f: &Rc<Frame>) -> Option<Finer> {
        let mut new = None;
        if left > 1 && !self.eng.shadow {
            new = Some(Finer {
                home: Rc::clone(f),
                fixed: HashSet::new(),
                left,
                now: None,
                kept: Vec::new(),
            });
        }
        let was = std::mem::replace(&mut self.finer, new);
        // (it was foreseen before any data was read: here where its parts are is noted)
        if self.finer.is_some() && xs.iter().any(|x| self.foresee_value(x).is_err()) {
            self.finer = None;
        }
        was
    }

    /// After the last level.
    pub(super) fn levels_end(&mut self, was: Option<Finer>) {
        self.finer = was;
        self.partial = None;
    }

    /// The cells of the next level, a code of each of the columns `cols` for each.
    pub(super) fn level_begins(&mut self, cells: &Rc<Frame>, cols: &[ColId], codes: &[Codes]) {
        if self.finer.is_none() {
            return;
        }
        let few = cells.n.saturating_mul(ROWS_A_CELL) <= self.most_rows();
        if let Some(l) = &mut self.finer {
            l.left = l.left.saturating_sub(1);
            l.now = few.then(|| Now {
                cells: Rc::clone(cells),
                cols: cols.to_vec(),
                codes: codes.to_vec(),
            });
        }
    }

    /// What was added up last, for the rows `map` of the cells it was in.
    pub(super) fn partial_at(&mut self, map: &Map) {
        if let (Some(p), Some(map)) = (&self.partial, map) {
            self.partial = Some(p.at(map));
        }
    }

    /// Whether what an aggregation adds up in `n` cells is to be kept as it is before it is rounded: they may be those of a level.
    pub(super) fn keeps_partial(&self, n: usize) -> bool {
        let of_level = |l: &Finer| l.left > 0 && l.now.as_ref().is_some_and(|now| n <= now.cells.n);
        self.finer.as_ref().is_some_and(of_level)
    }

    /// `make`, the values of `of` in the rows of `f`, or those made of a finer level's; `needs`: what they depend on.
    pub(super) fn beside_finer(
        &mut self,
        of: Of,
        x: Option<&X>,
        needs: &Needs,
        f: &Rc<Frame>,
        make: impl FnOnce(&mut Self) -> Out<Column>,
    ) -> Out<Column> {
        let Some(now) = self.level_now(of, f) else {
            return make(self);
        };
        let Some(told) = self.told_of(needs, f)? else {
            return make(self);
        };
        let kept = self.finer.as_mut().map(|l| std::mem::take(&mut l.kept));
        let kept = kept.unwrap_or_default();
        let (mut found, mut spared) = (Ok(None), 0);
        for k in kept.iter().rev().filter(|k| k.of == of) {
            found = self.made_of_finer(k, x, (&now, &told), f);
            spared = k.work;
            if !matches!(found, Ok(None)) {
                break;
            }
        }
        let left = self.finer.as_mut().map_or(0, |l| {
            l.kept = kept;
            l.left
        });
        let (made, partial, sure, work) = match found {
            Ok(Some((made, partial))) => (made, partial, true, spared),
            Ok(None) | Err(Stop::Refused(_)) => {
                let before = self.eng.work;
                self.partial = None;
                let made = make(self)?;
                let work = self.eng.work.saturating_sub(before);
                let partial = self.partial.take();
                (made, partial, work >= LEAST_WORK.max(f.n as u64), work)
            }
            Err(e) => return Err(e),
        };
        self.partial = partial.clone();
        if left == 0 || !sure || made.fails() || f.n > MOST_CELLS {
            return Ok(made);
        }
        let partial =
            partial.filter(|p| p.len() == f.n && !matches!(x, Some(x) if !matches!(x, X::Iter(..))));
        let bytes = made
            .bytes()
            .saturating_add(partial.as_ref().map_or(0, |p| p.len().saturating_mul(64)));
        self.step(0, bytes)?;
        if let Some(l) = self.finer.as_mut().filter(|l| l.kept.len() < MOST_KEPT) {
            l.kept.push(Kept {
                of,
                level: now,
                at: Rc::clone(f),
                told,
                made: made.clone(),
                partial,
                work,
            });
        }
        Ok(made)
    }

    /// The level whose cells are the rows of `f`, each its own, where the values of `of` in them may be another level's too.
    fn level_now(&self, of: Of, f: &Rc<Frame>) -> Option<Now> {
        let l = self.finer.as_ref()?;
        let now = l.now.as_ref()?;
        let fixed = match of {
            Of::At(x) => l.fixed.contains(&x),
            Of::Agg(..) => true,
        };
        if !fixed || f.n == 0 || f.n != now.cells.n || (l.left == 0 && l.kept.is_empty()) {
            return None;
        }
        let own = match self.map(f, &now.cells) {
            Ok(None) => true,
            Ok(Some(m)) => m.iter().enumerate().all(|(i, r)| i == *r as usize),
            Err(_) => false,
        };
        own.then(|| now.clone())
    }

    /// The tables whose filters say something of what `needs` says is read, under those of `f`.
    fn tables_told(&mut self, needs: &Needs, f: &Rc<Frame>) -> Out<TablesTold> {
        if needs.context.is_none() || needs.anywhere {
            return Ok(TablesTold(needs.context.is_some(), Vec::new()));
        }
        let mut told = Vec::new();
        for t in &needs.tabs {
            let to = self.eng.reach(&f.ctx.base, *t)?;
            told.resize(to.len().max(told.len()).max(t.saturating_add(1)), false);
            told.iter_mut().zip(to.iter()).for_each(|(a, b)| *a |= *b);
            if let Some(own) = told.get_mut(*t) {
                *own = true;
            }
        }
        Ok(TablesTold(false, told))
    }

    /// Whether a filter on the column `c` is one on `tables`.
    fn tells(&self, tables: &TablesTold, c: ColId) -> bool {
        let own = |t: TabId| tables.1.get(t) == Some(&true);
        tables.0 || self.eng.col_table(c).is_ok_and(own)
    }

    /// What the values of an expression that depends on `needs` depend on in the rows of `f`; `None`: on more than is compared here.
    fn told_of(&mut self, needs: &Needs, f: &Rc<Frame>) -> Out<Option<Told>> {
        let needs = &self.needs_written(f, needs);
        if needs.shown || needs.framed || !needs.rows.is_empty() || !needs.whole.is_empty() {
            return Ok(None);
        }
        let Some(home) = self.finer.as_ref().map(|l| Rc::clone(&l.home)) else {
            return Ok(None);
        };
        let ctx = Rc::clone(&f.ctx);
        let read = self.tables_told(needs, f)?;
        let none = HashSet::new();
        let gone = needs.context.as_ref().unwrap_or(&none);
        let mut by = Vec::new();
        for b in ctx.by.iter().filter(|b| !b.within(gone)) {
            if !self.tells(&read, b.col) {
                continue;
            }
            if b.none.is_some() || b.cols.is_some() {
                return Ok(None);
            }
            let map = self.map(f, &b.at)?;
            by.push((b.col, self.moved(&b.codes, &map)?));
        }
        if ctx
            .rowed
            .iter()
            .any(|r| r.cols.iter().any(|c| self.tells(&read, *c)))
        {
            return Ok(None);
        }
        let mut among = Vec::new();
        for a in ctx.among.iter().filter(|a| !a.cols.is_subset(gone)) {
            if self.tells(&read, a.col) {
                let map = self.map(f, &a.at)?;
                among.push(Listed {
                    col: a.col,
                    of: self.moved(&a.of, &map)?,
                    lists: Rc::clone(&a.lists),
                    cols: Rc::clone(&a.cols),
                    led: a.led,
                });
            }
        }
        let mut when = Vec::new();
        for w in &ctx.when {
            if self.tells(&read, w.col) {
                let map = self.map(f, &w.at)?;
                when.push((w.col, w.op, self.at(&w.value, &map)?));
            }
        }
        let mut slots = Vec::new();
        for s in &needs.slots {
            // (what is defined around the levels is one for all of them)
            let around = |at: &Rc<Frame>| Rc::ptr_eq(at, &home) || Rc::ptr_eq(at, &self.top);
            match self.slots.get(*s).and_then(Option::as_ref) {
                Some(Held::Column(at, _) | Held::Tables(at, _) | Held::Later(at, ..)) if around(at) => {}
                Some(Held::Column(at, c)) => {
                    let (at, c) = (Rc::clone(at), c.clone());
                    let map = self.map(f, &at)?;
                    slots.push((*s, self.at(&c, &map)?));
                }
                _ => return Ok(None),
            }
        }
        let mut filters = Vec::with_capacity(ctx.base.filters.len());
        for x in ctx.base.filters.iter().chain(&ctx.links) {
            filters.push(self.eng.filter_fp(x)?);
        }
        Ok(Some(Told {
            by,
            among,
            when,
            slots,
            base: (filters, rel_key(&ctx.base), ctx.base.applied.clone()),
        }))
    }

    /// The values of `k`, of a finer level, given for the rows of `f`, the cells of the level `now`, that depend on `told`.
    fn made_of_finer(
        &mut self,
        k: &Kept,
        x: Option<&X>,
        (now, told): (&Now, &Told),
        f: &Rc<Frame>,
    ) -> Out<Option<(Column, Option<Partial>)>> {
        let had = &k.told;
        let kinds = |t: &Told| t.when.iter().map(|(c, op, _)| (*c, *op)).collect::<Vec<_>>();
        let slots = |t: &Told| t.slots.iter().map(|(s, _)| *s).collect::<Vec<_>>();
        let finer = now.cols.iter().all(|c| k.level.cols.contains(c));
        if !finer || had.base != told.base || kinds(had) != kinds(told) || slots(had) != slots(told) {
            return Ok(None);
        }
        // the cell of this level that each finer one is in
        let mut to = self.cells_in(&k.level, now)?;
        self.step(to.len(), to.len().saturating_mul(4))?;
        let mut rolled = Vec::new();
        for (c, codes) in &had.by {
            match told.by.iter().find(|(x, _)| x == c) {
                Some((_, own)) if same_codes(codes, own, &to) => {}
                Some(_) => return Ok(None),
                // (the level's own column, not one of the same name that a `CALCULATE` gave a value)
                None if !now.cols.contains(c) => {
                    let own = k.level.cols.iter().position(|x| x == c);
                    match own.and_then(|i| k.level.codes.get(i)) {
                        Some(own) if own == codes => rolled.push(*c),
                        _ => return Ok(None),
                    }
                }
                None => return Ok(None),
            }
        }
        if had.among.len() != told.among.len()
            || !had
                .among
                .iter()
                .zip(&told.among)
                .all(|(a, b)| same_lists(a, b, &to))
        {
            return Ok(None);
        }
        let known = |(c, _): &(ColId, Codes)| had.by.iter().any(|(x, _)| x == c);
        let when = |(a, b): (&(ColId, &str, Column), &(ColId, &str, Column))| same_values(&a.2, &b.2, &to);
        let slot = |(a, b): (&(Slot, Column), &(Slot, Column))| same_values(&a.1, &b.1, &to);
        if !told.by.iter().all(known)
            || !had.when.iter().zip(&told.when).all(when)
            || !had.slots.iter().zip(&told.slots).all(slot)
        {
            return Ok(None);
        }
        if rolled.is_empty() {
            return self.the_same(k, &to, f);
        }
        let Some(sums) = self.adds_up((k, x), &rolled, f)? else {
            return Ok(None);
        };
        let reading = self
            .eng
            .rows(sums.home)?
            .div_ceil(super::super::super::SCANNED_PER_VISIT);
        if k.work < READINGS.saturating_mul(reading as u64) {
            return Ok(None);
        }
        // (cells that differ by a column that tells nothing have the same rows: one of them is added)
        if rolled.len().saturating_add(now.cols.len()) < k.level.cols.len() {
            let own = |(c, _): &(&ColId, &Codes)| rolled.contains(c);
            let own: Vec<&Codes> = (k.level.cols.iter().zip(&k.level.codes))
                .filter(own)
                .map(|(_, codes)| codes)
                .collect();
            let mut met = HashSet::with_capacity(to.len());
            for (i, t) in to.iter_mut().enumerate().filter(|(_, t)| **t != NONE) {
                let key: Vec<u32> = own.iter().map(|k| k.get(i).copied().unwrap_or(0)).collect();
                if !met.insert((*t, key)) {
                    *t = NONE;
                }
            }
        }
        let Sums { of, whole, .. } = sums;
        let made = match &k.partial {
            Some(p) => {
                let p = p.merged(of, &to, f.n);
                Some((p.told(of), Some(p)))
            }
            None => added(of, whole, &k.made, &to, f.n).map(|made| (made, None)),
        };
        // (before the rows are counted)
        if made.is_none() {
            return Ok(None);
        }
        // (a combination that rows have may not be one of the cells)
        let (parts, all) = (self.rows_seen(&sums, &k.at)?, self.rows_seen(&sums, f)?);
        let (Some(parts), Some(all)) = (parts, all) else {
            return Ok(None);
        };
        let mut together = vec![0f64; f.n];
        for (x, t) in parts.iter().zip(&to) {
            if let Some(n) = together.get_mut(*t as usize) {
                *n += x;
            }
        }
        if together != all {
            return Ok(None);
        }
        #[cfg(test)]
        if made.is_some() {
            hit(1);
        }
        Ok(made)
    }

    /// The values of `k` where nothing they depend on is rolled up: those of any finer cell of each.
    fn the_same(&mut self, k: &Kept, to: &[u32], f: &Rc<Frame>) -> Out<Option<(Column, Option<Partial>)>> {
        let mut one = vec![NONE; f.n];
        for (i, t) in to.iter().enumerate() {
            if let Some(slot) = one.get_mut(*t as usize).filter(|s| **s == NONE) {
                *slot = row_number(i);
            }
        }
        if one.contains(&NONE) {
            return Ok(None);
        }
        #[cfg(test)]
        hit(0);
        let partial = k.partial.as_ref().map(|p| p.at(&one));
        Ok(Some((self.at(&k.made, &Some(Arc::new(one)))?, partial)))
    }

    /// The cell of the level `now` that each one of `finer` is in; [`NONE`]: in none.
    fn cells_in(&mut self, finer: &Now, now: &Now) -> Out<Vec<u32>> {
        let n = finer.cells.n;
        if now.cols.is_empty() {
            return Ok(vec![0; n]);
        }
        self.step(
            n.saturating_add(now.cells.n),
            now.cells
                .n
                .saturating_mul(now.cols.len().saturating_add(6))
                .saturating_mul(4),
        )?;
        let mut places: HashMap<Vec<u32>, u32> = HashMap::with_capacity(now.cells.n);
        let key = |codes: &[&Codes], i: usize| -> Vec<u32> {
            codes.iter().map(|k| k.get(i).copied().unwrap_or(0)).collect()
        };
        let own: Vec<&Codes> = now.codes.iter().collect();
        for i in 0..now.cells.n {
            places.insert(key(&own, i), row_number(i));
        }
        let of = |c: &ColId| finer.codes.get(finer.cols.iter().position(|x| x == c)?);
        let Some(theirs) = now.cols.iter().map(of).collect::<Option<Vec<_>>>() else {
            return refuse("a level of other columns");
        };
        let place = |i: usize| places.get(&key(&theirs, i)).copied().unwrap_or(NONE);
        Ok((0..n).map(place).collect())
    }

    /// How the values of `k` add up over the columns `rolled`: each row it goes through leads to one value of these columns, which nothing it
    /// computes for a row reads. `None`: they do not.
    fn adds_up(&mut self, (k, x): (&Kept, Option<&X>), rolled: &[ColId], f: &Rc<Frame>) -> Out<Option<Sums>> {
        let mut inner = Needs::default();
        let (mut own, mut blank) = (HashSet::new(), false);
        let (of, whole, home) = match (k.of, x) {
            (Of::Agg(agg, c), _) => {
                let of = match agg {
                    Agg::Sum => "SUMX",
                    Agg::Avg => "AVERAGEX",
                    Agg::Min => "MINX",
                    Agg::Max => "MAXX",
                    Agg::Count | Agg::CountRows => "COUNTX",
                    _ => return Ok(None),
                };
                let whole = self.eng.col_type(c) == Some(bicraft_model::DataType::Int64);
                (of, whole, Some(self.eng.col_table(c)?))
            }
            (_, Some(X::Count(t))) => (
                "COUNTROWS",
                true,
                self.goes_through(t, &mut inner, (&mut own, &mut blank), 0)?,
            ),
            (_, Some(X::Iter(of, t, rows, body))) => {
                if !["SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX", "COUNTAX"].contains(of) {
                    return Ok(None);
                }
                inner.own_rows.insert(*rows);
                own.insert(*rows);
                self.needs_x(body, &HashSet::new(), &mut inner);
                let whole = self.whole.contains(rows);
                (
                    *of,
                    whole,
                    self.goes_through(t, &mut inner, (&mut own, &mut blank), 0)?,
                )
            }
            _ => return Ok(None),
        };
        let Some(home) = home else {
            return Ok(None);
        };
        let sums = Sums {
            of,
            whole,
            home,
            blank: blank && self.eng.has_blank_row(home)?,
        };
        inner.settle();
        let base = k.at.ctx.base.child();
        for c in rolled {
            if self.led(&base, home, *c)?.is_none() {
                return Ok(None);
            }
        }
        // (a table of a variable is held where this level asks)
        let inner = self.needs_written(f, &inner);
        if self.reads_one_of(&inner, rolled, k)?.is_empty() {
            return Ok(Some(sums));
        }
        // (or only where the row is a filter itself, which leads to one value of them)
        let mut keys = Vec::new();
        for c in self.eng.value_cols(home) {
            // (none is computed for it: a calculated column would need itself)
            if !self.eng.not_computed(c) && self.eng.row_each(c)? {
                keys.push(c);
            }
        }
        let Some(key) = keys.first().copied() else {
            return Ok(None);
        };
        self.goes_within = Some(Within {
            rows: own,
            home,
            keys,
            implied: rolled.to_vec(),
        });
        let mut inner = Needs::default();
        let through = match x {
            Some(X::Count(t)) => self.goes_through(t, &mut inner, (&mut HashSet::new(), &mut false), 0),
            Some(X::Iter(_, t, rows, body)) => {
                inner.own_rows.insert(*rows);
                self.needs_x(body, &HashSet::new(), &mut inner);
                self.goes_through(t, &mut inner, (&mut HashSet::new(), &mut false), 0)
            }
            _ => Ok(None),
        };
        self.goes_within = None;
        if through?.is_none() || inner.anywhere {
            return Ok(None);
        }
        inner.settle();
        let inner = self.needs_written(f, &inner);
        if inner.anywhere || !self.reads_one_of(&inner, rolled, k)?.is_empty() {
            return Ok(None);
        }
        // (what is read there leads to these columns by the row alone)
        for t in inner.tabs {
            let reach = self.eng.reach(&base, t)?;
            for c in rolled {
                let told = reach.get(self.eng.col_table(*c)?) == Some(&true);
                if told
                    && t != home
                    && (self.led(&base, t, *c)?.is_none() || self.led(&base, t, key)?.is_none())
                {
                    return Ok(None);
                }
            }
        }
        Ok(Some(sums))
    }

    /// Those of the columns `rolled` whose filters in the cells of `k` what depends on `needs` reads.
    fn reads_one_of(&mut self, needs: &Needs, rolled: &[ColId], k: &Kept) -> Out<Vec<ColId>> {
        let read = self.tables_told(needs, &k.at)?;
        let gone = needs.context.as_ref();
        let of = |c: &&ColId| self.tells(&read, **c) && gone.is_none_or(|g| !g.contains(*c));
        Ok(rolled.iter().filter(of).copied().collect())
    }

    /// The table whose rows, each once, the rows of `t` are, some left out; adds what its conditions and columns read to `n`, and
    /// the numbers its rows have there to `own`; `with`: the row that those without a match lead to may be one of them.
    fn goes_through(
        &mut self,
        t: &T,
        n: &mut Needs,
        (own, with): (&mut HashSet<Rows>, &mut bool),
        depth: usize,
    ) -> Out<Option<TabId>> {
        let Some(d) = depth.checked_add(1).filter(|d| *d < 64) else {
            return Ok(None);
        };
        Ok(match t {
            // (its blank row is counted with the others: [`Run::rows_seen`])
            T::Model(home, blank) => {
                *with |= *blank;
                (!(*blank && self.eng.hides_blank(*home))).then_some(*home)
            }
            // (the values of a key are its rows)
            T::Values(c, blank) => {
                let home = self.eng.col_table(*c)?;
                *with |= *blank;
                (!self.eng.hides_blank(home) && self.eng.row_each(*c)?).then_some(home)
            }
            T::Filter(t, r, xs) | T::Select(t, r, _, xs) => {
                n.own_rows.insert(*r);
                own.insert(*r);
                xs.iter().for_each(|x| self.needs_x(x, &HashSet::new(), n));
                self.goes_through(t, n, (own, with), d)?
            }
            _ => None,
        })
    }

    /// The rows that `sums` goes through in each row of `f`, the conditions that compare with its values apart; `None`: they are not told.
    fn rows_seen(&mut self, sums: &Sums, f: &Rc<Frame>) -> Out<Option<Vec<f64>>> {
        let Some(c) = self.eng.value_cols(sums.home).first().copied() else {
            return Ok(None);
        };
        let mut ctx = f.ctx.child();
        ctx.when.clear();
        ctx.among.clear();
        let plain = Frame::new(f.n, Some((Rc::clone(f), None)), Rc::new(ctx));
        let made = self.aggregated(Agg::CountRows, c, &plain)?;
        let blank = match sums.blank {
            true => self.sees_blank(&plain, sums.home)?,
            false => Vec::new(),
        };
        let one = |i: usize| {
            let own = f64::from(u8::from(blank.get(i) == Some(&true)));
            match made.read(i).ok()?.as_ref() {
                V::Blank => Some(own),
                V::Num(x) => Some(x + own),
                _ => None,
            }
        };
        Ok((0..f.n).map(one).collect())
    }
}
