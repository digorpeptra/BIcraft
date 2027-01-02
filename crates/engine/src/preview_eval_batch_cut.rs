//! The filters on several columns in the cells of a grouping by some of them (`preview_eval_as_one.rs`): each has in a cell the rows of
//! the cell alone. By year under pairs of a land and a year, a cell has one more filter, the list of the lands kept with its year,
//! which stays when the year is taken away. It is made where a value may read it: a sum of the rows that tell the pairs has it
//! already.
//!
//! Role: evaluate dax-expression filter

use super::super::super::as_one::{Cut, Rest};
use super::super::plan::keeps;
use super::*;

/// What the cells of a grouping are filtered by beside their groups.
#[derive(Default)]
pub(super) struct Beside {
    among: Vec<Among>,
    rowed: Vec<Rowed>,
}

impl Run<'_, '_, '_> {
    /// What the filters of `base` say in the cells by `groups` of which one of `xs` may read more than its groups do.
    pub(super) fn cuts_for(&mut self, xs: &[&X], base: &FCtx, groups: &[ColId]) -> Out<Vec<Cut>> {
        // (most pages have sums of rows alone, and pairs by the thousand are not listed for them)
        if xs.iter().all(|x| self.is_of_told_rows(x, base)) {
            return Ok(Vec::new());
        }
        let mut out = self.eng.cuts(base, groups)?;
        let read = |eng: &Engine<'_, '_>, cut: &Cut| -> Out<bool> {
            for x in xs {
                if !is_told(eng, x, cut, base, groups)? {
                    return Ok(true);
                }
            }
            Ok(false)
        };
        let mut failed = None;
        out.retain(|cut| match read(self.eng, cut) {
            Ok(read) => read,
            Err(e) => {
                failed.get_or_insert(e);
                false
            }
        });
        failed.map_or(Ok(out), Err)
    }

    /// Whether `x` is made of aggregations alone, of rows that every filter of `base` on several columns is told by.
    fn is_of_told_rows(&self, x: &X, base: &FCtx) -> bool {
        let all = |xs: &[X]| xs.iter().all(|x| self.is_of_told_rows(x, base));
        match x {
            X::Const(_) | X::Raised(_) | X::Scoped(_) => true,
            X::Calc(c, _) if goes_back_whole(c) => true,
            X::Named(_, x) | X::Blank(x) | X::Fails(x) => self.is_of_told_rows(x, base),
            X::Caught(x, y) => self.is_of_told_rows(x, base) && self.is_of_told_rows(y, base),
            X::Fun(_, xs) | X::First(xs) => all(xs),
            X::Cmp(_, _, xs) | X::Both(_, xs) => all(xs.as_slice()),
            X::If(xs) => all(xs.as_slice()),
            X::Agg(_, c) => self.eng.col_table(*c).is_ok_and(|t| {
                let several = base.filters.iter().filter(|f| f.cols.len() > 1);
                several.into_iter().all(|f| match &f.kind {
                    FKind::Together(_) => base.filters.iter().any(|g| {
                        matches!(g.kind, FKind::Together(_))
                            && g.table == t
                            && f.cols.iter().all(|c| g.cols.contains(c))
                    }),
                    FKind::AsOne(_) | FKind::Link(_) => true,
                    _ => f.table == t,
                })
            }),
            _ => false,
        }
    }

    /// The filters that `cuts` are in the cells of `home`, each the codes `codes` of its groups, whose own filters are `by`; `None`:
    /// no list tells one of them, and the cells are to be evaluated by parts ([`Run::in_parts_cut`]).
    pub(super) fn beside_groups(
        &mut self,
        cuts: &[Cut],
        codes: &[Arc<Vec<u32>>],
        by: &mut [By],
        home: &Rc<Frame>,
    ) -> Out<Option<Beside>> {
        let mut out = Beside::default();
        for cut in cuts {
            let tables = self.cut_tables(cut, codes, home.n)?;
            let made = match &cut.kept {
                Rest::Rows(t, _) => self.rows_filters(&tables, *t, &HashSet::new(), None, home),
                Rest::Values(cols, _) => {
                    let keeps = keeps(self.eng, None, cols.iter().copied().enumerate().collect())?;
                    self.listed(&tables, &keeps, home)
                }
            };
            let (lists, rows) = match made {
                Ok(made) => made,
                Err(Stop::Refused(_)) => return Ok(None),
                Err(e) => return Err(e),
            };
            for mut a in lists {
                // (one value of a cell and a list on one column are not told apart again, where `ALLSELECTED` would)
                if self.eng.shadow && by.iter().any(|b| b.col == a.col) {
                    return Ok(None);
                }
                a.of_cell = true;
                self.keep_among(a, home, by, &mut out.among)?;
            }
            out.rowed.extend(rows.map(|r| Rowed { of_cell: true, ..r }));
        }
        Ok(Some(out))
    }

    /// What `cut` leaves in each of `n` cells, held once for the cells that have the same.
    fn cut_tables(&mut self, cut: &Cut, codes: &[Arc<Vec<u32>>], n: usize) -> Out<Tables> {
        let mut classes: HashMap<Vec<u32>, u32> = HashMap::new();
        let mut keys: Vec<Vec<u32>> = Vec::new();
        let mut of = Vec::with_capacity(n);
        self.step(n.saturating_mul(cut.at.len()), n.saturating_mul(4))?;
        for i in (0..n).looking() {
            let key = key_of(cut, codes, i);
            of.push(*classes.entry(key).or_insert_with_key(|key| {
                keys.push(key.clone());
                row_number(keys.len().saturating_sub(1))
            }));
        }
        let mut cell = Vec::new();
        let rel = match &cut.kept {
            Rest::Rows(t, kept) => {
                let mut rows = Vec::new();
                for (k, key) in keys.iter().enumerate() {
                    let own = kept.get(key).map(Vec::as_slice).unwrap_or_default();
                    self.step(own.len(), own.len().saturating_mul(8))?;
                    rows.extend_from_slice(own);
                    cell.resize(rows.len(), row_number(k));
                }
                Rel {
                    n: rows.len(),
                    cols: Vec::new(),
                    model: Some((*t, Some(Arc::new(rows)))),
                }
            }
            Rest::Values(cols, kept) => {
                let mut held: Vec<Vec<u32>> = vec![Vec::new(); cols.len()];
                for (k, key) in keys.iter().enumerate() {
                    let own = kept.get(key).map(Vec::as_slice).unwrap_or_default();
                    self.step(own.len(), own.len().saturating_mul(8))?;
                    for combo in own {
                        held.iter_mut()
                            .zip(combo)
                            .for_each(|(held, code)| held.push(*code));
                        cell.push(row_number(k));
                    }
                }
                let mut made = Vec::with_capacity(cols.len());
                for (c, codes) in cols.iter().zip(held) {
                    made.push(Column::of(Data::Coded(self.dict(*c)?, Arc::new(codes))));
                }
                Rel {
                    n: cell.len(),
                    cols: made,
                    model: None,
                }
            }
        };
        Ok(Tables {
            rel,
            cell: Some(Arc::new(cell)),
            count: keys.len(),
            of: Some(Arc::new(of)),
            err: None,
            order: Order::Same,
        })
    }

    /// The values of `xs` in the `n` cells by `groups`, a part of them after the other: those in which every filter of `cuts` leaves
    /// the same, which then is a filter of the store.
    pub(super) fn in_parts_cut(
        &mut self,
        xs: &[&X],
        (base, cuts): (&FCtx, &[Cut]),
        groups: &[ColId],
        (n, codes): (usize, &[Arc<Vec<u32>>]),
        f: &Rc<Frame>,
    ) -> Out<Vec<Column>> {
        let mut parts: HashMap<Vec<u32>, usize> = HashMap::new();
        let mut rows: Vec<Vec<u32>> = Vec::new();
        for i in (0..n).looking() {
            let key = cuts.iter().flat_map(|cut| key_of(cut, codes, i)).collect();
            let at = *parts.entry(key).or_insert_with(|| {
                rows.push(Vec::new());
                rows.len().saturating_sub(1)
            });
            rows.get_mut(at).into_iter().for_each(|r| r.push(row_number(i)));
        }
        self.step(n, n.saturating_mul(4).saturating_mul(xs.len().saturating_add(1)))?;
        let mut values: Vec<Vec<Result<V, Wrong>>> = vec![vec![Ok(V::Blank); n]; xs.len()];
        for own in rows {
            let first = own.first().map_or(0, |r| *r as usize);
            let cell: Vec<u32> = codes.iter().map(|k| k.get(first).copied().unwrap_or(0)).collect();
            let mut under = base.child();
            for cut in cuts {
                under.filters.extend(self.eng.cut_filters(cut, &cell, base)?);
            }
            let codes: Vec<Arc<Vec<u32>>> = codes.iter().map(|k| Arc::new(gathered(k, &own))).collect();
            let before = self.holding();
            let cells = super::cells::cells_of(own.len(), under, groups, &codes, f);
            for (x, values) in xs.iter().zip(&mut values) {
                let made = self.scalar(x, &cells)?;
                for (i, r) in own.iter().enumerate() {
                    if let Some(slot) = values.get_mut(*r as usize) {
                        *slot = made.read(i).map(std::borrow::Cow::into_owned);
                    }
                }
            }
            self.let_go(before)?;
        }
        let column = |v: &Vec<Result<V, Wrong>>| built(n, |i| v.get(i).cloned().unwrap_or(Ok(V::Blank)));
        Ok(values.iter().map(column).collect())
    }
}

impl Beside {
    /// Adds them to the filters of the cells.
    pub(super) fn put(self, ctx: &mut Ctx) {
        ctx.among.extend(self.among);
        ctx.rowed.extend(self.rowed);
    }
}

/// The codes that tell what `cut` leaves in the cell `i`.
fn key_of(cut: &Cut, codes: &[Arc<Vec<u32>>], i: usize) -> Vec<u32> {
    let code = |at: &usize| codes.get(*at).and_then(|k| k.get(i)).copied().unwrap_or(0);
    cut.at.iter().map(code).collect()
}

/// Whether `x` takes no filter away, and reads only rows that the filter and the groups already tell what `cut` says of.
fn is_told(eng: &Engine<'_, '_>, x: &X, cut: &Cut, base: &FCtx, groups: &[ColId]) -> Out<bool> {
    let all = |xs: &[X]| -> Out<bool> {
        for x in xs {
            if !is_told(eng, x, cut, base, groups)? {
                return Ok(false);
            }
        }
        Ok(true)
    };
    Ok(match x {
        X::Const(_) | X::Raised(_) | X::Scoped(_) => true,
        // (every filter is gone back to, and nothing of the cell is left)
        X::Calc(c, _) if goes_back_whole(c) => true,
        X::Named(_, x) | X::Blank(x) | X::Fails(x) => all(std::slice::from_ref(x))?,
        X::Caught(x, y) => all(std::slice::from_ref(x))? && all(std::slice::from_ref(y))?,
        X::Fun(_, xs) | X::First(xs) => all(xs)?,
        X::Cmp(_, _, xs) | X::Both(_, xs) => all(xs.as_slice())?,
        X::If(xs) => all(xs.as_slice())?,
        X::Agg(_, c) => {
            let t = eng.col_table(*c)?;
            match &cut.kept {
                Rest::Rows(of, _) => *of == t,
                Rest::Values(cols, _) => {
                    let mut on = HashSet::new();
                    for c in cols.iter().chain(cut.at.iter().filter_map(|i| groups.get(*i))) {
                        on.insert(eng.col_table(*c)?);
                    }
                    // (the columns of one table are filtered together by every row of it)
                    let told = |g: &Filter| {
                        matches!(g.kind, FKind::Together(_))
                            && g.table == t
                            && cols.iter().all(|c| g.cols.contains(c))
                            && cut
                                .at
                                .iter()
                                .all(|i| groups.get(*i).is_some_and(|c| g.cols.contains(c)))
                    };
                    on.len() == 1 || base.filters.iter().any(told)
                }
            }
        }
        _ => false,
    })
}

/// Whether `c` is `ALLSELECTED()` and nothing else.
fn goes_back_whole(c: &Calc) -> bool {
    let alone = c.rows.is_empty() && c.set.is_empty() && c.when.is_empty() && c.kept.is_empty();
    alone && c.same.is_empty() && matches!(c.selected.as_slice(), [None])
}
