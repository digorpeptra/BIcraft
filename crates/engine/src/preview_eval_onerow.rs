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
use std::sync::Arc;

use super::storage::{RelKey, rel_key};
use super::{ColId, Engine, FCtx, FKind, Fail, Filter, Link, NONE, TabId, hops_to};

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
        let unread = self.unread_of(&path)?;
        for (d, _) in &path {
            if unread.contains(d) {
                continue;
            }
            // (what a source would be asked for, to know the rows of a table)
            let read = self.tabs.get(*d).is_some_and(|t| t.imported);
            if !read || self.unique_col(*d)?.is_none() {
                return Ok(None);
            }
        }
        let mut out = Vec::with_capacity(path.len());
        for (d, how) in &path {
            if unread.contains(d) {
                out.push(self.row_filter(*d, NONE));
                continue;
            }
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

    /// The calculated tables of `path`, past its first, that have no rows yet, and those reached through them. A row's
    /// filter on one is on the row [`NONE`]: what reads it is an error, and it goes unread with the filters an
    /// `ALL` or `ALLEXCEPT` of the expanded table removes. So a calculated column of a fact is computed before the
    /// calculated table it leads to, which reads that column.
    pub(super) fn unread_of(&mut self, path: &[(TabId, Option<(usize, TabId)>)]) -> Result<Vec<TabId>, Fail> {
        let mut out = Vec::new();
        for (d, how) in path {
            let Some((_, from)) = how else {
                continue;
            };
            let calculated = || {
                let name = &self.tabs.get(*d)?.name;
                let t = crate::preview::store::model_table(self.ctx.model, name)?;
                Some(t.partitions.iter().any(|p| p.source_type == "calculated"))
            };
            if out.contains(from) {
                out.push(*d);
            } else if self.tabs.get(*d).is_some_and(|t| t.rows.is_some()) {
                // (its rows are known)
            } else if calculated().unwrap_or(false) {
                match self.rows(*d) {
                    Ok(_) => {}
                    Err(Fail::Miss(m)) if !crate::preview::may_pass(&m) => out.push(*d),
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(out)
    }

    /// The error of a filter on the row [`NONE`] of `t`, a table without rows yet ([`Self::unread_of`]).
    fn there(&mut self, t: TabId, row: u32) -> Result<(), Fail> {
        if row != NONE {
            return Ok(());
        }
        self.rows(t)?;
        let name = self.tabs.get(t).map_or("", |t| &t.name);
        Err(Fail::Miss(crate::preview::store::Miss::Unavailable(format!(
            "calculated table '{name}' is not computed yet"
        ))))
    }

    /// The columns among `cols`, of `t`, that tell its rows apart: all but the calculated columns not computed yet
    /// where every other column is there, since rows equal on those are equal on these, and the one being computed.
    pub(super) fn telling(&self, t: TabId, cols: &[ColId]) -> Vec<ColId> {
        let waits: Vec<ColId> = (self.table_cols(t).into_iter())
            .filter(|c| self.not_computed(*c))
            .collect();
        let whole = (self.table_cols(t).iter()).all(|c| waits.contains(c) || cols.contains(c));
        (cols.iter().copied())
            .filter(|c| !(whole && waits.contains(c)) && !self.filled_now(*c))
            .collect()
    }

    /// Whether `c` is a calculated column whose values nothing holds: asking for it computes it.
    pub(super) fn not_computed(&self, c: ColId) -> bool {
        let Some(info) = self.cols.get(c).filter(|i| i.data.is_none()) else {
            return false;
        };
        let table = self.tabs.get(info.table).map_or("", |t| &t.name);
        self.ctx.column_waits(table, &info.name)
    }

    /// Whether `c` is the calculated column being computed: a row it is computed for is filtered by the other columns.
    pub(super) fn filled_now(&self, c: ColId) -> bool {
        self.cols.get(c).is_some_and(|i| {
            let table = self.tabs.get(i.table).map_or("", |t| &t.name);
            self.ctx.fills(table, &i.name)
        })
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
        self.there(f.table, row)?;
        if let Some(k) = self.tells_row(f.table, &f.cols)? {
            return Ok(code(self, k).into_iter().collect());
        }
        let cols = self.telling(f.table, &f.cols);
        Ok(cols.into_iter().filter_map(|c| code(self, c)).collect())
    }

    /// Whether the filter `f` on row `row` of its table, of `n` rows, keeps the blank row: the row itself, or a row that is blank
    /// in all the columns it is left with, as a written filter on a blank does (Desktop 2.161.851.0, G892).
    pub(super) fn row_keeps_blank(&mut self, f: &Filter, row: u32, n: usize) -> Result<bool, Fail> {
        self.there(f.table, row)?;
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
        self.there(f.table, row)?;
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
