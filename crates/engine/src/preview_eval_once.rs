//! `FILTER` conditions against values that do not depend on the row (`docs/storage-engine.md`,
//! "Conditions of a `FILTER`"): `FILTER(ALL('Date'), 'Date'[Date] <= MAX('Date'[Date]))`.
//!
//! Role: filter table row (fast-path)
//!
//! - **Parts evaluated once** ([`Engine::with_parts`]): a part of the condition that reads no
//!   row, no measure, no volatile function and no context of an outer iteration has one value in
//!   the filter context `FILTER` runs in. It is evaluated when a row first reaches it, then kept
//!   until the filter ends. A part no row reaches is not evaluated, so its error stays unseen,
//!   and a part that fails is not kept: the error is the row's, as before.
//! - **Comparisons through the dictionary** ([`Engine::filter_by_order`]): a condition made of
//!   comparisons of the table's columns with such values, joined by `&&` and `||`, is read off
//!   the columns' sorted values: the values a comparison keeps are a range of them, found by
//!   bisection with the evaluator's own comparison. The right side of `&&` and `||` is only
//!   looked at for the rows that reach it.
//!
//! The reference evaluator (no column store) keeps neither, and is what the tests compare with.

use std::cmp::Ordering;

use bicraft_dax::ast::Expr;
use bicraft_vertipaq::CellValue;

use super::pred::{Cmp, cmp};
use super::storage::pure_function;
use super::{
    Bind, ColId, Engine, Env, FCtx, Fail, Scope, TabId, V, agg_function, compare_vals, reads_data, same_value,
};

/// Most nested operators looked into.
const MAX_DEPTH: usize = 64;

/// Rows per distinct value of the condition's columns from which the condition is evaluated once
/// per combination of them instead ([`Engine::filter_by_codes`]).
const MANY_ROWS: usize = 64;

/// Rows per task of [`select`].
const CHUNK: usize = 1 << 16;

/// A part's value.
#[derive(Debug)]
enum Once {
    /// No row reached it yet, or it failed.
    Waiting,
    /// Being evaluated.
    Running,
    Known(V),
}

/// The parts of the condition of a running `FILTER`, by expression address, and the filter
/// context and variables they are evaluated in.
#[derive(Debug)]
pub(super) struct Parts {
    fc: *const FCtx,
    env: *const Env,
    parts: Vec<(usize, Once)>,
}

impl Parts {
    fn at(&self, e: &Expr, fc: &FCtx, env: &Env) -> Option<usize> {
        if !std::ptr::eq(self.fc, fc) || !std::ptr::eq(self.env, env) {
            return None;
        }
        let at = address(e);
        self.parts.iter().position(|(a, _)| *a == at)
    }
}

fn address(e: &Expr) -> usize {
    e as *const Expr as usize
}

/// What the rows iterated inside a part give values to.
#[derive(Debug, Default, Clone)]
struct Bound {
    tables: Vec<TabId>,
    cols: Vec<ColId>,
}

impl Bound {
    fn and(&self, other: &Bound) -> Bound {
        let mut b = self.clone();
        b.tables.extend(&other.tables);
        b.cols.extend(&other.cols);
        b
    }
}

/// A condition made of comparisons.
enum Cond<'e> {
    Cmp {
        col: ColId,
        op: Cmp,
        value: &'e Expr,
        /// `value` is a constant: `=`, `==` and `<>` match texts as the column stores them.
        stored: bool,
    },
    And(Box<Cond<'e>>, Box<Cond<'e>>),
    Or(Box<Cond<'e>>, Box<Cond<'e>>),
}

impl Cond<'_> {
    fn cols(&self, out: &mut Vec<ColId>) {
        match self {
            Cond::Cmp { col, .. } => {
                if !out.contains(col) {
                    out.push(*col);
                }
            }
            Cond::And(a, b) | Cond::Or(a, b) => {
                a.cols(out);
                b.cols(out);
            }
        }
    }
}

impl Engine<'_, '_> {
    /// Runs `f`, which evaluates the condition `pred` in the scope `s` for many rows, with the
    /// parts of `pred` that read no row evaluated once.
    pub(super) fn with_parts<R>(
        &mut self,
        pred: &Expr,
        s: &Scope,
        f: impl FnOnce(&mut Self) -> Result<R, Fail>,
    ) -> Result<R, Fail> {
        let mut parts = Vec::new();
        if self.store.is_some() {
            self.parts_of(pred, s.env, &mut parts, 0);
        }
        if parts.is_empty() {
            return f(self);
        }
        self.once.push(Parts {
            fc: s.fc,
            env: s.env,
            parts: parts.into_iter().map(|a| (a, Once::Waiting)).collect(),
        });
        let r = f(self);
        self.once.pop();
        r
    }

    /// Whether `e` is a part of the running condition, evaluated in the same context.
    pub(super) fn is_part(&self, e: &Expr, fc: &FCtx, env: &Env) -> bool {
        self.once.last().is_some_and(|p| p.at(e, fc, env).is_some())
    }

    /// The value of a part of the running condition, evaluated the first time; `None`: `e` is not
    /// one.
    pub(super) fn part_value(&mut self, e: &Expr, s: &Scope) -> Result<Option<V>, Fail> {
        let Some(level) = self.once.len().checked_sub(1) else {
            return Ok(None);
        };
        let Some(i) = self.once.last().and_then(|p| p.at(e, s.fc, s.env)) else {
            return Ok(None);
        };
        match self.part_slot(level, i) {
            Some(Once::Known(v)) => return Ok(Some(v.clone())),
            Some(slot @ Once::Waiting) => *slot = Once::Running,
            Some(Once::Running) | None => return Ok(None),
        }
        hit(0);
        let r = self.scalar(e, s);
        if let Some(slot) = self.part_slot(level, i) {
            *slot = match &r {
                Ok(v) => Once::Known(v.clone()),
                Err(_) => Once::Waiting,
            };
        }
        r.map(Some)
    }

    fn part_slot(&mut self, level: usize, i: usize) -> Option<&mut Once> {
        self.once.get_mut(level)?.parts.get_mut(i).map(|(_, slot)| slot)
    }

    /// The addresses of the largest parts of `e` that read no row.
    fn parts_of(&mut self, e: &Expr, env: &Env, out: &mut Vec<usize>, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        let d = depth.saturating_add(1);
        if self.reads_no_row(e, env, &Bound::default(), d) {
            // (a literal or a variable is its value already)
            if matches!(e, Expr::Unary { .. } | Expr::Binary { .. } | Expr::Call { .. }) {
                out.push(address(e));
            }
            return;
        }
        match e {
            Expr::Unary { operand, .. } => self.parts_of(operand, env, out, d),
            Expr::Binary { op, lhs, rhs, .. } => {
                self.parts_of(lhs, env, out, d);
                if !op.eq_ignore_ascii_case("IN") {
                    self.parts_of(rhs, env, out, d);
                }
            }
            Expr::Call { name, args, .. } if pure_function(&name.to_ascii_uppercase(), args.len()) => {
                for a in args.iter().flatten() {
                    self.parts_of(a, env, out, d);
                }
            }
            _ => {}
        }
    }

    /// Whether the value of `e` depends only on the filter context and the variables: literals,
    /// scalar variables, operators and pure functions of such values, aggregations of model
    /// columns, and iterators over tables that depend on nothing else ([`Engine::rows_bound`]),
    /// whose rows give values to `bound`.
    fn reads_no_row(&mut self, e: &Expr, env: &Env, bound: &Bound, depth: usize) -> bool {
        if depth > MAX_DEPTH {
            return false;
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Bool { .. } => true,
            Expr::Name { name, .. } => {
                let lower = name.to_lowercase();
                matches!(
                    env.iter().rev().find(|(n, _)| *n == lower),
                    Some((_, Bind::S(_) | Bind::C(_)))
                )
            }
            Expr::Column { .. } => self.col_ref(e).is_some_and(|c| {
                bound.cols.contains(&c) || self.col_table(c).is_ok_and(|t| bound.tables.contains(&t))
            }),
            Expr::Unary { operand, .. } => self.reads_no_row(operand, env, bound, d),
            Expr::Binary { op, lhs, rhs, .. } => {
                !op.eq_ignore_ascii_case("IN")
                    && self.reads_no_row(lhs, env, bound, d)
                    && self.reads_no_row(rhs, env, bound, d)
            }
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                let given: Vec<&Expr> = args.iter().flatten().collect();
                if agg_function(&up, args.len()).is_some() {
                    return matches!(given.as_slice(), [c] if self.col_ref(c).is_some());
                }
                match (up.as_str(), given.as_slice()) {
                    ("SELECTEDVALUE", [c, rest @ ..]) => {
                        self.col_ref(c).is_some() && rest.iter().all(|a| self.reads_no_row(a, env, bound, d))
                    }
                    ("HASONEVALUE" | "HASONEFILTER" | "ISFILTERED" | "ISCROSSFILTERED", [c]) => {
                        self.col_ref(c).is_some()
                    }
                    ("COUNTROWS" | "ISEMPTY", [t]) => self.rows_bound(t, env, bound, d).is_some(),
                    ("SUMX" | "AVERAGEX" | "MINX" | "MAXX" | "COUNTX" | "COUNTAX", [t, body]) => self
                        .rows_bound(t, env, bound, d)
                        .is_some_and(|rows| self.reads_no_row(body, env, &bound.and(&rows), d)),
                    ("EDATE" | "EOMONTH", _) => given.iter().all(|a| self.reads_no_row(a, env, bound, d)),
                    _ => {
                        pure_function(&up, args.len())
                            && given.iter().all(|a| self.reads_no_row(a, env, bound, d))
                    }
                }
            }
            _ => false,
        }
    }

    /// What the rows of the table `e` give values to, when its rows depend only on the filter
    /// context and the variables: a model table, a table variable, `VALUES`, `DISTINCT` and `ALL`
    /// of model columns or tables, `FILTER` of such a table by such a condition.
    fn rows_bound(&mut self, e: &Expr, env: &Env, bound: &Bound, depth: usize) -> Option<Bound> {
        if depth > MAX_DEPTH {
            return None;
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Name { name, .. } => {
                let lower = name.to_lowercase();
                match env.iter().rev().find(|(n, _)| *n == lower) {
                    // (the columns it gives values to are not looked at: none counts)
                    Some((_, Bind::T(_) | Bind::L(_))) => Some(Bound::default()),
                    Some(_) => None,
                    None => self.table_id(name).map(|t| Bound {
                        tables: vec![t],
                        cols: Vec::new(),
                    }),
                }
            }
            Expr::Call { name, args, .. } => {
                let given: Vec<&Expr> = args.iter().flatten().collect();
                match (name.to_ascii_uppercase().as_str(), given.as_slice()) {
                    ("FILTER", [t, pred]) => {
                        let rows = self.rows_bound(t, env, bound, d)?;
                        self.reads_no_row(pred, env, &bound.and(&rows), d).then_some(rows)
                    }
                    ("VALUES" | "DISTINCT" | "ALL" | "ALLNOBLANKROW", [t @ Expr::Name { .. }]) => {
                        self.rows_bound(t, env, bound, d).filter(|b| !b.tables.is_empty())
                    }
                    ("VALUES" | "DISTINCT", [c]) => Some(Bound {
                        tables: Vec::new(),
                        cols: vec![self.col_ref(c)?],
                    }),
                    ("ALL" | "ALLNOBLANKROW", [_, ..]) => Some(Bound {
                        tables: Vec::new(),
                        cols: given.iter().map(|c| self.col_ref(c)).collect::<Option<_>>()?,
                    }),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// `FILTER` over the rows `rows` of `t` whose condition is made of comparisons of its columns
    /// with values that read no row: the rows kept, in order. `None`: another path (another
    /// condition, many rows per value, a comparison that fails).
    pub(super) fn filter_by_order(
        &mut self,
        t: TabId,
        rows: &[u32],
        pred: &Expr,
        s: &Scope,
    ) -> Result<Option<Vec<u32>>, Fail> {
        let Some(cond) = self.cond(pred, t, s, 0)? else {
            return Ok(None);
        };
        let mut cols = Vec::new();
        cond.cols(&mut cols);
        let mut combos = 1usize;
        for c in cols {
            combos = combos.saturating_mul(self.col(c)?.values.len());
        }
        if combos.saturating_mul(MANY_ROWS) < rows.len() {
            return Ok(None);
        }
        let Some(kept) = self.rows_where(&cond, rows, None, s)? else {
            return Ok(None);
        };
        hit(1);
        Ok(Some(
            rows.iter()
                .zip(&kept)
                .filter(|(_, k)| **k)
                .map(|(r, _)| *r)
                .collect(),
        ))
    }

    /// Whether the condition `e` over the rows of `t` is made of comparisons of its columns with
    /// values that read no row, which the columns' order answers.
    pub(super) fn compares_values(&mut self, e: &Expr, t: TabId, s: &Scope) -> Result<bool, Fail> {
        Ok(self.cond(e, t, s, 0)?.is_some())
    }

    /// `e` as a condition made of comparisons.
    fn cond<'e>(&mut self, e: &'e Expr, t: TabId, s: &Scope, depth: usize) -> Result<Option<Cond<'e>>, Fail> {
        let Expr::Binary { op, lhs, rhs, .. } = e else {
            return Ok(None);
        };
        if depth > MAX_DEPTH {
            return Ok(None);
        }
        let d = depth.saturating_add(1);
        if matches!(op.as_str(), "&&" | "||") {
            let Some(a) = self.cond(lhs, t, s, d)? else {
                return Ok(None);
            };
            let Some(b) = self.cond(rhs, t, s, d)? else {
                return Ok(None);
            };
            let (a, b) = (Box::new(a), Box::new(b));
            return Ok(Some(if op == "&&" {
                Cond::And(a, b)
            } else {
                Cond::Or(a, b)
            }));
        }
        let Some(op) = Cmp::of(op) else {
            return Ok(None);
        };
        let (col, op, value) = match (self.own_column(lhs, t), self.own_column(rhs, t)) {
            (Some(c), None) => (c, op, rhs.as_ref()),
            (None, Some(c)) => (c, op.flipped(), lhs.as_ref()),
            _ => return Ok(None),
        };
        let mut deps = Vec::new();
        if !self.row_deps(s.fc, value, t, s.env, &mut deps, 0)? || !deps.is_empty() {
            return Ok(None);
        }
        Ok(Some(Cond::Cmp {
            col,
            op,
            value,
            stored: self.imported_col(col) && !reads_data(value, s.env, 0),
        }))
    }

    /// Whether `cond` holds for each of `rows`, among those of `of` (all without it); the value
    /// a comparison reads is evaluated when a row reaches it. `None`: a comparison fails.
    fn rows_where(
        &mut self,
        cond: &Cond<'_>,
        rows: &[u32],
        of: Option<&[bool]>,
        s: &Scope,
    ) -> Result<Option<Vec<bool>>, Fail> {
        let n = rows.len();
        let among = |i: usize| of.is_none_or(|m| m.get(i).copied().unwrap_or(false));
        let what = move || format!("a condition over {n} rows");
        match cond {
            Cond::Cmp {
                col,
                op,
                value,
                stored,
            } => {
                if of.is_some_and(|m| !m.contains(&true)) {
                    return Ok(Some(vec![false; n]));
                }
                // (an error is left to the evaluation row by row, which reports it)
                let Ok(v) = self.scalar(value, s) else {
                    return Ok(None);
                };
                let Some(codes) = self.codes_where(*col, *op, &v, *stored)? else {
                    return Ok(None);
                };
                self.tick(n)?;
                let d = self.col(*col)?;
                Ok(select(n, |i| {
                    among(i)
                        && rows.get(i).is_some_and(|r| {
                            let code = d.codes.get(*r as usize).unwrap_or(0);
                            codes.get(code as usize).copied().unwrap_or(false)
                        })
                }))
            }
            Cond::And(a, b) => {
                let Some(a) = self.rows_where(a, rows, of, s)? else {
                    return Ok(None);
                };
                let _held = self.charge_bytes(&what, n)?;
                self.rows_where(b, rows, Some(&a), s)
            }
            Cond::Or(a, b) => {
                let Some(a) = self.rows_where(a, rows, of, s)? else {
                    return Ok(None);
                };
                let _held = self.charge_bytes(&what, n.saturating_mul(2))?;
                let rest: Vec<bool> = a.iter().enumerate().map(|(i, k)| !k && among(i)).collect();
                let Some(b) = self.rows_where(b, rows, Some(&rest), s)? else {
                    return Ok(None);
                };
                Ok(Some(a.iter().zip(&b).map(|(x, y)| *x || *y).collect()))
            }
        }
    }

    /// Whether the value of each code of column `c` compares with `v` by `op` (`stored`: texts
    /// match as the column stores them). `None`: a value does not compare with `v`, or the
    /// column's order does not say.
    fn codes_where(&mut self, c: ColId, op: Cmp, v: &V, stored: bool) -> Result<Option<Vec<bool>>, Fail> {
        let d = self.col(c)?;
        let not_a_number = |v: &V| matches!(v, V::Num(x) | V::Date(x) if x.is_nan());
        let of = |code: &u32| d.values.get(*code as usize).map_or(V::Blank, V::of_cell);
        if stored && matches!(v, V::Text(_)) && matches!(op, Cmp::Eq | Cmp::StrictEq | Cmp::Ne) {
            let keys = self.text_keys();
            return Ok(d
                .values
                .iter()
                .map(|x| match V::of_cell(x) {
                    x @ V::Text(_) => Some(same_value(&x, v, &keys, true).ok()? != matches!(op, Cmp::Ne)),
                    x => cmp(self.lang, op, &x, v).ok(),
                })
                .collect());
        }
        // texts `=` takes for one lie apart in the order of a language with letters of its own
        if matches!(v, V::Text(_))
            && matches!(op, Cmp::Eq | Cmp::StrictEq | Cmp::Ne)
            && !self.lang.ties_are_equal()
        {
            return Ok(d
                .values
                .iter()
                .map(|x| cmp(self.lang, op, &V::of_cell(x), v).ok())
                .collect());
        }
        // NaN equals every number: it has no place in the order
        if not_a_number(v)
            || d.values
                .iter()
                .any(|x| matches!(x, CellValue::Real(x) | CellValue::DateTime(x) if x.is_nan()))
        {
            return Ok(None);
        }
        let ranks = self.rank_table(&d);
        let blanks = ranks
            .1
            .partition_point(|code| matches!(d.values.get(*code as usize), None | Some(CellValue::Null)));
        let (blank, rest) = ranks.1.split_at_checked(blanks).unwrap_or((&ranks.1, &[]));
        let Ok(blank_kept) = cmp(self.lang, op, &V::Blank, v) else {
            return Ok(None);
        };
        let mut keep = vec![false; d.values.len()];
        let mut set = |codes: &[u32]| {
            for code in codes {
                if let Some(k) = keep.get_mut(*code as usize) {
                    *k = true;
                }
            }
        };
        if blank_kept {
            set(blank);
        }
        if let (Some(first), Some(last)) = (rest.first().map(of), rest.last().map(of)) {
            // values are sorted by kind, then by value: with both ends of one kind that compares
            // with `v`, so do all
            let kind = |v: &V| match v {
                V::Blank => 0u8,
                V::Num(_) | V::Cur(_) | V::Date(_) => 1,
                V::Text(_) => 2,
                V::Bool(_) => 3,
            };
            if kind(&first) != kind(&last) || compare_vals(self.lang, &first, v).is_err() {
                return Ok(None);
            }
            let lang = self.lang;
            let order = |code: &u32| compare_vals(lang, &of(code), v).unwrap_or(Ordering::Equal);
            let from = rest.partition_point(|code| order(code) == Ordering::Less);
            let to = rest.partition_point(|code| order(code) != Ordering::Greater);
            let part = |a: usize, b: usize| rest.get(a..b).unwrap_or_default();
            let end = rest.len();
            match op {
                // (`==`: a value is never a blank)
                Cmp::StrictEq if v.is_blank() => {}
                Cmp::Eq | Cmp::StrictEq => set(part(from, to)),
                Cmp::Ne => {
                    set(part(0, from));
                    set(part(to, end));
                }
                Cmp::Lt => set(part(0, from)),
                Cmp::Le => set(part(0, to)),
                Cmp::Gt => set(part(to, end)),
                Cmp::Ge => set(part(from, end)),
            }
        }
        Ok(Some(keep))
    }
}

/// `keep(i)` for each of `0..n`, on the worker pool for many.
fn select(n: usize, keep: impl Fn(usize) -> bool + Sync) -> Option<Vec<bool>> {
    let tasks = n.div_ceil(CHUNK);
    let chunk = |k: usize| -> Vec<bool> {
        let lo = k.saturating_mul(CHUNK);
        (lo..lo.saturating_add(CHUNK).min(n)).map(&keep).collect()
    };
    if tasks <= 1 {
        return Some(chunk(0));
    }
    Some(bicraft_scan::pool::map(tasks, chunk)?.concat())
}

#[cfg(test)]
thread_local! {
    /// (values of parts evaluated, tables filtered through the columns' order), for the tests.
    static HITS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

/// One more part evaluated (`0`) or table filtered through the columns' order (`1`).
#[cfg(test)]
fn hit(path: usize) {
    HITS.with(|h| {
        let (a, b) = h.get();
        h.set(if path == 0 { (a + 1, b) } else { (a, b + 1) });
    });
}

#[cfg(not(test))]
fn hit(_path: usize) {}

/// Parts evaluated and tables filtered through the columns' order so far on this thread.
#[cfg(test)]
pub(super) fn once_hits() -> (usize, usize) {
    HITS.with(|h| h.get())
}
