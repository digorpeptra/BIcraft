//! Aggregations of the plan by blocks (`docs/dev/engine.md`, "Operators"): a column of the model in the filter
//! context of each row, by the store's grouped scans or, where a filter compares with a value of the row, by a
//! join; an expression by the tables its rows are in; and aggregations of the rows before a value of each cell.
//!
//! Role: aggregate column value

use super::super::super::storage::VecPlan;
use super::super::super::storage::blocks::stops;
use super::super::super::tuples::BLANK;
use super::dealt::{Own, by_cells, dealt_bytes};
use super::finer::Partial;
use super::*;
use bicraft_env::seams::Seam;

/// A comparison of an iterated table's rows with a value of the frame's, as `inner op outer`.
pub(super) struct Beside<'x> {
    pub(super) op: &'static str,
    pub(super) inner: &'x X,
    pub(super) outer: &'x X,
}

#[cfg(test)]
thread_local! {
    /// Whether the pass over the rows comes before the ways that small tables take, for the tests of it.
    static PASS_FIRST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Combinations of codes that a greatest value was asked for.
    static GREATEST: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many combinations of codes a greatest value was asked for so far on this thread.
#[cfg(test)]
pub(in super::super) fn greatest_asked() -> usize {
    GREATEST.with(std::cell::Cell::get)
}

/// `f`, the pass over the rows being tried first.
#[cfg(test)]
pub(in super::super) fn pass_first<R>(f: impl FnOnce() -> R) -> R {
    let was = PASS_FIRST.with(|p| p.replace(true));
    let made = f();
    PASS_FIRST.with(|p| p.set(was));
    made
}

/// Values of a column by which a scan groups in less time than a pass compares each row.
const FEW_COMPARED: Seam = crate::preview::seam("batch::group::FEW_COMPARED", 256, 4);

/// Values of a column for each row read, from which these are read one by one.
pub(super) const FEW_OF: Seam = crate::preview::seam("batch::group::FEW_OF", 16, 2);

/// Rows of a table from which the cells asked for are looked at before all are grouped.
const MANY_GROUPED: usize = crate::preview::limit(1 << 20, 64);

/// The share of the rows, and of the values of a column, under which those of the cells asked for are read alone: an eighth.
const FEW_ASKED: usize = 8;

/// Bytes that a grouped scan holds for a cell, beside those of the numbers it is known by.
const CELL_SCANNED: usize = 48;

/// Most readings of the rows whose different values are looked for.
const MOST_PASSES: usize = 16;

impl Run<'_, '_, '_> {
    /// `agg(c)` in the filter context of each row of `f`.
    pub(super) fn aggregate(&mut self, agg: Agg, c: ColId, f: &Rc<Frame>) -> Out<Column> {
        let same =
            |(at, a, of, _): &&(Rc<Frame>, Agg, ColId, Column)| Rc::ptr_eq(at, f) && *a == agg && *of == c;
        if let Some((.., made)) = self.aggs.iter().find(same) {
            return Ok(made.clone());
        }
        let made = self.aggregated(agg, c, f)?;
        self.remembers(f);
        remember(&mut self.aggs, (Rc::clone(f), agg, c, made.clone()));
        Ok(made)
    }

    pub(super) fn aggregated(&mut self, agg: Agg, c: ColId, f: &Rc<Frame>) -> Out<Column> {
        if let Some(g) = self.settled_by_value(f)? {
            return self.aggregated(agg, c, &g);
        }
        if !f.ctx.when.is_empty() {
            let needs = Needs {
                context: Some(HashSet::new()),
                tabs: BTreeSet::from([self.eng.col_table(c)?]),
                ..Needs::default()
            };
            return self.beside_finer(finer::Of::Agg(agg, c), None, &needs, f, |run| {
                run.aggregated_beside(agg, c, &needs, f)
            });
        }
        let ctx = Rc::clone(&f.ctx);
        let t = self.eng.col_table(c)?;
        self.not_across(f, t)?;
        if let Some(led) = self.led_by_rows(f, t)? {
            return self.aggregated(agg, c, &led);
        }
        if let Some((rows, cell)) = self.rows_filtering(f, t)? {
            return self.aggregate_pairs(agg, c, Some(Arc::new(rows)), Some(Arc::new(cell)), f.n);
        }
        if let Some((pairs, by)) = self.own_rows(f, t)? {
            let (rows, cell) = self.rows_left(f, t, pairs, Some(&by))?;
            return self.aggregate_pairs(agg, c, Some(Arc::new(rows)), Some(Arc::new(cell)), f.n);
        }
        let lists = self.lists_reaching(f, t)?;
        if !lists.is_empty() {
            return self.aggregate_lists(agg, c, &lists, f);
        }
        let blind = self.blind(f, t)?;
        let made = if ctx.by.is_empty() {
            // (one value: its rows are read through the filters, not grouped by the columns these are on)
            let one = Combos::filled(0, 1, |_, _| {});
            let made = match self.of_combos((agg, c), &ctx.base, &[], &one) {
                Ok(made) => made.read(0).map(std::borrow::Cow::into_owned),
                // (what a grouped scan holds has no room: one value has scans that hold less)
                Err(Stop::Failed(e)) if super::super::wants_memory(&e) => {
                    match self.eng.aggregate(agg, c, &ctx.base) {
                        Ok(v) => Ok(v),
                        Err(e) => Err(carried(e)?),
                    }
                }
                Err(e) => return Err(e),
            };
            match made {
                Ok(v) => Column::constant(v),
                Err(e) => Column::failed(e, f.n),
            }
        } else {
            // (a value that a filter leaves out is still listed)
            let (cols, combos, of) = self.cells_seen(f, t, blind.is_none())?;
            let made = self.of_combos((agg, c), &ctx.base, &cols, &combos)?;
            match of {
                None => made,
                Some(of) => made.at(&of),
            }
        };
        Ok(match blind {
            None => made,
            Some(b) => built(f.n, |i| match b.get(i) {
                Some(true) => Ok(V::Blank),
                _ => made.read(i).map(std::borrow::Cow::into_owned),
            }),
        })
    }

    /// `agg(c)` in each row of `f`, whose filters compare a column with a value of the row.
    fn aggregated_beside(&mut self, agg: Agg, c: ColId, needs: &Needs, f: &Rc<Frame>) -> Out<Column> {
        let (g, map) = self.narrowed(f, needs)?;
        // (one pass over the rows; a scan for each of very few values; one by the column compared, whose values
        // are kept by runs; one by the values that conditions of any kind keep, where these are of few; one pass whose
        // rows are dealt to who sees them; the lists of more values; a scan for each of few values; then the rows
        // joined with who sees them)
        let mut made = self.beside_limits(agg, c, &g)?;
        let mut partial = None;
        #[cfg(test)]
        let early = PASS_FIRST.with(std::cell::Cell::get);
        #[cfg(not(test))]
        let early = false;
        if made.is_none() && early {
            made = self.aggregated_in_a_pass(agg, c, &g)?;
            partial = self.partial.take().filter(|_| made.is_some());
        }
        if made.is_none() {
            made = self.aggregated_by_value(agg, c, &g, bridge::FEWEST_VALUES.get())?;
        }
        if made.is_none() {
            made = self.aggregated_by_places(agg, c, &g)?;
        }
        if made.is_none() {
            // (each cell goes through the values, each row through its cells)
            let rows = self.eng.rows(self.eng.col_table(c)?)?;
            let most = rows.checked_div(g.n).unwrap_or(0).min(FEW_COMPARED.get());
            made = self.aggregated_by_lists(agg, c, &g, most)?;
        }
        if made.is_none() && !early {
            made = self.aggregated_in_a_pass(agg, c, &g)?;
            partial = self.partial.take().filter(|_| made.is_some());
        }
        if made.is_none() {
            made = self.aggregated_by_lists(agg, c, &g, usize::MAX)?;
        }
        if made.is_none() {
            made = self.aggregated_by_value(agg, c, &g, bridge::FEW_VALUES.get())?;
        }
        let made = match made {
            Some(made) => made,
            None => self.aggregate_in_parts(agg, c, &g)?,
        };
        self.partial = partial;
        self.partial_at(&map);
        self.at(&made, &map)
    }

    /// The columns that filter the rows of `t` by a value of each row of `f`, their different combinations, and that of
    /// each row (`None`: its own place).
    pub(super) fn cells_seen(
        &mut self,
        f: &Rc<Frame>,
        t: TabId,
        listed: bool,
    ) -> Out<(Vec<ColId>, Rc<Combos>, Map)> {
        let ctx = Rc::clone(&f.ctx);
        let (mut cols, mut codes) = (Vec::new(), Vec::new());
        let reach = self.eng.reach(&ctx.base, t)?;
        for b in ctx.telling(self.eng, t, &reach) {
            // (a filter that does not reach the table has the same rows for each of its values)
            let home = self.eng.col_table(b.col)?;
            if home != t && reach.get(home) != Some(&true) {
                continue;
            }
            let map = self.map(f, &b.at)?;
            cols.push(b.col);
            codes.push(self.moved(&b.codes, &map)?);
        }
        self.step(f.n, f.n.saturating_mul(cols.len()).saturating_mul(4))?;
        // (the very combinations the store listed: it knows their groups)
        let own = self.listed.iter().find(|k| {
            let same = k.codes.iter().zip(&codes).all(|(a, b)| Arc::ptr_eq(a, b));
            k.cols == cols && k.codes.len() == codes.len() && same
        });
        if let (Some(combos), true) = (own.map(|k| Rc::clone(&k.combos)), listed) {
            return Ok((cols, combos, None));
        }
        // (each different cell once, where the rows repeat them)
        let parts: Vec<_> = codes.iter().map(|k| (Arc::clone(k), 0)).collect();
        let g = self.combined(f.n, &parts)?;
        let combos = Combos::filled(cols.len(), g.first.len(), |row, out| {
            let r = g.first.get(row).map_or(usize::MAX, |r| *r as usize);
            for (o, k) in out.iter_mut().zip(&codes) {
                *o = k.get(r).copied().unwrap_or(0);
            }
        });
        let own = g.first.len() == f.n;
        Ok((cols, Rc::new(combos), (!own).then(|| Arc::new(g.of))))
    }

    /// `agg(c)` for each combination of codes, by the store's grouped scan, or one at a time where it has none; a
    /// cell whose value is an error has its own.
    pub(super) fn of_combos(
        &mut self,
        (agg, c): (Agg, ColId),
        base: &FCtx,
        cols: &[ColId],
        combos: &Combos,
    ) -> Out<Column> {
        if cols.is_empty() && combos.len() == 1 {
            return self.of_all((agg, c), base, combos);
        }
        self.of_each_combo((agg, c), base, cols, combos)
    }

    /// [`Run::of_combos`] of one cell under `base` alone: a fact of the column where nothing filters it.
    fn of_all(&mut self, (agg, c): (Agg, ColId), base: &FCtx, one: &Combos) -> Out<Column> {
        if let Ok(Some(v)) = self.eng.whole_known(agg, c, base) {
            return Ok(Column::constant(v));
        }
        let made = self.of_each_combo((agg, c), base, &[], one)?;
        if let Ok(v) = made.read(0) {
            self.eng.whole_found(agg, c, base, &v)?;
        }
        Ok(made)
    }

    fn of_each_combo(
        &mut self,
        (agg, c): (Agg, ColId),
        base: &FCtx,
        cols: &[ColId],
        combos: &Combos,
    ) -> Out<Column> {
        #[cfg(test)]
        if agg == Agg::Max {
            GREATEST.with(|n| n.set(n.get().saturating_add(combos.len())));
        }
        let read = self.read_for((agg, c), base, cols, combos);
        let base = read.as_ref().unwrap_or(base);
        match self.of_combos_as_read((agg, c), base, cols, combos) {
            Ok(Some(made)) => return Ok(made),
            // (its error is told, or kept, by the scan below)
            Err(Stop::Failed(f)) if !stops(&f) => {}
            Ok(None) => {}
            Err(e) => return Err(e),
        }
        // (the first groups are read by the values that list them, whose rows may be made ready: one more filter would read others)
        let narrowed = match read {
            Some(_) => None,
            None => self.of_those_asked(c, base, cols, combos)?,
        };
        let base = narrowed.as_ref().unwrap_or(base);
        let left_out = self.eng.mem.left_out;
        // (some of the cells there are: the scan holds nothing for the others)
        if self.in_part && combos.len() > 1 && !self.eng.is_grouped((agg, c), base, cols).unwrap_or(true) {
            match self.eng.plan_of_part((agg, c), base, cols, combos) {
                Ok(Some((plan, own))) => return self.told_by_plan(&plan, &own),
                // (parts of the groups are tried for want of room; without them, the ways that hold less)
                Err(e) if stops(&e) || super::super::wants_memory(&e) && self.smaller_parts_next() => {
                    return Err(e.into());
                }
                Ok(None) | Err(_) => {}
            }
        }
        let plan = match self.eng.vector_plan(agg, c, base, cols) {
            // (where no column of the cells reaches the table the scan is the one value there is: its error is theirs, which
            // something around may drop)
            Err(e) if cols.is_empty() && !stops(&e) => return Ok(Column::failed(carried(e)?, combos.len())),
            // (each is then asked by itself)
            Err(e) if !stops(&e) => None,
            plan => match plan? {
                None => self.aggregated_together((agg, c), base, cols, combos.len())?,
                plan => plan,
            },
        };
        let n = combos.len();
        // (a scan for each cell, where the grouped one had no room: parts of the groups have it)
        if plan.is_none() && n > 1 && self.smaller_parts_next() && self.eng.mem.left_out > left_out {
            let bytes = n.saturating_mul(cols.len().saturating_mul(8).saturating_add(CELL_SCANNED));
            return Err(self
                .eng
                .mem
                .no_room(&format!("a grouped scan for {n} cells"), bytes)
                .into());
        }
        self.eng.tick(n)?;
        if let Some(made) = plan.as_ref().and_then(|p| pages::numbers_of(p, combos)) {
            return Ok(made);
        }
        let ends = plan.as_ref().and_then(|p| self.eng.codes_of_ends(p, combos));
        if let Some((d, codes)) = ends {
            return Ok(built(n, |i| {
                Ok(match codes.get(i) {
                    None | Some(&NONE) => V::Blank,
                    Some(code) => V::of_code(&d.values, *code),
                })
            }));
        }
        let bytes = n.saturating_mul(std::mem::size_of::<Result<V, Wrong>>());
        let _values = self.meanwhile(&move || format!("the values of {n} cells"), bytes)?;
        let mut values: Vec<Result<V, Wrong>> = Vec::with_capacity(n);
        for i in (0..n).looking() {
            let value = match &plan {
                Some(plan) => self.eng.plan_value(plan, plan.group_at(combos, i)),
                None => {
                    let mut fc = base.child();
                    for (c, code) in cols.iter().zip(combos.get(i).unwrap_or(&[])) {
                        fc.filters.push(self.eng.codes_filter(*c, &[*code])?);
                    }
                    self.eng.aggregate(agg, c, &fc)
                }
            };
            values.push(match value {
                Ok(v) => Ok(v),
                Err(e) => Err(carried(e)?),
            });
        }
        Ok(built(n, |i| values.get(i).cloned().unwrap_or(Ok(V::Blank))))
    }

    /// `base` and the codes that `combos` have of the column of `cols` they have the smallest share of, where a grouping of every
    /// row would have a group for nearly each: no other row is in a cell asked for. The first rows of a table by several
    /// columns of many values are a few of its groups. `None`: all are to be grouped.
    fn of_those_asked(
        &mut self,
        c: ColId,
        base: &FCtx,
        cols: &[ColId],
        combos: &Combos,
    ) -> Out<Option<FCtx>> {
        let t = self.eng.col_table(c)?;
        let rows = self.eng.rows(t)?;
        if rows < MANY_GROUPED || combos.len() > rows / FEW_ASKED {
            return Ok(None);
        }
        let mut cards = Vec::with_capacity(cols.len());
        for g in cols {
            cards.push(self.eng.col(*g)?.values.len().max(1));
        }
        let groups = cards.iter().fold(1usize, |n, card| n.saturating_mul(*card));
        if groups < rows {
            return Ok(None);
        }
        let mut least: Option<(usize, usize, Vec<bool>)> = None;
        for (at, card) in cards.iter().enumerate() {
            let mut asked = vec![false; *card];
            let mut n = 0usize;
            for codes in combos.iter() {
                if let Some(slot) = codes.get(at).and_then(|code| asked.get_mut(*code as usize))
                    && !std::mem::replace(slot, true)
                {
                    n = n.saturating_add(1);
                }
            }
            let share = n.saturating_mul(1 << 20) / card;
            if n.saturating_mul(FEW_ASKED) <= *card && least.as_ref().is_none_or(|l| share < l.0) {
                least = Some((share, at, asked));
            }
        }
        let Some((_, at, asked)) = least else {
            return Ok(None);
        };
        let codes: Vec<u32> = (0u32..)
            .zip(&asked)
            .filter(|(_, a)| **a)
            .map(|(i, _)| i)
            .collect();
        let Some(g) = cols.get(at) else { return Ok(None) };
        let mut narrowed = base.child();
        narrowed.filters.push(self.eng.codes_filter(*g, &codes)?);
        Ok(Some(narrowed))
    }

    /// The value of each of the cells `combos` in `plan`.
    fn told_by_plan(&mut self, plan: &VecPlan, combos: &Combos) -> Out<Column> {
        let n = combos.len();
        self.eng.tick(n)?;
        if let Some(made) = pages::numbers_of(plan, combos) {
            return Ok(made);
        }
        let mut values: Vec<Result<V, Wrong>> = Vec::with_capacity(n);
        for i in 0..n {
            values.push(match self.eng.plan_value(plan, plan.group_at(combos, i)) {
                Ok(v) => Ok(v),
                Err(e) => Err(carried(e)?),
            });
        }
        Ok(built(n, |i| values.get(i).cloned().unwrap_or(Ok(V::Blank))))
    }

    /// [`Run::aggregate_where`], half of the rows of `f` after the other where they see too many rows together.
    pub(super) fn aggregate_in_parts(&mut self, agg: Agg, c: ColId, f: &Rc<Frame>) -> Out<Column> {
        let before = self.holding();
        match self.aggregate_where(agg, c, f) {
            Err(Stop::Refused(TOO_MANY)) if f.n > 1 => self.let_go(before)?,
            made => return made,
        }
        let halves = self.halves(f, |run, part| run.aggregate_in_parts(agg, c, part))?;
        self.halves_joined(halves, f.n)
    }

    /// [`Run::aggregate`] where a filter compares a column with a value of each row: the rows joined with those
    /// that see them, then compared.
    fn aggregate_where(&mut self, agg: Agg, c: ColId, f: &Rc<Frame>) -> Out<Column> {
        let t = self.eng.col_table(c)?;
        let (n, rows, cell) = self.seen(f, t, most_seen(f))?;
        let cell = cell.or_else(|| Some(Arc::new(vec![0; n])));
        self.aggregate_pairs(agg, c, rows, cell, f.n)
    }

    /// `agg(c)` over the rows `rows` of its table, each in the cell `cell` of `count`.
    pub(super) fn aggregate_pairs(
        &mut self,
        agg: Agg,
        c: ColId,
        rows: Map,
        mut cell: Map,
        count: usize,
    ) -> Out<Column> {
        let k = cell.as_ref().map_or(0, |c| c.len());
        let codes = self.row_codes(c)?;
        let codes = self.moved(&codes, &rows)?;
        let mut col = Column::of(Data::Coded(self.dict(c)?, codes));
        let how = match agg {
            Agg::Sum => "SUMX",
            Agg::Avg => "AVERAGEX",
            Agg::Min => "MINX",
            Agg::Max => "MAXX",
            Agg::Count => "COUNTX",
            Agg::CountRows => {
                col = Column::constant(V::Num(1.0));
                "COUNTX"
            }
            Agg::Distinct | Agg::DistinctNoBlank => {
                let Some((codes, _)) = self.numbers_told(&col, k)? else {
                    return refuse("a count of constants");
                };
                let mut parts = vec![(codes, 0)];
                parts.extend(cell.clone().map(|c| (c, 0)));
                let g = self.combined(k, &parts)?;
                let first = Some(Arc::new(g.first));
                let blank = agg == Agg::Distinct;
                let met = self.at(&col, &first)?;
                let len = first.as_ref().map_or(0, |f| f.len());
                col = built(len, |i| {
                    Ok(match met.get(i).is_blank() && !blank {
                        true => V::Blank,
                        false => V::Num(1.0),
                    })
                });
                cell = through(&cell, &first);
                return self.gathered_by(("COUNTX", false), &col, (len, &Order::Same), &cell, count);
            }
            _ => return self.statistic((agg, c), &col, (k, &cell), count),
        };
        if self.eng.col_type(c) == Some(bicraft_model::DataType::Boolean) && agg != Agg::CountRows {
            return self.aggregate_truths((agg, how), &col, k, &cell, count);
        }
        let whole = self.eng.col_type(c) == Some(bicraft_model::DataType::Int64);
        self.gathered_by((how, whole), &col, (k, &Order::Same), &cell, count)
    }

    /// The aggregation of the truths `col` of a column in the cells `cell`: a column has them counted, and a least and a
    /// greatest among them, where an iterator refuses them; its sum is a blank.
    fn aggregate_truths(
        &mut self,
        (agg, how): (Agg, &'static str),
        col: &Column,
        n: usize,
        cell: &Map,
        count: usize,
    ) -> Out<Column> {
        if matches!(agg, Agg::Sum | Agg::Avg) {
            return Ok(Column::constant(V::Blank));
        }
        let number: Kernel = Arc::new(|v| {
            Ok(match v.get(0)? {
                V::Bool(b) => V::Num(f64::from(u8::from(*b))),
                _ => V::Blank,
            })
        });
        let numbers = self.applied(&[col], &number, n)?;
        let made = self.gathered_by((how, false), &numbers, (n, &Order::Same), cell, count)?;
        if agg == Agg::Count {
            return Ok(made);
        }
        let truth: Kernel = Arc::new(|v| {
            Ok(match v.get(0)? {
                V::Num(x) => V::Bool(*x != 0.0),
                _ => V::Blank,
            })
        });
        self.applied(&[&made], &truth, count)
    }

    /// The aggregation `agg` of the column `c`, whose values `col` are in the cells `cell`, that is neither a sum,
    /// a count nor an extreme: each cell's values and how many rows have each, as the evaluator reads them.
    fn statistic(
        &mut self,
        (agg, c): (Agg, ColId),
        col: &Column,
        (n, cell): (usize, &Map),
        count: usize,
    ) -> Out<Column> {
        let data = self.eng.col_values(c)?;
        if agg == Agg::CountBlank {
            let blank: Kernel = Arc::new(|v| {
                Ok(match v.get(0)?.is_blank() {
                    true => V::Num(1.0),
                    false => V::Blank,
                })
            });
            let blanks = self.applied(&[col], &blank, n)?;
            return self.gathered_by(("COUNTX", false), &blanks, (n, &Order::Same), cell, count);
        }
        let nums = self.eng.spread_nums(agg, c, &data)?;
        let Data::Coded(_, codes) = &col.data else {
            return refuse("a statistic of something other than a column");
        };
        self.step(n.saturating_mul(4), n.saturating_mul(8))?;
        let rows = lists(cell, n, count);
        let one = |i: usize| -> Result<V, Wrong> {
            let at = |r: &u32| codes.get(*r as usize).copied().unwrap_or(0);
            let mut met: Vec<u32> = list(&rows, i).iter().map(at).filter(|c| *c != 0).collect();
            met.sort_unstable();
            let mut held: Vec<(u32, u64)> = Vec::new();
            for c in met {
                match held.last_mut() {
                    Some((last, k)) if *last == c => *k = k.saturating_add(1),
                    _ => held.push((c, 1)),
                }
            }
            let nums = nums.as_deref().map(Vec::as_slice);
            Ok(super::super::super::spread(
                agg,
                &data,
                nums,
                held.iter().copied(),
            )?)
        };
        Ok(built(count, one))
    }

    /// The rows where `c` holds (`None`: all of them), and those where it is an error, which are not among them.
    pub(super) fn kept(&mut self, c: &Column, n: usize) -> Out<(Map, Option<Errors>)> {
        if let (Data::Const(v), None) = (&c.data, &c.err) {
            return Ok(match truth(v) {
                Ok(true) => (None, None),
                Ok(false) => (Some(Arc::new(Vec::new())), None),
                Err(e) => (
                    Some(Arc::new(Vec::new())),
                    Some(Errors::everywhere(Wrong::from(e), n)),
                ),
            });
        }
        self.step(n, n)?;
        let bad = std::sync::atomic::AtomicBool::new(c.fails());
        let part = |p: usize| -> Vec<u32> {
            let from = p.saturating_mul(TASK.get());
            let fails = |i: usize| c.err.as_ref().is_some_and(|e| e.get(i).is_some());
            let holds = |i: &usize| {
                !fails(*i)
                    && match &c.data {
                        Data::Flags(v) => v.get(*i) == Some(&true),
                        _ => truth(&c.get(*i)).unwrap_or_else(|_| {
                            bad.store(true, std::sync::atomic::Ordering::Relaxed);
                            false
                        }),
                    }
            };
            (from..from.saturating_add(TASK.get()).min(n))
                .filter(holds)
                .map(row_number)
                .collect()
        };
        let parts = n.div_ceil(TASK.get());
        let parts = pool::map(parts, part).unwrap_or_else(|| (0..parts).map(part).collect());
        let kept = pool::joined(parts);
        let err = match bad.into_inner() {
            true => self.applied(&[c], &condition(), n)?.split().1,
            false => None,
        };
        Ok(((kept.len() != n).then(|| Arc::new(kept)), err))
    }

    /// The iterator `of` over the values `c` of `n` rows, by the cell each is in, of `count`; `whole`: they are whole
    /// numbers by their expression.
    pub(super) fn gathered_by(
        &mut self,
        (of, whole): (&'static str, bool),
        c: &Column,
        (n, order): (usize, &Order),
        cell: &Map,
        count: usize,
    ) -> Out<Column> {
        self.step(n, count.saturating_mul(24))?;
        let _dealt = self.meanwhile(&|| format!("{n} rows by their cell"), dealt_bytes(n, count))?;
        // (of many values a few are read, not all decoded for them)
        let few;
        let c = match &c.data {
            Data::Coded(d @ Dict::Model(..), codes)
                if c.err.is_none() && n.saturating_mul(FEW_OF.get()) < d.len() =>
            {
                few = built(n, |i| Ok(d.get(codes.get(i).copied().unwrap_or(0)).into_owned()));
                &few
            }
            _ => c,
        };
        let at = |i: usize| if count == 1 { 0 } else { place(cell, i) };
        // (a cell some row of which is an error is that of the first)
        let failed = c.err.as_ref().and_then(|e| order.firsts(e, count, at));
        let mut partial = None;
        let made = match &c.data {
            // (a row for each cell: the constant itself)
            Data::Const(V::Num(x)) if of == "SUMX" && of_ones(*x, n) && one_each(n, &at, count) => {
                Column::constant(V::Num(*x))
            }
            // (a sum of a constant is made with its bits only one row at a time, but for a whole number)
            Data::Const(v)
                if matches!(of, "COUNTX" | "COUNTAX") && !matches!(v, V::Bool(_))
                    || of == "SUMX" && matches!(v, V::Num(x) if of_ones(*x, n)) =>
            {
                let k = match v.is_blank() {
                    true => vec![0u32; count],
                    false => counted_by(n, &at, count),
                };
                match v {
                    V::Num(x) if of == "SUMX" => built(count, |i| {
                        Ok(match k.get(i) {
                            None | Some(0) => V::Blank,
                            Some(k) => V::Num(f64::from(*k) * x),
                        })
                    }),
                    _ => counted(&k),
                }
            }
            _ => match self.quick((of, whole), c, n, &at, count) {
                Some((made, p)) => {
                    partial = p;
                    made
                }
                None => self.slowly((of, whole), c, (n, order), cell, count)?,
            },
        };
        self.partial = partial;
        Ok(made.after(failed))
    }

    /// Numbers of one kind, aggregated as arrays, and what was added up where it is kept; `None`: other values, or numbers whose
    /// sum depends on more than their values.
    fn quick(
        &self,
        (of, whole): (&'static str, bool),
        c: &Column,
        n: usize,
        at: &(dyn Fn(usize) -> usize + Sync),
        count: usize,
    ) -> Option<(Column, Option<Partial>)> {
        let keeps = self.keeps_partial(count);
        let counts = matches!(of, "COUNTX" | "COUNTAX");
        // (a row for each cell: what an amount alone adds up to, its average and its ends are itself; levels to come ask for more)
        let one_each = !keeps && one_each(n, at, count);
        let amounts = match &c.data {
            Data::Units(..) => true,
            Data::Coded(d, _) => matches!(d.all().data, Data::Units(..)),
            _ => false,
        };
        if amounts && !counts && one_each {
            return Some((Column::of(c.data.clone()), None));
        }
        // Currency, in units
        let units: Option<(Vec<i64>, Option<Vec<bool>>)> = match &c.data {
            Data::Units(v, b) => Some((v.to_vec(), b.as_ref().map(|b| b.to_vec()))),
            Data::Coded(d, codes) => {
                let of = |v: std::borrow::Cow<'_, V>| match *v {
                    V::Blank => Some((0, true)),
                    V::Cur(n) => Some((n, false)),
                    _ => None,
                };
                d.values()
                    .map(of)
                    .collect::<Option<Vec<_>>>()
                    .filter(|v| v.iter().any(|(_, b)| !b))
                    .map(|v| {
                        let (x, b): (Vec<i64>, Vec<bool>) = v.into_iter().unzip();
                        (gathered(&x, codes), Some(gathered(&b, codes)))
                    })
            }
            _ => None,
        };
        if let Some((v, blank)) = units {
            let shown = |i: usize| blank.as_ref().is_none_or(|b| b.get(i) != Some(&true));
            if one_each {
                let own = built(count, |i| match v.get(i).filter(|_| shown(i)) {
                    None => Ok(V::Blank),
                    Some(_) if counts => Ok(V::Num(1.0)),
                    Some(x) => units_told(of, i128::from(*x), 1, Some(*x)),
                });
                return Some((own, None));
            }
            type Cell = (i128, u64, Option<i64>);
            let part = |rows: &Own<'_>, first: usize, len: usize| {
                let mut cells: Vec<Cell> = vec![(0, 0, None); len];
                rows.each(|i| {
                    if !shown(i) {
                        return;
                    }
                    let x = v.get(i).copied().unwrap_or(0);
                    if let Some((sum, k, e)) = cells.get_mut(at(i).wrapping_sub(first)) {
                        (*sum, *k) = (sum.saturating_add(i128::from(x)), k.saturating_add(1));
                        *e = Some(e.map_or(x, |e| if of == "MINX" { e.min(x) } else { e.max(x) }));
                    }
                });
                cells
            };
            let cells = by_cells((n, count), at, part, |all: &mut Vec<Cell>, part| {
                for (a, b) in all.iter_mut().zip(part) {
                    let end = match (a.2, b.2) {
                        (Some(a), Some(b)) => Some(if of == "MINX" { a.min(b) } else { a.max(b) }),
                        (a, b) => a.or(b),
                    };
                    *a = (a.0.saturating_add(b.0), a.1.saturating_add(b.1), end);
                }
            })?;
            let cell = |i: usize| cells.of(i).and_then(|(part, i)| part.get(i)).copied();
            let made = built(count, |i| match cell(i) {
                None | Some((_, 0, _)) => Ok(V::Blank),
                Some((_, k, _)) if counts => Ok(V::Num(k as f64)),
                Some((sum, k, end)) => units_told(of, sum, k, end),
            });
            let all = || cells.parts().iter().flatten().copied().collect();
            return Some((made, keeps.then(|| Partial::Units(all()))));
        }
        let dates = match &c.data {
            Data::Nums(date, ..) => Some(*date),
            Data::Wholes(..) => return wholly((of, whole), c, n, at, count, keeps),
            Data::Coded(d, _) => match &d.all().data {
                Data::Nums(date, ..) => Some(*date),
                Data::Wholes(..) => return wholly((of, whole), c, n, at, count, keeps),
                _ => None,
            },
            _ => None,
        }?;
        // (the numbers of a dictionary are read there: an array of them by row costs more than the sum)
        let (codes, (mut v, blank)) = match &c.data {
            Data::Coded(d, codes) => (Some(codes), doubles_held(d.all(), d.len())?),
            _ => (None, doubles_held(c, n)?),
        };
        let place = |i: usize| codes.map_or(i, |k| k.get(i).map_or(usize::MAX, |k| *k as usize));
        // (whole numbers by their expression, together past what a double holds, are added as such)
        if whole && !dates && matches!(of, "SUMX" | "AVERAGEX") {
            let largest = pool::map(v.len().div_ceil(TASK.get()), |t| {
                let from = t.saturating_mul(TASK.get());
                let part = v.get(from..from.saturating_add(TASK.get()).min(v.len()));
                part.unwrap_or(&[]).iter().fold(0f64, |m, x| m.max(x.abs()))
            });
            let most = largest?.into_iter().fold(0f64, f64::max);
            // (rows of the largest there is would not pass it: no row is read to know)
            if whole::is_past(most * n as f64) {
                let size = pool::map(n.div_ceil(TASK.get()), |t| {
                    let from = t.saturating_mul(TASK.get());
                    let rows = from..from.saturating_add(TASK.get()).min(n);
                    rows.map(|i| v.get(place(i)).map_or(0.0, |x| x.abs()))
                        .sum::<f64>()
                });
                if whole::is_past(size?.into_iter().sum()) {
                    return wholly((of, true), c, n, at, count, keeps);
                }
            }
        }
        // (a blank is told by the number that stands there: one place read for each row, not two)
        let none = f64::from_bits(BLANK);
        if let Some(blank) = &blank {
            for (x, _) in v.to_mut().iter_mut().zip(blank).filter(|(_, b)| **b) {
                *x = none;
            }
        }
        // (a zero that has a sign loses it in a sum, and what is not finite is left to the evaluator)
        let itself = |x: &f64| x.to_bits() == BLANK || x.is_finite() && (*x != 0.0 || x.is_sign_positive());
        if one_each && v.iter().all(itself) {
            if !counts && !dates {
                return Some((Column::of(c.data.clone()), None));
            }
            let own = built(count, |i| {
                let x = v.get(place(i)).copied().unwrap_or(none);
                Ok(match x.to_bits() {
                    BLANK => V::Blank,
                    _ if counts => V::Num(1.0),
                    _ => real_told(of, dates, (Bounds(x, x), 1), || x),
                })
            });
            return Some((own, None));
        }
        let part = |rows: &Own<'_>, first: usize, len: usize| {
            let mut sums = scan::CellSums::new(if counts || matches!(of, "MINX" | "MAXX") {
                1
            } else {
                len
            });
            let mut met = vec![(Bounds::NONE, 0u64, 0f64); len];
            let (mut cells, mut vals) = (Vec::with_capacity(1024), Vec::with_capacity(1024));
            let mut odd = false;
            rows.each(|i| {
                let x = v.get(place(i)).copied().unwrap_or(none);
                if x.to_bits() == BLANK {
                    return;
                }
                odd |= !x.is_finite();
                let cell = at(i).wrapping_sub(first);
                if let Some((b, k, big)) = met.get_mut(cell) {
                    if matches!(of, "MINX" | "MAXX") {
                        b.add(x);
                    }
                    *k = k.saturating_add(1);
                    *big += x.abs();
                }
                cells.push(row_number(cell));
                vals.push(x);
                if cells.len() == 1024 {
                    if of == "SUMX" || of == "AVERAGEX" {
                        sums.add(&cells, &vals);
                    }
                    cells.clear();
                    vals.clear();
                }
            });
            if of == "SUMX" || of == "AVERAGEX" {
                sums.add(&cells, &vals);
            }
            (sums, met, odd)
        };
        let cells = by_cells((n, count), at, part, |(sums, met, odd), (mut s, m, o)| {
            *odd |= o;
            sums.merge(&mut s);
            for (a, b) in met.iter_mut().zip(m) {
                a.0.merge(&b.0);
                a.1 = a.1.saturating_add(b.1);
                a.2 += b.2;
            }
        })?;
        if cells.parts().iter().any(|(.., odd)| *odd) {
            return None;
        }
        let made = built(count, |i| {
            let Some(((sums, met, _), i)) = cells.of(i) else {
                return Ok(V::Blank);
            };
            Ok(match (met.get(i), of) {
                (None | Some((_, 0, _)), _) => V::Blank,
                (Some((_, k, _)), _) if counts => V::Num(*k as f64),
                (Some((b, k, _)), _) => real_told(of, dates, (*b, *k), || sums.sum(i).0.value()),
            })
        });
        let summed = matches!(of, "SUMX" | "AVERAGEX");
        let kept = keeps.then(|| {
            let all = cells.parts().iter().flat_map(|(sums, met, _)| {
                let sum = move |i: usize| if summed { sums.sum(i).0 } else { scan::RealSum::NEW };
                met.iter().enumerate().map(move |(i, (b, k, _))| (sum(i), *k, *b))
            });
            Partial::Real(dates, all.collect())
        });
        Some((made, kept))
    }

    /// Any values, each cell's put together and given to the evaluator's own aggregation, in its order: of two that tie,
    /// a number and an amount, the least is the first.
    fn slowly(
        &mut self,
        (of, whole): (&'static str, bool),
        c: &Column,
        (n, order): (usize, &Order),
        cell: &Map,
        count: usize,
    ) -> Out<Column> {
        let rows = lists(cell, n, count);
        let lang = self.known.lang;
        self.step(n.saturating_mul(4), count.saturating_mul(32))?;
        let key = |r: &u32, looks: &pool::Looks| {
            looks.step();
            let mut k = Vec::new();
            order.keys(*r as usize, &mut k);
            k
        };
        let sorted = !matches!(order, Order::Same) && matches!(of, "MINX" | "MAXX");
        let one = |i: usize| -> Result<V, Wrong> {
            let mut own = std::borrow::Cow::Borrowed(list(&rows, i));
            if sorted {
                let looks = pool::Looks::default();
                own.to_mut().sort_by_cached_key(|r| key(r, &looks));
            }
            let vals = own.iter().looking().map(|r| c.get(*r as usize).into_owned());
            let vals: Vec<V> = vals.collect();
            Ok(super::super::super::iterate_typed(lang, of, vals, || whole)?)
        };
        Ok(built(count, one))
    }

    /// An iterator over the rows of a `FILTER` whose condition compares them with a value of the frame: equal
    /// keys, then at most one order (`v > EARLIER(v)`). The rows are put in that order once and added up as far as
    /// each value goes. `None`: another iterator.
    pub(super) fn running(
        &mut self,
        (of, whole): (&'static str, bool),
        t: &T,
        rows: Rows,
        body: &X,
        f: &Rc<Frame>,
    ) -> Out<Option<Column>> {
        let T::Filter(src, own, tests) = t else {
            return Ok(None);
        };
        let Some((equal, Some(last))) = self.beside(*own, tests) else {
            return Ok(None);
        };
        // the body reads the rows alone
        if !self
            .outer(rows, |r, n| r.needs_x(body, &HashSet::new(), n))
            .none()
        {
            return Ok(None);
        }
        let t = self.table(src, f)?;
        if t.err.is_some() {
            return Ok(None);
        }
        let (inner, t) = self.opened(t, *own, f, &Needs::default())?;
        self.set_rows(rows, &inner, t.rel.clone());
        let n = t.rel.n;
        let (a, b) = (self.scalar(last.inner, &inner)?, self.scalar(last.outer, f)?);
        if a.fails() || b.fails() {
            return Ok(None);
        }
        // (numbers, compared as doubles; a blank is zero)
        let (Some(all), false) = (join_numbers(&a, n, &b, f.n), truths(&a, &b)) else {
            return Ok(None);
        };
        // (NaN has no place among them: no comparison holds beside it)
        if holds_nan(&all) {
            return Ok(None);
        }
        let places = places(&all, n.saturating_add(f.n), self.known.lang, BlankAt::First);
        let (mut left, mut right) = (Vec::new(), Vec::new());
        if t.count > 1 {
            left.push(match &t.of {
                Some(of) => Arc::clone(of),
                None => Arc::new(pool::table(f.n, row_number)),
            });
            right.extend(t.cell.clone());
        }
        for e in &equal {
            let (inner, outer) = (self.scalar(e.inner, &inner)?, self.scalar(e.outer, f)?);
            let Some((x, y)) = self.equal_numbers(&outer, f.n, &inner, n)? else {
                return Ok(None);
            };
            left.push(x);
            right.push(y);
        }
        let v = self.scalar(body, &inner)?;
        if v.fails() {
            return Ok(None);
        }
        let Some((x, blank)) = Added::of(&v, n, whole) else {
            return Ok(None);
        };
        filters::took(filters::Taken::Running);
        let m = n.saturating_add(f.n);
        self.step(m.saturating_mul(6), m.saturating_mul(24))?;
        let parts: Vec<(Arc<Vec<u32>>, usize)> = left
            .iter()
            .zip(&right)
            .map(|(l, r)| {
                let of = |i: usize| match i.checked_sub(n) {
                    None => r.get(i).copied().unwrap_or(0),
                    Some(i) => l.get(i).copied().unwrap_or(0),
                };
                (Arc::new(pool::table(m, of)), 0)
            })
            .collect();
        let g = self.combined(m, &parts)?;
        // before the value (`<`, `<=`) or after it; the rows equal to it first where they count
        let down = matches!(last.op, ">" | ">=");
        let equal_too = matches!(last.op, "<=" | ">=");
        let mut order: Vec<(u32, u64, bool, u32)> = pool::table(m, |i| {
            let k = places.get(i).copied().unwrap_or(0);
            let asks = i >= n;
            let first = if equal_too { asks } else { !asks };
            (
                g.of.get(i).copied().unwrap_or(0),
                if down { !k } else { k },
                first,
                row_number(i),
            )
        });
        pool::sort(&mut order);
        let mut made: Vec<V> = vec![V::Blank; f.n];
        let (mut group, mut sum) = (u32::MAX, Running::new());
        for (g, _, _, i) in order {
            if g != group {
                (group, sum) = (g, Running::new());
            }
            let i = i as usize;
            match i.checked_sub(n) {
                None if blank.as_ref().is_some_and(|b| b.get(i) == Some(&true)) => {}
                None => sum.add(&x, i),
                Some(i) => {
                    match (made.get_mut(i), sum.told(of, &x)) {
                        (Some(slot), Some(Ok(v))) => *slot = v,
                        // (which row's error it is, each asked by itself tells)
                        (_, Some(Err(_))) => return Ok(None),
                        _ => {}
                    }
                }
            }
        }
        Ok(Some(built(f.n, |i| Ok(made.get(i).cloned().unwrap_or(V::Blank)))))
    }

    /// Conditions that are all comparisons of the iterated rows with the frame's: equal ones, and at most one of
    /// order.
    fn beside<'x>(&mut self, rows: Rows, tests: &'x [X]) -> Option<(Vec<Beside<'x>>, Option<Beside<'x>>)> {
        let (mut equal, mut last) = (Vec::new(), None);
        for x in tests {
            let b = self.compared(rows, x)?;
            match b.op {
                "=" => equal.push(b),
                "<" | "<=" | ">" | ">=" if last.is_none() => last = Some(b),
                _ => return None,
            }
        }
        Some((equal, last))
    }

    /// `x` as a comparison of what the iterated rows alone tell with what the frame alone tells.
    pub(super) fn compared<'x>(&mut self, rows: Rows, x: &'x X) -> Option<Beside<'x>> {
        let X::Cmp(op, _, sides) = x else {
            return None;
        };
        let [a, b] = sides.as_ref();
        let side = |r: &mut Self, x: &X| {
            let n = r.needs(|r, n| r.needs_x(x, &HashSet::new(), n));
            let of_rows = n.rows.iter().any(|(k, _)| *k == rows) || n.whole.contains(&rows);
            let of_frame = n.rows.iter().any(|(k, _)| *k != rows)
                || n.whole.iter().any(|k| *k != rows)
                || !n.slots.is_empty()
                || n.context.is_some();
            (of_rows, of_frame)
        };
        match (side(self, a), side(self, b)) {
            ((true, false), (false, true)) => Some(Beside {
                op,
                inner: a,
                outer: b,
            }),
            ((false, true), (true, false)) => {
                let flipped = [("<", ">"), ("<=", ">="), (">", "<"), (">=", "<=")];
                let op = flipped.iter().find(|(o, _)| o == op).map_or(*op, |(_, f)| *f);
                Some(Beside {
                    op,
                    inner: b,
                    outer: a,
                })
            }
            _ => None,
        }
    }

    /// Numbers for the values of two columns, the same for those `=` finds equal; `None`: a comparison of some of
    /// them would fail.
    pub(super) fn equal_numbers(
        &mut self,
        a: &Column,
        n: usize,
        b: &Column,
        m: usize,
    ) -> Out<Option<(Codes, Codes)>> {
        if a.fails() || b.fails() || holds_nan(a) || holds_nan(b) {
            return Ok(None);
        }
        // what the values are, blanks apart: numbers, texts or truths
        let kinds = |c: &Column, n: usize| -> u8 {
            let of = |v: &V| match v {
                V::Blank => 0u8,
                V::Text(_) => 2,
                V::Bool(_) => 4,
                V::Whole(_) => 8,
                // (told apart by more than a double)
                V::Large(_) => 16,
                // (one that a double does not tell from its neighbours)
                V::Cur(n) if !currency::is_small(*n) => 16,
                _ => 1,
            };
            match &c.data {
                Data::Const(v) => of(v),
                Data::Coded(d, _) => d.values().fold(0, |k, v| k | of(&v)),
                Data::Units(v, _) if !small_amounts(v) => 16,
                Data::Nums(..) | Data::Units(..) => 1,
                Data::Wholes(..) => 8,
                Data::Flags(_) => 4,
                Data::Vals(_) => (0..n).fold(0, |k, i| k | of(&c.get(i))),
                Data::Texts(_) => 2,
            }
        };
        let kind = kinds(a, n) | kinds(b, m);
        // (whole numbers of any size, beside no other number, are equal by themselves)
        let large = kind & 8 != 0;
        if large && (wholes(a, n).is_none() || wholes(b, m).is_none()) || !matches!(kind, 0..=2 | 4 | 8 | 9) {
            return Ok(None);
        }
        let blank = match kind {
            2 => V::Text(String::new()),
            4 => V::Bool(false),
            _ => V::Num(0.0),
        };
        let key = |v: &V| match v {
            V::Blank => blank.equal_key(),
            V::Num(x) | V::Date(x) => V::Num(*x + 0.0).equal_key(),
            V::Cur(n) => V::Num(currency::to_f64(*n)).equal_key(),
            v => v.equal_key(),
        };
        // (by value where they are held so)
        let by_value = |c: &Column| match &c.data {
            Data::Coded(d, codes) => Some((d.clone(), Arc::clone(codes))),
            _ => None,
        };
        self.step(n.saturating_add(m), n.saturating_add(m).saturating_mul(8))?;
        if let (Some((x, xs)), Some((y, ys))) = (by_value(a), by_value(b))
            && x.len().saturating_add(y.len()) < n.saturating_add(m)
        {
            let all = x.len().saturating_add(y.len());
            let _keys = self.keyed(all, a, b)?;
            let g = grouped::<_, std::hash::DefaultHasher>(all, |i| match i.checked_sub(x.len()) {
                None => key(&x.all().get(i)),
                Some(i) => key(&y.all().get(i)),
            });
            let (p, q) = g.of.split_at(x.len().min(g.of.len()));
            return Ok(Some((Arc::new(gathered(p, &xs)), Arc::new(gathered(q, &ys)))));
        }
        let _keys = self.keyed(n.saturating_add(m), a, b)?;
        let g = grouped::<_, std::hash::DefaultHasher>(n.saturating_add(m), |i| match i.checked_sub(n) {
            None => key(&a.get(i)),
            Some(i) => key(&b.get(i)),
        });
        let (p, q) = g.of.split_at(n.min(g.of.len()));
        Ok(Some((Arc::new(p.to_vec()), Arc::new(q.to_vec()))))
    }

    /// The rows of `t` that each row of `f` finds equal by the first conditions, and those left to judge.
    pub(super) fn matched<'x>(
        &mut self,
        t: &Tables,
        own: Rows,
        inner: &Rc<Frame>,
        tests: &'x [X],
        f: &Rc<Frame>,
    ) -> Out<Option<(Lists, &'x [X])>> {
        let (mut left, mut right) = (Vec::new(), Vec::new());
        let mut taken = 0usize;
        for x in tests {
            // (`==` tells a blank from zero: it is judged row by row)
            let Some(b) = self.compared(own, x).filter(|b| b.op == "=") else {
                break;
            };
            let (own, outer) = (self.scalar(b.inner, inner)?, self.scalar(b.outer, f)?);
            let Some((x, y)) = self.equal_numbers(&outer, f.n, &own, t.rel.n)? else {
                break;
            };
            left.push(x);
            right.push(y);
            taken = taken.saturating_add(1);
        }
        if taken == 0 {
            return Ok(None);
        }
        if t.count > 1 {
            left.push(match &t.of {
                Some(of) => Arc::clone(of),
                None => Arc::new(pool::table(f.n, row_number)),
            });
            right.extend(t.cell.clone());
        }
        let pairs = self.joined((f.n, left), (t.rel.n, right))?;
        Ok(Some((pairs, tests.get(taken..).unwrap_or(&[]))))
    }

    /// The rows of each cell of `n` whose keys are among the first `take`, with those that tie with the last.
    pub(super) fn first(
        &mut self,
        cell: &Map,
        n: usize,
        count: usize,
        keys: &[Vec<u64>],
        take: &[usize],
    ) -> Out<Vec<u32>> {
        let key = |i: usize, k: usize| keys.get(k).and_then(|o| o.get(i)).copied().unwrap_or(0);
        let cmp = |a: u32, b: u32| {
            let (a, b) = (a as usize, b as usize);
            (0..keys.len())
                .map(|k| key(a, k).cmp(&key(b, k)))
                .find(|o| o.is_ne())
                .unwrap_or(std::cmp::Ordering::Equal)
        };
        // the rows up to the one that has the place asked for among `rows`
        let upto = |rows: &mut Vec<u32>, take: usize| {
            if take == 0 {
                rows.clear();
                return;
            }
            if take < rows.len() {
                let (_, last, _) = rows.select_nth_unstable_by(take.saturating_sub(1), |a, b| cmp(*a, *b));
                let last = *last;
                rows.retain(|r| cmp(*r, last).is_le());
            }
        };
        self.step(n.saturating_mul(2), n.saturating_mul(4))?;
        // (the rows that may be among the first by the first key alone, where these are few)
        let held = keys
            .first()
            .and_then(|k| standing::up_to_the_last(cell, n, count, k, take));
        let of = match &held {
            Some(rows) => {
                let own = Some(Arc::new(pool::table(rows.len(), |i| {
                    let r = rows.get(i).map_or(0, |r| *r as usize);
                    row_number(if count == 1 { 0 } else { place(cell, r) })
                })));
                let (from, at) = lists(&own, rows.len(), count);
                (from, gathered(rows, &at))
            }
            None => lists(cell, n, count),
        };
        let one = |c: usize| {
            let mut rows = list(&of, c).to_vec();
            upto(&mut rows, take.get(c).copied().unwrap_or(0));
            rows
        };
        let parts = super::super::cols::collected(count, one);
        let mut rows: Vec<u32> = parts.into_iter().flatten().collect();
        rows.sort_unstable();
        Ok(rows)
    }

    /// The first row of each different value of the one column `cols` among `n` rows of one table, in as many readings as the
    /// memory of the query asks for; `counted`: in any order. `None`: they are told apart with the group of each row.
    pub(super) fn different_alone(
        &mut self,
        cols: &[Column],
        n: usize,
        count: usize,
        counted: bool,
    ) -> Out<Option<Vec<u32>>> {
        use super::super::cols::{FIRST_ROWS, first_codes, first_numbers};
        let ([c], 1) = (cols, count) else {
            return Ok(None);
        };
        if n <= TASK.get() {
            return Ok(None);
        }
        // (values that have a number each already, as texts that an expression made: no row's is made another)
        if let Data::Coded(..) = &c.data {
            let Some((codes, card)) = self.numbers_told(c, n)? else {
                return Ok(None);
            };
            if card > n.saturating_mul(2) {
                return Ok(None);
            }
            self.step(n, card.saturating_mul(8))?;
            #[cfg(test)]
            ALONE.with(|a| a.set(a.get().saturating_add(1)));
            return Ok(Some(first_codes(codes.get(..n).unwrap_or(&codes), card, counted)));
        }
        if !matches!(c.data, Data::Nums(..) | Data::Wholes(..)) {
            return Ok(None);
        }
        let (dealt, first) = (n.saturating_mul(FIRST_ROWS.0), n.saturating_mul(FIRST_ROWS.1));
        let room = self.eng.mem.room().saturating_sub(first) / 2;
        let passes = dealt.div_ceil(room.max(1)).clamp(1, MOST_PASSES);
        self.eng.tick_scan(n.saturating_mul(passes))?;
        let what = || format!("the different values of {n} rows");
        let _meanwhile = self.meanwhile(&what, (dealt / passes).saturating_add(first))?;
        #[cfg(test)]
        PASSES.with(|p| p.set(p.get().max(passes)));
        Ok(first_numbers(c, n, passes, counted))
    }

    /// The first row of each different one of `n`, by their cells and columns.
    pub(super) fn different(
        &mut self,
        cols: &[Column],
        n: usize,
        cell: &Map,
        count: usize,
    ) -> Out<super::super::cols::Groups> {
        self.step(n.saturating_mul(cols.len()), n.saturating_mul(8))?;
        let mut parts: Vec<(Arc<Vec<u32>>, usize)> = Vec::with_capacity(cols.len());
        for c in cols {
            parts.extend(self.numbers_told(c, n)?);
        }
        if count > 1 {
            // (without one, each row is a table of its own)
            let own = || Arc::new(pool::table(n, row_number));
            parts.push((cell.clone().unwrap_or_else(own), count));
        }
        self.combined(n, &parts)
    }
}

/// What the iterator `of` gives of `k` amounts, one at least, in units: their sum, and the end it asks for.
pub(super) fn units_told(of: &str, sum: i128, k: u64, end: Option<i64>) -> Result<V, Wrong> {
    let made = match of {
        "MINX" | "MAXX" => end.map(i128::from),
        "AVERAGEX" => currency::div_wide(sum, i128::from(k)),
        _ => Some(sum),
    };
    V::amount_of(made).map_err(|e| Wrong::from(Fail::from(e)))
}

/// What the iterator `of` gives of `k` numbers, one at least (`dates`: dates), whose least and greatest are `b`.
pub(super) fn real_told(of: &str, dates: bool, (b, k): (Bounds, u64), sum: impl Fn() -> f64) -> V {
    let value = |x: f64| if dates { V::Date(x) } else { V::Num(x) };
    match of {
        "MINX" => value(b.0),
        "MAXX" => value(b.1),
        "AVERAGEX" => V::Num(mean(sum(), k)),
        _ => V::Num(sum()),
    }
}

/// Whether each of the `n` rows is the cell of its number, of `count`: an aggregation of one is then told of its row alone, on
/// every thread, where cells as many as rows are otherwise put together on one.
fn one_each(n: usize, at: &(dyn Fn(usize) -> usize + Sync), count: usize) -> bool {
    let part = |t: usize| {
        let from = t.saturating_mul(TASK.get());
        (from..from.saturating_add(TASK.get()).min(n)).all(|i| at(i) == i)
    };
    // (most groupings say so by their first rows)
    let each = n == count
        && part(0)
        && pool::map(n.div_ceil(TASK.get()), part).is_some_and(|all| all.into_iter().all(|one| one));
    #[cfg(test)]
    super::super::text::ONE_EACH.with(|k| k.set(k.get().saturating_add(usize::from(each && n > 1))));
    each
}

/// Whether one of two columns holds dates and the other something else: still numbers, but told apart by nothing
/// here.
/// Whether one of them is truths, which are compared with numbers by a rule of their own.
pub(super) fn truths(a: &Column, b: &Column) -> bool {
    matches!((&a.data, &b.data), (Data::Flags(_), _) | (_, Data::Flags(_)))
}

/// Whether `n` times the number `x` is a sum a double holds whichever way it is made: `x` is whole.
pub(super) fn of_ones(x: f64, n: usize) -> bool {
    x.fract() == 0.0 && x.is_sign_positive() && !whole::is_past(x * n as f64)
}

/// How many of `n` rows are in each of `count` cells.
pub(super) fn counted_by(n: usize, at: &(dyn Fn(usize) -> usize + Sync), count: usize) -> Vec<u32> {
    let part = |rows: &Own<'_>, first: usize, len: usize| {
        let mut k = vec![0u32; len];
        rows.each(|i| {
            if let Some(k) = k.get_mut(at(i).wrapping_sub(first)) {
                *k = k.saturating_add(1);
            }
        });
        k
    };
    let made = by_cells((n, count), at, part, |all, part| {
        for (a, b) in all.iter_mut().zip(part).looking() {
            *a = a.saturating_add(b);
        }
    });
    match made {
        Some(cells) => cells.joined(),
        None => part(&Own::Between(0, n), 0, count),
    }
}

fn counted(k: &[u32]) -> Column {
    built(k.len(), |i| {
        Ok(match k.get(i) {
            None | Some(0) => V::Blank,
            Some(k) => V::Num(f64::from(*k)),
        })
    })
}

/// [`Run::quick`] of whole numbers some of which a double may not hold, or whose sums it may not; `None`: some value
/// is not one.
fn wholly(
    (of, whole): (&'static str, bool),
    c: &Column,
    n: usize,
    at: &(dyn Fn(usize) -> usize + Sync),
    count: usize,
    keeps: bool,
) -> Option<(Column, Option<Partial>)> {
    let (v, blank) = wholes(c, n)?;
    let shown = |i: usize| blank.as_ref().is_none_or(|b| b.get(i) != Some(&true));
    if !keeps && one_each(n, at, count) {
        let own = built(count, |i| {
            let mut one = Whole::default();
            if let Some(x) = v.get(i).filter(|_| shown(i)) {
                one.add(*x);
            }
            Ok(one.told(of, whole).unwrap_or(V::Blank))
        });
        return Some((own, None));
    }
    let part = |rows: &Own<'_>, first: usize, len: usize| {
        let mut cells = vec![Whole::default(); len];
        rows.each(|i| {
            if let Some(cell) = cells.get_mut(at(i).wrapping_sub(first)).filter(|_| shown(i)) {
                cell.add(v.get(i).copied().unwrap_or(0));
            }
        });
        cells
    };
    let cells = by_cells((n, count), at, part, |all: &mut Vec<Whole>, part| {
        all.iter_mut().zip(part).for_each(|(a, b)| a.merge(&b));
    })?;
    let made = built(count, |i| {
        let cell = cells.of(i).and_then(|(part, i)| part.get(i));
        Ok(cell.and_then(|c| c.told(of, whole)).unwrap_or(V::Blank))
    });
    Some((made, keeps.then(|| Partial::Wholes(whole, cells.joined()))))
}

/// Whole numbers added up.
#[derive(Clone, Copy, Default)]
pub(super) struct Whole {
    pub(super) sum: i128,
    /// The sum of their sizes: past a double, the type of the sum tells what it is.
    pub(super) size: u128,
    pub(super) n: u64,
    pub(super) ends: Option<(i64, i64)>,
}

impl Whole {
    fn add(&mut self, x: i64) {
        self.merge(&Whole {
            sum: x.into(),
            size: x.unsigned_abs().into(),
            n: 1,
            ends: Some((x, x)),
        });
    }

    pub(super) fn merge(&mut self, other: &Whole) {
        self.sum = self.sum.saturating_add(other.sum);
        self.size = self.size.saturating_add(other.size);
        self.n = self.n.saturating_add(other.n);
        self.ends = match (self.ends, other.ends) {
            (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.max(b.1))),
            (a, b) => a.or(b),
        };
    }

    /// What `of` gives of them; `None`: there are none. One of them that a double may not hold says that they are
    /// whole numbers, as `whole` does.
    pub(super) fn told(&self, of: &str, whole: bool) -> Option<V> {
        let (least, most) = self.ends?;
        let sure = whole || !whole::is_small(least) || !whole::is_small(most);
        let past = whole::is_past(self.size as f64);
        Some(match of {
            "MINX" => V::whole(least),
            "MAXX" => V::whole(most),
            "SUMX" if past && sure => V::whole_result(self.sum),
            "SUMX" => V::Num(self.sum as f64),
            "AVERAGEX" => V::Num(mean(self.sum as f64, self.n)),
            _ => V::Num(self.n as f64),
        })
    }
}

/// The amounts `v` holds by row, in units, and its blanks; `None`: other values.
pub(super) fn amounts(v: &Column) -> Option<(Vec<i64>, Option<Vec<bool>>)> {
    match &v.data {
        Data::Units(x, blank) => Some((x.to_vec(), blank.as_ref().map(|b| b.to_vec()))),
        Data::Coded(d, codes) => match &d.all().data {
            Data::Units(x, blank) => Some((
                gathered(x, codes),
                blank.as_ref().map(|b| gathered(b.as_slice(), codes)),
            )),
            _ => None,
        },
        _ => None,
    }
}

/// The values a running aggregation adds up.
pub(super) enum Added {
    Real(Vec<f64>),
    /// Whole numbers, past what a double holds together (`true`: by their expression).
    Whole(Vec<i64>, bool),
    /// Amounts, in units.
    Units(Vec<i64>),
}

impl Added {
    /// The values of `v`, and its blanks; `None`: they are not numbers of one kind.
    pub(super) fn of(v: &Column, n: usize, whole: bool) -> Option<(Added, Option<Vec<bool>>)> {
        if let Some((x, blank)) = amounts(v) {
            return Some((Added::Units(x), blank));
        }
        let numbers = |d: &Data| matches!(d, Data::Const(V::Num(_)) | Data::Nums(false, ..));
        let plain = numbers(&v.data) || matches!(&v.data, Data::Coded(d, _) if numbers(&d.all().data));
        if plain {
            let (x, blank) = doubles(v, n)?;
            if x.iter().any(|x| !x.is_finite()) {
                return None;
            }
            // (decimal numbers are added as such, whatever their sum)
            if !whole || !whole::is_past(x.iter().map(|x| x.abs()).sum()) {
                return Some((Added::Real(x), blank));
            }
        }
        let (x, blank) = wholes(v, n)?;
        Some((Added::Whole(x, whole), blank))
    }
}

/// A running aggregation: the numbers of a group added so far.
#[derive(Clone)]
pub(super) struct Running {
    sum: scan::RealSum,
    met: Bounds,
    n: u64,
    whole: Whole,
}

impl Running {
    pub(super) fn new() -> Running {
        Running {
            sum: scan::RealSum::NEW,
            met: Bounds::NONE,
            n: 0,
            whole: Whole::default(),
        }
    }

    /// Adds what `other` added.
    pub(super) fn merge(&mut self, other: &Running) {
        self.sum.merge(&other.sum);
        self.met.merge(&other.met);
        self.n = self.n.saturating_add(other.n);
        self.whole.merge(&other.whole);
    }

    pub(super) fn add(&mut self, of: &Added, i: usize) {
        match of {
            Added::Real(x) => {
                let x = x.get(i).copied().unwrap_or(0.0);
                self.sum.add(x);
                self.met.add(x);
                self.n = self.n.saturating_add(1);
            }
            Added::Whole(x, _) | Added::Units(x) => self.whole.add(x.get(i).copied().unwrap_or(0)),
        }
    }

    /// What `f` gives of them (`None`: there are none), or that it is more than an amount holds.
    pub(super) fn told(&self, f: &str, of: &Added) -> Option<Result<V, Wrong>> {
        match of {
            Added::Whole(_, whole) => return self.whole.told(f, *whole).map(Ok),
            Added::Units(_) => {
                let (least, most) = self.whole.ends?;
                return Some(match f {
                    "COUNTX" | "COUNTAX" => Ok(V::Num(self.whole.n as f64)),
                    _ => {
                        let end = if f == "MINX" { least } else { most };
                        units_told(f, self.whole.sum, self.whole.n, Some(end))
                    }
                });
            }
            Added::Real(_) => {}
        }
        (self.n > 0).then(|| {
            Ok(V::Num(match f {
                "MINX" => self.met.0,
                "MAXX" => self.met.1,
                "AVERAGEX" => mean(self.sum.value(), self.n),
                "SUMX" => self.sum.value(),
                _ => self.n as f64,
            }))
        })
    }
}

#[cfg(test)]
thread_local! {
    /// The most readings of the rows whose different values were looked for, so far on this thread.
    static PASSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many times different values were found without the group of each row.
    pub(in super::super) static ALONE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The most readings of the rows whose different values were looked for, so far on this thread.
#[cfg(test)]
pub(in crate::preview::general) fn most_passes() -> usize {
    PASSES.with(std::cell::Cell::get)
}
