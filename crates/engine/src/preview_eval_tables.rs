//! Table functions of the preview evaluator ([`super`]): `ADDCOLUMNS`, `SELECTCOLUMNS`,
//! `SUMMARIZE` (with `ROLLUP` and `ISSUBTOTAL`), `SUMMARIZECOLUMNS`, `GENERATESERIES`,
//! `GENERATE`/`GENERATEALL`, `CROSSJOIN`, `TOPN`, `UNION`, `INTERSECT`, `EXCEPT`, `DISTINCT` and
//! `VALUES` of a table, `CALENDAR`, `CALENDARAUTO`, `ROW` and `DATATABLE`.
//!
//! DAX semantics kept:
//! - Columns keep the lineage of the model column they come from (`SELECTCOLUMNS` of a column,
//!   group-by columns, `UNION` when every table agrees), so a result used as a filter filters
//!   those columns; computed columns have no lineage and filter nothing.
//! - The expressions of `ADDCOLUMNS`, `SELECTCOLUMNS`, `GENERATE` and `TOPN` are evaluated in a row
//!   context over the table's rows; a measure or `CALCULATE` in them turns it into a filter
//!   context (context transition).
//! - `SUMMARIZE` evaluates its expressions with the rows of the group as a filter of the
//!   summarized table (its expanded table for a model table); `ROLLUP` adds the subtotal rows,
//!   with blank in the rolled-up columns. `ISSUBTOTAL` reads the innermost `SUMMARIZE` group
//!   binding its column and is an error anywhere else (the engine, 2026-12-02).
//! - `SUMMARIZECOLUMNS` is evaluated like a visual's query: existing combinations of the
//!   group-by columns of each table under the filter tables, crossed between tables, without the
//!   rows whose expressions are all blank. `ROLLUPADDISSUBTOTAL([grandFilter,] group, "name"
//!   [, levelFilter] …)` adds the levels with the last groups rolled up (blank) and a boolean
//!   `name` column after each group, TRUE on them; a group is a column or a `ROLLUPGROUP` of
//!   columns; the grand filter applies where every group is rolled up, a level filter where its
//!   group is the last one kept.
//! - `VALUES(table)` and `ALL(table)` include the table's virtual blank row when some related row
//!   has no match; `DISTINCT(table)` does not.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use bicraft_dax::ast::Expr;
use bicraft_locale::collation::TextOrder;
use bicraft_model::DataType;

use super::super::Fail;
use super::super::store::Key;
use super::groupcodes::{GroupCodes, Groups};
use super::ranks::first_texts;
use super::storage::cells::CellItem;
use super::topn::{TopKey, top_rows};
use super::tuples::Tuples;
use super::{
    ColId, Engine, Ext, RowB, Scope, TCol, Tab, V, arg, big_whole, currency, dax_error, days_in_month,
    keyword, need, num, order_vals, push_row, serial, subset, text_of, truth, unsupported, ymd,
};

/// Most rows a table function builds.
const MAX_TABLE_ROWS: usize = 2_000_000;

/// Rows [`Engine::groups_past`] hashes at a time.
const HASH_BLOCK: usize = 65_536;

#[cfg(test)]
thread_local! {
    /// Tests lower the cap of a table's rows, so small tables go past it.
    static TABLE_ROWS: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Tests: caps the rows of a table at `cap` (`None`: [`MAX_TABLE_ROWS`]) on this thread.
#[cfg(test)]
pub(super) fn set_table_rows_cap(cap: Option<usize>) {
    TABLE_ROWS.with(|c| c.set(cap));
}

/// Most rows of a table a function builds ([`MAX_TABLE_ROWS`], fewer in some tests).
fn max_table_rows() -> usize {
    #[cfg(test)]
    {
        TABLE_ROWS.with(std::cell::Cell::get).unwrap_or(MAX_TABLE_ROWS)
    }
    #[cfg(not(test))]
    {
        MAX_TABLE_ROWS
    }
}
/// Most subtotal levels `SUMMARIZECOLUMNS` builds for its `ROLLUPADDISSUBTOTAL` arguments.
const MAX_ROLLUP_LEVELS: usize = 1024;
/// Deepest measure chain followed to guess a column's type.
const MAX_TYPE_DEPTH: usize = 8;

/// A `ROLLUPADDISSUBTOTAL` of `SUMMARIZECOLUMNS`.
struct Rollup<'e> {
    /// Applies to the rows where every group of it is rolled up.
    grand: Option<&'e Expr>,
    pairs: Vec<RollupPair<'e>>,
}

/// One group of a `ROLLUPADDISSUBTOTAL`: its positions among the group-by columns (several for
/// a `ROLLUPGROUP`), the name of its flag column, the filter of the rows where it is not
/// rolled up.
struct RollupPair<'e> {
    at: Vec<usize>,
    name: String,
    filter: Option<&'e Expr>,
}

/// A group of `ROLLUPADDISSUBTOTAL`: a column or a `ROLLUPGROUP`.
fn is_group(e: &Expr) -> bool {
    match e {
        Expr::Column { .. } => true,
        Expr::Call { name, .. } => name.eq_ignore_ascii_case("ROLLUPGROUP"),
        _ => false,
    }
}

/// `(name, expression)` pairs from argument `from` on.
pub(super) fn pairs<'e>(
    args: &'e [Option<Expr>],
    from: usize,
    f: &str,
) -> Result<Vec<(String, &'e Expr)>, Fail> {
    let mut out = Vec::new();
    let mut i = from;
    while i < args.len() {
        let Some(Expr::Str { value, .. }) = arg(args, i) else {
            return unsupported(format!(
                "{f}() expects a column name (a string) as argument {}",
                i.saturating_add(1)
            ));
        };
        let e = need(args, i.saturating_add(1), f)?;
        out.push((value.clone(), e));
        i = i.saturating_add(2);
    }
    Ok(out)
}

/// A row as the engine identifies stored rows (`DISTINCT`, grouping, `INTERSECT`, `EXCEPT`): blank
/// is `None`, texts are one value when `keys` stores them as one (en-US: ASCII case only).
pub(super) fn stored_row_key(r: &[V], keys: &bicraft_vertipaq::system::TextStorage) -> Vec<Option<Key>> {
    r.iter().map(|v| v.stored_key(keys)).collect()
}

/// DAX sort order: blank first, then numbers (and dates; NaN before the others), text (without
/// case, in the order of the model's language), booleans.
pub(super) fn sort_cmp(lang: TextOrder, a: &V, b: &V) -> Ordering {
    let rank = |v: &V| match v {
        V::Blank => 0,
        V::Num(_) | V::Whole(_) | V::Cur(_) | V::Date(_) => 1,
        V::Text(_) => 2,
        V::Bool(_) => 3,
    };
    match rank(a).cmp(&rank(b)) {
        Ordering::Equal => order_vals(lang, a, b).unwrap_or(Ordering::Equal),
        o => o,
    }
}

/// Sorts row numbers by their order keys, in turn: `keys` gives each one's direction (descending)
/// and whether its texts sort as a stored column's do ([`TextOrder::compare`]) rather than as
/// [`sort_cmp`] orders them; `at(row, k)` the row's `k`-th key. Stable, each text's collation key
/// made once.
pub(super) fn sort_rows<'v>(
    lang: TextOrder,
    rows: &mut [usize],
    keys: &[(bool, bool)],
    at: &(dyn Fn(usize, usize) -> &'v V + Sync),
) {
    let first = |column: &dyn Fn(usize, bool) -> Option<Ordering>| {
        keys.iter()
            .enumerate()
            .filter_map(|(k, (desc, stored))| column(k, *stored).map(|o| if *desc { o.reverse() } else { o }))
            .find(|o| o.is_ne())
            .unwrap_or(Ordering::Equal)
    };
    super::super::sort::sort_by_keys(
        rows,
        |r| {
            keys.iter()
                .enumerate()
                .map(|(k, (_, stored))| {
                    let v = at(*r, k);
                    Some(match v {
                        // equal to every number: no place among the others
                        V::Num(x) | V::Date(x) if x.is_nan() => return None,
                        V::Text(s) if *stored => (v, lang.sort_key(s)),
                        V::Text(s) => (v, lang.sort_key_without_case(s)),
                        _ => (v, Vec::new()),
                    })
                })
                .collect::<Option<Vec<(&V, Vec<u8>)>>>()
        },
        |a, b| {
            first(&|k, _| {
                Some(match (a.get(k)?, b.get(k)?) {
                    ((V::Text(_), x), (V::Text(_), y)) => x.cmp(y),
                    ((x, _), (y, _)) => sort_cmp(lang, x, y),
                })
            })
        },
        |a, b| {
            first(&|k, stored| {
                Some(match (at(*a, k), at(*b, k)) {
                    (V::Text(x), V::Text(y)) if stored => lang.compare(x, y),
                    (x, y) => sort_cmp(lang, x, y),
                })
            })
        },
    );
}

/// A date given as text (`YYYY-MM-DD`, optionally with ` hh:mm:ss` or `Thh:mm:ss`).
pub(super) fn parse_date_text(t: &str) -> Option<f64> {
    let t = t.trim();
    let (d, time) = match t.find(['T', ' ']) {
        Some(i) => (t.get(..i)?, t.get(i.saturating_add(1)..)),
        None => (t, None),
    };
    let mut p = d.split(['-', '/']);
    let y: i64 = p.next()?.parse().ok()?;
    let m: i64 = p.next()?.parse().ok()?;
    let dd: i64 = p.next()?.parse().ok()?;
    if p.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&dd) || !(1..=9999).contains(&y) {
        return None;
    }
    let mut x = serial(y, m, dd.min(days_in_month(y, m))) as f64;
    if let Some(time) = time.filter(|s| !s.is_empty()) {
        let mut q = time.split(':');
        let h: f64 = q.next()?.parse().ok()?;
        let mi: f64 = q.next().map_or(Some(0.0), |s| s.parse().ok())?;
        let se: f64 = q.next().map_or(Some(0.0), |s| s.parse().ok())?;
        x += (h * 3600.0 + mi * 60.0 + se) / 86_400.0;
    }
    Some(x)
}

/// The rows of `t` plus `new` columns with their values (one row of values per row).
fn extend(t: Tab, new: Vec<TCol>, vals: Vec<Vec<V>>) -> Tab {
    match t {
        Tab::Rows { table, rows, ext } => {
            let (mut cols, mut old) = match ext {
                Some(e) => (e.cols.as_ref().clone(), e.vals.clone()),
                None => (Vec::new(), vec![Vec::new(); rows.len()]),
            };
            cols.extend(new);
            for (o, v) in old.iter_mut().zip(vals) {
                o.extend(v);
            }
            Tab::Rows {
                table,
                rows,
                ext: Some(Arc::new(Ext {
                    cols: Arc::new(cols),
                    vals: old,
                })),
            }
        }
        Tab::Tuples { cols, rows, .. } => {
            let mut added: Vec<Vec<V>> = vec![Vec::with_capacity(rows.len()); new.len()];
            for r in vals {
                for (a, v) in added.iter_mut().zip(r) {
                    a.push(v);
                }
            }
            with_columns(&cols, &rows, new, added)
        }
    }
}

/// A table of the columns `cols` and `rows`, plus the columns `new` whose values `added` lists by
/// column.
fn with_columns(cols: &[TCol], rows: &Tuples, new: Vec<TCol>, added: Vec<Vec<V>>) -> Tab {
    let mut c = cols.to_vec();
    c.extend(new);
    Tab::Tuples {
        cols: std::sync::Arc::new(c),
        rows: rows.with(added),
        levels: None,
    }
}

/// `n` rows of the values `cols` lists by column.
fn rows_of_columns(cols: Vec<Vec<V>>, n: usize) -> Vec<Vec<V>> {
    let mut rows: Vec<Vec<V>> = vec![Vec::with_capacity(cols.len()); n];
    for col in cols {
        for (r, v) in rows.iter_mut().zip(col) {
            r.push(v);
        }
    }
    rows
}

/// The rows of the group-by values `keys` in groups, in the order of their first rows, the columns
/// `rolled` blank: the values of each and the positions of its rows. `before`: the rows the table
/// has already.
fn groups_of_values(
    keys: &[Vec<V>],
    rolled: &[usize],
    texts: &bicraft_vertipaq::system::TextStorage,
    before: usize,
    f: &str,
) -> Result<Groups, Fail> {
    let mut index: HashMap<Vec<Option<Key>>, usize> = HashMap::new();
    let mut found: Vec<(Vec<V>, Vec<usize>)> = Vec::new();
    for (r, k) in keys.iter().enumerate() {
        let kv: Vec<V> = k
            .iter()
            .enumerate()
            .map(|(gi, v)| if rolled.contains(&gi) { V::Blank } else { v.clone() })
            .collect();
        let id = stored_row_key(&kv, texts);
        match index.get(&id) {
            Some(at) => {
                if let Some((_, m)) = found.get_mut(*at) {
                    m.push(r);
                }
            }
            None => {
                index.insert(id, found.len());
                found.push((kv, vec![r]));
                cap_rows(before.saturating_add(found.len()), f)?;
            }
        }
    }
    Ok(found)
}

fn cap_rows(n: usize, f: &str) -> Result<(), Fail> {
    if n > max_table_rows() {
        return unsupported(format!("{f}() builds more than {MAX_TABLE_ROWS} rows"));
    }
    Ok(())
}

/// A group-by column of `SUMMARIZE`: its lineage and where its value is read.
pub(super) struct GroupCol {
    pub(super) col: TCol,
    /// Position in the summarized table's columns; `None`: a column related to its rows.
    pub(super) pos: Option<usize>,
}

impl Engine<'_, '_> {
    /// The rows `INTERSECT` keeps of `t1` (`out`) spelled as `t2` spells their texts, in the
    /// columns neither table has from the model: the engine gives both tables one dictionary,
    /// filled from the second table first (Desktop 2.161.732.0: `INTERSECT(<"apple", "Apple">,
    /// {"ω", "APPLE"})` gave `APPLE` twice, while a model column keeps its own spelling).
    fn second_spelling(
        &mut self,
        t1: &Tab,
        t2: &Tab,
        right: &[Vec<V>],
        out: &mut Tab,
        keys: &bicraft_vertipaq::system::TextStorage,
    ) {
        let (c1, c2) = (self.tab_cols(t1), self.tab_cols(t2));
        let fix: Vec<usize> = (0..c1.len())
            .filter(|i| {
                c1.get(*i).is_some_and(|c| c.lin.is_none()) && c2.get(*i).is_some_and(|c| c.lin.is_none())
            })
            .collect();
        let Tab::Tuples { rows, .. } = out else {
            return;
        };
        if fix.is_empty() || rows.is_empty() {
            return;
        }
        let mut first: Vec<HashMap<bicraft_vertipaq::system::EquivalenceKey, &str>> =
            vec![HashMap::new(); fix.len()];
        for r in right {
            for (m, i) in first.iter_mut().zip(&fix) {
                if let Some(V::Text(t)) = r.get(*i) {
                    m.entry(keys.equivalence_key(t)).or_insert(t.as_str());
                }
            }
        }
        let mut held = std::mem::take(rows).into_rows();
        for r in &mut held {
            for (m, i) in first.iter().zip(&fix) {
                if let Some(V::Text(t)) = r.get_mut(*i)
                    && let Some(sp) = m.get(&keys.equivalence_key(t))
                    && *sp != t.as_str()
                {
                    *t = (*sp).to_string();
                }
            }
        }
        *rows = held.into();
    }

    /// The table functions of this module; `None` for the others.
    pub(super) fn table_function(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Option<Tab>, Fail> {
        let f = up;
        Ok(Some(match up {
            "ADDCOLUMNS" => {
                let t = self.table(need(args, 0, f)?, s)?;
                let items = pairs(args, 1, f)?;
                if items.is_empty() {
                    return unsupported("ADDCOLUMNS() without a column to add");
                }
                let scope = self.tab_cols(&t);
                let mut new = Vec::with_capacity(items.len());
                for (n, e) in &items {
                    new.push(TCol::named(n.clone(), self.type_in(e, &scope)));
                }
                let mut all = scope;
                all.extend(new.iter().cloned());
                self.check_names(&all, f)?;
                let mut vals = match self.each_direct_items(
                    &t,
                    &items.iter().map(|(_, e)| *e).collect::<Vec<_>>(),
                    s,
                )? {
                    Some(added) => {
                        // (a table with subtotals keeps its levels below, a text its spelling)
                        if let Tab::Tuples {
                            cols,
                            rows,
                            levels: None,
                        } = &t
                            && !added.iter().flatten().any(|v| matches!(v, V::Text(_)))
                        {
                            return Ok(Some(with_columns(cols, rows, new, added)));
                        }
                        rows_of_columns(added, t.len())
                    }
                    None => self.each_with(&t, s, |eng, inner| {
                        items
                            .iter()
                            .map(|(_, e)| eng.scalar(e, inner))
                            .collect::<Result<Vec<V>, Fail>>()
                    })?,
                };
                // a computed column holds one spelling per stored value, the first met (Desktop
                // 2.161.732.0 wrote `IF(…, UPPER("apple"), "apple")` as `apple` after `apple`)
                let keys = self.text_keys();
                for i in 0..items.len() {
                    super::one_spelling(&mut vals, i, &keys);
                }
                let src = t.clone();
                let out = extend(t, new, vals);
                let exprs: Vec<&Expr> = items.iter().map(|(_, e)| *e).collect();
                self.keep_levels(&src, out, None, &exprs)?
            }
            "SELECTCOLUMNS" => {
                let t = self.table(need(args, 0, f)?, s)?;
                let tcols = self.tab_cols(&t);
                let mut cols = Vec::new();
                let mut exprs: Vec<&Expr> = Vec::new();
                let mut i = 1usize;
                while i < args.len() {
                    let (name, e, qualified) = match arg(args, i) {
                        Some(Expr::Str { value, .. }) => {
                            let e = need(args, i.saturating_add(1), f)?;
                            i = i.saturating_add(2);
                            (value.clone(), e, false)
                        }
                        Some(e @ Expr::Column { name, .. }) => {
                            i = i.saturating_add(1);
                            (name.clone(), e, true)
                        }
                        _ => {
                            return unsupported(
                                "SELECTCOLUMNS() expects a name and an expression, or a column",
                            );
                        }
                    };
                    let lin = self.lineage_in(e, &tcols);
                    let ty = match lin {
                        Some(c) => self.col_type(c),
                        None => self.type_in(e, &tcols),
                    };
                    cols.push(TCol {
                        lin,
                        name: Some(name),
                        ty,
                        qualified: qualified && lin.is_some(),
                        origin: None,
                    });
                    exprs.push(e);
                }
                self.check_names(&cols, f)?;
                let t = self.level_view_of(t, &exprs)?;
                let mut rows = self.each_with(&t, s, |eng, inner| {
                    exprs
                        .iter()
                        .map(|e| eng.scalar(e, inner))
                        .collect::<Result<Vec<V>, Fail>>()
                })?;
                // a computed column holds one spelling per stored value, the first met (Desktop
                // 2.161.732.0 wrote `SWITCH(…, "apple", "Apple")` as `apple` twice)
                let keys = self.text_keys();
                for (i, c) in cols.iter().enumerate() {
                    if c.lin.is_none() {
                        super::one_spelling(&mut rows, i, &keys);
                    }
                }
                Tab::tuples(cols, rows)
            }
            "SUMMARIZE" => self.summarize(args, s)?,
            "SUMMARIZECOLUMNS" => self.summarize_columns(args, s)?,
            "GENERATESERIES" => self.generate_series(args, s)?,
            "GENERATE" | "GENERATEALL" => {
                let t1 = self.table(need(args, 0, f)?, s)?;
                let e2 = need(args, 1, f)?;
                let cols1 = self.tab_cols(&t1);
                let vals1 = self.tab_values(&t1)?;
                let mut cols2: Option<Vec<TCol>> = None;
                let mut rows = Vec::new();
                // the rows of a table with subtotals keep their levels, with the columns the
                // second table's expression reads (`preview_eval_levels.rs`)
                let (ids1, mut read, mut whole, marked) = super::levels::ids_of(&t1);
                if marked {
                    read.resize(cols1.len(), false);
                    whole |= !self.level_reads(e2, &cols1, &mut read, 0);
                }
                let mut keys: Vec<Vec<u64>> = Vec::new();
                let mut rc: Vec<RowB> = s.rc.to_vec();
                for i in 0..t1.len() {
                    let pushed = push_row(&t1, i, &mut rc);
                    let inner = Scope { rc: &rc, ..*s };
                    let t2 = self.table(e2, &inner);
                    rc.truncate(rc.len().saturating_sub(pushed));
                    let t2 = t2?;
                    let c2 = self.tab_cols(&t2);
                    let width = match &cols2 {
                        Some(c) if c.len() != c2.len() => {
                            return dax_error("GENERATE(): the second table changes width");
                        }
                        Some(c) => c.len(),
                        None => {
                            let w = c2.len();
                            cols2 = Some(c2);
                            w
                        }
                    };
                    let v2 = self.tab_values(&t2)?;
                    let left = vals1.get(i).cloned().unwrap_or_default();
                    let id = ids1.get(i).copied().unwrap_or(0);
                    if v2.is_empty() && up == "GENERATEALL" {
                        let mut r = left.clone();
                        r.extend(std::iter::repeat_n(V::Blank, width));
                        rows.push(r);
                        keys.push(vec![id, 0]);
                    }
                    for (j, r2) in v2.iter().enumerate() {
                        let mut r = left.clone();
                        r.extend(r2.iter().cloned());
                        rows.push(r);
                        keys.push(vec![id, j as u64]);
                    }
                    cap_rows(rows.len(), f)?;
                }
                let cols2 = match cols2 {
                    Some(c) => c,
                    // no row on the left: the right table's columns, if it evaluates alone
                    None => match self.table(e2, s) {
                        Ok(t2) => self.tab_cols(&t2),
                        Err(_) => Vec::new(),
                    },
                };
                let mut cols = cols1;
                cols.extend(cols2);
                self.check_names(&cols, f)?;
                read.resize(cols.len(), false);
                let mut out = Tab::tuples(cols, rows);
                if marked && let Tab::Tuples { levels, .. } = &mut out {
                    *levels = Some(super::levels::composed(&keys, read, whole));
                }
                out
            }
            "CROSSJOIN" => {
                let mut cols: Vec<TCol> = Vec::new();
                let mut rows: Vec<Vec<V>> = vec![Vec::new()];
                // the rows of a table with subtotals keep their levels (`preview_eval_levels.rs`)
                let mut keys: Vec<Vec<u64>> = vec![Vec::new()];
                let (mut read, mut whole, mut marked) = (Vec::new(), false, false);
                for a in args.iter().flatten() {
                    let t = self.table(a, s)?;
                    cols.extend(self.tab_cols(&t));
                    let (ids, r, w, m) = super::levels::ids_of(&t);
                    read.extend(r);
                    read.resize(cols.len(), false);
                    whole |= w;
                    marked |= m;
                    let vals = self.tab_values(&t)?;
                    let total = rows.len().saturating_mul(vals.len());
                    cap_rows(total, f)?;
                    self.tick(total)?;
                    let mut next = Vec::with_capacity(total);
                    let mut next_keys = Vec::with_capacity(total);
                    for (r, k) in rows.iter().zip(&keys) {
                        for (v, id) in vals.iter().zip(&ids) {
                            let mut x = r.clone();
                            x.extend(v.iter().cloned());
                            next.push(x);
                            let mut y = k.clone();
                            y.push(*id);
                            next_keys.push(y);
                        }
                    }
                    rows = next;
                    keys = next_keys;
                }
                if cols.is_empty() {
                    return unsupported("CROSSJOIN() without a table");
                }
                self.check_names(&cols, f)?;
                let mut out = Tab::tuples(cols, rows);
                if marked && let Tab::Tuples { levels, .. } = &mut out {
                    *levels = Some(super::levels::composed(&keys, read, whole));
                }
                out
            }
            "TOPN" => self.top_n_table(args, s)?,
            "UNION" => {
                let mut tabs = Vec::new();
                for a in args.iter().flatten() {
                    tabs.push(self.table(a, s)?);
                }
                let Some(first) = tabs.first() else {
                    return unsupported("UNION() without a table");
                };
                let mut cols = self.tab_cols(first);
                let mut rows: Vec<Vec<V>> = Vec::new();
                // the rows of a table with subtotals keep their levels (`preview_eval_levels.rs`)
                let mut keys: Vec<Vec<u64>> = Vec::new();
                let (mut read, mut whole, mut marked) = (vec![false; cols.len()], false, false);
                for (k, t) in tabs.iter().enumerate() {
                    let (ids, r, w, m) = super::levels::ids_of(t);
                    for (a, b) in read.iter_mut().zip(r) {
                        *a |= b;
                    }
                    whole |= w;
                    marked |= m;
                    keys.extend(ids.into_iter().map(|id| vec![k as u64, id]));
                }
                for t in &tabs {
                    let c = self.tab_cols(t);
                    if c.len() != cols.len() {
                        return dax_error("UNION(): the tables have different numbers of columns");
                    }
                    for (mine, theirs) in cols.iter_mut().zip(&c) {
                        if mine.lin.is_some() && mine.lin != theirs.lin {
                            // lineage is kept only when every table agrees; a calculated table
                            // still names the first table's column as the source
                            // (an explicitly named column has none)
                            mine.origin = if mine.name.is_none() { mine.lin } else { None };
                            mine.name = Some(self.tcol_name(mine));
                            mine.lin = None;
                        }
                    }
                    rows.extend(self.tab_values(t)?.iter().cloned());
                    cap_rows(rows.len(), f)?;
                }
                // a column without lineage holds one spelling per stored value, the first met
                // (Desktop 2.161.732.0: `UNION({"apple"}, {"APPLE"})` gave `apple` twice)
                let storage = self.text_keys();
                for (i, c) in cols.iter().enumerate() {
                    if c.lin.is_none() {
                        super::one_spelling(&mut rows, i, &storage);
                    }
                }
                let mut out = Tab::tuples(cols, rows);
                if marked && let Tab::Tuples { levels, .. } = &mut out {
                    *levels = Some(super::levels::composed(&keys, read, whole));
                }
                out
            }
            "INTERSECT" | "EXCEPT" => {
                let t1 = self.table(need(args, 0, f)?, s)?;
                let t2 = self.table(need(args, 1, f)?, s)?;
                if self.tab_cols(&t1).len() != self.tab_cols(&t2).len() {
                    return dax_error(format!("{f}(): the tables have different numbers of columns"));
                }
                if let Some(picked) = self.set_rows(&t1, &t2, up == "INTERSECT")? {
                    return Ok(Some(subset(&t1, &picked)));
                }
                let keys = self.text_keys();
                let right_rows = self.tab_values(&t2)?;
                let right: HashSet<Vec<Option<Key>>> =
                    right_rows.iter().map(|r| stored_row_key(r, &keys)).collect();
                let left = self.tab_values(&t1)?;
                let keep = up == "INTERSECT";
                let picked: Vec<usize> = left
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| right.contains(&stored_row_key(r, &keys)) == keep)
                    .map(|(i, _)| i)
                    .collect();
                let mut out = subset(&t1, &picked);
                if keep {
                    self.second_spelling(&t1, &t2, &right_rows, &mut out, &keys);
                }
                out
            }
            "CALENDAR" => {
                let lo = self.day_arg(need(args, 0, f)?, s)?;
                let hi = self.day_arg(need(args, 1, f)?, s)?;
                let (Some(lo), Some(hi)) = (lo, hi) else {
                    return dax_error("CALENDAR(): a blank start or end date");
                };
                self.calendar(lo, hi)?
            }
            "CALENDARAUTO" => {
                let end_month = match arg(args, 0) {
                    None => 12,
                    Some(e) => match num(&self.scalar(e, s)?)? {
                        Some(x) if (1.0..=12.0).contains(&x.trunc()) => x.trunc() as i64,
                        _ => return dax_error("CALENDARAUTO(): the fiscal year end month must be 1 to 12"),
                    },
                };
                // No date in the data tables: an empty calendar (Desktop 2.158).
                let Some((lo, hi)) = self.model_date_range()? else {
                    return Ok(Some(Tab::tuples(
                        vec![TCol::named("Date", Some(DataType::DateTime))],
                        Vec::new(),
                    )));
                };
                let fiscal = |x: i64, last: bool| -> i64 {
                    let (y, m, _) = ymd(x);
                    if end_month == 12 {
                        return if last { serial(y, 12, 31) } else { serial(y, 1, 1) };
                    }
                    // the fiscal year ending in `end_month` of year `fy`
                    let fy = if m > end_month { y + 1 } else { y };
                    if last {
                        serial(fy, end_month, days_in_month(fy, end_month))
                    } else {
                        serial(fy - 1, end_month + 1, 1)
                    }
                };
                self.calendar(fiscal(lo, false), fiscal(hi, true))?
            }
            "ROW" => {
                let items = pairs(args, 0, f)?;
                if items.is_empty() {
                    return unsupported("ROW() without a column");
                }
                let mut cols = Vec::with_capacity(items.len());
                let mut row = Vec::with_capacity(items.len());
                for (n, e) in &items {
                    cols.push(TCol::named(n.clone(), self.static_type(e, 0)));
                    row.push(self.scalar(e, s)?);
                }
                self.check_names(&cols, f)?;
                Tab::tuples(cols, vec![row])
            }
            "DATATABLE" => self.datatable(args, s)?,
            _ => return Ok(None),
        }))
    }

    /// `VALUES(table)`, `DISTINCT(table)` and `DISTINCT(table expression)`.
    pub(super) fn values_table(&mut self, up: &str, e: &Expr, s: &Scope) -> Result<Tab, Fail> {
        if let Expr::Name { name, .. } = e
            && up == "VALUES"
            && !s.env.iter().any(|(n, _)| *n == name.to_lowercase())
            && let Some(t) = self.table_id(name)
        {
            let mut rows = self.visible_rows(s.fc, t)?;
            let n = self.rows(t)?;
            let mask = self.mask(s.fc, t)?;
            if super::visible(mask.as_ref(), n)
                && self.has_blank_row(t)?
                && let Ok(b) = u32::try_from(n)
            {
                rows.push(b);
            }
            return Ok(Tab::rows_of(t, rows));
        }
        if let Expr::Column { .. } = e {
            return unsupported(format!("{up}() of a column added by an iterator"));
        }
        let t = self.table(e, s)?;
        if let Tab::Rows { table, ext: None, .. } = &t
            && self.unique_col(*table)?.is_some()
        {
            return Ok(t);
        }
        let vals = self.tab_values(&t)?;
        let keys = self.text_keys();
        let mut seen = HashSet::new();
        let picked: Vec<usize> = vals
            .iter()
            .enumerate()
            .filter(|(_, r)| seen.insert(stored_row_key(r, &keys)))
            .map(|(i, _)| i)
            .collect();
        Ok(subset(&t, &picked))
    }

    /// Whether the rows of `t` surely make more than `cap` groups of `groups`, found from the
    /// columns' codes without reading the rows as values. The groups are told apart by a hash of
    /// their values' numbers ([`Engine::group_codes`]), and a column that cannot be read this way
    /// is left out: either can only make fewer groups, never more. `false` proves nothing.
    fn groups_past(&mut self, t: &Tab, groups: &[GroupCol], s: &Scope, cap: usize) -> Result<bool, Fail> {
        let Tab::Rows { rows, .. } = t else {
            return Ok(false);
        };
        if rows.len() <= cap {
            return Ok(false);
        }
        let mut read = Vec::with_capacity(groups.len());
        let mut most = 1usize;
        for g in groups {
            // a column that fails to load fails where the rows are read
            if let Some(c) = self.group_codes(t, g, s, usize::MAX)? {
                most = most.saturating_mul(c.classes());
                read.push(c);
            }
        }
        if most <= cap {
            return Ok(false);
        }
        let mut seen: HashSet<u64> = HashSet::new();
        for block in rows.chunks(HASH_BLOCK) {
            // stops at a cancel or the time limit, without counting work the rows did not need
            self.tick(0)?;
            for row in block {
                let mut h = std::hash::DefaultHasher::new();
                for c in &read {
                    c.class(*row).hash(&mut h);
                }
                seen.insert(h.finish());
            }
            if seen.len() > cap {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// [`Engine::group_codes`] of every group-by column of `t`'s rows; `None` when one has none, or
    /// when a column holds many more values than there are rows.
    fn all_group_codes(
        &mut self,
        t: &Tab,
        groups: &[GroupCol],
        s: &Scope,
    ) -> Result<Option<Vec<GroupCodes>>, Fail> {
        let most = t.len().saturating_mul(2).saturating_add(1024);
        if !super::storage_engine() || groups.is_empty() {
            return Ok(None);
        }
        let (mut out, mut span) = (Vec::with_capacity(groups.len()), Some(1u64));
        for g in groups {
            let Some(c) = self.group_codes(t, g, s, most)? else {
                return Ok(None);
            };
            span = span.and_then(|n| n.checked_mul(c.classes() as u64));
            out.push(c);
        }
        Ok(span.map(|_| out))
    }

    /// The values of the columns `groups` in every row of `t`.
    fn group_values(&mut self, t: &Tab, groups: &[GroupCol], s: &Scope) -> Result<Vec<Vec<V>>, Fail> {
        // more groups than a table may hold: refused before every row is read as values
        if self.groups_past(t, groups, s, max_table_rows())? {
            cap_rows(usize::MAX, "SUMMARIZE")?;
        }

        // the group-by values of every row
        let vals = self.tab_values(t)?;
        let mut keys: Vec<Vec<V>> = Vec::with_capacity(t.len());
        self.tick(t.len().saturating_mul(groups.len().max(1)))?;
        for (r, row) in vals.iter().enumerate() {
            let mut k = Vec::with_capacity(groups.len());
            for g in groups {
                k.push(match (g.pos, t) {
                    (Some(p), _) => row.get(p).cloned().unwrap_or(V::Blank),
                    (None, Tab::Rows { table, rows, .. }) => {
                        let Some(c) = g.col.lin else {
                            return super::internal();
                        };
                        let rc = [RowB::Row {
                            table: *table,
                            row: rows.get(r).copied().unwrap_or(0),
                        }];
                        self.related_value(c, &rc, s.fc, true)?
                    }
                    (None, Tab::Tuples { .. }) => return super::internal(),
                });
            }
            keys.push(k);
        }
        Ok(keys)
    }

    /// Two columns with one name are an error (two lineage columns of different tables may share
    /// a name).
    pub(super) fn check_names(&self, cols: &[TCol], f: &str) -> Result<(), Fail> {
        let mut seen: HashMap<String, Option<usize>> = HashMap::new();
        for c in cols {
            let name = self.tcol_name(c).to_lowercase();
            let table = match (&c.name, c.lin) {
                (None, Some(l)) => self.cols.get(l).map(|i| i.table),
                _ => None,
            };
            if let Some(prev) = seen.insert(name, table)
                && (prev.is_none() || table.is_none() || prev == table)
            {
                return dax_error(format!(
                    "{f}(): the result has two columns named `{}`",
                    self.tcol_name(c)
                ));
            }
        }
        Ok(())
    }

    pub(super) fn col_type(&self, c: ColId) -> Option<DataType> {
        if let Some(t) = self.col_types.get(&c) {
            return Some(*t);
        }
        let info = self.cols.get(c)?;
        let t = self.tabs.get(info.table)?;
        let mt = self.model.tables.iter().find(|x| x.name == t.name)?;
        mt.columns
            .iter()
            .find(|x| x.name == info.name)
            .map(|x| x.data_type)
    }

    /// The lineage of `e` when it is a column of the table whose columns are `tcols`.
    fn lineage_in(&mut self, e: &Expr, tcols: &[TCol]) -> Option<ColId> {
        let Expr::Column {
            table,
            name,
            variation: None,
            ..
        } = e
        else {
            return None;
        };
        match table {
            Some(t) => {
                let c = self.col_id(t, name)?;
                tcols.iter().any(|x| x.lin == Some(c)).then_some(c)
            }
            None => tcols
                .iter()
                .find(|x| self.tcol_name(x).eq_ignore_ascii_case(name))
                .and_then(|x| x.lin),
        }
    }

    /// A group-by column of `SUMMARIZE` over a table with columns `tcols` (`base`: the model
    /// table of its rows, whose related columns may be grouped by too).
    fn group_col(&mut self, e: &Expr, tcols: &[TCol], base: Option<usize>) -> Result<GroupCol, Fail> {
        let Expr::Column {
            table,
            name,
            variation: None,
            ..
        } = e
        else {
            return unsupported("SUMMARIZE() groups by something other than a column");
        };
        let pos = match table {
            Some(t) => {
                let Some(c) = self.col_id(t, name) else {
                    return unsupported(format!("unknown column '{t}'[{name}]"));
                };
                match tcols.iter().position(|x| x.lin == Some(c)) {
                    Some(p) => p,
                    None => {
                        let reach = base.is_some_and(|b| {
                            let ct = self.cols.get(c).map(|i| i.table);
                            self.expanded(b).iter().any(|(x, _)| Some(*x) == ct)
                        });
                        if !reach {
                            return unsupported(format!(
                                "SUMMARIZE() by '{t}'[{name}], which is not a column of the table"
                            ));
                        }
                        return Ok(GroupCol {
                            col: TCol::of(c),
                            pos: None,
                        });
                    }
                }
            }
            None => match tcols
                .iter()
                .position(|x| self.tcol_name(x).eq_ignore_ascii_case(name))
            {
                Some(p) => p,
                None => {
                    return unsupported(format!(
                        "SUMMARIZE() by [{name}], which is not a column of the table"
                    ));
                }
            },
        };
        let col = tcols
            .get(pos)
            .cloned()
            .unwrap_or_else(|| TCol::named(name.clone(), None));
        Ok(GroupCol { col, pos: Some(pos) })
    }

    fn summarize(&mut self, args: &[Option<Expr>], s: &Scope) -> Result<Tab, Fail> {
        let f = "SUMMARIZE";
        let t = self.table(need(args, 0, f)?, s)?;
        let tcols = self.tab_cols(&t);
        let base = match &t {
            Tab::Rows { table, .. } => Some(*table),
            Tab::Tuples { .. } => None,
        };
        let mut groups: Vec<GroupCol> = Vec::new();
        let mut rolled_from: Option<usize> = None;
        // the ROLLUP's items (positions in `groups`), rolled up from the last
        let mut units: Vec<Vec<usize>> = Vec::new();
        let mut i = 1usize;
        while let Some(a) = arg(args, i) {
            match a {
                Expr::Str { .. } => break,
                // `ROLLUP(item, …)`, an item being a column or a `ROLLUPGROUP` of columns rolled
                // up together, or a bare `ROLLUPGROUP(columns)`, which rolls up like a `ROLLUP`
                // of its columns; one of them per SUMMARIZE, group-by columns before or after
                // (Desktop 2.160)
                Expr::Call {
                    name, args: inner, ..
                } if name.eq_ignore_ascii_case("ROLLUP") || name.eq_ignore_ascii_case("ROLLUPGROUP") => {
                    if rolled_from.is_some() {
                        return dax_error("SUMMARIZE() takes one ROLLUP or ROLLUPGROUP");
                    }
                    rolled_from = Some(groups.len());
                    let bare = name.eq_ignore_ascii_case("ROLLUPGROUP");
                    for r in inner.iter().flatten() {
                        match r {
                            Expr::Call {
                                name: rg, args: cs, ..
                            } if !bare && rg.eq_ignore_ascii_case("ROLLUPGROUP") => {
                                let mut unit = Vec::new();
                                for c in cs.iter().flatten() {
                                    unit.push(groups.len());
                                    groups.push(self.group_col(c, &tcols, base)?);
                                }
                                if unit.is_empty() {
                                    return dax_error("ROLLUPGROUP() without a column");
                                }
                                units.push(unit);
                            }
                            Expr::Call { name: other, .. } => {
                                return dax_error(format!(
                                    "{}() inside {}()",
                                    other.to_ascii_uppercase(),
                                    name.to_ascii_uppercase()
                                ));
                            }
                            c => {
                                units.push(vec![groups.len()]);
                                groups.push(self.group_col(c, &tcols, base)?);
                            }
                        }
                    }
                }
                Expr::Call { name, .. } => {
                    return unsupported(format!("{}() in SUMMARIZE()", name.to_ascii_uppercase()));
                }
                other => {
                    groups.push(self.group_col(other, &tcols, base)?);
                }
            }
            i = i.saturating_add(1);
        }
        let items = pairs(args, i, f)?;
        let mut cols: Vec<TCol> = groups.iter().map(|g| g.col.clone()).collect();
        for (n, e) in &items {
            cols.push(TCol::named(n.clone(), self.type_in(e, &tcols)));
        }
        self.check_names(&cols, f)?;

        // the groups from the columns' codes, else from the values of every row
        let codes = self.all_group_codes(&t, &groups, s)?;
        let keys = match &codes {
            Some(_) => Vec::new(),
            None => self.group_values(&t, &groups, s)?,
        };
        let _members = match (&codes, items.is_empty()) {
            (Some(_), false) => {
                let n = t.len();
                let what = move || format!("the rows of each group of {n}");
                Some(self.charge_bytes(&what, n.saturating_mul(16))?)
            }
            _ => None,
        };

        // groups at each ROLLUP level: every column, then without the last rolled-up items
        let levels = units.len();
        let mut out_rows: Vec<Vec<V>> = Vec::new();
        let mut at: Vec<u64> = Vec::new();
        let group_cols: Arc<Vec<TCol>> = Arc::new(groups.iter().map(|g| g.col.clone()).collect());
        // with ROLLUP, each level's rows come in the order of the values' first rows, the last
        // group-by column of the table first (Desktop 2.160)
        let mut ranks: Vec<HashMap<Option<Key>, usize>> = vec![HashMap::new(); groups.len()];
        let text_keys = self.text_keys();
        // the group-by columns in the summarized table's column order (not the order written:
        // `ROLLUPGROUP(Sales[Product], Sales[Region])` sorts by Product first, as Region comes
        // first in Sales); related columns after them
        let mut by_place: Vec<usize> = (0..groups.len()).collect();
        by_place.sort_by_key(|gi| (groups.get(*gi).and_then(|g| g.pos).unwrap_or(usize::MAX), *gi));
        if rolled_from.is_some()
            && let (Some(cols), Tab::Rows { rows, .. }) = (&codes, &t)
        {
            ranks = self.first_rows_of_codes(rows, cols)?;
        } else if rolled_from.is_some() {
            self.tick(keys.len().saturating_mul(groups.len()))?;
            for k in &keys {
                for (m, v) in ranks.iter_mut().zip(k) {
                    let n = m.len();
                    m.entry(v.stored_key(&text_keys)).or_insert(n);
                }
            }
        }
        for level in 0..=levels {
            let rolled_at: Vec<usize> = units
                .iter()
                .skip(units.len().saturating_sub(level))
                .flatten()
                .copied()
                .collect();
            let mut found: Groups = match (&codes, &t) {
                (Some(cols), Tab::Rows { rows, .. }) => {
                    let before = out_rows.len();
                    let full = |n: usize| cap_rows(before.saturating_add(n), f);
                    match self.groups_of_codes(rows, cols, &rolled_at, !items.is_empty(), &full)? {
                        Some(found) => found,
                        None => return super::internal(),
                    }
                }
                _ => groups_of_values(&keys, &rolled_at, &text_keys, out_rows.len(), f)?,
            };
            if rolled_from.is_some() {
                let rank = |gi: usize, v: &V| {
                    ranks
                        .get(gi)
                        .and_then(|m| m.get(&v.stored_key(&text_keys)))
                        .copied()
                };
                found.sort_by(|(a, _), (b, _)| {
                    for gi in by_place.iter().rev().copied() {
                        let o = rank(gi, a.get(gi).unwrap_or(&V::Blank))
                            .cmp(&rank(gi, b.get(gi).unwrap_or(&V::Blank)));
                        if o != Ordering::Equal {
                            return o;
                        }
                    }
                    Ordering::Equal
                });
            }
            let rolled: Vec<ColId> = rolled_at
                .iter()
                .filter_map(|gi| groups.get(*gi).and_then(|g| g.col.lin))
                .collect();
            for (kv, members) in found {
                let mut row = kv.clone();
                if !items.is_empty() {
                    let sub = subset(&t, &members);
                    let filters = self.tab_filters(s.fc, &sub)?;
                    let mut fc = if s.rc.is_empty() {
                        s.fc.child()
                    } else {
                        self.transitioned(s.fc, s.rc)?
                    };
                    let on: HashSet<ColId> = filters.iter().flat_map(|x| x.cols.iter().copied()).collect();
                    self.remove_cols(&mut fc.filters, &on)?;
                    fc.filters.extend(filters);
                    let mut rc: Vec<RowB> = s.rc.to_vec();
                    rc.push(RowB::Tuple {
                        cols: Arc::clone(&group_cols),
                        vals: kv,
                    });
                    let inner = Scope {
                        fc: &fc,
                        rc: &rc,
                        ..*s
                    };
                    self.rolled.push((Arc::clone(&group_cols), rolled.clone()));
                    let mut ext = Vec::with_capacity(items.len());
                    let mut failed = None;
                    for (_, e) in &items {
                        match self.scalar(e, &inner) {
                            Ok(v) => ext.push(v),
                            Err(x) => {
                                failed = Some(x);
                                break;
                            }
                        }
                    }
                    self.rolled.pop();
                    if let Some(x) = failed {
                        return Err(x);
                    }
                    row.extend(ext);
                }
                out_rows.push(row);
                at.push(level as u64);
            }
        }
        // with ROLLUP, a reader sees only the columns it reads (`preview_eval_levels.rs`)
        let mut read = vec![false; cols.len()];
        let whole = !items
            .iter()
            .all(|(_, e)| self.level_reads(e, &cols, &mut read, 0));
        let mut out = Tab::tuples(cols, out_rows);
        if rolled_from.is_some()
            && let Tab::Tuples { levels, .. } = &mut out
        {
            *levels = Some(Arc::new(super::Levels { at, read, whole }));
        }
        Ok(out)
    }

    pub(super) fn summarize_columns(&mut self, args: &[Option<Expr>], s: &Scope) -> Result<Tab, Fail> {
        // a grouping whose items are all aggregations (computed by grouped scans) depends only
        // on its text and its filter context: kept between queries
        let key = self.table_cache_key("SUMMARIZECOLUMNS", args, s)?;
        if let Some(k) = &key
            && let Some(t) = self.cached_table(k)?
        {
            if self.tracing() {
                self.trace_kept_table(t.len());
            }
            return Ok(t);
        }
        let (t, cacheable) = self.summarize_columns_eval(args, s)?;
        if let (Some(k), true) = (key, cacheable) {
            self.keep_table(k, &t)?;
        }
        Ok(t)
    }

    fn summarize_columns_eval(&mut self, args: &[Option<Expr>], s: &Scope) -> Result<(Tab, bool), Fail> {
        let f = "SUMMARIZECOLUMNS";
        let mut groups: Vec<ColId> = Vec::new();
        // each `ROLLUPADDISSUBTOTAL([grand total filter,] group, "name" [, level filter]…)`
        let mut rollups: Vec<Rollup> = Vec::new();
        let mut filters: Vec<Option<Expr>> = vec![None];
        // positions in `filters` of the `NONVISUAL` filter tables
        let mut nonvisual: Vec<usize> = Vec::new();
        let mut i = 0usize;
        while let Some(a) = arg(args, i) {
            match a {
                Expr::Str { .. } => break,
                Expr::Column { table, name, .. } if self.measure_def(table.as_deref(), name).is_none() => {
                    let c = self.col_arg(a, &[], f)?;
                    if groups.contains(&c) {
                        return dax_error("SUMMARIZECOLUMNS(): a group-by column is given twice");
                    }
                    groups.push(c);
                }
                Expr::Call { name, args: ra, .. } if name.eq_ignore_ascii_case("ROLLUPADDISSUBTOTAL") => {
                    rollups.push(self.rollup_arg(ra, &mut groups, s)?);
                }
                Expr::Call { name, .. } if name.eq_ignore_ascii_case("ROLLUPGROUP") => {
                    return dax_error(
                        "ROLLUPGROUP() in SUMMARIZECOLUMNS() is only allowed inside ROLLUPADDISSUBTOTAL()",
                    );
                }
                Expr::Call { name, args: na, .. } if name.eq_ignore_ascii_case("NONVISUAL") => {
                    let Some(inner) = arg(na, 0).filter(|x| self.is_table_expr(x, s.env)) else {
                        return dax_error("NONVISUAL() takes one filter table");
                    };
                    // the engine refuses EXCEPT and INTERSECT straight inside NONVISUAL (not
                    // under FILTER or CALCULATETABLE; Desktop 2.160)
                    if let Expr::Call { name: set, .. } = inner
                        && (set.eq_ignore_ascii_case("EXCEPT") || set.eq_ignore_ascii_case("INTERSECT"))
                    {
                        return dax_error(format!(
                            "{}() can only filter SUMMARIZECOLUMNS() directly, not inside NONVISUAL()",
                            set.to_ascii_uppercase()
                        ));
                    }
                    nonvisual.push(filters.len());
                    filters.push(Some(inner.clone()));
                }
                // the engine allows ROLLUP only in SUMMARIZE (Desktop 2.160)
                Expr::Call { name, .. } if name.eq_ignore_ascii_case("ROLLUP") => {
                    return dax_error(
                        "ROLLUP() can only group the columns of SUMMARIZE(), not of SUMMARIZECOLUMNS()",
                    );
                }
                other if self.is_table_expr(other, s.env) => filters.push(Some(other.clone())),
                _ => {
                    return unsupported(
                        "SUMMARIZECOLUMNS() argument that is not a column, a table or a name",
                    );
                }
            }
            i = i.saturating_add(1);
        }
        let items = pairs(args, i, f)?;
        let scope = Scope { rc: &[], ..*s };
        // A NONVISUAL filter applies to a plain group-by column only (not one a
        // ROLLUPADDISSUBTOTAL rolls up; Desktop 2.160).
        for at in &nonvisual {
            let Some(Some(e)) = filters.get(*at) else {
                return super::internal();
            };
            let t = self.table(e, &scope)?;
            let rolled: HashSet<usize> = rollups
                .iter()
                .flat_map(|r| &r.pairs)
                .flat_map(|p| p.at.iter().copied())
                .collect();
            let plain = |c: ColId| {
                groups
                    .iter()
                    .enumerate()
                    .any(|(gi, g)| *g == c && !rolled.contains(&gi))
            };
            // a column without lineage filters nothing (`NONVISUAL({"East"})`; Desktop 2.160)
            if !self.tab_cols(&t).iter().all(|c| c.lin.is_none_or(plain)) {
                return dax_error("NONVISUAL() filters a column that is not a group-by column");
            }
        }
        let fc = if filters.len() > 1 {
            self.calc_ctx(&filters, &scope)?
        } else {
            s.fc.child()
        };
        // ALLSELECTED restores the filter arguments except the NONVISUAL ones (Desktop 2.160)
        let visual_fc = if nonvisual.is_empty() || !self.shadow {
            None
        } else {
            let visual: Vec<Option<Expr>> = filters
                .iter()
                .enumerate()
                .filter(|(at, _)| !nonvisual.contains(at))
                .map(|(_, e)| e.clone())
                .collect();
            Some(if visual.len() > 1 {
                self.calc_ctx(&visual, &scope)?
            } else {
                s.fc.child()
            })
        };
        let mut cols: Vec<TCol> = Vec::new();
        for c in &groups {
            cols.push(TCol::of(*c));
        }
        // the subtotal flags come after every group-by column, as the engine returns them
        for p in rollups.iter().flat_map(|r| &r.pairs) {
            cols.push(TCol::named(p.name.clone(), Some(DataType::Boolean)));
        }
        for (n, e) in &items {
            cols.push(TCol::named(n.clone(), self.static_type(e, 0)));
        }
        self.check_names(&cols, f)?;
        let saved = std::mem::replace(&mut self.group_cols, groups.clone());
        // In a query, `ALLSELECTED` restores the context with the filter arguments.
        let saved_outer = self.shadow.then(|| {
            let shown = visual_fc.as_ref().map_or_else(|| fc.child(), super::FCtx::child);
            std::mem::replace(&mut self.outer, shown)
        });
        // the detail level, then the subtotal levels: a `ROLLUPADDISSUBTOTAL` of n groups rolls
        // up its last 1, 2 … n groups (Desktop 2.160), and several of them cross their levels.
        // A level's rows have its rolled-up columns blank and their flag columns TRUE. A group's
        // level filter applies to the rows of its level only (it is the last group not rolled
        // up), a grand total filter where every group of its `ROLLUPADDISSUBTOTAL` is rolled up
        // (Desktop 2.160).
        let mut levels: Vec<(Vec<usize>, Vec<&Expr>)> = vec![(Vec::new(), Vec::new())];
        for r in &rollups {
            let mut next = Vec::new();
            for (rolled, extra) in &levels {
                for keep in (0..=r.pairs.len()).rev() {
                    let mut l = rolled.clone();
                    let mut x = extra.clone();
                    for p in r.pairs.iter().skip(keep) {
                        l.extend(p.at.iter().copied());
                    }
                    match keep.checked_sub(1) {
                        Some(last) => x.extend(r.pairs.get(last).and_then(|p| p.filter)),
                        None => x.extend(r.grand),
                    }
                    next.push((l, x));
                }
            }
            if next.len() > MAX_ROLLUP_LEVELS {
                return unsupported(format!(
                    "{f}() with more than {MAX_ROLLUP_LEVELS} subtotal levels"
                ));
            }
            levels = next;
        }
        // items that are one aggregation each: evaluated for every combination by one grouped scan
        let mut direct = Vec::with_capacity(items.len());
        let mut unwrapped: Vec<&Expr> = Vec::with_capacity(items.len());
        for (_, e) in &items {
            let e = match e {
                Expr::Call { name, args: ia, .. } if name.eq_ignore_ascii_case("IGNORE") => {
                    match arg(ia, 0) {
                        Some(x) => x,
                        None => *e,
                    }
                }
                other => *other,
            };
            unwrapped.push(e);
            direct.push(self.direct_agg(e, s.env, 0));
        }
        // reservations of the value vectors and of the rows, by blocks before they are built
        let mut charges: Vec<super::mem::Charge> = Vec::new();
        let width = cols.len();
        let result = (|| -> Result<Vec<Vec<V>>, Fail> {
            let mut rows = Vec::new();
            for (rolled, extra) in levels {
                // the level's own filters, after the filter arguments
                let level_fc;
                let fc = if extra.is_empty() {
                    &fc
                } else {
                    let mut all: Vec<&Expr> = filters.iter().flatten().collect();
                    all.extend(extra);
                    level_fc = self.calc_ctx_with(&all, Vec::new(), &scope)?;
                    &level_fc
                };
                let active: Vec<ColId> = groups
                    .iter()
                    .enumerate()
                    .filter(|(gi, _)| !rolled.contains(gi))
                    .map(|(_, c)| *c)
                    .collect();
                self.group_cols = active.clone();
                let combos = self.listing(!items.is_empty(), |eng| {
                    eng.combos(fc, &active, super::Narrowed::Own)
                })?;
                // the sums of several columns in one pass
                let mut sums: Vec<_> = direct.iter().flatten().copied().collect();
                if self.cells_apply(&scope, &active, &combos) {
                    for (_, e) in direct.iter().zip(&unwrapped).filter(|(d, _)| d.is_none()) {
                        self.cell_sums(CellItem::Expr(e), s.env, &mut sums, 0);
                    }
                }
                self.prefetch_sums(&sums, fc, &active)?;
                let nv = direct.iter().flatten().count();
                let nc = combos.len();
                charges.push(self.charge_bytes(
                    &move || format!("SUMMARIZECOLUMNS()'s {nv} value columns over {nc} combinations"),
                    nc.saturating_mul(nv).saturating_mul(std::mem::size_of::<V>()),
                )?);
                let read = unwrapped.iter().map(|e| CellItem::Expr(e));
                self.read_dates_first(read, fc, &active, &combos)?;
                let mut vectors: Vec<Option<Vec<V>>> = Vec::with_capacity(items.len());
                for (d, e) in direct.iter().zip(&unwrapped) {
                    vectors.push(match d {
                        Some((agg, c)) => self.vector_agg(*agg, *c, fc, &active, &combos)?,
                        // a row iterator over a fact: every cell from one grouped scan; else a
                        // measure made of several values, from the scans it reads
                        None => match self.vector_iter(e, s, fc, &active, &combos, 0)? {
                            Some(v) => Some(v),
                            None => self
                                .cell_form(CellItem::Expr(e), &scope, fc, &active, &combos)?
                                .map(|(v, held)| {
                                    charges.push(held);
                                    v
                                }),
                        },
                    });
                }
                // every item computed by grouped scans: no filter context per combination
                let all_vectors = vectors.iter().all(Option::is_some);
                for (ci, combo) in combos.iter().enumerate() {
                    if ci % 4096 == 0 && self.mem.on() {
                        let block = nc.saturating_sub(ci).min(4096);
                        charges.push(self.charge_bytes(
                            &move || format!("SUMMARIZECOLUMNS()'s rows (over {ci} of {nc})"),
                            block.saturating_mul(super::mem::row_bytes(width)),
                        )?);
                    }
                    let mut sub = if all_vectors {
                        super::FCtx::default()
                    } else {
                        fc.child()
                    };
                    let mut row = Vec::with_capacity(cols.len());
                    let mut codes = combo.iter();
                    for (gi, c) in groups.iter().enumerate() {
                        if rolled.contains(&gi) {
                            row.push(V::Blank);
                        } else {
                            let code = codes.next().copied().unwrap_or(0);
                            if !all_vectors {
                                sub.filters.push(self.codes_filter(*c, &[code])?);
                            }
                            row.push(self.value_of_code(*c, code)?);
                        }
                    }
                    for p in rollups.iter().flat_map(|r| &r.pairs) {
                        row.push(V::Bool(p.at.first().is_some_and(|at| rolled.contains(at))));
                    }
                    let inner = Scope {
                        fc: &sub,
                        rc: &[],
                        ..*s
                    };
                    // A row is kept when an expression that is not wrapped in IGNORE is not
                    // blank; with only IGNORE expressions (or none), every combination is kept.
                    let mut any = false;
                    let mut counted = 0usize;
                    for (ii, (_, e)) in items.iter().enumerate() {
                        let (e, ignored) = match e {
                            Expr::Call { name, args: ia, .. } if name.eq_ignore_ascii_case("IGNORE") => {
                                (need(ia, 0, "IGNORE")?, true)
                            }
                            other => (*other, false),
                        };
                        let v = match vectors.get(ii).and_then(Option::as_ref).and_then(|v| v.get(ci)) {
                            Some(v) => v.clone(),
                            None => self.scalar(e, &inner)?,
                        };
                        if !ignored {
                            counted = counted.saturating_add(1);
                            any |= !v.is_blank();
                        }
                        row.push(v);
                    }
                    if counted == 0 || any {
                        rows.push(row);
                    }
                }
            }
            Ok(rows)
        })();
        self.group_cols = saved;
        if let Some(o) = saved_outer {
            self.outer = o;
        }
        let cacheable = direct.iter().all(Option::is_some) || self.pure_args(args);
        Ok((Tab::tuples(cols, result?), cacheable))
    }

    /// The arguments of a `ROLLUPADDISSUBTOTAL` in `SUMMARIZECOLUMNS`: `[grand total filter,]`
    /// then groups (a column or a `ROLLUPGROUP` of columns, added to `groups`), each followed by
    /// its flag column's name and an optional level filter.
    fn rollup_arg<'e>(
        &mut self,
        ra: &'e [Option<Expr>],
        groups: &mut Vec<ColId>,
        s: &Scope,
    ) -> Result<Rollup<'e>, Fail> {
        let f = "ROLLUPADDISSUBTOTAL";
        let mut out = Rollup {
            grand: None,
            pairs: Vec::new(),
        };
        let mut k = 0usize;
        if let Some(first) = arg(ra, 0)
            && !is_group(first)
        {
            if !self.is_table_expr(first, s.env) {
                return dax_error(format!("{f}(): expected a group-by column or a filter table"));
            }
            out.grand = Some(first);
            k = 1;
        }
        while let Some(g) = arg(ra, k) {
            let cols: Vec<&Expr> = match g {
                Expr::Column { .. } => vec![g],
                Expr::Call { name, args: ga, .. } if name.eq_ignore_ascii_case("ROLLUPGROUP") => {
                    ga.iter().flatten().collect()
                }
                _ => return dax_error(format!("{f}(): expected a group-by column or ROLLUPGROUP()")),
            };
            if cols.is_empty() {
                return dax_error("ROLLUPGROUP() needs a column");
            }
            let mut at = Vec::with_capacity(cols.len());
            for c in cols {
                let Expr::Column { .. } = c else {
                    return dax_error("ROLLUPGROUP(): expected columns");
                };
                let c = self.col_arg(c, &[], f)?;
                if groups.contains(&c) {
                    return dax_error("SUMMARIZECOLUMNS(): a group-by column is given twice");
                }
                at.push(groups.len());
                groups.push(c);
            }
            let Some(Expr::Str { value, .. }) = arg(ra, k.saturating_add(1)) else {
                return dax_error(format!(
                    "{f}(): each group-by column is followed by the name of its subtotal column"
                ));
            };
            k = k.saturating_add(2);
            let filter = match arg(ra, k) {
                Some(x) if !is_group(x) => {
                    if !self.is_table_expr(x, s.env) {
                        return dax_error(format!("{f}(): expected a group-by column or a filter table"));
                    }
                    k = k.saturating_add(1);
                    Some(x)
                }
                _ => None,
            };
            out.pairs.push(RollupPair {
                at,
                name: value.clone(),
                filter,
            });
        }
        if out.pairs.is_empty() {
            return dax_error(format!(
                "{f}() needs a group-by column and the name of its subtotal column"
            ));
        }
        Ok(out)
    }

    fn generate_series(&mut self, args: &[Option<Expr>], s: &Scope) -> Result<Tab, Fail> {
        let f = "GENERATESERIES";
        let a = self.scalar(need(args, 0, f)?, s)?;
        let b = self.scalar(need(args, 1, f)?, s)?;
        let st = match arg(args, 2) {
            Some(e) => self.scalar(e, s)?,
            None => V::Num(1.0),
        };
        if a.is_blank() || b.is_blank() || st.is_blank() {
            return dax_error("GENERATESERIES(): a blank argument");
        }
        let (Some(x0), Some(x1), Some(dx)) = (num(&a)?, num(&b)?, num(&st)?) else {
            return dax_error("GENERATESERIES(): a blank argument");
        };
        if dx.partial_cmp(&0.0) != Some(Ordering::Greater)
            || !x0.is_finite()
            || !x1.is_finite()
            || !dx.is_finite()
        {
            return dax_error("GENERATESERIES(): the increment must be a positive number");
        }
        let date = matches!(a, V::Date(_)) || matches!(b, V::Date(_));
        let cur = !date && [&a, &b, &st].iter().any(|v| matches!(v, V::Cur(_)));
        let mut vals = Vec::new();
        // whole numbers a double may not hold are counted as such
        if let Some([from, to, step]) = self.whole_series([&a, &b, &st], args) {
            let rows = to.saturating_sub(from).checked_div(step).unwrap_or(0);
            if rows >= MAX_TABLE_ROWS as i128 {
                return unsupported(format!("{f}() builds more than {MAX_TABLE_ROWS} rows"));
            }
            self.tick(usize::try_from(rows).unwrap_or(0))?;
            let mut x = from;
            while x <= to {
                vals.push(vec![V::whole_result(x)]);
                x = x.saturating_add(step);
            }
            return Ok(Tab::tuples(
                vec![TCol::named("Value", Some(DataType::Int64))],
                vals,
            ));
        }
        if x1 >= x0 {
            let span = ((x1 - x0) / dx).floor();
            if span >= MAX_TABLE_ROWS as f64 {
                return unsupported(format!("{f}() builds more than {MAX_TABLE_ROWS} rows"));
            }
            let n = span as usize;
            self.tick(n)?;
            // The engine adds the increment step by step (0.1 three times is 0.30000000000000004).
            let mut x = x0;
            for _ in 0..=n.saturating_add(1) {
                if x > x1 {
                    break;
                }
                vals.push(vec![if date {
                    V::Date(x)
                } else if cur {
                    match currency::from_f64(x) {
                        Some(c) => V::Cur(c),
                        None => return super::overflow(),
                    }
                } else {
                    V::Num(x)
                }]);
                x += dx;
            }
        }
        let ty = if date {
            Some(DataType::DateTime)
        } else if cur {
            Some(DataType::Decimal)
        } else {
            let mut int = true;
            for i in 0..3 {
                if let Some(e) = arg(args, i) {
                    int &= self.static_type(e, 0) == Some(DataType::Int64);
                }
            }
            Some(if int { DataType::Int64 } else { DataType::Double })
        };
        Ok(Tab::tuples(vec![TCol::named("Value", ty)], vals))
    }

    /// The bounds and the increment (positive) of a `GENERATESERIES` as whole numbers, when they are
    /// and a double may not hold one of them.
    fn whole_series(&mut self, of: [&V; 3], args: &[Option<Expr>]) -> Option<[i128; 3]> {
        if !of.iter().any(|v| matches!(v, V::Whole(_))) {
            return None;
        }
        let mut out = [0; 3];
        for (i, (v, slot)) in of.iter().zip(&mut out).enumerate() {
            *slot = i128::from(v.as_whole()?);
            if !matches!(v, V::Whole(_)) && arg(args, i).is_some_and(|e| self.is_whole(e, &[]) == Some(false))
            {
                return None;
            }
        }
        Some(out)
    }

    fn top_n_table(&mut self, args: &[Option<Expr>], s: &Scope) -> Result<Tab, Fail> {
        let f = "TOPN";
        let n = num(&self.scalar(need(args, 0, f)?, s)?)?.unwrap_or(0.0);
        let source = need(args, 1, f)?;
        // (order-by expression, descending)
        let mut keys_of: Vec<(&Expr, bool)> = Vec::new();
        let mut i = 2usize;
        while let Some(e) = arg(args, i) {
            i = i.saturating_add(1);
            let mut desc = true;
            if let Some(o) = arg(args, i) {
                let order = match o {
                    Expr::Name { .. } => match keyword(o).as_deref() {
                        Some("ASC") => Some(false),
                        Some("DESC") => Some(true),
                        _ => None,
                    },
                    Expr::Number { .. } | Expr::Bool { .. } => Some(!truth(&self.scalar(o, s)?)?),
                    _ => None,
                };
                if let Some(d) = order {
                    desc = d;
                    i = i.saturating_add(1);
                }
            }
            keys_of.push((e, desc));
        }
        // over a grouping of aggregations: only the kept groups' rows are built
        if n >= 1.0
            && let Some((t, _)) = self.top_n_grouping(n, source, &keys_of, s, false)?
        {
            return Ok(t);
        }
        let t = self.table(source, s)?;
        let len = t.len();
        if n.partial_cmp(&1.0).is_none_or(|o| o == Ordering::Less) {
            return Ok(subset(&t, &[]));
        }
        let take = if n >= len as f64 { len } else { n as usize };
        // the rows of a table with subtotals keep their levels, with the columns the order keys
        // read (`preview_eval_levels.rs`)
        let order: Vec<&Expr> = keys_of.iter().map(|(e, _)| *e).collect();
        if keys_of.is_empty() {
            let picked: Vec<usize> = (0..take).collect();
            let out = subset(&t, &picked);
            return self.keep_levels(&t, out, Some(&picked), &order);
        }
        // the keys: columns of the table when they are (read in place), else evaluated per row
        let direct = self.tuple_keys(&t, &keys_of);
        let keys = match &direct {
            Some(_) => Vec::new(),
            None => match self.each_direct_items(&t, &order, s)? {
                Some(keys) => rows_of_columns(keys, len),
                None => self.each_with(&t, s, |eng, inner| {
                    order
                        .iter()
                        .map(|e| eng.scalar(e, inner))
                        .collect::<Result<Vec<V>, Fail>>()
                })?,
            },
        };
        let tuple_rows = match &t {
            Tab::Tuples { rows, .. } => Some(rows.clone()),
            Tab::Rows { .. } => None,
        };
        let key_of = |row: usize, k: usize| -> &V {
            match (&direct, &tuple_rows) {
                (Some(at), Some(rows)) => at
                    .get(k)
                    .and_then(|i| rows.get(row).and_then(|r| r.get(*i)))
                    .unwrap_or(&V::Blank),
                _ => keys.get(row).and_then(|r| r.get(k)).unwrap_or(&V::Blank),
            }
        };
        let lang = self.lang;
        let cmp = |a: usize, b: usize| -> Ordering {
            for (k, (_, desc)) in keys_of.iter().enumerate() {
                let (x, y) = (key_of(a, k), key_of(b, k));
                let o = sort_cmp(lang, x, y);
                let o = if *desc { o.reverse() } else { o };
                if o != Ordering::Equal {
                    return o;
                }
            }
            Ordering::Equal
        };
        // the rows up to the `take`-th in order (a partial selection), with the rows that tie
        // with it, in order (ties by position: the stable order of a full sort); a first key
        // read once into a typed array narrows the rows compared on every key
        let picked = match take
            .checked_sub(1)
            .and_then(|_| TopKey::read(len, |i| key_of(i, 0)))
        {
            Some(k0) => {
                let first_desc = keys_of.first().is_some_and(|(_, d)| *d);
                let cands = k0.candidates(take, first_desc);
                let full = |a: usize, b: usize| -> Ordering {
                    let o = k0.cmp_rows(a, b);
                    let o = if first_desc { o.reverse() } else { o };
                    o.then_with(|| {
                        for (k, (_, desc)) in keys_of.iter().enumerate().skip(1) {
                            let o = sort_cmp(lang, key_of(a, k), key_of(b, k));
                            let o = if *desc { o.reverse() } else { o };
                            if o != Ordering::Equal {
                                return o;
                            }
                        }
                        Ordering::Equal
                    })
                };
                top_rows(cands, take, &full)
            }
            None => {
                let desc = keys_of.first().is_some_and(|(_, d)| *d);
                let cands = first_texts(lang, len, take, desc, |i| key_of(i, 0));
                top_rows(cands.unwrap_or_else(|| (0..len).collect()), take, &cmp)
            }
        };
        let out = subset(&t, &picked);
        self.keep_levels(&t, out, Some(&picked), &order)
    }

    /// The positions of the `TOPN` order keys in a table of values when each is one of its
    /// columns (`[Name]` of a computed column, `T[c]` of a column with that lineage), read in
    /// place instead of evaluated row by row; `None` otherwise.
    fn tuple_keys(&mut self, t: &Tab, keys_of: &[(&Expr, bool)]) -> Option<Vec<usize>> {
        let Tab::Tuples { cols, .. } = t else {
            return None;
        };
        let mut at = Vec::with_capacity(keys_of.len());
        for (e, _) in keys_of {
            let Expr::Column {
                table,
                name,
                variation: None,
                ..
            } = e
            else {
                return None;
            };
            let i = match table {
                None => {
                    // as `ext_value`: the first column of that name, when it has no lineage
                    let i = cols
                        .iter()
                        .position(|c| self.tcol_name(c).eq_ignore_ascii_case(name))?;
                    if cols.get(i).is_some_and(|c| c.lin.is_some()) {
                        return None;
                    }
                    i
                }
                Some(tn) => {
                    if self.measure_def(Some(tn), name).is_some() {
                        return None;
                    }
                    let c = self.col_id(tn, name)?;
                    cols.iter().position(|x| x.lin == Some(c))?
                }
            };
            at.push(i);
        }
        Some(at)
    }

    /// One `Date` column of the days `lo..=hi`.
    fn calendar(&mut self, lo: i64, hi: i64) -> Result<Tab, Fail> {
        if lo > hi {
            return dax_error("CALENDAR(): the start date is after the end date");
        }
        let n = usize::try_from(hi.saturating_sub(lo)).unwrap_or(usize::MAX);
        if n >= MAX_TABLE_ROWS {
            return unsupported(format!("a calendar of more than {MAX_TABLE_ROWS} days"));
        }
        self.tick(n)?;
        let rows = (lo..=hi).map(|d| vec![V::Date(d as f64)]).collect();
        Ok(Tab::tuples(
            vec![TCol::named("Date", Some(DataType::DateTime))],
            rows,
        ))
    }

    /// First and last day over the date columns of the model's data tables (not calculated
    /// tables or calculated columns), as `CALENDARAUTO` reads them.
    fn model_date_range(&mut self) -> Result<Option<(i64, i64)>, Fail> {
        let model = self.model;
        let mut found: Vec<ColId> = Vec::new();
        for t in &model.tables {
            if t.partitions
                .iter()
                .any(|p| p.source_type.eq_ignore_ascii_case("calculated"))
            {
                continue;
            }
            for c in &t.columns {
                if c.expression.is_none()
                    && c.data_type == DataType::DateTime
                    && let Some(id) = self.col_id(&t.name, &c.name)
                {
                    found.push(id);
                }
            }
        }
        let mut range: Option<(i64, i64)> = None;
        for c in found {
            let d = self.all_dates(c)?;
            if let (Some(first), Some(last)) = (d.first(), d.last()) {
                range = Some(match range {
                    None => (first.0, last.0),
                    Some((a, b)) => (a.min(first.0), b.max(last.0)),
                });
            }
        }
        Ok(range)
    }

    fn datatable(&mut self, args: &[Option<Expr>], s: &Scope) -> Result<Tab, Fail> {
        let f = "DATATABLE";
        let Some(Expr::TableCtor { rows, .. }) = args.last().and_then(Option::as_ref) else {
            return unsupported("DATATABLE() without its rows");
        };
        let mut cols = Vec::new();
        let mut i = 0usize;
        while i.saturating_add(1) < args.len() {
            let Some(Expr::Str { value, .. }) = arg(args, i) else {
                return unsupported("DATATABLE() column name");
            };
            let ty = match arg(args, i.saturating_add(1)).and_then(keyword).as_deref() {
                Some("INTEGER") => DataType::Int64,
                Some("DOUBLE") => DataType::Double,
                Some("STRING") => DataType::String,
                Some("BOOLEAN") => DataType::Boolean,
                Some("CURRENCY") => DataType::Decimal,
                Some("DATETIME") => DataType::DateTime,
                _ => return unsupported("DATATABLE() column type"),
            };
            cols.push(TCol::named(value.clone(), Some(ty)));
            i = i.saturating_add(2);
        }
        self.check_names(&cols, f)?;
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let items: Vec<&Expr> = match r {
                Expr::Tuple { items, .. } => items.iter().collect(),
                Expr::TableCtor { rows: inner, .. } => inner.iter().collect(),
                other => vec![other],
            };
            if items.len() != cols.len() {
                return dax_error("DATATABLE(): a row does not have a value for each column");
            }
            let mut row = Vec::with_capacity(cols.len());
            for (c, e) in cols.iter().zip(items) {
                let v = self.scalar(e, s)?;
                row.push(if v.is_blank() {
                    V::Blank
                } else {
                    match c.ty {
                        Some(DataType::Int64) => match big_whole(&v) {
                            Some(n) => V::whole(n),
                            None => V::whole_of(num(&v)?.unwrap_or(0.0).trunc()),
                        },
                        Some(DataType::Double) => V::Num(num(&v)?.unwrap_or(0.0)),
                        Some(DataType::String) => V::Text(text_of(&v)),
                        Some(DataType::Boolean) => V::Bool(truth(&v)?),
                        Some(DataType::Decimal) => match num(&v)?.and_then(currency::from_f64) {
                            Some(n) => V::Cur(n),
                            None => return super::overflow(),
                        },
                        _ => match &v {
                            V::Text(t) => match parse_date_text(t) {
                                Some(x) => V::Date(x),
                                None => return dax_error(format!("DATATABLE(): `{t}` is not a date")),
                            },
                            other => V::Date(num(other)?.unwrap_or(0.0)),
                        },
                    }
                });
            }
            out.push(row);
        }
        Ok(Tab::tuples(cols, out))
    }

    /// Whether the value of `e` is a whole number, by its type in the row contexts `rc`; `None`: its
    /// type is not known.
    pub(super) fn is_whole(&mut self, e: &Expr, rc: &[RowB]) -> Option<bool> {
        let mut scope: Vec<TCol> = Vec::new();
        for b in rc.iter().rev() {
            if let RowB::Tuple { cols, .. } = b {
                scope.extend(cols.iter().cloned());
            }
        }
        self.type_in(e, &scope)
            .map(|t| matches!(t, DataType::Int64 | DataType::Boolean))
    }

    /// The type of the values of `body` on the rows of `src`, when it can be told.
    pub(super) fn iterated_type(&mut self, src: &Expr, body: &Expr) -> Option<DataType> {
        match self.static_cols(src, 0) {
            Some(cols) => self.type_with(body, cols, 0),
            None => self.static_type(body, 0),
        }
    }

    /// [`Engine::static_type`] with `[Name]` read as a column of a table with columns `scope`.
    fn type_in(&mut self, e: &Expr, scope: &[TCol]) -> Option<DataType> {
        let saved = std::mem::replace(&mut self.type_scope, scope.to_vec());
        let t = self.static_type(e, 0);
        self.type_scope = saved;
        t
    }

    /// [`Engine::type_in`] at a depth, inner columns `cols` found before the outer ones.
    fn type_with(&mut self, e: &Expr, cols: Vec<TCol>, depth: usize) -> Option<DataType> {
        let mut scope = cols;
        scope.extend(self.type_scope.iter().cloned());
        let saved = std::mem::replace(&mut self.type_scope, scope);
        let t = self.static_type(e, depth);
        self.type_scope = saved;
        t
    }

    /// The type of a visual calculation over a table of columns `cols`, `None` when its values say
    /// it. Visual calculations compute dates as numbers: one whose use of a date cannot be told is
    /// refused.
    pub(super) fn calculation_type(&mut self, e: &Expr, cols: &[TCol]) -> Result<Option<DataType>, Fail> {
        let date = Some(DataType::DateTime);
        let mut dates = false;
        let mut stack = vec![e];
        while let Some(x) = stack.pop() {
            match x {
                Expr::Column { .. } => dates |= self.type_with(x, cols.to_vec(), 0) == date,
                Expr::Call { args, .. } => stack.extend(args.iter().flatten()),
                Expr::Unary { operand, .. } => stack.push(operand),
                Expr::Binary { op, lhs, rhs, .. } => {
                    if op == "&"
                        && [lhs, rhs]
                            .iter()
                            .any(|x| self.type_with(x, cols.to_vec(), 0) == date)
                    {
                        return unsupported("a date joined to a text in a visual calculation");
                    }
                    stack.push(lhs);
                    stack.push(rhs);
                }
                Expr::Chain { operands, .. } => stack.extend(operands),
                Expr::Var { bindings, body, .. } => {
                    stack.extend(bindings.iter().map(|b| &b.value));
                    stack.push(body);
                }
                Expr::TableCtor { rows: items, .. } | Expr::Tuple { items, .. } => stack.extend(items),
                Expr::Number { .. } | Expr::Str { .. } | Expr::Bool { .. } | Expr::Name { .. } => {}
            }
        }
        let ty = self.type_with(e, cols.to_vec(), 0);
        if ty.is_none() && dates {
            return unsupported("a visual calculation of dates whose type cannot be told");
        }
        Ok(ty)
    }

    /// The columns `[Value]`, or `[Value1]`, `[Value2]`… of a table constructor of `width`
    /// columns, each with one type: numbers widen, any other mix is text (`{1, "a"}` is a text
    /// column, `{1, 2.5}` a double one; Desktop 2.158).
    pub(super) fn ctor_cols(&mut self, rows: &[Expr], width: usize, depth: usize) -> Vec<TCol> {
        (1..=width)
            .map(|i| {
                let name = if width == 1 {
                    "Value".to_string()
                } else {
                    format!("Value{i}")
                };
                let mut ty: Option<DataType> = None;
                for r in rows {
                    let item = match r {
                        Expr::Tuple { items, .. } => items.get(i.saturating_sub(1)),
                        other => Some(other),
                    };
                    if let Some(t) = item.and_then(|e| self.static_type(e, depth)) {
                        ty = Some(match (ty, t) {
                            (None, t) => t,
                            (Some(a), b) if a == b => a,
                            (Some(DataType::Int64), DataType::Decimal)
                            | (Some(DataType::Decimal), DataType::Int64) => DataType::Decimal,
                            (
                                Some(DataType::Int64 | DataType::Double | DataType::Decimal),
                                DataType::Int64 | DataType::Double | DataType::Decimal,
                            ) => DataType::Double,
                            _ => DataType::String,
                        });
                    }
                }
                TCol::named(name, ty)
            })
            .collect()
    }

    /// Puts the variables of `bindings` in scope for the type of an expression, each with the
    /// columns of the table it holds and the type of the scalar it holds, as far as they can be
    /// told without evaluating it (a binding reads the ones before it).
    fn bind_types(&mut self, bindings: &[bicraft_dax::ast::Binding], depth: usize) {
        for b in bindings {
            let c = self.static_cols(&b.value, depth);
            let t = if c.is_none() {
                self.static_type(&b.value, depth)
            } else {
                None
            };
            self.type_tables.push((b.name.clone(), c, t));
        }
    }

    /// The columns of a table expression, with their types, when they can be told without
    /// evaluating it: what `[Name]` reads in an iterator over it (`SUMX(SELECTCOLUMNS(…, "i",
    /// T[Int]), [i])` is an integer, as in the engine; Desktop 2.160).
    pub(super) fn static_cols(&mut self, e: &Expr, depth: usize) -> Option<Vec<TCol>> {
        if depth > MAX_TYPE_DEPTH {
            return None;
        }
        let d = depth.saturating_add(1);
        let col = |eng: &Self, e: &Expr| match e {
            Expr::Column {
                table: Some(t),
                name,
                variation: None,
                ..
            } => eng.col_id(t, name).map(TCol::of),
            _ => None,
        };
        match e {
            Expr::Name { name, .. } => {
                if let Some((_, c, _)) = self
                    .type_tables
                    .iter()
                    .rev()
                    .find(|(n, ..)| n.eq_ignore_ascii_case(name))
                {
                    return c.clone();
                }
                let t = self.table_id(name)?;
                Some(self.value_cols(t).into_iter().map(TCol::of).collect())
            }
            Expr::Var { bindings, body, .. } => {
                let n = self.type_tables.len();
                self.bind_types(bindings, d);
                let out = self.static_cols(body, d);
                self.type_tables.truncate(n);
                out
            }
            Expr::TableCtor { rows, .. } => {
                let width = match rows.first() {
                    Some(Expr::Tuple { items, .. }) => items.len(),
                    _ => 1,
                };
                Some(self.ctor_cols(rows, width, d))
            }
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                match up.as_str() {
                    "FILTER" | "CALCULATETABLE" | "KEEPFILTERS" | "EXCEPT" | "INTERSECT" => {
                        self.static_cols(arg(args, 0)?, d)
                    }
                    "TOPN" | "SAMPLE" | "TOPNSKIP" => self.static_cols(arg(args, 1)?, d),
                    // the first table's columns, each of a type wide enough for every table
                    "UNION" => {
                        let mut out = self.static_cols(arg(args, 0)?, d)?;
                        for a in args.iter().skip(1).flatten() {
                            let more = self.static_cols(a, d)?;
                            for (c, m) in out.iter_mut().zip(&more) {
                                let ty = |eng: &Self, c: &TCol| {
                                    c.ty.or_else(|| c.lin.and_then(|l| eng.col_type(l)))
                                };
                                let w = widen(ty(self, c), ty(self, m));
                                *c = TCol::named(self.tcol_name(c), w);
                            }
                        }
                        Some(out)
                    }
                    "VALUES" | "DISTINCT" | "ALL" | "ALLNOBLANKROW" | "ALLSELECTED" => {
                        let first = arg(args, 0)?;
                        if matches!(first, Expr::Column { .. }) {
                            args.iter().flatten().map(|a| col(self, a)).collect()
                        } else {
                            self.static_cols(first, d)
                        }
                    }
                    "SELECTCOLUMNS" => {
                        let inner = self.static_cols(arg(args, 0)?, d).unwrap_or_default();
                        let mut out = Vec::new();
                        let mut i = 1usize;
                        while i < args.len() {
                            match arg(args, i) {
                                Some(Expr::Str { value, .. }) => {
                                    let e = arg(args, i.saturating_add(1))?;
                                    out.push(TCol::named(value.clone(), self.type_with(e, inner.clone(), d)));
                                    i = i.saturating_add(2);
                                }
                                Some(e @ Expr::Column { name, .. }) => {
                                    out.push(TCol::named(name.clone(), self.type_with(e, inner.clone(), d)));
                                    i = i.saturating_add(1);
                                }
                                _ => return None,
                            }
                        }
                        Some(out)
                    }
                    "ADDCOLUMNS" => {
                        let mut out = self.static_cols(arg(args, 0)?, d)?;
                        for (n, e) in pairs(args, 1, &up).ok()? {
                            let ty = self.type_with(e, out.clone(), d);
                            out.push(TCol::named(n, ty));
                        }
                        Some(out)
                    }
                    "ROW" => {
                        let mut out = Vec::new();
                        for (n, e) in pairs(args, 0, &up).ok()? {
                            out.push(TCol::named(n, self.static_type(e, d)));
                        }
                        Some(out)
                    }
                    // group-by columns (inside ROLLUP, ROLLUPGROUP or ROLLUPADDISSUBTOTAL too),
                    // then the named expressions
                    "SUMMARIZE" | "GROUPBY" | "SUMMARIZECOLUMNS" => {
                        let from = if up == "SUMMARIZECOLUMNS" { 0 } else { 1 };
                        let mut out = Vec::new();
                        let mut i = from;
                        while let Some(a) = arg(args, i) {
                            match a {
                                Expr::Str { .. } => break,
                                Expr::Column { .. } => out.push(col(self, a)?),
                                Expr::Call {
                                    name, args: inner, ..
                                } if name.eq_ignore_ascii_case("ROLLUP")
                                    || name.eq_ignore_ascii_case("ROLLUPGROUP") =>
                                {
                                    for c in inner.iter().flatten() {
                                        match c {
                                            Expr::Call { args: g, .. } => {
                                                for c in g.iter().flatten() {
                                                    out.push(col(self, c)?);
                                                }
                                            }
                                            c => out.push(col(self, c)?),
                                        }
                                    }
                                }
                                // subtotal flags: not told here
                                Expr::Call { name, .. }
                                    if name.eq_ignore_ascii_case("ROLLUPADDISSUBTOTAL") =>
                                {
                                    return None;
                                }
                                // a filter table
                                _ if up == "SUMMARIZECOLUMNS" => {}
                                _ => return None,
                            }
                            i = i.saturating_add(1);
                        }
                        for (n, e) in pairs(args, i, &up).ok()? {
                            out.push(TCol::named(n, self.static_type(e, d)));
                        }
                        Some(out)
                    }
                    "DATATABLE" => {
                        let mut out = Vec::new();
                        let mut i = 0usize;
                        while let (Some(Expr::Str { value, .. }), Some(t)) =
                            (arg(args, i), arg(args, i.saturating_add(1)))
                        {
                            let ty = match keyword(t).as_deref() {
                                Some("INTEGER") => DataType::Int64,
                                Some("DOUBLE") => DataType::Double,
                                Some("CURRENCY") => DataType::Decimal,
                                Some("STRING") => DataType::String,
                                Some("BOOLEAN") => DataType::Boolean,
                                Some("DATETIME") => DataType::DateTime,
                                _ => return None,
                            };
                            out.push(TCol::named(value.clone(), Some(ty)));
                            i = i.saturating_add(2);
                        }
                        Some(out)
                    }
                    "GENERATESERIES" => {
                        let mut ty = None;
                        for a in args.iter().flatten() {
                            ty = widen(ty, Some(self.static_type(a, d)?));
                        }
                        Some(vec![TCol::named("Value", ty)])
                    }
                    "CROSSJOIN"
                    | "NATURALINNERJOIN"
                    | "NATURALLEFTOUTERJOIN"
                    | "GENERATE"
                    | "GENERATEALL" => {
                        let mut out = Vec::new();
                        for a in args.iter().flatten() {
                            out.extend(self.static_cols(a, d)?);
                        }
                        Some(out)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The data type of a scalar expression when it can be told without evaluating it.
    pub(super) fn static_type(&mut self, e: &Expr, depth: usize) -> Option<DataType> {
        use DataType as D;
        if depth > MAX_TYPE_DEPTH {
            return None;
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Number { text, .. } => Some(if text.contains(['.', 'e', 'E']) {
                D::Double
            } else {
                D::Int64
            }),
            Expr::Str { .. } => Some(D::String),
            Expr::Bool { .. } => Some(D::Boolean),
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => {
                if table.is_none()
                    && let Some(c) = self
                        .type_scope
                        .iter()
                        .find(|c| self.tcol_name(c).eq_ignore_ascii_case(name))
                        .cloned()
                {
                    return c.ty.or_else(|| c.lin.and_then(|l| self.col_type(l)));
                }
                if let Some(m) = self.measure_def(table.as_deref(), name) {
                    let body = m.expr.clone()?;
                    let saved = std::mem::take(&mut self.type_scope);
                    let t = self.static_type(&body, d.saturating_add(1));
                    self.type_scope = saved;
                    return t;
                }
                if bicraft_dax::format_string_ref(name)
                    .is_some_and(|m| self.measure_def(table.as_deref(), m).is_some())
                {
                    return Some(D::String);
                }
                let t = table.as_deref()?;
                let c = self.col_id(t, name)?;
                self.col_type(c)
            }
            Expr::Unary { op, operand, .. } => match op.to_ascii_uppercase().as_str() {
                "NOT" => Some(D::Boolean),
                // the opposite of a date is a number (Desktop 2.159)
                "-" => match self.static_type(operand, d) {
                    Some(D::DateTime) => Some(D::Double),
                    t => t,
                },
                _ => self.static_type(operand, d),
            },
            Expr::Binary { op, lhs, rhs, .. } => match op.to_ascii_uppercase().as_str() {
                "&" => Some(D::String),
                "=" | "==" | "<>" | "<" | "<=" | ">" | ">=" | "&&" | "||" | "IN" => Some(D::Boolean),
                "^" => Some(D::Double),
                _ => {
                    let (a, b) = (self.static_type(lhs, d)?, self.static_type(rhs, d)?);
                    Some(arithmetic_type(op, a, b))
                }
            },
            Expr::Chain { operands, ops, .. } => {
                let mut rest = operands.iter();
                let mut t = self.static_type(rest.next()?, d)?;
                for (op, x) in ops.iter().zip(rest) {
                    t = arithmetic_type(op, t, self.static_type(x, d)?);
                }
                Some(t)
            }
            Expr::Var { bindings, body, .. } => {
                // the tables and scalars it binds, for an iterator over them and the variables
                // the body reads (`VAR x = 1 RETURN x` is an integer, as in the engine; Desktop
                // 2.161.851.0)
                let n = self.type_tables.len();
                self.bind_types(bindings, d);
                let t = self.static_type(body, d);
                self.type_tables.truncate(n);
                t
            }
            // a variable: the type of the scalar it holds
            Expr::Name { name, .. } => self
                .type_tables
                .iter()
                .rev()
                .find(|(n, ..)| n.eq_ignore_ascii_case(name))
                .and_then(|(.., t)| *t),
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                let first = |eng: &mut Self| arg(args, 0).and_then(|a| eng.static_type(a, d));
                match up.as_str() {
                    "COUNTROWS"
                    | "COUNT"
                    | "COUNTA"
                    | "COUNTX"
                    | "COUNTAX"
                    | "COUNTBLANK"
                    | "DISTINCTCOUNT"
                    | "DISTINCTCOUNTNOBLANK"
                    | "RANKX"
                    | "DATEDIFF"
                    | "YEAR"
                    | "MONTH"
                    | "DAY"
                    | "QUARTER"
                    | "WEEKDAY"
                    | "WEEKNUM"
                    | "HOUR"
                    | "MINUTE"
                    | "SECOND"
                    | "LEN"
                    | "INT"
                    | "ROWNUMBER"
                    | "RANK"
                    | "FIND"
                    | "SEARCH"
                    | "UNICODE"
                    | "SIGN"
                    | "GCD"
                    | "LCM"
                    | "QUOTIENT"
                    | "BITAND"
                    | "BITOR"
                    | "BITXOR"
                    | "BITLSHIFT"
                    | "BITRSHIFT"
                    | "PATHLENGTH"
                    | "NETWORKDAYS" => Some(D::Int64),
                    "PI" | "SIN" | "COS" | "TAN" | "ASIN" | "ACOS" | "ATAN" | "SINH" | "COSH" | "TANH"
                    | "ASINH" | "ACOSH" | "ATANH" | "COT" | "COTH" | "DEGREES" | "RADIANS" | "LOG10"
                    | "SQRTPI" | "FACT" | "COMBIN" | "COMBINA" | "PERMUT" | "YEARFRAC" => Some(D::Double),
                    // Rounded to a multiple: the type of the significance (a whole number gives an
                    // integer; Desktop 2.159).
                    "CEILING" | "FLOOR" | "MROUND" | "ISO.CEILING" => {
                        let sig = arg(args, 1).map(|a| self.static_type(a, d));
                        if first(self) == Some(D::Decimal) || sig == Some(Some(D::Decimal)) {
                            Some(D::Decimal)
                        } else {
                            match sig {
                                None | Some(Some(D::Int64 | D::Boolean)) => Some(D::Int64),
                                _ => Some(D::Double),
                            }
                        }
                    }
                    "EVEN" | "ODD" => match first(self) {
                        Some(D::Double) => Some(D::Double),
                        _ => Some(D::Int64),
                    },
                    "TIME" | "TIMEVALUE" => Some(D::DateTime),
                    "ISEVEN" | "ISODD" | "ISNUMBER" | "ISTEXT" | "ISNONTEXT" | "ISLOGICAL" | "ISERROR"
                    | "PATHCONTAINS" => Some(D::Boolean),
                    "CONVERT" => match arg(args, 1).and_then(super::keyword).as_deref() {
                        Some("INTEGER") => Some(D::Int64),
                        Some("DOUBLE") => Some(D::Double),
                        Some("CURRENCY") => Some(D::Decimal),
                        Some("STRING") => Some(D::String),
                        Some("BOOLEAN") => Some(D::Boolean),
                        Some("DATETIME") => Some(D::DateTime),
                        _ => None,
                    },
                    "PATHITEM" | "PATHITEMREVERSE" => match arg(args, 2) {
                        None => Some(D::String),
                        Some(e) => match (super::keyword(e).as_deref(), e) {
                            (Some("INTEGER"), _) => Some(D::Int64),
                            (Some("TEXT"), _) => Some(D::String),
                            (_, Expr::Number { text, .. }) => {
                                Some(if text == "1" { D::Int64 } else { D::String })
                            }
                            _ => None,
                        },
                    },
                    "IFERROR" => {
                        let a = first(self);
                        let b = arg(args, 1).and_then(|x| self.static_type(x, d));
                        widen(a, b)
                    }
                    "VALUE" => Some(D::Double),
                    "MOD" => match (first(self), arg(args, 1).and_then(|a| self.static_type(a, d))) {
                        (Some(D::Int64), Some(D::Int64)) => Some(D::Int64),
                        _ => Some(D::Double),
                    },
                    // visual calculations: the value of the cells they walk to
                    "RUNNINGSUM" | "PREVIOUS" | "NEXT" | "FIRST" | "LAST" | "COLLAPSE" | "COLLAPSEALL"
                    | "EXPAND" | "EXPANDALL" | "LOOKUP" | "LOOKUPWITHTOTALS" => first(self),
                    "ISATLEVEL" => Some(D::Boolean),
                    "MOVINGAVERAGE" | "AVERAGE" | "AVERAGEX" | "MEDIAN" | "MEDIANX" | "DIVIDE"
                    | "STDEV.S" | "STDEV.P" | "VAR.S" | "VAR.P" | "SQRT" | "POWER" | "LN" | "LOG" | "EXP"
                    | "PERCENTILE.INC" => match (up.as_str(), first(self)) {
                        ("MOVINGAVERAGE" | "AVERAGE" | "MEDIAN", Some(D::Decimal)) => Some(D::Decimal),
                        _ => Some(D::Double),
                    },
                    // two-argument MIN and MAX: the wider type of both (Desktop 2.159)
                    "MIN" | "MAX" if args.len() == 2 => {
                        let a = first(self);
                        let b = arg(args, 1).and_then(|x| self.static_type(x, d));
                        widen(a, b)
                    }
                    // rounding keeps the type: ROUND(5, 2) and TRUNC(5) are integers (Desktop 2.159)
                    "SUM" | "MIN" | "MAX" | "FIRSTNONBLANK" | "LASTNONBLANK" | "ABS" | "CALCULATE"
                    | "COALESCE" | "SELECTEDVALUE" | "ROUND" | "ROUNDUP" | "ROUNDDOWN" => first(self),
                    "TRUNC" => match first(self) {
                        Some(D::Int64) => Some(D::Int64),
                        _ => Some(D::Double),
                    },
                    // `[Name]` read in the table's columns; over a table whose columns are not
                    // known here: a number, as most are
                    "SUMX" | "MINX" | "MAXX" => {
                        let cols = arg(args, 0).and_then(|t| self.static_cols(t, d));
                        let t = match (arg(args, 1), cols) {
                            (Some(a), Some(cols)) => self.type_with(a, cols, d),
                            (Some(a), None) => self.static_type(a, d),
                            (None, _) => None,
                        };
                        match t {
                            Some(t) => Some(t),
                            None if up == "SUMX" => Some(D::Double),
                            None => None,
                        }
                    }
                    "DATE" | "EOMONTH" | "EDATE" | "TODAY" | "NOW" | "UTCTODAY" | "UTCNOW" | "DATEVALUE"
                    | "MINDATE" => Some(D::DateTime),
                    "FORMAT" | "CONCATENATE" | "CONCATENATEX" | "LEFT" | "RIGHT" | "MID" | "UPPER"
                    | "LOWER" | "TRIM" | "SUBSTITUTE" | "REPLACE" | "REPT" | "FIXED" | "UNICHAR"
                    | "COMBINEVALUES" | "NAMEOF" => Some(D::String),
                    "CURRENCY" => Some(D::Decimal),
                    "TRUE"
                    | "FALSE"
                    | "NOT"
                    | "AND"
                    | "OR"
                    | "ISBLANK"
                    | "ISEMPTY"
                    | "HASONEVALUE"
                    | "ISFILTERED"
                    | "ISINSCOPE"
                    | "ISSUBTOTAL"
                    | "CONTAINS"
                    | "CONTAINSSTRING"
                    | "CONTAINSSTRINGEXACT"
                    | "EXACT" => Some(D::Boolean),
                    "IF" | "IF.EAGER" => {
                        let a = arg(args, 1).and_then(|x| self.static_type(x, d));
                        let b = match arg(args, 2) {
                            Some(x) => self.static_type(x, d),
                            None => a,
                        };
                        if a == b { a } else { None }
                    }
                    // a value, then a case and its result in turns, and the others' result
                    "SWITCH" => {
                        let n = args.len();
                        let results = (2..n).filter(|i| i % 2 == 0 || i.saturating_add(1) == n);
                        let mut of = results.map(|i| arg(args, i).and_then(|x| self.static_type(x, d)));
                        let t = of.next().flatten();
                        if of.all(|x| x == t) { t } else { None }
                    }
                    "RELATED" | "IGNORE" | "MAXA" | "MINA" => first(self),
                    // the expression's type, as CALCULATE (Desktop 2.160: an integer measure's
                    // TOTALYTD is int64)
                    "TOTALYTD"
                    | "TOTALQTD"
                    | "TOTALMTD"
                    | "TOTALWTD"
                    | "OPENINGBALANCEWEEK"
                    | "OPENINGBALANCEMONTH"
                    | "OPENINGBALANCEQUARTER"
                    | "OPENINGBALANCEYEAR"
                    | "CLOSINGBALANCEWEEK"
                    | "CLOSINGBALANCEMONTH"
                    | "CLOSINGBALANCEQUARTER"
                    | "CLOSINGBALANCEYEAR" => first(self),
                    "LOOKUPVALUE" => first(self),
                    "FIRSTNONBLANKVALUE" | "LASTNONBLANKVALUE" => {
                        arg(args, 1).and_then(|a| self.static_type(a, d))
                    }
                    "RANK.EQ" => Some(D::Int64),
                    "PRODUCT" | "PRODUCTX" | "GEOMEAN" | "GEOMEANX" | "AVERAGEA" | "PERCENTILE.EXC"
                    | "PERCENTILEX.INC" | "PERCENTILEX.EXC" | "STDEVX.S" | "STDEVX.P" | "VARX.S"
                    | "VARX.P" => Some(D::Double),
                    "CONTAINSROW" | "HASONEFILTER" | "ISCROSSFILTERED" => Some(D::Boolean),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

/// The type of `a op b` for `+`, `-`, `*` and `/`. Numbers: the engine's rules, as the evaluator
/// applies them (`currency::binary_kind`: Currency × Currency is a double, Currency × double is
/// Currency, …).
fn arithmetic_type(op: &str, a: DataType, b: DataType) -> DataType {
    use DataType as D;
    let kind = |t: DataType| match t {
        D::Int64 | D::Boolean => Some(currency::Kind::Int),
        D::Decimal => Some(currency::Kind::Currency),
        D::Double => Some(currency::Kind::Real),
        _ => None,
    };
    let c = op.chars().next().unwrap_or('+');
    match (a, b) {
        // a date plus a number, or a date minus anything, is a date; a number minus a date is a
        // number (Desktop 2.159)
        (D::DateTime, _) | (_, D::DateTime) if c == '+' => D::DateTime,
        (D::DateTime, _) if c == '-' => D::DateTime,
        _ => match (kind(a), kind(b)) {
            (Some(ka), Some(kb)) => match currency::binary_kind(c, ka, kb) {
                currency::Kind::Int => D::Int64,
                currency::Kind::Currency => D::Decimal,
                currency::Kind::Real => D::Double,
            },
            _ => D::Double,
        },
    }
}

/// The type of a value that is one of two types: a number type wide enough for both (an integer
/// and a Currency make a Currency, a double wins), else the type they share.
fn widen(a: Option<DataType>, b: Option<DataType>) -> Option<DataType> {
    use DataType as D;
    let num = |t: DataType| match t {
        D::Int64 | D::Boolean => Some(0),
        D::Decimal => Some(1),
        D::Double => Some(2),
        _ => None,
    };
    match (a, b) {
        (Some(x), Some(y)) if x == y => Some(x),
        (Some(x), Some(y)) => match (num(x), num(y)) {
            (Some(i), Some(j)) => Some(match i.max(j) {
                0 => D::Int64,
                1 => D::Decimal,
                _ => D::Double,
            }),
            _ => None,
        },
        (Some(x), None) | (None, Some(x)) => Some(x),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::sort_tests::{TEXTS, splitmix};
    use super::super::V;
    use super::{parse_date_text, sort_cmp, sort_rows};
    use bicraft_locale::collation::TextOrder;
    use std::cmp::Ordering;

    #[test]
    fn dates_and_sort_order() {
        assert_eq!(parse_date_text("2024-01-01"), Some(45_292.0));
        assert_eq!(parse_date_text("2024-01-01 12:00:00"), Some(45_292.5));
        assert_eq!(parse_date_text("x"), None);
        assert_eq!(
            sort_cmp(TextOrder::default(), &V::Blank, &V::Num(-5.0)),
            Ordering::Less
        );
        assert_eq!(
            sort_cmp(TextOrder::default(), &V::Num(2.0), &V::Text("a".into())),
            Ordering::Less
        );
        assert_eq!(
            sort_cmp(TextOrder::default(), &V::Text("B".into()), &V::Text("a".into())),
            Ordering::Greater
        );
    }

    #[test]
    fn rows_sort_by_their_order_keys_as_the_values_compare() {
        for case in 0..150u64 {
            let seed = splitmix(case);
            // each language's own letters, and accents compared from the end (fr)
            let lang = TextOrder::for_culture(
                [None, Some("fr-FR"), Some("tr-TR"), Some("da-DK")][(seed >> 5) as usize % 4],
            );
            let n = [0, 1, 2, 31, 33, 64, 600, 2_000][(case % 8) as usize];
            // each key: its direction, whether it is a stored column's, the values it holds
            let keys: Vec<(bool, bool, u64)> = (0..1 + seed % 3)
                .map(|k| splitmix(seed ^ k))
                .map(|r| (r % 2 == 0, r >> 8 & 1 == 0, (r >> 16) % 4))
                .collect();
            let value = |kind: u64, r: u64| match (kind, r % 11) {
                (_, 0) => V::Blank,
                (0 | 1, _) | (3, 1..=3) => {
                    V::Text(format!("{}{}", TEXTS[(r >> 8) as usize % 30], (r >> 20) % 4))
                }
                (_, 4 | 5) => V::Num([f64::INFINITY, -0.0, 0.0, 2.0][(r >> 8) as usize % 4]),
                (_, 6 | 7) => V::Cur((r >> 8) as i64 % 9 * 5_000),
                (3, 8) => V::Bool(r >> 8 & 1 == 0),
                _ => V::Date((r >> 8) as f64 % 5.0),
            };
            let rows: Vec<Vec<V>> = (0..n)
                .map(|r| {
                    keys.iter()
                        .enumerate()
                        .map(|(k, (_, _, kind))| value(*kind, splitmix(seed ^ (r << 9) ^ k as u64)))
                        .collect()
                })
                .collect();
            let mut want: Vec<usize> = (0..rows.len()).collect();
            want.sort_by(|a, b| {
                for (k, (desc, stored, _)) in keys.iter().enumerate() {
                    let o = match (&rows[*a][k], &rows[*b][k]) {
                        (V::Text(x), V::Text(y)) if *stored => lang.compare(x, y),
                        (x, y) => sort_cmp(lang, x, y),
                    };
                    let o = if *desc { o.reverse() } else { o };
                    if o != Ordering::Equal {
                        return o;
                    }
                }
                Ordering::Equal
            });
            let mut got: Vec<usize> = (0..rows.len()).collect();
            let directions: Vec<(bool, bool)> = keys.iter().map(|k| (k.0, k.1)).collect();
            sort_rows(lang, &mut got, &directions, &|r, k| &rows[r][k]);
            assert_eq!(got, want, "case {case}: {n} rows, keys {keys:?}");
        }
    }
}
