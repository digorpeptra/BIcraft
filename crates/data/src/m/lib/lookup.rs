//! Rows found by the value of a column, where a row function looks another table up (G1044;
//! docs/formats/data-sources.md, *Steps by blocks*).
//!
//! Role: find table row (fast-path)
//!
//! `Rates{[Code = [Code]]}` and `Table.SelectRows(Rates, each [Code] = r[Code])` compared every row of
//! `Rates` for each row of the step. A column asked so again and again has an index of its values
//! ([`KeyIndex`]), made once and shared by the threads and the tables that hold the column. The rows it
//! gives are only where to look: the evaluator compares them as it would have.

use std::borrow::Cow;

use super::columns::{Dict, Groups, Seed, grouped};
use crate::m::ast::{BinOp, Expr};
use crate::m::cols::{Cell, Cells, Rows, View};
use crate::m::eval::blocks::library;
use crate::m::eval::carried::reads_nothing_else;
use crate::m::eval::{Env, Interp};
use crate::m::value::{Flow, Func, Res, Table, Value};

/// Fewest rows of a table held as values worth making columns for.
const FEW: usize = if cfg!(test) { 3 } else { 32 };
/// How many times a column is gone through before its index is made.
const SCANS: u32 = if cfg!(test) { 1 } else { 2 };
/// What an index takes for a row, at most: its group's hash, first row and slots, and two places.
const INDEXED: usize = 56;

/// The rows of a column by value, as `=` compares them.
pub(crate) struct KeyIndex {
    by: Seed,
    values: Dict,
    rows: Groups,
}

impl std::fmt::Debug for KeyIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyIndex").finish_non_exhaustive()
    }
}

impl KeyIndex {
    /// The index of the `rows` rows of `v`, none of them odd. On this thread alone: the others may be
    /// waiting for it.
    pub fn of(v: View<'_>, rows: usize) -> Self {
        let by = Seed::new();
        let cell = |row: usize| v.cell(row).unwrap_or(Cell::Null);
        let hashes: Vec<u64> = (0..rows).map(|row| by.cell(&cell(row))).collect();
        // not-a-numbers, equal to nothing, are a group too, which no key finds
        let same = |a: &Cell<'_>, b: &Cell<'_>| a.equals(b) || (a.is_nan() && b.is_nan());
        let (values, rows) = grouped(&hashes, |a, b| same(&cell(a), &cell(b)));
        Self { by, values, rows }
    }

    /// The bytes it takes.
    pub fn bytes(&self) -> usize {
        self.values.bytes().saturating_add(self.rows.bytes())
    }

    /// The rows of `v`, the column it was made of, whose value is `key`.
    pub fn rows(&self, v: View<'_>, key: &Cell<'_>) -> &[u32] {
        let same = |row: usize| v.cell(row).is_some_and(|c| c.equals(key));
        match self.values.find(self.by.cell(key), same) {
            Ok(g) => self.rows.rows(g as usize),
            Err(_) => &[],
        }
    }
}

impl Interp {
    /// The rows of `t` whose column `c` is equal to `key`, in their order; `None`: the evaluator goes
    /// through every row, here as in the reference ([`crate::SourceOptions::by_rows`]).
    pub(crate) fn rows_equal<'t>(&self, t: &'t Table, c: usize, key: &Value) -> Res<Option<Cow<'t, [u32]>>> {
        if !self.looks_up() || t.rows.is_empty() {
            return Ok(None);
        }
        let Some(cells) = column(&t.rows, t.columns.len(), c) else {
            return Ok(None);
        };
        let Some(key) = Cell::of(key).filter(|_| cells.odd().is_empty()) else {
            return Ok(None);
        };
        let flat = cells.flat();
        if flat.asked() < SCANS {
            let v = cells.view();
            let hits = (0..cells.len()).filter(|&row| v.cell(row).is_some_and(|c| c.equals(&key)));
            return Ok(Some(Cow::Owned(hits.map(|row| row as u32).collect())));
        }
        if !flat.is_indexed() {
            self.check_room(cells.len().saturating_mul(INDEXED))?;
        }
        Ok(Some(Cow::Borrowed(flat.index().rows(cells.view(), &key))))
    }

    /// The rows of `t` that `Table.SelectRows(t, f)` may keep, when `f` first asks that a column be equal
    /// to a value that is the same for every row, and whether it asks nothing else; `None`: any row.
    pub(super) fn rows_to_try(&mut self, t: &Table, f: &Value) -> Res<Option<(Vec<usize>, bool)>> {
        if !self.looks_up() || t.rows.is_empty() {
            return Ok(None);
        }
        let Value::Function(func) = f else { return Ok(None) };
        let Func::Closure { params, body, env } = &**func else {
            return Ok(None);
        };
        let [p] = params.as_slice() else { return Ok(None) };
        let Some((name, of)) = equality(body, &p.name).filter(|_| p.ty.is_none()) else {
            return Ok(None);
        };
        let Some(c) = t.index(name).filter(|_| self.reads_only_names(of, &p.name, env)) else {
            return Ok(None);
        };
        // a column of tables, or with an error, is the evaluator's
        if column(&t.rows, t.columns.len(), c).is_none_or(|c| !c.odd().is_empty()) {
            return Ok(None);
        }
        let key = match self.eval(of, env) {
            Ok(v) => v,
            // raised again by the first row
            Err(Flow::Err(_)) => return Ok(None),
            Err(e) => return Err(e),
        };
        let hits = self.rows_equal(t, c, &key)?;
        let whole = matches!(&**body, Expr::Binary(BinOp::Eq, ..));
        Ok(hits.map(|h| (h.iter().map(|&row| row as usize).collect(), whole)))
    }

    /// Whether `e` is made of names other than `param`, their fields, literals, operators and library
    /// functions of these: evaluated once or for every row, it is the same.
    fn reads_only_names(&self, e: &Expr, param: &str, env: &Env) -> bool {
        let of = |x: &Expr| self.reads_only_names(x, param, env);
        match e {
            Expr::Const(_) => true,
            Expr::Ident(n) => **n != *param && !n.starts_with('#'),
            Expr::Field(x, ..) | Expr::Unary(_, x) => of(x),
            Expr::Binary(_, a, b) | Expr::Item(a, b, _) => of(a) && of(b),
            Expr::Call(f, args) => {
                let Expr::Ident(name) = &**f else { return false };
                **name != *param
                    && library(self, env, name).is_some_and(|b| reads_nothing_else(b.name))
                    && args.iter().all(of)
            }
            _ => false,
        }
    }
}

/// Column `c` of `rows` as cells it keeps, so that what is made for them is found again.
fn column(rows: &Rows, width: usize, c: usize) -> Option<&Cells> {
    if rows.held_cols().is_none() && rows.len() < FEW {
        return None;
    }
    rows.cols(width)?.get(c)?.kept_cells()
}

/// The field of `param` and the other side of the equality `e` is, or begins with (`… and …`).
fn equality<'e>(mut e: &'e Expr, param: &str) -> Option<(&'e str, &'e Expr)> {
    while let Expr::Binary(BinOp::And, first, _) = e {
        e = first;
    }
    let Expr::Binary(BinOp::Eq, a, b) = e else {
        return None;
    };
    let field = |x: &'e Expr| match x {
        Expr::Field(of, name, _) if matches!(&**of, Expr::Ident(n) if **n == *param) => Some(&**name),
        _ => None,
    };
    match (field(a), field(b)) {
        (Some(name), None) => Some((name, b)),
        (None, Some(name)) => Some((name, a)),
        _ => None,
    }
}
