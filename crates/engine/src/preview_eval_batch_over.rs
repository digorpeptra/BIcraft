//! Functions of whole tables in the plan by blocks (`docs/dev/engine.md`, "Functions of whole tables"): the tables
//! are the
//! plan's, made once for all the rows of a frame, and the function is asked for each different one, bounded in memory and stopped
//! when asked to; and the tables seen where some of the filters around them alone are left.
//!
//! Role: evaluate dax-expression table

use super::super::super::storage::blocks::stops;
use super::super::super::{FKind, TCol, Tab};
use super::super::plan::{Flat, Given, Gives, Only, Over, Rowful, Whole};
use super::*;
use bicraft_env::seams::Seam;

/// Rows of tables read together by a function of numbers, between two looks at what stops the query.
const TOGETHER: Seam = Seam::new("batch::over::TOGETHER", 1 << 22);
/// Bytes of a value held by itself.
const HELD: usize = 32;

/// The tables of a function in the rows of a frame.
struct Read {
    tables: Tables,
    /// The rows of each table, in the evaluator's order.
    rows: Lists,
    cols: Vec<Column>,
    made: Vec<Column>,
    err: Option<Errors>,
    /// Those that are made, by their place.
    kept: Vec<Option<Rc<Rowful>>>,
}

impl Run<'_, '_, '_> {
    fn read_whole(&mut self, w: &Whole, f: &Rc<Frame>) -> Out<Read> {
        let t = self.table(&w.table, f)?;
        let (made, t, err) = if w.made.is_empty() {
            let err = t.failing(f.n);
            (Vec::new(), t, err)
        } else {
            let needs = self.outer(w.rows, |r, n| {
                w.made.iter().for_each(|x| r.needs_x(x, &HashSet::new(), n));
            });
            let (inner, t) = self.opened_alike(t, w.rows, f, &needs)?;
            let (mut made, mut failing) = (Vec::with_capacity(w.made.len()), None);
            for x in &w.made {
                let (c, own) = self.scalar(x, &inner)?.split();
                failing = either(failing, own);
                made.push(c);
            }
            let err = Tables {
                err: t.with_rows(failing),
                ..t.clone()
            };
            (made, t, err.failing(f.n))
        };
        let mut rows = lists(&t.cell, t.rel.n, t.count);
        if !matches!(t.order, Order::Same) {
            for i in 0..t.count {
                let at = |i: usize| rows.0.get(i).map_or(0, |x| *x as usize);
                let own = at(i)..at(i.saturating_add(1));
                if let Some(own) = rows.1.get_mut(own) {
                    t.order.sort(own);
                }
            }
        }
        let kept = vec![None; t.count];
        Ok(Read {
            tables: t,
            rows,
            cols: Vec::new(),
            made,
            err,
            kept,
        })
    }

    /// The table of `r` that row `i` of a frame of `n` has.
    fn whole_at(&mut self, r: &mut Read, w: &Whole, i: usize) -> Out<Rc<Rowful>> {
        let k = if r.tables.count == 1 {
            0
        } else {
            place(&r.tables.of, i)
        };
        if let Some(Some(made)) = r.kept.get(k) {
            return Ok(Rc::clone(made));
        }
        let own = list(&r.rows, k);
        let width = r.cols.len().saturating_add(r.made.len());
        self.step(own.len(), own.len().saturating_mul(width).saturating_mul(HELD))?;
        let made = r.made.iter();
        let made = made
            .map(|c| own.iter().map(|r| c.get(*r as usize).into_owned()).collect())
            .collect();
        let tab = match &r.tables.rel.model {
            Some((t, map)) => Tab::Rows {
                table: *t,
                rows: Arc::new(own.iter().map(|r| row_number(place(map, *r as usize))).collect()),
                ext: None,
            },
            None => {
                let rows = own
                    .iter()
                    .map(|i| r.cols.iter().map(|c| c.get(*i as usize).into_owned()).collect())
                    .collect();
                Tab::tuples(w.cols.clone(), rows)
            }
        };
        let made = Rc::new(Rowful { tab, made });
        if let Some(slot) = r.kept.get_mut(k) {
            *slot = Some(Rc::clone(&made));
        }
        Ok(made)
    }

    /// What `o` gives in each row of `f`.
    fn over_each(&mut self, o: &Over, f: &Rc<Frame>) -> Out<Vec<Result<Gives, Wrong>>> {
        let mut tables = Vec::with_capacity(o.tables.len());
        for w in &o.tables {
            tables.push(self.read_whole(w, f)?);
        }
        let args = o
            .args
            .iter()
            .map(|x| self.scalar(x, f))
            .collect::<Out<Vec<_>>>()?;
        if let Some(made) = self.of_numbers(o, &tables, &args, f.n)? {
            return Ok(made);
        }
        if let Some(made) = self.of_each_table(o, &tables, &args, f.n)? {
            return Ok(made);
        }
        for t in &mut tables {
            if t.tables.rel.model.is_none() {
                t.cols = (0..self.width(&t.tables.rel))
                    .map(|i| self.rel_column(&t.tables.rel, i))
                    .collect::<Out<Vec<_>>>()?;
            }
        }
        let ctx = &f.ctx;
        let filtered = !(ctx.base.filters.is_empty()
            && ctx.by.is_empty()
            && ctx.when.is_empty()
            && ctx.among.is_empty()
            && ctx.rowed.is_empty());
        let mut out = Vec::with_capacity(f.n);
        for i in (0..f.n).looking() {
            self.eng.tick(1)?;
            let failing = tables.iter().find_map(|t| t.err.as_ref()?.get(i).cloned());
            if let Some(e) = failing {
                out.push(Err(e));
                continue;
            }
            let mut read = Vec::with_capacity(tables.len());
            for (t, w) in tables.iter_mut().zip(&o.tables) {
                read.push(self.whole_at(t, w, i)?);
            }
            let args: Vec<Result<V, Wrong>> = args
                .iter()
                .map(|c| c.read(i).map(std::borrow::Cow::into_owned))
                .collect();
            let given = Given {
                tables: &read,
                args: &args,
                filtered,
            };
            let made = (o.of)(self.eng, &given);
            if let Err(e) = &made
                && (stops(e) || matches!(**e, Fail::Miss(_)))
            {
                return Err(Stop::Failed(Fail::clone(e)));
            }
            out.push(made);
        }
        Ok(out)
    }

    /// What `o` gives in each of `n` rows where it reads numbers alone, on every thread; `None`: it reads something else.
    fn of_numbers(
        &mut self,
        o: &Over,
        tables: &[Read],
        args: &[Column],
        n: usize,
    ) -> Out<Option<Vec<Result<Gives, Wrong>>>> {
        let (Some(of), [r]) = (&o.flat, tables) else {
            return Ok(None);
        };
        let rows = r.tables.rel.n;
        let bytes = rows.saturating_mul(r.made.len()).saturating_mul(8);
        // (as columns, then by table)
        self.step(rows, bytes.saturating_mul(2))?;
        let mut cols = Vec::with_capacity(r.made.len());
        for c in &r.made {
            let Some((mut v, blank)) = doubles(c, rows) else {
                return Ok(None);
            };
            for (x, _) in v.iter_mut().zip(blank.iter().flatten()).filter(|(_, b)| **b) {
                *x = 0.0;
            }
            cols.push((v, blank));
        }
        // (the rows of the only table, in their order, are the columns as they are)
        let whole = r.tables.count == 1 && matches!(r.tables.order, Order::Same);
        let (count, which) = (r.tables.count, &r.tables.of);
        let table = |i: usize| match count {
            1 => 0,
            _ => place(which, i),
        };
        let (of_table, err) = (&r.rows, r.err.as_ref());
        let one = |i: usize| -> Result<Gives, Wrong> {
            if let Some(e) = err.and_then(|e| e.get(i)) {
                return Err(Arc::clone(e));
            }
            let own = list(of_table, table(i));
            let mut read = Flat {
                cols: Vec::with_capacity(cols.len()),
                blank: Vec::with_capacity(cols.len()),
            };
            for (v, blank) in &cols {
                let blank = blank.as_ref();
                read.blank
                    .push(blank.is_some_and(|b| own.iter().any(|r| b.get(*r as usize) == Some(&true))));
                read.cols.push(match whole {
                    true => v.as_slice().into(),
                    false => gathered(v, own).into(),
                });
            }
            let args: Vec<Result<V, Wrong>> = (args.iter())
                .map(|c| c.read(i).map(std::borrow::Cow::into_owned))
                .collect();
            of(&read, &args)
        };
        let mut out = Vec::with_capacity(n);
        while out.len() < n {
            let from = out.len();
            let (mut to, mut read) = (from, 0usize);
            while to < n && (to == from || read < TOGETHER.get()) {
                read = read
                    .saturating_add(list(of_table, table(to)).len())
                    .saturating_add(1);
                to = to.saturating_add(1);
            }
            self.eng.tick_scan(read)?;
            let each = to.saturating_sub(from);
            let task = |k: usize| one(from.saturating_add(k));
            out.extend(pool::map(each, task).unwrap_or_else(|| (0..each).map(task).collect()));
        }
        Ok(Some(out))
    }

    /// What `o` gives in each of `n` rows from what it makes once of each table, on every thread; `None`: it makes nothing of
    /// them, or reads texts.
    fn of_each_table(
        &mut self,
        o: &Over,
        tables: &[Read],
        args: &[Column],
        n: usize,
    ) -> Out<Option<Vec<Result<Gives, Wrong>>>> {
        let (Some(of), [r]) = (&o.each, tables) else {
            return Ok(None);
        };
        let [c] = r.made.as_slice() else { return Ok(None) };
        if args.iter().any(|a| a.holds_texts(n)) {
            return Ok(None);
        }
        let rows = r.tables.rel.n;
        self.step(rows, rows.saturating_mul(24))?;
        let Some((days, blank)) = doubles(c, rows) else {
            return Ok(None);
        };
        let there = |r: &u32| {
            let at = *r as usize;
            let none = blank.as_ref().is_some_and(|b| b.get(at) == Some(&true));
            days.get(at).copied().filter(|_| !none)
        };
        let (count, which) = (r.tables.count, &r.tables.of);
        let (of_table, err) = (&r.rows, r.err.as_ref());
        let made = |k: usize| of(list(of_table, k).iter().filter_map(there).collect());
        let made = pool::map(count, made).unwrap_or_else(|| (0..count).map(made).collect());
        self.step(n, n.saturating_mul(HELD))?;
        let one = |i: usize| -> Result<Gives, Wrong> {
            if let Some(e) = err.and_then(|e| e.get(i)) {
                return Err(Arc::clone(e));
            }
            let k = if count == 1 { 0 } else { place(which, i) };
            let Some(of) = made.get(k) else {
                return Ok(Gives::Value(V::Blank));
            };
            let args: Vec<Result<V, Wrong>> = (args.iter())
                .map(|c| c.read(i).map(std::borrow::Cow::into_owned))
                .collect();
            of(&args)
        };
        const TASK: usize = 1 << 12;
        let task = |k: usize| -> Vec<Result<Gives, Wrong>> {
            let from = k.saturating_mul(TASK);
            (from..from.saturating_add(TASK).min(n)).map(one).collect()
        };
        let tasks = n.div_ceil(TASK);
        let parts = pool::map(tasks, task).unwrap_or_else(|| (0..tasks).map(task).collect());
        Ok(Some(parts.into_iter().flatten().collect()))
    }

    /// The value of a function of whole tables in each row of `f`.
    pub(super) fn value_over(&mut self, o: &Over, f: &Rc<Frame>) -> Out<Column> {
        let made = self.over_each(o, f)?;
        Ok(built(f.n, |i| match made.get(i) {
            Some(Ok(Gives::Value(v))) => Ok(v.clone()),
            Some(Err(e)) => Err(Arc::clone(e)),
            _ => Ok(V::Blank),
        }))
    }

    /// The table a function of whole tables gives for each row of `f`.
    pub(super) fn table_over(&mut self, o: &Over, f: &Rc<Frame>) -> Out<Tables> {
        let made = self.over_each(o, f)?;
        let mut listing = super::super::cols::Listing::default();
        let mut failed = vec![0u32; f.n];
        let (mut rows, mut cell) = (Vec::new(), Vec::new());
        for (i, r) in made.into_iter().enumerate() {
            match r {
                Ok(Gives::Rows(own)) => {
                    self.step(
                        own.len(),
                        own.len().saturating_mul(o.cols.len()).saturating_mul(HELD),
                    )?;
                    cell.resize(cell.len().saturating_add(own.len()), row_number(i));
                    rows.extend(own);
                }
                Ok(Gives::Value(_)) => return refuse("a value in the place of a table"),
                Err(e) => {
                    if let Some(k) = failed.get_mut(i) {
                        *k = listing.number(&e);
                    }
                }
            }
        }
        let n = rows.len();
        let mut cols = Vec::with_capacity(o.cols.len());
        for (k, c) in o.cols.iter().enumerate() {
            let of = |i: usize| rows.get(i).and_then(|r| r.get(k)).cloned().unwrap_or(V::Blank);
            let made = built(n, |i| Ok(of(i)));
            cols.push(self.as_stored(made, c, n)?);
        }
        Ok(Tables {
            rel: Rel { n, cols, model: None },
            cell: Some(Arc::new(cell)),
            count: f.n,
            of: None,
            err: listing.errors(failed),
            order: Order::Same,
        })
    }

    /// The values `made` of a column of the model by its codes, where it holds them all.
    fn as_stored(&mut self, made: Column, c: &TCol, n: usize) -> Out<Column> {
        let Some(c) = c.lin else { return Ok(made) };
        let codes = self.codes_in(c, &made, n)?;
        if codes.contains(&NONE) {
            return Ok(made);
        }
        Ok(Column::of(Data::Coded(self.dict(c)?, Arc::new(codes))))
    }

    /// `n` numbers drawn between 0 and 1.
    pub(super) fn drawn(&mut self, n: usize) -> Out<Column> {
        self.step(n, n.saturating_mul(8))?;
        let made: Vec<f64> = (0..n).map(|_| self.eng.random()).collect();
        Ok(built(n, |i| Ok(V::Num(made.get(i).copied().unwrap_or(0.0)))))
    }

    /// Whether a filter of `f` reaches the table `t`: the same for all its rows.
    pub(super) fn crossed(&mut self, f: &Rc<Frame>, t: TabId) -> Out<bool> {
        let ctx = Rc::clone(&f.ctx);
        let mut on: HashSet<TabId> = ctx.base.filters.iter().map(|x| x.table).collect();
        let of = ctx.by.iter().map(|b| b.col).chain(ctx.when.iter().map(|w| w.col));
        for c in of.chain(ctx.among.iter().map(|a| a.col)) {
            on.insert(self.eng.col_table(c)?);
        }
        on.extend(ctx.rowed.iter().map(|r| r.table));
        Ok(self.eng.reaches(&ctx.base, on, t))
    }

    /// The table `t` for each row of `f` where `only` those of its filters are left.
    pub(super) fn under_only(&mut self, only: &Only, t: &T, f: &Rc<Frame>) -> Out<Tables> {
        let ctx = Rc::clone(&f.ctx);
        // (as the evaluator does with the filters of a context: `direct_filters`, `all_except`)
        let mut base = ctx.base.child();
        let mut left = Ctx {
            base: FCtx::default(),
            by: Vec::new(),
            when: Vec::new(),
            among: Vec::new(),
            rowed: Vec::new(),
            links: Vec::new(),
            scope: Rc::clone(&ctx.scope),
        };
        match only {
            Only::On(c) => {
                left.base = ctx.base.of_filters(|x| x.cols.contains(c));
                left.by.extend(ctx.by.iter().filter(|b| b.on(*c)).cloned());
                left.when.extend(ctx.when.iter().filter(|w| w.col == *c).cloned());
                left.among
                    .extend(ctx.among.iter().filter(|a| a.cols.contains(c)).cloned());
                let home = self.eng.col_table(*c)?;
                left.rowed
                    .extend(ctx.rowed.iter().filter(|r| r.table == home).cloned());
            }
            Only::But(gone) => {
                base.filters.retain(|x| !x.cols.iter().all(|c| gone.contains(c)));
                left.base = base;
                let all = |cols: &HashSet<ColId>| cols.is_subset(gone);
                let by = ctx.by.iter().filter(|b| match &b.cols {
                    None => !gone.contains(&b.col),
                    Some(cols) => !all(cols),
                });
                left.by.extend(by.cloned());
                let when = ctx.when.iter().filter(|w| !gone.contains(&w.col));
                left.when.extend(when.cloned());
                left.among
                    .extend(ctx.among.iter().filter(|a| !all(&a.cols)).cloned());
                left.rowed
                    .extend(ctx.rowed.iter().filter(|r| !all(&r.cols)).cloned());
                left.links.extend(ctx.links.iter().cloned());
            }
            Only::Within(kept) => {
                let gone: HashSet<ColId> = base.filters.iter().flat_map(|x| x.cols.iter().copied()).collect();
                let gone: HashSet<ColId> = gone.into_iter().filter(|c| !kept.contains(c)).collect();
                self.eng.remove_cols(&mut base.filters, &gone)?;
                base.filters
                    .retain(|x| x.cols.iter().all(|c| kept.contains(c)) && !matches!(x.kind, FKind::Link(_)));
                left.base = base;
                for b in &ctx.by {
                    match &b.cols {
                        None if kept.contains(&b.col) => left.by.push(b.clone()),
                        None => {}
                        Some(cols) if cols.is_subset(kept) => left.by.push(b.clone()),
                        Some(cols) if cols.is_disjoint(kept) => {}
                        Some(_) => return refuse("ALLEXCEPT that keeps some of the columns of a row"),
                    }
                }
                left.when
                    .extend(ctx.when.iter().filter(|w| kept.contains(&w.col)).cloned());
                for a in &ctx.among {
                    match (a.cols.is_subset(kept), a.cols.is_disjoint(kept)) {
                        (true, _) => left.among.push(a.clone()),
                        (_, true) => {}
                        _ => return refuse("ALLEXCEPT that keeps some of the columns of a filter"),
                    }
                }
                if !ctx.rowed.is_empty() {
                    return refuse("ALLEXCEPT under rows of a table without a key");
                }
            }
        }
        let inner = Frame::new(f.n, Some((Rc::clone(f), None)), Rc::new(left));
        self.table(t, &inner)
    }
}
