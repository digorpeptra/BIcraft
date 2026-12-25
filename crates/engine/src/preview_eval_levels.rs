//! What a reader sees of a `SUMMARIZE` with `ROLLUP` ([`super::Levels`]).
//!
//! The engine (Desktop 2.160, `tests/dax_leftovers`, `rlc-` entries) builds the rows of such a
//! table with only the columns its reader uses: rows that agree on those columns and on their
//! subtotal level are one row. `COUNTROWS` reads no column, so it counts the levels present
//! (`ROLLUP(Sales[Region], Sales[Product])`: detail, region subtotals and the grand total, 3);
//! `SUMX(…, 1)`, `COUNTX(…, 1)` and `CONCATENATEX(…, "a")` do the same; `SELECTCOLUMNS(…,
//! "r", Sales[Region])` keeps one row per region and level. `FILTER` and `ADDCOLUMNS` add the
//! columns their expressions read. A query's output, `DISTINCT`, `EXCEPT` and the other table
//! functions read every column and keep every row.
//!
//! A context transition on its rows (a measure or `CALCULATE` in `SUMX`, `ADDCOLUMNS`, `FILTER`
//! ...) is an error, as in the engine.
//!
//! A table whose own expressions read more than its group-by columns (a measure over the data,
//! an aggregation, the filter context: `SELECTEDVALUE`, `VALUES`, `HASONEVALUE`, a random
//! value) is read whole. Expressions that read no row: constants, `ISSUBTOTAL`, `ISFILTERED`,
//! `ISINSCOPE`, `ISCROSSFILTERED`, `CALCULATE` of such an expression under column predicates or
//! `ALL`, `COUNTROWS(ALL(…))` and measures made of them.

use std::collections::HashSet;
use std::sync::Arc;

use bicraft_dax::ast::Expr;

use super::super::Fail;
use super::tables::stored_row_key;
use super::{Engine, Levels, TCol, Tab, V, dax_error};

/// Measures followed when deciding what an expression reads.
const MAX_DEPTH: usize = 8;

/// Scalar functions whose value depends only on their arguments.
const PURE: &[&str] = &[
    "ABS",
    "AND",
    "BLANK",
    "COALESCE",
    "CONCATENATE",
    "CURRENCY",
    "DATE",
    "DATEDIFF",
    "DAY",
    "DIVIDE",
    "EDATE",
    "EOMONTH",
    "EXACT",
    "FALSE",
    "FIND",
    "FIXED",
    "FORMAT",
    "HOUR",
    "IF",
    "IF.EAGER",
    "IFERROR",
    "INT",
    "ISBLANK",
    "ISERROR",
    "ISEVEN",
    "ISLOGICAL",
    "ISNONTEXT",
    "ISNUMBER",
    "ISODD",
    "ISTEXT",
    "LEFT",
    "LEN",
    "LOWER",
    "MID",
    "MINUTE",
    "MOD",
    "MONTH",
    "NOT",
    "NOW",
    "OR",
    "POWER",
    "REPLACE",
    "REPT",
    "RIGHT",
    "ROUND",
    "ROUNDDOWN",
    "ROUNDUP",
    "SEARCH",
    "SECOND",
    "SIGN",
    "SQRT",
    "SUBSTITUTE",
    "SWITCH",
    "TIME",
    "TODAY",
    "TRIM",
    "TRUE",
    "TRUNC",
    "UNICHAR",
    "UNICODE",
    "UPPER",
    "UTCNOW",
    "UTCTODAY",
    "VALUE",
    "WEEKDAY",
    "WEEKNUM",
    "YEAR",
];

/// Functions whose value is the same on every row of a subtotal level.
const LEVEL_ONLY: &[&str] = &["ISSUBTOTAL", "ISFILTERED", "ISINSCOPE", "ISCROSSFILTERED"];

/// Table functions that remove filters.
const ALL_FNS: &[&str] = &["ALL", "ALLNOBLANKROW", "REMOVEFILTERS"];

impl Engine<'_, '_> {
    /// The columns of `cols` that `e` reads in a row context, added to `read`; `false` when it
    /// reads anything else (the filter context, the data, an unknown function).
    pub(super) fn level_reads(
        &mut self,
        e: &Expr,
        cols: &[TCol],
        read: &mut Vec<bool>,
        depth: usize,
    ) -> bool {
        if depth > MAX_DEPTH {
            return false;
        }
        match e {
            Expr::Number { .. }
            | Expr::Str { .. }
            | Expr::Date { .. }
            | Expr::Bool { .. }
            | Expr::Name { .. } => true,
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => {
                let at = match table {
                    Some(t) => self
                        .col_id(t, name)
                        .and_then(|c| cols.iter().position(|x| x.lin == Some(c))),
                    None => cols
                        .iter()
                        .position(|x| self.tcol_name(x).eq_ignore_ascii_case(name)),
                };
                if let Some(at) = at {
                    if let Some(r) = read.get_mut(at) {
                        *r = true;
                    }
                    return true;
                }
                // a measure: what its expression reads (its column references are not this
                // table's rows)
                match self
                    .measure_def(table.as_deref(), name)
                    .and_then(|m| m.expr.clone())
                {
                    Some(x) => self.level_reads(&x, &[], &mut Vec::new(), depth.saturating_add(1)),
                    None => false,
                }
            }
            Expr::Column { .. } => false,
            Expr::Unary { operand, .. } => self.level_reads(operand, cols, read, depth),
            Expr::Binary { lhs, rhs, .. } => {
                self.level_reads(lhs, cols, read, depth) && self.level_reads(rhs, cols, read, depth)
            }
            Expr::Var { bindings, body, .. } => {
                bindings
                    .iter()
                    .all(|b| self.level_reads(&b.value, cols, read, depth))
                    && self.level_reads(body, cols, read, depth)
            }
            Expr::TableCtor { rows: items, .. }
            | Expr::Tuple { items, .. }
            | Expr::Chain { operands: items, .. } => {
                items.iter().all(|x| self.level_reads(x, cols, read, depth))
            }
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                if LEVEL_ONLY.contains(&up.as_str()) {
                    return true;
                }
                if PURE.contains(&up.as_str()) {
                    return args
                        .iter()
                        .flatten()
                        .all(|x| self.level_reads(x, cols, read, depth));
                }
                match up.as_str() {
                    "COUNTROWS" => matches!(args.first(), Some(Some(Expr::Call { name, .. }))
                        if ALL_FNS.iter().any(|f| name.eq_ignore_ascii_case(f))),
                    // a one-row table of the values (GENERATE's second table)
                    "ROW" => args
                        .iter()
                        .skip(1)
                        .step_by(2)
                        .flatten()
                        .all(|x| self.level_reads(x, cols, read, depth)),
                    // the searched values; the columns name the lookup, not this row
                    "LOOKUPVALUE" => args
                        .iter()
                        .skip(2)
                        .step_by(2)
                        .flatten()
                        .all(|x| self.level_reads(x, cols, read, depth)),
                    "CALCULATE" => {
                        let filters: Vec<&Expr> = args.iter().skip(1).flatten().collect();
                        if !filters.iter().all(|f| constant_filter(f)) {
                            return false;
                        }
                        match args.first() {
                            // the rows of a table whose filters CALCULATE removes
                            Some(Some(Expr::Call { name, args: ca, .. }))
                                if name.eq_ignore_ascii_case("COUNTROWS")
                                    && matches!(ca.first(), Some(Some(Expr::Name { name: t, .. }))
                                        if filters.iter().any(|f| clears(f, t))) =>
                            {
                                true
                            }
                            Some(Some(b)) => self.level_reads(b, cols, read, depth),
                            _ => false,
                        }
                    }
                    _ => false,
                }
            }
        }
    }

    /// The rows of `t` a reader of the columns `extra` (positions) sees: for a table with
    /// [`Levels`], one row per value of the columns read and level; else `t`.
    pub(super) fn level_view(&mut self, t: Tab, extra: &[bool]) -> Result<Tab, Fail> {
        let Tab::Tuples {
            cols,
            rows,
            levels: Some(lv),
        } = &t
        else {
            return Ok(t);
        };
        if lv.whole {
            return Ok(without_levels(t));
        }
        self.tick(rows.len())?;
        let keys = self.text_keys();
        let mut seen = HashSet::new();
        let mut kept = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            let key: Vec<V> = row
                .iter()
                .enumerate()
                .filter(|(c, _)| {
                    lv.read.get(*c).copied().unwrap_or(true) || extra.get(*c).copied().unwrap_or(false)
                })
                .map(|(_, v)| v.clone())
                .collect();
            if seen.insert((lv.at.get(i).copied(), stored_row_key(&key, &keys))) {
                kept.push(row.clone());
            }
        }
        Ok(Tab::Tuples {
            cols: Arc::clone(cols),
            rows: kept.into(),
            levels: None,
        })
    }

    /// [`Engine::level_view`] for a reader evaluating `exprs` on each row: every row when they
    /// read more than the table's columns; an error when they turn a row into a filter.
    pub(super) fn level_view_of(&mut self, t: Tab, exprs: &[&Expr]) -> Result<Tab, Fail> {
        let Tab::Tuples {
            cols,
            levels: Some(_),
            ..
        } = &t
        else {
            return Ok(t);
        };
        let cols = Arc::clone(cols);
        self.no_transition(exprs, &cols)?;
        let mut read = vec![false; cols.len()];
        if exprs.iter().all(|e| self.level_reads(e, &cols, &mut read, 0)) {
            self.level_view(t, &read)
        } else {
            Ok(without_levels(t))
        }
    }

    /// `t` after an operation that keeps its rows in order (`picked`: the positions kept) and
    /// may add columns (`added`), whose expressions `exprs` read: keeps the [`Levels`] of `src`
    /// with the columns they read, or none when they read more.
    pub(super) fn keep_levels(
        &mut self,
        src: &Tab,
        out: Tab,
        picked: Option<&[usize]>,
        exprs: &[&Expr],
    ) -> Result<Tab, Fail> {
        let Tab::Tuples {
            cols,
            levels: Some(lv),
            ..
        } = src
        else {
            return Ok(out);
        };
        let cols = Arc::clone(cols);
        self.no_transition(exprs, &cols)?;
        let mut read = lv.read.clone();
        let whole = lv.whole || !exprs.iter().all(|e| self.level_reads(e, &cols, &mut read, 0));
        let at: Vec<u64> = match picked {
            Some(p) => p.iter().filter_map(|i| lv.at.get(*i).copied()).collect(),
            None => lv.at.clone(),
        };
        Ok(match out {
            Tab::Tuples { cols: oc, rows, .. } if rows.len() == at.len() => {
                // added columns are computed from the columns read: not read themselves
                read.resize(oc.len(), false);
                Tab::Tuples {
                    cols: oc,
                    rows,
                    levels: Some(Arc::new(Levels { at, read, whole })),
                }
            }
            other => other,
        })
    }

    /// The engine refuses a context transition on the rows of a table with subtotals (Desktop
    /// 2.160: a measure or `CALCULATE` evaluated for each row): an error.
    fn no_transition(&mut self, exprs: &[&Expr], cols: &[TCol]) -> Result<(), Fail> {
        if exprs.iter().any(|e| self.transitions(e, cols)) {
            return dax_error(
                "a table with subtotals cannot be used as a filter (a measure or CALCULATE on its rows)",
            );
        }
        Ok(())
    }

    /// Whether `e` refers to a measure or calls `CALCULATE`/`CALCULATETABLE`.
    fn transitions(&mut self, e: &Expr, cols: &[TCol]) -> bool {
        match e {
            Expr::Column { table, name, .. } => {
                let own = match table {
                    Some(t) => self
                        .col_id(t, name)
                        .is_some_and(|c| cols.iter().any(|x| x.lin == Some(c))),
                    None => cols.iter().any(|x| self.tcol_name(x).eq_ignore_ascii_case(name)),
                };
                !own && self.measure_def(table.as_deref(), name).is_some()
            }
            Expr::Call { name, args, .. } => {
                name.eq_ignore_ascii_case("CALCULATE")
                    || name.eq_ignore_ascii_case("CALCULATETABLE")
                    || args.iter().flatten().any(|x| self.transitions(x, cols))
            }
            Expr::Unary { operand, .. } => self.transitions(operand, cols),
            Expr::Binary { lhs, rhs, .. } => self.transitions(lhs, cols) || self.transitions(rhs, cols),
            Expr::Var { bindings, body, .. } => {
                bindings.iter().any(|b| self.transitions(&b.value, cols)) || self.transitions(body, cols)
            }
            Expr::TableCtor { rows: items, .. }
            | Expr::Tuple { items, .. }
            | Expr::Chain { operands: items, .. } => items.iter().any(|x| self.transitions(x, cols)),
            Expr::Number { .. }
            | Expr::Str { .. }
            | Expr::Date { .. }
            | Expr::Bool { .. }
            | Expr::Name { .. } => false,
        }
    }
}

/// Whether the filter `f` removes the filters of table `t` (`ALL(t)`, `REMOVEFILTERS(t)`, or
/// either without argument).
fn clears(f: &Expr, t: &str) -> bool {
    match f {
        Expr::Call { name, args, .. } if ALL_FNS.iter().any(|x| name.eq_ignore_ascii_case(x)) => {
            match args.first() {
                None | Some(None) => true,
                Some(Some(Expr::Name { name, .. })) => name.eq_ignore_ascii_case(t),
                _ => false,
            }
        }
        _ => false,
    }
}

/// The level ids of `t`'s rows, the columns read and whether every row is read: its
/// [`Levels`], else one id per row (rows of a table without subtotals are never merged).
pub(super) fn ids_of(t: &Tab) -> (Vec<u64>, Vec<bool>, bool, bool) {
    match t {
        Tab::Tuples {
            cols,
            levels: Some(lv),
            ..
        } => {
            let mut read = lv.read.clone();
            read.resize(cols.len(), false);
            (lv.at.clone(), read, lv.whole, true)
        }
        other => ((0..other.len() as u64).collect(), Vec::new(), false, false),
    }
}

/// [`Levels`] for rows identified by tuples of ids (a row of a cross join: one id per table):
/// equal tuples get the same id.
pub(super) fn composed(keys: &[Vec<u64>], read: Vec<bool>, whole: bool) -> Arc<Levels> {
    let mut index: std::collections::HashMap<&[u64], u64> = std::collections::HashMap::new();
    let mut at = Vec::with_capacity(keys.len());
    for k in keys {
        let next = index.len() as u64;
        at.push(*index.entry(k.as_slice()).or_insert(next));
    }
    Arc::new(Levels { at, read, whole })
}

/// `t` without its [`Levels`].
fn without_levels(t: Tab) -> Tab {
    match t {
        Tab::Tuples { cols, rows, .. } => Tab::Tuples {
            cols,
            rows,
            levels: None,
        },
        other => other,
    }
}

/// A `CALCULATE` filter that does not depend on the row: a comparison of a column with a
/// constant, or `ALL`/`REMOVEFILTERS`/`ALLNOBLANKROW`.
fn constant_filter(e: &Expr) -> bool {
    let constant = |x: &Expr| {
        matches!(
            x,
            Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. }
        )
    };
    match e {
        Expr::Binary { lhs, rhs, .. } => {
            (matches!(**lhs, Expr::Column { .. }) && constant(rhs))
                || (constant(lhs) && matches!(**rhs, Expr::Column { .. }))
        }
        Expr::Call { name, .. } => ALL_FNS.iter().any(|f| name.eq_ignore_ascii_case(f)),
        _ => false,
    }
}
