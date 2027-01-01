//! The window functions, joins and `GROUPBY` of the judge of the tests, row by row
//! (`preview_eval_judge.rs`).
//!
//! Role: evaluate dax-expression row (in tests)

use super::super::super::store::Key;
use super::super::Bind;
use super::super::Env;
use super::super::FCtx;
use super::super::FKind;
use super::super::Filter;
use super::super::RowB;
use super::super::lineage_at;
use super::super::need;
use super::super::subset;
use super::super::tables::sort_cmp;
use super::super::tuples::Tuples;
use super::*;
use bicraft_locale::collation::TextOrder;
use bicraft_vertipaq::system::TextStorage;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::collections::HashSet;

/// Most rows a natural join builds.
pub(in crate::preview::general) const MAX_JOIN_ROWS: usize = 2_000_000;

/// Which columns identify the current row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::preview::general) enum KeysOf {
    /// The relation's columns (`OFFSET`, a relative `WINDOW`).
    Relation,
    /// The `ORDERBY`/`PARTITIONBY` columns (`RANK`, `ROWNUMBER`).
    Clauses,
    /// The `PARTITIONBY` columns (`INDEX`, an absolute `WINDOW`).
    Partition,
}

/// Widest relation whose pairs of columns are tried as tie-breakers.
pub(in crate::preview::general) const MAX_PAIR_SEARCH: usize = 16;

/// Order of two values of an `ORDERBY` key.
pub(in crate::preview::general) fn order_cmp(
    lang: TextOrder,
    a: &V,
    b: &V,
    desc: bool,
    blanks: Blanks,
) -> Ordering {
    match (a.is_blank(), b.is_blank()) {
        (true, true) => Ordering::Equal,
        (false, false) => {
            let o = sort_cmp(lang, a, b);
            if desc { o.reverse() } else { o }
        }
        (blank_a, _) => {
            let other = if blank_a { b } else { a };
            let blank_first = match blanks {
                Blanks::First => true,
                Blanks::Last => false,
                Blanks::Default => {
                    // ascending: a blank number sits between the negative numbers and zero, a
                    // blank text (or boolean) before every value
                    let before = match other {
                        V::Num(x) | V::Date(x) => *x >= 0.0,
                        V::Cur(n) | V::Whole(n) => *n >= 0,
                        V::Large(n) => **n >= 0,
                        _ => true,
                    };
                    before != desc
                }
            };
            match (blank_a, blank_first) {
                (true, true) | (false, false) => Ordering::Less,
                _ => Ordering::Greater,
            }
        }
    }
}

/// A relation sorted into partitions, for one row.
pub(in crate::preview::general) struct Sorted {
    pub(in crate::preview::general) tab: Tab,
    /// Partitions, each its rows (positions in `tab`) in order.
    pub(in crate::preview::general) parts: Vec<Vec<usize>>,
    /// Per row: its partition and its position there.
    pub(in crate::preview::general) at: Vec<(usize, usize)>,
    /// The rank keys (`ORDERBY` values only, without tie-breakers), column by column.
    pub(in crate::preview::general) order: Vec<Vec<V>>,
    pub(in crate::preview::general) dirs: Vec<(bool, Blanks)>,
    /// The order of texts among them.
    pub(in crate::preview::general) lang: TextOrder,
    /// The rows that are current rows.
    pub(in crate::preview::general) current: Vec<usize>,
}

/// The clauses of a window function, their values in each row of its relation.
pub(in crate::preview::general) struct Written {
    pub(in crate::preview::general) part: Vec<ClauseCol>,
    /// None: the relation's columns, in turn.
    pub(in crate::preview::general) order: Vec<ClauseCol>,
    pub(in crate::preview::general) dirs: Vec<(bool, Blanks)>,
    pub(in crate::preview::general) matchby: Vec<ClauseCol>,
    pub(in crate::preview::general) blanks: Blanks,
}

/// The rows, of `n`, that have the values `bound` says in each column.
pub(in crate::preview::general) fn current_of(
    n: usize,
    bound: &[(impl std::borrow::Borrow<Vec<V>>, Outer)],
    text_keys: &TextStorage,
) -> Vec<usize> {
    let holds = |r: &usize| {
        bound.iter().all(|(v, o)| {
            let k = v.borrow().get(*r).and_then(|v| v.stored_key(text_keys));
            match o {
                Ok(x) => k == *x,
                Err(set) => set.contains(&k),
            }
        })
    };
    (0..n).filter(holds).collect()
}

/// The rank (`Some(true)`: dense) or the number of the rows `current` of `w`; blank where they disagree, on a total row.
pub(in crate::preview::general) fn placed_at(w: &Sorted, current: &[usize], rank: Option<bool>) -> V {
    let mut found: Option<usize> = None;
    for r in current {
        let Some((p, pos)) = w.at.get(*r).copied() else {
            continue;
        };
        let v = match rank {
            Some(dense) => {
                let Some(rows) = w.parts.get(p) else { continue };
                rank_at(w, rows, pos, dense)
            }
            None => pos.saturating_add(1),
        };
        match found {
            None => found = Some(v),
            Some(x) if x != v => return V::Blank,
            Some(_) => {}
        }
    }
    found.map_or(V::Blank, |x| V::Num(x as f64))
}

/// A row's values as keys (blank: `None`).
pub(in crate::preview::general) type RowKey = Vec<Option<Key>>;

/// The outer value of a key column (as a key), or the values it may take when it is free.
pub(in crate::preview::general) type Outer = Result<Option<Key>, HashSet<Option<Key>>>;

/// The columns that tell a current row, with their values in each row.
pub(in crate::preview::general) type Tellers = Vec<(ColId, Vec<V>)>;

/// A join side: its columns, its rows, and the columns its rows reach (with their values).
pub(in crate::preview::general) type Side = (Vec<TCol>, Tuples, Vec<(ColId, Vec<V>)>);

/// Values of a clause column for each row, with the column's lineage when it is one.
pub(in crate::preview::general) struct ClauseCol {
    pub(in crate::preview::general) vals: Vec<V>,
    pub(in crate::preview::general) lin: Option<ColId>,
}

pub(in crate::preview::general) fn reached(of: &[(ColId, Vec<V>)]) -> Vec<ColId> {
    of.iter().map(|(c, _)| *c).collect()
}

/// A side of a join, borrowed.
pub(in crate::preview::general) type SideOf<'s> = (&'s [TCol], &'s [Vec<V>], &'s [(ColId, Vec<V>)]);

/// The value of column `c` in one row context, when it has that column.
pub(in crate::preview::general) fn outer_in(eng: &mut Engine<'_, '_>, b: &RowB, c: ColId) -> Option<V> {
    match b {
        RowB::Row { table, row } => {
            if eng.col_table(c).ok()? != *table {
                return None;
            }
            let d = eng.col(c).ok()?;
            let code = d.codes.get(*row as usize).unwrap_or(0);
            Some(V::of_code(&d.values, code))
        }
        RowB::Tuple { cols, vals } => lineage_at(cols, c).map(|i| vals.get(i).cloned().unwrap_or(V::Blank)),
    }
}

pub(in crate::preview::general) fn internal_error<T>() -> Result<T, Fail> {
    dax_error("internal error in the window functions")
}

/// The partitions of the current rows, each once.
pub(in crate::preview::general) fn current_parts(w: &Sorted) -> Vec<usize> {
    let mut seen = HashSet::new();
    w.current
        .iter()
        .filter_map(|r| w.at.get(*r).map(|(p, _)| *p))
        .filter(|p| seen.insert(*p))
        .collect()
}

/// The rows `picked` of `tab`, each once, in the order first picked.
pub(in crate::preview::general) fn union_rows(tab: &Tab, picked: Vec<usize>) -> Tab {
    let mut seen = HashSet::new();
    let picked: Vec<usize> = picked.into_iter().filter(|r| seen.insert(*r)).collect();
    subset(tab, &picked)
}

/// `RANK` of the row at `pos` of the sorted partition `rows`: one more than the rows (`SKIP`) or
/// the distinct order keys (`DENSE`) ordered strictly before it.
pub(in crate::preview::general) fn rank_at(w: &Sorted, rows: &[usize], pos: usize, dense: bool) -> usize {
    let same = |a: usize, b: usize| -> bool {
        w.order
            .iter()
            .zip(&w.dirs)
            .all(|(o, (desc, bl))| match (o.get(a), o.get(b)) {
                (Some(x), Some(y)) => order_cmp(w.lang, x, y, *desc, *bl) == Ordering::Equal,
                _ => true,
            })
    };
    let mut rank = 1usize;
    let mut dense_rank = 1usize;
    for i in 1..=pos {
        let (Some(prev), Some(cur)) = (rows.get(i.saturating_sub(1)), rows.get(i)) else {
            break;
        };
        if !same(*prev, *cur) {
            rank = i.saturating_add(1);
            dense_rank = dense_rank.saturating_add(1);
        }
    }
    if dense { dense_rank } else { rank }
}

impl Sorted {
    /// The row at position `i` of partition `p`.
    pub(in crate::preview::general) fn row(&self, p: usize, i: usize) -> Option<usize> {
        self.parts.get(p)?.get(i).copied()
    }

    /// How many rows the partition `p` has.
    pub(in crate::preview::general) fn len(&self, p: usize) -> usize {
        self.parts.get(p).map_or(0, Vec::len)
    }
}

impl Engine<'_, '_> {
    /// The model column `T[c]` names (not a measure).
    pub(in crate::preview::general) fn model_col(&mut self, e: &Expr) -> Option<ColId> {
        match e {
            Expr::Column {
                table: Some(t),
                name,
                variation: None,
                ..
            } => self.col_id(t, name),
            _ => None,
        }
    }

    /// The values of `e` for each row of `tab` (columns `cols`): a column of the
    /// relation (by lineage, or by name for `[c]`), a column of a table the rows reach through
    /// many-to-one relationships, or any expression in the row context of each row.
    pub(in crate::preview::general) fn clause_col(
        &mut self,
        e: &Expr,
        tab: &Tab,
        cols: &[TCol],
        s: &Scope,
    ) -> Result<ClauseCol, Fail> {
        if let Expr::Column {
            table,
            name,
            variation: None,
            ..
        } = e
        {
            match table {
                None => {
                    if let Some(pos) = cols
                        .iter()
                        .position(|c| self.tcol_name(c).eq_ignore_ascii_case(name))
                    {
                        let lin = cols.get(pos).and_then(|c| c.lin);
                        return Ok(ClauseCol {
                            vals: self.tab_column(tab, pos)?,
                            lin,
                        });
                    }
                }
                Some(t) => {
                    if let Some(c) = self.col_id(t, name) {
                        if let Some(pos) = lineage_at(cols, c) {
                            return Ok(ClauseCol {
                                vals: self.tab_column(tab, pos)?,
                                lin: Some(c),
                            });
                        }
                        let vals = self.each_with(tab, s, |eng, inner| {
                            let own = inner.rc.last().into_iter().find_map(|b| outer_in(eng, b, c));
                            match own {
                                Some(v) => Ok(v),
                                None => eng.related_value(c, inner.rc, inner.fc, true),
                            }
                        })?;
                        return Ok(ClauseCol { vals, lin: Some(c) });
                    }
                }
            }
        }
        let vals = self.each(tab, e, s)?;
        Ok(ClauseCol { vals, lin: None })
    }

    /// The outer value of column `c`: the innermost row context's, else its one value in the
    /// filter context; `Err(values)`: free, with the values the filter context leaves.
    pub(in crate::preview::general) fn outer_value(
        &mut self,
        c: ColId,
        keys: &TextStorage,
        s: &Scope,
    ) -> Result<Outer, Fail> {
        for b in s.rc.iter().rev() {
            if let Some(v) = outer_in(self, b, c) {
                return Ok(Ok(v.stored_key(keys)));
            }
        }
        if let Some(code) = self.own_code(c, s.fc)? {
            return Ok(Ok(self.value_of_code(c, code)?.stored_key(keys)));
        }
        let codes = self.values_codes(s.fc, c, true)?;
        let mut vals = Vec::with_capacity(codes.len());
        for code in &codes {
            vals.push(self.value_of_code(c, *code)?);
        }
        match vals.as_slice() {
            [one] => Ok(Ok(one.stored_key(keys))),
            _ => Ok(Err(vals.iter().map(|v| v.stored_key(keys)).collect())),
        }
    }

    /// The one value that the filters of `fc` on column `c` alone leave of it: that of the cell of a visual, though
    /// the filter of another table hides its rows (Power BI Desktop 2.161.851.0, 2026-12-29, G1007).
    pub(in crate::preview::general) fn own_code(&mut self, c: ColId, fc: &FCtx) -> Result<Option<u32>, Fail> {
        let own = |f: &&Filter| f.cols.as_slice() == [c];
        let mut on = fc.filters.iter().filter(own);
        match (on.next(), on.next()) {
            (None, _) => return Ok(None),
            (
                Some(Filter {
                    kind: FKind::Code(x), ..
                }),
                None,
            ) => return Ok(Some(*x)),
            _ => {}
        }
        let mut alone = fc.child();
        alone.filters.retain(|f| own(&f));
        Ok(match self.values_codes(&alone, c, true)?.as_slice() {
            [one] => Some(*one),
            _ => None,
        })
    }

    /// The relation of the window function `f`, `ALLSELECTED` of its columns when it names none ([`goes_back`]).
    pub(in crate::preview::general) fn relation(
        &mut self,
        f: &str,
        c: &Clauses,
        s: &Scope,
    ) -> Result<Tab, Fail> {
        match c.relation {
            Some(e) => self.table(e, s),
            None => {
                if c.order.is_empty() {
                    return dax_error(format!("{f}() needs a relation or an ORDERBY clause"));
                }
                let mut cols = Vec::new();
                for e in c.order.iter().map(|k| k.expr).chain(c.partition.iter().copied()) {
                    let Some(col) = self.model_col(e) else {
                        return dax_error(format!(
                            "{f}() without a relation needs ORDERBY and PARTITIONBY columns of one table"
                        ));
                    };
                    if !cols.contains(&col) {
                        cols.push(col);
                    }
                }
                let t = match cols.first() {
                    Some(first) => self.col_table(*first)?,
                    None => return internal_error(),
                };
                for col in &cols {
                    if self.col_table(*col)? != t {
                        return dax_error(format!(
                            "{f}() without a relation needs ORDERBY and PARTITIONBY columns of one table"
                        ));
                    }
                }
                self.allselected_cols(&cols, s.fc)
            }
        }
    }

    /// Evaluates the relation and clauses of a window function, sorts its partitions and finds
    /// the current rows. `total`: tie-break the order (every function but `RANK`).
    pub(in crate::preview::general) fn sorted(
        &mut self,
        f: &str,
        c: &Clauses,
        keys_of: KeysOf,
        total: bool,
        s: &Scope,
    ) -> Result<Sorted, Fail> {
        let tab = self.relation(f, c, s)?;
        self.sorted_of(f, tab, c, keys_of, total, s)
    }

    /// [`Engine::sorted`] of the relation `tab`.
    pub(in crate::preview::general) fn sorted_of(
        &mut self,
        f: &str,
        tab: Tab,
        c: &Clauses,
        keys_of: KeysOf,
        total: bool,
        s: &Scope,
    ) -> Result<Sorted, Fail> {
        let cols = self.tab_cols(&tab);
        // clause values
        let mut part = Vec::with_capacity(c.partition.len());
        for e in &c.partition {
            part.push(self.clause_col(e, &tab, &cols, s)?);
        }
        let mut order = Vec::new();
        let mut dirs = Vec::new();
        for k in &c.order {
            order.push(self.clause_col(k.expr, &tab, &cols, s)?);
            dirs.push((k.desc, k.blanks.unwrap_or(c.blanks)));
        }
        let mut matchby = Vec::with_capacity(c.matchby.len());
        for e in &c.matchby {
            let m = self.clause_col(e, &tab, &cols, s)?;
            // (one that a function of tables made does not tell a row: G986)
            if m.lin.is_none() {
                return dax_error(format!("{f}() MATCHBY takes columns of the model"));
            }
            matchby.push(m);
        }
        let given = Written {
            part,
            order,
            dirs,
            matchby,
            blanks: c.blanks,
        };
        let (mut w, keys) = self.in_partitions(f, tab, given, keys_of, total)?;
        let text_keys = self.text_keys();
        let mut bound: Vec<(Vec<V>, Outer)> = Vec::with_capacity(keys.len());
        for (c, v) in keys {
            bound.push((v, self.outer_value(c, &text_keys, s)?));
        }
        let n = w.at.len();
        self.tick(n.saturating_mul(bound.len().max(1)))?;
        w.current = current_of(n, &bound, &text_keys);
        Ok(w)
    }

    /// The rows of the relation `tab` sorted into partitions by the clauses `given`, its current rows not told; and the
    /// columns that tell a current row, with their values.
    pub(in crate::preview::general) fn in_partitions(
        &mut self,
        f: &str,
        tab: Tab,
        given: Written,
        keys_of: KeysOf,
        total: bool,
    ) -> Result<(Sorted, Tellers), Fail> {
        let Written {
            part,
            mut order,
            mut dirs,
            matchby,
            blanks,
        } = given;
        let cols = self.tab_cols(&tab);
        if keys_of == KeysOf::Clauses && !cols.iter().any(|c| c.lin.is_some()) {
            return dax_error(no_current_row(f));
        }
        let vals = self.tab_values(&tab)?;
        let n = vals.len();
        self.tick(n)?;
        // rows are told apart as the engine identifies stored values, as `DISTINCT` does
        let text_keys = self.text_keys();
        let key_of = |v: &V| v.stored_key(&text_keys);
        if order.is_empty() {
            let in_part: Vec<Option<ColId>> = part.iter().map(|p| p.lin).collect();
            for (pos, col) in cols.iter().enumerate() {
                if col.lin.is_some() && in_part.contains(&col.lin) {
                    continue;
                }
                order.push(ClauseCol {
                    vals: self.tab_column(&tab, pos)?,
                    lin: col.lin,
                });
                dirs.push((false, blanks));
            }
        }
        // partitions, in order of first appearance
        let mut part_ix: HashMap<Vec<Option<Key>>, usize> = HashMap::new();
        let mut parts: Vec<Vec<usize>> = Vec::new();
        let mut part_of = Vec::with_capacity(n);
        for r in 0..n {
            let k: Vec<Option<Key>> = part.iter().map(|p| p.vals.get(r).and_then(key_of)).collect();
            let next = parts.len();
            let ix = *part_ix.entry(k).or_insert(next);
            if ix == next {
                parts.push(Vec::new());
            }
            if let Some(p) = parts.get_mut(ix) {
                p.push(r);
            }
            part_of.push(ix);
        }
        // (`MATCHBY` and `PARTITIONBY` tell the rows apart, whatever the order does: the engine refuses a relation where
        // they do not, `MATCHBY/max` of `crates/dax/tests/oracle/signatures.json`)
        if !matchby.is_empty() {
            self.tick(n.saturating_mul(matchby.len()))?;
            let mut seen: HashSet<(usize, RowKey)> = HashSet::new();
            let alone = (0..n).all(|r| {
                let of: Vec<Option<Key>> = matchby.iter().map(|m| m.vals.get(r).and_then(key_of)).collect();
                seen.insert((part_of.get(r).copied().unwrap_or(0), of))
            });
            if !alone {
                return dax_error(format!(
                    "{f}() MATCHBY columns do not identify the rows of the relation: add those that tell them apart"
                ));
            }
        }
        // tie-breakers: MATCHBY, else the fewest relation columns that tell the rows apart
        let mut tie: Vec<Vec<V>> = Vec::new();
        if total {
            let order_keys = |r: usize| -> Vec<Option<Key>> {
                order.iter().map(|o| o.vals.get(r).and_then(key_of)).collect()
            };
            let unique = |extra: &[&Vec<V>]| -> bool {
                let mut seen: HashSet<(usize, RowKey, RowKey)> = HashSet::new();
                (0..n).all(|r| {
                    let x: Vec<Option<Key>> = extra.iter().map(|v| v.get(r).and_then(key_of)).collect();
                    seen.insert((part_of.get(r).copied().unwrap_or(0), order_keys(r), x))
                })
            };
            self.tick(n.saturating_mul(order.len().saturating_add(1)))?;
            if !matchby.is_empty() {
                if !unique(&[]) {
                    tie = matchby.iter().map(|m| m.vals.clone()).collect();
                }
            } else if !unique(&[]) {
                let columns: Vec<Vec<V>> = (0..cols.len())
                    .map(|pos| {
                        vals.iter()
                            .map(|r| r.get(pos).cloned().unwrap_or(V::Blank))
                            .collect()
                    })
                    .collect();
                let mut found: Option<Vec<usize>> = None;
                for (i, col) in columns.iter().enumerate() {
                    self.tick(n)?;
                    if unique(&[col]) {
                        found = Some(vec![i]);
                        break;
                    }
                }
                if found.is_none() && columns.len() <= MAX_PAIR_SEARCH {
                    'pairs: for (i, a) in columns.iter().enumerate() {
                        for (j, b) in columns.iter().enumerate().skip(i.saturating_add(1)) {
                            self.tick(n)?;
                            if unique(&[a, b]) {
                                found = Some(vec![i, j]);
                                break 'pairs;
                            }
                        }
                    }
                }
                if found.is_none() {
                    let all: Vec<&Vec<V>> = columns.iter().collect();
                    if unique(&all) {
                        found = Some((0..columns.len()).collect());
                    }
                }
                let Some(found) = found else {
                    return dax_error(format!(
                        "{f}() cannot tell the rows of its relation apart: add MATCHBY or ORDERBY columns"
                    ));
                };
                tie = found.iter().filter_map(|i| columns.get(*i).cloned()).collect();
            }
        }
        // sort each partition
        let lang = self.lang;
        let cmp = |a: &usize, b: &usize| -> Ordering {
            for (o, (desc, bl)) in order.iter().zip(&dirs) {
                let (Some(x), Some(y)) = (o.vals.get(*a), o.vals.get(*b)) else {
                    continue;
                };
                let r = order_cmp(lang, x, y, *desc, *bl);
                if r != Ordering::Equal {
                    return r;
                }
            }
            for t in &tie {
                let (Some(x), Some(y)) = (t.get(*a), t.get(*b)) else {
                    continue;
                };
                let r = order_cmp(lang, x, y, false, Blanks::Default);
                if r != Ordering::Equal {
                    return r;
                }
            }
            Ordering::Equal
        };
        self.tick(n.saturating_mul(dirs.len().saturating_add(tie.len()).max(1)))?;
        for p in &mut parts {
            p.sort_by(cmp);
        }
        let mut at = vec![(0usize, 0usize); n];
        for (pi, p) in parts.iter().enumerate() {
            for (pos, r) in p.iter().enumerate() {
                if let Some(slot) = at.get_mut(*r) {
                    *slot = (pi, pos);
                }
            }
        }
        // the key columns of the current row, with their values on each row
        let mut keys: Vec<(ColId, Vec<V>)> = Vec::new();
        let push_key = |keys: &mut Vec<(ColId, Vec<V>)>, c: ColId, v: &Vec<V>| {
            if !keys.iter().any(|(k, _)| *k == c) {
                keys.push((c, v.clone()));
            }
        };
        let relation_keys = |keys: &mut Vec<(ColId, Vec<V>)>| {
            for (pos, col) in cols.iter().enumerate() {
                if let Some(c) = col.lin
                    && !keys.iter().any(|(k, _)| *k == c)
                {
                    keys.push((
                        c,
                        vals.iter()
                            .map(|r| r.get(pos).cloned().unwrap_or(V::Blank))
                            .collect(),
                    ));
                }
            }
        };
        if !matchby.is_empty() && keys_of != KeysOf::Partition {
            for m in matchby.iter().chain(&part) {
                if let Some(c) = m.lin {
                    push_key(&mut keys, c, &m.vals);
                }
            }
        } else {
            match keys_of {
                KeysOf::Relation => {
                    relation_keys(&mut keys);
                    if keys.is_empty() {
                        return dax_error(no_current_row(f));
                    }
                }
                KeysOf::Clauses => {
                    for p in &part {
                        if let Some(c) = p.lin {
                            push_key(&mut keys, c, &p.vals);
                        }
                    }
                    if order.iter().all(|o| o.lin.is_some()) {
                        for o in &order {
                            if let Some(c) = o.lin {
                                push_key(&mut keys, c, &o.vals);
                            }
                        }
                        // the tie-breakers ROWNUMBER appended identify the row too
                        for (pos, col) in cols.iter().enumerate() {
                            if let Some(c) = col.lin {
                                let v: Vec<V> = vals
                                    .iter()
                                    .map(|r| r.get(pos).cloned().unwrap_or(V::Blank))
                                    .collect();
                                if tie.contains(&v) {
                                    push_key(&mut keys, c, &v);
                                }
                            }
                        }
                    } else {
                        relation_keys(&mut keys);
                    }
                }
                KeysOf::Partition => {
                    for p in &part {
                        if let Some(c) = p.lin {
                            push_key(&mut keys, c, &p.vals);
                        }
                    }
                }
            }
        }
        let made = Sorted {
            lang,
            tab,
            parts,
            at,
            order: order.into_iter().map(|o| o.vals).collect(),
            dirs,
            current: Vec::new(),
        };
        Ok((made, keys))
    }

    pub(in crate::preview::general) fn window_table(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Tab, Fail> {
        match up {
            "OFFSET" => {
                let delta = shift_arg(&self.scalar(need(args, 0, up)?, s)?)?;
                let c = self.clauses(args, 1, up, s, false)?;
                let w = self.sorted(up, &c, KeysOf::Relation, true, s)?;
                let mut picked = Vec::new();
                if let Some(d) = delta {
                    for r in &w.current {
                        let Some((p, pos)) = w.at.get(*r).copied() else {
                            continue;
                        };
                        if let Some(t) = shifted(pos, d).and_then(|t| w.row(p, t)) {
                            picked.push(t);
                        }
                    }
                }
                Ok(union_rows(&w.tab, picked))
            }
            "INDEX" => {
                let position = shift_arg(&self.scalar(need(args, 0, up)?, s)?)?;
                let c = self.clauses(args, 1, up, s, false)?;
                let w = self.sorted(up, &c, KeysOf::Partition, true, s)?;
                let mut picked = Vec::new();
                if let Some(k) = position.filter(|k| *k != 0) {
                    for p in current_parts(&w) {
                        if let Some(t) = absolute(k, w.len(p)).and_then(|t| w.row(p, t)) {
                            picked.push(t);
                        }
                    }
                }
                Ok(union_rows(&w.tab, picked))
            }
            "WINDOW" => self.window(args, s),
            "CURRENTGROUP" => match s.env.iter().rev().find(|(n, _)| n == CURRENT_GROUP) {
                Some((_, Bind::T(t))) => Ok(t.clone()),
                _ => dax_error("CURRENTGROUP() can only be used in an expression of GROUPBY"),
            },
            "GROUPBY" => self.groupby(args, s),
            _ => self.natural_join(up, args, s),
        }
    }

    /// `WINDOW(from [, ABS|REL], to [, ABS|REL], …)`.
    pub(in crate::preview::general) fn window(
        &mut self,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Tab, Fail> {
        let f = "WINDOW";
        let mut i = 0usize;
        let bound = |eng: &mut Self, i: &mut usize| -> Result<(Option<i128>, bool), Fail> {
            let v = eng.scalar(need(args, *i, f)?, s)?;
            let abs = eng.window_bound(args, i, s);
            Ok((shift_arg(&v)?, abs))
        };
        let (from, from_abs) = bound(self, &mut i)?;
        let (to, to_abs) = bound(self, &mut i)?;
        let c = self.clauses(args, i, f, s, false)?;
        let keys_of = if from_abs && to_abs {
            KeysOf::Partition
        } else {
            KeysOf::Relation
        };
        let (from, to) = (from.unwrap_or(0), to.unwrap_or(0));
        let w = self.sorted(f, &c, keys_of, true, s)?;
        // (partition, current position) pairs: one per partition when both bounds are absolute
        let starts: Vec<(usize, usize)> = if from_abs && to_abs {
            current_parts(&w).into_iter().map(|p| (p, 0)).collect()
        } else {
            w.current.iter().filter_map(|r| w.at.get(*r).copied()).collect()
        };
        let mut picked = Vec::new();
        for (p, pos) in starts {
            let len = i128::try_from(w.len(p)).unwrap_or(i128::MAX);
            let place = |k: i128, abs: bool| -> i128 {
                if abs {
                    match k.cmp(&0) {
                        Ordering::Greater => k.saturating_sub(1),
                        Ordering::Equal => 0,
                        Ordering::Less => len.saturating_add(k),
                    }
                } else {
                    i128::try_from(pos).unwrap_or(i128::MAX).saturating_add(k)
                }
            };
            let lo = place(from, from_abs).max(0);
            let hi = place(to, to_abs).min(len.saturating_sub(1));
            if lo > hi {
                continue;
            }
            let (Ok(lo), Ok(hi)) = (usize::try_from(lo), usize::try_from(hi)) else {
                continue;
            };
            picked.extend((lo..=hi).filter_map(|i| w.row(p, i)));
        }
        Ok(union_rows(&w.tab, picked))
    }

    pub(in crate::preview::general) fn window_scalar(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<V, Fail> {
        match up {
            "RANK" | "ROWNUMBER" => {
                let rank = up == "RANK";
                let c = self.clauses(args, 0, up, s, rank)?;
                let w = self.sorted(up, &c, KeysOf::Clauses, !rank, s)?;
                // (a rank reads the rows before its own)
                let before = |r: &usize| w.at.get(*r).map_or(0, |(_, pos)| pos.saturating_add(1));
                let read = w.current.iter().map(before).fold(0, usize::saturating_add);
                self.tick(if rank { read } else { w.current.len() })?;
                Ok(placed_at(&w, &w.current, rank.then_some(c.dense)))
            }
            _ => self.balance(up, args, s),
        }
    }

    /// The balance functions: the expression on the last day before the period (opening) or the
    /// period's last date (closing).
    pub(in crate::preview::general) fn balance(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<V, Fail> {
        // a calendar reference: calendar-based time intelligence (`preview_eval_calendar.rs`)
        if let Some(cal) = arg(args, 1).and_then(|e| self.calendar_of(e)) {
            return self.calendar_balance(up, &cal, args, s);
        }
        self.refuse_nested_calendar(up, arg(args, 1))?;
        if up.ends_with("WEEK") {
            return dax_error(format!(
                "{up}() needs a calendar: week functions only work with calendar-based time intelligence"
            ));
        }
        let body = need(args, 0, up)?;
        let (c, days) = self.dates_arg(need(args, 1, up)?, s, up)?;
        let year = up.ends_with("YEAR");
        // a string literal is the fiscal year end; the other optional argument is a filter
        let (filter, year_end) = match (arg(args, 2), arg(args, 3)) {
            (Some(e @ Expr::Str { .. }), None) if year => (None, Some(e)),
            (f, ye) => (f, ye.filter(|_| year)),
        };
        if arg(args, 3).is_some() && !year {
            return dax_error(format!("{up}() takes at most 3 arguments"));
        }
        let ye = self.year_end(year_end, s)?;
        let period = |x: i64| super::super::period_around(up, x, ye);
        let dates = if up.starts_with("OPENING") {
            match days.first() {
                Some(x) => {
                    let day = period(*x).0.saturating_sub(1);
                    self.dates_in(c, &[(day, day)])?
                }
                None => Tab::empty_of(c),
            }
        } else {
            match days.last() {
                Some(x) => {
                    let (lo, hi) = period(*x);
                    // the period's last day that the column has, with all its times of day
                    let all = self.all_dates(c)?;
                    let end = all.partition_point(|(d, _)| *d <= hi);
                    match end.checked_sub(1).and_then(|i| all.get(i)) {
                        Some((day, _)) if *day >= lo => self.dates_in(c, &[(*day, *day)])?,
                        _ => Tab::empty_of(c),
                    }
                }
                None => Tab::empty_of(c),
            }
        };
        let filters: Vec<&Expr> = filter.into_iter().collect();
        let fc = self.calc_ctx_with(&filters, vec![dates], s)?;
        let inner = Scope {
            fc: &fc,
            rc: &[],
            ..*s
        };
        self.scalar(body, &inner)
    }

    /// `GROUPBY(table, columns…, name, expression…)`.
    pub(in crate::preview::general) fn groupby(
        &mut self,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Tab, Fail> {
        let f = "GROUPBY";
        let tab = self.table(need(args, 0, f)?, s)?;
        let cols = self.tab_cols(&tab);
        let n = tab.len();
        let width = args
            .iter()
            .skip(1)
            .take_while(|a| matches!(a, Some(Expr::Column { .. })));
        let _read = self.charge_values(&tab, width.count())?;
        let mut i = 1usize;
        let mut group_cols: Vec<TCol> = Vec::new();
        let mut group_vals: Vec<Vec<V>> = Vec::new();
        while let Some(e) = arg(args, i) {
            if matches!(e, Expr::Str { .. }) {
                break;
            }
            if !matches!(e, Expr::Column { .. }) {
                return dax_error("GROUPBY() group-by arguments must be columns");
            }
            let cc = self.clause_col(e, &tab, &cols, s)?;
            let tcol = match (cc.lin, e) {
                // (two names of one model column are two columns)
                (
                    Some(c),
                    Expr::Column {
                        table: None, name, ..
                    },
                ) => cols
                    .iter()
                    .find(|x| self.tcol_name(x).eq_ignore_ascii_case(name))
                    .cloned()
                    .unwrap_or_else(|| TCol::of(c)),
                (Some(c), _) => cols
                    .iter()
                    .find(|x| x.lin == Some(c))
                    .cloned()
                    .unwrap_or_else(|| TCol::of(c)),
                (None, Expr::Column { name, .. }) => cols
                    .iter()
                    .find(|x| self.tcol_name(x).eq_ignore_ascii_case(name))
                    .cloned()
                    .unwrap_or_else(|| TCol::named(name.clone(), None)),
                (None, _) => return internal_error(),
            };
            group_cols.push(tcol);
            group_vals.push(cc.vals);
            i = i.saturating_add(1);
        }
        let named = super::super::tables::pairs(args, i, f)?;
        // groups in order of first appearance
        let mut ix: HashMap<Vec<Option<Key>>, usize> = HashMap::new();
        let mut groups: Vec<Vec<usize>> = Vec::new();
        let keys = self.text_keys();
        self.tick(n.saturating_mul(group_vals.len().max(1)))?;
        for r in 0..n {
            let k: Vec<Option<Key>> = group_vals
                .iter()
                .map(|g| g.get(r).and_then(|v| v.stored_key(&keys)))
                .collect();
            let next = groups.len();
            let g = *ix.entry(k).or_insert(next);
            if g == next {
                groups.push(Vec::new());
            }
            if let Some(rows) = groups.get_mut(g) {
                rows.push(r);
            }
        }
        if group_vals.is_empty() && groups.is_empty() {
            // no group-by column: one group of every row, even none
            groups.push(Vec::new());
        }
        let mut out_cols = group_cols;
        for (name, e) in &named {
            let ty = self.static_type(e, 0);
            out_cols.push(TCol::named(name.clone(), ty));
        }
        self.check_names(&out_cols, f)?;
        let mut rows = Vec::with_capacity(groups.len());
        for g in &groups {
            let mut row: Vec<V> = group_vals
                .iter()
                .map(|v| g.first().and_then(|r| v.get(*r)).cloned().unwrap_or(V::Blank))
                .collect();
            let mut env: Env = s.env.clone();
            env.push((CURRENT_GROUP.to_string(), Bind::T(subset(&tab, g))));
            let inner = Scope { env: &env, ..*s };
            for (_, e) in &named {
                row.push(self.scalar(e, &inner)?);
            }
            rows.push(row);
        }
        Ok(Tab::tuples(out_cols, rows))
    }

    /// The columns of a table value with their values on each row, plus (for a model table) the
    /// columns of the tables its rows reach through many-to-one relationships.
    pub(in crate::preview::general) fn join_side(&mut self, tab: &Tab, s: &Scope) -> Result<Side, Fail> {
        let cols = self.tab_cols(tab);
        let vals = self.tab_values(tab)?;
        let mut reach = Vec::new();
        if let Tab::Rows { table, .. } = tab {
            let own: HashSet<ColId> = self.table_cols(*table).into_iter().collect();
            let mut far: Vec<ColId> = self
                .expanded_cols(*table)
                .into_iter()
                .filter(|c| !own.contains(c) && !self.cols.get(*c).is_some_and(|i| i.row_number))
                .collect();
            far.sort_unstable();
            for c in far {
                let v = self.each_with(tab, s, |eng, inner| {
                    eng.related_value(c, inner.rc, inner.fc, true)
                })?;
                reach.push((c, v));
            }
        }
        Ok((cols, vals, reach))
    }

    pub(in crate::preview::general) fn natural_join(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Tab, Fail> {
        let left = self.table(need(args, 0, up)?, s)?;
        let right = self.table(need(args, 1, up)?, s)?;
        let (lcols, lvals, lreach) = self.join_side(&left, s)?;
        let (rcols, rvals, rreach) = self.join_side(&right, s)?;
        let common = Shared::of(up, (&lcols, &reached(&lreach)), (&rcols, &reached(&rreach)))?;
        let rows = self.joined_rows(up, &common, (&lcols, &lvals, &lreach), (&rcols, &rvals, &rreach))?;
        Ok(Tab::tuples(common.cols, rows))
    }

    /// The rows of a natural join of two sides by what they share.
    pub(in crate::preview::general) fn joined_rows(
        &mut self,
        up: &str,
        shared: &Shared,
        (lcols, lvals, lreach): SideOf,
        (rcols, rvals, rreach): SideOf,
    ) -> Result<Vec<Vec<V>>, Fail> {
        let Shared {
            common, extra, rkeep, ..
        } = shared;
        let value = |cols: &[TCol], vals: &[Vec<V>], reach: &[(ColId, Vec<V>)], c: &Common, r: usize| -> V {
            match cols.iter().position(|x| c.is(x)) {
                Some(p) => vals
                    .get(r)
                    .and_then(|row| row.get(p))
                    .cloned()
                    .unwrap_or(V::Blank),
                None => reach
                    .iter()
                    .find(|(x, _)| Common::Of(*x) == *c)
                    .and_then(|(_, v)| v.get(r))
                    .cloned()
                    .unwrap_or(V::Blank),
            }
        };
        let text_keys = self.text_keys();
        let key = |cols: &[TCol], vals: &[Vec<V>], reach: &[(ColId, Vec<V>)], r: usize| -> Vec<Option<Key>> {
            common
                .iter()
                .map(|c| value(cols, vals, reach, c, r).stored_key(&text_keys))
                .collect()
        };
        let mut index: HashMap<Vec<Option<Key>>, Vec<usize>> = HashMap::new();
        for r in 0..rvals.len() {
            index.entry(key(rcols, rvals, rreach, r)).or_default().push(r);
        }
        self.tick(lvals.len().saturating_add(rvals.len()))?;
        let outer = up == "NATURALLEFTOUTERJOIN";
        let mut rows: Vec<Vec<V>> = Vec::new();
        for (l, lrow) in lvals.iter().enumerate() {
            let k = key(lcols, lvals, lreach, l);
            let matches = index.get(&k).map(Vec::as_slice).unwrap_or_default();
            if matches.is_empty() && !outer {
                continue;
            }
            let mut base = lrow.clone();
            base.extend(
                extra
                    .iter()
                    .map(|c| value(lcols, lvals, lreach, &Common::Of(*c), l)),
            );
            if matches.is_empty() {
                base.extend(rkeep.iter().map(|_| V::Blank));
                rows.push(base);
                continue;
            }
            for r in matches {
                let mut row = base.clone();
                row.extend(
                    rkeep
                        .iter()
                        .map(|p| rvals.get(*r).and_then(|x| x.get(*p)).cloned().unwrap_or(V::Blank)),
                );
                rows.push(row);
                if rows.len() > MAX_JOIN_ROWS {
                    return unsupported(format!("{up}() of more than {MAX_JOIN_ROWS} rows"));
                }
            }
            self.tick(matches.len().max(1))?;
        }
        Ok(rows)
    }
}
