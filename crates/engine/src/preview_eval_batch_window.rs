//! Windows run by the plan by blocks (`docs/dev/batch-evaluation.md`, "Windows"): the relations of all the rows that ask are put in
//! order at once, within their partitions; the current rows are found by a join, by the values of a row around or by those the
//! filters leave of a column; then each picks its rows by their places.
//!
//! Role: rank dax-expression row

use super::super::super::num;
use super::super::super::window::{Blanks, absolute, shift_arg, shifted};
use super::super::plan::windows::{Around, Pick, Placed};
use super::*;
use bicraft_env::seams::Seam;

/// Widest relation of which pairs of columns are tried to tell equal rows apart, as in the evaluator.
const PAIRED: Seam = Seam::new("batch::window::PAIRED", 16);

/// Rows, fewest, for each part there may be, for parts to be told by the codes of their columns as they are.
const ROWS_PER_PART: Seam = Seam::new("batch::window::ROWS_PER_PART", 16);

/// Relations in order.
struct Arranged {
    t: Tables,
    /// The partition of each row, and its place there (none where counts told the ranks).
    part: Vec<u32>,
    place: Vec<u32>,
    /// The rows of each partition, in order.
    parts: Lists,
    /// The keys of the order asked for.
    order: Vec<Vec<u64>>,
    /// The columns that tell its equal rows apart, for each table.
    chosen: Vec<Vec<usize>>,
    /// The rank of each row, where counts told it and the rows are in no order.
    counted: Option<Vec<u32>>,
}

impl Arranged {
    /// The rank of each row in its partition: that of the first of those the order finds equal, or (`dense`) how many different
    /// ones come up to it.
    fn ranks(&mut self, dense: bool) -> Vec<u32> {
        if let Some(counted) = self.counted.take() {
            return counted;
        }
        let mut out = vec![0u32; self.t.rel.n];
        let same = |a: u32, b: u32| self.order.iter().all(|k| k.get(a as usize) == k.get(b as usize));
        for p in 0..self.parts.0.len().saturating_sub(1) {
            let (mut last, mut rank) = (None, 0u32);
            for (i, r) in (1u32..).zip(list(&self.parts, p)).looking() {
                if !last.is_some_and(|l| same(l, *r)) {
                    rank = if dense { rank.saturating_add(1) } else { i };
                }
                last = Some(*r);
                if let Some(slot) = out.get_mut(*r as usize) {
                    *slot = rank;
                }
            }
        }
        out
    }
}

/// Rows that ask, each with one of its current rows.
type Pairs = Vec<(u32, u32)>;

/// The columns that tell the current rows, by what they are around the rows that ask and in the relation's rows.
type Told = (Vec<(Codes, Codes)>, Vec<(HashSet<(u32, u32)>, Codes)>);

/// What a column is around the rows that ask: a number for the value of each, or those of its several values.
enum Known {
    One(Codes),
    Among(HashSet<(u32, u32)>),
}

impl Run<'_, '_, '_> {
    pub(super) fn needs_placed(&mut self, p: &Placed, gone: &HashSet<ColId>, n: &mut Needs) {
        n.own_rows.insert(p.rows);
        self.needs_t(&p.table, gone, n);
        self.needs_clauses(p, gone, n);
        let around = p
            .current
            .iter()
            .map(|(_, a)| a)
            .chain(p.ties.iter().map(|(_, a)| a));
        for a in around {
            match a {
                Around::Row(r, i) => n.row(*r, *i),
                Around::Filters(c) => n.reads(self.eng.col_table(*c).ok(), gone),
            }
        }
    }

    /// Whether the rows of `f` are those of a variable, the relation of `p`, and ask for their own places there
    /// ([`Run::asks_of_itself`]).
    pub(super) fn asks_of_its_table(&mut self, p: &Placed, f: &Rc<Frame>) -> Out<bool> {
        let T::Slot(_) = p.table else { return Ok(false) };
        let one = self.reads_one_thing(f, p.rows, |r, n| {
            r.needs_t(&p.table, &HashSet::new(), n);
            r.needs_clauses(p, &HashSet::new(), n);
        })?;
        if f.n <= 1 || !one || p.current.is_empty() {
            return Ok(false);
        }
        let t = self.table(&p.table, f)?;
        if t.count != 1 || t.rel.n != f.n {
            return Ok(false);
        }
        for (x, a) in &p.current {
            let (X::Row(rows, i), Around::Row(r, j)) = (x, a) else {
                return Ok(false);
            };
            let own = self.rel_column(&t.rel, *i)?;
            if *rows != p.rows || !own.is_same(&self.row_column(*r, *j, f)?) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn needs_clauses(&mut self, p: &Placed, gone: &HashSet<ColId>, n: &mut Needs) {
        let order = p.order.iter().map(|(x, ..)| x);
        let all = order.chain(&p.partition).chain(&p.matchby);
        all.for_each(|x| self.needs_x(x, gone, n));
    }

    /// The tables of `t` where two rows are the same by `parts`, which tell the table too.
    fn repeated(&mut self, t: &Tables, parts: &[(Codes, usize)]) -> Out<Vec<bool>> {
        let n = t.rel.n;
        self.step(n.saturating_mul(parts.len().max(1)), n.saturating_mul(8))?;
        let mut out = vec![false; t.count];
        let g = self.combined(n, parts)?;
        if g.first.len() == n {
            return Ok(out);
        }
        for (i, k) in g.of.iter().enumerate().looking() {
            if g.first.get(*k as usize) != Some(&row_number(i)) {
                let own = if t.count == 1 { 0 } else { place(&t.cell, i) };
                if let Some(o) = out.get_mut(own) {
                    *o = true;
                }
            }
        }
        Ok(out)
    }

    /// The relations of the rows of `f`, in order.
    /// `rank`: only ranks are asked of them (`true`: `DENSE`).
    fn arranged(&mut self, p: &Placed, rank: Option<bool>, f: &Rc<Frame>) -> Out<(Arranged, Rc<Frame>)> {
        let t = self.table(&p.table, f)?;
        let needs = self.outer(p.rows, |r, n| r.needs_clauses(p, &HashSet::new(), n));
        let (inner, mut t) = self.opened(t, p.rows, f, &needs)?;
        let n = t.rel.n;
        let keys = self.keys();
        let mut by: Vec<(Codes, usize)> = Vec::new();
        if t.count > 1 {
            by.extend(t.cell.clone().map(|c| (c, t.count)));
        }
        for x in &p.partition {
            let c = self.clause(x, &inner, &mut t)?;
            by.extend(numbers(&c, n, &keys));
        }
        self.step(n, n.saturating_mul(8))?;
        // (`MATCHBY` and `PARTITIONBY` tell the rows apart, whatever the order does)
        let mut matched = Vec::with_capacity(p.matchby.len());
        for x in &p.matchby {
            matched.push(self.clause(x, &inner, &mut t)?);
        }
        if !matched.is_empty() {
            let of = matched.iter().flat_map(|c| numbers(c, n, &keys));
            let own: Vec<(Codes, usize)> = by.iter().cloned().chain(of).collect();
            let again = self.repeated(&t, &own)?;
            let up = p.total.unwrap_or("RANK");
            let why = format!(
                "{up}() MATCHBY columns do not identify the rows of the relation: add those that tell them apart"
            );
            t = failing_where(t, &again, why);
        }
        // (by one column a rank is a count of the rows before a value: none is put in order, nor asked for its part)
        if let (Some(dense), [(x, desc, Blanks::Default)], None) = (rank, p.order.as_slice(), p.total) {
            let c = self.clause(x, &inner, &mut t)?;
            // (the numbers of several columns as the digits of one while the parts there may be are few beside the rows)
            let most = by.iter().try_fold(1usize, |k, (_, card)| {
                (*card > 0).then_some(k.checked_mul(*card)?)
            });
            let counted = match most.filter(|k| k.saturating_mul(ROWS_PER_PART.get()) <= n) {
                Some(count) => {
                    let part = |i: usize| {
                        by.iter().fold(0usize, |k, (codes, card)| {
                            k.wrapping_mul(*card)
                                .wrapping_add(codes.get(i).map_or(0, |c| *c as usize))
                        })
                    };
                    self.counted_ranks(&c, (n, *desc), (&part, count), dense)?
                }
                None => {
                    let parts = self.combined(n, &by)?;
                    let part = |i: usize| parts.of.get(i).map_or(0, |p| *p as usize);
                    self.counted_ranks(&c, (n, *desc), (&part, parts.first.len()), dense)?
                }
            };
            let chosen = vec![Vec::new(); t.count];
            let made = Arranged {
                t,
                part: Vec::new(),
                place: Vec::new(),
                parts: (Vec::new(), Vec::new()),
                order: Vec::new(),
                chosen,
                counted: Some(counted),
            };
            return Ok((made, inner));
        }
        let part = self.combined(n, &by)?;
        let mut order: Vec<Vec<u64>> = Vec::new();
        let mut ordered = Vec::with_capacity(p.order.len());
        for (x, desc, blanks) in &p.order {
            let c = self.clause(x, &inner, &mut t)?;
            if *blanks != Blanks::Default {
                let last = *blanks == Blanks::Last;
                order.push(pool::table(n, |i| u64::from(c.get(i).is_blank() == last)));
            }
            order.push(self.order(&c, n, *desc, BlankAt::Zero)?);
            ordered.push(c);
        }
        let (mut ties, mut chosen) = (Vec::new(), vec![Vec::new(); t.count]);
        // the rows by partition, then in order
        self.step(
            n.saturating_mul(order.len().max(1)),
            n.saturating_mul(standing::ROW_BYTES),
        )?;
        let mut rows = standing::in_turn(&part.of, &order.iter().collect::<Vec<_>>(), n);
        // (rows that the order tells apart need nothing else to)
        if let Some(up) = p.total
            && standing::some_tie(&rows, &part.of, &order)
        {
            for c in &ordered {
                by.extend(numbers(c, n, &keys));
            }
            let open = self.repeated(&t, &by)?;
            if open.contains(&true) {
                let left = match matched.is_empty() {
                    true => self.told_by_columns(p.width, &t, &by, open, &mut ties, &mut chosen)?,
                    false => self.told_by_match(&matched, &t, &by, open, &mut ties)?,
                };
                if matched.is_empty() {
                    let why = format!(
                        "{up}() cannot tell the rows of its relation apart: add MATCHBY or ORDERBY columns"
                    );
                    t = failing_where(t, &left, why);
                }
            }
            if !ties.is_empty() {
                let keys = order.len().saturating_add(ties.len());
                self.step(n.saturating_mul(keys), n.saturating_mul(standing::ROW_BYTES))?;
                let all: Vec<&Vec<u64>> = order.iter().chain(&ties).collect();
                rows = standing::in_turn(&part.of, &all, n);
            }
        }
        let all: Vec<&Vec<u64>> = order.iter().chain(&ties).collect();
        let key = |r: u32| all.iter().map(move |k| k.get(r as usize).copied().unwrap_or(0));
        let of = |r: u32| part.of.get(r as usize).copied().unwrap_or(0);
        // (texts that have one place in an order come as the relation has them)
        if !matches!(t.order, Order::Same) {
            let mut from = 0usize;
            while let Some(first) = rows.get(from).copied() {
                let same = |r: &&u32| of(**r) == of(first) && key(**r).eq(key(first));
                let to = rows.iter().skip(from).take_while(same).count().max(1);
                let to = from.saturating_add(to);
                if to.saturating_sub(from) > 1
                    && let Some(run) = rows.get_mut(from..to)
                {
                    t.order.sort(run);
                }
                from = to;
            }
        }
        let mut from = vec![0u32; part.first.len().saturating_add(1)];
        let mut at = vec![0u32; n];
        for (i, r) in rows.iter().enumerate().looking() {
            let p = of(*r) as usize;
            let end = row_number(i.saturating_add(1));
            if let Some(e) = from.get_mut(p.saturating_add(1)) {
                *e = end;
            }
            let start = from.get(p).copied().unwrap_or(0);
            if let Some(slot) = at.get_mut(*r as usize) {
                *slot = row_number(i).saturating_sub(start);
            }
        }
        let made = Arranged {
            t,
            part: part.of,
            place: at,
            parts: (from, rows),
            order,
            chosen,
            counted: None,
        };
        Ok((made, inner))
    }

    /// The values of a clause in the rows of a relation; what fails in one of them is the table's error.
    fn clause(&mut self, x: &X, inner: &Rc<Frame>, t: &mut Tables) -> Out<Column> {
        let (c, err) = self.scalar(x, inner)?.split();
        t.err = t.with_rows(err);
        Ok(c)
    }

    /// Notes in `ties` the order that the columns `more` put the rows of the tables `of` in, after the one there is.
    fn tie(
        &mut self,
        t: &Tables,
        (at, c): (usize, &Column),
        of: &[bool],
        ties: &mut Vec<Vec<u64>>,
    ) -> Out<()> {
        let n = t.rel.n;
        let own = self.order(c, n, false, BlankAt::Zero)?;
        if ties.len() <= at {
            ties.resize(at.saturating_add(1), vec![0; n]);
        }
        if let Some(all) = ties.get_mut(at) {
            for (i, (slot, k)) in all.iter_mut().zip(own).enumerate().looking() {
                let home = if t.count == 1 { 0 } else { place(&t.cell, i) };
                if of.get(home) == Some(&true) {
                    *slot = k;
                }
            }
        }
        Ok(())
    }

    /// The tables `open`, whose rows the columns `matched` tell apart; those left where they do not.
    fn told_by_match(
        &mut self,
        matched: &[Column],
        t: &Tables,
        by: &[(Codes, usize)],
        open: Vec<bool>,
        ties: &mut Vec<Vec<u64>>,
    ) -> Out<Vec<bool>> {
        let keys = self.keys();
        let mut all = by.to_vec();
        for (at, c) in matched.iter().enumerate() {
            all.extend(numbers(c, t.rel.n, &keys));
            self.tie(t, (at, c), &open, ties)?;
        }
        self.repeated(t, &all)
    }

    /// The tables `open`, whose rows the fewest of their columns tell apart, the first that do: one, two, or all of them.
    /// Those where nothing does are left.
    fn told_by_columns(
        &mut self,
        width: usize,
        t: &Tables,
        by: &[(Codes, usize)],
        mut open: Vec<bool>,
        ties: &mut Vec<Vec<u64>>,
        chosen: &mut [Vec<usize>],
    ) -> Out<Vec<bool>> {
        let (n, keys) = (t.rel.n, self.keys());
        let (mut cols, mut values) = (Vec::with_capacity(width), Vec::with_capacity(width));
        for i in 0..width {
            let c = self.rel_column(&t.rel, i)?;
            values.push(numbers(&c, n, &keys));
            cols.push(c);
        }
        let one = (0..width).map(|i| vec![i]);
        let paired = if width <= PAIRED.get() { width } else { 0 };
        let two = (0..paired).flat_map(|i| (i.saturating_add(1)..width).map(move |j| vec![i, j]));
        for with in one.chain(two).chain([(0..width).collect()]) {
            let more = with.iter().filter_map(|i| values.get(*i).cloned().flatten());
            let all: Vec<_> = by.iter().cloned().chain(more).collect();
            let still = self.repeated(t, &all)?;
            let done: Vec<bool> = open.iter().zip(&still).map(|(o, s)| *o && !*s).collect();
            if !done.contains(&true) {
                continue;
            }
            for (at, i) in with.iter().enumerate() {
                if let Some(c) = cols.get(*i) {
                    self.tie(t, (at, c), &done, ties)?;
                }
            }
            for ((k, d), o) in chosen.iter_mut().zip(&done).zip(&mut open) {
                if *d {
                    k.clone_from(&with);
                    *o = false;
                }
            }
            if !open.contains(&true) {
                break;
            }
        }
        Ok(open)
    }

    /// What the column `own` of `n` rows is around the rows of `f`: numbers for its values, the same for those that are one.
    fn known_around(&mut self, own: &Column, n: usize, a: &Around, f: &Rc<Frame>) -> Out<(Known, Codes)> {
        match a {
            Around::Row(r, i) => {
                let outer = self.row_column(*r, *i, f)?;
                let (a, b) = self.same_numbers(&outer, f.n, own, n)?;
                Ok((Known::One(a), b))
            }
            Around::Filters(c) => {
                let told = self.own_values(*c, f)?;
                if let Some((dict, codes)) = &told
                    && !codes.contains(&NONE)
                {
                    let outer = Column::of(Data::Coded(dict.clone(), Arc::new(codes.clone())));
                    let (a, b) = self.same_numbers(&outer, f.n, own, n)?;
                    return Ok((Known::One(a), b));
                }
                let (mut cell, mut values) = self.values_around(*c, f)?;
                // (each row by its own value, where it has one)
                if let (Some((dict, codes)), Data::Coded(Dict::Model(..), of)) = (told, &values.data) {
                    let own = |i: usize| codes.get(i).copied().filter(|k| *k != NONE);
                    let left = (cell.iter().zip(of.iter())).filter(|(i, _)| own(**i as usize).is_none());
                    let one = (0..f.n).filter_map(|i| Some((row_number(i), own(i)?)));
                    let (rows, all): (Vec<u32>, Vec<u32>) = left.map(|(i, k)| (*i, *k)).chain(one).unzip();
                    cell = rows;
                    values = Column::of(Data::Coded(dict, Arc::new(all)));
                }
                let (a, b) = self.same_numbers(&values, cell.len(), own, n)?;
                self.step(cell.len(), cell.len().saturating_mul(16))?;
                let held = cell.iter().zip(a.iter()).map(|(i, k)| (*i, *k));
                Ok((Known::Among(held.collect()), b))
            }
        }
    }

    /// The values of column `c` that the filters of each row of `f` leave, each with that row.
    fn values_around(&mut self, c: ColId, f: &Rc<Frame>) -> Out<(Vec<u32>, Column)> {
        let t = self.table(&T::Values(c, true), f)?;
        let (cell, picked) = self.spread(&t, f.n)?;
        let rel = self.rel_at(&t.rel, &picked)?;
        let of = |i: usize| if f.n == 1 { 0 } else { row_number(place(&cell, i)) };
        Ok(((0..rel.n).map(of).collect(), self.rel_column(&rel, 0)?))
    }

    /// The code of column `c` in each row of `f` where the filters on the column itself leave one ([`NONE`]: they do not):
    /// that of the cell of a visual, though the filter of another table hides its rows (Power BI Desktop 2.161.851.0,
    /// 2026-12-29, G1007). `None`: nothing filters the column itself.
    fn own_values(&mut self, c: ColId, f: &Rc<Frame>) -> Out<Option<(Dict, Vec<u32>)>> {
        let one = |cols: &HashSet<ColId>| cols.len() == 1 && cols.contains(&c);
        let ctx = &f.ctx;
        let mut base = ctx.base.child();
        base.filters.retain(|x| x.cols.as_slice() == [c]);
        let by = ctx
            .by
            .iter()
            .filter(|b| b.col == c && b.cols.as_ref().is_none_or(|l| one(l)));
        let own = Ctx {
            by: by.cloned().collect(),
            when: ctx.when.iter().filter(|w| w.col == c).cloned().collect(),
            among: (ctx.among.iter().filter(|a| a.col == c && one(&a.cols)))
                .cloned()
                .collect(),
            base,
            ..Ctx::default()
        };
        if own.base.filters.is_empty() && own.by.is_empty() && own.when.is_empty() && own.among.is_empty() {
            return Ok(None);
        }
        let alone = Frame::new(f.n, Some((Rc::clone(f), None)), Rc::new(own));
        let (rows, values) = self.values_around(c, &alone)?;
        let Data::Coded(dict @ Dict::Model(..), codes) = &values.data else {
            return Ok(None);
        };
        let (mut out, mut several) = (vec![NONE; f.n], vec![false; f.n]);
        for (i, k) in rows.iter().zip(codes.iter()) {
            if let (Some(slot), Some(more)) = (out.get_mut(*i as usize), several.get_mut(*i as usize)) {
                *more = *slot != NONE;
                *slot = *k;
            }
        }
        for (slot, _) in out.iter_mut().zip(&several).filter(|(_, more)| **more) {
            *slot = NONE;
        }
        Ok(Some((dict.clone(), out)))
    }

    /// What tells the current rows of each row of `f`: columns that have one value there, and those that have several.
    fn told_around(&mut self, p: &Placed, w: &Arranged, inner: &Rc<Frame>, f: &Rc<Frame>) -> Out<Told> {
        let (mut one, mut several) = (Vec::new(), Vec::new());
        for (x, a) in &p.current {
            let own = self.scalar(x, inner)?.split().0;
            match self.known_around(&own, w.t.rel.n, a, f)? {
                (Known::One(outer), own) => one.push((outer, own)),
                (Known::Among(held), own) => several.push((held, own)),
            }
        }
        Ok((one, several))
    }

    /// Whether the rows of `f` are those of the relation, each among its own current rows, and all of these have one of `places`:
    /// its place is then that of the row itself, and no row is looked for.
    fn each_its_own(
        &mut self,
        w: &Arranged,
        (one, several): &Told,
        places: &[u32],
        f: &Rc<Frame>,
    ) -> Out<bool> {
        let n = w.t.rel.n;
        let same = f.n == n && w.t.count == 1 && several.is_empty() && !one.is_empty();
        if !same
            || !w.chosen.iter().all(Vec::is_empty)
            || one.iter().any(|(a, b)| !Arc::ptr_eq(a, b) && a != b)
        {
            return Ok(false);
        }
        let parts: Vec<(Codes, usize)> = one.iter().map(|(a, _)| (Arc::clone(a), 0)).collect();
        self.step(n.saturating_mul(parts.len()), n.saturating_mul(16))?;
        let g = self.combined(n, &parts)?;
        let first = |i: usize| g.of.get(i).and_then(|k| g.first.get(*k as usize));
        Ok((0..n).all(|i| first(i).and_then(|r| places.get(*r as usize)) == places.get(i)))
    }

    /// Whether the rows of `f` are those of the relation, asked for by the very columns they are read from, which tell all that a
    /// rank depends on: a row has the rank of those that are its current ones, whichever they are, and the number of its own, these
    /// columns being all that told it from the others.
    fn asks_of_itself(&mut self, p: &Placed, w: &Arranged, inner: &Rc<Frame>, f: &Rc<Frame>) -> Out<bool> {
        let read = |x: &X| {
            let same = |y: &X| match (x, y) {
                (X::Row(r, i), X::Row(s, j)) => (r, i) == (s, j),
                (X::Related(r, c), X::Related(s, d)) => (r, c) == (s, d),
                _ => false,
            };
            p.current.iter().any(|(y, _)| same(y))
        };
        let told = p.partition.iter().all(read) && p.order.iter().all(|(x, ..)| read(x));
        if f.n != w.t.rel.n || w.t.count != 1 || !told || !w.chosen.iter().all(Vec::is_empty) {
            return Ok(false);
        }
        for (x, a) in &p.current {
            let Around::Row(r, i) = a else { return Ok(false) };
            let outer = self.row_column(*r, *i, f)?;
            if !outer.is_same(&self.scalar(x, inner)?) {
                return Ok(false);
            }
        }
        Ok(!p.current.is_empty())
    }

    /// The current rows of each row of `f`: of a partition, its first row stands for it where the current row says no more.
    fn current(&mut self, p: &Placed, w: &Arranged, (one, several): Told, f: &Rc<Frame>) -> Out<Pairs> {
        let n = w.t.rel.n;
        // the rows that may be: all, or one for each partition
        let rows: Vec<u32> = match p.by_partition {
            false => (0..n).map(row_number).collect(),
            true => {
                let mut first = vec![u32::MAX; w.parts.0.len().saturating_sub(1)];
                for (r, k) in (0u32..).zip(&w.part).looking() {
                    if let Some(slot) = first.get_mut(*k as usize).filter(|s| **s == u32::MAX) {
                        *slot = r;
                    }
                }
                first.sort_unstable();
                first
            }
        };
        let at = |of: &[u32]| Arc::new(gathered(of, &rows));
        let (mut left, mut right) = (Vec::new(), Vec::new());
        if w.t.count > 1 {
            left.push(self.table_of_rows(&w.t, f.n));
            right.extend(w.t.cell.as_ref().map(|c| at(c)));
        }
        for (outer, own) in &one {
            left.push(Arc::clone(outer));
            right.push(at(own));
        }
        let mut pairs: Pairs = if !left.is_empty() {
            let (a, b) = self.joined((f.n, left), (rows.len(), right))?;
            a.into_iter().zip(gathered(&rows, &b)).collect()
        } else if let Some((held, own)) = several.first() {
            // (from the values the filters leave)
            let held: Vec<(u32, u32)> = held.iter().copied().collect();
            let codes = Arc::new(held.iter().map(|(_, k)| *k).collect::<Vec<u32>>());
            let (a, b) = self.joined((held.len(), vec![codes]), (rows.len(), vec![at(own)]))?;
            let cell: Vec<u32> = held.iter().map(|(i, _)| *i).collect();
            gathered(&cell, &a).into_iter().zip(gathered(&rows, &b)).collect()
        } else {
            let total = f.n.saturating_mul(rows.len());
            if total > self.most {
                return refuse(TOO_MANY);
            }
            self.step(total, total.saturating_mul(8))?;
            let one = |i: usize| rows.iter().map(move |r| (row_number(i), *r));
            (0..f.n).flat_map(one).collect()
        };
        for (held, own) in &several {
            let holds = |(i, r): &(u32, u32)| {
                let k = own.get(*r as usize).copied().unwrap_or(NONE);
                held.contains(&(*i, k))
            };
            self.step(pairs.len(), 0)?;
            pairs.retain(holds);
        }
        // the columns that put equal rows in order tell the row too
        for (c, a) in &p.ties {
            if !w.chosen.iter().any(|with| with.contains(c)) {
                continue;
            }
            let own = self.rel_column(&w.t.rel, *c)?;
            let (known, own) = self.known_around(&own, n, a, f)?;
            let of = |r: u32| {
                if w.t.count == 1 {
                    0
                } else {
                    place(&w.t.cell, r as usize)
                }
            };
            pairs.retain(|(i, r)| {
                let told = w.chosen.get(of(*r)).is_some_and(|with| with.contains(c));
                let k = own.get(*r as usize).copied().unwrap_or(NONE);
                !told
                    || match &known {
                        Known::One(outer) => outer.get(*i as usize) == Some(&k),
                        Known::Among(held) => held.contains(&(*i, k)),
                    }
            });
        }
        pool::sort(&mut pairs);
        pairs.dedup();
        if !matches!(w.t.order, Order::Same) {
            pairs.sort_by_cached_key(|(i, r)| (*i, w.t.order.place(*r as usize)));
        }
        Ok(pairs)
    }

    /// `RANK` (`Some(true)`: `DENSE`) and `ROWNUMBER`.
    pub(super) fn window(&mut self, p: &Placed, rank: Option<bool>, f: &Rc<Frame>) -> Out<Column> {
        let (mut w, inner) = self.arranged(p, rank, f)?;
        let own = match rank {
            Some(dense) => w.ranks(dense),
            None => w.place.iter().map(|p| p.saturating_add(1)).collect(),
        };
        let itself = |own: &[u32], w: &Arranged| {
            let made = pool::table(f.n, |i| own.get(i).map_or(0.0, |k| f64::from(*k)));
            Column::of(Data::Nums(false, Arc::new(made), None)).after(w.t.failing(f.n))
        };
        if self.asks_of_itself(p, &w, &inner, f)? {
            return Ok(itself(&own, &w));
        }
        let told = self.told_around(p, &w, &inner, f)?;
        if self.each_its_own(&w, &told, &own, f)? {
            return Ok(itself(&own, &w));
        }
        let pairs = self.current(p, &w, told, f)?;
        let mut found: Vec<u32> = vec![0; f.n];
        for (i, r) in pairs {
            let k = own.get(r as usize).copied().unwrap_or(0);
            if let Some(slot) = found.get_mut(i as usize) {
                *slot = match *slot {
                    0 => k,
                    was if was == k => was,
                    // (several current rows that disagree: a total row)
                    _ => u32::MAX,
                };
            }
        }
        let made = built(f.n, |i| {
            Ok(match found.get(i).copied().unwrap_or(0) {
                0 | u32::MAX => V::Blank,
                k => V::Num(f64::from(k)),
            })
        });
        Ok(made.after(w.t.failing(f.n)))
    }

    /// The places that `x` gives in each row of `f`: whole numbers, blank where it is, and the errors.
    fn shifts(&mut self, x: &X, f: &Rc<Frame>) -> Out<(Vec<Option<i128>>, Option<Errors>)> {
        let c = self.scalar(x, f)?;
        let number: Kernel = Arc::new(|v| {
            num(v.get(0)?)?;
            Ok(v.get(0)?.clone())
        });
        let (c, err) = self.applied(&[&c], &number, f.n)?.split();
        let one = |i: usize| shift_arg(&c.get(i)).ok().flatten();
        Ok(((0..f.n).map(one).collect(), err))
    }

    /// `WINDOW` where one row of its relation is the current one of each row of `f`: runs of its order. `None`: another function, several
    /// current rows, or an error.
    pub(super) fn window_between(
        &mut self,
        p: &Placed,
        pick: &Pick,
        f: &Rc<Frame>,
    ) -> Out<Option<super::between::Between>> {
        let Pick::Between([(a, from_start), (b, to_start)]) = pick else {
            return Ok(None);
        };
        let ((first, not), (last, nor)) = (self.shifts(a, f)?, self.shifts(b, f)?);
        let (w, inner) = self.arranged(p, None, f)?;
        if not.is_some() || nor.is_some() || w.t.err.is_some() {
            return Ok(None);
        }
        let told = self.told_around(p, &w, &inner, f)?;
        let mut runs = vec![(0u32, 0u32); f.n];
        let mut last_asked = None;
        for (i, r) in self.current(p, &w, told, f)? {
            if last_asked.replace(i) == Some(i) {
                return Ok(None);
            }
            let part = w.part.get(r as usize).map_or(usize::MAX, |p| *p as usize);
            let start = w.parts.0.get(part).map_or(0, |s| *s as usize);
            let here = w.place.get(r as usize).map_or(0, |p| *p as usize);
            let shift = |of: &[Option<i128>]| of.get(i as usize).copied().flatten().unwrap_or(0);
            let bounds = ((shift(&first), *from_start), (shift(&last), *to_start));
            let run = places_between(bounds, here, list(&w.parts, part).len());
            if let (Some(slot), Some((from, to))) = (runs.get_mut(i as usize), run) {
                *slot = (
                    row_number(start.saturating_add(from)),
                    row_number(start.saturating_add(to)),
                );
            }
        }
        let order = Arc::new(w.parts.1);
        Ok(Some(super::between::Between {
            t: w.t,
            inner,
            order,
            runs,
            by: None,
        }))
    }

    /// `OFFSET`, `INDEX` and `WINDOW`: the rows each row of `f` picks, each once, in the order they are first picked.
    pub(super) fn window_rows(&mut self, p: &Placed, pick: &Pick, f: &Rc<Frame>) -> Out<Tables> {
        let (first, second) = match pick {
            Pick::Shift(x) | Pick::At(x) => (self.shifts(x, f)?, None),
            Pick::Between([(a, _), (b, _)]) => (self.shifts(a, f)?, Some(self.shifts(b, f)?)),
        };
        let (w, inner) = self.arranged(p, None, f)?;
        let told = self.told_around(p, &w, &inner, f)?;
        let pairs = self.current(p, &w, told, f)?;
        let err = either(first.1, second.as_ref().and_then(|(_, e)| e.clone()));
        let err = either(err, w.t.failing(f.n));
        let shift = |i: u32| first.0.get(i as usize).copied().flatten();
        let last = |i: u32| {
            second
                .as_ref()
                .and_then(|(k, _)| k.get(i as usize).copied().flatten())
        };
        let (mut rows, mut cell): (Vec<u32>, Vec<u32>) = (Vec::new(), Vec::new());
        let mut seen: HashSet<u32> = HashSet::new();
        let mut asks = None;
        let mut charged = 0usize;
        for (i, r) in pairs {
            if asks.replace(i) != Some(i) {
                seen.clear();
            }
            let part = w.part.get(r as usize).map_or(usize::MAX, |p| *p as usize);
            let own = list(&w.parts, part);
            let here = w.place.get(r as usize).map_or(0, |p| *p as usize);
            let (from, to) = match pick {
                Pick::Shift(_) => match shift(i).and_then(|d| shifted(here, d)) {
                    Some(at) => (at, at.saturating_add(1)),
                    None => continue,
                },
                Pick::At(_) => match shift(i).filter(|k| *k != 0).and_then(|k| absolute(k, own.len())) {
                    Some(at) => (at, at.saturating_add(1)),
                    None => continue,
                },
                Pick::Between([(_, a), (_, b)]) => {
                    let bounds = ((shift(i).unwrap_or(0), *a), (last(i).unwrap_or(0), *b));
                    match places_between(bounds, here, own.len()) {
                        Some(run) => run,
                        None => continue,
                    }
                }
            };
            let picked = own.get(from.min(own.len())..to.min(own.len())).unwrap_or(&[]);
            rows.extend(picked.iter().filter(|r| seen.insert(**r)));
            cell.resize(rows.len(), i);
            if rows.len() > self.most {
                return refuse(TOO_MANY);
            }
            if rows.len().saturating_sub(charged) > TASK.get() {
                self.step(TASK.get(), rows.len().saturating_sub(charged).saturating_mul(8))?;
                charged = rows.len();
            }
        }
        let rel = self.rel_at(&w.t.rel, &Some(Arc::new(rows)))?;
        Ok(Tables {
            rel,
            cell: Some(Arc::new(cell)),
            count: f.n,
            of: None,
            err,
            order: Order::Same,
        })
    }
}

/// The first place of a window and one past its last, among the `len` of a partition, by its two bounds (`true`: counted from the
/// start) and the place of the current row; `None`: it has no row.
fn places_between((a, b): ((i128, bool), (i128, bool)), here: usize, len: usize) -> Option<(usize, usize)> {
    let len = i128::try_from(len).unwrap_or(i128::MAX);
    let place = |(k, abs): (i128, bool)| match (abs, k.signum()) {
        (false, _) => (here as i128).saturating_add(k),
        (true, 1) => k.saturating_sub(1),
        (true, 0) => 0,
        (true, _) => len.saturating_add(k),
    };
    let from = usize::try_from(place(a).max(0)).ok()?;
    let to = usize::try_from(place(b).min(len.saturating_sub(1))).ok()?;
    (from <= to).then(|| (from, to.saturating_add(1)))
}

/// `t` where the tables of `which` are the error `why`, unless they are one already.
fn failing_where(mut t: Tables, which: &[bool], why: String) -> Tables {
    if which.contains(&true) {
        let wrong = Wrong::new(Fail::dax(why));
        let one = |i: usize| match which.get(i) {
            Some(true) => Err(Arc::clone(&wrong)),
            _ => Ok(V::Blank),
        };
        t.err = either(t.err.take(), built(t.count, one).split().1);
    }
    t
}
