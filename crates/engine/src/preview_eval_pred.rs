//! Row predicates over a one-column table of values, evaluated without the formula engine's
//! per-row machinery (`docs/storage-engine.md`, "Filters over a big dimension").
//!
//! A slicer or a `CALCULATE` filter on a column with millions of distinct values (a customer
//! key, a date-time) is a `FILTER` over the column's values: `CALCULATE([CA], Client[ClientKey]
//! <= n)` is `FILTER(ALL(Client[ClientKey]), Client[ClientKey] <= n)`, Desktop's between slicer
//! `FILTER(KEEPFILTERS(VALUES(Client[ClientKey])), AND(… >= a, … <= b))`, and "customers over a
//! threshold" `FILTER(VALUES(Client[ClientKey]), [CA] > x)`. The reference evaluates the
//! predicate once per value through a row context (and a context transition per value for a
//! measure). When the predicate is made only of the pieces below, it is compiled here into a
//! small tree evaluated per value with the evaluator's own comparison and truth functions
//! (`compare_vals`, `strictly_equal`, `truth`): the same answer by construction.
//!
//! - **Compiled**: the column itself; a measure that is one aggregation, computed for every value
//!   at once by one grouped scan ([`Engine::each_direct`], what the reference's context
//!   transition gives each row); constants (an expression that reads no column and is pure,
//!   [`Engine::row_deps`], evaluated once); values that read no row, such as `MAX(Date[Date])`
//!   (`preview_eval_once.rs`, evaluated when a row first reaches them); `=`, `==`, `<>`, `<`,
//!   `<=`, `>`, `>=`; `&&`, `||`
//!   (short-circuit, as the evaluator); `AND`, `OR`, `NOT`; `x IN { constants }`; `ISAFTER` and
//!   `ISONORAFTER`; `ISBLANK`; the functions of a text of [`TextOf`] (`CONTAINSSTRING`, `SEARCH`,
//!   `LEFT`…) with constants beside the text. The column
//!   against a text constant (`=`, `==`, `<>`, `IN`) matches texts as the column stores them,
//!   as the evaluator does ([`super::same_value`]); against a value computed from data, also held
//!   by a variable, by `=` ([`reads_data`]).
//! - **Not compiled** (the reference runs): another column, any other measure, an aggregation,
//!   anything else; and any evaluation error, so that the reference reports it (or not, when it
//!   stops earlier) exactly as before.

use std::borrow::Cow;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering as Atomic};
use std::sync::{Arc, OnceLock};

use bicraft_dax::ast::Expr;
use bicraft_locale::collation::TextOrder;
use bicraft_vertipaq::CellValue;

use bicraft_vertipaq::system::TextStorage;

use super::once::Rows;
use super::textof::TextOf;
use super::{
    ColId, Engine, Fail, Scope, Tab, TabId, V, compare_vals, currency, equal_vals, internal, reads_data,
    same_value, strictly_equal, subset, truth,
};
use crate::preview::limit;

/// The blank value a measure gives a row it has no value for.
static BLANK: V = V::Blank;

/// Most nested operators compiled.
const MAX_DEPTH: usize = 64;

/// Values of a column from which the codes a condition keeps are kept for the next cells.
#[cfg(not(test))]
const MANY_VALUES: usize = 1 << 16;
#[cfg(test)]
const MANY_VALUES: usize = 64;

/// Fewest values for which the compiled path is taken (below, the reference is as fast).
const MIN_ROWS: usize = 64;

/// The same over the rows of a grouping by several columns.
const MIN_GROUPS: usize = limit(64, 2);

/// A compiled predicate (or value) over a row: its value `x` of the column, its position `i`.
#[derive(Debug, Clone)]
pub(super) enum P {
    Col,
    Const(V),
    /// A value that reads no row, once a row reached it.
    Part(Arc<Part>),
    /// A measure's value for each row (by position).
    Each(Arc<Vec<V>>),
    Cmp(Cmp, Box<P>, Box<P>, TextOrder),
    /// `&&` / `||`: the right side only when the left side does not decide.
    AndThen(Box<P>, Box<P>),
    OrElse(Box<P>, Box<P>),
    /// `AND()`: both sides evaluated (`OR()` stops at the first TRUE).
    And(Box<P>, Box<P>),
    Not(Box<P>),
    /// `ISONORAFTER` (`true`) or `ISAFTER`: pairs of values, and whether each sorts from its last
    /// value down.
    After(Vec<(P, P, bool)>, bool, TextOrder),
    /// `x IN { constants }`; with the column's text storage when `x` is the column: a text
    /// constant then matches as the column stores texts ([`same_value`]).
    In(Box<P>, Vec<V>, Option<TextStorage>),
    /// The column against a text constant by `=`, `==` or `<>`: two texts are equal when the
    /// column stores them as one value ([`same_value`]; Desktop 2.161.732.0).
    Stored(Cmp, Box<P>, V, TextStorage),
    /// A text function of a value, its other arguments constant.
    Text(TextOf, Box<P>),
    IsBlank(Box<P>),
}

/// A value of the predicate that reads no row, computed after a row reached it.
#[derive(Debug, Default)]
pub(super) struct Part {
    value: OnceLock<V>,
    reached: AtomicBool,
}

/// Two compiled operands.
type Pair = (Box<P>, Box<P>);

#[derive(Debug, Clone, Copy)]
pub(super) enum Cmp {
    Eq,
    StrictEq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Cmp {
    /// The comparison operator `op`.
    pub(super) fn of(op: &str) -> Option<Cmp> {
        Some(match op {
            "=" => Cmp::Eq,
            "==" => Cmp::StrictEq,
            "<>" => Cmp::Ne,
            "<" => Cmp::Lt,
            "<=" => Cmp::Le,
            ">" => Cmp::Gt,
            ">=" => Cmp::Ge,
            _ => return None,
        })
    }

    /// The operator that gives `b op a` the value of `a op b`.
    pub(super) fn flipped(self) -> Cmp {
        match self {
            Cmp::Lt => Cmp::Gt,
            Cmp::Le => Cmp::Ge,
            Cmp::Gt => Cmp::Lt,
            Cmp::Ge => Cmp::Le,
            Cmp::Eq | Cmp::StrictEq | Cmp::Ne => self,
        }
    }

    /// Whether it holds between two values (none blank) in the order `o`.
    fn holds(self, o: Ordering) -> bool {
        match self {
            Cmp::Eq | Cmp::StrictEq => o == Ordering::Equal,
            Cmp::Ne => o != Ordering::Equal,
            Cmp::Lt => o == Ordering::Less,
            Cmp::Le => o != Ordering::Greater,
            Cmp::Gt => o == Ordering::Greater,
            Cmp::Ge => o != Ordering::Less,
        }
    }
}

impl P {
    /// An operand's value for row `i`, whose column value is `x`, borrowed when it is the
    /// column, a constant or a measure's value (a comparison's result is `TRUE` / `FALSE`, as
    /// the evaluator's operators return it).
    fn operand<'a>(&'a self, i: usize, x: &'a V) -> Result<Cow<'a, V>, Fail> {
        Ok(match self {
            P::Col => Cow::Borrowed(x),
            P::Const(v) => Cow::Borrowed(v),
            P::Part(p) => match p.value.get() {
                Some(v) => Cow::Borrowed(v),
                // (computed, then the rows are looked at again: `Engine::pick_rows`)
                None => {
                    p.reached.store(true, Atomic::Relaxed);
                    return internal();
                }
            },
            P::Each(v) => Cow::Borrowed(v.get(i).unwrap_or(&BLANK)),
            P::Text(f, a) => Cow::Owned(f.of(a.operand(i, x)?.as_ref())?),
            other => Cow::Owned(V::Bool(other.holds(i, x)?)),
        })
    }

    /// Whether the predicate holds for row `i` (its value's truth), as the evaluator computes it:
    /// comparisons with `compare_vals` / `strictly_equal`, `&&`, `||` and `OR` short-circuit,
    /// `AND` evaluates both sides.
    pub(super) fn holds(&self, i: usize, x: &V) -> Result<bool, Fail> {
        match self {
            P::Col | P::Const(_) | P::Part(_) | P::Each(_) | P::Text(..) => {
                truth(self.operand(i, x)?.as_ref())
            }
            P::Cmp(op, a, b, lang) => {
                let (a, b) = (a.operand(i, x)?, b.operand(i, x)?);
                cmp(*lang, *op, &a, &b)
            }
            P::AndThen(a, b) => Ok(a.holds(i, x)? && b.holds(i, x)?),
            P::OrElse(a, b) => Ok(a.holds(i, x)? || b.holds(i, x)?),
            P::And(a, b) => {
                let (a, b) = (a.holds(i, x)?, b.holds(i, x)?);
                Ok(a && b)
            }
            P::Not(a) => Ok(!a.holds(i, x)?),
            P::IsBlank(a) => Ok(a.operand(i, x)?.is_blank()),
            P::After(pairs, on, lang) => {
                for (a, b, descending) in pairs {
                    let o =
                        super::outer::sorted(*lang, a.operand(i, x)?.as_ref(), b.operand(i, x)?.as_ref())?;
                    if o != Ordering::Equal {
                        return Ok((o == Ordering::Greater) != *descending);
                    }
                }
                Ok(*on)
            }
            P::In(a, set, keys) => {
                let a = a.operand(i, x)?;
                for v in set {
                    let same = match keys {
                        Some(keys) => same_value(&a, v, keys, true)?,
                        None => strictly_equal(&a, v)?,
                    };
                    if same {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            P::Stored(op, a, v, keys) => {
                let a = a.operand(i, x)?;
                if matches!((a.as_ref(), v), (V::Text(_), V::Text(_))) {
                    let same = same_value(&a, v, keys, true)?;
                    return Ok(same != matches!(op, Cmp::Ne));
                }
                // (an equality: no order)
                cmp(TextOrder::default(), *op, &a, v)
            }
        }
    }

    /// An operand that is a plain number ([`plain`]) for row `i`, whose column value is `x`.
    fn number(&self, i: usize, x: f64) -> Option<f64> {
        match self {
            P::Col => Some(x),
            P::Const(v) => plain(v),
            P::Part(p) => p.value.get().and_then(plain),
            P::Each(v) => v.get(i).and_then(plain),
            _ => None,
        }
    }

    /// What `test` says of the comparisons, joined as [`P::holds`] joins them; `None` where it says
    /// nothing of one that is reached.
    fn joined(&self, test: &impl Fn(&P) -> Option<bool>) -> Option<bool> {
        Some(match self {
            P::AndThen(a, b) => a.joined(test)? && b.joined(test)?,
            P::OrElse(a, b) => a.joined(test)? || b.joined(test)?,
            P::And(a, b) => {
                let (a, b) = (a.joined(test)?, b.joined(test)?);
                a && b
            }
            P::Not(a) => !a.joined(test)?,
            _ => test(self)?,
        })
    }

    /// [`P::holds`] for row `i` whose column value is the plain number `x`, when the predicate
    /// compares plain numbers alone: the same comparison, without a value made for each operand.
    fn holds_number(&self, i: usize, x: f64) -> Option<bool> {
        self.joined(&|p| match p {
            P::Cmp(op, a, b, _) => {
                let (a, b) = (a.number(i, x)?, b.number(i, x)?);
                // (as `compare_vals`: a NaN compares equal)
                Some(op.holds(a.partial_cmp(&b).unwrap_or(Ordering::Equal)))
            }
            _ => None,
        })
    }

    /// The value of a text function of the text `x` of the column.
    fn of_text(&self, x: &str) -> Option<V> {
        match self {
            P::Text(f, a) => match a.as_ref() {
                P::Col => f.of_text(x).ok(),
                a => f.of(&a.of_text(x)?).ok(),
            },
            _ => None,
        }
    }

    /// [`P::holds`] for the text `x` of the column, when the predicate matches the column with
    /// constant texts, or a text function of it with constants: the same, without a copy of the text.
    fn holds_text(&self, x: &str) -> Option<bool> {
        self.joined(&|p| match p {
            P::Stored(op, a, V::Text(v), keys) if matches!(**a, P::Col) => {
                Some(keys.equivalent(x, v) != matches!(op, Cmp::Ne))
            }
            P::In(a, set, Some(keys)) if matches!(**a, P::Col) => {
                let mut texts = set.iter().map(|v| match v {
                    V::Text(v) => Some(keys.equivalent(x, v)),
                    _ => None,
                });
                texts.find(|same| *same != Some(false)).unwrap_or(Some(false))
            }
            P::Cmp(op, a, b, lang) => match (a.as_ref(), b.as_ref()) {
                (a @ P::Text(..), P::Const(v)) => cmp(*lang, *op, &a.of_text(x)?, v).ok(),
                (P::Const(v), b @ P::Text(..)) => cmp(*lang, *op, v, &b.of_text(x)?).ok(),
                _ => None,
            },
            P::Text(..) => truth(&p.of_text(x)?).ok(),
            P::IsBlank(a) if matches!(**a, P::Col) => Some(false),
            _ => None,
        })
    }

    /// Whether it holds for a value of the column, read by no other operand than
    /// the column itself; `None`: an evaluation error.
    fn holds_cell(&self, cell: &CellValue) -> Option<bool> {
        let direct = match cell {
            CellValue::Text(x) => self.holds_text(x),
            _ => plain_cell(cell).and_then(|x| self.holds_number(0, x)),
        };
        direct.or_else(|| self.holds(0, &V::of_cell(cell)).ok())
    }

    /// Whether it says all that a value's result depends on: it holds no value of its own per row,
    /// and none computed from data.
    fn alone(&self) -> bool {
        match self {
            P::Each(_) | P::Part(_) => false,
            P::Col | P::Const(_) => true,
            P::Cmp(_, a, b, _) | P::AndThen(a, b) | P::OrElse(a, b) | P::And(a, b) => a.alone() && b.alone(),
            P::After(pairs, _, _) => pairs.iter().all(|(a, b, _)| a.alone() && b.alone()),
            P::Not(a) | P::IsBlank(a) | P::In(a, _, _) | P::Stored(_, a, _, _) | P::Text(_, a) => a.alone(),
        }
    }

    /// Whether the column's own value is read.
    fn reads_value(&self) -> bool {
        match self {
            P::Col => true,
            P::Const(_) | P::Part(_) | P::Each(_) => false,
            P::Cmp(_, a, b, _) | P::AndThen(a, b) | P::OrElse(a, b) | P::And(a, b) => {
                a.reads_value() || b.reads_value()
            }
            P::After(pairs, _, _) => pairs.iter().any(|(a, b, _)| a.reads_value() || b.reads_value()),
            P::Not(a) | P::IsBlank(a) | P::In(a, _, _) | P::Stored(_, a, _, _) | P::Text(_, a) => {
                a.reads_value()
            }
        }
    }

    /// Whether the row is read at all (a constant predicate is left to the reference).
    fn reads_row(&self) -> bool {
        match self {
            P::Col | P::Each(_) => true,
            P::Const(_) | P::Part(_) => false,
            P::Cmp(_, a, b, _) | P::AndThen(a, b) | P::OrElse(a, b) | P::And(a, b) => {
                a.reads_row() || b.reads_row()
            }
            P::After(pairs, _, _) => pairs.iter().any(|(a, b, _)| a.reads_row() || b.reads_row()),
            P::Not(a) | P::IsBlank(a) | P::In(a, _, _) | P::Stored(_, a, _, _) | P::Text(_, a) => {
                a.reads_row()
            }
        }
    }
}

/// `a op b` as the evaluator's binary operators compute it.
pub(super) fn cmp(lang: TextOrder, op: Cmp, a: &V, b: &V) -> Result<bool, Fail> {
    let o = match op {
        Cmp::StrictEq => return strictly_equal(a, b),
        Cmp::Eq => return equal_vals(a, b),
        Cmp::Ne => return equal_vals(a, b).map(|x| !x),
        _ => compare_vals(lang, a, b)?,
    };
    Ok(op.holds(o))
}

/// The number a value other than a blank is compared as, when that is the whole of it: not a whole
/// number past the doubles' ([`V::Whole`]), a text or a boolean.
fn plain(v: &V) -> Option<f64> {
    match v {
        V::Num(x) | V::Date(x) => Some(*x),
        V::Cur(n) => Some(currency::to_f64(*n)),
        _ => None,
    }
}

/// [`plain`] of the value of a column's cell.
fn plain_cell(c: &CellValue) -> Option<f64> {
    match c {
        CellValue::Real(x) | CellValue::DateTime(x) => Some(*x),
        CellValue::Decimal(n) => Some(currency::to_f64(*n)),
        CellValue::Int(n) => plain(&V::whole(*n)),
        _ => None,
    }
}

/// Values per task of [`picks`].
const PICK_CHUNK: usize = 1 << 15;

/// The positions `0..n` where `holds` is true, in order, on the worker pool for many values;
/// `None` when `holds` fails somewhere (`None` for a position).
fn picks(n: usize, holds: impl Fn(usize) -> Option<bool> + Sync) -> Option<Vec<usize>> {
    let chunk = |k: usize| -> Option<Vec<usize>> {
        let lo = k.saturating_mul(PICK_CHUNK);
        let hi = lo.saturating_add(PICK_CHUNK).min(n);
        let mut out = Vec::new();
        for i in lo..hi {
            if holds(i)? {
                out.push(i);
            }
        }
        Some(out)
    };
    let tasks = n.div_ceil(PICK_CHUNK);
    if tasks <= 1 {
        return chunk(0);
    }
    let parts = bicraft_scan::pool::map(tasks, chunk)?;
    let mut out = Vec::new();
    for p in parts {
        out.extend(p?);
    }
    Some(out)
}

/// Whether `holds` is true at each position of `0..n`, on the worker pool for many; `None` when it fails
/// somewhere.
fn held(n: usize, holds: impl Fn(usize) -> Option<bool> + Sync) -> Option<Vec<bool>> {
    let failed = AtomicBool::new(false);
    let out = bicraft_scan::pool::table(n, |i| {
        // (once one failed, the others do not matter)
        !failed.load(Atomic::Relaxed)
            && holds(i).unwrap_or_else(|| {
                failed.store(true, Atomic::Relaxed);
                false
            })
    });
    (!failed.load(Atomic::Relaxed)).then_some(out)
}

/// What a predicate is compiled against.
struct On<'t, 'e> {
    /// The table filtered (`None`: the column's codes, without a table of values).
    tab: Option<&'t Tab>,
    /// Its one column's lineage, and that column's table.
    c: ColId,
    t: TabId,
    /// The values of the predicate that read no row, with their expressions.
    parts: RefCell<Vec<(&'e Expr, Arc<Part>)>>,
}

impl Engine<'_, '_> {
    /// `FILTER` over a table of one model column's values (`VALUES(c)`, `ALL(c)`, the values a
    /// boolean `CALCULATE` filter ranges over), with the columns `ADDCOLUMNS` gave it, whose
    /// predicate compiles: the rows where it holds, as the reference picks them. `None`: the
    /// reference path.
    pub(super) fn filter_values(&mut self, tab: &Tab, pred: &Expr, s: &Scope) -> Result<Option<Tab>, Fail> {
        let Tab::Tuples { cols, rows, .. } = tab else {
            return Ok(None);
        };
        let mut from_model = cols.iter().enumerate().filter(|(_, c)| c.lin.is_some());
        let (Some((at, col)), other) = (from_model.next(), from_model.next()) else {
            return Ok(None);
        };
        let (Some(c), None) = (col.lin, &col.name) else {
            return Ok(None);
        };
        let least = if other.is_some() { MIN_GROUPS } else { MIN_ROWS };
        if rows.len() < least || self.store.is_none() {
            return Ok(None);
        }
        // the rows of a grouping: by their computed values alone
        if other.is_some() {
            let mut read = Vec::new();
            if self.predicate_cols(pred, &mut read, 0).is_err() || !read.is_empty() {
                return Ok(None);
            }
        }
        let on = On {
            tab: Some(tab),
            c,
            t: self.col_table(c)?,
            parts: RefCell::default(),
        };
        let Some(p) = self.compile(pred, &on, s, 0)?.filter(P::reads_row) else {
            return Ok(None);
        };
        self.tick(rows.len())?;
        // an error is left to the reference (its own message, or none when it stops earlier)
        let reads_value = p.reads_value();
        let picked = self.pick_rows(&on, s, rows.len(), |i| {
            if !reads_value && let Some(h) = p.holds_number(i, 0.0) {
                return Some(h);
            }
            let x = if reads_value {
                rows.cell(i, at)?
            } else {
                Cow::Borrowed(&BLANK)
            };
            if let Some(h) = plain(&x).and_then(|x| p.holds_number(i, x)) {
                return Some(h);
            }
            p.holds(i, &x).ok()
        });
        Ok(picked.map(|picked| subset(tab, &picked)))
    }

    /// [`picks`], each value that reads no row computed when a row reaches it: the rows are then
    /// looked at again. `None`: an evaluation error.
    fn pick_rows(
        &mut self,
        on: &On<'_, '_>,
        s: &Scope,
        n: usize,
        holds: impl Fn(usize) -> Option<bool> + Sync,
    ) -> Option<Vec<usize>> {
        self.look(on, s, || picks(n, &holds))
    }

    /// What `look` finds in the rows, looked at again once a value that reads no row, which one reached, is
    /// computed. `None`: an evaluation error.
    fn look<T>(&mut self, on: &On<'_, '_>, s: &Scope, look: impl Fn() -> Option<T>) -> Option<T> {
        loop {
            if let Some(picked) = look() {
                return Some(picked);
            }
            let mut computed = false;
            for (e, part) in on.parts.borrow().iter() {
                if part.value.get().is_none() && part.reached.load(Atomic::Relaxed) {
                    let v = self.scalar(e, s).ok()?;
                    computed |= part.value.set(v).is_ok();
                }
            }
            if !computed {
                return None;
            }
        }
    }

    fn compile<'e>(
        &mut self,
        e: &'e Expr,
        on: &On<'_, 'e>,
        s: &Scope,
        depth: usize,
    ) -> Result<Option<P>, Fail> {
        if depth > MAX_DEPTH {
            return Ok(None);
        }
        if self.is_part(e, s.fc, s.env) && reads_data(e, s.env, 0) {
            let part = Arc::new(Part::default());
            on.parts.borrow_mut().push((e, Arc::clone(&part)));
            return Ok(Some(P::Part(part)));
        }
        let d = depth.saturating_add(1);
        let two = |eng: &mut Self, a: &'e Expr, b: &'e Expr| -> Result<Option<Pair>, Fail> {
            let Some(a) = eng.compile(a, on, s, d)? else {
                return Ok(None);
            };
            let Some(b) = eng.compile(b, on, s, d)? else {
                return Ok(None);
            };
            Ok(Some((Box::new(a), Box::new(b))))
        };
        match e {
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => {
                if let Some(v) = on.tab.and_then(|tab| self.added_values(tab, e)) {
                    return Ok(Some(P::Each(v)));
                }
                if self.measure_def(table.as_deref(), name).is_some() {
                    // the measure for every row at once, as each row's context transition
                    // (a failure is left to the reference, which may not evaluate it at all)
                    let Some(tab) = on.tab else {
                        return Ok(None);
                    };
                    let v = self.each_direct(tab, e, s).ok().flatten();
                    return Ok(v.map(|v| P::Each(Arc::new(v))));
                }
                let Some(table) = table else {
                    return Ok(None);
                };
                return Ok((self.col_id(table, name) == Some(on.c)).then_some(P::Col));
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                let op = op.to_ascii_uppercase();
                if let Some(k) = Cmp::of(&op) {
                    let Some((a, b)) = two(self, lhs, rhs)? else {
                        return Ok(None);
                    };
                    // the column against a text constant: matched as the column stores texts (a
                    // variable's value computed from data is no constant: compared by `=`)
                    if matches!(k, Cmp::Eq | Cmp::StrictEq | Cmp::Ne)
                        && self.imported_col(on.c)
                        && !(reads_data(lhs, s.env, 0) && reads_data(rhs, s.env, 0))
                    {
                        match (*a, *b) {
                            (P::Col, P::Const(v @ V::Text(_))) | (P::Const(v @ V::Text(_)), P::Col) => {
                                return Ok(Some(P::Stored(k, Box::new(P::Col), v, self.text_keys())));
                            }
                            (a, b) => return Ok(Some(P::Cmp(k, Box::new(a), Box::new(b), self.lang))),
                        }
                    }
                    return Ok(Some(P::Cmp(k, a, b, self.lang)));
                }
                match op.as_str() {
                    "&&" => return Ok(two(self, lhs, rhs)?.map(|(a, b)| P::AndThen(a, b))),
                    "||" => return Ok(two(self, lhs, rhs)?.map(|(a, b)| P::OrElse(a, b))),
                    "IN" => {
                        let Expr::TableCtor { rows, .. } = rhs.as_ref() else {
                            return Ok(None);
                        };
                        if matches!(lhs.as_ref(), Expr::Tuple { .. }) {
                            return Ok(None);
                        }
                        let Some(a) = self.compile(lhs, on, s, d)? else {
                            return Ok(None);
                        };
                        let mut set = Vec::with_capacity(rows.len());
                        for r in rows {
                            if matches!(r, Expr::Tuple { .. }) {
                                return Ok(None);
                            }
                            match self.constant(r, on.t, s)? {
                                Some(v) => set.push(v),
                                None => return Ok(None),
                            }
                        }
                        // (one value computed from data: the whole list compares by `=`)
                        let keys = (matches!(a, P::Col)
                            && self.imported_col(on.c)
                            && !rows.iter().any(|r| reads_data(r, s.env, 0)))
                        .then(|| self.text_keys());
                        return Ok(Some(P::In(Box::new(a), set, keys)));
                    }
                    _ => {}
                }
            }
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                let arg = |i: usize| args.get(i).and_then(Option::as_ref);
                match (up.as_str(), args.len()) {
                    ("NOT", 1) => {
                        let Some(a) = arg(0) else { return Ok(None) };
                        return Ok(self.compile(a, on, s, d)?.map(|a| P::Not(Box::new(a))));
                    }
                    ("AND" | "OR", 2) => {
                        let (Some(a), Some(b)) = (arg(0), arg(1)) else {
                            return Ok(None);
                        };
                        return Ok(two(self, a, b)?.map(|(a, b)| {
                            if up == "AND" {
                                P::And(a, b)
                            } else {
                                P::OrElse(a, b)
                            }
                        }));
                    }
                    ("ISBLANK", 1) => {
                        let Some(a) = arg(0) else { return Ok(None) };
                        return Ok(self.compile(a, on, s, d)?.map(|a| match a {
                            P::Const(v) => P::Const(V::Bool(v.is_blank())),
                            a => P::IsBlank(Box::new(a)),
                        }));
                    }
                    (f, n) if let Some(at) = TextOf::text_at(f, n) => {
                        let Some(a) = arg(at) else { return Ok(None) };
                        let mut with = vec![None; n];
                        for (i, slot) in with.iter_mut().enumerate().filter(|(i, _)| *i != at) {
                            let Some(e) = arg(i) else { continue };
                            *slot = self.constant(e, on.t, s)?;
                            if slot.is_none() {
                                return Ok(None);
                            }
                        }
                        let Some(f) = TextOf::new(f, &with) else {
                            return Ok(None);
                        };
                        return Ok(match self.compile(a, on, s, d)? {
                            // (a constant's is one, which the column matches as it stores texts)
                            Some(P::Const(v)) => f.of(&v).ok().map(P::Const),
                            a => a.map(|a| P::Text(f, Box::new(a))),
                        });
                    }
                    ("ISAFTER" | "ISONORAFTER", _) => {
                        let Ok(pairs) = super::outer::pairs(&up, args) else {
                            return Ok(None);
                        };
                        let mut out = Vec::with_capacity(pairs.len());
                        for (a, b, descending) in pairs {
                            let Some((a, b)) = two(self, a, b)? else {
                                return Ok(None);
                            };
                            out.push((*a, *b, descending));
                        }
                        return Ok(Some(P::After(out, up == "ISONORAFTER", self.lang)));
                    }
                    ("CALCULATE" | "RANKX", _) => {
                        let Some(tab) = on.tab else {
                            return Ok(None);
                        };
                        let v = self.each_direct(tab, e, s).ok().flatten();
                        return Ok(v.map(|v| P::Each(Arc::new(v))));
                    }
                    _ => {}
                }
            }
            Expr::Unary { op, operand, .. } if op.eq_ignore_ascii_case("NOT") => {
                return Ok(self.compile(operand, on, s, d)?.map(|a| P::Not(Box::new(a))));
            }
            _ => {}
        }
        Ok(self.constant(e, on.t, s)?.map(P::Const))
    }

    /// The value of an expression that reads no column and is pure, evaluated once; `None`:
    /// not one, or its evaluation fails (left to the reference).
    fn constant(&mut self, e: &Expr, t: TabId, s: &Scope) -> Result<Option<V>, Fail> {
        let mut deps = Vec::new();
        if !self.row_deps(s.fc, e, t, s.env, &mut deps, 0)? || !deps.is_empty() {
            return Ok(None);
        }
        Ok(self.scalar(e, s).ok())
    }
}

impl Engine<'_, '_> {
    /// A `CALCULATE` filter argument over one column's values, straight from its codes: a
    /// boolean predicate on one column (`FILTER(ALL(c), pred)`), or `FILTER(src, pred)` with
    /// `src` one of `VALUES(c)`, `DISTINCT(c)`, `ALL(c)`, `KEEPFILTERS(VALUES(c))`, whose
    /// predicate compiles without a measure. The values are not materialized as a table, and no
    /// value is looked up again by its key: each code of the domain is kept when the predicate
    /// holds for its value, which is the filter the reference builds from its table of values
    /// whenever two codes never share a key (checked on the column's value index). `None`: the
    /// reference path.
    pub(super) fn filter_codes_arg(&mut self, e: &Expr, s: &Scope) -> Result<Option<super::Filter>, Fail> {
        if self.store.is_none() {
            return Ok(None);
        }
        // the column, its domain (which codes the reference's table of values holds) and the
        // predicate
        let (c, domain_fc, blank_row, pred): (ColId, Option<&super::FCtx>, bool, &Expr) =
            if self.is_table_expr(e, s.env) {
                let Expr::Call { name, args, .. } = e else {
                    return Ok(None);
                };
                if !name.eq_ignore_ascii_case("FILTER") {
                    return Ok(None);
                }
                let (Some(Some(src)), Some(Some(pred)), 2) = (args.first(), args.get(1), args.len()) else {
                    return Ok(None);
                };
                let src = match src {
                    Expr::Call { name, args, .. }
                        if name.eq_ignore_ascii_case("KEEPFILTERS") && args.len() == 1 =>
                    {
                        match args.first() {
                            Some(Some(inner @ Expr::Call { name, .. }))
                                if name.eq_ignore_ascii_case("VALUES") =>
                            {
                                inner
                            }
                            _ => return Ok(None),
                        }
                    }
                    other => other,
                };
                let Expr::Call { name: f, args: a, .. } = src else {
                    return Ok(None);
                };
                let Some(Some(col @ Expr::Column { table: Some(_), .. })) = a.first() else {
                    return Ok(None);
                };
                if a.len() != 1 {
                    return Ok(None);
                }
                let Some(c) = self.col_ref(col) else {
                    return Ok(None);
                };
                match f.to_ascii_uppercase().as_str() {
                    "VALUES" => (c, Some(s.fc), true, pred),
                    "DISTINCT" => (c, Some(s.fc), false, pred),
                    "ALL" => (c, None, true, pred),
                    _ => return Ok(None),
                }
            } else {
                let mut found = Vec::new();
                self.predicate_cols(e, &mut found, 0)?;
                let [c] = found.as_slice() else {
                    return Ok(None);
                };
                (*c, None, true, e)
            };
        let rows = Rows::of_column(c);
        if let Some((env, body)) = self.free_vars(pred, s, &rows) {
            let s = Scope { env: &env, ..*s };
            return self.with_parts(body, &s, &rows, |eng| {
                eng.codes_where_holds(c, domain_fc, blank_row, body, &s)
            });
        }
        self.with_parts(pred, s, &rows, |eng| {
            eng.codes_where_holds(c, domain_fc, blank_row, pred, s)
        })
    }

    /// [`Engine::filter_codes_arg`] of the predicate `pred` over the values of `c` visible in
    /// `domain_fc` (all of them without it).
    fn codes_where_holds(
        &mut self,
        c: ColId,
        domain_fc: Option<&super::FCtx>,
        blank_row: bool,
        pred: &Expr,
        s: &Scope,
    ) -> Result<Option<super::Filter>, Fail> {
        let d = self.col(c)?;
        if d.values.len() < MIN_ROWS {
            return Ok(None);
        }
        let on = On {
            tab: None,
            c,
            t: self.col_table(c)?,
            parts: RefCell::default(),
        };
        let Some(p) = self.compile(pred, &on, s, 0)?.filter(P::reads_row) else {
            return Ok(None);
        };
        // the same condition in the next cell or query (large columns, and values that no other context
        // changes): under the values it is asked of, which the filters leave
        let kept_as = if d.values.len() >= MANY_VALUES && p.alone() {
            let of = match domain_fc {
                // (a filter that does not reach the table changes none of them)
                Some(fc) => {
                    let reach = self.reach(fc, on.t)?;
                    let mut fps = Vec::new();
                    for f in &fc.filters {
                        if reach.get(f.table).copied().unwrap_or(true) {
                            fps.push(self.filter_fp(f)?);
                        }
                    }
                    fps.sort_unstable();
                    (fps, super::storage::rel_key(fc))
                }
                None => Default::default(),
            };
            let blank = (blank_row, self.show_hidden_blank);
            Some(format!("{c}\u{0}{of:?}\u{0}{blank:?}\u{0}{p:?}"))
        } else {
            None
        };
        if let Some(k) = &kept_as
            && let Some(f) = self.kept_condition(k)?
        {
            return Ok(Some(f));
        }
        // every value has its own key: the reference's lookup by key gives back its code
        if self.different_keys(c)? != d.values.present() {
            return Ok(None);
        }
        let none = super::FCtx::default();
        let domain = self.values_codes(domain_fc.unwrap_or(&none), c, blank_row)?;
        self.tick(domain.len())?;
        // (read here, for the threads that compare them)
        if !d.values.ready() {
            return Ok(None);
        }
        let holds = |i: usize| {
            let code = domain.get(i).copied().unwrap_or(0);
            d.values.with(code as usize, |v| p.holds_cell(v))
        };
        let Some(kept) = self.look(&on, s, || held(domain.len(), holds)) else {
            return Ok(None);
        };
        let mut codes = domain
            .iter()
            .zip(&kept)
            .filter(|(_, held)| **held)
            .map(|(c, _)| *c);
        let f = match (codes.next(), codes.next()) {
            (Some(one), None) => self.codes_filter(c, &[one])?,
            _ => {
                let mut allowed = vec![false; d.values.len()];
                for (code, held) in domain.iter().zip(&kept) {
                    if let Some(a) = allowed.get_mut(*code as usize) {
                        *a = *held;
                    }
                }
                super::Filter {
                    table: self.col_table(c)?,
                    cols: Arc::new(vec![c]),
                    kind: super::FKind::Codes(Arc::new(allowed)),
                }
            }
        };
        #[cfg(test)]
        CONDITIONS_MADE.with(|n| n.set(n.get().saturating_add(1)));
        if let Some(k) = kept_as {
            self.keep_condition(k, &f, d.values.len())?;
        }
        Ok(Some(f))
    }

    /// The codes of `c`, the one column of `t` the row condition `e` reads, for whose value it holds
    /// (the blank's among them, whether a row holds it or not); `None`: another way.
    pub(super) fn codes_holding(
        &mut self,
        t: TabId,
        c: ColId,
        e: &Expr,
        s: &Scope,
    ) -> Result<Option<Vec<u32>>, Fail> {
        let d = self.col(c)?;
        if d.values.len() < MIN_ROWS {
            return Ok(None);
        }
        self.with_parts(e, s, &Rows::of_table(t), |eng| {
            let on = On {
                tab: None,
                c,
                t,
                parts: RefCell::default(),
            };
            let Some(p) = eng.compile(e, &on, s, 0)?.filter(P::reads_row) else {
                return Ok(None);
            };
            eng.tick(d.values.len())?;
            // (read here, for the threads that compare them)
            if !d.values.ready() {
                return Ok(None);
            }
            let kept = eng.pick_rows(&on, s, d.values.len(), |code| {
                d.values.with(code, |v| p.holds_cell(v))
            });
            Ok(kept.map(|k| k.into_iter().filter_map(|c| u32::try_from(c).ok()).collect()))
        })
    }

    /// The model column a qualified column reference names (not a measure).
    pub(super) fn col_ref(&mut self, e: &Expr) -> Option<ColId> {
        let Expr::Column {
            table: Some(table),
            name,
            variation: None,
            ..
        } = e
        else {
            return None;
        };
        if let Some(c) = self.known_ref(Some(table), name, None) {
            return Some(c);
        }
        if self.measure_def(Some(table), name).is_some() {
            return None;
        }
        self.col_id(table, name)
    }
}

impl Engine<'_, '_> {
    /// Whether every value of `c` has its own key: a lookup of a value by its key (`code_of`)
    /// gives back its code.
    pub(super) fn own_keys(&mut self, c: ColId) -> Result<bool, Fail> {
        let d = self.col(c)?;
        // (a column read from a file lists its blank among the values its rows meet: that slot is
        // no row's, whose blanks have code 0)
        Ok(self.different_keys(c)? == d.nonblank())
    }

    /// How many different keys the values of `c` have: the size of [`Engine::index`], which is not made
    /// for this (a hundred bytes a value and more). A hash of each key is sorted instead; two keys of
    /// the same hash count as one, which only sends the caller the way of values that share a key.
    fn different_keys(&mut self, c: ColId) -> Result<usize, Fail> {
        let d = self.col_values(c)?;
        let dv = d.derived.get();
        if let Some(n) = dv.index.get().map(|i| i.len()).or(dv.keys.get().copied()) {
            return Ok(n);
        }
        let _hashes = self.charge_bytes(
            &|| "the keys of a column's values".into(),
            d.values.len().saturating_mul(size_of::<u64>()),
        )?;
        self.tick(d.values.len())?;
        let keys = self.text_keys();
        let mut hashes = d.values.each(|v| {
            // (0: a blank)
            super::Key::related(v, &keys).map_or(0u64, |k| {
                let mut h = std::hash::DefaultHasher::new();
                k.hash(&mut h);
                h.finish().max(1)
            })
        });
        hashes.sort_unstable();
        let blanks = hashes.partition_point(|h| *h == 0);
        let different = hashes.get(blanks..).unwrap_or_default().chunk_by(|a, b| a == b);
        Ok(*dv.keys.get_or_init(|| different.count()))
    }

    /// The code of each row's value in the first column of `t` that comes from `c`, when that
    /// column is held as codes ([`super::tuples::Tuples`]) and every value of `c` has its own
    /// key: what a lookup of each value by its key would give.
    pub(super) fn tuple_codes(&mut self, t: &Tab, c: ColId) -> Result<Option<Arc<Vec<u32>>>, Fail> {
        let Tab::Tuples { cols, rows, .. } = t else {
            return Ok(None);
        };
        let Some(codes) = cols
            .iter()
            .position(|x| x.lin == Some(c))
            .and_then(|at| rows.codes_of(at, c))
        else {
            return Ok(None);
        };
        if self.store.is_none() || rows.len() < MIN_ROWS || !self.own_keys(c)? {
            return Ok(None);
        }
        Ok(Some(Arc::clone(codes)))
    }

    /// The codes column `c` has for the values of column `at` of `rows`, held as another column's codes
    /// (`TREATAS(VALUES(Target[Key]), Sales[Key])`), those it does not hold left out: the codes of one are
    /// matched with the other's once, as a relationship's are, whatever the cells that ask.
    pub(super) fn codes_there(
        &mut self,
        rows: &super::tuples::Tuples,
        at: usize,
        c: ColId,
    ) -> Result<Option<Vec<u32>>, Fail> {
        let Some((from, codes)) = rows.held_codes(at).filter(|(_, codes)| codes.len() >= MIN_ROWS) else {
            return Ok(None);
        };
        if self.store.is_none() {
            return Ok(None);
        }
        #[cfg(test)]
        super::lookup::count(false);
        let to = self.col_values(c)?;
        let map = self.rel_map_of(from, &to)?.map;
        self.tick_scan(codes.len())?;
        let there = |code: &u32| match code {
            0 => Some(0),
            code => map.get(*code as usize).copied().filter(|m| *m != super::NONE),
        };
        Ok(Some(codes.iter().filter_map(there).collect()))
    }
}

#[cfg(test)]
thread_local! {
    /// Conditions looked at value by value to filter a column (tests).
    static CONDITIONS_MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn conditions_made() -> usize {
    CONDITIONS_MADE.with(std::cell::Cell::get)
}

#[cfg(test)]
#[path = "preview_eval_pred_tests.rs"]
mod tests;
