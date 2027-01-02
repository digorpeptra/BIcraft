//! The first rows of a grouping in the order of its own columns, in the plan by blocks (`docs/dev/engine.md`, "The
//! first rows of many groups"): the cells of the first values of these columns are made alone, then those of more of
//! them while fewer
//! cells than asked have a value. Which values, and how many at a time, is the rule the evaluator has (`preview_eval_leading.rs`).
//!
//! What is cut is the list of the cells. The filters that list them are no filters of the cells: a value under `ALL`, or over another
//! period, is what it is in the whole grouping. A scan by the columns these filters are on reads the rows of its cells alone.
//!
//! Role: group row cell (fast-path)

use super::super::super::leading::near::ByRows;
use super::super::super::leading::{self, Alone, Cut, Grouping, MOST_ASKED, Maker, blind};
use super::super::super::storage::cells::CellItem;
use super::super::super::storage::fewrows::Left;
use super::super::plan::{Cells, Level};
use super::super::wants_memory;
use super::cells::{First, Of, TOO_WIDE};
use super::*;

/// The parts of a level of `c`, as they are made.
struct Made<'m, 'r, 'c, 'a> {
    run: &'m mut Run<'r, 'c, 'a>,
    c: &'m Cells,
    l: &'m Level,
    base: &'m FCtx,
    first: First<'m>,
    f: &'m Rc<Frame>,
    parts: Vec<Rel>,
    rows: usize,
}

impl<'c, 'a> Maker<'c, 'a> for Made<'_, '_, 'c, 'a> {
    type Stop = Stop;

    fn eng(&mut self) -> &mut Engine<'c, 'a> {
        self.run.eng
    }

    fn made(&self) -> usize {
        self.rows
    }

    fn part(&mut self, cut: &Cut, fc: &FCtx, rows: Option<Left>) -> Out<()> {
        #[cfg(test)]
        PARTS.with(|n| n.set(n.get().saturating_add(1)));
        // (what is made ready of rows read alone is the evaluator's store, whoever asks it)
        if let (Some(mut rows), Some(Alone { groups, aggs, .. })) = (rows, &cut.alone) {
            self.run.eng.lead(&mut rows, fc, groups, aggs)?;
        }
        let some = fc.filters.get(self.base.filters.len()..).unwrap_or(&[]).to_vec();
        let first = Some(First {
            take: cut.take.saturating_sub(self.rows),
            ..self.first
        });
        // (one scan makes every group: its filters are the question's own)
        let (read, of) = match cut.crossed() {
            Some(apart) => {
                #[cfg(test)]
                CROSSED.with(|n| n.set(n.get().saturating_add(1)));
                (Vec::new(), Of::Crossed(&some, apart))
            }
            None => (some.clone(), Of::Some(&some)),
        };
        let was = std::mem::replace(&mut self.run.some, read);
        let made = self
            .run
            .level_of(self.c, self.l, self.base.child(), of, first, self.f);
        self.run.some = was;
        self.run.eng.led = None;
        let (mut rel, err) = made?;
        if err.is_some() {
            return refuse(FAILS);
        }
        if let Some((own, tests)) = self.first.kept {
            rel = self.run.meeting(rel, own, tests, self.f)?;
        }
        self.rows = self.rows.saturating_add(rel.n);
        self.parts.push(rel);
        Ok(())
    }
}

impl Made<'_, '_, '_, '_> {
    /// Makes the cells of the values `codes` of `on`.
    fn of_values(&mut self, cut: &Cut, on: ColId, codes: &[u32]) -> Out<()> {
        let eng = &mut *self.run.eng;
        let mut some = self.base.child();
        some.filters.push(eng.codes_filter(on, codes)?);
        let rows = match &cut.alone {
            Some(a) => {
                let all = eng.rows(a.table)?;
                let left = eng.rows_left(a.table, self.base, Some((on, codes)))?;
                left.filter(|left| leading::few_left(left.len() as u64, all))
            }
            None => None,
        };
        // (each part gives its own first ones)
        let made = std::mem::replace(&mut self.rows, 0);
        let part = self.part(cut, &some, rows);
        self.rows = self.rows.saturating_add(made);
        part
    }

    /// The least that a value may be to be among the first of the cells made, by their column `at`; `None`: these are too few, or
    /// some of the first are no more than zero, as a cell without a value is.
    fn least_wanted(&mut self, at: usize) -> Out<Option<f64>> {
        let mut found = Vec::new();
        for rel in &self.parts {
            let Some((xs, blank)) = rel.cols.get(at).and_then(|c| doubles(c, rel.n)) else {
                return Ok(None);
            };
            let shown = |i: usize| blank.as_ref().is_none_or(|b| b.get(i) != Some(&true));
            found.extend(
                xs.into_iter()
                    .enumerate()
                    .filter(|(i, _)| shown(*i))
                    .map(|(_, x)| x),
            );
        }
        let Some(last) = self.first.take.checked_sub(1).filter(|last| *last < found.len()) else {
            return Ok(None);
        };
        let least = *found.select_nth_unstable_by(last, |a, b| b.total_cmp(a)).1;
        // (two sums that differ by their last digit are one place)
        Ok((least > 0.0).then_some(least * (1.0 - 1.0e-9)))
    }
}

/// Values of the column for each of those whose cells are made, fewest: past that the whole grouping costs as little.
const FEW_VALUES: usize = crate::preview::limit(4, 1);

/// How many times more of the largest values are taken.
const BY_VALUE: usize = 3;

/// A cell is an error after all: which one is told is for the whole grouping to say.
const FAILS: &str = "an error among the first groups";

impl Run<'_, '_, '_> {
    /// The rows of the level `l` of `c`, under `base`, that hold the first ones by `keys`, the places of its columns: those of the first
    /// values of the grouping columns they begin with. `None`: other keys, values of which some may be an error, or the whole costs no
    /// more.
    pub(super) fn leading_cells(
        &mut self,
        c: &Cells,
        l: &Level,
        base: &FCtx,
        first: First<'_>,
        f: &Rc<Frame>,
    ) -> Out<Option<Rel>> {
        let First { keys, take, kept } = first;
        if take == 0 || take as f64 > MOST_ASKED || !self.eng.groups.is_empty() {
            return Ok(None);
        }
        let rolled = |i: &usize| l.rolled.contains(i);
        let flags = c.groups.len()..c.groups.len().saturating_add(c.flags.len());
        let mut by = Vec::with_capacity(keys.len());
        // (the place of the value the rows are ordered by, from the largest)
        let mut value = None;
        for (i, desc) in keys {
            // (one value in the whole level)
            if rolled(i) || flags.contains(i) {
                continue;
            }
            match c.groups.get(*i) {
                Some(g) => by.push((*g, *desc)),
                None => {
                    value = Some((*i, *desc));
                    break;
                }
            }
        }
        if by.is_empty() && value.is_none() {
            return Ok(None);
        }
        let groups: Vec<ColId> = (0..)
            .zip(&c.groups)
            .filter(|(i, _)| !rolled(i))
            .map(|(_, g)| *g)
            .collect();
        // (a few pages of groups are made whole: no column is made ready to know more)
        if self.eng.most_groups(&groups)? < leading::pages(take) {
            return Ok(None);
        }
        if !self.eng.can_follow(c.written.iter().map(CellItem::Expr)) {
            return Ok(None);
        }
        let env = self.env.clone();
        let (mut direct, mut unmoved) = (true, true);
        for e in &c.written {
            direct = direct && self.eng.direct_agg(e, &env, 0).is_some();
            unmoved = unmoved && self.eng.unmoved(e, &env, &mut Vec::new(), 0);
            if !unmoved && !self.eng.shows_no_error(e, &env, &mut Vec::new(), 0)? {
                return Ok(None);
            }
        }
        let counted = c.written.iter().zip(&c.ignored).filter(|(_, i)| !**i);
        let g = Grouping {
            groups: &groups,
            by,
            items: c.written.iter().collect(),
            counted: counted.map(|(e, _)| e).collect(),
            direct,
            unmoved,
            kept: kept.is_some(),
            total: false,
            crossed: true,
        };
        if g.counted.is_empty() || self.whole_is_near(&g, base)? {
            return Ok(None);
        }
        let refused = self.eng.mem.refused;
        let before = self.holding();
        let made = match value.filter(|_| g.by.is_empty()) {
            Some(by) => match self.parts_by_rows((c, l), base, &g, (first, by), f) {
                Ok(None) if by.1 => self.parts_by_value((c, l), base, g, (first, by.0), f),
                made => made,
            },
            None => self.first_parts((c, l), base, g, first, f),
        };
        match made {
            // (no room for what these steps hold, or an error: the whole has ways of its own)
            Err(Stop::Refused(FAILS | TOO_WIDE)) => {}
            Err(Stop::Failed(e)) if wants_memory(&e) => self.eng.mem.refused = refused,
            made => return made,
        }
        self.let_go(before)?;
        Ok(None)
    }

    /// Whether every group is made as soon as the first ones are found: sums by one column of the rows' own table, where the scan that
    /// counts the rows of each value costs what that of the sums does; or a filter that lists the groups, several of their columns
    /// together.
    fn whole_is_near(&mut self, g: &Grouping<'_>, base: &FCtx) -> Out<bool> {
        let lists = |f: &Filter| {
            let of = f.cols.iter().filter(|c| g.groups.contains(c));
            matches!(f.kind, FKind::Together(_)) && of.count() > 1
        };
        if base.filters.iter().any(lists) {
            return Ok(true);
        }
        let ([c], true, false) = (g.groups, g.direct && !g.by.is_empty(), g.kept) else {
            return Ok(false);
        };
        let of = self.eng.col_table(*c)?;
        let env = self.env.clone();
        for e in &g.items {
            match self.eng.direct_agg(e, &env, 0) {
                Some((_, v)) if self.eng.col_table(v)? == of => {}
                _ => return Ok(false),
            }
        }
        Ok(true)
    }

    fn first_parts(
        &mut self,
        (c, l): (&Cells, &Level),
        base: &FCtx,
        g: Grouping<'_>,
        first: First<'_>,
        f: &Rc<Frame>,
    ) -> Out<Option<Rel>> {
        let env = self.env.clone();
        let Some((cut, _, enough)) = self.eng.cut_of(g, &env, base, first.take)? else {
            return Ok(None);
        };
        if !self.eng.all_within(c.written.iter(), &env)? {
            return Ok(None);
        }
        let mut made = Made {
            run: self,
            c,
            l,
            base,
            first,
            f,
            parts: Vec::new(),
            rows: 0,
        };
        let read = leading::leading(&mut made, &cut, 0, base, None, enough)?;
        let parts = made.parts;
        if !read {
            return Ok(None);
        }
        self.in_one(parts)
    }

    /// The rows of the parts of a grouping, in one.
    fn in_one(&mut self, mut parts: Vec<Rel>) -> Out<Option<Rel>> {
        bicraft_env::timings::mark("query: first groups");
        #[cfg(test)]
        LEADING.with(|n| n.set(n.get().saturating_add(1)));
        Ok(match parts.len() {
            0 => None,
            1 => parts.pop(),
            _ => Some(self.one_after_another(&parts)?),
        })
    }

    /// [`Run::first_parts`] from the least or the largest (`desc`) value of the column at the place `at`, where the rows of the least or
    /// the largest numbers tell the groups it is in ([`Engine::groups_near`]).
    fn parts_by_rows(
        &mut self,
        (c, l): (&Cells, &Level),
        base: &FCtx,
        g: &Grouping<'_>,
        (first, (at, desc)): (First<'_>, (usize, bool)),
        f: &Rc<Frame>,
    ) -> Out<Option<Rel>> {
        let before = c.groups.len().saturating_add(c.flags.len());
        let env = self.env.clone();
        let written = at.checked_sub(before).and_then(|i| c.written.get(i));
        let (Some(value), true) = (written, env.is_empty()) else {
            return Ok(None);
        };
        let items = g.counted.iter().map(|e| CellItem::Expr(e));
        let behind = self.eng.rows_behind(items, &env, base, g.groups);
        let Some([t]) = behind.as_deref() else {
            return Ok(None);
        };
        if !self.eng.all_within(c.written.iter(), &env)? {
            return Ok(None);
        }
        let alone = matches!(g.counted.as_slice(), [one] if std::ptr::eq(*one, value));
        let all: Vec<CellItem<'_>> = g.items.iter().map(|e| CellItem::Expr(e)).collect();
        let own = self.eng.of_own_rows(&all)?;
        let mut near = ByRows::new(first.take, desc, alone);
        // (what orders the rows of one value)
        let after = first.keys.iter().skip_while(|(i, _)| *i != at).nth(1);
        near.then = after.and_then(|(i, desc)| Some((*c.groups.get(*i)?, *desc)));
        loop {
            let item = CellItem::Expr(value);
            let Some(found) = self.eng.groups_near(&mut near, item, *t, g.groups, base)? else {
                return Ok(None);
            };
            let (some, mut under) = (found.columns, base.child());
            if own {
                under.filters.extend(some.iter().cloned().chain(found.rows));
            }
            let was = std::mem::replace(&mut self.some, some.clone());
            let of = Of::These(&found.combos, &some);
            let made = self.level_of(c, l, under, of, Some(first), f);
            self.some = was;
            let (mut rel, err) = made?;
            if err.is_some() {
                return refuse(FAILS);
            }
            if let Some((own, tests)) = first.kept {
                rel = self.meeting(rel, own, tests, f)?;
            }
            let Some((xs, blank)) = rel.cols.get(at).and_then(|c| doubles(c, rel.n)) else {
                return Ok(None);
            };
            let shown = |i: usize| blank.as_ref().is_none_or(|b| b.get(i) != Some(&true));
            let mut found: Vec<f64> = (0..rel.n)
                .filter(|i| shown(*i))
                .filter_map(|i| xs.get(i).copied())
                .collect();
            let last = match first.take.checked_sub(1).filter(|last| *last < found.len()) {
                Some(last) => {
                    let by = |a: &f64, b: &f64| if desc { b.total_cmp(a) } else { a.total_cmp(b) };
                    Some(*found.select_nth_unstable_by(last, by).1)
                }
                None => None,
            };
            if last.is_some_and(|x| near.holds(x)) {
                return self.in_one(vec![rel]);
            }
            near.again(last);
        }
    }

    /// [`Run::first_parts`] from the largest value of the column at the place `at`. The value of all the rows that have one value of a grouping
    /// column (the greatest of theirs, for an average) bounds those of the cells that have it: the cells of the largest ones are made, then those of the others that
    /// may still hold one among the first.
    fn parts_by_value(
        &mut self,
        (c, l): (&Cells, &Level),
        base: &FCtx,
        g: Grouping<'_>,
        (first, at): (First<'_>, usize),
        f: &Rc<Frame>,
    ) -> Out<Option<Rel>> {
        let before = c.groups.len().saturating_add(c.flags.len());
        let env = self.env.clone();
        let written = at.checked_sub(before).and_then(|i| c.written.get(i));
        let Some((agg, v)) = written.and_then(|e| self.eng.direct_agg(e, &env, 0)) else {
            return Ok(None);
        };
        let Some((cut, by)) = self.eng.cut_by_value(g, (agg, v), &env, base, first.take)? else {
            return Ok(None);
        };
        if !self.eng.all_within(c.written.iter(), &env)? {
            return Ok(None);
        }
        let card = self.eng.col(by.over)?.values.len();
        let all = Combos::filled(1, card, |row, codes| {
            codes.iter_mut().for_each(|c| *c = row_number(row));
        });
        self.step(card, card.saturating_mul(16))?;
        let most = self.of_combos((leading::bound_of(agg), v), base, &[by.over], &all)?;
        if most.fails() {
            return Ok(None);
        }
        let Some((most, _)) = doubles(&most, card) else {
            return Ok(None);
        };
        let mut made = Made {
            run: self,
            c,
            l,
            base,
            first,
            f,
            parts: Vec::new(),
            rows: 0,
        };
        // (as many values as cells wanted, of which some are cut in several)
        let mut wanted = first.take.saturating_mul(2).min(card);
        let mut under = f64::INFINITY;
        for _ in 0..BY_VALUE {
            let mut largest: Vec<f64> = most.iter().copied().filter(|x| *x > 0.0 && *x < under).collect();
            if largest.is_empty() {
                break;
            }
            let last = wanted.min(largest.len()).saturating_sub(1);
            let mut from = *largest.select_nth_unstable_by(last, |a, b| b.total_cmp(a)).1;
            // (what the cells made so far leave to be found)
            let least = made.least_wanted(at)?;
            if let Some(least) = least {
                if least >= under {
                    break;
                }
                from = least;
            }
            let codes: Vec<u32> = (0u32..)
                .zip(&most)
                .filter(|(_, x)| **x >= from && **x < under)
                .map(|(code, _)| code)
                .collect();
            if codes.len() > card / FEW_VALUES {
                return Ok(None);
            }
            if !codes.is_empty() {
                made.of_values(&cut, by.on, &by.lead(codes))?;
            }
            (under, wanted) = (from, wanted.saturating_mul(8));
            if least.is_some() {
                break;
            }
        }
        let enough = made.least_wanted(at)?.is_some_and(|least| least >= under);
        let parts = made.parts;
        match enough {
            true => {
                #[cfg(test)]
                BY_BOUND.with(|n| n.set(n.get().saturating_add(1)));
                self.in_one(parts)
            }
            false => Ok(None),
        }
    }

    /// The rows of `rel`, numbered `own` in the conditions `tests`, that meet all of these.
    fn meeting(&mut self, rel: Rel, own: Rows, tests: &[X], f: &Rc<Frame>) -> Out<Rel> {
        let n = rel.n;
        let (inner, t) = self.opened(Tables::one(rel), own, f, &Needs::default())?;
        let mut held = vec![true; n];
        for x in tests {
            let c = self.scalar(x, &inner)?;
            let (picked, err) = self.kept(&c, n)?;
            if err.is_some() {
                return refuse(FAILS);
            }
            let Some(picked) = picked else { continue };
            let mut met = vec![false; n];
            for i in picked.iter() {
                if let Some(m) = met.get_mut(*i as usize) {
                    *m = true;
                }
            }
            held.iter_mut().zip(met).for_each(|(h, m)| *h &= m);
        }
        let rows: Vec<u32> = (0u32..).zip(held).filter(|(_, h)| *h).map(|(i, _)| i).collect();
        self.rel_at(&t.rel, &Some(Arc::new(rows)))
    }

    /// The filters under which the store is asked for `agg(c)` in the cells `combos` of `cols`: with those that list the cells,
    /// where these say nothing more of the cells than they are. `None`: `base` alone.
    pub(super) fn read_for(
        &self,
        (agg, c): (Agg, ColId),
        base: &FCtx,
        cols: &[ColId],
        combos: &Combos,
    ) -> Option<FCtx> {
        let holds = |f: &Filter| {
            let on = f.cols.first().copied();
            let kept = |code: u32| match &f.kind {
                FKind::Codes(kept) => kept.get(code as usize) == Some(&true),
                FKind::Code(k) => *k == code,
                _ => false,
            };
            match cols.iter().position(|x| Some(*x) == on) {
                Some(at) => combos
                    .iter()
                    .all(|combo| combo.get(at).is_some_and(|code| kept(*code))),
                // (every value of the column aggregated: the rows without one change nothing)
                None => {
                    let all = |kept: &[bool]| matches!(kept, [false, rest @ ..] if !rest.contains(&false));
                    on == Some(c) && blind(agg) && matches!(&f.kind, FKind::Codes(k) if all(k))
                }
            }
        };
        let some: Vec<Filter> = self.some.iter().filter(|f| holds(f)).cloned().collect();
        if some.is_empty() {
            return None;
        }
        let mut read = base.child();
        read.filters.extend(some);
        Some(read)
    }
}

#[cfg(test)]
thread_local! {
    /// How many groupings were answered from the first values of their columns on this thread, and the parts they were made in.
    static LEADING: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static PARTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static CROSSED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static BY_BOUND: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Groupings answered from some of their cells so far on this thread, the parts these were made in, those that were in the
/// order of a value, and the parts whose rows one scan of every group gives.
#[cfg(test)]
pub(in crate::preview::general::batch) fn leading_hits() -> [usize; 4] {
    [&LEADING, &PARTS, &BY_BOUND, &CROSSED].map(|n| n.with(std::cell::Cell::get))
}
