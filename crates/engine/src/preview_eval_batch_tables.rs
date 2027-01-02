//! Tables of the plan by blocks (`docs/dev/engine.md`, "Operators"): each made once for all the rows of a frame, its
//! rows numbered by the one they are for.
//!
//! Role: evaluate dax-expression table

use super::super::cols::{only_texts, spelled, spelling};
use super::super::plan::Summed;
use super::*;
use bicraft_env::seams::Seam;

/// Pairs of a row and a cell up to which the values of a column in each cell are read from the rows it sees.
const FEW_PAIRS: Seam = crate::preview::seam("batch::tables::FEW_PAIRS", 1 << 20, 1 << 9);

/// Rows of a value under which they are read as if each had its own.
const OWN_VALUES: Seam = Seam::new("batch::tables::OWN_VALUES", 2);

impl Run<'_, '_, '_> {
    /// Whether `x`, in the rows of `under`, is a column that is there or the same value for all, none that they have computed.
    fn is_read(&self, under: &T, x: &X) -> bool {
        match (x, under) {
            (X::Row(_, i), T::Select(t, _, keeps, made)) => {
                let kept = match (keeps, t.as_ref()) {
                    (false, _) => 0,
                    (true, T::Model(t, _)) => self.eng.value_cols(*t).len(),
                    // (not known: as if it were)
                    _ => return true,
                };
                let made = i.checked_sub(kept).and_then(|i| made.get(i));
                made.is_none_or(|x| matches!(x, X::Const(_) | X::Row(..) | X::Related(..)))
            }
            (X::Const(_) | X::Row(..) | X::Related(..), _) => true,
            _ => false,
        }
    }

    /// The table `t` for each row of `f`, made once for those that have the same.
    pub(super) fn table(&mut self, t: &T, f: &Rc<Frame>) -> Out<Tables> {
        if let Some(met) = self.met_by_cells(f)? {
            return self.table(t, &met);
        }
        if self.goes_by_regions(f) && self.has_regions(t, 0) {
            return self.table_by_regions(t, f);
        }
        let before = self.trying();
        match roomy_in(self, |r| &mut *r.eng, |r| r.table_at_once(t, f)) {
            Err(Stop::Refused(why)) if self.goes_one_by_one(why, f, before) => self.table_one_by_one(t, f),
            made => made,
        }
    }

    fn table_at_once(&mut self, t: &T, f: &Rc<Frame>) -> Out<Tables> {
        match t {
            T::Slot(s) => {
                let (at, t) = self.slot_tables(*s)?;
                if t.count == 1 {
                    return Ok(Tables { of: None, ..t });
                }
                let of = through(&t.of, &self.map(f, &at)?);
                return Ok(Tables { of, ..t });
            }
            T::Let(bs, t) => {
                let failing = self.bind(bs, f)?;
                return Ok(self.table(t, f)?.after(failing, f.n));
            }
            T::Calc(c, t) => {
                let (inner, failing) = self.calculated_t(c, t, f)?;
                return Ok(self.table(t, &inner)?.after(failing, f.n));
            }
            T::Shown(shown, named) => {
                // (each row has those that the filters on its other columns leave: once for those that have the same)
                let named = named.as_deref();
                if let Some(named) = named
                    && !f.single
                    && self.is_narrowed(named, f)?
                {
                    return self.table_one_by_one(t, f);
                }
                let t = shown;
                // (one table for all the rows, where what it goes back to is the same)
                if f.n > 1 && self.back_is_one(f) {
                    let first = Some((Rc::clone(f), Some(Arc::new(vec![0]))));
                    let around = self.shown_frame(&Frame::new(1, first, Rc::clone(&f.ctx)), named)?;
                    let made = self.table(t, &around)?;
                    if made.count == 1 {
                        return Ok(Tables { of: None, ..made });
                    }
                }
                let around = self.shown_frame(f, named)?;
                return self.table(t, &around);
            }
            T::Values(c, blank) => {
                let same = |(at, of, b, _): &&(Rc<Frame>, ColId, bool, Tables)| {
                    Rc::ptr_eq(at, f) && of == c && b == blank
                };
                if let Some((.., made)) = self.lists.iter().find(same) {
                    return Ok(made.clone());
                }
                let made = self.table_once(t, f)?;
                self.remembers(f);
                remember(&mut self.lists, (Rc::clone(f), *c, *blank, made.clone()));
                return Ok(made);
            }
            _ => {}
        }
        self.table_once(t, f)
    }

    /// The table `t` for the rows of `f` that differ in what it depends on.
    fn table_once(&mut self, t: &T, f: &Rc<Frame>) -> Out<Tables> {
        // (what the values of a column or the rows of a table depend on is told by the filters that reach it)
        let needs = match t {
            T::Model(..) | T::Values(..) => None,
            _ => Some(self.needs(|r, n| r.needs_t(t, &HashSet::new(), n))),
        };
        if needs.as_ref().is_some_and(Self::told_by_rows) {
            return self.made(t, f);
        }
        let (g, map) = match (t, &needs) {
            (T::Model(home, _), _) => self.seeing(f, *home)?,
            (T::Values(c, _), _) => {
                let home = self.eng.col_table(*c)?;
                self.seeing(f, home)?
            }
            (_, Some(needs)) if !needs.none() => self.narrowed(f, needs)?,
            _ if f.n == 1 => (Rc::clone(f), None),
            _ => {
                let one = Frame::new(
                    1,
                    Some((Rc::clone(f), Some(Arc::new(vec![0])))),
                    Rc::clone(&f.ctx),
                );
                (one, Some(Arc::new(vec![0; f.n])))
            }
        };
        let (g, map) = match t {
            T::Filter(src, own, tests) if g.n > 1 => match self.told_by_values(src, *own, tests, &g)? {
                Some((few, of)) => (few, through(&of, &map)),
                None => (g, map),
            },
            _ => (g, map),
        };
        let made = self.made(t, &g)?;
        if made.count == 1 {
            return Ok(Tables { of: None, ..made });
        }
        let of = through(&made.of, &map);
        Ok(Tables { of, ..made })
    }

    /// The rows of `f` that differ in the table `src` and in the values its rows are compared with, for a filter whose
    /// conditions read nothing else of what is around: the cells of one last day have one running period.
    fn told_by_values(
        &mut self,
        src: &T,
        own: Rows,
        tests: &[X],
        f: &Rc<Frame>,
    ) -> Out<Option<(Rc<Frame>, Map)>> {
        let mut around: Vec<&X> = Vec::new();
        if !tests.iter().all(|x| self.read_around(x, own, &mut around)) || around.is_empty() {
            return Ok(None);
        }
        let needs = self.needs(|r, n| r.needs_t(src, &HashSet::new(), n));
        let mut parts = Vec::new();
        if needs.shown || !self.apart_by(f, &needs, &mut parts)? {
            return Ok(None);
        }
        for x in around {
            let c = self.scalar(x, f)?;
            if c.fails() || !self.told_apart(&c, f.n, &mut parts) {
                return Ok(None);
            }
        }
        let (few, of) = self.one_of_each(f, &parts)?;
        Ok(of.is_some().then_some((few, of)))
    }

    /// Adds to `out` the parts of `x` that read what is around the rows `own` and not these; `false`: a part reads both.
    fn read_around<'x>(&mut self, x: &'x X, own: Rows, out: &mut Vec<&'x X>) -> bool {
        let needs = self.needs(|r, n| r.needs_x(x, &HashSet::new(), n));
        if !needs.whole.contains(&own) && !needs.rows.iter().any(|(r, _)| *r == own) {
            if !needs.none() {
                out.push(x);
            }
            return !needs.shown;
        }
        match x {
            X::Row(..) | X::Related(..) => true,
            X::Fun(_, xs) | X::Text(_, xs) | X::Asked(_, xs) => {
                xs.iter().all(|x| self.read_around(x, own, out))
            }
            X::Blank(x) | X::Fails(x) | X::Named(_, x) => self.read_around(x, own, out),
            X::If(xs) => xs.iter().all(|x| self.read_around(x, own, out)),
            X::Cmp(_, _, xs) | X::Both(_, xs) => xs.iter().all(|x| self.read_around(x, own, out)),
            _ => false,
        }
    }

    /// The rows of `f` that see different rows of `t`.
    pub(super) fn seeing(&mut self, f: &Rc<Frame>, t: TabId) -> Out<(Rc<Frame>, Map)> {
        let codes = self.reaching(f, t)?;
        let ctx = Rc::clone(&f.ctx);
        // (what does not reach the table tells nothing apart there)
        let reach = self.eng.reach(&ctx.base, t)?;
        let reaches = |home: TabId| home == t || reach.get(home) == Some(&true);
        let mut parts: Vec<(Arc<Vec<u32>>, usize)> = codes.into_iter().map(|(_, c)| (c, 0)).collect();
        for r in ctx.rowed.iter().filter(|r| reaches(r.table)) {
            let map = self.map(f, &r.at)?;
            parts.push((self.moved(&r.of, &map)?, 0));
        }
        for (l, of) in self.lists_reaching(f, t)? {
            parts.push((of, l.len()));
        }
        if let Some(b) = self.blind(f, t)? {
            parts.push((Arc::new(b.into_iter().map(u32::from).collect()), 2));
        }
        if f.n <= 1 {
            return Ok((Rc::clone(f), None));
        }
        for i in self.tests_on(f, t)? {
            let Some(w) = f.ctx.when.get(i) else { continue };
            match self.map(f, &w.at)? {
                Some(m) => parts.push((m, w.at.n)),
                None => return Ok((Rc::clone(f), None)),
            }
        }
        let g = self.combined(f.n, &parts)?;
        let small = Frame::new(
            g.first.len(),
            Some((Rc::clone(f), Some(Arc::new(g.first)))),
            Rc::clone(&f.ctx),
        );
        Ok((small, Some(Arc::new(g.of))))
    }

    /// The rows of `f` without the filters across a bridge that each of them is a row of: where a cell has one value of every column
    /// such a filter is on, and the filter holds these together, what the cell sees meets it. So the cells of a visual that a measure
    /// filters, its groups being the filter, go together. `None`: there is no such filter, or some row of `f` is not one of its rows.
    pub(super) fn met_by_cells(&mut self, f: &Rc<Frame>) -> Out<Option<Rc<Frame>>> {
        let ctx = Rc::clone(&f.ctx);
        let together = |x: &Filter| matches!(x.kind, FKind::Together(_));
        if f.single || ctx.by.is_empty() || !ctx.base.filters.iter().any(together) {
            return Ok(None);
        }
        if let Some((_, met)) = self.met.iter().find(|(at, _)| Rc::ptr_eq(at, f)) {
            return Ok(met.clone());
        }
        let mut gone = Vec::new();
        for (i, filter) in ctx.base.filters.iter().enumerate() {
            let FKind::Together(k) = &filter.kind else {
                continue;
            };
            if self.eng.bridged_by(&ctx.base, filter)?.is_none() {
                continue;
            }
            let mut codes = Vec::with_capacity(k.columns().len());
            for c in k.columns() {
                let own = |b: &&By| b.col == *c && b.cols.is_none() && b.none.is_none();
                let Some(b) = ctx.by.iter().find(own) else { break };
                let map = self.map(f, &b.at)?;
                codes.push(self.moved(&b.codes, &map)?);
            }
            if codes.len() < k.columns().len() {
                continue;
            }
            self.step(f.n.saturating_mul(codes.len()), 0)?;
            let mut row = Vec::with_capacity(codes.len());
            let held = (0..f.n).looking().all(|r| {
                row.clear();
                row.extend(codes.iter().filter_map(|c| c.get(r).copied()));
                k.holds(&row)
            });
            if held {
                gone.push(i);
            }
        }
        let met = (!gone.is_empty()).then(|| {
            let mut ctx = ctx.child();
            let mut base = ctx.base.child();
            let mut at = 0usize;
            base.filters.retain(|_| {
                at = at.saturating_add(1);
                !gone.contains(&at.saturating_sub(1))
            });
            ctx.base = base;
            Frame::new(f.n, Some((Rc::clone(f), None)), Rc::new(ctx))
        });
        remember(&mut self.met, (Rc::clone(f), met.clone()));
        Ok(met)
    }

    /// Refuses the rows of `f` together where a filter of `t` across a bridge is under filters of theirs that come through a bridge too:
    /// which rows it shows is told with these (Power BI Desktop 2.161.851.0, G986), and each row of `f` is then asked alone. A filter on a
    /// table that a row of `t` leads to one row of changes nothing of it.
    pub(super) fn not_across(&mut self, f: &Rc<Frame>, t: TabId) -> Out<()> {
        let ctx = Rc::clone(&f.ctx);
        let common = ctx.by.is_empty() && ctx.when.is_empty() && ctx.among.is_empty() && ctx.rowed.is_empty();
        if common || self.eng.across(&ctx.base, t)?.is_empty() {
            return Ok(());
        }
        let led = self.eng.expanded_in(&ctx.base, t);
        let cols = (ctx.by.iter().map(|b| b.col))
            .chain(ctx.when.iter().map(|w| w.col))
            .chain(ctx.among.iter().map(|a| a.col));
        let mut on: Vec<TabId> = ctx.rowed.iter().map(|r| r.table).collect();
        for c in cols {
            on.push(self.eng.col_table(c)?);
        }
        let reach = self.eng.reach(&ctx.base, t)?;
        let bridged = |x: &TabId| reach.get(*x) == Some(&true) && !led.iter().any(|(d, _)| d == x);
        match on.iter().any(bridged) {
            true => refuse(TOO_MANY),
            false => Ok(()),
        }
    }

    /// The rows of `t` that each row of `f` sees: which of `t`'s, and whose.
    pub(super) fn seen(&mut self, f: &Rc<Frame>, t: TabId, most: usize) -> Out<(usize, Map, Map)> {
        self.not_across(f, t)?;
        if let Some(led) = self.led_by_rows(f, t)? {
            return self.seen(&led, t, most);
        }
        if let Some((rows, cell)) = self.rows_filtering(f, t)? {
            return Ok((rows.len(), Some(Arc::new(rows)), Some(Arc::new(cell))));
        }
        if let Some(seen) = self.lists_whole(f, t)? {
            return Ok((seen.n, seen.rows, seen.cell));
        }
        // (the same list for every row, last year's days beside each product, is a filter of the store)
        if let Some(g) = self.lists_in_common(f)? {
            return self.seen(&g, t, most);
        }
        // (a row of the frame for each value of a list)
        if let Some((g, back, c)) = self.unrolled(f, t)? {
            let seen = self.reached(&g, t, most, None)?;
            let (mut n, mut rows, mut cell) = (seen.n, seen.rows, through(&back, &seen.cell));
            // (rows as they are in their table are each there once)
            if rows.is_some() && self.led(&f.ctx.base, t, c)?.is_none() {
                // (a row that several values of the list let in is seen once)
                let parts: Vec<_> = rows
                    .iter()
                    .chain(cell.iter())
                    .map(|p| (Arc::clone(p), 0))
                    .collect();
                self.step(n.saturating_mul(2), n.saturating_mul(8))?;
                let first = self.combined(n, &parts)?.first;
                n = first.len();
                let first = Some(Arc::new(first));
                (rows, cell) = (through(&rows, &first), through(&cell, &first));
            }
            return Ok((n, rows, cell));
        }
        let (n, rows) = self.visible(f, t)?;
        let by = self.reaching(f, t)?;
        let blind = self.blind(f, t)?;
        if by.is_empty() && blind.is_none() && self.tests_on(f, t)?.is_empty() {
            return Ok((n, rows, None));
        }
        let seen = self.reached(f, t, most, None)?;
        Ok((seen.n, seen.rows, seen.cell))
    }

    fn made(&mut self, t: &T, f: &Rc<Frame>) -> Out<Tables> {
        // (a table for each row of the frame, in its order)
        let each = |rel: Rel, cell: Map| Tables {
            rel,
            cell,
            count: f.n,
            of: None,
            err: None,
            order: Order::Same,
        };
        match t {
            T::Model(t, blank) => {
                let (mut n, mut rows, mut cell) = self.seen(f, *t, self.most)?;
                if *blank && self.may_see_blank(f, *t)? {
                    let seen = self.sees_blank(f, *t)?;
                    let cells = (0..f.n).filter(|i| seen.get(*i) == Some(&true)).map(row_number);
                    let cells: Vec<u32> = cells.collect();
                    if !cells.is_empty() {
                        // (past the others, blank in every column)
                        let past = row_number(self.eng.rows(*t)?);
                        let mut all = rows.map_or_else(|| (0..n).map(row_number).collect(), |r| r.to_vec());
                        let mut of = cell.map_or_else(|| vec![0; n], |c| c.to_vec());
                        all.resize(n.saturating_add(cells.len()), past);
                        of.extend(cells);
                        n = all.len();
                        (rows, cell) = (Some(Arc::new(all)), Some(Arc::new(of)));
                    }
                }
                let rel = Rel {
                    n,
                    cols: Vec::new(),
                    model: Some((*t, rows)),
                };
                Ok(each(rel, cell))
            }
            T::Values(c, blank) => self.values(*c, *blank, f),
            T::Fixed(up, of) => match self.eng.every(up, of, &f.ctx.base) {
                Ok(tab) => Ok(Tables::one(self.rel_of(&tab)?)),
                Err(e) => Ok(Tables {
                    err: Some(Errors::everywhere(carried(e)?, 1)),
                    ..Tables::one(Rel::none())
                }),
            },
            T::Made(tab) => Ok(Tables::one(self.rel_of(tab)?)),
            T::Filter(src, own, tests) => self.filtered(src, *own, tests, f),
            T::Select(src, own, keeps, xs) => {
                let t = self.table(src, f)?;
                self.selected(t, *own, *keeps, xs, f)
            }
            T::Distinct(src) => {
                // (the different values of expressions of a table's rows, by the cells of one pass)
                if let T::Select(under, _, false, xs) = src.as_ref()
                    && !xs.iter().all(|x| self.is_read(under, x))
                {
                    let by: Vec<usize> = (0..xs.len()).collect();
                    if let Some(made) = self.grouped_at_once(src, &by, Slot::MAX, &[], f)? {
                        return Ok(made);
                    }
                }
                if let Some(made) = self.combinations(src, f)? {
                    return Ok(made);
                }
                let t = self.table(src, f)?;
                let cols = (0..self.width(&t.rel))
                    .map(|i| self.rel_column(&t.rel, i))
                    .collect::<Out<Vec<_>>>()?;
                let first = match self.different_alone(&cols, t.rel.n, t.count, false)? {
                    Some(first) => first,
                    None => self.different(&cols, t.rel.n, &t.cell, t.count)?.first,
                };
                let first = Some(Arc::new(first));
                let rel = self.rel_at(&t.rel, &first)?;
                Ok(Tables {
                    cell: through_cells(&t.cell, &first),
                    rel,
                    order: t.order.at(&first),
                    ..t
                })
            }
            T::First(src, on) => {
                let t = self.table(src, f)?;
                let cols = on.iter().map(|i| self.rel_column(&t.rel, *i));
                let cols = cols.collect::<Out<Vec<_>>>()?;
                let first = match self.different_alone(&cols, t.rel.n, t.count, false)? {
                    Some(first) => first,
                    None => self.different(&cols, t.rel.n, &t.cell, t.count)?.first,
                };
                let first = Some(Arc::new(first));
                let rel = self.rel_at(&t.rel, &first)?;
                Ok(Tables {
                    cell: through_cells(&t.cell, &first),
                    rel,
                    order: t.order.at(&first),
                    ..t
                })
            }
            T::Group(src, by, slot, xs) => {
                if let Some(made) = self.grouped_at_once(src, by, *slot, xs, f)? {
                    return Ok(made);
                }
                let mut t = self.table(src, f)?;
                // (an item may tell the rows of the frame apart)
                let needs = self.needs(|r, n| {
                    n.own_slots.insert(*slot);
                    xs.iter().for_each(|x| r.needs_x(x, &HashSet::new(), n));
                });
                if !needs.none() && !(t.of.is_none() && t.count == f.n) {
                    let (cell, picked) = self.spread(&t, f.n)?;
                    t = Tables {
                        rel: self.rel_at(&t.rel, &picked)?,
                        cell,
                        count: f.n,
                        of: None,
                        err: t.failing(f.n),
                        order: t.order.at(&picked),
                    };
                }
                let cols = by
                    .iter()
                    .map(|i| self.rel_column(&t.rel, *i))
                    .collect::<Out<Vec<_>>>()?;
                let mut g = self.different(&cols, t.rel.n, &t.cell, t.count)?;
                let mut cell = None;
                if by.is_empty() {
                    // (without a column, the rows of each table are one group, even none)
                    g.of = match (&t.cell, t.count) {
                        (Some(cell), 2..) => cell.to_vec(),
                        _ => vec![0; t.rel.n],
                    };
                    g.first = (0..t.count).map(row_number).collect();
                    cell = Some(Arc::new(g.first.clone()));
                }
                let first = Some(Arc::new(g.first));
                let count = first.as_ref().map_or(0, |f| f.len());
                let cell = cell.or_else(|| through_cells(&t.cell, &first));
                let up = match t.count {
                    1 => Some(Arc::new(vec![0; count])),
                    _ if needs.none() => Some(Arc::new(vec![0; count])),
                    _ => cell.clone(),
                };
                let groups = Frame::new(count, Some((Rc::clone(f), up)), Rc::clone(&f.ctx));
                let rows = Tables {
                    rel: t.rel.clone(),
                    cell: Some(Arc::new(g.of)),
                    count,
                    of: None,
                    err: None,
                    order: t.order.clone(),
                };
                self.hold(*slot, Held::Tables(Rc::clone(&groups), rows));
                let mut out = cols.iter().map(|c| self.at(c, &first)).collect::<Out<Vec<_>>>()?;
                let mut failing = None;
                for x in xs {
                    let (c, err) = self.scalar(x, &groups)?.split();
                    failing = either(failing, err);
                    out.push(c);
                }
                let rel = Rel {
                    n: count,
                    cols: out,
                    model: None,
                };
                let order = t.order.at(&first);
                let made = Tables {
                    rel,
                    cell,
                    order,
                    ..t
                };
                let err = made.with_rows(failing);
                Ok(Tables { err, ..made })
            }
            T::Summed(s) => self.summed(s, f),
            T::Instead(ts) => {
                let [first, other] = ts.as_ref();
                let made = self.table(first, f)?;
                match made.err {
                    None => Ok(made),
                    Some(_) => self.table(other, f),
                }
            }
            T::Window(w, pick) => self.window_rows(w, pick, f),
            T::Top(k, src, own, keys) => {
                if let Some(b) = self.between(t, f)? {
                    let (made, rows) = self.written_out(&b, f)?;
                    let desc = keys.first().is_some_and(|(_, desc)| *desc);
                    return Ok(Tables {
                        order: b.by_its_keys(desc, &made.order, &rows),
                        ..made
                    });
                }
                let t = match self.first_held(k, src, *own, keys, f)? {
                    Some(t) => t,
                    None => match self.first_values(k, src, *own, keys, f)? {
                        Some(few) => self.table(src, &few)?,
                        None => self.table(src, f)?,
                    },
                };
                self.topped(t, *own, (k, None), keys, f)
            }
            T::Page(p) => self.paged(p, f),
            T::Cross(ts) => {
                let mut made: Option<(Rel, Map, Order)> = None;
                let mut failing = None;
                for t in ts {
                    let t = self.table(t, f)?;
                    failing = either(failing, t.failing(f.n));
                    let (cell, picked) = self.spread(&t, f.n)?;
                    let rel = self.rel_at(&t.rel, &picked)?;
                    let width = self.width(&rel);
                    let cols = (0..width)
                        .map(|i| self.rel_column(&rel, i))
                        .collect::<Out<Vec<_>>>()?;
                    let rel = Rel {
                        n: rel.n,
                        cols,
                        model: None,
                    };
                    made = Some(match made {
                        None => (rel, cell, t.order.at(&picked)),
                        Some((a, of, order)) => {
                            let key = |c: &Map, n: usize| match c {
                                Some(c) => Arc::clone(c),
                                None => Arc::new(pool::table(n, row_number)),
                            };
                            let pairs =
                                self.joined((a.n, vec![key(&of, a.n)]), (rel.n, vec![key(&cell, rel.n)]))?;
                            let (x, y) = (Some(Arc::new(pairs.0)), Some(Arc::new(pairs.1)));
                            let mut one = self.rel_at(&a, &x)?;
                            one.cols.extend(self.rel_at(&rel, &y)?.cols);
                            let cell = Some(Arc::new(gathered(
                                &key(&of, a.n),
                                x.as_ref().map_or(&[][..], |x| x),
                            )));
                            let then = t.order.at(&picked).at(&y);
                            (one, cell, Order::Both(Arc::new(order.at(&x)), Arc::new(then)))
                        }
                    });
                }
                match made {
                    Some((rel, cell, order)) => Ok(Tables {
                        err: failing,
                        order,
                        ..each(rel, cell)
                    }),
                    None => refuse("CROSSJOIN without a table"),
                }
            }
            T::Over(o) => self.table_over(o, f),
            T::Joined(j) => self.natural(j, f),
            T::Under(only, t) => self.under_only(only, t, f),
            T::Each(src, own, more, outer) => {
                let t = self.table(src, f)?;
                let needs = self.outer(*own, |r, n| r.needs_t(more, &HashSet::new(), n));
                let (inner, t) = self.opened_alike(t, *own, f, &needs)?;
                let u = self.table(more, &inner)?;
                let err = t.with_rows(u.failing(inner.n));
                let (left, right) = self.spread(&u, inner.n)?;
                // (a row whose table is empty stays, with one of blanks: past the rows of the second)
                let (left, right) = match outer {
                    true => with_the_rowless(inner.n, u.rel.n, &left, &right),
                    false => (left, right),
                };
                let mut cols = Vec::new();
                for i in 0..self.width(&t.rel) {
                    let c = self.rel_column(&t.rel, i)?;
                    cols.push(self.at(&c, &left)?);
                }
                let more = match outer {
                    true => self.rel_or_blanks(&u.rel, &right)?,
                    false => self.rel_at(&u.rel, &right)?,
                };
                for i in 0..self.width(&more) {
                    cols.push(self.rel_column(&more, i)?);
                }
                let rel = Rel {
                    n: more.n,
                    cols,
                    model: None,
                };
                Ok(Tables {
                    cell: match t.count {
                        1 => None,
                        _ => through(&t.cell, &left),
                    },
                    rel,
                    err,
                    order: Order::Both(Arc::new(t.order.at(&left)), Arc::new(u.order.at(&right))),
                    ..t
                })
            }
            T::Cells(c) => {
                if let Some(made) = self.cells_in_cells(c, f)? {
                    return Ok(made);
                }
                if let Some(made) = self.cells_by_rows(c, f)? {
                    return Ok(made);
                }
                let (rel, err) = self.cells(c, None, f)?;
                Ok(Tables {
                    err,
                    ..each(rel, None)
                })
            }
            T::Dates(d) => self.dates(d, f),
            T::Set(how, ts, made) => self.set(*how, ts, made, f),
            T::One(xs) => {
                if f.n == 1 && xs.len() > 1 && f.ctx.alike() {
                    let ctx = Rc::clone(&f.ctx);
                    self.days_of_row(xs, &ctx.base)?;
                }
                let (mut cols, mut failing) = (Vec::with_capacity(xs.len()), None);
                for x in xs {
                    let (c, err) = self.scalar(x, f)?.split();
                    failing = either(failing, err);
                    cols.push(c);
                }
                let rel = Rel {
                    n: f.n,
                    cols,
                    model: None,
                };
                // (said row by row: readers that keep, pair or drop rows know by it whose each is)
                let own = (f.n != 1).then(|| Arc::new(pool::table(f.n, row_number)));
                Ok(Tables {
                    err: failing,
                    ..each(rel, own)
                })
            }
            T::Numbered(t) => {
                let t = self.table(t, f)?;
                let n = t.rel.n;
                self.step(n, n.saturating_mul(16))?;
                let mut read: Vec<u32> = pool::table(n, row_number);
                if !matches!(t.order, Order::Same) {
                    t.order.sort(&mut read);
                }
                let mut met = vec![0u32; t.count];
                let mut at = vec![0u32; n];
                for i in &read {
                    let cell = if t.count == 1 {
                        0
                    } else {
                        place(&t.cell, *i as usize)
                    };
                    let of = met.get_mut(cell);
                    if let (Some(k), Some(slot)) = (of, at.get_mut(*i as usize)) {
                        *slot = *k;
                        *k = k.saturating_add(1);
                    }
                }
                let number = built(n, |i| Ok(V::Num(at.get(i).copied().unwrap_or(0).into())));
                let mut t = t;
                t.rel.cols.push(number);
                Ok(t)
            }
            T::Levels(t, _) => self.table(t, f),
            T::Leveled(t, by, level) => {
                let t = self.table(t, f)?;
                self.leveled(t, by, *level)
            }
            T::Slot(_) | T::Let(..) | T::Calc(..) | T::Shown(..) => self.table(t, f),
        }
    }

    /// The rows of `t` in the order of a `ROLLUP`: by the column `level`, then by `by` in turn, each value at the place where
    /// the rows of its table first have it.
    fn leveled(&mut self, t: Tables, by: &[usize], level: usize) -> Out<Tables> {
        let n = t.rel.n;
        let width = by.len().saturating_add(2);
        self.step(
            n.saturating_mul(width),
            n.saturating_mul(width).saturating_mul(16),
        )?;
        let mut read: Vec<u32> = pool::table(n, row_number);
        t.order.sort(&mut read);
        let mut keys: Vec<Vec<u32>> = Vec::with_capacity(width);
        // (the levels were put one after the other)
        for i in std::iter::once(&level).chain(by) {
            let c = self.rel_column(&t.rel, *i)?;
            let g = self.different(&[c], n, &t.cell, t.count)?;
            let mut first = vec![NONE; g.first.len()];
            for (at, row) in (0u32..).zip(&read).looking() {
                let of = g.of.get(*row as usize).and_then(|k| first.get_mut(*k as usize));
                if let Some(slot) = of.filter(|s| **s == NONE) {
                    *slot = at;
                }
            }
            keys.push(gathered(&first, &g.of));
        }
        let looks = pool::Looks::default();
        read.sort_by(|a, b| {
            looks.step();
            let of = |k: &Vec<u32>, i: &u32| k.get(*i as usize).copied();
            let each = keys.iter().map(|k| of(k, a).cmp(&of(k, b)));
            each.fold(std::cmp::Ordering::Equal, std::cmp::Ordering::then)
        });
        let rows = Some(Arc::new(read));
        Ok(Tables {
            rel: self.rel_at(&t.rel, &rows)?,
            cell: through_cells(&t.cell, &rows),
            order: Order::Same,
            ..t
        })
    }

    /// `SUMMARIZE` by the rows of each group: the groups by their columns, and what is made of each where its rows are
    /// the filter and its columns' values a row.
    fn summed(&mut self, s: &Summed, f: &Rc<Frame>) -> Out<Tables> {
        let t = self.table(&s.source, f)?;
        let needs = self.needs(|r, n| {
            n.own_rows.extend([s.rows, s.own]);
            n.own_slots.insert(s.slot);
            let all = s.by.iter().chain(&s.values);
            all.for_each(|x| r.needs_x(x, &HashSet::new(), n));
        });
        let (inner, t) = self.opened(t, s.rows, f, &needs)?;
        let (mut by, mut failing) = (Vec::with_capacity(s.by.len()), None);
        for x in &s.by {
            let (c, err) = self.scalar(x, &inner)?.split();
            failing = either(failing, err);
            by.push(c);
        }
        let before = t.with_rows(failing);
        let g = self.different(&by, t.rel.n, &t.cell, t.count)?;
        let count = if t.rel.n == 0 { 0 } else { g.first.len() };
        let first = Some(Arc::new(g.first));
        let cell = through_cells(&t.cell, &first);
        let up = match (t.count, needs.none()) {
            (1, _) | (_, true) => Some(Arc::new(vec![0; count])),
            _ => cell.clone(),
        };
        // (`ALLSELECTED` goes back to the filters around and to the rows summarized)
        let shown = needs.shown.then(|| (Rc::clone(f), t.clone(), s.rows));
        let groups = Frame::showing(count, Some((Rc::clone(f), up)), Rc::clone(&f.ctx), shown);
        let rows = Tables {
            rel: t.rel.clone(),
            cell: Some(Arc::new(g.of)),
            count,
            of: None,
            err: None,
            order: t.order.clone(),
        };
        self.hold(s.slot, Held::Tables(Rc::clone(&groups), rows));
        let mut out = by.iter().map(|c| self.at(c, &first)).collect::<Out<Vec<_>>>()?;
        let own = Rel {
            n: count,
            cols: out.clone(),
            model: None,
        };
        self.set_rows(s.own, &groups, own);
        let mut failing = None;
        for x in &s.values {
            let (c, err) = self.scalar(x, &groups)?.split();
            failing = either(failing, err);
            let plain = matches!(&c.data, Data::Coded(Dict::Model(..), _));
            out.push(if plain { c } else { self.spelled_once(c, count)? });
        }
        let order = t.order.at(&first);
        let made = Tables {
            rel: Rel {
                n: count,
                cols: out,
                model: None,
            },
            cell,
            order,
            err: before,
            ..t
        };
        let err = made.with_rows(failing);
        Ok(Tables { err, ..made })
    }

    /// The rows of `t` with the columns `xs` makes, after their own (`keeps`) or alone.
    pub(super) fn selected(
        &mut self,
        t: Tables,
        own: Rows,
        keeps: bool,
        xs: &[X],
        f: &Rc<Frame>,
    ) -> Out<Tables> {
        let needs = self.outer(own, |r, n| {
            xs.iter().for_each(|x| r.needs_x(x, &HashSet::new(), n));
        });
        let (inner, t) = self.opened_alike(t, own, f, &needs)?;
        let mut cols = Vec::new();
        let model = t.rel.model.clone().filter(|_| keeps);
        if model.is_some() {
            cols.clone_from(&t.rel.cols);
        } else if keeps {
            for i in 0..self.width(&t.rel) {
                cols.push(self.rel_column(&t.rel, i)?);
            }
        }
        // (read or not, the error of a column is the table's: the first row's, its columns in turn)
        let mut failing = None;
        for x in xs {
            let (c, err) = self.scalar(x, &inner)?.split();
            failing = either(failing, err);
            let plain = matches!(&c.data, Data::Coded(Dict::Model(..), _));
            cols.push(if plain { c } else { self.spelled_in_each(c, &t)? });
        }
        let rel = Rel {
            n: t.rel.n,
            cols,
            model,
        };
        let err = t.with_rows(failing);
        Ok(Tables { rel, err, ..t })
    }

    /// [`Run::spelled_once`] in each of the tables of `t`, whose rows have the values `c`: how one cell of a visual spells a text is
    /// nothing to another.
    fn spelled_in_each(&mut self, c: Column, t: &Tables) -> Out<Column> {
        let n = t.rel.n;
        let Some(cell) = t.cell.as_ref().filter(|_| t.count > 1) else {
            return self.spelled_once(c, n);
        };
        let one = self.spelled_once(c.clone(), n)?;
        let as_it_was = match (&c.data, &one.data) {
            (Data::Coded(_, a), Data::Coded(_, b)) if Arc::ptr_eq(a, b) => true,
            (Data::Coded(..) | Data::Vals(_), Data::Coded(..)) => {
                self.step(n, 0)?;
                (0..n).looking().all(|i| match (&*c.get(i), &*one.get(i)) {
                    (V::Text(a), V::Text(b)) => a == b,
                    _ => true,
                })
            }
            _ => true,
        };
        let Data::Coded(_, codes) = &one.data else {
            return Ok(one);
        };
        if as_it_was {
            return Ok(one);
        }
        self.step(n, n.saturating_mul(16))?;
        let mut first: HashMap<(u32, u32), u32> = HashMap::new();
        let rows = codes.iter().zip(cell.iter()).enumerate().looking();
        let picked: Vec<u32> = rows
            .map(|(i, (k, cell))| *first.entry((*cell, *k)).or_insert(row_number(i)))
            .collect();
        Ok(Column {
            err: c.err.clone(),
            ..Column::of(c.data).at(&picked)
        })
    }

    /// A column a table function made, its texts that are one value under one spelling: the first met.
    pub(super) fn spelled_once(&mut self, c: Column, n: usize) -> Out<Column> {
        let keys = self.keys();
        match &c.data {
            // (texts told apart already, or that their column would)
            Data::Coded(Dict::Own(v, len, false), codes) if matches!(&v.data, Data::Texts(t) if keys.tells_apart(t)) => {
                Ok(Column {
                    data: Data::Coded(Dict::Own(Arc::clone(v), *len, true), Arc::clone(codes)),
                    err: c.err,
                })
            }
            Data::Coded(Dict::Own(v, len, false), codes)
                if matches!(v.data, Data::Vals(_) | Data::Texts(_)) =>
            {
                self.step(len.saturating_mul(4), codes.len().saturating_mul(4))?;
                let _keys = self.keyed(*len, v, v)?;
                Ok(match spelled(v, *len, codes, &keys) {
                    None => Column {
                        data: Data::Coded(
                            Dict::Own(Arc::clone(v), *len, only_texts(v, *len)),
                            Arc::clone(codes),
                        ),
                        err: c.err,
                    },
                    Some((values, len, of)) => {
                        let alone = only_texts(&values, len);
                        Column {
                            data: Data::Coded(Dict::Own(Arc::new(values), len, alone), Arc::new(of)),
                            err: c.err,
                        }
                    }
                })
            }
            // (amounts beside decimal numbers: nothing is spelled)
            Data::Vals(v) if !v.iter().any(|v| matches!(v, V::Text(_))) => Ok(c),
            Data::Vals(_) => {
                self.step(n.saturating_mul(4), n.saturating_mul(4))?;
                let _keys = self.keyed(n, &c, &c)?;
                let g = grouped::<_, std::hash::DefaultHasher>(n, |i| spelling(&c.get(i), &keys));
                let values = Column::of(c.data.clone()).at(&g.first);
                let alone = only_texts(&values, g.first.len());
                Ok(Column {
                    data: Data::Coded(Dict::Own(Arc::new(values), g.first.len(), alone), Arc::new(g.of)),
                    err: c.err,
                })
            }
            _ => Ok(c),
        }
    }

    fn values(&mut self, c: ColId, blank: bool, f: &Rc<Frame>) -> Out<Tables> {
        let t = self.eng.col_table(c)?;
        let dict = self.dict(c)?;
        let by = self.reaching(f, t)?;
        let blind = self.blind(f, t)?;
        let reach = self.eng.reach(&f.ctx.base, t)?;
        let mut rows_of = f.ctx.rowed.iter().map(|r| r.table);
        let rowed = rows_of.any(|home| home == t || reach.get(home) == Some(&true));
        let plain = self.tests_on(f, t)?.is_empty() && self.lists_reaching(f, t)?.is_empty();
        if by.is_empty() && blind.is_none() && plain && !rowed {
            // (in the evaluator's own order)
            let codes = self.eng.values_codes(&f.ctx.base, c, blank)?;
            let rel = Rel {
                n: codes.len(),
                cols: vec![Column::of(Data::Coded(dict, Arc::new(codes)))],
                model: None,
            };
            return Ok(Tables {
                rel,
                cell: None,
                count: 1,
                of: f.n.ne(&1).then(|| Arc::new(vec![0; f.n])),
                err: None,
                order: Order::Same,
            });
        }
        // (the combinations of the cells' columns and this one that rows hold, listed by the store; few rows, or rows
        // that nearly each have a value of their own, are joined to the cells in less time)
        let (rows, values) = (self.eng.rows(t)?, self.eng.col(c)?.values.len());
        let many =
            rows.saturating_mul(f.n) > FEW_PAIRS.get() && values.saturating_mul(OWN_VALUES.get()) < rows;
        if many && blind.is_none() && plain && !rowed && !(blank && self.may_see_blank(f, t)?) {
            // (a cell told by this very column has that value, or none)
            if let Some((_, codes)) = by.iter().find(|(k, _)| *k == c)
                && let Some(counted) = self.eng.counted_col(t)
            {
                // (from the keys that rows hold, where nothing else tells the cells apart)
                let with = match self.with_rows(Agg::CountRows, counted, f, 0)? {
                    Some(with) => Some(with),
                    None => {
                        let rows = self.aggregate(Agg::CountRows, counted, f)?;
                        let held = |i: usize| !rows.get(i).is_blank();
                        (!rows.fails()).then(|| pool::table(f.n, held))
                    }
                };
                if let Some(with) = with {
                    let held = (0..f.n).filter(|i| with.get(*i) == Some(&true)).map(row_number);
                    let held: Vec<u32> = held.collect();
                    let codes = Arc::new(gathered(codes, &held));
                    let rel = Rel {
                        n: held.len(),
                        cols: vec![Column::of(Data::Coded(dict, Arc::clone(&codes)))],
                        model: None,
                    };
                    return Ok(Tables {
                        rel,
                        cell: Some(Arc::new(held)),
                        count: f.n,
                        of: None,
                        err: None,
                        order: Order::Codes(codes),
                    });
                }
            }
            let rows = met::Facts {
                tabs: vec![t],
                replaced: HashSet::new(),
                as_filters: false,
            };
            if let Some(made) = self.met(&T::Values(c, true), &rows, f)?
                && let Some(made) = self.only_held(made, (t, c), f)?
            {
                return Ok(made);
            }
        }
        let before = self.holding();
        let (n, rows, cell) = match self.seen(f, t, most_seen(f)) {
            Err(Stop::Refused(TOO_MANY)) if f.n > 1 => {
                self.let_go(before)?;
                return self.values_in_parts(c, blank, f);
            }
            seen => seen?,
        };
        let codes = self.row_codes(c)?;
        let codes = self.moved(&codes, &rows)?;
        let cell = cell.unwrap_or_else(|| Arc::new(vec![0; n]));
        self.step(n, n.saturating_mul(8))?;
        let g = self.combined(n, &[(Arc::clone(&cell), 0), (Arc::clone(&codes), 0)])?;
        let (mut cells, mut of) = (gathered(&cell, &g.first), gathered(&codes, &g.first));
        // the row the unmatched ones lead to, blank in every column
        if blank && self.may_see_blank(f, t)? {
            let seen = self.sees_blank(f, t)?;
            let met: HashSet<u32> = cells
                .iter()
                .zip(&of)
                .filter(|(_, c)| **c == 0)
                .map(|(c, _)| *c)
                .collect();
            for i in (0..f.n).filter(|i| seen.get(*i) == Some(&true)).looking() {
                if !met.contains(&row_number(i)) {
                    cells.push(row_number(i));
                    of.push(0);
                }
            }
        }
        let of = Arc::new(of);
        let order = Order::Codes(Arc::clone(&of));
        let rel = Rel {
            n: of.len(),
            cols: vec![Column::of(Data::Coded(dict, of))],
            model: None,
        };
        Ok(Tables {
            rel,
            cell: Some(Arc::new(cells)),
            count: f.n,
            of: None,
            err: None,
            order,
        })
    }

    /// The values of `c` listed in `made` for each row of `f`, without those that no row of the table `t` has there: the store may
    /// list some of them too.
    fn only_held(&mut self, made: Tables, (t, c): (TabId, ColId), f: &Rc<Frame>) -> Out<Option<Tables>> {
        let (Some(counted), Data::Coded(_, codes)) =
            (self.eng.counted_col(t), self.rel_column(&made.rel, 0)?.data)
        else {
            return Ok(None);
        };
        let n = made.rel.n;
        let cell = made.cell.clone().unwrap_or_else(|| Arc::new(vec![0; n]));
        let home = Frame::new(n, Some((Rc::clone(f), Some(cell))), Rc::clone(&f.ctx));
        let mut ctx = f.ctx.child();
        ctx.by.push(By {
            col: c,
            at: Rc::clone(&home),
            codes,
            none: None,
            cols: None,
            from: None,
            parts: None,
        });
        let pairs = Frame::new(n, Some((home, None)), Rc::new(ctx));
        let rows = self.aggregate(Agg::CountRows, counted, &pairs)?;
        if rows.fails() {
            return Ok(None);
        }
        let held = pool::table(n, |i| !rows.get(i).is_blank());
        let (kept, _) = self.kept(&Column::of(Data::Flags(Arc::new(held))), n)?;
        let rel = self.rel_at(&made.rel, &kept)?;
        let Data::Coded(_, codes) = self.rel_column(&rel, 0)?.data else {
            return Ok(None);
        };
        Ok(Some(Tables {
            cell: through_cells(&made.cell, &kept),
            rel,
            order: Order::Codes(codes),
            ..made
        }))
    }

    /// [`Run::values`], half of the rows of `f` after the other where they see too many rows together.
    fn values_in_parts(&mut self, c: ColId, blank: bool, f: &Rc<Frame>) -> Out<Tables> {
        let (mut codes, mut cells) = (Vec::new(), Vec::new());
        let parts = self.halves(f, |run, part| run.values(c, blank, part))?;
        for (t, from) in parts.iter().zip([0, f.n / 2]) {
            let Data::Coded(_, own) = &self.rel_column(&t.rel, 0)?.data else {
                return refuse("values without their codes");
            };
            codes.extend_from_slice(own);
            cells.extend((0..t.rel.n).map(|i| row_number(from.saturating_add(place(&t.cell, i)))));
        }
        let codes = Arc::new(codes);
        let rel = Rel {
            n: codes.len(),
            cols: vec![Column::of(Data::Coded(self.dict(c)?, Arc::clone(&codes)))],
            model: None,
        };
        Ok(Tables {
            rel,
            cell: Some(Arc::new(cells)),
            count: f.n,
            of: None,
            err: None,
            order: Order::Codes(codes),
        })
    }

    /// `FILTER`: joined by the conditions that are equalities with the frame's values, then judged.
    pub(super) fn filtered(&mut self, src: &T, own: Rows, tests: &[X], f: &Rc<Frame>) -> Out<Tables> {
        let (g, taken) = self.kept_by_codes(src, own, tests, f)?;
        let tests = tests.get(taken..).unwrap_or(&[]);
        if let Some(made) = self.kept_before_cells(src, own, tests, &g)? {
            return Ok(made);
        }
        // (a condition that no member without a row of the facts meets)
        let never = tests.first().and_then(|x| self.without_rows(x, own));
        let t = match never {
            Some((v, facts)) if truth(&v).is_ok_and(|t| !t) => self.met(src, &facts, f)?,
            _ => None,
        }
        .map_or_else(
            || {
                // (the cells that a condition on their values leaves out are not written)
                if let T::Cells(c) = src {
                    self.sieve = super::plain::Sieve::of(c, own, tests);
                }
                let made = self.table(src, &g);
                self.sieve = None;
                made
            },
            Ok,
        )?;
        let needs = self.outer(own, |r, n| {
            tests.iter().for_each(|x| r.needs_x(x, &HashSet::new(), n));
        });
        // (rows between limits of the row that asks: these alone are paired with it; what it compares with is read under its own
        // filters, not among the rows that the conditions before keep)
        if !needs.none()
            && !needs.shown
            && f.n > 1
            && let Some((b, rest)) = self.within_limits(&t, own, tests, f)?
        {
            let (joined, _) = self.written_out(&b, f)?;
            let opened = self.opened(joined, own, f, &Needs::default())?;
            return self.judged_in(opened, own, rest, f);
        }
        let mut left: Vec<&X> = tests.iter().collect();
        let (inner, t) = if needs.none() || needs.shown {
            self.opened_alike(t, own, f, &needs)?
        } else {
            let (inner, same) = self.opened(t.clone(), own, f, &Needs::default())?;
            match self.matched(&same, own, &inner, tests, f)? {
                Some(((cell, rows), rest)) => {
                    left = rest.iter().collect();
                    let rows = Some(Arc::new(rows));
                    let joined = Tables {
                        rel: self.rel_at(&same.rel, &rows)?,
                        cell: Some(Arc::new(cell)),
                        count: f.n,
                        of: None,
                        err: same.failing(f.n),
                        order: same.order.at(&rows),
                    };
                    self.opened(joined, own, f, &Needs::default())?
                }
                None => self.opened_alike(t, own, f, &needs)?,
            }
        };
        self.judged_in((inner, t), own, left, f)
    }

    /// The rows `t`, which the frame `inner` is, that the conditions `left` keep, one after the other.
    fn judged_in(
        &mut self,
        (mut inner, mut t): (Rc<Frame>, Tables),
        own: Rows,
        left: Vec<&X>,
        f: &Rc<Frame>,
    ) -> Out<Tables> {
        // the errors of the conditions, of all the rows there are at first
        let (all, cells, order) = (t.rel.n, t.cell.clone(), t.order.clone());
        let mut from: Map = None;
        let mut failing: Option<Errors> = None;
        for x in left {
            let c = self.scalar(x, &inner)?;
            let (picked, err) = self.kept(&c, t.rel.n)?;
            if let Some(e) = err {
                let e = match &from {
                    None => e,
                    Some(from) => e.spread(from, all),
                };
                failing = either(failing, Some(e));
            }
            if picked.is_none() {
                continue;
            }
            let up = through(&self.map(&inner, f)?, &picked);
            from = through(&from, &picked);
            t = Tables {
                rel: self.rel_at(&t.rel, &picked)?,
                cell: through_cells(&t.cell, &picked),
                order: t.order.at(&picked),
                ..t
            };
            // (the rows `ALLSELECTED` goes back to are all those of the table)
            let shown = inner.shown.clone();
            inner = Frame::showing(t.rel.n, Some((Rc::clone(f), up)), Rc::clone(&f.ctx), shown);
            self.set_rows(own, &inner, t.rel.clone());
        }
        let cell = |i: usize| if t.count == 1 { 0 } else { place(&cells, i) };
        let own = failing.and_then(|e| order.firsts(&e, t.count, cell));
        let err = either(t.err.take(), own);
        Ok(Tables { err, ..t })
    }

    /// The rows `rows` of `r`, one past its last being blank in every column.
    pub(super) fn rel_or_blanks(&mut self, r: &Rel, rows: &Map) -> Out<Rel> {
        let n = rows.as_ref().map_or(r.n, |m| m.len());
        let mut cols = Vec::new();
        for i in 0..self.width(r) {
            let c = self.rel_column(r, i)?;
            let of = |i: usize| match place(rows, i) {
                at if at < r.n => c.read(at).map(std::borrow::Cow::into_owned),
                _ => Ok(V::Blank),
            };
            let made = match (&c.data, &c.err) {
                // (code 0 is the blank)
                (Data::Coded(d @ Dict::Model(..), codes), None) => {
                    let at = |i: usize| codes.get(place(rows, i)).copied().unwrap_or(0);
                    Column::of(Data::Coded(d.clone(), Arc::new(pool::table(n, at))))
                }
                _ => built(n, of),
            };
            cols.push(made);
        }
        Ok(Rel { n, cols, model: None })
    }

    /// The rows of a table the evaluator made.
    pub(super) fn rel_of(&mut self, t: &super::super::super::Tab) -> Out<Rel> {
        use super::super::super::Tab;
        match t {
            Tab::Rows {
                table,
                rows,
                ext: None,
            } => {
                let all = self.eng.rows(*table)?;
                // (the row the unmatched ones lead to is past the others, blank in every column)
                if rows.iter().any(|r| *r as usize > all) {
                    return refuse("a row that is not there");
                }
                Ok(Rel {
                    n: rows.len(),
                    cols: Vec::new(),
                    model: Some((*table, Some(Arc::clone(rows)))),
                })
            }
            Tab::Tuples {
                cols,
                rows,
                levels: None,
            } => {
                let mut out = Vec::with_capacity(cols.len());
                for (i, c) in cols.iter().enumerate() {
                    let held = c.lin.and_then(|l| Some((l, rows.codes_of(i, l)?.clone())));
                    out.push(match held {
                        Some((l, codes)) => Column::of(Data::Coded(self.dict(l)?, codes)),
                        None => Column::of(Data::Vals(rows.vals(i))),
                    });
                }
                Ok(Rel {
                    n: rows.len(),
                    cols: out,
                    model: None,
                })
            }
            _ => refuse("a table with columns added to a model's"),
        }
    }
}

impl Rel {
    /// The rows of a table that is an error.
    pub(super) fn none() -> Rel {
        Rel {
            n: 0,
            cols: Vec::new(),
            model: None,
        }
    }
}

impl Tables {
    /// The errors of the tables with those of their rows `failing`: a table's own, or that of its first row that
    /// has one.
    pub(super) fn with_rows(&self, failing: Option<Errors>) -> Option<Errors> {
        let cells = |i: usize| if self.count == 1 { 0 } else { place(&self.cell, i) };
        let rows = failing.and_then(|e| self.order.firsts(&e, self.count, cells));
        either(self.err.clone(), rows)
    }
}

/// The cells of the rows `picked`; `None` stays: there is one.
pub(super) fn through_cells(cell: &Map, picked: &Map) -> Map {
    cell.as_ref().and_then(|_| through(cell, picked))
}

/// The pairs of the rows of a table and of those the second has for each, `left` and `right`, with the rows that have none beside
/// a row past the `all` of the second.
pub(super) fn with_the_rowless(n: usize, all: usize, left: &Map, right: &Map) -> (Map, Map) {
    let pairs = match (left, right) {
        (Some(l), _) => l.len(),
        (None, Some(r)) => r.len(),
        (None, None) => all,
    };
    let mut has = vec![false; n];
    let (mut a, mut b): (Vec<u32>, Vec<u32>) = (Vec::with_capacity(pairs), Vec::with_capacity(pairs));
    for i in 0..pairs {
        let l = place(left, i);
        if let Some(h) = has.get_mut(l) {
            *h = true;
        }
        a.push(row_number(l));
        b.push(row_number(place(right, i)));
    }
    let without = has.iter().enumerate().filter(|(_, h)| !**h);
    for (i, _) in without {
        a.push(row_number(i));
        b.push(row_number(all));
    }
    (Some(Arc::new(a)), Some(Arc::new(b)))
}
