//! What the values of a visual let its first rows be made from ([`super`], G1078): the rows of the first values of its first
//! column alone, and how many rows it has without a value being made.
//! Role: count row visual (fast-path)

use super::super::storage::cells::CellItem;
use super::super::{Narrowed, visible};
use super::*;
use bicraft_model::NameCase;

#[cfg(test)]
thread_local! {
    /// Tests: whether a crossing is told to be too large before its rows are read ([`Engine::surely_crossed`], [`Engine::walk_is_too_long`]).
    pub(in crate::preview) static TOLD_FIRST: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// Whether it is told first: always, but in tests.
fn told_first() -> bool {
    #[cfg(test)]
    {
        TOLD_FIRST.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        true
    }
}

/// Steps up to which the measures of a visual are followed ([`Engine::can_follow`]).
const MOST_STEPS: u64 = 10_000;

/// The aggregations that are blank where every value aggregated is, and have a value elsewhere.
const BLANK_ALONE: [Agg; 5] = [Agg::Count, Agg::Sum, Agg::Avg, Agg::Min, Agg::Max];

/// The functions that give a cell other filters, each taking away a column's or adding to them.
const OF_FILTERS: &[&str] = &[
    "CALCULATE",
    "ALL",
    "REMOVEFILTERS",
    "KEEPFILTERS",
    "TOTALYTD",
    "TOTALQTD",
    "TOTALMTD",
    "SAMEPERIODLASTYEAR",
    "DATEADD",
    "PARALLELPERIOD",
    "PREVIOUSDAY",
    "PREVIOUSMONTH",
    "PREVIOUSQUARTER",
    "PREVIOUSYEAR",
    "NEXTDAY",
    "NEXTMONTH",
    "NEXTQUARTER",
    "NEXTYEAR",
    "DATESMTD",
    "DATESQTD",
    "DATESYTD",
];

impl Engine<'_, '_> {
    /// Whether each of `items` is, in a cell, what the rows of the cell alone make, and an error in none: one more filter that
    /// keeps the rows of the cell changes nothing of it, and a cell that is not made hides no error.
    pub(in crate::preview::general) fn of_own_rows(&mut self, items: &[CellItem<'_>]) -> Result<bool, Fail> {
        let env = Env::new();
        for item in items {
            let fine = match item {
                CellItem::Agg(agg, c) => self.agg_of_own_rows(*agg, *c)?,
                CellItem::Expr(e) => self.expr_of_own_rows(e, &env)?,
                CellItem::Measure(def) => match &def.expr {
                    Some(e) => self.expr_of_own_rows(e, &env)?,
                    None => false,
                },
            };
            if !fine {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether `items`, with the measures they read, are few enough steps to follow: a measure that names another twice, a hundred
    /// deep, is more of them than there is time for.
    pub(in crate::preview::general) fn can_follow<'e>(
        &mut self,
        items: impl Iterator<Item = CellItem<'e>>,
    ) -> bool {
        let mut known = std::collections::HashMap::new();
        let mut steps = 0u64;
        for item in items {
            let e = match item {
                CellItem::Agg(..) => None,
                CellItem::Expr(e) => Some(e),
                CellItem::Measure(def) => def.expr.as_ref(),
            };
            steps = steps.saturating_add(e.map_or(1, |e| self.steps_of(e, &mut known, 0)));
        }
        steps <= MOST_STEPS
    }

    /// The steps that following `e` takes, each measure as many times as it is named (`known`: those of the measures met).
    fn steps_of(
        &mut self,
        e: &Expr,
        known: &mut std::collections::HashMap<String, u64>,
        depth: usize,
    ) -> u64 {
        if depth > MAX_EXPR_DEPTH {
            return u64::MAX;
        }
        let d = depth.saturating_add(1);
        let inside = match e {
            Expr::Column { table, name, .. } => match self.measure_def(table.as_deref(), name) {
                Some(def) => {
                    let key = def.name.to_lowercase();
                    match known.get(&key) {
                        Some(steps) => *steps,
                        None => {
                            let steps = def.expr.as_ref().map_or(1, |e| self.steps_of(e, known, d));
                            known.insert(key, steps);
                            steps
                        }
                    }
                }
                None => 0,
            },
            Expr::Unary { operand, .. } => self.steps_of(operand, known, d),
            Expr::Binary { lhs, rhs, .. } => {
                let lhs = self.steps_of(lhs, known, d);
                lhs.saturating_add(self.steps_of(rhs, known, d))
            }
            Expr::Var { bindings, body, .. } => {
                let body = self.steps_of(body, known, d);
                let each = bindings.iter().map(|b| self.steps_of(&b.value, known, d));
                each.fold(body, u64::saturating_add)
            }
            Expr::Call { args, .. } => {
                let each = args.iter().flatten().map(|a| self.steps_of(a, known, d));
                each.fold(0, u64::saturating_add)
            }
            _ => 0,
        };
        inside.saturating_add(1)
    }

    /// Whether each of `items` is, in a cell, what it is under one more filter that keeps the cell's own value of a column: what a
    /// `CALCULATE` in it takes away of the cell's filter it takes of that one, but for the filters `ALLSELECTED` goes back to.
    pub(in crate::preview::general) fn same_beside(&mut self, items: &[CellItem<'_>]) -> bool {
        items.iter().all(|item| match item {
            CellItem::Agg(..) => true,
            CellItem::Expr(e) => self.follows(e, OF_FILTERS, 0),
            CellItem::Measure(def) => def.expr.as_ref().is_some_and(|e| self.follows(e, OF_FILTERS, 0)),
        })
    }

    /// Whether none of `items` is an error in some cell, whatever rows it reads: a cell that is not made hides none.
    pub(in crate::preview::general) fn fails_nowhere(
        &mut self,
        items: &[CellItem<'_>],
    ) -> Result<bool, Fail> {
        let env = Env::new();
        for item in items {
            let e = match item {
                CellItem::Agg(agg, c) => match self.agg_of_own_rows(*agg, *c)? {
                    true => continue,
                    false => return Ok(false),
                },
                CellItem::Expr(e) => Some(*e),
                CellItem::Measure(def) => def.expr.as_ref(),
            };
            let Some(e) = e else {
                return Ok(false);
            };
            if !self.shows_no_error(e, &env, &mut Vec::new(), 0)?
                || !self.all_within(std::iter::once(e), &env)?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn expr_of_own_rows(&mut self, e: &Expr, env: &Env) -> Result<bool, Fail> {
        if let Some((agg, c)) = self.direct_agg(e, env, 0) {
            return self.agg_of_own_rows(agg, c);
        }
        let own = self.unmoved(e, env, &mut Vec::new(), 0)
            || self.no_other_rows(e, 0) && self.shows_no_error(e, env, &mut Vec::new(), 0)?;
        Ok(own && self.all_within(std::iter::once(e), env)?)
    }

    /// Whether nothing in `e`, or in the measures it reads, changes the filters it is evaluated under.
    fn no_other_rows(&mut self, e: &Expr, depth: usize) -> bool {
        self.follows(e, &[], depth)
    }

    /// Whether `e`, and the measures it reads, are made of functions that read the rows of a cell, and of `more`.
    fn follows(&mut self, e: &Expr, more: &[&str], depth: usize) -> bool {
        if depth > MAX_EXPR_DEPTH {
            return false;
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Bool { .. } | Expr::Name { .. } => true,
            Expr::Column { table, name, .. } => {
                let def = self.measure_def(table.as_deref(), name);
                def.is_none_or(|def| def.expr.as_ref().is_some_and(|e| self.follows(e, more, d)))
            }
            Expr::Unary { operand, .. } => self.follows(operand, more, d),
            Expr::Binary { lhs, rhs, .. } => self.follows(lhs, more, d) && self.follows(rhs, more, d),
            Expr::Var { bindings, body, .. } => {
                bindings.iter().all(|b| self.follows(&b.value, more, d)) && self.follows(body, more, d)
            }
            Expr::Call { name, args, .. } => {
                let keeps = [
                    "BLANK",
                    "DIVIDE",
                    "COALESCE",
                    "IF",
                    "SWITCH",
                    "TRUE",
                    "ABS",
                    "INT",
                    "ROUND",
                    "ROUNDUP",
                    "ROUNDDOWN",
                    "ISBLANK",
                    "NOT",
                    "SUMX",
                    "AVERAGEX",
                    "MINX",
                    "MAXX",
                    "SUM",
                    "AVERAGE",
                    "MIN",
                    "MAX",
                    "COUNT",
                    "COUNTA",
                    "COUNTROWS",
                    "DISTINCTCOUNT",
                ];
                keeps.iter().chain(more).any(|k| name.eq_ignore_ascii_case(k))
                    && args.iter().flatten().all(|a| self.follows(a, more, d))
            }
            _ => false,
        }
    }

    fn agg_of_own_rows(&mut self, agg: Agg, c: ColId) -> Result<bool, Fail> {
        let number = matches!(
            self.col_type(c),
            Some(DataType::Int64 | DataType::Double | DataType::Decimal)
        );
        Ok(match agg {
            Agg::CountRows | Agg::Count | Agg::Distinct => true,
            Agg::Min | Agg::Max => number,
            Agg::Sum | Agg::Avg if number => {
                let rows = u64::try_from(self.rows(self.col_table(c)?)?).unwrap_or(u64::MAX);
                let most = farthest(&*self.col(c)?).checked_mul(rows);
                most.is_some_and(|x| i64::try_from(x).is_ok())
            }
            _ => false,
        })
    }

    /// The rows of the tables `behind` that `fc` shows, by the code of `c` they lead to, by each where they lead to several;
    /// `None`: a table is not reached.
    pub(in crate::preview::general) fn rows_behind_codes(
        &mut self,
        behind: &[TabId],
        c: ColId,
        fc: &FCtx,
    ) -> Result<Option<Vec<(u32, u64)>>, Fail> {
        let mut counts = Vec::with_capacity(behind.len());
        for t in behind {
            match self.counted_col(*t) {
                Some(any) => counts.push((Agg::CountRows, any)),
                None => return Ok(None),
            }
        }
        self.rows_by_code(&counts, c, fc, true)
    }

    /// How many cells of `groups` show one of `items` in `fc`, where every combination that a row of the table `facts` holds does:
    /// one of these counts its rows, or aggregates a column that has a value in each; or where those of its rows that have a value
    /// in the one column aggregated do (the filter that keeps these rows is told). Past `most`: some number past it.
    /// `None`: not known without the values.
    pub(in crate::preview::general) fn shown_cells(
        &mut self,
        items: &[CellItem<'_>],
        facts: TabId,
        groups: &[ColId],
        (fc, most): (&FCtx, usize),
    ) -> Result<Option<(usize, Option<Filter>)>, Fail> {
        let env = Env::new();
        let mut sure = false;
        // (the column that each of them aggregates, when it is the same)
        let mut valued = Some(None);
        for item in items {
            let read = match item {
                CellItem::Agg(agg, c) => Some((*agg, *c)),
                CellItem::Expr(e) => self.direct_agg(e, &env, 0),
                CellItem::Measure(def) => def.expr.as_ref().and_then(|e| self.direct_agg(e, &env, 0)),
            };
            let of_facts = match read {
                Some((_, c)) => self.col_table(c)? == facts,
                None => false,
            };
            let Some((agg, c)) = read.filter(|_| of_facts) else {
                let e = match item {
                    CellItem::Agg(..) => None,
                    CellItem::Expr(e) => Some(*e),
                    CellItem::Measure(def) => def.expr.as_ref(),
                };
                sure = sure
                    || match e {
                        Some(e) => self.has_a_value(e, facts, &env, 0)?,
                        None => false,
                    };
                valued = None;
                continue;
            };
            let of_values = BLANK_ALONE.contains(&agg);
            sure = sure || self.agg_has_a_value(agg, c, facts)?;
            valued = match valued {
                Some(None) if of_values => Some(Some(c)),
                Some(Some(one)) if of_values && one == c => valued,
                _ => None,
            };
        }
        // (the rows of a member that View as hides are shown under no name, or not at all)
        let mut hidden = self.hides_blank(facts) || self.loses_blank(facts)?;
        for g in groups {
            let t = self.col_table(*g)?;
            hidden = hidden || self.hides_blank(t) || self.loses_blank(t)?;
        }
        if hidden {
            return Ok(None);
        }
        let (mut with_value, mut kept) = (fc.child(), None);
        match valued.flatten() {
            _ if sure => {}
            Some(c) => {
                let card = u32::try_from(self.col(c)?.values.len()).unwrap_or(u32::MAX);
                let codes: Vec<u32> = (1..card).collect();
                let of_values = self.codes_filter(c, &codes)?;
                with_value.filters.push(of_values.clone());
                kept = Some(of_values);
            }
            None => return Ok(None),
        }
        let all = self.rows_hold(facts, &with_value, groups, most)?;
        Ok(all.map(|all| (all, kept)))
    }

    /// Whether the aggregation `agg` of `c` has a value in every cell that a row of `facts` is in.
    fn agg_has_a_value(&mut self, agg: Agg, c: ColId, facts: TabId) -> Result<bool, Fail> {
        Ok(self.col_table(c)? == facts
            && (matches!(agg, Agg::CountRows | Agg::Distinct)
                || BLANK_ALONE.contains(&agg) && self.col(c)?.codes.known_blank() == Some(false)))
    }

    /// Whether `e` has a value in every cell that a row of `facts` is in: sums and products of aggregations that have one, and
    /// of what each row of `facts` has.
    fn has_a_value(&mut self, e: &Expr, facts: TabId, env: &Env, depth: usize) -> Result<bool, Fail> {
        if depth > MAX_EXPR_DEPTH {
            return Ok(false);
        }
        let d = depth.saturating_add(1);
        if let Some((agg, c)) = self.direct_agg(e, env, 0) {
            return self.agg_has_a_value(agg, c, facts);
        }
        Ok(match e {
            Expr::Number { .. } | Expr::Str { .. } => true,
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => match self.measure_def(table.as_deref(), name) {
                Some(def) => match &def.expr {
                    Some(e) => self.has_a_value(e, facts, &Env::new(), d)?,
                    None => false,
                },
                // (of the row that is gone through)
                None => {
                    let c = table.as_deref().and_then(|t| self.col_id(t, name));
                    depth > 0
                        && match c {
                            Some(c) => {
                                self.col_table(c)? == facts && self.col(c)?.codes.known_blank() == Some(false)
                            }
                            None => false,
                        }
                }
            },
            Expr::Unary { op, operand, .. } => {
                matches!(op.as_str(), "-" | "+") && self.has_a_value(operand, facts, env, d)?
            }
            // (a blank added to a number is that number, times one a blank)
            Expr::Binary { op, lhs, rhs, .. } => match op.as_str() {
                "+" | "-" => self.has_a_value(lhs, facts, env, d)? || self.has_a_value(rhs, facts, env, d)?,
                "*" => self.has_a_value(lhs, facts, env, d)? && self.has_a_value(rhs, facts, env, d)?,
                _ => false,
            },
            Expr::Call { name, args, .. } => match args.as_slice() {
                [Some(Expr::Name { name: t, .. }), Some(x)]
                    if ["SUMX", "AVERAGEX", "MINX", "MAXX"]
                        .iter()
                        .any(|f| name.eq_ignore_ascii_case(f)) =>
                {
                    !env.iter().any(|(n, _)| n.same_name(t))
                        && self.table_id(t) == Some(facts)
                        && self.has_a_value(x, facts, env, d)?
                }
                [Some(_), Some(yes), Some(no)] if name.eq_ignore_ascii_case("IF") => {
                    self.has_a_value(yes, facts, env, d)? && self.has_a_value(no, facts, env, d)?
                }
                // (divided by a number of rows, which is not zero, or with another result for zero)
                [Some(x), Some(by), rest @ ..] if name.eq_ignore_ascii_case("DIVIDE") => {
                    let counted = match self.direct_agg(by, env, 0) {
                        Some((agg @ (Agg::CountRows | Agg::Count | Agg::Distinct), c)) => {
                            self.agg_has_a_value(agg, c, facts)?
                        }
                        _ => false,
                    };
                    let other = match rest {
                        [Some(other)] => self.has_a_value(other, facts, env, d)?,
                        _ => false,
                    };
                    (counted || other) && self.has_a_value(x, facts, env, d)?
                }
                _ => false,
            },
            _ => false,
        })
    }

    /// Combinations that the crossing of `by_table` (each table of the grouping, the places of its columns in `groups`) surely has
    /// in `fc`, no row being read: the values of the column of each table that has most of them. None where a filter reaches one of
    /// the tables, or one may have no row: what is left of it is not known, and nothing may be.
    pub(in crate::preview::general) fn surely_crossed(
        &mut self,
        fc: &FCtx,
        groups: &[ColId],
        by_table: &[(TabId, Vec<usize>)],
    ) -> Result<usize, Fail> {
        if self.store.is_none() || !told_first() {
            return Ok(0);
        }
        let mut each = Vec::with_capacity(by_table.len());
        for (t, at) in by_table {
            let reach = self.reach(fc, *t)?;
            if (fc.filters.iter()).any(|f| f.table == *t || reach.get(f.table).copied().unwrap_or(true)) {
                return Ok(0);
            }
            let mut most = 0usize;
            for c in at.iter().filter_map(|g| groups.get(*g)) {
                // (each value of a column has a row)
                most = most.max(self.col(*c)?.values.present());
            }
            if most == 0 {
                return Ok(0);
            }
            each.push(most);
        }
        let mut crossed = 1usize;
        for most in each {
            crossed = crossed.saturating_mul(most);
            if crossed > self.max_candidates {
                // (as where they are listed: each is held by a row of the table)
                if most > self.max_candidates {
                    self.mem.many = most;
                }
                break;
            }
        }
        Ok(crossed)
    }

    /// Whether the first combinations of a crossing that has many surely take more than `work`, where the columns of a table come
    /// apart in its `order` (grouping column, descending): its rows are read once for each time that the order comes back to it, at
    /// least ([`Walk`]).
    pub(in crate::preview::general) fn walk_is_too_long(
        &mut self,
        (base, narrowed): (&FCtx, Narrowed),
        groups: &[ColId],
        order: &[(usize, bool)],
        work: u64,
    ) -> Result<bool, Fail> {
        // the tables in the order, each as many times as its columns come apart
        let mut runs: Vec<TabId> = Vec::with_capacity(order.len());
        for (g, _) in order {
            let Some(c) = groups.get(*g).copied() else {
                return Ok(false);
            };
            let t = self.col_table(c)?;
            if runs.last() != Some(&t) {
                runs.push(t);
            }
        }
        if !told_first() {
            return Ok(false);
        }
        let mut long = false;
        for t in &runs {
            let times = runs.iter().filter(|x| *x == t).count();
            let rows = self.rows(*t)?.saturating_mul(times);
            long = long || times > 1 && u64::try_from(rows).unwrap_or(u64::MAX) > work;
        }
        if !long {
            return Ok(false);
        }
        // (with a table that shows no row there is no combination, which takes no time to find)
        for t in &runs {
            let own = self.narrowed_to(base, *t, narrowed);
            let mask = self.mask(own.as_ref().unwrap_or(base), *t)?;
            if !(0..self.rows(*t)?).any(|row| visible(mask.as_ref(), row)) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
