//! `SUMMARIZECOLUMNS` in the plan by blocks (`docs/batch-evaluation.md`, "Subtotals"): the cells of each level of
//! subtotals are a frame, whose filter context lacks the columns the level rolls up and tells which columns are in scope;
//! the levels' rows come one after the other, the detail first. A level's sums are added up from the finer level's scan by the store where the aggregation allows it.
//!
//! Role: evaluate dax-expression cell

use super::super::cols::some_value;
use super::super::plan::{Cells, Level};
use super::*;

impl Run<'_, '_, '_> {
    /// The cells of each level, and the error one of them is. `first`, of a grouping of one level: the order they are asked
    /// in, and how many: the others are left out, and their other values not made.
    pub(super) fn cells(
        &mut self,
        c: &Cells,
        first: Option<(&[(usize, bool)], usize)>,
        f: &Rc<Frame>,
    ) -> Out<(Rel, Option<Errors>)> {
        if f.n != 1 {
            return refuse("SUMMARIZECOLUMNS in a cell");
        }
        let around = self.settled(f, 0)?;
        let of_error = |e: Wrong| (Rel::none(), Some(Errors::everywhere(e, 1)));
        let of_base = match &c.local {
            Some((calc, _)) => self.local_filters(calc, f)?,
            None => self.cells_filters(&c.filters, &[], &around)?,
        };
        let base = match of_base {
            Ok(base) => base,
            Err(e) => return Ok(of_error(e)),
        };
        // (`ALLSELECTED` goes back to the filters of the whole, none of a level's)
        let shown = self
            .eng
            .shadow
            .then(|| std::mem::replace(&mut self.eng.outer, base.child()));
        let mut parts = Vec::with_capacity(c.levels.len());
        let (mut failed, mut err) = (None, None);
        for (i, l) in c.levels.iter().enumerate() {
            let calc = c.local.as_ref().and_then(|(_, each)| each.get(i).cloned());
            let own = match (l.filters.is_empty(), calc) {
                (true, _) => None,
                (_, Some(calc)) => Some(self.local_filters(&calc, f)),
                _ => Some(self.cells_filters(&c.filters, &l.filters, &around)),
            };
            let made = match own {
                None => self.level(c, l, base.child(), first, f),
                Some(own) => match own {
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

    /// The filters `calc` in the one row of `f`, or the error one of them is.
    fn local_filters(&mut self, calc: &Calc, f: &Rc<Frame>) -> Out<Result<FCtx, Wrong>> {
        let (g, err) = self.calculated(calc, f)?;
        match err.and_then(|e| e.get(0).cloned()) {
            Some(e) => Ok(Err(e)),
            None => Ok(Ok(self.settled(&g, 0)?)),
        }
    }

    /// The filters `of` and `more` under `around`, or the error one of them is.
    fn cells_filters(&mut self, of: &[Expr], more: &[Expr], around: &FCtx) -> Out<Result<FCtx, Wrong>> {
        let mut base = around.child();
        let all: Vec<Expr> = of.iter().chain(more).cloned().collect();
        if !all.is_empty() {
            let none = (&mut Vec::new(), &mut Vec::new(), &mut Vec::new(), &mut Vec::new());
            if let Some(e) = self.common(&all, &mut base, none)? {
                return Ok(Err(e));
            }
        }
        Ok(Ok(base))
    }

    /// The rows of a level: its columns, those it rolls up blank; whether each group is rolled up; the values.
    fn level(
        &mut self,
        c: &Cells,
        l: &Level,
        base: FCtx,
        first: Option<(&[(usize, bool)], usize)>,
        f: &Rc<Frame>,
    ) -> Out<(Rel, Option<Errors>)> {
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
                self.eng.rows_behind(items, &self.env, &base, &active)
            }
        };
        let combos = self.eng.listing(!c.values.is_empty(), |eng| {
            eng.combos(&base, &active, Narrowed::Own, behind.as_deref())
        })?;
        let combos = self.eng.combos_together(&base, &active, combos)?;
        bicraft_env::timings::mark("query: cells listed");
        let n = combos.len();
        let width = active.len();
        self.step(n.saturating_mul(width), n.saturating_mul(width).saturating_mul(4))?;
        let all: &[u32] = &combos.codes;
        let codes: Vec<Arc<Vec<u32>>> = (0..width)
            .map(|g| {
                let at = |i: usize| i.saturating_mul(width).saturating_add(g);
                Arc::new(pool::table(n, |i| all.get(at(i)).copied().unwrap_or(0)))
            })
            .collect();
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
        let home = Frame::new(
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
        self.asked_together(&c.values, &base, &active)?;
        let ctx = Ctx {
            base,
            by: by.collect(),
            when: Vec::new(),
            among: Vec::new(),
            rowed: Vec::new(),
            links,
            scope: Rc::new(active.clone()),
        };
        let cells = Frame::new(n, Some((home, None)), Rc::new(ctx));
        if let Some((keys, take)) = first
            && let Some(rel) = self.first_cells(&cols, &c.values, keys, take, &cells)?
        {
            return Ok((rel, None));
        }
        let (mut values, mut failing) = (Vec::with_capacity(c.values.len()), None);
        for x in &c.values {
            let (v, err) = self.scalar(x, &cells)?.split();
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
        cols.extend(values);
        let rel = self.rel_at(&Rel { n, cols, model: None }, &kept)?;
        Ok((rel, failing.and_then(|e| Order::Same.firsts(&e, 1, |_| 0))))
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
