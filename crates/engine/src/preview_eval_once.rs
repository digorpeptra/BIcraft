//! `FILTER` conditions against values that do not depend on the row (`docs/dev/storage-engine.md`,
//! "Conditions of a `FILTER`"): `FILTER(ALL('Date'), 'Date'[Date] <= MAX('Date'[Date]))`.
//!
//! Role: filter table row (fast-path)
//!
//! - **Parts evaluated once** ([`Engine::with_parts`]): a part of the condition that reads no
//!   row, no measure, no volatile function and no context of an outer iteration has one value in
//!   the filter context `FILTER` runs in. It is evaluated when a row first reaches it, then kept
//!   until the filter ends. A part no row reaches is not evaluated, so its error stays unseen,
//!   and a part that fails is not kept: the error is the row's, as before.
//!   A column of an outer row (`SUMX(Store, CALCULATE([Sales], FILTER(ALL('Date'), 'Date'[Date] <=
//!   Store[Closed])))`) has one value too, that of the innermost outer row that holds it.
//! - **Variables of the condition** ([`Engine::free_vars`]): `VAR d = MAX('Date'[Date]) RETURN
//!   'Date'[Date] <= d`, when none reads a row, are evaluated before the rows are looked at, and
//!   the condition is what they are in scope of.
//! - **Comparisons through the dictionary** ([`Engine::filter_by_order`]): a condition made of
//!   comparisons of the table's columns with such values, joined by `&&` and `||`, is read off
//!   the columns' sorted values: the values a comparison keeps are a range of them, found by
//!   bisection with the evaluator's own comparison. The right side of `&&` and `||` is only
//!   looked at for the rows that reach it. `ISAFTER` and `ISONORAFTER` of the table's columns
//!   beside such values are read the same way, each value of a column placed once.
//! - **`EARLIER`** in a condition is a variable by the time it comes here
//!   (`preview_eval_outer.rs`).
//!
//! The reference evaluator (no column store) keeps neither, and is what the tests compare with.

use bicraft_env::seams::Seam;
use std::borrow::Cow;
use std::cmp::Ordering;

use bicraft_dax::ast::Expr;
use bicraft_vertipaq::CellValue;

use super::pred::{Cmp, cmp};
use super::storage::{pure_function, word_argument};
use super::{
    Bind, ColId, Engine, Env, FCtx, Fail, RowB, Scope, Tab, TabId, V, agg_function, compare_vals, reads_data,
    same_value,
};

/// Most nested operators looked into.
const MAX_DEPTH: usize = 64;

/// Rows per distinct value of the condition's columns from which the condition is evaluated once
/// per combination of them instead ([`Engine::filter_by_codes`]).
const MANY_ROWS: Seam = Seam::new("once::MANY_ROWS", 64);

/// Rows per task of [`select`].
const CHUNK: Seam = Seam::new("once::CHUNK", 1 << 16);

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
    /// The rows of the condition, where `ALLSELECTED` restores them.
    tab: Option<Tab>,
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

/// The expressions directly in `e`.
pub(super) fn inside(e: &Expr) -> Vec<&Expr> {
    match e {
        Expr::Unary { operand, .. } => vec![operand],
        Expr::Binary { lhs, rhs, .. } => vec![lhs, rhs],
        Expr::Call { args, .. } => args.iter().flatten().collect(),
        Expr::Var { bindings, body, .. } => {
            let values = bindings.iter().map(|b| &b.value);
            values.chain(std::iter::once(&**body)).collect()
        }
        Expr::TableCtor { rows: es, .. }
        | Expr::Tuple { items: es, .. }
        | Expr::Chain { operands: es, .. } => es.iter().collect(),
        Expr::Number { .. }
        | Expr::Str { .. }
        | Expr::Date { .. }
        | Expr::Bool { .. }
        | Expr::Name { .. }
        | Expr::Column { .. } => Vec::new(),
    }
}

/// Whether `e` itself calls `ALLSELECTED`.
fn names_allselected(e: &Expr, depth: usize) -> bool {
    let d = depth.saturating_add(1);
    depth > MAX_DEPTH
        || matches!(e, Expr::Call { name, .. } if name.eq_ignore_ascii_case("ALLSELECTED"))
        || inside(e).into_iter().any(|x| names_allselected(x, d))
}

/// Whether `e` names the variable `name` (lower-cased).
pub(super) fn names_variable(e: &Expr, name: &str, depth: usize) -> bool {
    let d = depth.saturating_add(1);
    depth > MAX_DEPTH
        || matches!(e, Expr::Name { name: n, .. } if n.to_lowercase() == name)
        || inside(e).into_iter().any(|x| names_variable(x, name, d))
}

/// `e` with the variables `columns` written as their columns ([`Engine::row_vars`]).
fn with_columns(e: &Expr, columns: &[(String, Expr)], depth: usize) -> Option<Expr> {
    if depth > MAX_DEPTH {
        return None;
    }
    let d = depth.saturating_add(1);
    Some(match e {
        Expr::Name { name, .. } => match columns.iter().find(|(n, _)| *n == name.to_lowercase()) {
            Some((_, c)) => c.clone(),
            None => e.clone(),
        },
        Expr::Unary { op, operand, span } => Expr::Unary {
            op: op.clone(),
            operand: Box::new(with_columns(operand, columns, d)?),
            span: *span,
        },
        Expr::Binary { op, lhs, rhs, span } if !op.eq_ignore_ascii_case("IN") => Expr::Binary {
            op: op.clone(),
            lhs: Box::new(with_columns(lhs, columns, d)?),
            rhs: Box::new(with_columns(rhs, columns, d)?),
            span: *span,
        },
        Expr::Call {
            name,
            name_span,
            args,
            span,
        } if pure_function(&name.to_ascii_uppercase(), args.len()) => Expr::Call {
            name: name.clone(),
            name_span: *name_span,
            args: args
                .iter()
                .map(|a| match a {
                    None => Some(None),
                    Some(a) => with_columns(a, columns, d).map(Some),
                })
                .collect::<Option<_>>()?,
            span: *span,
        },
        e if columns.iter().any(|(n, _)| names_variable(e, n, d)) => return None,
        e => e.clone(),
    })
}

fn address(e: &Expr) -> usize {
    e as *const Expr as usize
}

/// What the rows iterated inside a part give values to.
#[derive(Debug, Default, Clone)]
pub(super) struct Bound {
    tables: Vec<TabId>,
    cols: Vec<ColId>,
    /// Columns the rows of the condition itself hold, whatever gives a value to them besides.
    own: Vec<ColId>,
    /// The columns whose filters a row of the condition replaces, when `ALLSELECTED` can be
    /// evaluated outside the rows.
    replaced: Option<Vec<ColId>>,
}

/// The rows a condition is evaluated in.
#[derive(Debug, Default)]
pub(super) struct Rows {
    /// Rows of a model table.
    table: Option<TabId>,
    /// Rows of values: the model columns they come from.
    cols: Vec<ColId>,
    /// The rows themselves, when known.
    tab: Option<Tab>,
}

impl Rows {
    pub(super) fn of(t: &Tab) -> Rows {
        match t {
            Tab::Rows { table, .. } => Rows {
                tab: Some(t.clone()),
                ..Rows::of_table(*table)
            },
            Tab::Tuples { cols, .. } => Rows {
                table: None,
                cols: cols.iter().filter_map(|c| c.lin).collect(),
                tab: Some(t.clone()),
            },
        }
    }

    pub(super) fn of_table(t: TabId) -> Rows {
        Rows {
            table: Some(t),
            cols: Vec::new(),
            tab: None,
        }
    }

    pub(super) fn of_column(c: ColId) -> Rows {
        Rows {
            table: None,
            cols: vec![c],
            tab: None,
        }
    }
}

impl Bound {
    fn and(&self, other: &Bound) -> Bound {
        let mut b = self.clone();
        b.tables.extend(&other.tables);
        b.cols.extend(&other.cols);
        b.own.extend(&other.own);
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
    /// `ISONORAFTER` (`on`) or `ISAFTER`: columns, the values they are placed beside, and whether
    /// each sorts from its last value down.
    After {
        keys: Vec<(ColId, &'e Expr, bool)>,
        on: bool,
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
            Cond::After { keys, .. } => {
                for (c, _, _) in keys {
                    if !out.contains(c) {
                        out.push(*c);
                    }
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
    /// What the outer row contexts of `s` give values to in the rows `rows`.
    fn outer(&self, s: &Scope, rows: &Rows) -> Bound {
        let mut b = Bound {
            own: rows.cols.clone(),
            replaced: rows.tab.as_ref().map(|_| match rows.table {
                Some(t) => self
                    .expanded_in(s.fc, t)
                    .iter()
                    .flat_map(|(x, _)| self.table_cols(*x))
                    .collect(),
                None => rows.cols.clone(),
            }),
            ..Bound::default()
        };
        let own_table = |t: TabId| rows.table == Some(t);
        for r in s.rc {
            match r {
                RowB::Row { table, .. } if !own_table(*table) => b.tables.push(*table),
                RowB::Row { .. } => {}
                RowB::Tuple { cols, .. } => {
                    let held = cols.iter().filter_map(|c| c.lin);
                    b.cols
                        .extend(held.filter(|c| self.col_table(*c).is_ok_and(|t| !own_table(t))));
                }
            }
        }
        b
    }

    /// The condition `pred` over the rows `rows` without the variables it defines, when none of
    /// them reads a row, and the variables in scope there; `None`: it defines none, one reads a
    /// row or is a table, or its evaluation fails (left to the evaluation row by row, which reports
    /// it when there is a row).
    pub(super) fn free_vars<'e>(
        &mut self,
        pred: &'e Expr,
        s: &Scope,
        rows: &Rows,
    ) -> Option<(Env, &'e Expr)> {
        if self.store.is_none() || !matches!(pred, Expr::Var { .. }) {
            return None;
        }
        let outer = self.outer(s, rows);
        let mut env = s.env.clone();
        let mut e = pred;
        while let Expr::Var { bindings, body, .. } = e {
            for b in bindings {
                if self.is_table_expr(&b.value, &env) || !self.reads_no_row(&b.value, &env, &outer, 0) {
                    return None;
                }
                let inner = Scope { env: &env, ..*s };
                let v = self
                    .for_rows(rows.tab.as_ref(), &b.value, &inner, |eng, inner| {
                        eng.scalar_bind(&b.value, inner)
                    })
                    .ok()?;
                env.push((b.name.to_lowercase(), v));
            }
            e = body;
        }
        Some((env, e))
    }

    /// Runs `f`, which evaluates the condition `pred` in the scope `s` for many of the rows `rows`,
    /// with the parts of `pred` that read no row evaluated once.
    pub(super) fn with_parts<R>(
        &mut self,
        pred: &Expr,
        s: &Scope,
        rows: &Rows,
        f: impl FnOnce(&mut Self) -> Result<R, Fail>,
    ) -> Result<R, Fail> {
        let mut parts = Vec::new();
        if self.store.is_some() {
            let outer = self.outer(s, rows);
            self.parts_of(pred, s.env, &outer, &mut parts, 0);
        }
        if parts.is_empty() {
            return f(self);
        }
        self.once.push(Parts {
            fc: s.fc,
            env: s.env,
            parts: parts.into_iter().map(|a| (a, Once::Waiting)).collect(),
            tab: rows.tab.clone(),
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
        // (asked in the rows, which `ALLSELECTED` goes back to: [`Engine::each_with`])
        let tab = self.once.get(level).and_then(|p| p.tab.clone());
        let tab = tab.filter(|_| s.rc.is_empty());
        let r = self.for_rows(tab.as_ref(), e, s, |eng, s| eng.scalar(e, s));
        if let Some(slot) = self.part_slot(level, i) {
            *slot = match &r {
                Ok(v) => Once::Known(v.clone()),
                Err(_) => Once::Waiting,
            };
        }
        r.map(Some)
    }

    /// The value of `e`, which reads no row ([`Engine::reads_no_row`]), evaluated once for all the rows of
    /// an expression.
    pub(super) fn once_for_all(&mut self, e: &Expr, s: &Scope) -> Result<V, Fail> {
        if !matches!(
            e,
            Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. }
        ) {
            hit(0);
        }
        self.value_once(e, s)
    }

    /// Runs `f`, which evaluates `e` once for the rows `tab` of a condition: `ALLSELECTED` in it
    /// restores what they do ([`Engine::each_with`]).
    fn for_rows<R>(
        &mut self,
        tab: Option<&Tab>,
        e: &Expr,
        s: &Scope,
        f: impl FnOnce(&mut Self, &Scope) -> Result<R, Fail>,
    ) -> Result<R, Fail> {
        let Some(tab) = tab.filter(|_| self.shadow && names_allselected(e, 0)) else {
            return f(self, s);
        };
        let fc = s.fc.going_back_to(self.shadow_of(s.fc, tab)?);
        f(self, &Scope { fc: &fc, ..*s })
    }

    /// The parts of the running condition, told in `from`, are those met in `to`, the same filters; whether there are some.
    pub(super) fn parts_under(&mut self, from: &FCtx, to: &FCtx) -> bool {
        let running = self.once.last_mut().filter(|p| std::ptr::eq(p.fc, from));
        running.map(|p| p.fc = std::ptr::from_ref(to)).is_some()
    }

    /// Whether `CALCULATE(given…)` has one value for the rows of the condition: its filter
    /// arguments (`ALL`, `ALLSELECTED`, `REMOVEFILTERS`) remove every filter a row makes.
    fn frees_rows(&mut self, given: &[&Expr], bound: &Bound) -> bool {
        let ([x, filters @ ..], Some(replaced)) = (given, &bound.replaced) else {
            return false;
        };
        let mut removed: Vec<ColId> = Vec::new();
        let mut all = false;
        for f in filters {
            let Expr::Call { name, args, .. } = f else {
                return false;
            };
            if !["ALL", "ALLSELECTED", "REMOVEFILTERS"]
                .iter()
                .any(|m| name.eq_ignore_ascii_case(m))
            {
                return false;
            }
            all |= args.iter().all(Option::is_none);
            for a in args.iter().flatten() {
                match a {
                    Expr::Name { name, .. } => match self.table_id(name) {
                        Some(t) => removed.extend(self.expanded_cols(t)),
                        None => return false,
                    },
                    a => match self.col_ref(a) {
                        Some(c) => removed.push(c),
                        None => return false,
                    },
                }
            }
        }
        (all || !replaced.is_empty() && replaced.iter().all(|c| removed.contains(c))) && self.pure_exprs(&[x])
    }

    /// The condition `pred` over the rows `rows` with the variables that are a column of the row written as that
    /// column, beside others that read no row: `VAR d = 'Date'[Date] VAR m = MAX('Date'[Date])
    /// RETURN d <= m`. `None`: it has no such variable, or one is used elsewhere than under
    /// operators and pure functions, where a column would not be the row's.
    pub(super) fn row_vars(&mut self, pred: &Expr, rows: &Tab) -> Result<Option<Expr>, Fail> {
        let Expr::Var { bindings, body, span } = pred else {
            return Ok(None);
        };
        if self.store.is_none() {
            return Ok(None);
        }
        let mut columns: Vec<(String, Expr)> = Vec::new();
        let mut kept = Vec::new();
        let mut names: Vec<String> = Vec::new();
        for b in bindings {
            let name = b.name.to_lowercase();
            if names.contains(&name) {
                return Ok(None);
            }
            if let Some(c) = self.col_ref(&b.value) {
                // (a column the rows do not hold is another row's, or an error)
                let held = match rows {
                    Tab::Rows { table, .. } => self.col_table(c)? == *table,
                    Tab::Tuples { cols, .. } => cols.iter().any(|x| x.lin == Some(c)),
                };
                if !held {
                    return Ok(None);
                }
                // (a text beside a constant is compared as its column stores it)
                let d = self.col(c)?;
                if d.values.texts() {
                    return Ok(None);
                }
                columns.push((name.clone(), b.value.clone()));
            } else {
                if columns.iter().any(|(n, _)| names_variable(&b.value, n, 0)) {
                    return Ok(None);
                }
                kept.push(b.clone());
            }
            names.push(name);
        }
        if columns.is_empty() {
            return Ok(None);
        }
        let Some(body) = with_columns(body, &columns, 0) else {
            return Ok(None);
        };
        Ok(Some(if kept.is_empty() {
            body
        } else {
            Expr::Var {
                bindings: kept,
                body: Box::new(body),
                span: *span,
            }
        }))
    }

    fn part_slot(&mut self, level: usize, i: usize) -> Option<&mut Once> {
        self.once.get_mut(level)?.parts.get_mut(i).map(|(_, slot)| slot)
    }

    /// The addresses of the largest parts of `e` that read no row.
    fn parts_of(&mut self, e: &Expr, env: &Env, outer: &Bound, out: &mut Vec<usize>, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        let d = depth.saturating_add(1);
        if self.reads_no_row(e, env, outer, d) {
            // (a literal or a variable is its value already)
            if matches!(
                e,
                Expr::Unary { .. }
                    | Expr::Binary { .. }
                    | Expr::Chain { .. }
                    | Expr::Call { .. }
                    | Expr::Column { .. }
            ) {
                out.push(address(e));
            }
            return;
        }
        match e {
            Expr::Unary { operand, .. } => self.parts_of(operand, env, outer, out, d),
            Expr::Binary { op, lhs, rhs, .. } => {
                self.parts_of(lhs, env, outer, out, d);
                if !op.eq_ignore_ascii_case("IN") {
                    self.parts_of(rhs, env, outer, out, d);
                }
            }
            Expr::Chain { ops, operands, .. } => {
                // (an `IN`'s right side is a table)
                let table = |i: usize| {
                    i.checked_sub(1)
                        .and_then(|i| ops.get(i))
                        .is_some_and(|op| *op == "IN")
                };
                for (i, o) in operands.iter().enumerate() {
                    if !table(i) {
                        self.parts_of(o, env, outer, out, d);
                    }
                }
            }
            Expr::Call { name, args, .. } if pure_function(&name.to_ascii_uppercase(), args.len()) => {
                for a in args.iter().flatten() {
                    self.parts_of(a, env, outer, out, d);
                }
            }
            _ => {}
        }
    }

    /// Whether the value of `e` depends only on the filter context and the variables: literals,
    /// scalar variables, operators and pure functions of such values, aggregations of model
    /// columns, and iterators over tables that depend on nothing else ([`Engine::rows_bound`]),
    /// whose rows give values to `bound`.
    pub(super) fn reads_no_row(&mut self, e: &Expr, env: &Env, bound: &Bound, depth: usize) -> bool {
        if depth > MAX_DEPTH {
            return false;
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => true,
            Expr::Name { name, .. } => {
                let lower = name.to_lowercase();
                matches!(
                    env.iter().rev().find(|(n, _)| *n == lower),
                    Some((_, Bind::S(_) | Bind::C(_) | Bind::D(_)))
                )
            }
            Expr::Column { .. } => self.col_ref(e).is_some_and(|c| {
                let given =
                    bound.cols.contains(&c) || self.col_table(c).is_ok_and(|t| bound.tables.contains(&t));
                given && !bound.own.contains(&c)
            }),
            Expr::Unary { operand, .. } => self.reads_no_row(operand, env, bound, d),
            Expr::Binary { op, lhs, rhs, .. } => {
                !op.eq_ignore_ascii_case("IN")
                    && self.reads_no_row(lhs, env, bound, d)
                    && self.reads_no_row(rhs, env, bound, d)
            }
            Expr::Chain { ops, operands, .. } => {
                !ops.contains(&"IN") && operands.iter().all(|o| self.reads_no_row(o, env, bound, d))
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
                    ("CALCULATE", _) => self.frees_rows(&given, bound),
                    _ => {
                        pure_function(&up, args.len())
                            && args.iter().enumerate().all(|(i, a)| {
                                a.as_ref().is_none_or(|a| {
                                    word_argument(&up, i) || self.reads_no_row(a, env, bound, d)
                                })
                            })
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
                        ..Bound::default()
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
                        cols: vec![self.col_ref(c)?],
                        ..Bound::default()
                    }),
                    ("ALL" | "ALLNOBLANKROW", [_, ..]) => Some(Bound {
                        cols: given.iter().map(|c| self.col_ref(c)).collect::<Option<_>>()?,
                        ..Bound::default()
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
        if combos.saturating_mul(MANY_ROWS.get()) < rows.len() {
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
        if let Expr::Call { name, args, .. } = e {
            return self.after(name, args, t, s);
        }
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

    /// `ISAFTER` or `ISONORAFTER` of columns of `t` beside values that read no row.
    fn after<'e>(
        &mut self,
        name: &str,
        args: &'e [Option<Expr>],
        t: TabId,
        s: &Scope,
    ) -> Result<Option<Cond<'e>>, Fail> {
        let up = name.to_ascii_uppercase();
        if !super::outer::handles_order(&up) {
            return Ok(None);
        }
        // (a call the evaluator refuses is left to it)
        let Ok(pairs) = super::outer::pairs(&up, args) else {
            return Ok(None);
        };
        let mut keys = Vec::with_capacity(pairs.len());
        for (a, value, descending) in pairs {
            let Some(col) = self.own_column(a, t) else {
                return Ok(None);
            };
            let mut deps = Vec::new();
            if !self.row_deps(s.fc, value, t, s.env, &mut deps, 0)? || !deps.is_empty() {
                return Ok(None);
            }
            keys.push((col, value, descending));
        }
        Ok(Some(Cond::After {
            keys,
            on: up == "ISONORAFTER",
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
            Cond::After { keys, on } => {
                if of.is_some_and(|m| !m.contains(&true)) {
                    return Ok(Some(vec![false; n]));
                }
                // where each value of a column sorts beside the one it is compared with
                let mut placed = Vec::with_capacity(keys.len());
                for (col, value, descending) in keys {
                    let Ok(v) = self.scalar(value, s) else {
                        return Ok(None);
                    };
                    let d = self.col(*col)?;
                    let lang = self.lang;
                    let of = |x: Cow<'_, CellValue>| {
                        let o = super::outer::sorted(lang, &V::of_cell(&x), &v).ok()?;
                        Some(if *descending { o.reverse() } else { o })
                    };
                    let Some(orders) = d.values.cells().map(of).collect::<Option<Vec<Ordering>>>() else {
                        return Ok(None);
                    };
                    placed.push((d, orders));
                }
                self.tick(n.saturating_mul(keys.len()))?;
                Ok(select(n, |i| {
                    among(i)
                        && rows.get(i).is_some_and(|r| {
                            let decided = placed
                                .iter()
                                .map(|(d, orders)| {
                                    let code = d.codes.get(*r as usize).unwrap_or(0);
                                    orders.get(code as usize).copied().unwrap_or(Ordering::Equal)
                                })
                                .find(|o| o.is_ne());
                            decided.map_or(*on, |o| o == Ordering::Greater)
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
        let of = |code: &u32| V::of_code(&d.values, *code);
        if stored && matches!(v, V::Text(_)) && matches!(op, Cmp::Eq | Cmp::StrictEq | Cmp::Ne) {
            let keys = self.text_keys();
            return Ok(d
                .values
                .cells()
                .map(|x| match V::of_cell(&x) {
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
                .cells()
                .map(|x| cmp(self.lang, op, &V::of_cell(&x), v).ok())
                .collect());
        }
        // NaN is in no order
        if not_a_number(v)
            || d.values
                .cells()
                .any(|x| matches!(x.as_ref(), CellValue::Real(x) | CellValue::DateTime(x) if x.is_nan()))
        {
            return Ok(None);
        }
        let ranks = self.rank_table(&d);
        let blanks = ranks.1.partition_point(|code| d.values.is_blank(*code as usize));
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
                V::Num(_) | V::Whole(_) | V::Cur(_) | V::Large(_) | V::Date(_) => 1,
                V::Text(_) => 2,
                V::Bool(_) => 3,
            };
            if kind(&first) != kind(&last) || compare_vals(self.lang, &first, v).is_err() {
                return Ok(None);
            }
            let lang = self.lang;
            let order = |code: &u32| {
                compare_vals(lang, &of(code), v)
                    .ok()
                    .flatten()
                    .unwrap_or(Ordering::Equal)
            };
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
    let tasks = n.div_ceil(CHUNK.get());
    let chunk = |k: usize| -> Vec<bool> {
        let lo = k.saturating_mul(CHUNK.get());
        (lo..lo.saturating_add(CHUNK.get()).min(n)).map(&keep).collect()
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
