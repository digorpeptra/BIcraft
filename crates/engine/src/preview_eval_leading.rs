//! `TOPN` over a grouping in the order of its own columns: the first groups are read from the rows
//! that can hold them (`docs/storage-engine.md`, "The first rows of many groups").
//! Role: group table row (fast-path)
//!
//! A table visual by two columns of many values asks for its first 502 rows, and its grouping has a
//! million. In the order of the grouping columns, the groups of the first values of the first
//! column come before all the others, whatever the values are: they are grouped alone, under one
//! more filter, and the others only when those were not enough.
//!
//! - The rows of each value of the first column are counted by one grouped scan. The first values
//!   holding enough rows are grouped, then more of them, then all that is left; a value holding very
//!   many rows by itself (a year) is cut by the next column of the order, the same way.
//! - The parts are read in the order of the answer and hold every value that ties with theirs, so
//!   that the rows of one part come before those of the next and no tie is cut.
//! - The rows of the grand total (`ROLLUPADDISSUBTOTAL` over every grouping column) are the row of
//!   the grouping without columns, read by itself.
//! - Only for values that one more filter on a grouping column leaves as they are in the rows it keeps:
//!   aggregations and operators around them, with no `CALCULATE` ([`Engine::unmoved`]), blank where
//!   the tables they read show no row ([`Engine::rows_behind`]).

use std::rc::Rc;

use bicraft_dax::ast::Expr;
use bicraft_locale::collation::TextOrder;
use bicraft_model::DataType;
use bicraft_vertipaq::CellValue;

use super::super::Fail;
use super::super::store::ColData;
use super::ranks::{first_codes, first_texts, in_order};
use super::storage::cells::CellItem;
use super::tables::pairs;
use super::topn::TopKey;
use super::{
    Agg, Bind, ColId, Engine, Env, FCtx, MAX_EXPR_DEPTH, Scope, TCol, Tab, TabId, V, arg, compares, negate,
};
use crate::preview::limit;

/// Rows of the tables read from which the groups are looked for in some of them: over fewer, the scans that
/// count and cut cost more than the groups they save.
const LARGE: usize = limit(1 << 19, 48);

/// Rows with a value from which they are.
const MANY_ROWS: usize = limit(1 << 17, 48);

/// Rows for each group there may be from which a grouping of aggregations is made whole.
const ROWS_PER_GROUP: usize = limit(6, 64);

/// Rows of a table whose combinations of grouping columns are counted for that.
const SMALL_TABLE: usize = 1 << 16;

/// The fewest rows grouped at once.
const SOME_ROWS: u64 = limit(1 << 13, 6) as u64;

/// Columns whose values are counted at most, each by a scan.
const MOST_COUNTS: usize = 3;

/// Values of a column ordered at least.
const FEW_VALUES: usize = limit(64, 2);

/// Parts a column's values are read in at most, the last one all that is left.
const ROUNDS: usize = 4;

/// How far a sum stays from the most a whole number holds, for the operators around it.
const FACTOR: u64 = 1 << 12;

/// Most rows asked for so.
const MOST_ASKED: f64 = 100_000.0;

/// A `TOPN` over a grouping, as the parts of it are asked.
struct Cut<'a> {
    /// The grouping, its filter arguments left out.
    source: &'a Expr,
    keys_of: &'a [(&'a Expr, bool)],
    env: &'a Env,
    /// The grouping columns the rows are ordered by first, and whether from the last value.
    by: Vec<(ColId, bool)>,
    /// What counts the rows that give a group a value ([`Engine::counted_by`]).
    counts: Vec<(Agg, ColId)>,
    take: usize,
}

/// `SUMMARIZECOLUMNS(…)`, maybe inside a `FILTER` on its values, taken apart.
struct Parts<'e> {
    groups: Vec<ColId>,
    /// The grouping columns as written.
    columns: Vec<&'e Expr>,
    /// The name of the column that marks the grand total.
    total: Option<&'e str>,
    filters: Vec<Option<Expr>>,
    items: Vec<(String, &'e Expr)>,
}

impl Engine<'_, '_> {
    /// `TOPN(n, source, keys…)` by the first values of the grouping columns `source` is ordered by;
    /// `None`: another shape, or reading every group costs no more.
    pub(super) fn leading_groups(
        &mut self,
        n: f64,
        source: &Expr,
        keys_of: &[(&Expr, bool)],
        s: &Scope,
    ) -> Result<Option<Tab>, Fail> {
        if self.store.is_none() || !(1.0..=MOST_ASKED).contains(&n) || !self.groups.is_empty() {
            return Ok(None);
        }
        let Expr::Name { name, .. } = source else {
            return self.leading_parts(n as usize, source, keys_of, s);
        };
        let lower = name.to_lowercase();
        let Some((_, Bind::L(l))) = s.env.iter().rev().find(|(x, _)| *x == lower) else {
            return Ok(None);
        };
        let l = Rc::clone(l);
        if l.cell.get().is_some() || l.fact.is_some() {
            return Ok(None);
        }
        // evaluated where the variable is defined: the query's top level
        let fc = FCtx::default();
        let scope = Scope {
            fc: &fc,
            rc: &[],
            env: &l.env,
            depth: 0,
            mdepth: 0,
        };
        let saved = self.take_dynamic();
        let r = self.leading_parts(n as usize, &l.expr, keys_of, &scope);
        self.restore_dynamic(saved);
        r
    }

    fn leading_parts(
        &mut self,
        take: usize,
        source: &Expr,
        keys_of: &[(&Expr, bool)],
        s: &Scope,
    ) -> Result<Option<Tab>, Fail> {
        // a condition on the values of the grouping leaves some of its rows
        let (grouping, kept) = match source {
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("FILTER") => {
                match (arg(args, 0), arg(args, 1)) {
                    (Some(g), Some(c)) if args.len() == 2 => (g, Some(c)),
                    _ => return Ok(None),
                }
            }
            other => (other, None),
        };
        let Some(p) = self.taken_apart(grouping, s)? else {
            return Ok(None);
        };
        let named = |x: &str| p.items.iter().any(|(n, _)| n.eq_ignore_ascii_case(x));
        let names: Vec<&str> = p.items.iter().map(|(n, _)| n.as_str()).collect();
        if kept.is_some_and(|c| p.total.is_some() || Kept::of(c, &names, 0).is_none()) {
            return Ok(None);
        }
        // the order: the mark of the grand total, then grouping columns
        let mut keys_of = keys_of;
        let mut total_first = false;
        if let Some(total) = p.total {
            match keys_of.split_first() {
                Some((
                    (
                        Expr::Column {
                            table: None,
                            name,
                            variation: None,
                            ..
                        },
                        desc,
                    ),
                    rest,
                )) if name.eq_ignore_ascii_case(total) && !named(total) => {
                    total_first = *desc;
                    keys_of = rest;
                }
                _ => return Ok(None),
            }
        }
        let mut by: Vec<(ColId, bool)> = Vec::new();
        for (e, desc) in keys_of {
            let Expr::Column {
                table: Some(tn),
                name,
                variation: None,
                ..
            } = e
            else {
                break;
            };
            match self.col_id(tn, name).filter(|c| p.groups.contains(c)) {
                Some(c) if self.measure_def(Some(tn), name).is_none() => {
                    if !by.iter().any(|(b, _)| *b == c) {
                        by.push((c, *desc));
                    }
                }
                _ => break,
            }
        }
        if by.is_empty() {
            return Ok(None);
        }
        let mut counted = Vec::with_capacity(p.items.len());
        let mut all_direct = true;
        for (_, e) in &p.items {
            let (e, ignored) = match e {
                Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("IGNORE") => match arg(args, 0) {
                    Some(x) => (x, true),
                    None => return Ok(None),
                },
                other => (*other, false),
            };
            // (a condition on a value compares numbers)
            let direct = self.direct_agg(e, s.env, 0).is_some();
            all_direct &= direct;
            let alone = kept.is_none() && direct;
            if !alone && !self.unmoved(e, s.env, &mut Vec::new(), 0) {
                return Ok(None);
            }
            if !ignored {
                counted.push(e);
            }
        }
        if counted.is_empty() || !self.all_within(p.items.iter().map(|(_, e)| *e), s.env)? {
            return Ok(None);
        }
        let scope = Scope { rc: &[], ..*s };
        let fc = match p.filters.len() {
            0 | 1 => s.fc.child(),
            _ => self.calc_ctx(&p.filters, &scope)?,
        };
        let values = counted.iter().map(|e| CellItem::Expr(e));
        let Some(tabs) = self.rows_behind(values, s.env, &fc, &p.groups) else {
            return Ok(None);
        };
        let counts = self.counted_by(&counted, &tabs, s.env)?;
        let mut read = 0usize;
        for t in &tabs {
            read = read.saturating_add(self.rows(*t)?);
        }
        if read < LARGE {
            return Ok(None);
        }
        // the groups there may be: for the columns of one table, no more than its rows, and those it has
        // when it is small (a month and its number make no more groups than the month)
        let mut of_tables: Vec<(TabId, Vec<ColId>)> = Vec::new();
        for c in &p.groups {
            let t = self.col_table(*c)?;
            match of_tables.iter_mut().find(|(x, _)| *x == t) {
                Some((_, cols)) => cols.push(*c),
                None => of_tables.push((t, vec![*c])),
            }
        }
        let mut groups = 1usize;
        for (t, cols) in of_tables {
            let rows = self.rows(t)?.saturating_add(1);
            let mut n = 1usize;
            for c in &cols {
                n = n.saturating_mul(self.col(*c)?.values.len().max(1));
            }
            if cols.len() > 1
                && rows <= SMALL_TABLE
                && let Some(held) = self.combos_storage(&fc.on_table(t), t, &cols)?
            {
                n = n.min(held.len());
            }
            groups = groups.saturating_mul(n.min(rows));
        }
        // few for the rows: their scan is most of the work, and there is one either way (other values than
        // aggregations take longer to make)
        let few = match all_direct {
            true => groups <= read / ROWS_PER_GROUP,
            false => groups <= read / (4 * ROWS_PER_GROUP),
        };
        if few && !(all_direct && p.total.is_some()) {
            return Ok(None);
        }
        // the rows a group has at least, on average
        let of_group = (read / groups.max(1)).max(1);
        let enough = u64::try_from(take.saturating_mul(4).saturating_mul(of_group)).unwrap_or(u64::MAX);
        let read = u64::try_from(read).unwrap_or(u64::MAX);
        let enough = enough.max(SOME_ROWS);
        if enough > read / 4 && !few {
            return Ok(None);
        }

        let call = |name: &str, args: Vec<Option<Expr>>| Expr::Call {
            name: name.into(),
            name_span: grouping.span(),
            args,
            span: grouping.span(),
        };
        let named_items = || {
            p.items.iter().flat_map(|(n, e)| {
                let name = Expr::Str {
                    value: n.clone(),
                    span: e.span(),
                };
                [Some(name), Some((*e).clone())]
            })
        };
        let columns = p.columns.iter().map(|c| Some((*c).clone()));
        let mut detail = call("SUMMARIZECOLUMNS", columns.chain(named_items()).collect());
        if let Some(c) = kept {
            detail = call("FILTER", vec![Some(detail), Some(c.clone())]);
        }
        // (the grand total's row counts among the first when it comes first)
        let left = match total_first {
            true => take.saturating_sub(1),
            false => take,
        };
        let cut = Cut {
            source: &detail,
            keys_of,
            env: s.env,
            by,
            counts,
            take: left,
        };
        let mut rows = Vec::new();
        if left > 0 && (few || !self.leading(&cut, 0, &fc, enough, &mut rows)?) {
            // (the grand total aside, a grouping of aggregations is read from its scans)
            if !(all_direct && p.total.is_some()) {
                return Ok(None);
            }
            rows.clear();
            self.part(&cut, &fc, &mut rows)?;
        }
        #[cfg(test)]
        LEADING.with(|c| c.set(c.get().saturating_add(1)));
        let mut cols: Vec<TCol> = p.groups.iter().map(|c| TCol::of(*c)).collect();
        if let Some(total) = p.total {
            cols.push(TCol::named(total, Some(DataType::Boolean)));
        }
        for (n, e) in &p.items {
            cols.push(TCol::named(n.clone(), self.static_type(e, 0)));
        }
        if p.total.is_some() {
            let width = p.groups.len();
            for r in &mut rows {
                r.insert(width.min(r.len()), V::Bool(false));
            }
            if total_first || rows.len() < take {
                let whole = call("SUMMARIZECOLUMNS", named_items().collect());
                let scope = Scope { fc: &fc, ..scope };
                let t = self.table(&whole, &scope)?;
                let row = self.tab_values(&t)?.iter().next().map(|items| {
                    let blank = std::iter::repeat_n(V::Blank, width);
                    let mark = std::iter::once(V::Bool(true));
                    blank.chain(mark).chain(items.iter().cloned()).collect::<Vec<V>>()
                });
                match row {
                    Some(row) => rows.insert(if total_first { 0 } else { rows.len() }, row),
                    // no value at all: no row either
                    None => rows.clear(),
                }
            }
        }
        Ok(Some(Tab::tuples(cols, rows)))
    }

    /// `e` taken apart, when it is a `SUMMARIZECOLUMNS` whose only subtotal is the grand total.
    fn taken_apart<'e>(&mut self, e: &'e Expr, s: &Scope) -> Result<Option<Parts<'e>>, Fail> {
        let Expr::Call { name, args, .. } = e else {
            return Ok(None);
        };
        if !name.eq_ignore_ascii_case("SUMMARIZECOLUMNS") {
            return Ok(None);
        }
        let f = "SUMMARIZECOLUMNS";
        let mut p = Parts {
            groups: Vec::new(),
            columns: Vec::new(),
            total: None,
            filters: vec![None],
            items: Vec::new(),
        };
        let mut plain = false;
        let mut i = 0usize;
        while let Some(a) = arg(args, i) {
            i = i.saturating_add(1);
            let columns: Vec<&Expr> = match a {
                Expr::Str { .. } => {
                    i = i.saturating_sub(1);
                    break;
                }
                Expr::Column { table, name, .. } if self.measure_def(table.as_deref(), name).is_none() => {
                    plain = true;
                    vec![a]
                }
                Expr::Call { name, args: ra, .. } if name.eq_ignore_ascii_case("ROLLUPADDISSUBTOTAL") => {
                    let (Some(of), Some(Expr::Str { value, .. }), 2, None) =
                        (arg(ra, 0), arg(ra, 1), ra.len(), p.total)
                    else {
                        return Ok(None);
                    };
                    p.total = Some(value);
                    match of {
                        Expr::Column { .. } => vec![of],
                        Expr::Call { name, args: ga, .. } if name.eq_ignore_ascii_case("ROLLUPGROUP") => {
                            ga.iter().flatten().collect()
                        }
                        _ => return Ok(None),
                    }
                }
                Expr::Call { name, .. } if super::topn::is_grouping_modifier_name(name) => return Ok(None),
                other if self.is_table_expr(other, s.env) => {
                    p.filters.push(Some(other.clone()));
                    continue;
                }
                _ => return Ok(None),
            };
            for c in columns {
                let Expr::Column { variation: None, .. } = c else {
                    return Ok(None);
                };
                let Ok(id) = self.col_arg(c, &[], f) else {
                    return Ok(None);
                };
                if p.groups.contains(&id) {
                    return Ok(None);
                }
                p.groups.push(id);
                p.columns.push(c);
            }
        }
        let Ok(items) = pairs(args, i, f) else {
            return Ok(None);
        };
        p.items = items;
        // (a column beside the subtotal's has a total of its own for each value)
        let shape = !(p.groups.is_empty() || p.items.is_empty() || plain && p.total.is_some());
        Ok(shape.then_some(p))
    }

    /// Whether `e` is a number made of aggregations by operators that no value makes fail: one more
    /// filter on a grouping column changes it in no group the filter keeps.
    fn unmoved(&mut self, e: &Expr, env: &Env, names: &mut Vec<String>, depth: usize) -> bool {
        if depth > MAX_EXPR_DEPTH {
            return false;
        }
        let d = depth.saturating_add(1);
        if names.is_empty()
            && let Some((agg, c)) = self.direct_agg(e, env, 0)
        {
            return match agg {
                Agg::Min | Agg::Max => matches!(
                    self.col_type(c),
                    Some(DataType::Int64 | DataType::Double | DataType::Decimal)
                ),
                _ => true,
            };
        }
        match e {
            // (a far larger one may pass what Currency holds)
            Expr::Number { text, .. } => text.len() <= 6,
            Expr::Name { name, .. } => names.iter().any(|n| n.eq_ignore_ascii_case(name)),
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => {
                let Some(def) = self.measure_def(table.as_deref(), name) else {
                    return false;
                };
                let body = def.expr.as_ref();
                body.is_some_and(|b| self.unmoved(b, &Env::new(), &mut Vec::new(), d))
            }
            Expr::Unary { op, operand, .. } => {
                matches!(op.as_str(), "-" | "+") && self.unmoved(operand, env, names, d)
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                // (a product of two sums may pass what Currency holds)
                let factor = |e: &Expr| matches!(e, Expr::Number { text, .. } if text.len() <= 4);
                let op = op.as_str();
                (matches!(op, "+" | "-" | "/") || op == "*" && (factor(lhs) || factor(rhs)))
                    && self.unmoved(lhs, env, names, d)
                    && self.unmoved(rhs, env, names, d)
            }
            Expr::Call { name, args, .. } => {
                let two = name.eq_ignore_ascii_case("DIVIDE") && matches!(args.len(), 2 | 3);
                (two || name.eq_ignore_ascii_case("COALESCE"))
                    && args
                        .iter()
                        .all(|a| a.as_ref().is_some_and(|a| self.unmoved(a, env, names, d)))
            }
            Expr::Var { bindings, body, .. } => {
                let outer = names.len();
                let mut ok = true;
                for b in bindings {
                    ok = ok && self.unmoved(&b.value, env, names, d);
                    names.push(b.name.clone());
                }
                let ok = ok && self.unmoved(body, env, names, d);
                names.truncate(outer);
                ok
            }
            _ => false,
        }
    }

    /// Whether no sum in the values of a grouping can pass what a whole number or Currency holds: such an
    /// error in a group that is not read would not be told.
    fn all_within<'e>(&mut self, items: impl Iterator<Item = &'e Expr>, env: &Env) -> Result<bool, Fail> {
        // (each column summed, and how far its sum is to stay)
        let mut sums: Vec<(ColId, u64)> = Vec::new();
        for e in items {
            let factor = match self.direct_agg(e, env, 0) {
                Some(_) => 1,
                None => FACTOR,
            };
            let mut of = Vec::new();
            self.aggs_of(e, env, &mut of, 0);
            let summed = of.into_iter().filter(|(agg, _)| *agg == Agg::Sum);
            sums.extend(summed.map(|(_, c)| (c, factor)));
        }
        for (c, factor) in sums {
            let (d, n) = (self.col(c)?, self.rows(self.col_table(c)?)?);
            let most = u64::try_from(n).unwrap_or(u64::MAX).saturating_mul(factor);
            if farthest(&d)
                .checked_mul(most)
                .is_none_or(|x| i64::try_from(x).is_err())
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The aggregations `e`, which [`Engine::unmoved`] follows, reads.
    fn aggs_of(&mut self, e: &Expr, env: &Env, out: &mut Vec<(Agg, ColId)>, depth: usize) {
        if depth > MAX_EXPR_DEPTH {
            return;
        }
        let d = depth.saturating_add(1);
        if let Some(read) = self.direct_agg(e, env, 0) {
            if !out.contains(&read) {
                out.push(read);
            }
            return;
        }
        match e {
            Expr::Column { table, name, .. } => {
                if let Some(def) = self.measure_def(table.as_deref(), name)
                    && let Some(b) = &def.expr
                {
                    self.aggs_of(b, &Env::new(), out, d);
                }
            }
            Expr::Unary { operand, .. } => self.aggs_of(operand, env, out, d),
            Expr::Binary { lhs, rhs, .. } => {
                self.aggs_of(lhs, env, out, d);
                self.aggs_of(rhs, env, out, d);
            }
            Expr::Call { args, .. } => args.iter().flatten().for_each(|a| self.aggs_of(a, env, out, d)),
            Expr::Var { bindings, body, .. } => {
                bindings.iter().for_each(|b| self.aggs_of(&b.value, env, out, d));
                self.aggs_of(body, env, out, d);
            }
            _ => {}
        }
    }

    /// Adds to `out` the first rows of the groups in `fc`, by the values of the order's column
    /// `level` on, until it has as many as asked. `false`: nothing was read, the groups are to be read
    /// at once (only at the first column).
    fn leading(
        &mut self,
        cut: &Cut<'_>,
        level: usize,
        fc: &FCtx,
        enough: u64,
        out: &mut Vec<Vec<V>>,
    ) -> Result<bool, Fail> {
        let whole = |eng: &mut Self, out: &mut Vec<Vec<V>>| match level {
            0 => Ok(false),
            _ => eng.part(cut, fc, out).map(|()| true),
        };
        let Some(&(c, desc)) = cut.by.get(level) else {
            return whole(self, out);
        };
        let Some(mut rows) = self.rows_by_code(&cut.counts, c, fc)? else {
            return whole(self, out);
        };
        let d = self.col(c)?;
        let deeper = cut.by.len() > level.saturating_add(1);
        // the first values, more of them, then all the others, in no order
        let mut enough = enough;
        for round in 0..ROUNDS {
            let left = rows.iter().fold(0u64, |a, n| a.saturating_add(*n));
            if left == 0 {
                return Ok(true);
            }
            // (no more groups than rows with a value: few of them are made as fast as they are chosen)
            if level == 0 && round == 0 && left < MANY_ROWS as u64 {
                return Ok(false);
            }
            let heavy = |n: u64| deeper && n / 4 > enough;
            self.tick(rows.len())?;
            let ordered = match enough {
                u64::MAX => None,
                _ => first_values(self.lang, &d, &rows, enough, desc),
            };
            if ordered.is_none() && round == 0 {
                return whole(self, out);
            }
            let mut codes: Vec<u32> = Vec::new();
            // the values of `codes`: those of one alone are cut by the next column, whose order is not
            // that of the rows of several
            let mut values = 0usize;
            let of = |c: &u32| rows.get(*c as usize).copied().unwrap_or(0);
            for value in ordered.iter().flatten() {
                if values > 0 && heavy(value.iter().map(of).sum()) {
                    break;
                }
                codes.extend(value);
                values = values.saturating_add(1);
            }
            let held: u64 = codes.iter().map(of).sum();
            let alone = values == 1 && heavy(held);
            // most of what is left: all of it
            if !alone && (ordered.is_none() || held > left / 2) {
                if round == 0 {
                    return whole(self, out);
                }
                let all = (0u32..).zip(&rows).filter(|(_, n)| **n > 0);
                codes = all.map(|(c, _)| c).collect();
            }
            let mut narrowed = fc.child();
            narrowed.filters.push(self.codes_filter(c, &codes)?);
            match alone {
                true => {
                    self.leading(cut, level.saturating_add(1), &narrowed, enough, out)?;
                }
                false => self.part(cut, &narrowed, out)?,
            }
            if out.len() >= cut.take {
                return Ok(true);
            }
            for c in codes {
                if let Some(n) = rows.get_mut(c as usize) {
                    *n = 0;
                }
            }
            // as many rows more as the groups lacking had so far; most of what is left: all of it
            let (made, lacks) = (out.len().max(1) as u64, cut.take.saturating_sub(out.len()) as u64);
            let more = u128::from(held.max(enough)) * u128::from(lacks) * 2 / u128::from(made);
            let more = u64::try_from(more).unwrap_or(u64::MAX).max(enough);
            enough = match more > left.saturating_sub(held) / 4 || round.saturating_add(2) >= ROUNDS {
                true => u64::MAX,
                false => more,
            };
        }
        Ok(true)
    }

    /// Adds to `out` the first rows of the groups in `fc`, as many as it lacks.
    fn part(&mut self, cut: &Cut<'_>, fc: &FCtx, out: &mut Vec<Vec<V>>) -> Result<(), Fail> {
        #[cfg(test)]
        PARTS.with(|c| c.set(c.get().saturating_add(1)));
        let scope = Scope {
            fc,
            rc: &[],
            env: cut.env,
            depth: 0,
            mdepth: 0,
        };
        let lacks = cut.take.saturating_sub(out.len());
        let t = self.top_n_of(lacks as f64, cut.source, cut.keys_of, &scope)?;
        out.extend(self.tab_values(&t)?.iter().cloned());
        Ok(())
    }

    /// The counts of rows by which the values `items` can be other than blank, over the tables `tabs`:
    /// those where a summed column holds a value, when all of them read such columns, else every row. A
    /// measure blank in most rows has few groups among the first ones.
    fn counted_by(&mut self, items: &[&Expr], tabs: &[TabId], env: &Env) -> Result<Vec<(Agg, ColId)>, Fail> {
        let mut read = Vec::new();
        for e in items {
            self.aggs_of(e, env, &mut read, 0);
        }
        let mut out = Vec::new();
        for (agg, c) in read {
            if !matches!(agg, Agg::Sum | Agg::Avg | Agg::Count) {
                out.clear();
                break;
            }
            // (an exact sum counts them as it adds; one of doubles may be made another way, which does not)
            let exact = matches!(self.col_type(c), Some(DataType::Decimal | DataType::Int64));
            let agg = if exact { agg } else { Agg::Count };
            if !out.iter().any(|(_, x)| *x == c) {
                out.push((agg, c));
            }
        }
        if out.is_empty() || out.len() > MOST_COUNTS {
            out.clear();
            for t in tabs {
                out.extend(self.value_cols(*t).first().map(|c| (Agg::CountRows, *c)));
            }
        }
        Ok(out)
    }

    /// How many of the rows `counts` counts, among those visible in `fc`, each value of the column `c` has;
    /// `None`: it does not reach one of their tables by one path.
    fn rows_by_code(
        &mut self,
        counts: &[(Agg, ColId)],
        c: ColId,
        fc: &FCtx,
    ) -> Result<Option<Vec<u64>>, Fail> {
        let of = self.col_table(c)?;
        let mut out = vec![0u64; self.col(c)?.values.len()];
        if counts.is_empty() {
            return Ok(None);
        }
        for (agg, counted) in counts {
            let t = self.col_table(*counted)?;
            let reached = self.reach(fc, t)?.get(of).copied().unwrap_or(false);
            if !reached || self.group_lut(fc, t, c)?.is_none() {
                return Ok(None);
            }
            let Some(plan) = self.vector_plan(*agg, *counted, fc, &[c])? else {
                return Ok(None);
            };
            for (code, n) in (0u32..).zip(&mut out) {
                match plan.rows_held(plan.group_of(&[code])) {
                    Some(x) => *n = n.saturating_add(x),
                    None => return Ok(None),
                }
            }
        }
        Ok(Some(out))
    }
}

/// [`super::super::store::DerivedSet::farthest`] of the column `d`.
fn farthest(d: &ColData) -> u64 {
    let find = || {
        if let Some((packed, base, step)) = d.codes.affine() {
            let ids = u64::try_from(packed.lut().len()).unwrap_or(u64::MAX);
            let far = step.unsigned_abs().saturating_mul(ids);
            return base.unsigned_abs().saturating_add(far);
        }
        d.values.ready();
        let of = |v: &CellValue| match v {
            CellValue::Int(x) | CellValue::Decimal(x) => x.unsigned_abs(),
            // (as Currency, when others of the column are)
            CellValue::Real(x) => (x.abs() * 10_000.0) as u64,
            _ => 0,
        };
        let (n, block) = (d.values.len(), super::super::sort::BLOCK);
        let part = |b: usize| {
            let from = b.saturating_mul(block);
            let codes = from..from.saturating_add(block).min(n);
            codes.map(|c| d.values.with(c, of)).max().unwrap_or(0)
        };
        let parts = n.div_ceil(block);
        let far = bicraft_scan::pool::map(parts, part);
        far.map_or(u64::MAX, |f| f.into_iter().max().unwrap_or(0))
    };
    *d.derived.get().farthest.get_or_init(find)
}

/// A condition on the values of a grouping (`FILTER(SUMMARIZECOLUMNS(…, "x", …), [x] > 100)`) that
/// compares numbers, so that no row makes it fail.
#[derive(Debug)]
pub(super) enum Kept {
    Both(Box<[Kept; 2]>),
    Either(Box<[Kept; 2]>),
    Compare(String, Side, Side),
}

/// A side of a comparison of [`Kept`]: the value of an item, or a constant.
#[derive(Debug)]
pub(super) enum Side {
    Item(usize),
    Is(V),
}

impl Kept {
    /// The condition `e` on the items of `names`; `None`: it reads something else.
    pub(super) fn of(e: &Expr, names: &[&str], depth: usize) -> Option<Kept> {
        if depth > MAX_EXPR_DEPTH {
            return None;
        }
        let d = depth.saturating_add(1);
        let two = |a: &Expr, b: &Expr| Some(Box::new([Kept::of(a, names, d)?, Kept::of(b, names, d)?]));
        match e {
            Expr::Binary { op, lhs, rhs, .. } => match op.as_str() {
                "&&" => two(lhs, rhs).map(Kept::Both),
                "||" => two(lhs, rhs).map(Kept::Either),
                "<" | "<=" | ">" | ">=" | "=" | "<>" => {
                    let (a, b) = (Side::of(lhs, names)?, Side::of(rhs, names)?);
                    Some(Kept::Compare(op.clone(), a, b))
                }
                _ => None,
            },
            Expr::Call { name, args, .. } => match args.as_slice() {
                [Some(a), Some(b)] if name.eq_ignore_ascii_case("AND") => two(a, b).map(Kept::Both),
                [Some(a), Some(b)] if name.eq_ignore_ascii_case("OR") => two(a, b).map(Kept::Either),
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether it holds where the items have the values `at` gives; `None`: a value does not compare.
    pub(super) fn holds(&self, lang: TextOrder, at: &impl Fn(usize) -> V) -> Option<bool> {
        match self {
            Kept::Both(k) => {
                let [a, b] = &**k;
                Some(a.holds(lang, at)? && b.holds(lang, at)?)
            }
            Kept::Either(k) => {
                let [a, b] = &**k;
                Some(a.holds(lang, at)? || b.holds(lang, at)?)
            }
            Kept::Compare(op, a, b) => {
                let value = |s: &Side| match s {
                    Side::Item(i) => at(*i),
                    Side::Is(v) => v.clone(),
                };
                compares(lang, op, &value(a), &value(b))
            }
        }
    }
}

impl Side {
    fn of(e: &Expr, names: &[&str]) -> Option<Side> {
        match e {
            Expr::Number { text, .. } => V::literal(text).map(Side::Is),
            Expr::Unary { op, operand, .. } if op == "-" => match operand.as_ref() {
                Expr::Number { text, .. } => negate(&V::literal(text)?).ok().map(Side::Is),
                _ => None,
            },
            Expr::Column {
                table: None,
                name,
                variation: None,
                ..
            } => names
                .iter()
                .position(|n| n.eq_ignore_ascii_case(name))
                .map(Side::Item),
            _ => None,
        }
    }
}

/// The first values of the column `d` in the order [`super::tables::sort_cmp`] gives them (`desc`: from
/// the last), until they have about `enough` of the rows `rows` counts for each code: the codes of each
/// value, those of no row left out; one value at least. `None`: a value has no place among the others.
fn first_values(
    lang: TextOrder,
    d: &ColData,
    rows: &[u64],
    enough: u64,
    desc: bool,
) -> Option<Vec<Vec<u32>>> {
    let of = |code: u32| rows.get(code as usize).copied().unwrap_or(0);
    let met: Vec<u32> = (0u32..)
        .zip(rows)
        .filter(|(_, n)| **n > 0)
        .map(|(c, _)| c)
        .collect();
    let all = rows.iter().fold(0u64, |a, n| a.saturating_add(*n));
    let average = (all / u64::try_from(met.len()).ok()?.max(1)).max(1);
    let most = usize::try_from(enough / average).unwrap_or(usize::MAX);
    let most = most.saturating_add(most / 4).max(FEW_VALUES).min(met.len());
    // the first codes of an order, by value, each with whether its value is another than the one before
    let by_value = |order: &mut dyn Iterator<Item = (u32, bool)>| {
        let (mut out, mut held, mut other): (Vec<Vec<u32>>, u64, bool) = (Vec::new(), 0, false);
        for (code, new) in order {
            other |= new;
            if other && held >= enough {
                break;
            }
            if of(code) == 0 {
                continue;
            }
            held = held.saturating_add(of(code));
            match out.last_mut() {
                Some(value) if !other => value.push(code),
                _ => out.push(vec![code]),
            }
            other = false;
        }
        out
    };
    // (of all the values of the column, more than `most` when some have no row)
    let among = usize::try_from(
        (most as u128 * d.values.len() as u128 / met.len().max(1) as u128).min(usize::MAX as u128),
    );
    if let Some(head) = first_codes(lang, d, among.unwrap_or(most), met.len(), desc) {
        let out = by_value(&mut head.codes.iter().copied());
        if !out.is_empty() {
            return Some(out);
        }
    }
    d.values.ready();
    let value = |c: &u32| d.values.with(*c as usize, V::of_cell);
    let parts: Vec<&[u32]> = met.chunks(super::super::sort::BLOCK).collect();
    let read = |p: usize| -> Vec<V> {
        parts
            .get(p)
            .into_iter()
            .flat_map(|c| c.iter().map(value))
            .collect()
    };
    let values: Vec<V> = bicraft_scan::pool::map(parts.len(), read)?
        .into_iter()
        .flatten()
        .collect();
    if values
        .iter()
        .any(|v| matches!(v, V::Num(x) | V::Date(x) if x.is_nan()))
    {
        return None;
    }
    let at = |i: usize| values.get(i).unwrap_or(&V::Blank);
    let order: Vec<(usize, bool)> = match TopKey::read(met.len(), at) {
        Some(k) => {
            let by = |a: usize, b: usize| {
                let o = k.cmp_rows(a, b);
                if desc { o.reverse() } else { o }
            };
            let mut some = k.candidates(most, desc);
            some.sort_by(|a, b| by(*a, *b));
            let mut before = None;
            let new = |i: usize| before.replace(i).is_none_or(|b| by(b, i).is_ne());
            let new: Vec<bool> = some.iter().copied().map(new).collect();
            some.into_iter().zip(new).collect()
        }
        None => {
            let some = first_texts(lang, met.len(), most, desc, at);
            in_order(lang, &some.unwrap_or_else(|| (0..met.len()).collect()), desc, at)
        }
    };
    let mut codes = order
        .iter()
        .filter_map(|(i, new)| met.get(*i).map(|c| (*c, *new)));
    Some(by_value(&mut codes))
}

#[cfg(test)]
thread_local! {
    /// How many `TOPN`s were answered from the first values of their columns on this thread, and the parts
    /// they grouped.
    pub(super) static LEADING: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(super) static PARTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
