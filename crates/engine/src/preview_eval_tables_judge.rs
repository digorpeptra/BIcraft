//! The tables the judge of the tests makes, row by row
//! (`preview_eval_judge.rs`).
//!
//! Role: evaluate dax-expression row (in tests)

use super::super::super::store::Key;
use super::super::Ext;
use super::super::descends;
use super::super::lineage_at;
use super::super::mem;
use super::super::push_row;
use super::super::storage::cells::CellItem;
use super::super::subset;
use super::*;
use bicraft_model::NameCase;
use std::collections::HashSet;
use std::sync::Arc;

/// Most rows of a table a function builds ([`MAX_TABLE_ROWS`], fewer in some tests).
pub(in crate::preview::general) fn max_table_rows() -> usize {
    #[cfg(test)]
    {
        TABLE_ROWS.with(std::cell::Cell::get).unwrap_or(MAX_TABLE_ROWS)
    }
    #[cfg(not(test))]
    {
        MAX_TABLE_ROWS
    }
}

/// A row as the engine identifies stored rows (`DISTINCT`, grouping, `INTERSECT`, `EXCEPT`): blank
/// is `None`, texts are one value when `keys` stores them as one (en-US: ASCII case only).
pub(in crate::preview::general) fn stored_row_key(
    r: &[V],
    keys: &bicraft_vertipaq::system::TextStorage,
) -> Vec<Option<Key>> {
    r.iter().map(|v| v.stored_key(keys)).collect()
}

/// The rows of `t` plus `new` columns with their values (one row of values per row).
pub(in crate::preview::general) fn extend(t: Tab, new: Vec<TCol>, vals: Vec<Vec<V>>) -> Tab {
    match t {
        Tab::Rows { table, rows, ext } => {
            let (mut cols, mut old) = match ext {
                Some(e) => (e.cols.as_ref().clone(), e.vals.to_vec()),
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
                    vals: old.into(),
                })),
            }
        }
        Tab::Tuples { cols, rows, .. } => {
            let mut all = cols.to_vec();
            all.extend(new);
            let rows = rows
                .iter()
                .zip(vals)
                .map(|(r, more)| r.iter().cloned().chain(more).collect());
            Tab::tuples(all, rows.collect())
        }
    }
}

/// Groups, each with its values and the rows it has.
pub(in crate::preview::general) type Groups = Vec<(Vec<V>, Vec<usize>)>;

/// `n` rows of the values `cols` lists by column.
pub(in crate::preview::general) fn rows_of_columns(cols: Vec<Vec<V>>, n: usize) -> Vec<Vec<V>> {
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
pub(in crate::preview::general) fn groups_of_values(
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

pub(in crate::preview::general) fn cap_rows(n: usize, f: &str) -> Result<(), Fail> {
    if n > max_table_rows() {
        return unsupported(format!("{f}() builds more than {MAX_TABLE_ROWS} rows"));
    }
    Ok(())
}

/// A group-by column of `SUMMARIZE`: its lineage and where its value is read.
pub(in crate::preview::general) struct GroupCol {
    pub(in crate::preview::general) col: TCol,
    /// Position in the summarized table's columns; `None`: a column related to its rows.
    pub(in crate::preview::general) pos: Option<usize>,
}

impl Engine<'_, '_> {
    /// The rows `INTERSECT` keeps of `t1` (`out`) spelled as `t2` spells their texts, in the
    /// columns neither table has from the model: the engine gives both tables one dictionary,
    /// filled from the second table first (Desktop 2.161.732.0: `INTERSECT(<"apple", "Apple">,
    /// {"ω", "APPLE"})` gave `APPLE` twice, while a model column keeps its own spelling).
    pub(in crate::preview::general) fn second_spelling(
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

    /// The values `i` of `rows`, made by `e` over a table of columns `scope`, as those of one column: where the results of an
    /// `IF` are amounts and whole numbers, the whole ones are amounts (docs/formats/dax-functions.md, "One type for an
    /// expression"; G1389).
    fn whole_as_amounts(&mut self, rows: &mut [Vec<V>], (i, e): (usize, &Expr), scope: &[TCol], s: &Scope) {
        if super::super::batch::own_types_kept() {
            return;
        }
        if !self.has_currency {
            return;
        }
        let whole = |v: &V| matches!(v, V::Whole(_) | V::Num(_)) && v.as_whole().is_some();
        if !rows.iter().any(|r| r.get(i).is_some_and(whole)) {
            return;
        }
        let ty = self.typing(s.env, true, (s.rc, Some(s.fc)), |eng| eng.type_in(e, scope));
        if ty != Some(DataType::Decimal) {
            return;
        }
        for v in rows.iter_mut().filter_map(|r| r.get_mut(i)).filter(|v| whole(v)) {
            *v = as_type(v, DataType::Int64, DataType::Decimal);
        }
    }

    /// The table functions of this module; `None` for the others.
    pub(in crate::preview::general) fn table_function(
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
                let mut all = scope.clone();
                all.extend(new.iter().cloned());
                self.check_names(&all, f)?;
                let exprs: Vec<&Expr> = items.iter().map(|(_, e)| *e).collect();
                let mut vals = self.each_row_items(&t, &exprs, s)?;
                for (i, e) in exprs.iter().enumerate() {
                    self.whole_as_amounts(&mut vals, (i, e), &scope, s);
                }
                // a computed column holds one spelling per stored value, the first met (Desktop
                // 2.161.732.0 wrote `IF(…, UPPER("apple"), "apple")` as `apple` after `apple`)
                let keys = self.text_keys();
                for i in 0..items.len() {
                    super::super::one_spelling(&mut vals, i, &keys);
                }
                let src = t.clone();
                let out = extend(t, new, vals);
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
                        by_branches: None,
                    });
                    exprs.push(e);
                }
                self.check_names(&cols, f)?;
                let t = self.level_view_of(t, &exprs)?;
                let mut rows = self.each_row_items(&t, &exprs, s)?;
                for (i, e) in exprs.iter().enumerate() {
                    self.whole_as_amounts(&mut rows, (i, e), &tcols, s);
                }
                // a computed column holds one spelling per stored value, the first met (Desktop
                // 2.161.732.0 wrote `SWITCH(…, "apple", "Apple")` as `apple` twice)
                let keys = self.text_keys();
                for (i, c) in cols.iter().enumerate() {
                    if c.lin.is_none() {
                        super::super::one_spelling(&mut rows, i, &keys);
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
                let (ids1, mut read, mut whole, marked) = super::super::levels::ids_of(&t1);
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
                    // no row on the left: the right table's columns are given all the same (Desktop 2.161.851.0)
                    None => self.cols_without_a_row(e2, &cols1, s)?,
                };
                let mut cols = cols1;
                cols.extend(cols2);
                self.check_names(&cols, f)?;
                read.resize(cols.len(), false);
                let mut out = Tab::tuples(cols, rows);
                if marked && let Tab::Tuples { levels, .. } = &mut out {
                    *levels = Some(super::super::levels::composed(&keys, read, whole));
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
                    let (ids, r, w, m) = super::super::levels::ids_of(&t);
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
                    *levels = Some(super::super::levels::composed(&keys, read, whole));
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
                    let (ids, r, w, m) = super::super::levels::ids_of(t);
                    for (a, b) in read.iter_mut().zip(r) {
                        *a |= b;
                    }
                    whole |= w;
                    marked |= m;
                    keys.extend(ids.into_iter().map(|id| vec![k as u64, id]));
                }
                // (one type for each column, that of the values of every table)
                let own: Vec<Vec<Option<DataType>>> = tabs
                    .iter()
                    .map(|t| self.tab_cols(t).iter().map(|c| self.tcol_type(c)).collect())
                    .collect();
                let types = types_of_union(args, &own);
                for (t, own) in tabs.iter().zip(&own) {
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
                    let from = rows.len();
                    rows.extend(self.tab_values(t)?.iter().cloned());
                    cap_rows(rows.len(), f)?;
                    for (i, (own, to)) in own.iter().zip(&types).enumerate() {
                        if let Some((own, to)) = own.zip(*to).filter(|(a, b)| turns(*a, *b)) {
                            for v in rows.iter_mut().skip(from).filter_map(|r| r.get_mut(i)) {
                                *v = in_a_column(v, own, to);
                            }
                        }
                    }
                }
                for (c, ty) in cols.iter_mut().zip(&types) {
                    if c.lin.is_none() && ty.is_some() {
                        c.ty = *ty;
                    }
                }
                // a column without lineage holds one spelling per stored value, the first met
                // (Desktop 2.161.732.0: `UNION({"apple"}, {"APPLE"})` gave `apple` twice)
                let storage = self.text_keys();
                for (i, c) in cols.iter().enumerate() {
                    if c.lin.is_none() {
                        super::super::one_spelling(&mut rows, i, &storage);
                    }
                }
                let mut out = Tab::tuples(cols, rows);
                if marked && let Tab::Tuples { levels, .. } = &mut out {
                    *levels = Some(super::super::levels::composed(&keys, read, whole));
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
                return self.calendar_auto(end_month).map(Some);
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
    pub(in crate::preview::general) fn values_table(
        &mut self,
        up: &str,
        e: &Expr,
        s: &Scope,
    ) -> Result<Tab, Fail> {
        if let Expr::Name { name, .. } = e
            && up == "VALUES"
            && !s.env.iter().any(|(n, _)| *n == name.to_lowercase())
            && let Some(t) = self.table_id(name)
        {
            let mut rows = self.visible_rows(s.fc, t)?;
            let n = self.rows(t)?;
            let mask = self.mask(s.fc, t)?;
            if super::super::visible(mask.as_ref(), n)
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

    /// The values of `items` in each row of `t`.
    pub(in crate::preview::general) fn each_row_items(
        &mut self,
        t: &Tab,
        items: &[&Expr],
        s: &Scope,
    ) -> Result<Vec<Vec<V>>, Fail> {
        self.each_with(t, s, |eng, inner| {
            let vals = items.iter().map(|e| eng.scalar(e, inner));
            vals.collect::<Result<Vec<V>, Fail>>()
        })
    }

    /// The values of the columns `groups` in every row of `t`.
    pub(in crate::preview::general) fn group_values(
        &mut self,
        t: &Tab,
        groups: &[GroupCol],
        s: &Scope,
    ) -> Result<(Vec<Vec<V>>, super::super::mem::Charge), Fail> {
        // the group-by values of every row
        self.tick(t.len().saturating_mul(groups.len().max(1)))?;
        let held = self.charge_values(t, groups.len())?;
        let mut cols: Vec<Vec<V>> = Vec::with_capacity(groups.len());
        for g in groups {
            cols.push(match (g.pos, t) {
                (Some(p), _) => self.tab_column(t, p)?,
                (None, Tab::Rows { table, rows, .. }) => {
                    let Some(c) = g.col.lin else {
                        return super::super::internal();
                    };
                    let mut vals = Vec::with_capacity(rows.len());
                    for row in rows.iter() {
                        let rc = [RowB::Row {
                            table: *table,
                            row: *row,
                        }];
                        vals.push(self.related_value(c, &rc, s.fc, true)?);
                    }
                    vals
                }
                (None, Tab::Tuples { .. }) => return super::super::internal(),
            });
        }
        Ok((rows_of_columns(cols, t.len()), held))
    }

    /// A group-by column of `SUMMARIZE` over a table with columns `tcols` (`base`: the model
    /// table of its rows, whose related columns may be grouped by too).
    pub(in crate::preview::general) fn group_col(
        &mut self,
        e: &Expr,
        tcols: &[TCol],
        base: Option<usize>,
    ) -> Result<GroupCol, Fail> {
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
                match lineage_at(tcols, c) {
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
            None => match tcols.iter().position(|x| self.tcol_name(x).same_name(name)) {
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

    pub(in crate::preview::general) fn summarize(
        &mut self,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Tab, Fail> {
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

        let (keys, _read) = self.group_values(&t, &groups, s)?;

        // (`ALLSELECTED` goes back to the filters around and to the rows summarized, as its page's example shows:
        // <https://learn.microsoft.com/dax/allselected-function-dax>)
        let shown = match self.shadow && !items.is_empty() {
            true => Some(Rc::new(self.shadow_of(s.fc, &t)?)),
            false => None,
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
        if rolled_from.is_some() {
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
            let mut found = groups_of_values(&keys, &rolled_at, &text_keys, out_rows.len(), f)?;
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
                    if shown.is_some() {
                        fc.back.clone_from(&shown);
                    }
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
            *levels = Some(Arc::new(super::super::Levels { at, read, whole }));
        }
        Ok(out)
    }

    pub(in crate::preview::general) fn summarize_columns(
        &mut self,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Tab, Fail> {
        self.summarize_columns_eval(args, s)
    }

    /// The filters of `s` under those given to a query, `filters`, as the value filter behavior of the model reads them.
    fn given_ctx(&mut self, filters: &[&Expr], s: &Scope) -> Result<FCtx, Fail> {
        if filters.is_empty() {
            return Ok(s.fc.child());
        }
        let mut given = Vec::new();
        let shown = std::mem::replace(&mut self.show_hidden_blank, true);
        let told = filters
            .iter()
            .try_for_each(|a| self.filter_arg(a, s, false, &mut given));
        self.show_hidden_blank = shown;
        told?;
        let mut fc = self.calc_ctx_with(filters, Vec::new(), s)?;
        fc.filters.extend(self.set_as_one(&given));
        Ok(fc)
    }

    /// The rows of `SUMMARIZECOLUMNS(args)`.
    pub(in crate::preview::general) fn summarize_columns_eval(
        &mut self,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Tab, Fail> {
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
                    not_a_set(inner)?;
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
                return super::super::internal();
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
        let mut fc = self.given_ctx(&filters.iter().flatten().collect::<Vec<_>>(), &scope)?;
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
            Some(self.given_ctx(&visual.iter().flatten().collect::<Vec<_>>(), &scope)?)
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
        // (the groups shown are not among what `ALLSELECTED` goes back to, the filter arguments are)
        let shown = self
            .shadow
            .then(|| Rc::new(self.back_of(visual_fc.as_ref().unwrap_or(&fc))));
        if shown.is_some() {
            fc.back.clone_from(&shown);
        }
        // the detail level, then the subtotal levels: a `ROLLUPADDISSUBTOTAL` of n groups rolls
        // up its last 1, 2 … n groups (Desktop 2.160), and several of them cross their levels.
        // A level's rows have its rolled-up columns blank and their flag columns TRUE. A group's
        // level filter applies to the rows of its level only (it is the last group not rolled
        // up), a grand total filter where every group of its `ROLLUPADDISSUBTOTAL` is rolled up
        // (Desktop 2.160).
        let levels = rollup_levels(&rollups)?;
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
        }
        // reservations of the rows, by blocks before they are built
        let mut charges: Vec<super::super::mem::Charge> = Vec::new();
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
                    let mut own = self.given_ctx(&all, &scope)?;
                    if shown.is_some() {
                        own.back.clone_from(&shown);
                    }
                    level_fc = own;
                    &level_fc
                };
                let active: Vec<ColId> = groups
                    .iter()
                    .enumerate()
                    .filter(|(gi, _)| !rolled.contains(gi))
                    .map(|(_, c)| *c)
                    .collect();
                self.group_cols = active.clone();
                // the rows kept have a value not wrapped in IGNORE
                let counted = items.iter().zip(&unwrapped).filter(|((_, e), _)| {
                    !matches!(e, Expr::Call { name, .. } if name.eq_ignore_ascii_case("IGNORE"))
                });
                let counted: Vec<&Expr> = counted.map(|(_, e)| *e).collect();
                let behind = match counted.is_empty() {
                    true => None,
                    false => {
                        let values = counted.into_iter().map(CellItem::Expr);
                        self.rows_behind(values, s.env, fc, &active)
                    }
                };
                let under = match behind {
                    None => self.listed_under(fc, &active)?,
                    Some(_) => None,
                };
                let listed = under.as_ref().unwrap_or(fc);
                let combos = self.listing(!items.is_empty(), |eng| {
                    eng.combos(listed, &active, super::super::Narrowed::Own, behind.as_deref())
                })?;
                let combos = self.combos_together(listed, &active, behind.as_deref(), combos)?;
                let cuts = self.cuts(fc, &active)?;
                let nc = combos.len();
                for (at, combo) in combos.iter().enumerate() {
                    if at % 4096 == 0 && self.mem.on() {
                        let block = nc.saturating_sub(at).min(4096);
                        charges.push(self.charge_bytes(
                            &move || format!("SUMMARIZECOLUMNS()'s rows (over {at} of {nc})"),
                            block.saturating_mul(super::super::mem::row_bytes(width)),
                        )?);
                    }
                    let mut sub = fc.child();
                    let mut row = Vec::with_capacity(cols.len());
                    let mut codes = combo.iter();
                    for (gi, c) in groups.iter().enumerate() {
                        if rolled.contains(&gi) {
                            row.push(V::Blank);
                        } else {
                            let code = codes.next().copied().unwrap_or(0);
                            sub.filters.push(self.codes_filter(*c, &[code])?);
                            row.push(self.value_of_code(*c, code)?);
                        }
                    }
                    for cut in &cuts {
                        sub.filters.extend(self.cut_filters(cut, combo, fc)?);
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
                    for (_, e) in &items {
                        let (e, ignored) = match e {
                            Expr::Call { name, args: ia, .. } if name.eq_ignore_ascii_case("IGNORE") => {
                                (need(ia, 0, "IGNORE")?, true)
                            }
                            other => (*other, false),
                        };
                        let v = self.scalar(e, &inner)?;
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
        Ok(Tab::tuples(cols, result?))
    }

    pub(in crate::preview::general) fn generate_series(
        &mut self,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Tab, Fail> {
        let f = "GENERATESERIES";
        let a = self.scalar(need(args, 0, f)?, s)?;
        let b = self.scalar(need(args, 1, f)?, s)?;
        let st = match arg(args, 2) {
            Some(e) => self.scalar(e, s)?,
            None => V::Num(1.0),
        };
        let real = |eng: &mut Self, i: usize| {
            arg(args, i).is_some_and(|e| eng.is_whole(e, (&[], None), &Env::new()) == Some(false))
        };
        let real = [real(self, 0), real(self, 1), real(self, 2)];
        let mut int = true;
        for i in 0..3 {
            if let Some(e) = arg(args, i) {
                int &= self.static_type(e, 0) == Some(DataType::Int64);
            }
        }
        self.series([&a, &b, &st], real, int)
    }

    pub(in crate::preview::general) fn top_n_table(
        &mut self,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Tab, Fail> {
        let f = "TOPN";
        let n = num(&self.scalar(need(args, 0, f)?, s)?)?.unwrap_or(0.0);
        let source = need(args, 1, f)?;
        // (order-by expression, descending)
        let mut keys_of: Vec<(&Expr, bool)> = Vec::new();
        let mut i = 2usize;
        while let Some(e) = arg(args, i) {
            i = i.saturating_add(1);
            let mut desc = true;
            if let Some(d) = arg(args, i).and_then(descends) {
                desc = d;
                i = i.saturating_add(1);
            }
            keys_of.push((e, desc));
        }
        self.top_n_of(n, source, &keys_of, s)
    }

    /// `TOPN(n, source, keys…)`, its arguments read.
    pub(in crate::preview::general) fn top_n_of(
        &mut self,
        n: f64,
        source: &Expr,
        keys_of: &[(&Expr, bool)],
        s: &Scope,
    ) -> Result<Tab, Fail> {
        let t = self.table(source, s)?;
        self.top_n_kept(n, t, keys_of, s)
    }

    /// The first `n` rows of `t`, with those that tie with the last, in the order of the keys.
    pub(in crate::preview::general) fn top_n_kept(
        &mut self,
        n: f64,
        t: Tab,
        keys_of: &[(&Expr, bool)],
        s: &Scope,
    ) -> Result<Tab, Fail> {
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
        let what = move || format!("the TOPN keys of {len} rows");
        let _held = self.charge_bytes(&what, len.saturating_mul(mem::row_bytes(order.len())))?;
        let keys = self.each_with(&t, s, |eng, inner| {
            let row = order.iter().map(|e| eng.scalar(e, inner));
            row.collect::<Result<Vec<V>, Fail>>()
        })?;
        let lang = self.lang;
        let compared = |a: &usize, b: &usize| {
            let of = |i: &usize, k: usize| keys.get(*i).and_then(|r| r.get(k)).unwrap_or(&V::Blank);
            let mut each = keys_of.iter().enumerate().map(|(k, (_, desc))| {
                let o = sort_cmp(lang, of(a, k), of(b, k));
                if *desc { o.reverse() } else { o }
            });
            each.find(|o| o.is_ne()).unwrap_or(Ordering::Equal)
        };
        // (rows that tie stay in their order; those that tie with the last one come too)
        let mut picked: Vec<usize> = (0..len).collect();
        picked.sort_by(compared);
        let last = take.checked_sub(1).and_then(|i| picked.get(i).copied());
        let kept = picked
            .iter()
            .enumerate()
            .take_while(|(i, r)| *i < take || last.is_some_and(|l| compared(r, &l).is_eq()));
        let kept = kept.count();
        picked.truncate(kept);
        let out = subset(&t, &picked);
        self.keep_levels(&t, out, Some(&picked), &order)
    }

    pub(in crate::preview::general) fn datatable(
        &mut self,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Tab, Fail> {
        let (cols, rows) = self.datatable_cols(args)?;
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let items = datatable_items(r, cols.len())?;
            let mut row = Vec::with_capacity(cols.len());
            for (c, e) in cols.iter().zip(items) {
                let v = self.scalar(e, s)?;
                row.push(typed(c.ty, &v)?);
            }
            out.push(row);
        }
        Ok(Tab::tuples(cols, out))
    }

    /// The columns of the table `e` of each row of another of the columns `of`, which has none: those it has alone, in a row of
    /// blanks, or as it is written.
    pub(in crate::preview::general) fn cols_without_a_row(
        &mut self,
        e: &Expr,
        of: &[TCol],
        s: &Scope,
    ) -> Result<Vec<TCol>, Fail> {
        let mut rc: Vec<RowB> = s.rc.to_vec();
        for blank in [false, true] {
            if blank {
                rc.push(RowB::Tuple {
                    vals: vec![V::Blank; of.len()],
                    cols: Arc::new(of.to_vec()),
                });
            }
            match self.table(e, &Scope { rc: &rc, ..*s }) {
                Ok(t) => return Ok(self.tab_cols(&t)),
                Err(f @ Fail::Miss(_)) => return Err(f),
                Err(Fail::Unsupported(r)) if super::super::timed_out(&r) => return Err(Fail::Unsupported(r)),
                Err(_) => {}
            }
        }
        Ok(self.static_cols(e, 0).unwrap_or_default())
    }
}
