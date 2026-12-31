//! `COUNTROWS(SUMMARIZE(T, T[a], D[b]))`, the combinations of the values of a table's columns, and of
//! those of the tables it is related to, that its rows hold (the tasks of a job, the products of a
//! customer): a bitmap of the combinations per group where they are few beside the rows, else the rows'
//! combinations told apart by their hashes. One grouped scan serves every cell of a visual
//! (`docs/dev/storage-engine.md`, "Combinations counted").
//! Role: count table row (fast-path)

use std::sync::Arc;

use bicraft_dax::ast::Expr;

use super::fused::most_groups;
use super::{
    Acc, Agg, ColId, Engine, Entry, EntryKey, FCtx, FKind, Fail, Filter, Lut, MAX_ENTRY_BYTES, PredSet,
    Scope, TabId, V, dense_distinct_limit, rel_key, scan, trace,
};
use crate::preview::bound;

/// Marks the kept counts of combinations among the kept aggregations ([`EntryKey::terms`]).
const COMBINATIONS: i64 = i64::MIN + 1;

/// Bytes of bitmaps for each row of the table up to which every combination the columns could make has
/// its bit ([`scan::combination_bits`]); past them the rows' own are counted
/// ([`scan::combination_counts`]), whose cost follows the rows alone.
const BITMAP_BYTES_PER_ROW: usize = 4;
/// Bytes of bitmaps that cost less than a table for the rows, however few these are.
const SMALL_BITMAPS: usize = 1 << 16;

/// Places for every combination in every group up to which the rows of each are counted.
const FEW_PLACES: usize = 1 << 12;

/// The bytes of bitmaps a table of `rows` rows may take.
fn bitmap_bytes(rows: usize) -> usize {
    #[cfg(test)]
    if let Some(n) = BITMAPS.with(std::cell::Cell::get) {
        return n;
    }
    dense_distinct_limit().min(rows.saturating_mul(BITMAP_BYTES_PER_ROW).max(SMALL_BITMAPS))
}

/// A column whose values a cell combines, and how a row of the table reads it.
type Read = (ColId, Arc<Lut>);

impl Engine<'_, '_> {
    /// The rows of `SUMMARIZE(args)` in the context of `s`, when it groups a model table by columns of
    /// its own and of the tables it is related to; `None`: another path.
    pub(super) fn count_summarized(&mut self, args: &[Option<Expr>], s: &Scope) -> Result<Option<V>, Fail> {
        let [Some(Expr::Name { name, .. }), columns @ ..] = args else {
            return Ok(None);
        };
        if columns.is_empty() || s.env.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) {
            return Ok(None);
        }
        let Some(t) = self.table_id(name) else {
            return Ok(None);
        };
        let mut cols: Vec<Read> = Vec::with_capacity(columns.len());
        for e in columns {
            let c = match (e.as_ref().and_then(|e| self.own_column(e, t)), e) {
                (Some(c), _) => c,
                (None, Some(e)) => match self.related_column(e, t, s) {
                    Some(c) => c,
                    None => return Ok(None),
                },
                (None, None) => return Ok(None),
            };
            // (one column twice is an error of SUMMARIZE)
            if cols.iter().any(|(k, _)| *k == c) {
                return Ok(None);
            }
            match self.group_lut(s.fc, t, c)? {
                Some(l) if !l.numbers_rows() => cols.push((c, l)),
                _ => return Ok(None),
            }
        }
        // (the virtual blank row is no row of a table named: `VALUES` alone lists it)
        // the filters of one code are groups of the scan, the same for every cell
        let (filters, mut base) = self.split_filters(s.fc, t, 0)?;
        let mut keys: Vec<(ColId, Arc<Lut>)> = Vec::new();
        let mut codes: Vec<u32> = Vec::new();
        let mut held: Vec<Vec<Filter>> = Vec::new();
        for (g, set, l, fs) in filters {
            match set.as_slice() {
                [code] => {
                    keys.push((g, l));
                    codes.push(*code);
                    held.push(fs);
                }
                _ => base.extend(fs),
            }
        }
        // (a column a cell holds one value of adds no combination, nor does what a key tells)
        let own: Vec<ColId> = cols
            .iter()
            .filter(|(c, l)| l.col == *c)
            .map(|(c, _)| *c)
            .collect();
        let told = |(c, l): &Read, (g, k): &(ColId, Arc<Lut>), code: u32| {
            g == c || k.col == l.col && code != 0 && k.one_each()
        };
        cols.retain(|r| !keys.iter().zip(&codes).any(|(k, code)| told(r, k, *code)));
        cols.retain(|(c, l)| l.col == *c || !own.contains(&l.col));
        for (c, _) in &cols {
            if !self.own_keys(*c)? {
                return Ok(None);
            }
        }
        // the filters of most values go back to the rows read while the groups are too many
        let per_group = Self::group_bytes(Agg::Distinct, usize::MAX);
        let most = most_groups().min(MAX_ENTRY_BYTES / per_group.max(1));
        while super::fused::product(&keys).is_none_or(|n| n > most) {
            let largest = keys.iter().enumerate().max_by_key(|(_, (_, l))| l.card);
            let Some(i) = largest.map(|(i, _)| i) else {
                return Ok(None);
            };
            keys.remove(i);
            codes.remove(i);
            base.extend(held.remove(i));
        }
        let n = self.rows(t)?;
        let entry = match cols.as_slice() {
            [] => None,
            // the values of one column of the table: shared with its distinct count
            [(c, l)] if l.col == *c => {
                let d = self.col(*c)?;
                self.entry(Agg::Distinct, *c, &d, t, n, s.fc, base, &keys)?
            }
            _ => self.combinations(&cols, (t, n), s.fc, base, &keys)?,
        };
        let Some(entry) = entry else {
            return Ok(None);
        };
        let Some(count) = self.cell_count(&entry, &codes)? else {
            return Ok(None);
        };
        hit();
        Ok(Some(if count > 0 { V::Num(count as f64) } else { V::Blank }))
    }

    /// The rows of `VALUES(T[c])` or `DISTINCT(T[c])` in the context of `s`, for a table with a virtual blank
    /// row (any other is a distinct count, [`Engine::direct_agg`]): the distinct count the cells
    /// share, and that row where it is visible and its blank is not a value already. `None`: another path.
    pub(in crate::preview::general) fn count_values(
        &mut self,
        e: &Expr,
        s: &Scope,
    ) -> Result<Option<V>, Fail> {
        let Expr::Call { name, args, .. } = e else {
            return Ok(None);
        };
        let values = name.eq_ignore_ascii_case("VALUES");
        let [Some(column @ Expr::Column { .. })] = args.as_slice() else {
            return Ok(None);
        };
        if self.store.is_none() || !(values || name.eq_ignore_ascii_case("DISTINCT")) {
            return Ok(None);
        }
        let Ok(c) = self.col_arg(column, &[], "VALUES") else {
            return Ok(None);
        };
        let t = self.col_table(c)?;
        if !self.has_blank_row(t)? || self.tabs.iter().any(|x| x.hidden_blank) || !self.own_keys(c)? {
            return Ok(None);
        }
        let count = self.aggregate(Agg::Distinct, c, s.fc)?;
        if !values || !self.blank_row_visible(s.fc, t)? {
            return Ok(Some(count));
        }
        let number = |v: &V| match v {
            V::Num(n) => Some(*n),
            V::Blank => Some(0.0),
            _ => None,
        };
        let own = self.aggregate(Agg::DistinctNoBlank, c, s.fc)?;
        let (Some(all), Some(own)) = (number(&count), number(&own)) else {
            return Ok(None);
        };
        hit();
        Ok(Some(V::Num(if all > own { all } else { all + 1.0 })))
    }

    /// Whether `t` has a virtual blank row that the filters of `fc` leave.
    fn blank_row_visible(&mut self, fc: &FCtx, t: TabId) -> Result<bool, Fail> {
        if !self.has_blank_row(t)? {
            return Ok(false);
        }
        // (a cell of the table's own column, told without a list of its codes)
        let kept = |f: &Filter| f.table == t && matches!(f.kind, FKind::Code(x) if x != 0);
        if fc.filters.iter().any(kept) {
            return Ok(false);
        }
        Ok(self.pred(fc, t)?.is_none_or(|p| p.blank))
    }

    /// The column `e` of a table that `t` is related to, each of its rows with one of it at most.
    fn related_column(&mut self, e: &Expr, t: TabId, s: &Scope) -> Option<ColId> {
        let Expr::Column {
            table: Some(table),
            name,
            variation: None,
            ..
        } = e
        else {
            return None;
        };
        // (SUMMARIZE follows the relationships of the model, a filter those of the context)
        if !s.fc.rels.is_empty() || self.measure_def(Some(table), name).is_some() {
            return None;
        }
        let c = self.col_id(table, name)?;
        let of = self.col_table(c).ok()?;
        self.expanded(t).iter().any(|(x, _)| *x == of).then_some(c)
    }

    /// The combinations counted for the cell whose filters have `codes`.
    fn cell_count(&mut self, entry: &Entry, codes: &[u32]) -> Result<Option<u64>, Fail> {
        let at = match &entry.by {
            None => entry.group(codes),
            Some(by) => {
                let mut own = vec![0u32; entry.columns()];
                let mut w = super::numbered::Work::default();
                self.tick(by.groups())?;
                (0..by.groups()).find(|g| {
                    by.codes(*g, &mut w, &mut own);
                    own == codes
                })
            }
        };
        self.tick(1)?;
        Ok(match at {
            Some(g) => counted(entry, g),
            None => Some(0),
        })
    }

    /// How many combinations of `cols` the rows of `t` hold under `base`, whose filters all reach them. `None`: as
    /// [`Engine::combinations`].
    pub(in crate::preview::general) fn combinations_alone(
        &mut self,
        cols: &[Read],
        t: TabId,
        base: &FCtx,
    ) -> Result<Option<u64>, Fail> {
        let n = self.rows(t)?;
        let made = self.combinations(cols, (t, n), base, base.filters.clone(), &[])?;
        Ok(made.and_then(|e| counted(&e, 0)))
    }

    /// The combinations of `cols` the rows of `t` (`n` of them) hold in each group of `keys`: a bitmap of
    /// them per group, or their number alone. `None`: they do not fit in 64 bits, or in memory.
    pub(super) fn combinations(
        &mut self,
        cols: &[Read],
        (t, n): (TabId, usize),
        fc: &FCtx,
        base: Vec<Filter>,
        keys: &[(ColId, Arc<Lut>)],
    ) -> Result<Option<Arc<Entry>>, Fail> {
        let Some(first) = cols.first().map(|(_, l)| l.col) else {
            return Ok(None);
        };
        let groups = super::fused::product(keys).unwrap_or(usize::MAX);
        let made = super::fused::product(cols).filter(|n| *n <= most_groups());
        let bytes = made.map_or(usize::MAX, |n| {
            groups.saturating_mul(n.div_ceil(64)).saturating_mul(8)
        });
        // (few places for every combination: a count of the rows of each, which reads runs whole)
        let few = made.is_some_and(|m| m.saturating_mul(groups) <= bound(FEW_PLACES, 0));
        let marked = !few && bytes <= bitmap_bytes(n);
        let cards: Vec<usize> = keys.iter().chain(cols).map(|(_, l)| l.card).collect();
        if !marked && !few && !scan::combinations_fit(&cards) {
            return Ok(None);
        }
        let mut fps = Vec::with_capacity(base.len());
        for f in &base {
            fps.push(self.filter_fp(f)?);
        }
        fps.sort_unstable();
        let mut terms = vec![(COMBINATIONS, marked, cols.iter().map(|(c, _)| *c).collect())];
        if !marked {
            // (counts of finer groups do not add up to those of coarser ones)
            terms.push((COMBINATIONS, marked, keys.iter().map(|(g, _)| *g).collect()));
        }
        let key = EntryKey {
            agg: Agg::Distinct,
            col: first,
            groups: keys.iter().map(|(g, _)| *g).collect(),
            base: fps,
            rels: rel_key(fc),
            wanted: self.wanted_fps(keys),
            terms,
        };
        let traced = self.tracing();
        if traced {
            let read: Vec<ColId> = cols.iter().map(|(c, _)| *c).collect();
            let by: Vec<ColId> = keys.iter().map(|(g, _)| *g).collect();
            self.trace_begin(trace::Kind::Aggregate(Agg::Distinct), t, &read, &by, &base);
        }
        let base_fc = FCtx {
            filters: base,
            rels: fc.rels.clone(),
            applied: fc.applied.clone(),
            memo: Default::default(),
            untold: Vec::new(),
            back: None,
            visual: false,
        };
        let r = self.cached_entry(key, keys, |eng, _| {
            let p = eng.pred(&base_fc, t)?.unwrap_or_else(|| PredSet::all(n));
            match few {
                true => eng.combinations_counted(cols, n, p, keys),
                false => eng.combinations_scan(cols, n, &p, keys, marked),
            }
        });
        if traced {
            let returned = matches!(r, Ok(Some(_))).then_some(groups);
            self.trace_end(returned.is_some(), returned);
        }
        r
    }

    /// The combinations with rows, from the rows of every one the columns could make.
    fn combinations_counted(
        &mut self,
        cols: &[Read],
        n: usize,
        p: PredSet,
        keys: &[(ColId, Arc<Lut>)],
    ) -> Result<Option<Entry>, Fail> {
        let all: Vec<(ColId, Arc<Lut>)> = keys.iter().chain(cols).cloned().collect();
        let Some(any) = cols.first().map(|(_, l)| l.col) else {
            return Ok(None);
        };
        let d = self.col(any)?;
        let Some(Acc::Rows(rows)) = self
            .scan_entry(Agg::CountRows, any, &d, n, p, &all)?
            .map(|e| e.acc)
        else {
            return Ok(None);
        };
        let each = super::fused::product(cols).unwrap_or(1).max(1);
        let held = |rows: &[u64]| rows.iter().filter(|r| **r > 0).count() as u64;
        Ok(Some(Entry {
            cards: keys.iter().map(|(_, l)| l.card).collect(),
            by: None,
            acc: Acc::Rows(rows.chunks(each).map(held).collect()),
        }))
    }

    fn combinations_scan(
        &mut self,
        cols: &[Read],
        n: usize,
        p: &PredSet,
        keys: &[(ColId, Arc<Lut>)],
        marked: bool,
    ) -> Result<Option<Entry>, Fail> {
        let mut datas = Vec::with_capacity(keys.len().saturating_add(cols.len()));
        for (_, l) in keys.iter().chain(cols) {
            datas.push(self.col(l.col)?);
        }
        let parts = keys.iter().chain(cols).zip(&datas).map(|((_, l), d)| l.part(d));
        let mut by: Vec<scan::KeyPart<'_>> = parts.collect();
        let values = by.split_off(keys.len());
        let (Some(key), sel) = (scan::Key::new(by.clone()), p.selection()) else {
            return Ok(None);
        };
        let groups = key.groups();
        let all = marked.then(|| scan::Key::new(values.clone())).flatten();
        let bytes = match &all {
            Some(all) => scan::distinct_bits_bytes(&sel, groups, all.groups()),
            None => scan::combination_counts_bytes(n, groups),
        };
        let what = || format!("the combinations of {} columns ({groups} groups)", values.len());
        let Some(_states) = self.room_for(&what, bytes) else {
            return Ok(None);
        };
        self.tick_scan(n)?;
        self.trace_scanned(n);
        let acc = match &all {
            Some(all) => scan::combination_bits(&sel, &key, all).map(Acc::Distinct),
            None => scan::combination_counts(&sel, &by, &values).map(Acc::Rows),
        };
        let acc = acc.ok_or_else(|| Fail::Unsupported("a storage scan failed".into()))?;
        Ok(Some(Entry {
            cards: keys.iter().map(|(_, l)| l.card).collect(),
            by: None,
            acc,
        }))
    }
}

/// The combinations of group `g`; `None`: the entry does not count any.
pub(super) fn counted(entry: &Entry, g: usize) -> Option<u64> {
    match &entry.acc {
        Acc::Distinct(s) => Some(s.count(g).0),
        Acc::Sparse(s) => Some(s.count(g).0),
        Acc::Rows(n) => Some(n.get(g).copied().unwrap_or(0)),
        Acc::Value(V::Num(n)) => Some(*n as u64),
        Acc::Value(V::Blank) => Some(0),
        _ => None,
    }
}

/// One more count of combinations, for one cell or for every cell of a grouping.
pub(super) fn hit() {
    #[cfg(test)]
    COMBINED.with(|c| c.set(c.get().saturating_add(1)));
}

#[cfg(test)]
thread_local! {
    static COMBINED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Tests force the way of the rows' own combinations (0).
    static BITMAPS: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(in crate::preview::general) fn set_bitmap_bytes(bytes: Option<usize>) {
    BITMAPS.with(|b| b.set(bytes));
}

/// Counts given so in this thread.
#[cfg(test)]
pub(in crate::preview::general) fn combined_counts() -> usize {
    COMBINED.with(std::cell::Cell::get)
}
