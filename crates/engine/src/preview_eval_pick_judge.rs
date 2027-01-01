//! The functions that choose rows, by the judge of the tests
//! (`preview_eval_judge.rs`).
//!
//! Role: evaluate dax-expression row (in tests)

use super::super::Tab;
use super::super::keyword;
use super::super::need;
use super::super::num;
use super::super::subset;
use super::super::tables::sort_cmp;
use super::super::tables::sort_rows;
use super::super::tables::stored_row_key;
use super::super::truth;
use super::*;
use bicraft_model::NameCase;
use std::cmp::Ordering;

/// Table functions this module evaluates.
pub(in crate::preview::general) fn handles_table(up: &str) -> bool {
    matches!(
        up,
        "ADDMISSINGITEMS" | "SUBSTITUTEWITHINDEX" | "SAMPLE" | "TOPNSKIP"
    )
}

impl Engine<'_, '_> {
    pub(in crate::preview::general) fn pick_table(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Tab, Fail> {
        match up {
            "SAMPLE" => self.sample(args, s),
            "TOPNSKIP" => self.top_n_skip(args, s),
            "SUBSTITUTEWITHINDEX" => self.substitute_with_index(args, s),
            "ADDMISSINGITEMS" => self.add_missing_items(args, s),
            _ => unsupported(format!("{up}()")),
        }
    }

    /// The positions of the rows of `t` sorted by `keys` (stable; the table's order without keys).
    pub(in crate::preview::general) fn sorted_rows(
        &mut self,
        t: &Tab,
        keys: &[(&Expr, bool)],
        s: &Scope,
    ) -> Result<Vec<usize>, Fail> {
        Ok(self.sorted_rows_keyed(t, keys, s)?.0)
    }

    /// [`Engine::sorted_rows`], with the key values of each row (by row of `t`).
    pub(in crate::preview::general) fn sorted_rows_keyed(
        &mut self,
        t: &Tab,
        keys: &[(&Expr, bool)],
        s: &Scope,
    ) -> Result<(Vec<usize>, Vec<Vec<V>>), Fail> {
        let mut order: Vec<usize> = (0..t.len()).collect();
        if keys.is_empty() {
            return Ok((order, vec![Vec::new(); t.len()]));
        }
        let vals = self.each_with(t, s, |eng, inner| {
            keys.iter()
                .map(|(e, _)| eng.scalar(e, inner))
                .collect::<Result<Vec<V>, Fail>>()
        })?;
        let at = |row: usize, k: usize| vals.get(row).and_then(|r| r.get(k)).unwrap_or(&V::Blank);
        let directions: Vec<(bool, bool)> = keys.iter().map(|(_, desc)| (*desc, false)).collect();
        sort_rows(self.lang, &mut order, &directions, &at);
        Ok((order, vals))
    }

    pub(in crate::preview::general) fn sample(
        &mut self,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Tab, Fail> {
        let f = "SAMPLE";
        let n = count(num(&self.scalar(need(args, 0, f)?, s)?)?);
        let source = need(args, 1, f)?;
        // the engine wants at least one order key (Desktop 2.160): two arguments are an error
        if arg(args, 2).is_none() {
            return dax_error("SAMPLE() needs at least 3 arguments: an order key");
        }
        let keys = Self::order_args(args, 2, false);
        let t = self.table(source, s)?;
        if n == 0 {
            return Ok(subset(&t, &[]));
        }
        let order = self.sorted_rows(&t, &keys, s)?;
        Ok(subset(&t, &sampled(n, order)))
    }

    pub(in crate::preview::general) fn top_n_skip(
        &mut self,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Tab, Fail> {
        let f = "TOPNSKIP";
        let n = count(num(&self.scalar(need(args, 0, f)?, s)?)?);
        let skip = count(num(&self.scalar(need(args, 1, f)?, s)?)?);
        let source = need(args, 2, f)?;
        // a last argument `SKIP` or `DENSE` (a keyword, not a table or variable) is the ties mode
        let mut args = args;
        let mut ties: Option<bool> = None;
        if args.len() > 3
            && let Some(Some(a @ Expr::Name { name, .. })) = args.last()
            && self.table_id(name).is_none()
            && !s.env.iter().any(|(n, _)| n.same_name(name))
        {
            match keyword(a).as_deref() {
                Some("SKIP") => ties = Some(false),
                Some("DENSE") => ties = Some(true),
                _ => {}
            }
            if ties.is_some() {
                args = args.get(..args.len().saturating_sub(1)).unwrap_or_default();
            }
        }
        let keys = Self::order_args(args, 3, true);
        // ties come along (as in TOPN) with DENSE or an order key that is not a column
        // (Desktop 2.160); the engine refuses to skip rows then
        let tied = ties == Some(true)
            || keys.iter().any(|(e, _)| match e {
                Expr::Column {
                    table,
                    name,
                    variation: None,
                    ..
                } => self.measure_def(table.as_deref(), name).is_some(),
                _ => true,
            });
        if tied && skip > 0 {
            return dax_error(
                "TOPNSKIP(): rows cannot be skipped when ties are kept (DENSE, or an order key that is not a column)",
            );
        }
        let t = self.table(source, s)?;
        if n == 0 {
            return Ok(subset(&t, &[]));
        }
        let (order, kvals) = self.sorted_rows_keyed(&t, &keys, s)?;
        let desc = keys.first().is_some_and(|(_, desc)| *desc);
        self.page_of(&t, (order, &kvals), desc, tied, (skip, n))
    }

    /// The rows of `TOPNSKIP`: `n` after the first `skip` of `t` in the order `order`, by the keys `kvals` of each row, the
    /// first descending or not.
    pub(in crate::preview::general) fn page_of(
        &mut self,
        t: &Tab,
        (mut order, kvals): (Vec<usize>, &[Vec<V>]),
        desc: bool,
        tied: bool,
        (skip, n): (usize, usize),
    ) -> Result<Tab, Fail> {
        let len = order.len();
        // keys tie as they sort (text without regard to case)
        let lang = self.lang;
        let same = |a: Option<&usize>, b: Option<&usize>| match (
            a.and_then(|r| kvals.get(*r)),
            b.and_then(|r| kvals.get(*r)),
        ) {
            (Some(a), Some(b)) => {
                a.len() == b.len()
                    && a.iter()
                        .zip(b)
                        .all(|(x, y)| sort_cmp(lang, x, y) == Ordering::Equal)
            }
            _ => false,
        };
        // the engine orders rows that tie on a descending first key last row first
        if desc {
            let mut i = 0usize;
            while i < len {
                let mut j = i.saturating_add(1);
                while j < len && same(order.get(i), order.get(j)) {
                    j = j.saturating_add(1);
                }
                if let Some(run) = order.get_mut(i..j) {
                    run.reverse();
                }
                i = j;
            }
        }
        if tied {
            // the first n rows, then the rows that tie with the last of them
            let mut end = n.min(len);
            while end > 0 && end < len && same(order.get(end.saturating_sub(1)), order.get(end)) {
                end = end.saturating_add(1);
            }
            return Ok(subset(t, order.get(..end).unwrap_or_default()));
        }
        let start = skip.min(len);
        let mut end = start.saturating_add(n).min(len);
        // rows identical to the last one kept tie with it and come along
        if end > start && end < len {
            let vals = self.tab_values(t)?;
            let text_keys = self.text_keys();
            let key_at = |p: usize| {
                order
                    .get(p)
                    .and_then(|r| vals.get(*r))
                    .map(|r| stored_row_key(r, &text_keys))
            };
            let last = key_at(end.saturating_sub(1));
            while end < len && key_at(end) == last {
                end = end.saturating_add(1);
            }
        }
        let picked = order.get(start..end).unwrap_or_default();
        Ok(subset(t, picked))
    }

    pub(in crate::preview::general) fn substitute_with_index(
        &mut self,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Tab, Fail> {
        let f = "SUBSTITUTEWITHINDEX";
        let left = self.table(need(args, 0, f)?, s)?;
        let Some(Expr::Str { value: name, .. }) = arg(args, 1) else {
            return unsupported(
                "SUBSTITUTEWITHINDEX() expects the index column name (a string) as argument 2",
            );
        };
        let right = self.table(need(args, 2, f)?, s)?;
        let keys = Self::order_args(args, 3, true);
        let (lcols, rcols) = (self.tab_cols(&left), self.tab_cols(&right));
        let common = self.shared_columns(&lcols, &rcols)?;
        self.tick(left.len().saturating_add(right.len()))?;
        // the index of each combination of the right table (its first row in the sort order)
        let order = self.sorted_rows(&right, &keys, s)?;
        let cols = self.indexed_cols(&lcols, &common, name)?;
        let (left, right) = (self.tab_values(&left)?, self.tab_values(&right)?);
        let rows = self.indexed(&left, (&right, &order), &common);
        Ok(Tab::tuples(cols, rows))
    }

    pub(in crate::preview::general) fn add_missing_items(
        &mut self,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Tab, Fail> {
        let (of, table) = self.missing_of(args, s)?;
        let t = self.table(table, s)?;
        let tcols = self.tab_cols(&t);
        let Some(stages) = self.missing_stages(&of, &tcols)? else {
            return Ok(t);
        };
        let mut domains = Vec::with_capacity(stages.of.len());
        for stage in &stages.of {
            let domain = self.summarize_columns(&stage.domain, s)?;
            domains.push(self.tab_values(&domain)?);
        }
        let tvals = self.tab_values(&t)?;
        let mut rows: Vec<Vec<V>> = tvals.to_vec();
        self.missing_rows(&stages, tcols.len(), &tvals, &domains, &mut rows)?;
        Ok(Tab::tuples(tcols, rows))
    }

    /// Adds to `rows` the combinations of `domains`, one of each stage, that no row of `tvals` has.
    pub(in crate::preview::general) fn missing_rows(
        &mut self,
        stages: &Stages,
        width: usize,
        tvals: &[Vec<V>],
        domains: &[impl std::ops::Deref<Target = Vec<Vec<V>>>],
        rows: &mut Vec<Vec<V>>,
    ) -> Result<(), Fail> {
        let f = "ADDMISSINGITEMS";
        self.tick(tvals.len())?;
        let text_keys = self.text_keys();
        let key_of = |v: &V| v.stored_key(&text_keys);
        for (stage, combos) in stages.of.iter().zip(domains) {
            let of_level = |r: &[V]| -> Result<bool, Fail> {
                for (fi, want) in stages.at_flag.iter().zip(&stage.flags) {
                    let v = r.get(*fi).unwrap_or(&V::Blank);
                    let on = !matches!(v, V::Blank) && truth(v)?;
                    if on != *want {
                        return Ok(false);
                    }
                }
                Ok(true)
            };
            let mut seen: HashSet<Vec<Option<super::super::super::store::Key>>> = HashSet::new();
            for r in tvals.iter() {
                if of_level(r)? {
                    seen.insert(stage.at.iter().map(|ti| r.get(*ti).and_then(key_of)).collect());
                }
            }
            self.tick(combos.len())?;
            for combo in combos.iter() {
                let key: Vec<_> = (0..stage.at.len())
                    .map(|k| combo.get(k).and_then(key_of))
                    .collect();
                if !seen.insert(key) {
                    continue;
                }
                let mut row = vec![V::Blank; width];
                for (k, ti) in stage.at.iter().enumerate() {
                    if let (Some(slot), Some(v)) = (row.get_mut(*ti), combo.get(k)) {
                        *slot = v.clone();
                    }
                }
                for (fi, on) in stages.at_flag.iter().zip(&stage.flags) {
                    if let Some(slot) = row.get_mut(*fi) {
                        *slot = V::Bool(*on);
                    }
                }
                rows.push(row);
                if rows.len() > MAX_ROWS {
                    return unsupported(format!("{f}() builds more than {MAX_ROWS} rows"));
                }
            }
        }
        Ok(())
    }
}
