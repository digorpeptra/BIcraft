//! The filters one row of a table makes (context transition), without a flag for each row of the
//! table (`docs/dev/engine.md`, "Measures computed for all the cells"; G643).
//! Role: evaluate filter row
//!
//! `SUMX(Lot, [Stock] * Lot[Unit Cost])` turns each lot into filters: on every column of the lots,
//! and on those of the tables a lot leads to (its product). As flags, one for each row of these
//! tables, a table of tens of thousands of rows costs its square. Here the filter is the row's number
//! ([`FKind::Row`]):
//!
//! - it keeps the rows equal to that one on the filter's columns, so the one row itself while a
//!   column with a value of its own for each row is among them;
//! - taking some of its columns away (`ALLEXCEPT(Call, Call[Caller])`) only shortens the columns;
//! - a grouped scan reads it as the codes of the row ([`Engine::rows_as_codes`]): the next row reads the
//!   next group of the same scan;
//! - the row of another table it leads to is read from a list made once for each relationship path
//!   ([`Engine::leads`]).
//!
//! A table without such a column, or that leads to one, keeps the flags.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use super::storage::{RelKey, rel_key};
use super::{ColId, Engine, FCtx, FKind, Fail, Filter, Link, NONE, TabId, V, currency, hops_to, num};

/// What the rows of a table lead to, by the relationships followed.
type Path = (TabId, Vec<usize>);

/// What the rows turned into filters share in one evaluation.
#[derive(Default)]
pub(super) struct Kept {
    /// The columns of each table.
    cols: HashMap<TabId, Arc<Vec<ColId>>>,
    /// The row each row of the table leads to ([`NONE`]: none).
    leads: HashMap<Path, Arc<Vec<u32>>>,
    links: HashMap<Path, Arc<Link>>,
    /// The one relationship, and the table it comes from, by which the filters of a table reach another.
    ways: HashMap<(TabId, TabId, RelKey), Option<(usize, TabId)>>,
    /// The numbers of columns in order ([`Engine::order_of`]).
    orders: HashMap<(ColId, bool), Option<Rc<Order>>>,
}

/// The numbers a column holds, in order.
pub(super) struct Order {
    pub(super) xs: Vec<f64>,
    /// The place of each code's value among `xs`.
    pub(super) place: Vec<u32>,
}

impl Order {
    /// The numbers `held` by code, `ranked` the codes in their order, the blank's (the first code) before every
    /// number (`blank_first`) or as 0.
    fn of(held: &[f64], ranked: &[u32], blank_first: bool) -> Option<Order> {
        let mut o = Order {
            xs: Vec::with_capacity(held.len()),
            place: vec![0; held.len()],
        };
        let mut blank = (!held.is_empty()).then_some(match blank_first {
            true => f64::NEG_INFINITY,
            false => 0.0,
        });
        let numbers = ranked.iter().filter(|c| **c != 0);
        let mut numbers = numbers
            .map(|c| Some((*held.get(*c as usize)? + 0.0, *c)))
            .peekable();
        loop {
            // (0 and -0 are one)
            let (x, code) = match (blank, numbers.peek()) {
                (Some(b), next) if next.is_none_or(|n| n.is_none_or(|(x, _)| b <= x)) => {
                    blank = None;
                    (b, 0)
                }
                (_, None) => break,
                _ => numbers.next()??,
            };
            match o.xs.last() {
                Some(last) if *last > x => return None,
                Some(last) if *last == x => {}
                _ => o.xs.push(x),
            }
            *o.place.get_mut(code as usize)? = u32::try_from(o.xs.len().checked_sub(1)?).ok()?;
        }
        Some(o)
    }
}

impl Engine<'_, '_> {
    /// The filters the row `row` of `t` makes in `fc`, as [`Engine::rows_filters`] makes them; `None`:
    /// no column tells its rows, or those of a table it leads to.
    pub(super) fn one_row_filters(
        &mut self,
        fc: &FCtx,
        t: TabId,
        row: u32,
    ) -> Result<Option<Vec<Filter>>, Fail> {
        if self.store.is_none() || row as usize >= self.rows(t)? {
            return Ok(None);
        }
        let path = self.expanded_in(fc, t);
        for (d, _) in &path {
            // (what a source would be asked for, to know the rows of a table)
            let read = self.tabs.get(*d).is_some_and(|t| t.imported);
            if !read || self.unique_col(*d)?.is_none() {
                return Ok(None);
            }
        }
        let mut out = Vec::with_capacity(path.len());
        for (d, how) in &path {
            let of = match how {
                None => row,
                Some(_) => {
                    let Some(hops) = hops_to(&path, *d) else {
                        return Ok(None);
                    };
                    match self.leads(t, hops)?.get(row as usize) {
                        Some(r) if *r != NONE => *r,
                        // (none: the blank row)
                        _ => u32::try_from(self.rows(*d)?).unwrap_or(NONE),
                    }
                }
            };
            out.push(self.row_filter(*d, of));
        }
        for link in self.kept_links(t, &path)? {
            out.push(Filter {
                table: t,
                cols: self.columns_of(t),
                kind: FKind::Link(link),
            });
        }
        Ok(Some(out))
    }

    /// The filter on the whole row `row` of `t` (as many as its rows: the blank row).
    pub(super) fn row_filter(&mut self, t: TabId, row: u32) -> Filter {
        Filter {
            table: t,
            cols: self.columns_of(t),
            kind: FKind::Row(row),
        }
    }

    fn columns_of(&mut self, t: TabId) -> Arc<Vec<ColId>> {
        if let Some(c) = self.one_row.cols.get(&t) {
            return Arc::clone(c);
        }
        let c = Arc::new(self.table_cols(t));
        self.one_row.cols.insert(t, Arc::clone(&c));
        c
    }

    /// The row each row of `t` leads to through the relationships `hops`.
    pub(super) fn leads(&mut self, t: TabId, hops: Vec<usize>) -> Result<Arc<Vec<u32>>, Fail> {
        let key = (t, hops);
        if let Some(l) = self.one_row.leads.get(&key) {
            return Ok(Arc::clone(l));
        }
        let n = self.rows(t)?;
        let l = Arc::new(self.rows_via(&key.1, n)?);
        self.keep_charge(
            &move || format!("the rows that {n} rows lead to"),
            n.saturating_mul(4),
        )?;
        self.one_row.leads.insert(key, Arc::clone(&l));
        Ok(l)
    }

    /// [`Engine::replaceable_links`], each made once.
    fn kept_links(
        &mut self,
        t: TabId,
        path: &[(TabId, Option<(usize, TabId)>)],
    ) -> Result<Vec<Arc<Link>>, Fail> {
        let mut out = Vec::new();
        for (d, how) in path {
            let Some(hops) = how.and_then(|_| hops_to(path, *d)) else {
                continue;
            };
            if !hops.iter().any(|r| self.has_sibling(*r)) {
                continue;
            }
            let key = (t, hops);
            let link = match self.one_row.links.get(&key) {
                Some(l) => Arc::clone(l),
                None => {
                    let rows = self.leads(t, key.1.clone())?;
                    let l = Arc::new(Link {
                        to: *d,
                        hops: key.1.clone(),
                        rows: Arc::unwrap_or_clone(rows).into(),
                        cols: self.table_cols(*d),
                        fp: Default::default(),
                    });
                    self.one_row.links.insert(key, Arc::clone(&l));
                    l
                }
            };
            out.push(link);
        }
        Ok(out)
    }

    /// Whether a filter on `cols` of the row of a table keeps that row alone.
    fn tells_row(&mut self, t: TabId, cols: &[ColId]) -> Result<Option<ColId>, Fail> {
        Ok(self.unique_col(t)?.filter(|k| cols.contains(k)))
    }

    /// The codes a row equal to row `row` of `f`'s table has in `f`'s columns: that of the column which
    /// tells the row alone when it is among them.
    pub(super) fn row_codes_of(&mut self, f: &Filter, row: u32) -> Result<Vec<(ColId, u32)>, Fail> {
        let code = |eng: &mut Self, c: ColId| -> Option<(ColId, u32)> {
            // (the blank row, past the others, is blank everywhere)
            Some((c, eng.col(c).ok()?.codes.get(row as usize).unwrap_or(0)))
        };
        if let Some(k) = self.tells_row(f.table, &f.cols)? {
            return Ok(code(self, k).into_iter().collect());
        }
        Ok(f.cols.iter().filter_map(|c| code(self, *c)).collect())
    }

    /// Whether the filter `f` on row `row` of its table, of `n` rows, keeps the blank row: the row itself, or a row that is blank
    /// in all the columns it is left with, as a written filter on a blank does (Desktop 2.161.851.0, G892).
    pub(super) fn row_keeps_blank(&mut self, f: &Filter, row: u32, n: usize) -> Result<bool, Fail> {
        if row as usize >= n {
            return Ok(true);
        }
        if self.tells_row(f.table, &f.cols)?.is_some() {
            return Ok(false);
        }
        Ok(self.row_codes_of(f, row)?.iter().all(|(_, code)| *code == 0))
    }

    /// Which of the `n` rows of its table (the last one its blank row) the filter `f` on row `row` keeps.
    pub(super) fn row_mask(&mut self, f: &Filter, row: u32, n: usize) -> Result<Vec<bool>, Fail> {
        let mut m = vec![false; n.saturating_add(1)];
        if self.tells_row(f.table, &f.cols)?.is_some() {
            if let Some(kept) = m.get_mut((row as usize).min(n)) {
                *kept = true;
            }
            return Ok(m);
        }
        let codes = self.row_codes_of(f, row)?;
        self.tick(n.saturating_mul(codes.len()))?;
        m.fill(true);
        for (c, code) in codes {
            let d = self.col(c)?;
            for (kept, own) in m.iter_mut().zip(d.codes.iter()) {
                *kept &= *own == code;
            }
        }
        let blank = self.row_keeps_blank(f, row, n)?;
        if let Some(last) = m.last_mut() {
            *last = blank;
        }
        Ok(m)
    }

    /// `f`, on row `row` of its table, on its columns but those `removed` keeps out; `None`: on none.
    pub(super) fn shorter_row(
        &self,
        f: &Filter,
        row: u32,
        removed: impl Fn(&ColId) -> bool,
    ) -> Option<Filter> {
        let cols: Vec<ColId> = f.cols.iter().copied().filter(|c| !removed(c)).collect();
        (!cols.is_empty()).then(|| Filter {
            table: f.table,
            cols: Arc::new(cols),
            kind: FKind::Row(row),
        })
    }

    /// The numbers of column `c` in order; `blank_first`: a blank before every number (as a sort puts it)
    /// and not as 0 (as a comparison takes it). `None`: it holds something else.
    pub(super) fn order_of(&mut self, c: ColId, blank_first: bool) -> Result<Option<Rc<Order>>, Fail> {
        let key = (c, blank_first);
        if let Some(o) = self.one_row.orders.get(&key) {
            return Ok(o.clone());
        }
        let d = self.col(c)?;
        self.tick(d.values.len())?;
        // (no number: a whole one or an amount a double may not hold, a text or a boolean)
        let number = |code: usize| {
            let v = V::of_code(&d.values, u32::try_from(code).unwrap_or(0));
            match v {
                V::Blank => 0.0,
                V::Cur(n) if !currency::is_small(n) => f64::NAN,
                V::Num(_) | V::Date(_) | V::Cur(_) => num(&v).ok().flatten().unwrap_or(f64::NAN),
                _ => f64::NAN,
            }
        };
        let o = match d.values.texts() {
            true => None,
            false => {
                let xs: Vec<f64> = bicraft_scan::pool::table(d.values.len(), number);
                match xs.iter().all(|x| x.is_finite()) {
                    // (a column's first code is its blank)
                    true => Order::of(&xs, &self.rank_table(&d).1, blank_first).map(Rc::new),
                    false => None,
                }
            }
        };
        self.one_row.orders.insert(key, o.clone());
        Ok(o)
    }

    /// The relationship by which alone the filters of `d` reach `t` in `fc`, from the many side, and its table
    /// there; `None`: they come by several ways, or by another kind.
    pub(super) fn only_way(&mut self, fc: &FCtx, t: TabId, d: TabId) -> Result<Option<(usize, TabId)>, Fail> {
        let key = (t, d, rel_key(fc));
        if let Some(w) = self.one_row.ways.get(&key) {
            return Ok(*w);
        }
        let mut paths = Vec::new();
        let (mut visited, mut seen) = (vec![false; self.tabs.len()], vec![false; self.tabs.len()]);
        self.walk(
            fc,
            t,
            None,
            &mut visited,
            0,
            Some(d),
            &mut Vec::new(),
            &mut paths,
            &mut seen,
        );
        let last = match paths.as_slice() {
            [path] => path.last().filter(|(_, to_one)| *to_one).map(|(r, _)| *r),
            _ => None,
        };
        let way = last.and_then(|r| Some((r, self.rels.get(r).filter(|x| x.to_t == d)?.from_t)));
        self.one_row.ways.insert(key, way);
        Ok(way)
    }

    /// `fc` with its filters on a row as filters on its codes, which a scan is grouped by, but those another
    /// one implies for the rows of `t` (the product of a lot, where the lots alone lead to the products);
    /// `None`: it has none.
    pub(super) fn rows_as_codes(&mut self, fc: &FCtx, t: TabId) -> Result<Option<FCtx>, Fail> {
        let rows: Vec<(usize, TabId, u32)> = (fc.filters.iter().enumerate())
            .filter_map(|(i, f)| match f.kind {
                FKind::Row(r) => Some((i, f.table, r)),
                _ => None,
            })
            .collect();
        if rows.is_empty() {
            return Ok(None);
        }
        let mut out = fc.child();
        out.filters.clear();
        for (i, f) in fc.filters.iter().enumerate() {
            let FKind::Row(row) = f.kind else {
                out.filters.push(f.clone());
                continue;
            };
            let mut implied = false;
            if rows.len() > 1
                && f.table != t
                && let Some((r, u)) = self.only_way(fc, t, f.table)?
            {
                for (j, _, own) in rows.iter().filter(|(j, x, _)| *j != i && *x == u) {
                    let whole = match fc.filters.get(*j) {
                        Some(o) => self.tells_row(u, &Arc::clone(&o.cols))?.is_some(),
                        None => false,
                    };
                    let n = self.rows(f.table)?;
                    let to = self.leads(u, vec![r])?.get(*own as usize).copied();
                    // (no row, or that of the blank row: the blank row)
                    let to = to.filter(|x| *x != NONE).map_or(n, |x| x as usize);
                    implied |= whole && to == row as usize;
                }
            }
            if implied {
                continue;
            }
            let codes = self.row_codes_of(f, row)?;
            // (a blank of the row's own is not the blank row's)
            if self.tells_row(f.table, &f.cols)?.is_none()
                && codes.iter().any(|(_, code)| *code == 0)
                && self.has_blank_row(f.table)?
            {
                out.filters.push(f.clone());
                continue;
            }
            for (c, code) in codes {
                out.filters.push(Filter {
                    table: f.table,
                    cols: Arc::new(vec![c]),
                    kind: FKind::Code(code),
                });
            }
        }
        Ok(Some(out))
    }
}
