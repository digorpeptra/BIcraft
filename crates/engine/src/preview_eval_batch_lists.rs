//! Filters of the plan by blocks that keep several values for each row of a frame (`docs/batch-evaluation.md`, "Lists
//! of values"): the days of a period, the members a condition keeps, a table given to `CALCULATE`. A frame's filter context holds
//! them as lists, each once for the rows that have the same; what reads rows takes a row of the frame for each value of its list.
//!
//! Role: evaluate dax-expression filter

use bicraft_env::seams::Seam;
use std::borrow::Cow;

pub(super) use super::super::super::storage::batch_lists::Lists as Listed;
use super::super::super::storage::batch_lists::{Runs, Told};
use super::super::cols::Args;
use super::super::plan::{Keeps, keeps};
use super::rows::{Origin, Rowed, made_of};
use super::*;

/// The parts of a filter context being made.
type Filters<'f> = (
    &'f mut FCtx,
    &'f mut Vec<By>,
    &'f mut Vec<When>,
    &'f mut Vec<Among>,
    &'f mut Vec<Rowed>,
);

/// Groups of values gone through for several lists, whatever the rows.
const FEW_GROUPS: Seam = Seam::new("batch::lists::FEW_GROUPS", 1 << 16);

/// Most lists each given to the store as a filter of its own.
const APART: Seam = Seam::new("batch::lists::APART", 512);

/// Most values judged for the lists that conditions are.
const JUDGED: Seam = crate::preview::seam("batch::lists::JUDGED", 1 << 24, 1 << 10);

/// A column of the filter context of which each row sees several values.
#[derive(Clone)]
pub(super) struct Among {
    pub(super) col: ColId,
    /// The columns the filter is on: what removes one of them removes it.
    pub(super) cols: Rc<HashSet<ColId>>,
    pub(super) at: Rc<Frame>,
    pub(super) of: Arc<Vec<u32>>,
    pub(super) lists: Rc<Listed>,
    /// The rows it is made of.
    pub(super) from: Option<Origin>,
    /// The lists are of what rows lead to, also where some of its columns are no more filtered: a blank is then the one that
    /// those without a match lead to, a value of the column or not.
    pub(super) led: bool,
    pub(super) parts: MadeOf,
    /// The rows of the column's own table that the lists are, by which its columns are added up without the lists.
    pub(super) rows: Option<OwnRows>,
}

/// Rows of the table `home`, each in the table of its cell.
#[derive(Clone)]
pub(super) struct OwnRows {
    home: TabId,
    n: usize,
    rows: Map,
    cell: Map,
    count: usize,
}

impl OwnRows {
    /// Those of the tables `t`, `rows` of `home`.
    pub(super) fn new(home: TabId, rows: &Map, t: &Tables) -> OwnRows {
        OwnRows {
            home,
            n: t.rel.n,
            rows: rows.clone(),
            cell: t.cell.clone(),
            count: t.count,
        }
    }
}

/// Rows of a table, and whose each is.
pub(super) type Pairs = (Vec<u32>, Vec<u32>);

/// Lists that reach some rows, and that of each row of a frame.
pub(super) type Reaching = (Rc<Listed>, Arc<Vec<u32>>);

/// The codes of a column in the order of its values, and the place of each code.
pub(super) type Order = (Arc<Vec<u32>>, Arc<Vec<u32>>);

fn listed_once(col: ColId, order: &Arc<Vec<u32>>, places: impl Iterator<Item = Vec<u32>>) -> Listed {
    Listed::new(col, Arc::clone(order), one_after_another(places.map(runs)))
}

fn one_after_another(each: impl Iterator<Item = Vec<(u32, u32)>>) -> Runs {
    let (mut first, mut runs) = (vec![0], Vec::new());
    for r in each {
        runs.extend(r);
        first.push(row_number(runs.len()));
    }
    (first, runs)
}

/// The runs of places that `all` makes, in any order.
fn runs(mut all: Vec<u32>) -> Vec<(u32, u32)> {
    all.sort_unstable();
    let mut out: Vec<(u32, u32)> = Vec::new();
    for x in all {
        next_place(&mut out, x);
    }
    out
}

/// Adds the place `x`, none after which was added yet, to the runs `out`.
fn next_place(out: &mut Vec<(u32, u32)>, x: u32) {
    match out.last_mut() {
        Some(last) if last.1 > x => {}
        Some(last) if last.1 == x => last.1 = x.saturating_add(1),
        _ => out.push((x, x.saturating_add(1))),
    }
}

/// The runs of the places `place` of the codes in each of `count` cells, each list by itself, on every thread.
fn runs_of_codes(codes: &[u32], cell: &Map, count: usize, place: &[u32]) -> Runs {
    let of_cell = lists(cell, codes.len(), count);
    let held = |c: usize| {
        let rows = list(&of_cell, c);
        let codes = rows.iter().filter_map(|r| codes.get(*r as usize));
        let codes = codes.filter(|c| **c != NONE);
        let places = codes.filter_map(|c| place.get(*c as usize).copied());
        if rows.len().saturating_mul(MARKED.get()) < place.len() {
            return runs(places.collect());
        }
        let mut marks = vec![0u64; place.len().div_ceil(64)];
        for p in places {
            if let Some(m) = marks.get_mut((p >> 6) as usize) {
                *m |= 1 << (p & 63);
            }
        }
        let mut out = Vec::new();
        for (at, mut m) in (0u32..).step_by(64).zip(marks) {
            while m != 0 {
                next_place(&mut out, at.saturating_add(m.trailing_zeros()));
                m &= m.wrapping_sub(1);
            }
        }
        out
    };
    let made = pool::map(count, held).unwrap_or_else(|| (0..count).map(held).collect());
    one_after_another(made.into_iter())
}

/// Places of a list for one of its column's values past which they are marked, not sorted.
const MARKED: Seam = Seam::new("batch::lists::MARKED", 32);

impl Run<'_, '_, '_> {
    /// The codes of `c` in the order of its values.
    pub(super) fn ordered(&mut self, c: ColId) -> Out<Order> {
        if let Some((_, o)) = self.orders.iter().find(|(k, _)| *k == c) {
            return Ok(o.clone());
        }
        let d = self.dict(c)?;
        // (a table without a row has the blank that unmatched rows lead to all the same)
        let n = d.len().max(1);
        self.step(n, n.saturating_mul(8))?;
        let mut order: Vec<u32> = (0..n).map(row_number).collect();
        // (texts keep the order of their codes: a list of them is no period)
        if matches!(d.all().data, Data::Nums(..) | Data::Units(..)) {
            let k = places(d.all(), d.len(), self.known.lang, BlankAt::First);
            let looks = pool::Looks::default();
            order.sort_by_key(|c| {
                looks.step();
                k.get(*c as usize).copied().unwrap_or(0)
            });
        }
        let mut place = vec![0u32; n];
        for (i, c) in order.iter().enumerate().looking() {
            if let Some(p) = place.get_mut(*c as usize) {
                *p = row_number(i);
            }
        }
        let made = (Arc::new(order), Arc::new(place));
        remember(&mut self.orders, (c, made.clone()));
        Ok(made)
    }

    /// The code in `c` of each value of `v`, one of `n`; [`NONE`]: the column does not hold it.
    pub(super) fn codes_in(&mut self, c: ColId, v: &Column, n: usize) -> Out<Vec<u32>> {
        if let Data::Coded(Dict::Model(of, ..), codes) = &v.data
            && *of == c
        {
            return Ok(codes.to_vec());
        }
        let find = |r: &mut Self, all: Vec<V>| -> Out<Vec<u32>> {
            r.eng.tick(all.len())?;
            let mut out = Vec::with_capacity(all.len());
            for x in &all {
                out.push(r.eng.code_of(c, x)?.unwrap_or(NONE));
            }
            Ok(out)
        };
        match &v.data {
            Data::Coded(d, codes) => {
                let all = d.values().map(std::borrow::Cow::into_owned).collect();
                Ok(gathered(&find(self, all)?, codes))
            }
            Data::Const(x) => {
                let code = find(self, vec![x.clone()])?;
                Ok(vec![code.first().copied().unwrap_or(NONE); n])
            }
            _ => find(self, (0..n).map(|i| v.get(i).into_owned()).collect()),
        }
    }

    /// The rows of the tables `t` of `f`, as filters.
    pub(super) fn listed(
        &mut self,
        t: &Tables,
        keeps: &Keeps,
        f: &Rc<Frame>,
    ) -> Out<(Vec<Among>, Option<Rowed>)> {
        let n = t.rel.n;
        let one = match keeps {
            Keeps::Nothing => return Ok((Vec::new(), None)),
            Keeps::Rows(home) => return self.rows_filters(t, *home, &HashSet::new(), f),
            Keeps::Column(i, c) => {
                let v = self.rel_column(&t.rel, *i)?;
                let codes = Arc::new(self.codes_in(*c, &v, n)?);
                self.listed_codes((*c, HashSet::from([*c])), codes, &t.cell, t, f, None)?
            }
            Keeps::Across(_) => return refuse(ACROSS),
            Keeps::Several(home, of) => {
                let Some(u) = self.eng.unique_col(*home)? else {
                    return refuse("several columns of a table without a key as a filter");
                };
                // the rows of their table that have the values
                let m = self.eng.rows(*home)?;
                let (mut left, mut right) = (Vec::new(), Vec::new());
                for (i, c) in of {
                    let v = self.rel_column(&t.rel, *i)?;
                    left.push(Arc::new(self.codes_in(*c, &v, n)?));
                    right.push(self.row_codes(*c)?);
                }
                let codes = self.row_codes(u)?;
                // (blanks together are the row that unmatched ones lead to as well, whose key is a blank)
                // (a role may leave rows without a match and say that there is no such row)
                let blank = |i: &usize| left.iter().all(|k| k.get(*i) == Some(&0));
                let blanks: Vec<u32> = (0..n).filter(blank).map(row_number).collect();
                if (!blanks.is_empty() || self.eng.has_blank_row(*home)?) && codes.contains(&0) {
                    return refuse("several columns of a table with unmatched rows as a filter");
                }
                let (mut a, b) = self.joined((n, left), (m, right))?;
                let mut held = gathered(&codes, &b);
                held.resize(held.len().saturating_add(blanks.len()), 0);
                a.extend(blanks);
                let cell = t.cell.as_ref().map(|c| Arc::new(gathered(c, &a)));
                let cols = of.iter().map(|(_, c)| *c).collect();
                self.listed_codes((u, cols), Arc::new(held), &cell, t, f, None)?
            }
        };
        Ok((vec![one], None))
    }

    /// The codes of `col`, each in a cell of `cell`, which are the tables of `t`, as lists that filter `cols`.
    pub(super) fn listed_codes(
        &mut self,
        (col, cols): (ColId, HashSet<ColId>),
        codes: Codes,
        cell: &Map,
        t: &Tables,
        f: &Rc<Frame>,
        from: Option<Origin>,
    ) -> Out<Among> {
        let (order, place) = self.ordered(col)?;
        self.step(codes.len(), codes.len().saturating_mul(12))?;
        let (cell, count) = (cell.clone(), t.count);
        let made = Listed::later((col, order, count), move || {
            runs_of_codes(&codes, &cell, count, &place)
        });
        Ok(Among {
            col,
            cols: Rc::new(cols),
            at: Rc::clone(f),
            of: self.table_of_rows(t, f.n),
            lists: Rc::new(made),
            led: from.is_some(),
            from,
            parts: None,
            rows: None,
        })
    }

    /// The rows of the table `t` that each row of `f` sees by a filter that is some of them, the only filter of rows there is:
    /// which, whose, and the lists of the filter. `None`: there is none, or it is read as well by its lists.
    pub(super) fn own_rows(&mut self, f: &Rc<Frame>, t: TabId) -> Out<Option<(Pairs, Rc<Listed>)>> {
        let ctx = Rc::clone(&f.ctx);
        let mut of_rows = ctx.among.iter().filter_map(|a| Some((a, a.rows.as_ref()?)));
        let Some((a, own)) = of_rows.find(|(_, r)| r.home == t) else {
            return Ok(None);
        };
        let all = self.eng.rows(t)?;
        if own.n > all.min(self.most) || own.count > all {
            return Ok(None);
        }
        // (the row of `f` that each table is of, when there is one at most)
        let map = self.map(f, &a.at)?;
        let of = self.moved(&a.of, &map)?;
        let mut whose = vec![NONE; own.count];
        for (i, k) in (0u32..).zip(of.iter()).looking() {
            match whose.get_mut(*k as usize) {
                Some(w) if *w == NONE => *w = i,
                _ => return Ok(None),
            }
        }
        self.step(own.n, own.n.saturating_mul(8))?;
        let (mut rows, mut cell) = (Vec::with_capacity(own.n), Vec::with_capacity(own.n));
        let mut last = vec![NONE; own.count];
        for i in 0..own.n {
            let (r, k) = (
                super::place(&own.rows, i),
                if own.count == 1 {
                    0
                } else {
                    super::place(&own.cell, i)
                },
            );
            let (Some(last), Some(w)) = (last.get_mut(k), whose.get(k)) else {
                return Ok(None);
            };
            // (a row twice in a table, or the blank row that unmatched ones lead to)
            if r >= all || *last != NONE && *last as usize >= r {
                return Ok(None);
            }
            *last = row_number(r);
            if *w != NONE {
                rows.push(row_number(r));
                cell.push(*w);
            }
        }
        Ok(Some(((rows, cell), Rc::clone(&a.lists))))
    }

    /// Adds the list `new` to the filters of the rows of `f`, whose others are there: one value or one list for a column.
    pub(super) fn keep_among(
        &mut self,
        new: Among,
        f: &Rc<Frame>,
        by: &mut [By],
        among: &mut Vec<Among>,
    ) -> Out<()> {
        if let Some(b) = by.iter_mut().find(|b| b.col == new.col) {
            // the value there was, where the list has it
            let to = self.map(f, &b.at)?;
            let was = self.moved(&b.codes, &to)?;
            let (_, places) = self.ordered(new.col)?;
            let had = b.none.clone();
            let same = match &b.cols {
                None => new.cols.len() == 1 && new.cols.contains(&new.col),
                Some(cols) => *cols == new.cols,
            };
            let parts = match same && b.parts.is_none() {
                true => None,
                false => made_of(b.parts.as_ref(), Part::By(b.clone()), Part::Among(new.clone())),
            };
            let from = Origin::met(b.from.clone(), new.from);
            let (of, kept) = (Arc::clone(&new.of), new.lists.as_ref());
            let held = |i: usize| kept.holds(of.get(i).copied(), was.get(i).copied(), &places);
            let none = pool::table(f.n, |i| {
                !held(i) || had.as_ref().is_some_and(|b| b.get(place(&to, i)) == Some(&true))
            });
            *b = By {
                col: b.col,
                at: Rc::clone(f),
                codes: was,
                none: Some(Arc::new(none)),
                cols: match (&b.cols, &parts) {
                    (Some(cols), Some(_)) => Some(Rc::new(cols.union(&new.cols).copied().collect())),
                    (None, Some(_)) => {
                        let mut all = new.cols.as_ref().clone();
                        all.insert(b.col);
                        Some(Rc::new(all))
                    }
                    (cols, None) => cols.clone(),
                },
                from,
                parts,
            };
            return Ok(());
        }
        let Some(i) = among.iter().position(|a| a.col == new.col) else {
            among.push(new);
            return Ok(());
        };
        let old = among.remove(i);
        let to = self.map(f, &old.at)?;
        let was = self.moved(&old.of, &to)?;
        let g = combined(
            f.n,
            &[
                (was.clone(), old.lists.len()),
                (Arc::clone(&new.of), new.lists.len()),
            ],
        );
        let (order, place) = self.ordered(new.col)?;
        let at = |v: &[u32], r: u32| v.get(r as usize).copied().unwrap_or(0) as usize;
        let mut work = 0usize;
        let mut both = Vec::with_capacity(g.first.len());
        for r in &g.first {
            let (a, b) = (at(&was, *r), at(&new.of, *r));
            work = work
                .saturating_add(old.lists.size(a))
                .saturating_add(new.lists.size(b));
            let of = |l: &Listed, k: usize| -> Vec<u32> {
                l.codes(k)
                    .filter_map(|c| place.get(c as usize).copied())
                    .collect()
            };
            let (mut x, mut y) = (of(&old.lists, a), of(&new.lists, b));
            x.sort_unstable();
            y.sort_unstable();
            x.retain(|p| y.binary_search(p).is_ok());
            both.push(x);
        }
        self.step(work, work.saturating_mul(4))?;
        let mut cols = old.cols.as_ref().clone();
        cols.extend(new.cols.iter().copied());
        let parts = match old.cols == new.cols && old.parts.is_none() {
            true => None,
            false => made_of(
                old.parts.as_ref(),
                Part::Among(old.clone()),
                Part::Among(new.clone()),
            ),
        };
        let led = old.led && new.led;
        let from = Origin::met(old.from, new.from);
        among.push(Among {
            col: new.col,
            cols: Rc::new(cols),
            at: Rc::clone(f),
            of: Arc::new(g.of),
            lists: Rc::new(listed_once(new.col, &order, both.into_iter())),
            from,
            led,
            parts,
            rows: None,
        });
        Ok(())
    }

    /// The filters `ALLSELECTED` goes back to in `f`, on `cols` (`None`: all): those around the innermost iterator, and its rows.
    pub(super) fn back_to_shown(
        &mut self,
        cols: Option<&HashSet<ColId>>,
        f: &Rc<Frame>,
        (base, by, tests, among, rowed): Filters<'_>,
    ) -> Out<()> {
        let (around, t, rows) = super::single::shown_by(f)?;
        let on = |c: &ColId| cols.is_none_or(|l| l.contains(c));
        let ctx = Rc::clone(&around.ctx);
        let mut outer = ctx.base.child();
        outer.filters.extend(ctx.links.iter().cloned());
        let was = std::mem::replace(&mut self.eng.outer, outer);
        let back = self.eng.outer_on(cols);
        self.eng.outer = was;
        base.filters.extend(back?);
        for b in &ctx.by {
            match &b.cols {
                Some(l) if !l.iter().all(on) && l.iter().any(on) => {
                    return refuse("ALLSELECTED on some of the columns of a filter");
                }
                _ if on(&b.col) => by.push(b.clone()),
                _ => {}
            }
        }
        if ctx.rowed.iter().any(|r| r.cols.iter().any(on)) {
            if cols.is_some() {
                return refuse("ALLSELECTED on some of the columns of a filter");
            }
            rowed.extend(ctx.rowed.iter().cloned());
        }
        tests.extend(ctx.when.iter().filter(|w| on(&w.col)).cloned());
        for a in &ctx.among {
            match a.cols.iter().filter(|c| on(c)).count() {
                0 => {}
                n if n == a.cols.len() => among.push(a.clone()),
                _ => return refuse("ALLSELECTED on some of the columns of a filter"),
            }
        }
        let shape = self
            .iterated
            .iter()
            .find(|(r, _)| *r == rows)
            .map(|(_, s)| s.clone());
        let Some(shape) = shape else {
            return refuse("ALLSELECTED in rows that are not told");
        };
        let lineage = shape
            .cols
            .iter()
            .enumerate()
            .filter_map(|(i, c)| Some((i, c.lin?)));
        let lineage: Vec<(usize, ColId)> = lineage.collect();
        // (columns of several tables are one filter, whole or not at all)
        let stay: HashSet<ColId> = lineage.iter().map(|(_, c)| *c).filter(|c| on(c)).collect();
        let some = !stay.is_empty() && !lineage.iter().all(|(_, c)| on(c));
        let kept = keeps(self.eng, shape.model, lineage)?;
        if some && matches!(kept, Keeps::Across(_)) {
            return refuse("ALLSELECTED on some of the columns of a filter");
        }
        let (lists, rows) = match shape.model {
            // (the rows of a table filter those they lead to as well)
            Some(home) if cols.is_none_or(|l| self.eng.expanded_cols(home).iter().any(|c| l.contains(c))) => {
                if self.eng.table_cols(home).iter().all(on) {
                    base.filters.extend(self.links_of(&ctx.base, home)?);
                }
                self.rows_filters(&t, home, &HashSet::new(), &around)?
            }
            Some(_) => (Vec::new(), None),
            None if stay.is_empty() => (Vec::new(), None),
            // (several of one table: the values they have together, then those of the ones asked for)
            None if some => {
                let mut left = Vec::new();
                for a in self.listed(&t, &kept, &around)?.0 {
                    let a = self.lists_without(a, &stay)?;
                    left.push(Among {
                        cols: Rc::new(stay.clone()),
                        ..a
                    });
                }
                (left, None)
            }
            None => self.listed(&t, &kept, &around)?,
        };
        let mut told = lists.iter().map(|a| &a.cols).chain(rows.iter().map(|r| &r.cols));
        if told.any(|l| l.iter().any(on) && !l.iter().all(on)) {
            return refuse("ALLSELECTED on some of the columns of a filter");
        }
        let lists = lists.into_iter().filter(|a| a.cols.iter().all(on));
        let rows = rows.filter(|r| r.cols.iter().all(on));
        for a in lists.collect::<Vec<_>>() {
            let a = self.among_at(a, f)?;
            self.keep_among(a, f, by, among)?;
        }
        rowed.extend(rows);
        Ok(())
    }

    /// The rows of `f` under the filters around the innermost iterator, and its rows: the relationships in use are the ones
    /// there, as in the evaluator, whatever is used since (the eighth question of G942).
    pub(super) fn shown_frame(&mut self, f: &Rc<Frame>) -> Out<Rc<Frame>> {
        if f.single {
            return self.shown_alone(f);
        }
        let mut base = f.ctx.base.child();
        base.filters.clear();
        base.rels.clone_from(&super::single::shown_by(f)?.0.ctx.base.rels);
        let (mut by, mut when, mut among, mut rowed) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        self.back_to_shown(None, f, (&mut base, &mut by, &mut when, &mut among, &mut rowed))?;
        let links = self.links_apart(&mut base);
        let ctx = Ctx {
            base,
            by,
            when,
            among,
            rowed,
            links,
            scope: Rc::clone(&f.ctx.scope),
        };
        Ok(Frame::new(f.n, Some((Rc::clone(f), None)), Rc::new(ctx)))
    }

    /// `a` told by the rows of `f`, which come from its own.
    pub(super) fn among_at(&mut self, a: Among, f: &Rc<Frame>) -> Out<Among> {
        let map = self.map(f, &a.at)?;
        Ok(Among {
            of: self.moved(&a.of, &map)?,
            at: Rc::clone(f),
            ..a
        })
    }

    /// `agg(c)` in each row of `f` where its conditions keep values of columns that have few: each is a list of values,
    /// and the store adds up its groups by them (up to the day shown: a running total). `None`: a column of more values
    /// than `most`, too many judged, or other filters on these columns.
    pub(super) fn aggregated_by_lists(
        &mut self,
        agg: Agg,
        c: ColId,
        f: &Rc<Frame>,
        most: usize,
    ) -> Out<Option<Column>> {
        let t = self.eng.col_table(c)?;
        let Some(frame) = self.conditions_as_lists(t, f, most)? else {
            return Ok(None);
        };
        match self.aggregated(agg, c, &frame) {
            // (lists that the store does not group by: another way)
            Err(Stop::Refused(_)) => Ok(None),
            made => made.map(Some),
        }
    }

    /// `f` with the conditions that filter the rows of `t` as the lists of values they keep. `None`: as [`Run::aggregated_by_lists`] says.
    pub(super) fn conditions_as_lists(
        &mut self,
        t: TabId,
        f: &Rc<Frame>,
        most: usize,
    ) -> Out<Option<Rc<Frame>>> {
        let ctx = Rc::clone(&f.ctx);
        let mut on: Vec<(ColId, Vec<&When>)> = Vec::new();
        for w in self.tests_on(f, t)?.into_iter().filter_map(|i| ctx.when.get(i)) {
            let beside = ctx.by.iter().any(|b| b.on(w.col))
                || ctx
                    .among
                    .iter()
                    .any(|a| a.col == w.col || a.cols.contains(&w.col));
            if beside || !ctx.rowed.is_empty() {
                return Ok(None);
            }
            match on.iter_mut().find(|(c, _)| *c == w.col) {
                Some((_, all)) => all.push(w),
                None => on.push((w.col, vec![w])),
            }
        }
        for (col, _) in &on {
            if self.dict(*col)?.len() > most {
                return Ok(None);
            }
        }
        let keys = self.keys();
        let mut under = ctx.child();
        under.when = Vec::new();
        for (col, all) in on {
            if let Some(made) = self.listed_within(col, &all, f)? {
                under.among.push(made);
                continue;
            }
            let (mut parts, mut with) = (Vec::new(), Vec::with_capacity(all.len()));
            for w in &all {
                let map = self.map(f, &w.at)?;
                let v = self.at(&w.value, &map)?;
                if v.fails() {
                    return Ok(None);
                }
                // (a constant has no numbers: one list)
                parts.extend(numbers(&v, f.n, &keys));
                with.push((Arc::clone(&w.test), v));
            }
            let g = self.combined(f.n, &parts)?;
            let d = self.dict(col)?;
            let (n, count) = (d.len(), g.first.len());
            let work = n.saturating_mul(count).saturating_mul(all.len());
            if work > JUDGED.get() {
                return Ok(None);
            }
            self.step(work, work.saturating_mul(4))?;
            if let Dict::Model(_, data, _) = &d {
                data.values.ready();
            }
            let blank = self.holds_blank(col)?;
            let (order, place) = self.ordered(col)?;
            let kept = |k: usize| -> Option<Vec<u32>> {
                let r = *g.first.get(k)? as usize;
                let with: Vec<_> = with.iter().map(|(test, v)| (test, v.get(r))).collect();
                let mut places = Vec::new();
                for i in (0..n).looking() {
                    let own = d.get(row_number(i));
                    let mut holds = i != 0 || blank;
                    for (test, v) in &with {
                        let args = [Ok(Cow::Borrowed(&*own)), Ok(Cow::Borrowed(&**v))];
                        holds = holds && truth(&test(&Args::of(&args)).ok()?).ok()?;
                    }
                    if holds {
                        places.extend(place.get(i));
                    }
                }
                Some(places)
            };
            let kept = pool::map(count, kept).unwrap_or_else(|| (0..count).map(kept).collect());
            let Some(kept) = kept.into_iter().collect::<Option<Vec<_>>>() else {
                return Ok(None);
            };
            under.among.push(Among {
                col,
                cols: Rc::new(HashSet::from([col])),
                at: Rc::clone(f),
                of: Arc::new(g.of),
                lists: Rc::new(listed_once(col, &order, kept.into_iter())),
                from: None,
                led: false,
                parts: None,
                rows: None,
            });
        }
        let up = Some((Rc::clone(f), None));
        Ok(Some(Frame::new(f.n, up, Rc::new(under))))
    }

    /// The values of `c` that the comparisons `tests` keep in each row of `f`, where they are limits between numbers: a run of the
    /// column's order for each different two limits, and its blank, which is compared as zero. `None`: other comparisons, or values.
    fn listed_within(&mut self, c: ColId, tests: &[&When], f: &Rc<Frame>) -> Out<Option<Among>> {
        let (Some(limits), Some(xs)) = (self.limits(tests, f)?, self.numbers_of_codes(c)?) else {
            return Ok(None);
        };
        let (order, _) = self.ordered(c)?;
        let Some((0, others)) = order.split_first() else {
            return Ok(None);
        };
        let sorted: Vec<f64> = others
            .iter()
            .map(|k| xs.get(*k as usize).copied().unwrap_or(f64::NAN))
            .collect();
        // (none is a value of another kind)
        if !sorted.is_sorted() || sorted.iter().any(|x| x.is_nan()) {
            return Ok(None);
        }
        let blank = xs.first().copied().unwrap_or(f64::NAN);
        self.step(f.n, f.n.saturating_mul(16))?;
        let of = |i: usize| {
            limits
                .get(i)
                .copied()
                .unwrap_or((f64::INFINITY, f64::NEG_INFINITY))
        };
        let g = grouped::<_, std::hash::DefaultHasher>(f.n, |i| (of(i).0.to_bits(), of(i).1.to_bits()));
        let runs = g.first.iter().map(|r| {
            let (least, most) = of(*r as usize);
            let from = row_number(sorted.partition_point(|x| *x < least)).saturating_add(1);
            let to = row_number(sorted.partition_point(|x| *x <= most)).saturating_add(1);
            let with_blank = least <= blank && blank <= most;
            match (with_blank, from < to) {
                (true, true) if from == 1 => vec![(0, to)],
                (true, true) => vec![(0, 1), (from, to)],
                (true, false) => vec![(0, 1)],
                (false, true) => vec![(from, to)],
                (false, false) => Vec::new(),
            }
        });
        let runs = one_after_another(runs);
        Ok(Some(Among {
            col: c,
            cols: Rc::new(HashSet::from([c])),
            at: Rc::clone(f),
            of: Arc::new(g.of),
            lists: Rc::new(Listed::new(c, order, runs)),
            from: None,
            led: false,
            parts: None,
            rows: None,
        }))
    }

    /// The lists of the context of `f` that filter the rows of `t`, with that of each row of `f`.
    pub(super) fn lists_reaching(&mut self, f: &Rc<Frame>, t: TabId) -> Out<Vec<Reaching>> {
        let ctx = Rc::clone(&f.ctx);
        if ctx.among.is_empty() {
            return Ok(Vec::new());
        }
        let reach = self.eng.reach(&ctx.base, t)?;
        let mut out = Vec::new();
        for a in &ctx.among {
            let home = self.eng.col_table(a.col)?;
            let reaches = home == t || reach.get(home) == Some(&true);
            if reaches && !ctx.implied(self.eng, a.from.as_ref(), a.col, (t, &reach)) {
                let map = self.map(f, &a.at)?;
                out.push((Rc::clone(&a.lists), self.moved(&a.of, &map)?));
            }
        }
        Ok(out)
    }

    /// `f` with the lists of values that are one for all its rows as filters of the store; `None`: there is none. A list that
    /// has a blank, or is made of rows, says more than which values are kept and stays one.
    pub(super) fn lists_in_common(&mut self, f: &Rc<Frame>) -> Out<Option<Rc<Frame>>> {
        if f.n < 2 || f.ctx.among.is_empty() {
            return Ok(None);
        }
        let mut ctx = f.ctx.child();
        let mut stay = Vec::with_capacity(ctx.among.len());
        for a in std::mem::take(&mut ctx.among) {
            let alone = a.cols.len() == 1 && a.cols.contains(&a.col);
            let plain = alone && a.from.is_none() && a.parts.is_none() && a.rows.is_none() && !a.led;
            let map = self.map(f, &a.at)?;
            let of = self.moved(&a.of, &map)?;
            let one = of.first().filter(|k| plain && of.iter().all(|x| x == *k));
            let Some(k) = one
                .map(|k| *k as usize)
                .filter(|k| a.lists.codes(*k).all(|c| c != 0))
            else {
                stay.push(a);
                continue;
            };
            let mut held = vec![false; self.dict(a.col)?.len()];
            for c in a.lists.codes(k) {
                if let Some(h) = held.get_mut(c as usize) {
                    *h = true;
                }
            }
            ctx.base.filters.push(Filter {
                table: self.eng.col_table(a.col)?,
                cols: Arc::new(vec![a.col]),
                kind: FKind::Codes(Arc::new(held)),
            });
        }
        if stay.len() == f.ctx.among.len() {
            return Ok(None);
        }
        ctx.among = stay;
        Ok(Some(Frame::new(f.n, Some((Rc::clone(f), None)), Rc::new(ctx))))
    }

    /// The rows of `f` once for each value of one of the lists that filter `t`, under that value instead of the list; and
    /// the row of `f` each comes from. The one that gives the fewest rows of `t` to look at; the others are judged
    /// beside the rows ([`Run::reached`]). `None`: there is no list.
    pub(super) fn unrolled(&mut self, f: &Rc<Frame>, t: TabId) -> Out<Option<(Rc<Frame>, Map, ColId)>> {
        let held = |(l, of): &Reaching| {
            let sizes = of.iter().map(|k| l.size(*k as usize));
            sizes.fold(0usize, usize::saturating_add)
        };
        let share = |x: &Reaching| held(x) as f64 / x.0.order.len().max(1) as f64;
        let lists = self.lists_reaching(f, t)?;
        let least = lists.iter().min_by(|a, b| share(a).total_cmp(&share(b)));
        let Some((l, of)) = least else {
            return Ok(None);
        };
        let total = held(&(Rc::clone(l), Arc::clone(of)));
        if total > self.most {
            return refuse(TOO_MANY);
        }
        self.step(total, total.saturating_mul(8))?;
        let (mut up, mut codes) = (Vec::with_capacity(total), Vec::with_capacity(total));
        for (i, k) in (0u32..).zip(of.iter()).looking() {
            codes.extend(l.codes(*k as usize));
            up.resize(codes.len(), i);
        }
        let (n, rows): (usize, Map) = (up.len(), Some(Arc::new(up)));
        let home = Frame::new(n, Some((Rc::clone(f), rows.clone())), Rc::clone(&f.ctx));
        let mut ctx = f.ctx.child();
        // (a value of the rows a filter is made of is still theirs: their filters on other tables go on saying nothing more)
        let from = ctx
            .among
            .iter()
            .find(|a| Rc::ptr_eq(l, &a.lists))
            .and_then(|a| a.from.clone());
        ctx.among.retain(|a| !Rc::ptr_eq(l, &a.lists));
        ctx.by.push(By {
            col: l.col,
            at: Rc::clone(&home),
            codes: Arc::new(codes),
            none: None,
            cols: None,
            from,
            parts: None,
        });
        Ok(Some((
            Frame::new(n, Some((home, None)), Rc::new(ctx)),
            rows,
            l.col,
        )))
    }

    /// `agg(c)` where some filters are lists that reach its rows: from one scan by their columns too, else a scan for each list.
    pub(super) fn aggregate_lists(
        &mut self,
        agg: Agg,
        c: ColId,
        lists: &[Reaching],
        f: &Rc<Frame>,
    ) -> Out<Column> {
        let ctx = Rc::clone(&f.ctx);
        let (mut cols, mut codes) = (Vec::new(), Vec::new());
        let home = self.eng.col_table(c)?;
        let reach = self.eng.reach(&ctx.base, home)?;
        for b in ctx.telling(self.eng, home, &reach) {
            let map = self.map(f, &b.at)?;
            cols.push(b.col);
            codes.push(self.moved(&b.codes, &map)?);
        }
        // each different cell once
        let own: Vec<_> = codes.iter().map(|k| (Arc::clone(k), 0)).collect();
        let mut parts = own.clone();
        parts.extend(lists.iter().map(|(l, of)| (Arc::clone(of), l.len())));
        self.step(f.n.saturating_mul(parts.len()), f.n.saturating_mul(8))?;
        let cells = self.combined(f.n, &parts)?;
        let m = cells.first.len();
        let at = |v: &[u32]| gathered(v, &cells.first);
        // several lists: every group of values of all of them, or the rows, whichever are fewer
        if lists.len() > 1 {
            let groups = cells.first.iter().fold(0usize, |s, r| {
                let one = lists.iter().map(|(l, of)| {
                    let k = of.get(*r as usize).map_or(usize::MAX, |k| *k as usize);
                    l.size(k)
                });
                s.saturating_add(one.fold(1usize, usize::saturating_mul))
            });
            if groups > FEW_GROUPS.get().max(self.eng.rows(home)?) {
                let first = Some(Arc::new(cells.first));
                let small = Frame::new(m, Some((Rc::clone(f), first)), Rc::clone(&f.ctx));
                let made = self.aggregate_in_parts(agg, c, &small)?;
                return Ok(made.at(&cells.of));
            }
        }
        let (told, combos) = if own.is_empty() {
            (vec![0; m], Combos::new(0))
        } else {
            let mine: Vec<_> = own.iter().map(|(k, _)| (Arc::new(at(k)), 0)).collect();
            let g = self.combined(m, &mine)?;
            let combos = Combos::filled(cols.len(), g.first.len(), |row, out| {
                let r = g.first.get(row).map_or(usize::MAX, |r| *r as usize);
                for (o, (k, _)) in out.iter_mut().zip(&mine) {
                    *o = k.get(r).copied().unwrap_or(0);
                }
            });
            (g.of, combos)
        };
        let told = Told {
            by: cols,
            combos,
            own: told,
            lists: lists.iter().map(|(l, of)| (l.as_ref(), at(of))).collect(),
        };
        let together = match self.eng.listed_agg(agg, c, &ctx.base, &told) {
            Ok(v) => v,
            // (which cell's it is, each asked by itself tells)
            Err(e) => {
                carried(e)?;
                None
            }
        };
        let made = match together {
            Some(v) => built(m, |i| Ok(v.get(i).cloned().unwrap_or(V::Blank))),
            None => self.list_by_list(agg, c, &ctx.base, &told)?,
        };
        let made = match m == f.n {
            true => made,
            false => made.at(&cells.of),
        };
        Ok(match self.blind(f, home)? {
            None => made,
            Some(b) => built(f.n, |i| match b.get(i) {
                Some(true) => Ok(V::Blank),
                _ => made.read(i).map(std::borrow::Cow::into_owned),
            }),
        })
    }

    /// The cells `told`, those of one list after another under the filter it is.
    fn list_by_list(&mut self, agg: Agg, c: ColId, base: &FCtx, told: &Told<'_>) -> Out<Column> {
        let n = told.own.len();
        let parts: Vec<_> = told
            .lists
            .iter()
            .map(|(l, of)| (Arc::new(of.clone()), l.len()))
            .collect();
        let g = self.combined(n, &parts)?;
        if g.first.len() > APART.get() {
            return refuse("an aggregation under many lists the store does not group by");
        }
        let cells = lists(&Some(Arc::new(g.of)), n, g.first.len());
        let mut out: Vec<Result<V, Wrong>> = vec![Ok(V::Blank); n];
        for (k, r) in g.first.iter().enumerate().looking() {
            let mut fc = base.child();
            for (l, of) in &told.lists {
                let own = of.get(*r as usize).copied().unwrap_or(0) as usize;
                let codes: Vec<u32> = l.codes(own).collect();
                fc.filters.push(self.eng.codes_filter(l.col, &codes)?);
            }
            let rows = list(&cells, k);
            if told.by.is_empty() {
                let v = match self.eng.aggregate(agg, c, &fc) {
                    Ok(v) => Ok(v),
                    Err(e) => Err(carried(e)?),
                };
                for i in rows {
                    if let Some(slot) = out.get_mut(*i as usize) {
                        *slot = v.clone();
                    }
                }
                continue;
            }
            let (width, all): (usize, &[u32]) = (told.by.len(), &told.combos.codes);
            let own = rows
                .iter()
                .map(|i| told.own.get(*i as usize).map_or(0, |o| *o as usize));
            let own: Vec<usize> = own.collect();
            let combos = Combos::filled(width, rows.len(), |row, out| {
                let at = |i: usize| i.saturating_mul(width);
                let combo = own
                    .get(row)
                    .and_then(|o| all.get(at(*o)..at(o.saturating_add(1))));
                for (o, k) in out.iter_mut().zip(combo.unwrap_or_default()) {
                    *o = *k;
                }
            });
            let values = self.of_combos((agg, c), &fc, &told.by, &combos)?;
            for (at, i) in rows.iter().enumerate() {
                if let Some(slot) = out.get_mut(*i as usize) {
                    *slot = values.read(at).map(std::borrow::Cow::into_owned);
                }
            }
        }
        Ok(built(n, |i| out.get(i).cloned().unwrap_or(Ok(V::Blank))))
    }
}
