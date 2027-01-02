//! Rows of a frame evaluated one by one in the plan by blocks (`docs/dev/engine.md`, "One row at a time"): where an
//! operator cannot hold the filters of all the rows at once, each different row is a frame of its own, whose filters are common
//! ones of the store. It is the same plan, slower: a scan for each row, stopped when asked to and within the memory of the query.
//!
//! Role: evaluate dax-expression cell

use super::super::super::tuples::Tuples;
use super::super::super::{ArgEff, RowB, TCol, Tab, hops_to};
use super::super::plan::{Keeps, Shape, keeps};
use super::*;

/// What an operator may leave behind when it is refused.
pub(super) struct Trying {
    folded: usize,
    inside: usize,
    led_to: Option<(Rc<Frame>, ColId, Column)>,
    given: usize,
}

/// The tables that a `CALCULATE` keeps for the rows of a frame, made once for all the rows that are asked one by one.
pub(super) struct Given {
    of: *const Calc,
    at: Rc<Frame>,
    /// Each table, the rows of it that each table has, and which is each row's.
    tables: Vec<(Tables, Lists, Codes)>,
}

/// Rows of a frame asked together, and which they are.
type Part = (Rc<Frame>, Vec<u32>);

#[cfg(test)]
thread_local! {
    static HITS: RefCell<std::collections::BTreeMap<&'static str, usize>> = const { RefCell::new(std::collections::BTreeMap::new()) };
}

/// Why operators were asked row by row on this thread, and how many times, since it was last asked.
#[cfg(test)]
pub(in super::super) fn single_hits() -> std::collections::BTreeMap<&'static str, usize> {
    HITS.with(RefCell::take)
}

fn wrongs(of: Vec<Option<Wrong>>) -> Option<Errors> {
    let one = |i: usize| match of.get(i) {
        Some(Some(e)) => Err(e.clone()),
        _ => Ok(V::Blank),
    };
    built(of.len(), one).split().1
}

impl Run<'_, '_, '_> {
    pub(super) fn trying(&self) -> Trying {
        Trying {
            folded: self.folded.len(),
            inside: self.inside.len(),
            led_to: self.led_to.clone(),
            given: self.given.len(),
        }
    }

    /// Whether what was refused for the rows of `f` together can be asked of each. A row alone that is refused refuses the
    /// question. (Too many rows are taken by halves of the frame.)
    pub(super) fn goes_one_by_one(&mut self, why: &'static str, f: &Rc<Frame>, before: Trying) -> bool {
        self.folded.truncate(before.folded);
        self.inside.truncate(before.inside);
        self.led_to = before.led_to;
        self.given.truncate(before.given);
        if why == TOO_MANY {
            return false;
        }
        self.stuck |= f.single;
        #[cfg(test)]
        HITS.with(|h| *h.borrow_mut().entry(why).or_default() += usize::from(!self.stuck));
        !self.stuck
    }

    /// The row `r` of `f` under its own filters, all of them common ones.
    pub(super) fn alone(&mut self, f: &Rc<Frame>, r: usize) -> Out<Rc<Frame>> {
        let mut ctx = f.ctx.common();
        ctx.base = self.settled(f, r)?;
        ctx.links = Vec::new();
        Ok(Frame::single(
            (Rc::clone(f), Some(Arc::new(vec![row_number(r)]))),
            ctx,
        ))
    }

    /// The rows of `f` in parts that are asked one after the other, with the rows of each: those that see the same rows of a
    /// table without a key, or under one table given as a filter by `under`, which is then a common one; else each row alone.
    fn in_parts_of(&mut self, f: &Rc<Frame>, under: Option<&Calc>) -> Out<Vec<Part>> {
        let mut by: Vec<(Codes, usize)> = Vec::new();
        let ctx = Rc::clone(&f.ctx);
        for r in &ctx.rowed {
            let map = self.map(f, &r.at)?;
            by.push((self.moved(&r.of, &map)?, 0));
        }
        let rowed = !by.is_empty();
        if let Some(c) = under.filter(|c| !rowed && !c.kept.is_empty()) {
            let mut tables = Vec::with_capacity(c.kept.len());
            self.as_an_argument(f, |run, f| {
                for k in &c.kept {
                    let t = run.table(&k.table, f)?;
                    let of = run.table_of_rows(&t, f.n);
                    if t.count > 1 {
                        by.push((Arc::clone(&of), t.count));
                    }
                    run.step(t.rel.n, t.rel.n.saturating_mul(4))?;
                    tables.push((t.clone(), lists(&t.cell, t.rel.n, t.count), of));
                }
                Ok(())
            })?;
            self.given.push(Given {
                of: std::ptr::from_ref(c),
                at: Rc::clone(f),
                tables,
            });
        }
        if !by.is_empty() && f.n > 1 {
            let g = self.combined(f.n, &by)?;
            let count = g.first.len();
            if count < f.n && (rowed || count > 1) {
                let rows = lists(&Some(Arc::new(g.of)), f.n, count);
                let mut out = Vec::with_capacity(count);
                for k in 0..count {
                    let own = list(&rows, k).to_vec();
                    let mut inner = ctx.child();
                    if let Some(r) = own.first() {
                        for o in std::mem::take(&mut inner.rowed) {
                            let filter = self.settled_rows(&o, f, *r as usize)?;
                            inner.base.filters.push(filter);
                        }
                    }
                    let up = Some(Arc::new(own.clone()));
                    let part = Frame::new(own.len(), Some((Rc::clone(f), up)), Rc::new(inner));
                    out.push((part, own));
                }
                return Ok(out);
            }
        }
        (0..f.n)
            .map(|r| Ok((self.alone(f, r)?, vec![row_number(r)])))
            .collect()
    }

    /// The table that `c` keeps at `i` for the rows of `f`: that made for all the rows `f` is asked for a part of, else made.
    pub(super) fn kept_table(&mut self, c: &Calc, i: usize, f: &Rc<Frame>) -> Out<Tables> {
        if let Some(t) = self.given_table(c, i, f)? {
            return Ok(t);
        }
        match c.kept.get(i) {
            Some(k) => self.table(&k.table, f),
            None => refuse("a filter that is not there"),
        }
    }

    /// Keeps the tables `all` that `c` filters the rows of `f` by, which are made already.
    pub(super) fn give(&mut self, c: &Calc, f: &Rc<Frame>, all: Vec<Tables>) {
        let tables = all.into_iter().map(|t| {
            let rows = lists(&t.cell, t.rel.n, t.count);
            let of = self.table_of_rows(&t, f.n);
            (t, rows, of)
        });
        let tables = tables.collect();
        self.given.push(Given {
            of: std::ptr::from_ref(c),
            at: Rc::clone(f),
            tables,
        });
    }

    /// Whether the tables that `c` filters by are made already, for all the rows that are asked one by one.
    pub(super) fn is_given(&self, c: &Calc) -> bool {
        self.given.iter().any(|g| std::ptr::eq(g.of, c))
    }

    fn given_table(&mut self, c: &Calc, i: usize, f: &Rc<Frame>) -> Out<Option<Tables>> {
        let comes_from = |at: &Rc<Frame>| {
            let mut next = Some(f);
            while let Some(own) = next {
                if Rc::ptr_eq(own, at) {
                    return true;
                }
                next = own.up.as_ref().map(|(up, _)| up);
            }
            false
        };
        let same = |g: &&Given| std::ptr::eq(g.of, c) && comes_from(&g.at);
        let Some(g) = self.given.iter().rev().find(same) else {
            return Ok(None);
        };
        let Some((t, rows, of)) = g.tables.get(i) else {
            return Ok(None);
        };
        // (those of all the rows they were made for)
        if Rc::ptr_eq(f, &g.at) {
            return Ok(Some(t.clone()));
        }
        let map = self.map(f, &g.at)?;
        let which = |i: usize| of.get(place(&map, i)).copied();
        let Some(k) = which(0).filter(|k| (1..f.n).all(|i| which(i) == Some(*k))) else {
            return Ok(None);
        };
        let own = Some(Arc::new(list(rows, k as usize).to_vec()));
        let err = t.err.as_ref().and_then(|e| e.get(k as usize).cloned());
        let (rel, order) = (t.rel.clone(), t.order.at(&own));
        Ok(Some(Tables {
            rel: self.rel_at(&rel, &own)?,
            cell: None,
            count: 1,
            of: None,
            err: err.map(|e| Errors::everywhere(e, 1)),
            order,
        }))
    }

    /// `x` in the different rows of `f`, a part of them after the other.
    pub(super) fn scalar_one_by_one(&mut self, x: &X, f: &Rc<Frame>) -> Out<Column> {
        let needs = self.needs(|r, n| r.needs_x(x, &HashSet::new(), n));
        let (g, map) = self.narrowed(f, &needs)?;
        let under = match x {
            X::Calc(c, _) => Some(c.as_ref()),
            _ => None,
        };
        if self.goes_back_alike(x, &g)? {
            let first = Some(Arc::new(vec![0]));
            let one = Frame::new(1, Some((Rc::clone(&g), first)), Rc::clone(&g.ctx));
            let made = self.scalar(x, &one)?;
            return self.at(&made, &Some(Arc::new(vec![0; f.n])));
        }
        let mut values: Vec<Result<V, Wrong>> = vec![Ok(V::Blank); g.n];
        let given = self.given.len();
        for (part, rows) in self.in_parts_of(&g, under)? {
            let before = self.holding();
            let made = self.scalar(x, &part)?;
            for (i, r) in rows.iter().enumerate() {
                if let Some(slot) = values.get_mut(*r as usize) {
                    *slot = made.read(i).map(std::borrow::Cow::into_owned);
                }
            }
            self.let_go(before)?;
        }
        self.given.truncate(given);
        let made = built(g.n, |i| values.get(i).cloned().unwrap_or(Ok(V::Blank)));
        self.at(&made, &map)
    }

    /// Whether `x` is a value under `ALLSELECTED()` alone, which goes back to the same filters for all the rows of `f`, and
    /// reads nothing else of a row: the total beside each combination of columns of several tables.
    fn goes_back_alike(&mut self, x: &X, f: &Rc<Frame>) -> Out<bool> {
        let X::Calc(c, value) = x else { return Ok(false) };
        let alone = c.set.is_empty() && c.when.is_empty() && c.kept.is_empty() && c.same.is_empty();
        if f.n < 2 || !alone || !c.selected.iter().any(Option::is_none) || !self.back_is_one(f) {
            return Ok(false);
        }
        let needs = self.needs(|r, n| r.needs_x(value, &HashSet::new(), n));
        Ok(needs.rows.is_empty() && needs.whole.is_empty() && needs.slots.is_empty() && !needs.shown)
    }

    /// The table `t` for the different rows of `f`, a part of them after the other.
    pub(super) fn table_one_by_one(&mut self, t: &T, f: &Rc<Frame>) -> Out<Tables> {
        let needs = self.needs(|r, n| r.needs_t(t, &HashSet::new(), n));
        let (g, map) = self.narrowed(f, &needs)?;
        let under = match t {
            T::Calc(c, _) => Some(c.as_ref()),
            _ => None,
        };
        let (mut rels, mut cell, mut empty) = (Vec::new(), Vec::new(), None);
        let mut orders = Vec::new();
        let mut err: Vec<Option<Wrong>> = vec![None; g.n];
        let given = self.given.len();
        for (part, rows) in self.in_parts_of(&g, under)? {
            let before = self.holding();
            let made = self.table(t, &part)?;
            if let Some(own) = made.failing(part.n) {
                for (i, r) in rows.iter().enumerate() {
                    if let Some(slot) = err.get_mut(*r as usize) {
                        *slot = own.get(i).cloned();
                    }
                }
            }
            let (own, picked) = self.spread(&made, part.n)?;
            let rel = self.rel_at(&made.rel, &picked)?;
            let order = made.order.at(&picked);
            self.let_go(before)?;
            let width = self.width(&rel);
            // (a table that is an error has no row, and may not know its columns; one without a row that does tells them)
            if rel.n == 0 {
                if width > 0 {
                    empty.get_or_insert(rel);
                }
                continue;
            }
            self.step(
                rel.n,
                rel.n.saturating_mul(width.saturating_mul(8).saturating_add(48)),
            )?;
            orders.push((rel.n, order));
            let home = |i: usize| rows.get(place(&own, i)).or(rows.first()).copied().unwrap_or(0);
            cell.extend((0..rel.n).map(home));
            rels.push(rel);
        }
        self.given.truncate(given);
        if rels.is_empty() {
            rels.extend(empty);
        }
        let rel = self.together(rels)?;
        Ok(Tables {
            rel,
            cell: Some(Arc::new(cell)),
            count: g.n,
            of: map,
            err: wrongs(err),
            order: Order::after(orders.into_iter()),
        })
    }

    /// Tables of the same columns, one after the other: rows of one table of the model stay so.
    fn together(&mut self, mut rels: Vec<Rel>) -> Out<Rel> {
        if rels.len() < 2 {
            return Ok(rels.pop().unwrap_or_else(Rel::none));
        }
        let home = rels.first().and_then(|r| r.model.as_ref()).map(|(t, _)| *t);
        if let Some(home) =
            home.filter(|h| rels.iter().all(|r| r.model.as_ref().is_some_and(|(t, _)| t == h)))
        {
            let mut rows = Vec::new();
            for r in &rels {
                match r.model.as_ref().and_then(|(_, rows)| rows.as_ref()) {
                    Some(own) => rows.extend_from_slice(own),
                    None => rows.extend((0..r.n).map(row_number)),
                }
            }
            let added = rels
                .into_iter()
                .map(|r| Rel { model: None, ..r })
                .collect::<Vec<_>>();
            let cols = match added.first().is_some_and(|r| !r.cols.is_empty()) {
                true => self.one_after_another(&added)?.cols,
                false => Vec::new(),
            };
            return Ok(Rel {
                n: rows.len(),
                cols,
                model: Some((home, Some(Arc::new(rows)))),
            });
        }
        let mut parts = Vec::with_capacity(rels.len());
        for r in rels {
            let cols = (0..self.width(&r))
                .map(|i| self.rel_column(&r, i))
                .collect::<Out<Vec<_>>>()?;
            parts.push(Rel {
                n: r.n,
                cols,
                model: None,
            });
        }
        self.one_after_another(&parts)
    }

    /// The filters of the row `r` of a frame, all of them common ones.
    pub(super) fn settled(&mut self, f: &Rc<Frame>, r: usize) -> Out<FCtx> {
        let ctx = Rc::clone(&f.ctx);
        let mut base = ctx.base.child();
        base.filters.extend(ctx.links.iter().cloned());
        // (each of the filters that one is made of, by itself)
        for b in &ctx.by {
            match &b.parts {
                None => base.filters.push(self.settled_by(b, f, r)?),
                Some(parts) => self.settled_parts(parts, f, r, &mut base.filters)?,
            }
        }
        for a in &ctx.among {
            match &a.parts {
                None => base.filters.push(self.settled_among(a, f, r)?),
                Some(parts) => self.settled_parts(parts, f, r, &mut base.filters)?,
            }
        }
        for o in &ctx.rowed {
            base.filters.push(self.settled_rows(o, f, r)?);
        }
        for w in &ctx.when {
            let own = place(&self.map(f, &w.at)?, r);
            base.filters.push(self.values_kept(w, own)?);
        }
        Ok(base)
    }

    fn settled_parts(
        &mut self,
        parts: &[super::Part],
        f: &Rc<Frame>,
        r: usize,
        out: &mut Vec<Filter>,
    ) -> Out<()> {
        for p in parts {
            out.push(match p {
                super::Part::By(b) => self.settled_by(b, f, r)?,
                super::Part::Among(a) => self.settled_among(a, f, r)?,
            });
        }
        Ok(())
    }

    /// The rows `o` that the row `r` of `f` sees, as a filter.
    pub(super) fn settled_rows(&mut self, o: &Rowed, f: &Rc<Frame>, r: usize) -> Out<Filter> {
        let own = place(&self.map(f, &o.at)?, r);
        let mut mask = vec![false; self.eng.rows(o.table)?.saturating_add(1)];
        for x in list(&o.lists, o.of.get(own).map_or(usize::MAX, |k| *k as usize)) {
            if let Some(m) = mask.get_mut(*x as usize) {
                *m = true;
            }
        }
        let made = Filter {
            table: o.table,
            cols: Arc::new(o.cols.iter().copied().collect()),
            kind: FKind::Rows(Arc::new(mask)),
        };
        let made = match o.of_cell {
            true => self.eng.of_cell(made),
            false => made,
        };
        Ok(self.settled_from(made, Some(&o.from), f))
    }

    /// `made`, of the rows `from`, for the rows of its table to be told those that say no more of them (`Engine::is_said`).
    fn settled_from(&mut self, made: Filter, from: Option<&rows::Origin>, f: &Rc<Frame>) -> Filter {
        if let Some((from, (of, own))) = from.and_then(|o| Some((o, o.told(made.table)?)))
            && self.eng.rels.iter().any(|r| r.from_one && r.to_one)
            // (the rows were taken before the relationships in use now were, and led elsewhere)
            && !from.tables.iter().any(|t| f.ctx.leads_elsewhere(self.eng, *t))
        {
            // (by the relationships of where the rows became filters, not by those a measure turned on since: the filter on the
            // days they lead to would then be taken for what the rows say by another relationship, and left out)
            self.eng.note_made(&made, (true, of), own, from.rels());
        }
        made
    }

    pub(super) fn settled_by(&mut self, b: &By, f: &Rc<Frame>, r: usize) -> Out<Filter> {
        let own = place(&self.map(f, &b.at)?, r);
        let none = b.none.as_ref().is_some_and(|n| n.get(own) == Some(&true));
        let code = b.codes.get(own).copied().filter(|_| !none);
        let codes: Vec<u32> = code.into_iter().collect();
        let made = self.settled_filter(b.col, b.cols.as_deref(), &codes)?;
        Ok(self.settled_from(made, b.from.as_ref(), f))
    }

    pub(super) fn settled_among(&mut self, a: &Among, f: &Rc<Frame>, r: usize) -> Out<Filter> {
        let own = place(&self.map(f, &a.at)?, r);
        let list = a.of.get(own).map_or(usize::MAX, |k| *k as usize);
        let codes: Vec<u32> = a.lists.codes(list).collect();
        let more = Some(a.cols.as_ref()).filter(|l| l.len() != 1 || !l.contains(&a.col));
        let made = self.settled_filter(a.col, more, &codes)?;
        let made = match a.of_cell {
            true => self.eng.of_cell(made),
            false => made,
        };
        Ok(self.settled_from(made, a.from.as_ref(), f))
    }

    /// Where the rows of `t` lead under `base`, as far as another relationship could lead them elsewhere.
    pub(super) fn links_of(&mut self, base: &FCtx, t: TabId) -> Out<Vec<Filter>> {
        let path = self.eng.expanded_in(base, t);
        let links = self.eng.replaceable_links(&path)?;
        if links.is_empty() {
            return Ok(Vec::new());
        }
        let cols = Arc::new(self.eng.table_cols(t));
        let of = |l| Filter {
            table: t,
            cols: Arc::clone(&cols),
            kind: FKind::Link(l),
        };
        Ok(links.into_iter().map(of).collect())
    }

    /// Takes from `base` the links that say nothing under its relationships: they are kept for when others are used.
    pub(super) fn links_apart(&mut self, base: &mut FCtx) -> Vec<Filter> {
        if !base.filters.iter().any(|f| matches!(f.kind, FKind::Link(_))) {
            return Vec::new();
        }
        let all = std::mem::take(&mut base.filters);
        let (mut idle, mut left) = (Vec::new(), Vec::with_capacity(all.len()));
        for f in all {
            match &f.kind {
                FKind::Link(l)
                    if hops_to(&self.eng.expanded_in(base, f.table), l.to).is_none_or(|h| h == l.hops) =>
                {
                    idle.push(f)
                }
                _ => left.push(f),
            }
        }
        base.filters = left;
        idle
    }

    /// The columns of a table a filter is made of, or its rows, of the table `which` among `t`.
    pub(super) fn tab_of(&mut self, t: &Tables, which: usize, of: &Keeps) -> Out<Option<Tab>> {
        let lineage: Vec<(usize, ColId)> = match of {
            Keeps::Nothing => return Ok(None),
            Keeps::Rows(home) => {
                let rows = rows_of(&t.cell, t.rel.n, t.count, which);
                let rows = match &t.rel.model {
                    Some((_, Some(own))) => gathered(own, &rows),
                    Some((_, None)) => rows,
                    None if rows.is_empty() => Vec::new(),
                    None => return refuse("rows of a table that are not its own as a filter"),
                };
                return Ok(Some(Tab::Rows {
                    table: *home,
                    rows: Arc::new(rows),
                    ext: None,
                }));
            }
            Keeps::Column(i, c) => vec![(*i, *c)],
            Keeps::Several(_, of) | Keeps::Across(of) => of.clone(),
        };
        let rows = Some(Arc::new(rows_of(&t.cell, t.rel.n, t.count, which)));
        let n = rows.as_ref().map_or(0, |r| r.len());
        let (mut cols, mut held) = (
            Vec::with_capacity(lineage.len()),
            Vec::with_capacity(lineage.len()),
        );
        for (i, c) in lineage {
            let v = self.rel_column(&t.rel, i)?;
            held.push(self.at(&v, &rows)?);
            cols.push(TCol::of(c));
        }
        let rel = Rel {
            n,
            cols: held,
            model: None,
        };
        let rows: Tuples = super::super::answer(rel);
        Ok(Some(Tab::Tuples {
            cols: Arc::new(cols),
            rows,
            levels: None,
        }))
    }

    /// [`Run::filtered_by`] of a row alone, as filters of the store: each argument in turn, as `CALCULATE` has them.
    pub(super) fn filtered_alone(
        &mut self,
        c: &Calc,
        spared: &HashMap<TabId, HashSet<TabId>>,
        f: &Rc<Frame>,
    ) -> Out<(Rc<Frame>, Option<Errors>)> {
        let around = f.ctx.base.child();
        let mut failing: Vec<(usize, Errors)> = Vec::new();
        let mut effects = Vec::new();
        let when = c.when.iter().zip(&c.places.when);
        let when = when.map(|((col, (op, test), x, keep), at)| (*col, *op, test, x, *keep, *at));
        let set = c.set.iter().zip(&c.places.set);
        let set = set.map(|((col, test, x, keep), at)| (*col, "==", test, x, *keep, *at));
        for (col, op, test, x, keep, at) in when.chain(set) {
            let v = self.scalar(x, f)?;
            let value = self.comparable(col, test, v, (at, &mut failing), 1)?;
            let when = When {
                col,
                op,
                at: Rc::clone(f),
                test: Arc::clone(test),
                value,
            };
            let filter = self.values_kept(&when, 0)?;
            effects.push(self.eng.set_effect(vec![filter], keep));
        }
        for (i, (k, at)) in c.kept.iter().zip(&c.places.kept).enumerate() {
            let t = self.kept_table(c, i, f)?;
            if let Some(e) = t.failing(1) {
                failing.push((*at, e));
                continue;
            }
            let which = if t.count == 1 { 0 } else { place(&t.of, 0) };
            if let Some(tab) = self.tab_of(&t, which, &k.keeps)? {
                // (what the rows lead to is left as it is, where that is all of it: one table leads to the next)
                if let Tab::Rows { table, rows, .. } = &tab
                    && let Some(less) = spared.get(table).filter(|l| !l.is_empty())
                    && less.len().saturating_add(1) == self.eng.expanded(*table).len()
                {
                    let mut kept = vec![false; self.eng.rows(*table)?.saturating_add(1)];
                    for r in rows.iter() {
                        if let Some(slot) = kept.get_mut(*r as usize) {
                            *slot = true;
                        }
                    }
                    effects.push(ArgEff::Set {
                        filters: vec![Filter {
                            table: *table,
                            cols: Arc::new(self.eng.table_cols(*table)),
                            kind: FKind::Rows(Arc::new(kept)),
                        }],
                        keep: k.keep,
                        also_remove: self.eng.expanded_cols(*table).into_iter().collect(),
                    });
                    continue;
                }
                let filters = match self.made_by_rels(&k.table, &f.ctx.base.rels, 0) {
                    Some(rels) => {
                        let there = FCtx {
                            rels,
                            ..around.child()
                        };
                        self.eng.tab_filters(&there, &tab)?
                    }
                    None => self.eng.tab_filters(&around, &tab)?,
                };
                effects.push(match k.dates {
                    true => self.eng.set_effect(filters, k.keep),
                    false => ArgEff::Set {
                        filters,
                        keep: k.keep,
                        also_remove: Vec::new(),
                    },
                });
            }
        }
        let mut base = around.child();
        let mut turned: Vec<Filter> = Vec::new();
        // (a row whose every column an argument replaces is not read: it may not be there, as what does not depend on it is asked first)
        for r in self.left_as_filters(c) {
            let row = self.row_alone(r, f)?;
            let own = self.turned_alone(&around, &row)?;
            let cols: HashSet<ColId> = own.iter().flat_map(|f| f.cols.iter().copied()).collect();
            self.eng.remove_cols(&mut turned, &cols)?;
            turned.extend(own);
        }
        if !turned.is_empty() {
            let cols: HashSet<ColId> = turned.iter().flat_map(|f| f.cols.iter().copied()).collect();
            self.eng.reset_groups(&mut base, &mut cols.iter().copied());
            match c.of_group {
                true => base.filters.retain(|f| !super::within(f.cols.iter(), &cols)),
                false => self.eng.remove_cols(&mut base.filters, &cols)?,
            }
            base.filters.extend(turned);
        }
        let selected = self.taken_back(c, f);
        let mut whole = Vec::new();
        if !selected.is_empty() {
            let back = self.back_alone(f)?;
            let backs: Vec<_> = (selected.iter())
                .map(|cols| (cols.as_ref(), back.filters.as_slice()))
                .collect();
            whole = self.eng.whole_of_backs(&mut base, &backs);
        }
        let mut gone: HashSet<ColId> = HashSet::new();
        for e in &effects {
            if let ArgEff::Set {
                filters,
                keep: false,
                also_remove,
            } = e
            {
                gone.extend(filters.iter().flat_map(|f| f.cols.iter().copied()));
                gone.extend(also_remove);
            }
        }
        self.eng.remove_cols(&mut base.filters, &gone)?;
        let mut after = super::back::Applied::of(f, gone);
        after.turned = !c.rows.is_empty();
        for cols in selected {
            self.eng.groups_back(&mut base, cols.as_ref());
            match cols {
                None => base.filters.clear(),
                Some(cols) => self.eng.remove_cols(&mut base.filters, cols)?,
            }
        }
        if !c.same.is_empty() {
            let none = (&mut Vec::new(), &mut Vec::new(), &mut Vec::new(), &mut Vec::new());
            if let Some(e) = self.common(&c.same, f, &mut base, none, Some(&mut after.effects))? {
                failing.push((c.places.same, Errors::everywhere(e, 1)));
            }
        }
        for cols in selected {
            let back = self.back_alone(f)?;
            base.filters
                .extend(self.eng.kept_on(back, cols.as_ref(), &whole)?);
        }
        if !whole.is_empty() {
            let named: HashSet<ColId> = selected.iter().flatten().flatten().copied().collect();
            let freed = self.eng.freed_in(&after.effects, &base).map(|mut f| {
                f.extend(after.gone.iter().copied());
                f
            });
            base.filters.extend(self.eng.left_whole(whole, freed, &named)?);
        }
        for e in effects {
            if let ArgEff::Set { filters, .. } = e {
                let cols: Vec<ColId> = filters.iter().flat_map(|f| f.cols.iter().copied()).collect();
                self.eng.reset_groups(&mut base, &mut cols.into_iter());
                after.filters.extend(filters.iter().cloned());
                base.filters.extend(filters);
            }
        }
        failing.sort_by_key(|(at, _)| *at);
        let err = failing
            .into_iter()
            .fold(None, |e, (_, more)| either(e, Some(more)));
        let after = (self.eng.shadow && !c.unwritten).then_some(after);
        Ok((Frame::after(self.alone_under(f, base), after), err))
    }

    /// The row `f` under the filters `base`.
    pub(super) fn alone_under(&self, f: &Rc<Frame>, base: FCtx) -> Rc<Frame> {
        let ctx = Ctx {
            base,
            ..f.ctx.common()
        };
        Frame::single((Rc::clone(f), None), ctx)
    }

    /// The filters that a row becomes under `base`. Where it leads to others one to one, those it has none of are told by the
    /// evaluator's own rule (G893).
    fn turned_alone(&mut self, base: &FCtx, row: &RowB) -> Out<Vec<Filter>> {
        if let RowB::Row { table, row } = row
            && self.paired(base, *table)
        {
            let mut one = vec![false; self.eng.rows(*table)?.saturating_add(1)];
            if let Some(o) = one.get_mut(*row as usize) {
                *o = true;
            }
            return Ok(self.eng.rows_filters(base, *table, one)?);
        }
        Ok(self.eng.transition_one(base, row)?)
    }

    /// The row context `r` where the row `f` is, as the store's transitions read it.
    fn row_alone(&mut self, r: &super::super::plan::Turned, f: &Rc<Frame>) -> Out<RowB> {
        if let Some(table) = r.model {
            let Some((at, rel)) = self.rows.get(r.rows).cloned().flatten() else {
                return refuse("a row that is not there");
            };
            let Some((_, own)) = &rel.model else {
                return refuse("rows of a table that are not its own as a filter");
            };
            let own = place(&through(own, &self.map(f, &at)?), 0);
            return Ok(RowB::Row {
                table,
                row: row_number(own),
            });
        }
        let (mut cols, mut vals) = (Vec::with_capacity(r.cols.len()), Vec::with_capacity(r.cols.len()));
        for (i, c) in &r.cols {
            cols.push(TCol::of(*c));
            vals.push(self.row_column(r.rows, *i, f)?.get(0).into_owned());
        }
        Ok(RowB::Tuple {
            cols: Arc::new(cols),
            vals,
        })
    }
}

/// What the rows of a table of these columns tell as a filter.
pub(super) fn whole_of(eng: &Engine<'_, '_>, shape: &Shape) -> Out<Keeps> {
    let lineage = shape.cols.iter().enumerate();
    let lineage = lineage.filter_map(|(i, c)| Some((i, c.lin?))).collect();
    keeps(eng, shape.model, lineage)
}
