//! `SUMMARIZECOLUMNS` in the plan by blocks (`docs/dev/engine.md`, "Subtotals"): the cells of each level of
//! subtotals are a frame, whose filter context lacks the columns the level rolls up and tells which columns are in scope;
//! the levels' rows come one after the other, the detail first. A level's sums are added up from the finer level's scan by the store where the aggregation allows it.
//!
//! Role: evaluate dax-expression cell

use super::super::cols::some_value;
use super::super::plan::{Calc, Cells, Keeps, Kept, Level, Shape};
use super::*;
use bicraft_env::seams::Seam;

/// Combinations of values of columns that a pass over the rows of a table counts, and rows of the table for each row that asks.
const COMBINED: Seam = Seam::new("batch::cells::COMBINED", 1 << 16);
const COMBINED_FROM: Seam = crate::preview::seam("batch::cells::COMBINED_FROM", 1 << 12, 4);

/// The codes of each of the `width` columns of `combos`.
fn by_column(combos: &Combos, width: usize) -> Vec<Arc<Vec<u32>>> {
    let all: &[u32] = &combos.codes;
    let of = |g: usize| {
        let at = |i: usize| i.saturating_mul(width).saturating_add(g);
        Arc::new(pool::table(combos.len(), |i| {
            all.get(at(i)).copied().unwrap_or(0)
        }))
    };
    (0..width).map(of).collect()
}

/// The frame of `n` cells, each a code of every one of `cols`, under `base`.
pub(super) fn cells_of(
    n: usize,
    base: FCtx,
    cols: &[ColId],
    codes: &[Arc<Vec<u32>>],
    f: &Rc<Frame>,
) -> Rc<Frame> {
    let (home, ctx) = cells_at(n, base, cols, codes, f);
    Frame::new(n, Some((home, None)), Rc::new(ctx))
}

/// The frame that the cells' codes are read in, and the filters of the cells.
fn cells_at(
    n: usize,
    base: FCtx,
    cols: &[ColId],
    codes: &[Arc<Vec<u32>>],
    f: &Rc<Frame>,
) -> (Rc<Frame>, Ctx) {
    let home = Frame::rooted(
        n,
        Some((Rc::clone(f), Some(Arc::new(vec![0; n])))),
        Rc::clone(&f.ctx),
    );
    let by = cols.iter().zip(codes).map(|(c, k)| By {
        col: *c,
        at: Rc::clone(&home),
        codes: Arc::clone(k),
        none: None,
        cols: None,
        from: None,
        parts: None,
    });
    let ctx = Ctx {
        base,
        by: by.collect(),
        when: Vec::new(),
        among: Vec::new(),
        rowed: Vec::new(),
        links: Vec::new(),
        scope: Rc::new(cols.to_vec()),
    };
    (home, ctx)
}

/// The first rows asked of a grouping.
#[derive(Clone, Copy)]
pub(super) struct First<'x> {
    /// Its columns the rows are ordered by, and whether from the last value.
    pub(super) keys: &'x [(usize, bool)],
    /// How many rows of each level.
    pub(super) take: usize,
    /// The conditions on its rows, numbered so, that leave some out.
    pub(super) kept: Option<(Rows, &'x [X])>,
}

/// The cells of a level that are made.
#[derive(Clone, Copy)]
pub(super) enum Of<'x> {
    All,
    /// Those that the filters list, each on a column of the grouping.
    Some(&'x [Filter]),
    /// Those among the combinations that the filters leave of the values of these tables' columns, each by itself, which a value without
    /// a row leaves blank.
    Crossed(&'x [Filter], &'x [TabId]),
    /// These, of which the filters, each on a column of the grouping, say nothing more.
    These(&'x Combos, &'x [Filter]),
}

/// Most combinations crossed at once.
const CROSSED: usize = 1 << 18;

/// Why the first rows that a condition keeps are looked for in the whole grouping.
pub(super) const TOO_WIDE: &str = "too many combinations beside the first groups";
pub(super) const WHOLE: &str = "the first groups cost what all of them do";

impl Run<'_, '_, '_> {
    /// The different values together of the columns `xs` of the rows of a table, each told by the row (`own`) or by one it leads to, in each
    /// row of `f`: from one pass over the rows for all of them. `None`: more combinations than are counted, or filters of
    /// another kind than a value of each row.
    pub(super) fn combinations(&mut self, src: &T, f: &Rc<Frame>) -> Out<Option<Tables>> {
        let T::Select(rows, own, false, xs) = src else {
            return Ok(None);
        };
        let mut home = rows.as_ref();
        while let T::Filter(t, ..) = home {
            home = t;
        }
        let T::Model(home, false) = home else {
            return Ok(None);
        };
        let columns = self.eng.value_cols(*home);
        let mut cols = Vec::with_capacity(xs.len());
        for x in xs {
            cols.push(match x {
                X::Row(r, i) if r == own => match columns.get(*i) {
                    Some(c) => *c,
                    None => return Ok(None),
                },
                X::Related(r, c) if r == own => *c,
                _ => return Ok(None),
            });
        }
        let n = self.eng.rows(*home)?;
        if n < f.n.max(1).saturating_mul(COMBINED_FROM.get()) {
            return Ok(None);
        }
        let cards = |run: &mut Self, cols: &[ColId]| -> Out<bool> {
            let mut all = 1usize;
            for c in cols {
                all = all.saturating_mul(run.eng.col(*c)?.values.len().max(1));
            }
            Ok(all <= COMBINED.get())
        };
        if f.n == 1 && f.ctx.alike() {
            let by: Vec<usize> = (0..xs.len()).collect();
            return match cards(self, &cols)? {
                true => self.grouped_at_once(src, &by, Slot::MAX, &[], f),
                false => Ok(None),
            };
        }
        if !matches!(rows.as_ref(), T::Model(..)) || !f.ctx.by_value() || self.blind(f, *home)?.is_some() {
            return Ok(None);
        }
        // the columns that tell the rows of `f` apart are read beside the others
        let reaching = self.reaching(f, *home)?;
        let asked = cols.len();
        cols.extend(reaching.iter().map(|(c, _)| *c));
        for c in &cols {
            if self.led(&f.ctx.base, *home, *c)?.is_none() {
                return Ok(None);
            }
        }
        if !cards(self, &cols)? {
            return Ok(None);
        }
        let mut read = Vec::with_capacity(cols.len());
        for c in &cols {
            read.push(match columns.iter().position(|x| x == c) {
                Some(i) => X::Row(*own, i),
                None => X::Related(*own, *c),
            });
        }
        let all = T::Select(Box::new(T::Model(*home, false)), *own, false, read);
        let mut ctx = f.ctx.child();
        ctx.by = Vec::new();
        let one = Frame::new(1, Some((Rc::clone(f), Some(Arc::new(vec![0])))), Rc::new(ctx));
        let by: Vec<usize> = (0..cols.len()).collect();
        let Some(made) = self.grouped_at_once(&all, &by, Slot::MAX, &[], &one)? else {
            return Ok(None);
        };
        let mut held: HashMap<Vec<u32>, Vec<u32>> = HashMap::new();
        let mut told = Vec::with_capacity(reaching.len());
        for (i, (c, _)) in (asked..).zip(&reaching) {
            match self.rel_column(&made.rel, i)?.data {
                Data::Coded(Dict::Model(of, ..), codes) if of == *c => told.push(codes),
                _ => return Ok(None),
            }
        }
        for i in 0..made.rel.n {
            let key = told.iter().map(|k| k.get(i).copied().unwrap_or(0)).collect();
            held.entry(key).or_default().push(row_number(i));
        }
        let (mut cell, mut picked) = (Vec::new(), Vec::new());
        for i in (0..f.n).looking() {
            let key: Vec<u32> = (reaching.iter())
                .map(|(_, k)| k.get(i).copied().unwrap_or(0))
                .collect();
            let own = held.get(&key).map_or(&[][..], Vec::as_slice);
            self.step(own.len(), own.len().saturating_mul(8))?;
            picked.extend_from_slice(own);
            cell.resize(picked.len(), row_number(i));
        }
        let picked = Some(Arc::new(picked));
        let rel = self.rel_at(&made.rel, &picked)?;
        let cols = (0..asked)
            .map(|i| self.rel_column(&rel, i))
            .collect::<Out<Vec<_>>>()?;
        Ok(Some(Tables {
            rel: Rel {
                n: rel.n,
                cols,
                model: None,
            },
            cell: Some(Arc::new(cell)),
            count: f.n,
            of: None,
            err: None,
            order: Order::Same,
        }))
    }

    /// How many cells the grouping `t` keeps, by one column, where a row of the facts is all that keeps one: the values of the
    /// column that these rows have, no value of a cell being made. `None`: another table, or cells that ask for more.
    pub(super) fn counted_cells(&mut self, t: &T, f: &Rc<Frame>) -> Out<Option<Column>> {
        let mut of = t;
        while let T::Calc(_, t) = of {
            of = t;
        }
        let T::Cells(c) = of else { return Ok(None) };
        let ([group], true) = (c.groups.as_slice(), c.alone() && f.n == 1) else {
            return Ok(None);
        };
        // (each value reads the filters of its cell as they are)
        let mut read = Vec::with_capacity(c.values.len());
        for x in &c.values {
            let mut x = x;
            while let X::Named(_, of) = x {
                x = of;
            }
            match x {
                X::Agg(
                    agg @ (Agg::CountRows | Agg::Count | Agg::Sum | Agg::Avg | Agg::Min | Agg::Max),
                    col,
                ) => read.push((*agg, *col)),
                _ => return Ok(None),
            }
        }
        let Some((_, first)) = read.first().copied() else {
            return Ok(None);
        };
        let facts = self.eng.col_table(first)?;
        let mut sees_all = false;
        for (agg, col) in &read {
            if self.eng.col_table(*col)? != facts || !self.sure(*agg, *col)? {
                return Ok(None);
            }
            let whole = |run: &mut Self| -> Out<bool> {
                Ok(run.eng.col_values(*col)?.codes.known_blank() == Some(false))
            };
            sees_all = sees_all || *agg == Agg::CountRows || whole(self)?;
        }
        // (the groups are those of one table's rows, its own column or one these rows lead to)
        let items = c.written.iter().map(CellItem::Expr);
        let home = self.eng.col_table(*group)?;
        if !sees_all || self.eng.hides_blank(home) || self.eng.hides_blank(facts) {
            return Ok(None);
        }
        if c.goes_back {
            return Ok(None);
        }
        let (mut t, mut f) = (t, Rc::clone(f));
        while let T::Calc(c, of) = t {
            let (inner, err) = self.calculated(c, &f)?;
            if err.is_some() {
                return Ok(None);
            }
            (f, t) = (inner, of);
        }
        let around = self.settled(&f, 0)?;
        let Ok(base) = self.cells_filters(&c.filters, &[], &around, &f)? else {
            return Ok(None);
        };
        if self
            .eng
            .rows_behind(items, &self.env, &base, &c.groups)
            .as_deref()
            != Some(&[facts])
        {
            return Ok(None);
        }
        let Some(lut) = self.eng.group_lut(&base, facts, *group)? else {
            return Ok(None);
        };
        if lut.numbers_rows() {
            return Ok(None);
        }
        // (a column of the facts themselves: the store counts its values, and lists none of them)
        if home == facts && !self.eng.has_blank_row(facts)? {
            #[cfg(test)]
            COUNTED.with(|n| n.set(n.get().saturating_add(1)));
            let at = self.alone_under(&f, base);
            return Ok(Some(self.aggregate(Agg::Distinct, *group, &at)?));
        }
        let mut met = self.eng.values_codes(&base, lut.reads(), false)?;
        lut.grouped(&mut met);
        let mut seen = vec![false; self.dict(*group)?.len()];
        self.step(met.len(), seen.len())?;
        let mut n = 0usize;
        for k in met {
            if let Some(s) = seen.get_mut(k as usize)
                && !std::mem::replace(s, true)
            {
                n = n.saturating_add(1);
            }
        }
        #[cfg(test)]
        COUNTED.with(|n| n.set(n.get().saturating_add(1)));
        Ok(Some(Column::constant(match n {
            0 => V::Blank,
            n => V::Num(n as f64),
        })))
    }

    /// The cells of each level, and the error one of them is. `first`: the order they are asked
    /// in, and how many of each level: the others may be left out, and their other values not made.
    pub(super) fn cells(
        &mut self,
        c: &Cells,
        first: Option<First<'_>>,
        f: &Rc<Frame>,
    ) -> Out<(Rel, Option<Errors>)> {
        if f.n != 1 {
            return refuse("SUMMARIZECOLUMNS in a cell");
        }
        if !c.goes_back || !self.eng.shadow || self.is_all_written(f) {
            return self.cells_of_one(c, first, f);
        }
        // (its filters are read among those of the iterator around, its values among its own)
        let outer = FCtx {
            visual: true,
            ..self.back_alone(f)?
        };
        let was = std::mem::replace(&mut self.eng.outer, outer);
        let made = self.cells_of_one(c, first, f);
        self.eng.outer = was;
        made
    }

    /// [`Run::cells`] in the one row of `f`.
    fn cells_of_one(
        &mut self,
        c: &Cells,
        first: Option<First<'_>>,
        f: &Rc<Frame>,
    ) -> Out<(Rel, Option<Errors>)> {
        // (what is left out is of this grouping, of none that its values or filters list)
        let (within, range) = (std::mem::take(&mut self.within), self.part.take());
        let around = self.settled(f, 0)?;
        let of_error = |e: Wrong| (Rel::none(), Some(Errors::everywhere(e, 1)));
        let base = match self.cells_filters(&c.filters, &[], &around, f)? {
            Ok(mut base) => {
                let values = c.written.iter().map(CellItem::Expr);
                self.eng.without_idle(&mut base, values);
                base
            }
            Err(e) => return Ok(of_error(e)),
        };
        // (`ALLSELECTED` goes back to the filters of the whole, none of a level's)
        let seen = match (self.eng.shadow, self.is_all_written(f), &c.visual) {
            (false, ..) => None,
            (true, true, None) => Some(base.child()),
            (true, own, visual) => {
                let of = visual.as_ref().unwrap_or(&c.filters);
                let back = match own {
                    true => around.child(),
                    false => self.eng.outer.child(),
                };
                match self.filters_on(of, &around, back, f)? {
                    Ok(seen) => Some(seen),
                    Err(e) => return Ok(of_error(e)),
                }
            }
        };
        let shown = seen.map(|seen| {
            let outer = FCtx { visual: true, ..seen };
            std::mem::replace(&mut self.eng.outer, outer)
        });
        // (a part of the groups, as a filter on their columns that nothing shows)
        let mut base = base;
        let part = self.region_filters(&within)?;
        base.filters.extend(part);
        let mut parts = Vec::with_capacity(c.levels.len());
        let (mut failed, mut err) = (None, None);
        let around_levels = self.levels_of(&c.values.iter().collect::<Vec<_>>(), c.levels.len(), f);
        for l in &c.levels {
            self.part.clone_from(&range);
            let made = match l.filters.is_empty() {
                true => self.level(c, l, base.child(), first, f),
                false => match self.cells_filters(&c.filters, &l.filters, &around, f) {
                    Ok(Ok(base)) => self.level(c, l, base, first, f),
                    Ok(Err(e)) => Ok(of_error(e)),
                    Err(e) => Err(e),
                },
            };
            match made {
                // (the first level that has an error tells it)
                Ok((rel, own)) => {
                    err = either(err, own);
                    parts.push(rel);
                }
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        self.part = None;
        self.levels_end(around_levels);
        if let Some(outer) = shown {
            self.eng.outer = outer;
        }
        if let Some(e) = failed {
            return Err(e);
        }
        if err.is_some() {
            return Ok((Rel::none(), err));
        }
        let rel = match parts.len() {
            1 => parts
                .pop()
                .map_or_else(|| refuse("a grouping without a level"), Ok)?,
            _ => self.one_after_another(&parts)?,
        };
        Ok((rel, None))
    }

    /// The cells of `c` in each row of `f`, made for all the rows at once: the columns that filter the rows of `f` by a value are
    /// told apart with those of the grouping, and the combinations that some row of the facts has are dealt out to the rows of `f`. `None`:
    /// filters that differ by row, values that are not blank without a row of the facts, or a filter that says more of a
    /// combination than these rows do.
    pub(super) fn cells_in_cells(&mut self, c: &Cells, f: &Rc<Frame>) -> Out<Option<Tables>> {
        let ctx = Rc::clone(&f.ctx);
        if let Some(made) = self.items_of_all(c, f)? {
            return Ok(Some(made));
        }
        let several = !c.alone();
        // (what `NONVISUAL` leaves out is read by `ALLSELECTED` alone, which goes back to nothing here; a level that rolls every
        // column up has a row, whatever the rows there are)
        let plain = !c.groups.is_empty() && !c.ignored.contains(&true) && !(several && c.values.is_empty());
        let by_columns = ctx.by_value()
            && ctx.links.is_empty()
            && (ctx.by.iter()).all(|b| b.none.is_none() && b.cols.is_none());
        let filters = c.filters.iter().chain(c.levels.iter().flat_map(|l| &l.filters));
        if f.n < 2 || !plain || !by_columns || self.eng.shadow {
            return Ok(None);
        }
        // (its filters are the same for every row of `f`)
        for x in filters {
            let Some(of) = &x.table else { return Ok(None) };
            let needs = self.needs(|r, n| r.needs_t(&of.0, &HashSet::new(), n));
            let mut parts = Vec::new();
            if needs.shown || !self.apart_by(f, &needs, &mut parts)? || !parts.is_empty() {
                return Ok(None);
            }
        }
        let (mut parts, mut cells) = (Vec::with_capacity(c.levels.len()), Vec::new());
        for l in &c.levels {
            let Some((rel, cell)) = self.level_in_cells(c, l, f)? else {
                return Ok(None);
            };
            cells.extend_from_slice(&cell);
            parts.push(rel);
        }
        let rel = match parts.len() {
            1 => parts.pop().unwrap_or_else(Rel::none),
            _ => self.one_after_another(&parts)?,
        };
        #[cfg(test)]
        IN_CELLS.with(|n| n.set(n.get().saturating_add(1)));
        Ok(Some(Tables {
            rel,
            cell: Some(Arc::new(cells)),
            count: f.n,
            of: None,
            err: None,
            order: Order::Same,
        }))
    }

    /// The cells of a grouping without values nor filters whose columns nothing that tells the rows of `f` apart filters: the
    /// same for all of them. `None`: another grouping.
    fn items_of_all(&mut self, c: &Cells, f: &Rc<Frame>) -> Out<Option<Tables>> {
        let ctx = &f.ctx;
        let plain = c.alone() && c.values.is_empty() && c.filters.is_empty() && !self.eng.shadow;
        if f.n < 2 || !plain || !ctx.by_value() || !ctx.links.is_empty() {
            return Ok(None);
        }
        for b in &ctx.by {
            let home = self.eng.col_table(b.col)?;
            for g in &c.groups {
                let of = self.eng.col_table(*g)?;
                let reached = of == home || self.eng.reach(&ctx.base, of)?.get(home) == Some(&true);
                if b.none.is_some() || reached {
                    return Ok(None);
                }
            }
        }
        let first = Some((Rc::clone(f), Some(Arc::new(vec![0]))));
        let one = Frame::new(1, first, Rc::new(ctx.common()));
        let (rel, err) = self.cells(c, None, &one)?;
        Ok(Some(Tables {
            err,
            of: Some(Arc::new(vec![0; f.n])),
            ..Tables::one(rel)
        }))
    }

    /// The rows of a level of `c` for all the rows of `f`, and whose each is, as [`Run::cells_in_cells`] says.
    fn level_in_cells(&mut self, c: &Cells, l: &Level, f: &Rc<Frame>) -> Out<Option<(Rel, Codes)>> {
        let mut ctx = f.ctx.child();
        if !(c.filters.is_empty() && l.filters.is_empty()) {
            let all: Vec<Same> = c.filters.iter().chain(&l.filters).cloned().collect();
            let mut by = ctx.by.clone();
            let mut base = ctx.base.child();
            let none = (&mut by, &mut Vec::new(), &mut Vec::new(), &mut Vec::new());
            // (an error is told row by row; a filter on a column that tells the rows of `f` takes the place of theirs)
            if self.common(&all, f, &mut base, none, None)?.is_some() || by.len() != ctx.by.len() {
                return Ok(None);
            }
            ctx.links = self.links_apart(&mut base);
            ctx.base = base;
        }
        let rolled = |i: usize| l.rolled.contains(&i);
        let active: Vec<ColId> = (c.groups.iter().enumerate())
            .filter(|(i, _)| !rolled(*i))
            .map(|(_, c)| *c)
            .collect();
        let items = c.written.iter().map(CellItem::Expr);
        let Some(facts) = self.eng.rows_behind(items, &self.env, &ctx.base, &active) else {
            return Ok(None);
        };
        // (each filter of the rows of `f` is one of the rows of every table read, or of nothing here)
        let mut own: Vec<&By> = Vec::with_capacity(ctx.by.len());
        for b in &ctx.by {
            let home = self.eng.col_table(b.col)?;
            let mut reached = 0usize;
            for t in &facts {
                reached += usize::from(home == *t || self.eng.reach(&ctx.base, *t)?.get(home) == Some(&true));
            }
            if reached == facts.len() {
                own.push(b);
            } else if reached > 0 {
                return Ok(None);
            } else {
                for g in &active {
                    let of = self.eng.col_table(*g)?;
                    if of == home || self.eng.reach(&ctx.base, of)?.get(home) == Some(&true) {
                        return Ok(None);
                    }
                }
            }
        }
        for g in &active {
            if self.blank_between(&facts, g, &ctx)? {
                return Ok(None);
            }
        }
        let mut cols: Vec<ColId> = Vec::with_capacity(own.len().saturating_add(active.len()));
        let mut outer = Vec::with_capacity(own.len());
        for b in &own {
            // (two filters on one column: the rows say which values meet)
            if cols.contains(&b.col) {
                return Ok(None);
            }
            let map = self.map(f, &b.at)?;
            outer.push(self.moved(&b.codes, &map)?);
            cols.push(b.col);
        }
        // (a column of the grouping that tells the rows of `f` has the value of the row)
        cols.extend(active.iter().filter(|g| !own.iter().any(|b| b.col == **g)));
        if cols.is_empty() {
            return Ok(None);
        }
        let listed = self.eng.listing(!c.values.is_empty(), |eng| {
            let alone = eng.without_listed(&ctx.base, &cols)?;
            eng.combos(
                alone.as_ref().unwrap_or(&ctx.base),
                &cols,
                Narrowed::Own,
                Some(&facts),
            )
        });
        let combos = match listed.and_then(|l| self.eng.combos_together(&ctx.base, &cols, Some(&facts), l)) {
            Ok(l) => l,
            Err(e) if super::super::super::storage::blocks::stops(&e) => return Err(Stop::Failed(e)),
            // (more than may be crossed)
            Err(_) => return Ok(None),
        };
        let (n, width) = (combos.len(), cols.len());
        self.step(n, n.saturating_mul(width).saturating_mul(4))?;
        let mut codes = by_column(&combos, width);
        let cells: Vec<Codes> = codes.iter().take(outer.len()).cloned().collect();
        let (rows, cell) = match self.joined((n, cells), (f.n, outer)) {
            Err(Stop::Refused(_)) => return Ok(None),
            made => made?,
        };
        let alone = rows.len() == n && rows.iter().enumerate().all(|(i, r)| i == *r as usize);
        let rows = Arc::new(rows);
        if !alone {
            for k in &mut codes {
                *k = self.moved(k, &Some(Arc::clone(&rows)))?;
            }
        }
        // (whoever groups by these very codes has their groups)
        if alone {
            let combos = Rc::new(combos);
            let (cols, codes) = (cols.clone(), codes.clone());
            remember(&mut self.listed, Combined { cols, codes, combos });
        }
        let (n, cell) = (rows.len(), Arc::new(cell));
        let home = Frame::new(
            n,
            Some((Rc::clone(f), Some(Arc::clone(&cell)))),
            Rc::clone(&f.ctx),
        );
        let mut inner = ctx.child();
        inner.by.retain(|b| !cols.contains(&b.col));
        inner.by.extend(cols.iter().zip(&codes).map(|(c, k)| By {
            col: *c,
            at: Rc::clone(&home),
            codes: Arc::clone(k),
            none: None,
            cols: None,
            from: None,
            parts: None,
        }));
        inner.scope = Rc::new(active);
        self.asked_together(&c.values.iter().collect::<Vec<_>>(), &ctx.base, &cols)?;
        let cells = Frame::new(n, Some((home, None)), Rc::new(inner));
        self.level_told((c, l), &cells, (&cols, &codes), cell)
    }

    /// The rows of the level `l` of `c`, whose cells are `cells`, each of the row of a frame that `cell` tells: the codes `codes` in the
    /// columns `cols`. `None`: a value is an error.
    fn level_told(
        &mut self,
        (c, l): (&Cells, &Level),
        cells: &Rc<Frame>,
        (cols, codes): (&[ColId], &[Codes]),
        cell: Codes,
    ) -> Out<Option<(Rel, Codes)>> {
        let n = cells.n;
        let rolled = |i: usize| l.rolled.contains(&i);
        let width = (c.groups.len())
            .saturating_add(c.flags.len())
            .saturating_add(c.values.len());
        let mut made = Vec::with_capacity(width);
        for (i, g) in c.groups.iter().enumerate() {
            let k = match cols.iter().position(|c| c == g).filter(|_| !rolled(i)) {
                Some(at) => codes.get(at).cloned().unwrap_or_default(),
                None => Arc::new(vec![0; n]),
            };
            made.push(Column::of(Data::Coded(self.dict(*g)?, k)));
        }
        for first in &c.flags {
            made.push(Column::constant(V::Bool(rolled(*first))));
        }
        let mut values = Vec::with_capacity(c.values.len());
        for x in &c.values {
            let v = self.scalar(x, cells)?;
            // (which row's error is told is the evaluator's to say, a row after the other)
            if v.fails() {
                return Ok(None);
            }
            values.push(v);
        }
        let told: Vec<&Column> = values.iter().collect();
        let kept = match some_value(&told, n) {
            Some(some) => self.kept(&some, n)?.0,
            None => None,
        };
        made.extend(values);
        let all = Rel {
            n,
            cols: made,
            model: None,
        };
        Ok(Some((self.rel_at(&all, &kept)?, self.moved(&cell, &kept)?)))
    }

    /// The cells of `c` in each row of `f`, from the rows of the facts that each of these sees: whatever filters tell the rows of `f`
    /// apart, lists of values and rows among them, and where the filters of `c` differ by row. `None`: a value is there without a
    /// row of the facts, a column that rows of the facts do not lead to one value of, or an error.
    pub(super) fn cells_by_rows(&mut self, c: &Cells, f: &Rc<Frame>) -> Out<Option<Tables>> {
        let hidden = self.eng.tabs.iter().any(|t| t.hidden_blank);
        if f.n < 2 || c.values.is_empty() || c.ignored.contains(&true) || self.eng.shadow || hidden {
            return Ok(None);
        }
        let (mut parts, mut cells) = (Vec::with_capacity(c.levels.len()), Vec::new());
        for l in &c.levels {
            let all: Vec<&Same> = c.filters.iter().chain(&l.filters).collect();
            let Some(g) = self.under_filters_of(&all, f)? else {
                return Ok(None);
            };
            let Some((rel, cell)) = self.level_by_rows(c, l, &g)? else {
                return Ok(None);
            };
            cells.extend_from_slice(&cell);
            parts.push(rel);
        }
        let rel = match parts.len() {
            1 => parts.pop().unwrap_or_else(Rel::none),
            _ => self.one_after_another(&parts)?,
        };
        #[cfg(test)]
        IN_CELLS.with(|n| n.set(n.get().saturating_add(1)));
        Ok(Some(Tables {
            rel,
            cell: Some(Arc::new(cells)),
            count: f.n,
            of: None,
            err: None,
            order: Order::Same,
        }))
    }

    /// The rows of `f` under the filters `all` of a grouping, each a table for each row. `None`: one takes filters away, or is an error.
    fn under_filters_of(&mut self, all: &[&Same], f: &Rc<Frame>) -> Out<Option<Rc<Frame>>> {
        if all.is_empty() {
            return Ok(Some(Rc::clone(f)));
        }
        let (mut calc, mut tables) = (Calc::default(), Vec::with_capacity(all.len()));
        for x in all {
            let Some(of) = x.table.as_ref().filter(|_| x.frees.is_none()) else {
                return Ok(None);
            };
            // (rows of a variable lead to others by the relationships in use where it is defined)
            if self.made_by_rels(&of.0, &f.ctx.base.rels, 0).is_some() {
                return Ok(None);
            }
            let t = self.as_an_argument(f, |run, f| run.table(&of.0, f))?;
            if t.err.is_some() {
                return Ok(None);
            }
            // (the rows of a table of the model filter what they lead to as well, and not its columns alone)
            let model = t.rel.model.as_ref().map(|(home, _)| *home);
            let shape = Shape {
                cols: of.1.clone(),
                model,
            };
            let keeps = super::single::whole_of(self.eng, &shape)?;
            if matches!(keeps, Keeps::Nothing) {
                return Ok(None);
            }
            tables.push(t);
            calc.places.kept.push(calc.kept.len());
            // (its table is given)
            calc.kept.push(Kept {
                table: T::Slot(Slot::MAX),
                keeps,
                keep: x.keep,
                dates: false,
            });
        }
        let given = self.given.len();
        self.give(&calc, f, tables);
        let made = self.calculated(&calc, f);
        self.given.truncate(given);
        let (made, err) = made?;
        Ok(err.is_none().then_some(made))
    }

    /// The rows of a level of `c` in each row of `f`, and whose each is, as [`Run::cells_by_rows`] says.
    fn level_by_rows(&mut self, c: &Cells, l: &Level, f: &Rc<Frame>) -> Out<Option<(Rel, Codes)>> {
        let active: Vec<ColId> = (c.groups.iter().enumerate())
            .filter(|(i, _)| !l.rolled.contains(i))
            .map(|(_, c)| *c)
            .collect();
        let items = c.written.iter().map(CellItem::Expr);
        let Some(facts) = self.eng.rows_behind(items, &self.env, &f.ctx.base, &active) else {
            return Ok(None);
        };
        for g in &active {
            let home = self.eng.col_table(*g)?;
            if self.eng.loses_blank(home)? || self.blank_between(&facts, g, &f.ctx)? {
                return Ok(None);
            }
            for t in &facts {
                if self.led(&f.ctx.base, *t, *g)?.is_none() {
                    return Ok(None);
                }
            }
        }
        let (mut cell, mut codes) = (Vec::new(), vec![Vec::new(); active.len()]);
        if active.is_empty() {
            cell = (0..f.n).map(row_number).collect();
        } else {
            // the combinations that the rows of each table have, each once for a row of `f`
            for t in &facts {
                let (n, rows, of) = self.seen(f, *t, self.most)?;
                let mut own = Vec::with_capacity(active.len());
                for g in &active {
                    own.push(self.led_once(&f.ctx.base, *t, *g, &rows)?);
                }
                let mut parts: Vec<(Codes, usize)> = own.iter().map(|k| (Arc::clone(k), 0)).collect();
                parts.extend(of.iter().map(|of| (Arc::clone(of), f.n)));
                self.step(n.saturating_mul(parts.len()), n.saturating_mul(8))?;
                let first = self.combined(n, &parts)?.first;
                // (rows that every row of `f` sees alike)
                let times = if of.is_some() { 1 } else { f.n };
                let total = first.len().saturating_mul(times);
                if total > self.most {
                    return refuse(TOO_MANY);
                }
                self.step(
                    total,
                    total
                        .saturating_mul(active.len().saturating_add(1))
                        .saturating_mul(8),
                )?;
                for i in 0..times {
                    match &of {
                        Some(of) => cell.extend(gathered(of, &first)),
                        None => cell.extend(std::iter::repeat_n(row_number(i), first.len())),
                    }
                    for (all, k) in codes.iter_mut().zip(&own) {
                        all.extend(gathered(k, &first));
                    }
                }
            }
            // (in the order of the cells, then of the columns; those of several tables, once)
            let mut order: Vec<u32> = (0..cell.len()).map(row_number).collect();
            let key = |r: &u32| {
                let at = |k: &Vec<u32>| k.get(*r as usize).copied().unwrap_or(0);
                std::iter::once(at(&cell))
                    .chain(codes.iter().map(at))
                    .collect::<Vec<u32>>()
            };
            order.sort_by_cached_key(key);
            order.dedup_by_key(|r| key(r));
            let sorted = codes.iter().map(|k| gathered(k, &order)).collect();
            cell = gathered(&cell, &order);
            codes = sorted;
        }
        let (n, cell) = (cell.len(), Arc::new(cell));
        let codes: Vec<Codes> = codes.into_iter().map(Arc::new).collect();
        let home = Frame::new(
            n,
            Some((Rc::clone(f), Some(Arc::clone(&cell)))),
            Rc::clone(&f.ctx),
        );
        let mut inner = f.ctx.child();
        for (g, k) in active.iter().zip(&codes) {
            let new = By {
                col: *g,
                at: Rc::clone(&home),
                codes: Arc::clone(k),
                none: None,
                cols: None,
                from: None,
                parts: None,
            };
            self.meet(new, &home, &mut inner.by, &mut inner.among)?;
        }
        inner.scope = Rc::new(active.clone());
        let cells = Frame::new(n, Some((home, None)), Rc::new(inner));
        self.level_told((c, l), &cells, (&active, &codes), cell)
    }

    /// The filter on the values `codes` of `col`; `cols`: the rows that have them, a filter on these columns.
    pub(super) fn settled_filter(
        &mut self,
        col: ColId,
        cols: Option<&HashSet<ColId>>,
        codes: &[u32],
    ) -> Out<Filter> {
        let Some(cols) = cols else {
            return Ok(self.eng.codes_filter(col, codes)?);
        };
        let table = self.eng.col_table(col)?;
        let held: HashSet<u32> = codes.iter().copied().collect();
        let mut mask: Vec<bool> = self.row_codes(col)?.iter().map(|c| held.contains(c)).collect();
        // (the row the unmatched ones lead to)
        mask.push(held.contains(&0));
        Ok(Filter {
            table,
            cols: Arc::new(cols.iter().copied().collect()),
            kind: FKind::Rows(Arc::new(mask)),
        })
    }

    /// The filters `of` and `more` under `around`, or the error one of them is.
    pub(super) fn cells_filters(
        &mut self,
        of: &[Same],
        more: &[Same],
        around: &FCtx,
        f: &Rc<Frame>,
    ) -> Out<Result<FCtx, Wrong>> {
        let mut base = around.child();
        let all: Vec<Same> = of.iter().chain(more).cloned().collect();
        if !all.is_empty() {
            let none = (&mut Vec::new(), &mut Vec::new(), &mut Vec::new(), &mut Vec::new());
            let mut done = Vec::new();
            if let Some(e) = self.common(&all, f, &mut base, none, Some(&mut done))? {
                return Ok(Err(e));
            }
            base.filters.extend(self.eng.set_as_one(&done));
        }
        Ok(Ok(base))
    }

    /// The filters `of`, read under `around`, on `back`: what `ALLSELECTED` goes back to under them.
    fn filters_on(
        &mut self,
        of: &[Same],
        around: &FCtx,
        back: FCtx,
        f: &Rc<Frame>,
    ) -> Out<Result<FCtx, Wrong>> {
        let mut effects = match self.same_effects(of, f, around)? {
            Ok(effects) => effects,
            Err(e) => return Ok(Err(e)),
        };
        effects.retain(|e| !matches!(e, ArgEff::Back(..)));
        let as_one = self.eng.set_as_one(&effects);
        match self.eng.with_effects(effects, back) {
            Ok(mut made) => {
                made.filters.extend(as_one);
                Ok(Ok(made))
            }
            Err(e) => Ok(Err(carried(e)?)),
        }
    }

    /// The rows of a level: its columns, those it rolls up blank; whether each group is rolled up; the values.
    fn level(
        &mut self,
        c: &Cells,
        l: &Level,
        base: FCtx,
        first: Option<First<'_>>,
        f: &Rc<Frame>,
    ) -> Out<(Rel, Option<Errors>)> {
        // (where a filter on several columns says more in a cell than its rows do, every cell is made)
        let first = match first {
            Some(asked) => {
                let (active, _) = self.shown_groups(c, l, &base);
                match self.cuts_for(&c.values.iter().collect::<Vec<_>>(), &base, &active)? {
                    cuts if cuts.is_empty() => Some(asked),
                    _ if asked.kept.is_some() => return refuse(WHOLE),
                    _ => None,
                }
            }
            None => None,
        };
        // (a range or a part of the groups is cut already: the first of them all are looked for once)
        if let Some(first) = first.filter(|_| self.part.is_none() && !self.in_part) {
            // (by a value every row is read in any case: where the groups are added up in that reading, nothing is looked for before)
            if l.rolled.is_empty() && first.keys.first().is_some_and(|(i, _)| *i >= c.groups.len()) {
                let (active, behind) = self.shown_groups(c, l, &base);
                match first.kept {
                    None => {
                        let asked = (first.keys, first.take);
                        if let Some(rel) = self.first_groups(c, &base, behind.as_deref(), asked)? {
                            return Ok((rel, None));
                        }
                    }
                    Some(_) if self.adds_up_at_once(&c.values, &active, &base, behind.as_deref())? => {
                        return refuse(WHOLE);
                    }
                    Some(_) => {}
                }
            }
            if let Some(rel) = self.leading_cells(c, l, &base, first, f)? {
                return Ok((rel, None));
            }
        }
        if first.is_some_and(|first| first.kept.is_some()) {
            return refuse(WHOLE);
        }
        self.level_of(c, l, base, Of::All, first, f)
    }

    /// The columns that the level `l` of `c` groups by, and the tables whose rows give a value to its cells under `base`; `None`: not
    /// told.
    fn shown_groups(&mut self, c: &Cells, l: &Level, base: &FCtx) -> (Vec<ColId>, Option<Vec<TabId>>) {
        let rolled = |i: usize| l.rolled.contains(&i);
        let active: Vec<ColId> = c
            .groups
            .iter()
            .enumerate()
            .filter(|(i, _)| !rolled(*i))
            .map(|(_, c)| *c)
            .collect();
        let counted: Vec<&Expr> = c
            .written
            .iter()
            .zip(&c.ignored)
            .filter(|(_, ignored)| !**ignored)
            .map(|(e, _)| e)
            .collect();
        let behind = match counted.is_empty() {
            true => None,
            false => {
                let items = counted.into_iter().map(CellItem::Expr);
                self.eng.rows_behind(items, &self.env, base, &active)
            }
        };
        (active, behind)
    }

    /// The rows of a level, those alone of the cells `some`: the values are those of the cells under `base`.
    pub(super) fn level_of(
        &mut self,
        c: &Cells,
        l: &Level,
        base: FCtx,
        some: Of<'_>,
        first: Option<First<'_>>,
        f: &Rc<Frame>,
    ) -> Out<(Rel, Option<Errors>)> {
        let rolled = |i: usize| l.rolled.contains(&i);
        let (active, behind) = self.shown_groups(c, l, &base);
        let narrowed = self.listed_under(&base, &active)?;
        // (what lists the cells: the grouping's own filters, with those of the range or of the first groups that are made)
        let own = narrowed.as_ref().unwrap_or(&base);
        let under = match behind {
            None => self.eng.listed_under(own, &active)?,
            Some(_) => None,
        };
        let mut listed = under.unwrap_or_else(|| own.child());
        if let Of::Some(filters) | Of::Crossed(filters, _) = some {
            listed.filters.extend_from_slice(filters);
        }
        // (what a filter on several columns says in a cell is no sum of its rows, and the readings below have none of it)
        let xs: Vec<&X> = c.values.iter().collect();
        let cuts = self.cuts_for(&xs, &base, &active)?;
        let first = first.filter(|_| cuts.is_empty());
        // (the first cells or all of them in one reading of the rows: some of them have a reading of their own)
        let every = matches!(some, Of::All) && cuts.is_empty();
        if let Some(First {
            keys,
            take,
            kept: None,
        }) = first
            && every
            && l.rolled.is_empty()
            // (looked for already in the whole grouping: `Run::level`)
            && (narrowed.is_some() || self.in_part)
            && let Some(rel) = self.first_groups(c, &listed, behind.as_deref(), (keys, take))?
        {
            return Ok((rel, None));
        }
        // (a blank member shows where a value does: a DirectQuery source is asked whether there is one only then)
        let mut untold: Vec<TabId> = Vec::new();
        if first.is_none() && c.ignored.iter().any(|ignored| !ignored) && !c.values.is_empty() {
            for g in &active {
                let t = self.eng.col_table(*g)?;
                if !untold.contains(&t) && self.eng.blank_not_told(t) && !self.eng.hides_blank(t) {
                    untold.push(t);
                }
            }
        }
        let again = (!untold.is_empty()).then(|| base.child());
        // (the cells and all that their values are made of, in one reading of the rows)
        let told = match untold.is_empty() && every {
            true => {
                let sieve = self.sieve.take().filter(|s| s.is_of(c));
                // (the first cells alone are asked for, by a value first)
                let led = first.filter(|first| first.kept.is_none() && l.rolled.is_empty());
                let led = led.and_then(|first| {
                    let (key, desc) = first.keys.first().copied()?;
                    Some(super::plain::Led {
                        by: key.checked_sub(c.groups.len())?,
                        desc,
                        take: first.take,
                    })
                });
                let led = led.filter(|_| c.flags.is_empty() && !c.ignored.contains(&true));
                self.every_group(&c.values, &active, &listed, (behind.as_deref(), sieve, led))?
            }
            false => None,
        };
        let (n, codes, sums) = match told {
            Some(t) => {
                let held = t.n.saturating_mul(active.len());
                let sums = t.n.saturating_mul(t.sums.len()).saturating_mul(9);
                self.step(held, held.saturating_mul(4).saturating_add(sums))?;
                (t.n, t.codes, Some(t.sums))
            }
            None => {
                self.eng.blank_assumed.clone_from(&untold);
                let combos = match some {
                    Of::Crossed(cut, apart) => {
                        self.eng.crossed_groups((&active, apart), (&listed, cut), CROSSED)
                    }
                    Of::These(combos, _) => Ok(Some(combos.again())),
                    _ => self
                        .eng
                        .listing(!c.values.is_empty(), |eng| {
                            let alone = eng.without_listed(&listed, &active)?;
                            let own = alone.as_ref().unwrap_or(&listed);
                            eng.combos(own, &active, Narrowed::Own, behind.as_deref())
                        })
                        .map(Some),
                };
                self.eng.blank_assumed.clear();
                let Some(combos) = combos? else {
                    return refuse(TOO_WIDE);
                };
                let combos = (self.eng).combos_together(&listed, &active, behind.as_deref(), combos)?;
                bicraft_env::timings::mark("query: cells listed");
                let n = combos.len();
                let width = active.len();
                self.step(n.saturating_mul(width), n.saturating_mul(width).saturating_mul(4))?;
                self.fits_with_values(n, c.values.len())?;
                let codes = by_column(&combos, width);
                // (whoever groups by these very codes has their groups)
                if width > 0 {
                    remember(
                        &mut self.listed,
                        Combined {
                            cols: active.clone(),
                            codes: codes.clone(),
                            combos: Rc::new(combos),
                        },
                    );
                }
                (n, codes, None)
            }
        };
        // (what adds up the rows of a cell reads none of a value that is not listed: they are left out before they are read)
        let of_rows = |x: &X| matches!(super::pages::named(x), X::Agg(..));
        let base = match narrowed {
            Some(narrowed) if c.values.iter().all(of_rows) => narrowed,
            _ => base,
        };
        let mut cols = Vec::with_capacity(
            c.groups
                .len()
                .saturating_add(c.flags.len())
                .saturating_add(c.values.len()),
        );
        let mut own = codes.iter();
        for (i, g) in c.groups.iter().enumerate() {
            let k = match rolled(i) {
                true => None,
                false => own.next().cloned(),
            };
            let k = k.unwrap_or_else(|| Arc::new(vec![0; n]));
            cols.push(Column::of(Data::Coded(self.dict(*g)?, k)));
        }
        for first in &c.flags {
            cols.push(Column::constant(V::Bool(rolled(*first))));
        }
        // (each cell's codes are read in the frame they are of)
        let home = Frame::rooted(
            n,
            Some((Rc::clone(f), Some(Arc::new(vec![0; n])))),
            Rc::clone(&f.ctx),
        );
        let by = active.iter().zip(&codes).map(|(c, k)| By {
            col: *c,
            at: Rc::clone(&home),
            codes: Arc::clone(k),
            none: None,
            cols: None,
            from: None,
            parts: None,
        });
        let mut base = base;
        let links = self.links_apart(&mut base);
        let ctx = Ctx {
            base,
            by: by.collect(),
            when: Vec::new(),
            among: Vec::new(),
            rowed: Vec::new(),
            links,
            scope: Rc::new(active.clone()),
        };
        let mut ctx = ctx;
        let beside = self.beside_groups(&cuts, &codes, &mut ctx.by, &home)?;
        let by_parts = beside.is_none();
        if let Some(beside) = beside {
            beside.put(&mut ctx);
        }
        let cells = Frame::new(n, Some((home, None)), Rc::new(ctx));
        for (agg, c, made) in sums.iter().flatten() {
            remember(&mut self.aggs, (Rc::clone(&cells), *agg, *c, made.clone()));
        }
        // (no cell: nothing is asked for)
        if n > 0 && sums.is_none() && cuts.is_empty() {
            let mut base = cells.ctx.base.child();
            match some {
                // (what is asked of the store for some cells reads their rows alone: `Run::read_for`)
                Of::Some(filters) | Of::These(_, filters) => base.filters.extend_from_slice(filters),
                Of::All | Of::Crossed(..) => self.read_once(&c.values, &base, &active, &cells)?,
            }
            self.asked_together(&c.values.iter().collect::<Vec<_>>(), &base, &active)?;
        }
        if let Some(First { keys, take, .. }) = first.filter(|first| first.kept.is_none())
            && !c.ignored.contains(&true)
            && let Some(rel) = self.first_cells(&cols, &c.values, keys, take, &cells)?
        {
            return Ok((rel, None));
        }
        self.level_begins(&cells, &active, &codes);
        let (mut values, mut failing) = (Vec::with_capacity(c.values.len()), None);
        let parted = match by_parts {
            true => self.in_parts_cut(&xs, (&cells.ctx.base, &cuts), &active, (n, &codes), f)?,
            false => Vec::new(),
        };
        let mut parted = parted.into_iter();
        for x in xs {
            let made = match parted.next() {
                Some(made) => made,
                None => self.scalar(x, &cells)?,
            };
            let (v, err) = made.split();
            failing = either(failing, err);
            values.push(v);
        }
        let mut kept = None;
        let counted: Vec<&Column> = values
            .iter()
            .zip(&c.ignored)
            .filter(|(_, ignored)| !**ignored)
            .map(|(v, _)| v)
            .collect();
        if !counted.is_empty()
            && let Some(some) = some_value(&counted, n)
        {
            kept = self.kept(&some, n)?.0;
        }
        if let Some(base) = again {
            let left = |i: usize| kept.as_ref().map_or(Some(i), |k| k.get(i).map(|r| *r as usize));
            let rows = kept.as_ref().map_or(n, |k| k.len());
            for t in untold {
                let mut own = Vec::new();
                for (g, k) in active.iter().zip(&codes) {
                    if self.eng.col_table(*g)? == t {
                        own.push(k);
                    }
                }
                let blank = |i: usize| own.iter().all(|k| k.get(i) == Some(&0));
                let shown = failing.is_some() || (0..rows).filter_map(left).any(blank);
                if shown && !self.eng.has_blank_row(t)? {
                    return self.level_of(c, l, base, some, first, f);
                }
            }
        }
        cols.extend(values);
        let rel = self.rel_at(&Rel { n, cols, model: None }, &kept)?;
        Ok((rel, failing.and_then(|e| Order::Same.firsts(&e, 1, |_| 0))))
    }

    /// The values of `xs` in the cells `combos` of the columns `groups`, under `base`. `by_query`: they are those of a query, which has
    /// given these filters.
    pub(in super::super) fn in_cells(
        &mut self,
        xs: &[&X],
        (base, by_query): (FCtx, bool),
        groups: &[ColId],
        combos: &Combos,
        f: &Rc<Frame>,
    ) -> Out<Vec<Column>> {
        let n = combos.len();
        let codes = by_column(combos, groups.len());
        self.step(
            n.saturating_mul(groups.len()),
            n.saturating_mul(groups.len()).saturating_mul(8),
        )?;
        // (they are the cells as they are listed: nobody numbers them again)
        if !groups.is_empty() && combos.width == groups.len() {
            remember(
                &mut self.listed,
                Combined {
                    cols: groups.to_vec(),
                    codes: codes.clone(),
                    combos: Rc::new(combos.again()),
                },
            );
        }
        let cuts = match by_query && n > 0 {
            true => self.cuts_for(xs, &base, groups)?,
            false => Vec::new(),
        };
        if n > 0 && cuts.is_empty() {
            self.asked_together(xs, &base, groups)?;
        }
        let (home, mut ctx) = cells_at(n, base, groups, &codes, f);
        match self.beside_groups(&cuts, &codes, &mut ctx.by, &home)? {
            Some(beside) => beside.put(&mut ctx),
            None => return self.in_parts_cut(xs, (&ctx.base, &cuts), groups, (n, &codes), f),
        }
        let cells = Frame::new(n, Some((home, None)), Rc::new(ctx));
        self.level_begins(&cells, groups, &codes);
        xs.iter().map(|x| self.scalar(x, &cells)).collect()
    }

    /// [`Run::in_cells`] for the cells of each of `levels`, the finest first, as long as `each`, given what is made of them, says to go on.
    pub(in super::super) fn in_levels(
        &mut self,
        xs: &[&X],
        base: &FCtx,
        levels: &[(Vec<ColId>, Combos)],
        f: &Rc<Frame>,
        mut each: impl FnMut(&mut Engine<'_, '_>, usize, Out<Vec<Column>>) -> Out<bool>,
    ) -> Out<()> {
        let was = self.levels_of(xs, levels.len(), f);
        let mut made = Ok(());
        for (i, (groups, combos)) in levels.iter().enumerate() {
            let values = self.in_cells(xs, (base.child(), true), groups, combos, f);
            match each(self.eng, i, values) {
                Ok(true) => {}
                Ok(false) => break,
                Err(e) => {
                    made = Err(e);
                    break;
                }
            }
        }
        self.levels_end(was);
        made
    }

    /// The value of `x` in rows of the table `t`: how many, and which where they are not all of them; `own`: the number they
    /// have in `x`.
    pub(in super::super) fn in_rows_of(
        &mut self,
        t: TabId,
        (n, rows): (usize, Map),
        own: Rows,
        x: &X,
        f: &Rc<Frame>,
    ) -> Out<Column> {
        let rel = Rel {
            n,
            cols: Vec::new(),
            model: Some((t, rows)),
        };
        let needs = self.outer(own, |r, n| r.needs_x(x, &HashSet::new(), n));
        let (inner, _) = self.opened(Tables::one(rel), own, f, &needs)?;
        self.scalar(x, &inner)
    }

    /// The values of `xs` in each row of `rel`, a table of one frame; `own`: the number its rows have in them.
    pub(in super::super) fn in_rows_given(
        &mut self,
        rel: Rel,
        own: Rows,
        xs: &[X],
        f: &Rc<Frame>,
    ) -> Out<Vec<Column>> {
        let none = HashSet::new();
        let needs = self.outer(own, |r, n| xs.iter().for_each(|x| r.needs_x(x, &none, n)));
        let (inner, _) = self.opened(Tables::one(rel), own, f, &needs)?;
        xs.iter().map(|x| self.scalar(x, &inner)).collect()
    }

    /// The rows of several tables with the same columns, in one.
    pub(super) fn one_after_another(&mut self, parts: &[Rel]) -> Out<Rel> {
        let mut ends = Vec::with_capacity(parts.len());
        let mut n = 0usize;
        for p in parts {
            n = n.saturating_add(p.n);
            ends.push(n);
        }
        let at = |i: usize| -> (usize, usize) {
            let k = ends.partition_point(|e| *e <= i);
            let before = k.checked_sub(1).and_then(|k| ends.get(k)).copied().unwrap_or(0);
            (k, i.saturating_sub(before))
        };
        let width = parts.first().map_or(0, |p| p.cols.len());
        self.step(n.saturating_mul(width), n.saturating_mul(width).saturating_mul(8))?;
        let mut cols = Vec::with_capacity(width);
        for c in 0..width {
            let of: Option<Vec<&Column>> = parts.iter().map(|p| p.cols.get(c)).collect();
            let Some(of) = of else {
                return refuse("levels of other columns");
            };
            let mut codes = Vec::with_capacity(of.len());
            let mut dict: Option<(ColId, Dict)> = None;
            for x in &of {
                if let (Data::Coded(d @ Dict::Model(c, ..), k), None) = (&x.data, &x.err)
                    && dict.as_ref().is_none_or(|(of, _)| of == c)
                {
                    dict = Some((*c, d.clone()));
                    codes.push(k);
                }
            }
            cols.push(match dict {
                Some((_, d)) if codes.len() == of.len() => {
                    let all = codes.iter().flat_map(|k| k.iter().copied()).collect();
                    Column::of(Data::Coded(d, Arc::new(all)))
                }
                _ => built(n, |i| {
                    let (k, i) = at(i);
                    of.get(k)
                        .map_or(Ok(V::Blank), |c| c.read(i).map(std::borrow::Cow::into_owned))
                }),
            });
        }
        Ok(Rel { n, cols, model: None })
    }
}

#[cfg(test)]
thread_local! {
    /// Groupings made for all the cells they are in at once, so far on this thread.
    static IN_CELLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Groupings made for all the cells they are in at once, so far on this thread.
#[cfg(test)]
pub(in crate::preview::general::batch) fn in_cells() -> usize {
    IN_CELLS.with(std::cell::Cell::get)
}

#[cfg(test)]
thread_local! {
    /// Groupings whose cells were counted with no value of one made, so far on this thread.
    static COUNTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Groupings whose cells were counted with no value of one made, so far on this thread.
#[cfg(test)]
pub(in crate::preview::general::batch) fn counted() -> usize {
    COUNTED.with(std::cell::Cell::get)
}
