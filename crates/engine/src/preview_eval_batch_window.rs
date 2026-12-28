//! Windows run by the plan by blocks (`docs/batch-evaluation.md`, "Windows"): the relations of all the rows that ask are put in
//! order at once, within their partitions; the current rows are found by a join, by the values of a row around or by those the
//! filters leave of a column; then each picks its rows by their places.
//!
//! Role: rank dax-expression row

use super::super::super::num;
use super::super::super::window::{Blanks, absolute, shift_arg, shifted};
use super::super::plan::windows::{Around, Pick, Placed};
use super::*;

/// Widest relation of which pairs of columns are tried to tell equal rows apart, as in the evaluator.
const PAIRED: usize = 16;

/// Relations in order.
struct Arranged {
    t: Tables,
    /// The partition of each row, and its place there.
    part: Vec<u32>,
    place: Vec<u32>,
    /// The rows of each partition, in order.
    parts: Lists,
    /// The keys of the order asked for.
    order: Vec<Vec<u64>>,
    /// The columns that tell its equal rows apart, for each table.
    chosen: Vec<Vec<usize>>,
}

/// Rows that ask, each with one of its current rows.
type Pairs = Vec<(u32, u32)>;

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
        let g = combined(n, parts);
        if g.first.len() == n {
            return Ok(out);
        }
        for (i, k) in g.of.iter().enumerate() {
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
    fn arranged(&mut self, p: &Placed, f: &Rc<Frame>) -> Out<(Arranged, Rc<Frame>)> {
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
        let part = combined(n, &by);
        let mut order: Vec<Vec<u64>> = Vec::new();
        for (x, desc, blanks) in &p.order {
            let c = self.clause(x, &inner, &mut t)?;
            by.extend(numbers(&c, n, &keys));
            if *blanks != Blanks::Default {
                let last = *blanks == Blanks::Last;
                order.push(pool::table(n, |i| u64::from(c.get(i).is_blank() == last)));
            }
            order.push(self.order(&c, n, *desc, BlankAt::Zero)?);
        }
        let (mut ties, mut chosen) = (Vec::new(), vec![Vec::new(); t.count]);
        if let Some(up) = p.total {
            let mut matched = Vec::with_capacity(p.matchby.len());
            for x in &p.matchby {
                matched.push(self.clause(x, &inner, &mut t)?);
            }
            let open = self.repeated(&t, &by)?;
            if open.contains(&true) {
                let left = match matched.is_empty() {
                    true => self.told_by_columns(p.width, &t, &by, open, &mut ties, &mut chosen)?,
                    false => self.told_by_match(&matched, &t, &by, open, &mut ties)?,
                };
                let why = match matched.is_empty() {
                    true => format!(
                        "{up}() cannot tell the rows of its relation apart: add MATCHBY or ORDERBY columns"
                    ),
                    false => format!("{up}() MATCHBY columns do not identify the rows of the relation"),
                };
                if left.contains(&true) {
                    let wrong = Wrong::new(Fail::dax(why));
                    let one = |i: usize| match left.get(i) {
                        Some(true) => Err(Arc::clone(&wrong)),
                        _ => Ok(V::Blank),
                    };
                    t.err = either(t.err.take(), built(t.count, one).split().1);
                }
            }
        }
        // the rows by partition, then in order
        let keys = order.len().saturating_add(ties.len());
        self.step(n.saturating_mul(keys.max(1)), n.saturating_mul(16))?;
        let all: Vec<&Vec<u64>> = order.iter().chain(&ties).collect();
        let key = |r: u32| all.iter().map(move |k| k.get(r as usize).copied().unwrap_or(0));
        let mut rows: Vec<u32> = (0..n).map(row_number).collect();
        let of = |r: u32| part.of.get(r as usize).copied().unwrap_or(0);
        rows.sort_by(|a, b| of(*a).cmp(&of(*b)).then_with(|| key(*a).cmp(key(*b))));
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
                    run.sort_by_cached_key(|r| t.order.place(*r as usize));
                }
                from = to;
            }
        }
        let mut from = vec![0u32; part.first.len().saturating_add(1)];
        let mut at = vec![0u32; n];
        for (i, r) in rows.iter().enumerate() {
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
            for (i, (slot, k)) in all.iter_mut().zip(own).enumerate() {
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
        let paired = if width <= PAIRED { width } else { 0 };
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
                let t = self.table(&T::Values(*c, true), f)?;
                let (cell, picked) = self.spread(&t, f.n)?;
                let rel = self.rel_at(&t.rel, &picked)?;
                let values = self.rel_column(&rel, 0)?;
                let (a, b) = self.same_numbers(&values, rel.n, own, n)?;
                self.step(rel.n, rel.n.saturating_mul(16))?;
                let of = |i: usize| if f.n == 1 { 0 } else { row_number(place(&cell, i)) };
                let held = a.iter().enumerate().map(|(i, k)| (of(i), *k));
                Ok((Known::Among(held.collect()), b))
            }
        }
    }

    /// The current rows of each row of `f`: of a partition, its first row stands for it where the current row says no more.
    fn current(&mut self, p: &Placed, w: &Arranged, inner: &Rc<Frame>, f: &Rc<Frame>) -> Out<Pairs> {
        let n = w.t.rel.n;
        let (mut one, mut several) = (Vec::new(), Vec::new());
        for (x, a) in &p.current {
            let own = self.scalar(x, inner)?.split().0;
            match self.known_around(&own, n, a, f)? {
                (Known::One(outer), own) => one.push((outer, own)),
                (Known::Among(held), own) => several.push((held, own)),
            }
        }
        // the rows that may be: all, or one for each partition
        let rows: Vec<u32> = match p.by_partition {
            false => (0..n).map(row_number).collect(),
            true => {
                let mut first = vec![u32::MAX; w.parts.0.len().saturating_sub(1)];
                for (r, k) in (0u32..).zip(&w.part) {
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
        pairs.sort_unstable();
        pairs.dedup();
        if !matches!(w.t.order, Order::Same) {
            pairs.sort_by_cached_key(|(i, r)| (*i, w.t.order.place(*r as usize)));
        }
        Ok(pairs)
    }

    /// `RANK` (`Some(true)`: `DENSE`) and `ROWNUMBER`.
    pub(super) fn window(&mut self, p: &Placed, rank: Option<bool>, f: &Rc<Frame>) -> Out<Column> {
        let (w, inner) = self.arranged(p, f)?;
        let pairs = self.current(p, &w, &inner, f)?;
        let own = match rank {
            Some(_) => ranks(&w.part, &w.order, w.t.rel.n, rank),
            None => w.place.iter().map(|p| p.saturating_add(1)).collect(),
        };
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

    /// `OFFSET`, `INDEX` and `WINDOW`: the rows each row of `f` picks, each once, in the order they are first picked.
    pub(super) fn window_rows(&mut self, p: &Placed, pick: &Pick, f: &Rc<Frame>) -> Out<Tables> {
        let (first, second) = match pick {
            Pick::Shift(x) | Pick::At(x) => (self.shifts(x, f)?, None),
            Pick::Between([(a, _), (b, _)]) => (self.shifts(a, f)?, Some(self.shifts(b, f)?)),
        };
        let (w, inner) = self.arranged(p, f)?;
        let pairs = self.current(p, &w, &inner, f)?;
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
                    let len = i128::try_from(own.len()).unwrap_or(i128::MAX);
                    let place = |k: i128, abs: bool| match (abs, k.signum()) {
                        (false, _) => (here as i128).saturating_add(k),
                        (true, 1) => k.saturating_sub(1),
                        (true, 0) => 0,
                        (true, _) => len.saturating_add(k),
                    };
                    let from = place(shift(i).unwrap_or(0), *a).max(0);
                    let to = place(last(i).unwrap_or(0), *b).min(len.saturating_sub(1));
                    if from > to {
                        continue;
                    }
                    let (Ok(from), Ok(to)) = (usize::try_from(from), usize::try_from(to)) else {
                        continue;
                    };
                    (from, to.saturating_add(1))
                }
            };
            let picked = own.get(from.min(own.len())..to.min(own.len())).unwrap_or(&[]);
            rows.extend(picked.iter().filter(|r| seen.insert(**r)));
            cell.resize(rows.len(), i);
            if rows.len() > self.most {
                return refuse(TOO_MANY);
            }
            if rows.len().saturating_sub(charged) > TASK {
                self.step(TASK, rows.len().saturating_sub(charged).saturating_mul(8))?;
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
