//! An aggregation of an expression over the rows of a table (`SUMX(Sales, Sales[Qty] * RELATED(Prod[Price]))`), in the
//! plan by blocks (`docs/dev/engine.md`, "One pass over the rows"): asked of the store whole, as that of a column
//! is, for every cell at once.
//! Filter, value, cell and sum are then one pass over blocks, and nothing as long as the table is made between them.
//!
//! Role: aggregate row value (fast-path)

use std::hash::{Hash as _, Hasher as _};

use bicraft_dax::ast::Expr;
use bicraft_env::seams::Seam;
use bicraft_model::DataType;

use super::super::super::storage::batch_lists::Told;
use super::super::super::storage::blocks::iterator_agg;
use super::super::super::storage::{pure_function, word_argument};
use super::super::plan::Planner;
use super::*;

/// How deep an expression is looked into.
const MAX_DEPTH: usize = 48;
/// A text column of at most so many values is read by a function in no time, whatever the rows are. Beyond that it is left to
/// the plan, whose functions of texts are made for it: what the store does not compute itself (`IFERROR`, `VALUE`) is asked of
/// the evaluator there, once for each value, on one thread.
const FEW_TEXTS: Seam = Seam::new(
    "batch::expressions::FEW_TEXTS",
    if cfg!(test) { 8 } else { 1 << 16 },
)
.or(1 << 16);

/// Most cells whose values are kept for the next question that asks them.
const MOST_KEPT: usize = 1 << 16;

/// Values of a column whose order is made to tell the ones that a comparison keeps, at most: beyond, a pass over the rows costs less.
const MOST_LISTED: usize = 1 << 16;

/// A list that has fewer than one in so many of the values of its column sees few rows.
const FEW_SEEN: usize = 4;

/// Most lists of values each given to the store as a filter of its own.
const MOST_LISTS: usize = 16;

#[cfg(test)]
thread_local! {
    /// The aggregations of expressions whose values were kept.
    pub(in super::super) static AGAIN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The iterators in lists whose numbers were made once for each row.
    pub(in super::super) static ONCE_A_ROW: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The bytes of the cells kept last, and how much more the question had reserved once they were.
    pub(in super::super) static TOLD: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

/// How many aggregations of expressions the store answered.
#[cfg(test)]
pub(in super::super) fn expression_hits() -> usize {
    HITS.with(std::cell::Cell::get)
}

impl Planner<'_, '_, '_> {
    /// Whether `e` reads nothing but the columns of the row it is computed for, or of a row that one leads to: neither a
    /// measure, nor an aggregation, which the filters around it would change, nor a variable but those `e` defines itself.
    pub(in super::super) fn of_the_row(&mut self, e: &Expr, depth: usize) -> bool {
        self.of_the_row_with(e, &mut Vec::new(), depth)
    }

    /// [`Planner::of_the_row`] beneath the variables `own`, which are of the row themselves.
    fn of_the_row_with<'e>(&mut self, e: &'e Expr, own: &mut Vec<&'e str>, depth: usize) -> bool {
        let Some(d) = depth.checked_add(1).filter(|d| *d < MAX_DEPTH) else {
            return false;
        };
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => true,
            Expr::Column {
                table: Some(t),
                name,
                variation: None,
                ..
            } => self.eng.measure_def(Some(t), name).is_none() && self.eng.col_id(t, name).is_some(),
            Expr::Name { name, .. } => own.iter().any(|v| v.eq_ignore_ascii_case(name)),
            Expr::Unary { operand, .. } => self.of_the_row_with(operand, own, d),
            Expr::Binary { lhs, rhs, .. } => {
                self.of_the_row_with(lhs, own, d) && self.of_the_row_with(rhs, own, d)
            }
            Expr::Chain { operands, .. } => operands.iter().all(|x| self.of_the_row_with(x, own, d)),
            Expr::Var { bindings, body, .. } => {
                let around = own.len();
                let read = bindings.iter().all(|b| {
                    let read = self.of_the_row_with(&b.value, own, d);
                    own.push(&b.name);
                    read
                }) && self.of_the_row_with(body, own, d);
                own.truncate(around);
                read
            }
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                // (the unit of `DATEDIFF` is a word, which the store knows)
                let word = |i: usize| up == "DATEDIFF" && word_argument(&up, i);
                (up == "RELATED" || pure_function(&up, args.len()))
                    && (0..)
                        .zip(args)
                        .filter_map(|(i, a)| a.as_ref().filter(|_| !word(i)))
                        .all(|a| self.of_the_row_with(a, own, d))
            }
            _ => false,
        }
    }

    /// Whether `e` is the rows of a table of the model, or those of them that conditions on the row keep.
    pub(in super::super) fn rows_of_a_table(&mut self, e: &Expr, depth: usize) -> bool {
        match e {
            Expr::Name { name, .. } => !self.names_a_variable(name) && self.eng.table_id(name).is_some(),
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("FILTER") && depth < MAX_DEPTH => {
                matches!(args.as_slice(), [Some(src), Some(x)]
                    if self.rows_of_a_table(src, depth.saturating_add(1)) && self.of_the_row(x, 0))
            }
            _ => false,
        }
    }
}

impl Run<'_, '_, '_> {
    /// Whether a function in `e` reads a column of many texts (`within`: `e` is in such a function).
    fn reads_many_texts(&mut self, e: &Expr, within: bool, depth: usize) -> Out<bool> {
        let Some(d) = depth.checked_add(1).filter(|d| *d < MAX_DEPTH) else {
            return Ok(true);
        };
        let (within, parts): (bool, Vec<&Expr>) = match e {
            Expr::Column {
                table: Some(t),
                name,
                variation: None,
                ..
            } if within => {
                let Some(c) = self.eng.col_id(t, name) else {
                    return Ok(false);
                };
                if self.eng.col_type(c) != Some(DataType::String) {
                    return Ok(false);
                }
                return Ok(self.eng.col(c)?.values.len() > FEW_TEXTS.get());
            }
            Expr::Unary { operand, .. } => (within, vec![&**operand]),
            Expr::Binary { lhs, rhs, .. } => (within, vec![&**lhs, &**rhs]),
            Expr::Chain { operands, .. } => (within, operands.iter().collect()),
            Expr::Call { name, args, .. } => {
                // (these hand a value on, or a truth: they make nothing of a text)
                let passes = [
                    "RELATED", "IF", "SWITCH", "AND", "OR", "NOT", "FILTER", "SUMX", "AVERAGEX", "MINX",
                    "MAXX", "COUNTX", "COUNTAX",
                ]
                .iter()
                .any(|f| name.eq_ignore_ascii_case(f));
                (within || !passes, args.iter().flatten().collect())
            }
            // (what reads the variable may be a function)
            Expr::Var { bindings, body, .. } => {
                for b in bindings {
                    if self.reads_many_texts(&b.value, true, d)? {
                        return Ok(true);
                    }
                }
                (within, vec![&**body])
            }
            _ => return Ok(false),
        };
        for x in parts {
            if self.reads_many_texts(x, within, d)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The iterator `rows` over the rows of the table `t` in each row of `f`, by the store. `None`: it is not one that
    /// reads the row alone, a filter of the cells is more than a value, or the store leaves it.
    pub(super) fn expression(&mut self, rows: Rows, t: &T, f: &Rc<Frame>) -> Out<Option<Column>> {
        let Some(e) = self.asked.get(&rows).cloned() else {
            return Ok(None);
        };
        let mut src = t;
        while let T::Filter(inner, ..) = src {
            src = inner;
        }
        let T::Model(home, false) = src else {
            return Ok(None);
        };
        if self.reads_many_texts(&e, false, 0)? {
            return Ok(None);
        }
        if !f.ctx.base.rels.is_empty() || !f.ctx.rowed.is_empty() || self.blind(f, *home)?.is_some() {
            return Ok(None);
        }
        if !f.ctx.by_value() {
            return self.expression_in_lists(&e, *home, f);
        }
        let ctx = Rc::clone(&f.ctx);
        let (cols, combos, of) = self.cells_seen(f, *home, true)?;
        let cells = combos.len();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (&cols, cells).hash(&mut h);
        combos.iter().for_each(|c| c.hash(&mut h));
        let key = format!("cells {cols:?} {:x}", h.finish());
        let made = self.kept_expression(&e, &ctx.base, (&key, cells), |run, scope| {
            // (two columns of a table just imported are multiplied before anybody numbers them)
            let product = run.product_as_read(&e, *home, &ctx.base, &cols, &combos)?;
            if let Some(made) = product.filter(|made| !made.fails()) {
                return Ok(Some((0..cells).map(|i| made.get(i).into_owned()).collect()));
            }
            Ok(run.eng.vector_iter(&e, scope, &ctx.base, &cols, &combos, 0)?)
        })?;
        let Some(made) = made else {
            return Ok(None);
        };
        #[cfg(test)]
        HITS.with(|h| h.set(h.get() + 1));
        let made = built(made.len(), |i| Ok(made.get(i).cloned().unwrap_or(V::Blank)));
        Ok(Some(match of {
            None => made,
            Some(of) => made.at(&of),
        }))
    }

    /// The values of `e` under `base` that `make` gives, or those it gave before for the cells that `cells` names: asked again after
    /// an edit elsewhere, or by another page (the grouped scans of columns are kept too).
    fn kept_expression(
        &mut self,
        e: &Expr,
        base: &FCtx,
        (cells, count): (&str, usize),
        make: impl FnOnce(&mut Self, &Scope) -> Out<Option<Vec<V>>>,
    ) -> Out<Option<Vec<V>>> {
        // (it reads no variable of what is around, by [`Planner::of_the_row`])
        let env = Env::new();
        let scope = Scope {
            fc: base,
            rc: &[],
            env: &env,
        };
        #[cfg(not(test))]
        let one_type = true;
        #[cfg(test)]
        let one_type = !super::super::OWN_TYPES.with(std::cell::Cell::get);
        let key = match count <= MOST_KEPT && one_type {
            true => self.eng.table_cache_key(cells, &[Some(e.clone())], &scope)?,
            false => None,
        };
        let kept = match &key {
            Some(key) => self.eng.cached_table(key)?,
            None => None,
        };
        if let Some(Tab::Tuples { rows, .. }) = kept {
            #[cfg(test)]
            AGAIN.with(|n| n.set(n.get().saturating_add(1)));
            return Ok(rows.iter().next().map(|cells| cells.to_vec()));
        }
        // (what the plan asks has the type of its expression, whichever result it takes)
        let around = std::mem::replace(&mut self.eng.one_type, one_type);
        let made = make(self, &scope);
        self.eng.one_type = around;
        let made = made?;
        // (a part of the groups has cells of its own, which nobody asks again: under a limit they would be held beside those of
        // the parts after it)
        let of_a_part = self.in_part || self.in_ranges;
        if let (Some(key), Some(made)) = (key.filter(|_| !of_a_part), &made) {
            let bytes = made.len().saturating_mul(size_of::<V>());
            let what = || format!("the {} cells of an expression", made.len());
            #[cfg(test)]
            let before = self.eng.mem.used();
            if self.eng.keep_soft(&what, bytes) {
                self.eng
                    .keep_table(key, &Tab::tuples(Vec::new(), vec![made.clone()]))?;
                #[cfg(test)]
                TOLD.with(|t| t.set((bytes, self.eng.mem.used().saturating_sub(before))));
            }
        }
        Ok(made)
    }

    /// The iterator `e` over the rows of `home` in each row of `f`, some of whose filters are lists of values, or comparisons that
    /// are such lists (last year, a year to date, a running total). `None`: as for [`Run::expression`].
    fn expression_in_lists(&mut self, e: &Expr, home: TabId, f: &Rc<Frame>) -> Out<Option<Column>> {
        let f = match f.ctx.when.is_empty() {
            true => Rc::clone(f),
            false => match self.conditions_as_lists(home, f, MOST_LISTED)? {
                Some(f) => f,
                None => return Ok(None),
            },
        };
        let base = Rc::clone(&f.ctx);
        let lists = self.lists_reaching(&f, home)?;
        let (cells, told) = self.cells_listed(home, &lists, &f)?;
        let count = cells.first.len();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (&told.by, &told.own, told.combos.len()).hash(&mut h);
        told.combos.iter().for_each(|c| c.hash(&mut h));
        for (l, of) in &told.lists {
            (l.col, &*l.order, of).hash(&mut h);
            (0..l.len()).for_each(|k| l.runs_of(k).hash(&mut h));
        }
        let key = format!("listed {:?} {count} {:x}", told.by, h.finish());
        let made = self.kept_expression(e, &base.base, (&key, count), |run, scope| {
            match run.eng.listed_iterator(e, scope, &base.base, &told)? {
                Some(made) => Ok(Some(made)),
                None => run.expression_list_by_list(e, scope, &told),
            }
        })?;
        let Some(made) = made else {
            return Ok(None);
        };
        #[cfg(test)]
        HITS.with(|h| h.set(h.get() + 1));
        let made = built(made.len(), |i| Ok(made.get(i).cloned().unwrap_or(V::Blank)));
        Ok(Some(match count == f.n {
            true => made,
            false => made.at(&cells.of),
        }))
    }

    /// The iterator `of` of `body` over the rows of a table of the model, in rows of `f` that see lists of its values: what the
    /// store does not compute (functions of texts) is made once for each row, as numbers that one scan then adds up for every
    /// list. `whole`: they are whole numbers by their type. `None`: another expression or table, or cells that see few of the rows.
    pub(super) fn numbers_in_lists(
        &mut self,
        (of, whole): (&str, bool),
        t: &T,
        (rows, body): (Rows, &X),
        f: &Rc<Frame>,
    ) -> Out<Option<Column>> {
        let T::Model(home, false) = t else {
            return Ok(None);
        };
        let Some(agg) = iterator_agg(of) else {
            return Ok(None);
        };
        let ctx = &f.ctx;
        if ctx.by_value()
            || !ctx.base.rels.is_empty()
            || !ctx.rowed.is_empty()
            || matches!(body, X::Row(..) | X::Const(_))
            || !self
                .outer(rows, |r, n| r.needs_x(body, &HashSet::new(), n))
                .none()
            || self.blind(f, *home)?.is_some()
        {
            return Ok(None);
        }
        // (all the rows are read: those of the filters that every cell has are not made alone)
        let reach = self.eng.reach(&ctx.base, *home)?;
        let reaches = |x: &Filter| reach.get(x.table).copied().unwrap_or(true);
        if ctx.base.filters.iter().any(reaches) {
            return Ok(None);
        }
        let own = match ctx.when.is_empty() {
            true => Rc::clone(f),
            false => match self.conditions_as_lists(*home, f, MOST_LISTED)? {
                Some(f) => f,
                None => return Ok(None),
            },
        };
        let lists = self.lists_reaching(&own, *home)?;
        let (cells, told) = self.cells_listed(*home, &lists, &own)?;
        let few = told
            .lists
            .iter()
            .any(|(l, of)| l.together(of.iter().copied()).len().saturating_mul(FEW_SEEN) < l.order.len());
        if told.lists.is_empty() || few {
            return Ok(None);
        }
        let n = self.eng.rows(*home)?;
        let needs = self.outer(rows, |r, n| r.needs_x(body, &HashSet::new(), n));
        let c = self.of_every_row((*home, n), (rows, body), &needs, f)?;
        if c.err.is_some() {
            return Ok(None);
        }
        self.step(n, n.saturating_mul(16))?;
        let numbers = match doubles_held(&c, n) {
            Some((v, blank)) => scan::RealValues::of_numbers(n, |i| {
                let none = blank.as_ref().is_some_and(|b| b.get(i) == Some(&true));
                v.get(i).copied().filter(|_| !none)
            }),
            None => None,
        };
        let Some(numbers) = numbers.filter(|_| !matches!(c.data, Data::Units(..))) else {
            return Ok(None);
        };
        let base = Rc::clone(&own.ctx);
        let Some(made) = (self.eng).listed_numbers((agg, *home), (numbers, whole), &base.base, &told)? else {
            return Ok(None);
        };
        #[cfg(test)]
        ONCE_A_ROW.with(|n| n.set(n.get().saturating_add(1)));
        let made = built(made.len(), |i| Ok(made.get(i).cloned().unwrap_or(V::Blank)));
        Ok(Some(match cells.first.len() == f.n {
            true => made,
            false => made.at(&cells.of),
        }))
    }

    /// `e` in each of the cells `told`, those of one list after another under the filter it is. `None`: too many lists, or cells
    /// that the store leaves.
    fn expression_list_by_list(&mut self, e: &Expr, s: &Scope, told: &Told<'_>) -> Out<Option<Vec<V>>> {
        let n = told.own.len();
        let parts: Vec<_> = (told.lists.iter())
            .map(|(l, of)| (Arc::new(of.clone()), l.len()))
            .collect();
        let g = match parts.is_empty() {
            true => return Ok(None),
            false => self.combined(n, &parts)?,
        };
        if g.first.len() > MOST_LISTS {
            return Ok(None);
        }
        let mut out = vec![V::Blank; n];
        let cells = lists(&Some(Arc::new(g.of)), n, g.first.len());
        for (k, r) in g.first.iter().enumerate() {
            let mut fc = s.fc.child();
            for (l, of) in &told.lists {
                let own = of.get(*r as usize).copied().unwrap_or(0) as usize;
                let codes: Vec<u32> = l.codes(own).collect();
                fc.filters.push(self.eng.codes_filter(l.col, &codes)?);
            }
            let rows = list(&cells, k);
            let (width, own_of, all): (usize, &[u32], &[u32]) =
                (told.by.len(), &told.own, &told.combos.codes);
            let combos = Combos::filled(width, rows.len(), |row, out| {
                let own = rows.get(row).and_then(|i| own_of.get(*i as usize));
                let from = own.map_or(0, |o| (*o as usize).saturating_mul(width));
                let combo = all.get(from..from.saturating_add(width));
                for (o, k) in out.iter_mut().zip(combo.unwrap_or_default()) {
                    *o = *k;
                }
            });
            let scope = Scope { fc: &fc, ..*s };
            let Some(made) = self.eng.vector_iter(e, &scope, &fc, &told.by, &combos, 0)? else {
                return Ok(None);
            };
            for (i, v) in rows.iter().zip(made) {
                if let Some(slot) = out.get_mut(*i as usize) {
                    *slot = v;
                }
            }
        }
        Ok(Some(out))
    }
}
