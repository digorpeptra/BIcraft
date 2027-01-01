//! Row predicates over a one-column table of values, evaluated without the formula engine's
//! per-row machinery (`docs/dev/engine.md`, "Conditions on one column").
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

use bicraft_env::seams::Seam;
use std::borrow::Cow;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering as Atomic};
use std::sync::{Arc, OnceLock};

use bicraft_dax::ast::Expr;
use bicraft_locale::collation::TextOrder;
use bicraft_scan::pool::Once as _;
use bicraft_vertipaq::{CellValue, FIRST_DATA_ID};

use bicraft_vertipaq::system::TextStorage;

use super::super::store::{ColData, Values};
use super::once::Rows;
use super::textof::TextOf;
use super::{
    ColId, Engine, Fail, Scope, Tab, TabId, V, compare_vals, currency, equal_vals, internal, reads_data,
    same_value, strictly_equal, subset, truth,
};
use crate::preview::general::limits::{self, Limits};
use crate::preview::{limit, seam};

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

/// Constants compared with each value of a column one after the other.
const FEW_WANTED: Seam = Seam::new("pred::FEW_WANTED", 8);

/// Whether the values of `d`, a column of numbers, are as each of `tests` asks, an order and what they are compared with, by code: where
/// they are stored, a block at a time. `None`: another order or value, or one of the comparisons fails.
pub(super) fn codes_compared(d: &ColData, tests: &[(&str, V)], lang: TextOrder) -> Option<Vec<bool>> {
    let one = |(op, with): &(&str, V)| {
        let op = Cmp::of(op).filter(|op| matches!(op, Cmp::Lt | Cmp::Le | Cmp::Gt | Cmp::Ge))?;
        let number = matches!(with, V::Num(x) | V::Date(x) if x.is_finite());
        (number || matches!(with, V::Cur(_) | V::Whole(_)))
            .then(|| P::Cmp(op, Box::new(P::Col), Box::new(P::Const(with.clone())), lang))
    };
    let mut each = tests.iter().map(one);
    let first = each.next()??;
    let p = each.try_fold(first, |all, p| Some(P::And(Box::new(all), Box::new(p?))))?;
    if !d.values.ready() {
        return None;
    }
    let mut codes = allowed(&p, d)?;
    let blank = p.holds(0, &BLANK).ok()?;
    for code in d.values.blank_codes() {
        if let Some(kept) = codes.get_mut(code) {
            *kept = blank;
        }
    }
    Some(codes)
}

/// The same over the rows of a grouping by several columns.
const MIN_GROUPS: Seam = seam("pred::MIN_GROUPS", 64, 2);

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

    /// Whether it asks which of two values comes first.
    fn orders(self) -> bool {
        matches!(self, Cmp::Lt | Cmp::Le | Cmp::Gt | Cmp::Ge)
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
    /// `o`: [`compare_vals`]'s; without an order (NaN), nothing holds but that they differ.
    fn holds(self, o: Option<Ordering>) -> bool {
        let Some(o) = o else {
            return matches!(self, Cmp::Ne);
        };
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
                Some(op.holds(a.partial_cmp(&b)))
            }
            _ => None,
        })
    }

    /// The numbers it holds for, between two bounds that are among them, when it compares the column with
    /// numbers and joins the comparisons by `&&`; none when the first is after the last. `None`: another
    /// predicate.
    fn between(&self) -> Option<(f64, f64)> {
        const ALL: (f64, f64) = (f64::NEG_INFINITY, f64::INFINITY);
        let (op, x) = match self {
            P::AndThen(a, b) | P::And(a, b) => {
                let ((a, b), (c, d)) = (a.between()?, b.between()?);
                return Some((a.max(c), b.min(d)));
            }
            P::Cmp(op, a, b, _) => match (a.as_ref(), b.as_ref()) {
                // (not the column with itself)
                (P::Col, b @ (P::Const(_) | P::Part(_))) => (*op, b.number(0, 0.0)?),
                (a @ (P::Const(_) | P::Part(_)), P::Col) => (op.flipped(), a.number(0, 0.0)?),
                _ => return None,
            },
            _ => return None,
        };
        // (nothing is between a NaN and another number)
        if x.is_nan() {
            return None;
        }
        Some(match op {
            Cmp::Eq => (x, x),
            Cmp::Le => (ALL.0, x),
            Cmp::Ge => (x, ALL.1),
            // (nothing is before the first number, or after the last)
            Cmp::Lt if x == ALL.0 => (ALL.1, ALL.0),
            Cmp::Gt if x == ALL.1 => (ALL.1, ALL.0),
            Cmp::Lt => (ALL.0, x.next_down()),
            Cmp::Gt => (x.next_up(), ALL.1),
            Cmp::StrictEq | Cmp::Ne => return None,
        })
    }

    /// The same when it only tells the column's blanks from its values.
    fn of_blanks(&self) -> Option<(f64, f64)> {
        match self {
            P::IsBlank(of) if matches!(**of, P::Col) => Some((f64::INFINITY, f64::NEG_INFINITY)),
            P::Not(of) if matches!(of.as_ref(), P::IsBlank(x) if matches!(**x, P::Col)) => {
                Some((f64::NEG_INFINITY, f64::INFINITY))
            }
            _ => None,
        }
    }

    /// What is looked for in the texts of the column, and whether it holds for those that have it, or for the others.
    fn holding(&self) -> Option<(&super::textof::Finder, bool)> {
        match self {
            P::Text(TextOf::Contains(find), of) if matches!(**of, P::Col) => Some((find, true)),
            P::Not(of) => of.holding().map(|(find, holds)| (find, !holds)),
            _ => None,
        }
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
                (P::Col, P::Const(V::Text(v))) if op.orders() => {
                    Some(op.holds(Some(lang.compare_without_case(x, v))))
                }
                (P::Const(V::Text(v)), P::Col) if op.orders() => {
                    Some(op.holds(Some(lang.compare_without_case(v, x))))
                }
                _ => None,
            },
            P::Text(..) => truth(&p.of_text(x)?).ok(),
            P::IsBlank(a) if matches!(**a, P::Col) => Some(false),
            _ => None,
        })
    }

    /// The constant texts one of which the column is to be, stored as one value with it.
    fn texts_wanted(&self) -> Option<(Vec<&str>, &TextStorage)> {
        let col = |a: &P| matches!(a, P::Col);
        match self {
            P::Stored(Cmp::Eq | Cmp::StrictEq, a, V::Text(v), keys) if col(a) => {
                Some((vec![v.as_str()], keys))
            }
            P::In(a, set, Some(keys)) if col(a) && !set.is_empty() => {
                let texts = set.iter().map(|v| match v {
                    V::Text(v) => Some(v.as_str()),
                    _ => None,
                });
                Some((texts.collect::<Option<Vec<_>>>()?, keys))
            }
            _ => None,
        }
    }

    /// The few plain numbers one of which the column is to be.
    fn numbers_wanted(&self) -> Option<Vec<f64>> {
        let wanted = match self {
            P::In(a, set, _) if matches!(**a, P::Col) && set.len() <= FEW_WANTED.get() => {
                set.iter().map(plain).collect::<Option<Vec<_>>>()?
            }
            P::Cmp(Cmp::StrictEq, a, b, _) => match (a.as_ref(), b.as_ref()) {
                (P::Col, P::Const(v)) | (P::Const(v), P::Col) => vec![plain(v)?],
                _ => return None,
            },
            _ => {
                let (x, _) = self.between().filter(|(first, last)| first == last)?;
                vec![x]
            }
        };
        // (a NaN is equal to nothing)
        (!wanted.is_empty() && !wanted.iter().any(|x| x.is_nan())).then_some(wanted)
    }

    /// [`P::texts_wanted`], a few ASCII ones told apart by their bytes, and whether the case of the letters is left
    /// out.
    fn one_of_texts(&self) -> Option<(Vec<&str>, bool)> {
        let (texts, keys) = self.texts_wanted()?;
        let cased = keys.by_bytes()?;
        (texts.len() <= FEW_WANTED.get() && texts.iter().all(|t| t.is_ascii())).then_some((texts, cased))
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

    /// [`P::holds_cell`] of the value of `code`: a text is compared where it is, when it can be.
    fn holds_code(&self, values: &super::super::store::Values, code: usize) -> Option<bool> {
        // (whether it is blank is known without reading it)
        match self {
            P::IsBlank(of) if matches!(**of, P::Col) => return Some(values.is_blank(code)),
            P::Not(of) if matches!(of.as_ref(), P::IsBlank(x) if matches!(**x, P::Col)) => {
                return Some(!values.is_blank(code));
            }
            _ => {}
        }
        let there = values.text_in_place(code).and_then(|x| self.holds_text(x));
        there.or_else(|| values.with(code, |v| self.holds_cell(v)))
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
/// number past the doubles' ([`V::Whole`]), an amount that a double does not tell from the next one, a text or a boolean.
fn plain(v: &V) -> Option<f64> {
    match v {
        V::Num(x) | V::Date(x) => Some(*x),
        V::Cur(n) => currency::is_small(*n).then(|| currency::to_f64(*n)),
        _ => None,
    }
}

/// [`plain`] of the value of a column's cell.
fn plain_cell(c: &CellValue) -> Option<f64> {
    match c {
        CellValue::Real(x) | CellValue::DateTime(x) => Some(*x),
        CellValue::Decimal(n) => plain(&V::Cur(*n)),
        CellValue::Int(n) => plain(&V::whole(*n)),
        _ => None,
    }
}

/// Values per task of [`picks`].
const PICK_CHUNK: Seam = Seam::new("pred::PICK_CHUNK", 1 << 15);

/// The positions `0..n` where `holds` is true, in order, on the worker pool for many values;
/// `None` when `holds` fails somewhere (`None` for a position).
fn picks(n: usize, holds: impl Fn(usize) -> Option<bool> + Sync) -> Option<Vec<usize>> {
    let chunk = |k: usize| -> Option<Vec<usize>> {
        let lo = k.saturating_mul(PICK_CHUNK.get());
        let hi = lo.saturating_add(PICK_CHUNK.get()).min(n);
        let mut out = Vec::new();
        for i in lo..hi {
            if holds(i)? {
                out.push(i);
            }
        }
        Some(out)
    };
    let tasks = n.div_ceil(PICK_CHUNK.get());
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

/// Codes of a task of [`allowed`].
const ALLOWED_CODES: Seam = seam("pred::ALLOWED_CODES", 1 << 16, 24);
/// Those whose numbers are read at once.
const READ_AT_ONCE: usize = limit(1 << 10, 7);

/// The numbers ([`plain`]) of the codes of `d` from `from` on, into `out`, what is no such number left as it
/// was; `false`: they are not read so.
fn plain_numbers(d: &ColData, from: usize, out: &mut [f64]) -> bool {
    if d.values.numbers(from, out) {
        return true;
    }
    out.fill(f64::NAN);
    let (_, currency, whole) = d.kinds();
    if !currency && !whole {
        return false;
    }
    // (a blank's place, no small whole number)
    let mut read = [i64::MIN; READ_AT_ONCE];
    let read = read.get_mut(..out.len()).unwrap_or(&mut []);
    if !d.values.numbers(from, read) {
        return false;
    }
    for (o, n) in out.iter_mut().zip(read.iter()) {
        *o = match (*n == i64::MIN, currency) {
            (true, _) => f64::NAN,
            (_, true) if currency::is_small(*n) => currency::to_f64(*n),
            (_, false) if super::whole::is_small(*n) => *n as f64,
            _ => f64::NAN,
        };
    }
    true
}

/// Marks in `out` the texts of `all`, ASCII ones one after the other that end at `ends`, equal to `find`, but for the
/// case of their letters when `cased`: only those as long are read.
fn mark_equal(all: &[u8], ends: &[u32], find: &[u8], cased: bool, out: &mut [bool]) {
    let mut from = 0usize;
    for (o, end) in out.iter_mut().zip(ends) {
        let end = *end as usize;
        if end.wrapping_sub(from) == find.len()
            && let Some(text) = all.get(from..end)
        {
            // (its last character first: identifiers made one after the other begin alike)
            let last = |t: &[u8]| t.last().map(u8::to_ascii_lowercase);
            *o |= last(text) == last(find)
                && match cased {
                    true => text.eq_ignore_ascii_case(find),
                    false => text == find,
                };
        }
        from = end;
    }
}

/// Whether `p` holds for the value of each code of `d`, whose values are ready, a blank one's aside (`false`);
/// `None` when it fails for one. Bounds are compared with the numbers of the column where they are stored, a
/// block of them at a time.
fn allowed(p: &P, d: &ColData) -> Option<Vec<bool>> {
    #[cfg(test)]
    ALL_COMPARED.with(|n| n.set(n.get().saturating_add(1)));
    let card = d.values.len();
    let failed = AtomicBool::new(false);
    let between = p.between();
    let one = |code: usize| {
        !d.values.is_blank(code)
            && p.holds_code(&d.values, code).unwrap_or_else(|| {
                failed.store(true, Atomic::Relaxed);
                false
            })
    };
    // (whether a value is blank is known without reading it)
    if let P::Not(of) = p
        && let P::IsBlank(of) = of.as_ref()
        && matches!(**of, P::Col)
    {
        return Some(bicraft_scan::pool::table(card, |code| !d.values.is_blank(code)));
    }
    let mut out = vec![false; card];
    if let Some((find, holds)) = p.holding()
        && find.is_sought()
        && d.values.by_parts()
    {
        let part = |part: usize, out: &mut [bool]| {
            let from = part.saturating_mul(Values::PART);
            out.fill(!holds);
            let mut alone = Vec::new();
            let told = d.values.text_part(part, |texts, at| {
                let searched = find.in_texts(texts, |i| {
                    if let Some(o) = out.get_mut(at.saturating_add(i)) {
                        *o = holds;
                    }
                });
                if !searched {
                    alone.push(at..at.saturating_add(texts.ends.len()));
                }
            });
            if !told {
                alone.push(0..out.len());
            }
            for i in alone.into_iter().flatten() {
                if let Some(o) = out.get_mut(i) {
                    *o = one(from.saturating_add(i));
                }
            }
        };
        #[cfg(test)]
        SEARCHED_TOGETHER.with(|n| n.set(n.get().saturating_add(1)));
        let all = bicraft_scan::pool::each(out.chunks_mut(Values::PART).collect(), part);
        for code in d.values.blank_codes() {
            if let Some(o) = out.get_mut(code) {
                *o = false;
            }
        }
        return (all && !failed.load(Atomic::Relaxed)).then_some(out);
    }
    if let Some((finds, cased)) = p.one_of_texts()
        && d.values.texts_kept()
    {
        let part = |part: usize, out: &mut [bool]| {
            let from = part.saturating_mul(Values::PART);
            let told = d.values.ascii_part(part, |all, ends| {
                for find in &finds {
                    mark_equal(all, ends, find.as_bytes(), cased, out);
                }
            });
            let Some((_, others)) = told else {
                for (o, code) in out.iter_mut().zip(from..) {
                    *o = one(code);
                }
                return;
            };
            for code in others {
                if let Some(o) = code.checked_sub(from).and_then(|i| out.get_mut(i)) {
                    *o = one(code);
                }
            }
            // (a blank's place holds no text: it is not one of them)
            for o in d.values.blank_codes().iter().filter_map(|c| c.checked_sub(from)) {
                if let Some(o) = out.get_mut(o) {
                    *o = false;
                }
            }
        };
        let all = bicraft_scan::pool::each(out.chunks_mut(Values::PART).collect(), part);
        return (all && !failed.load(Atomic::Relaxed)).then_some(out);
    }
    // (letters beyond ASCII, or a language that says which texts are one)
    if let Some((texts, keys)) = p.texts_wanted()
        && texts.len() <= FEW_WANTED.get()
        && d.values.by_parts()
        && let Some(wanted) = texts.iter().map(|t| keys.wanted(t)).collect::<Option<Vec<_>>>()
    {
        let part = |part: usize, out: &mut [bool]| {
            let told = d.values.text_part(part, |texts, at| {
                for (text, o) in texts.each().zip(out.iter_mut().skip(at)) {
                    *o = wanted.iter().any(|w| w.is(text));
                }
            });
            if !told {
                for (o, code) in out.iter_mut().zip(part.saturating_mul(Values::PART)..) {
                    *o = one(code);
                }
            }
        };
        #[cfg(test)]
        TOLD_IN_PLACE.with(|n| n.set(n.get().saturating_add(1)));
        let all = bicraft_scan::pool::each(out.chunks_mut(Values::PART).collect(), part);
        // (a blank's place holds no text)
        for code in d.values.blank_codes() {
            if let Some(o) = out.get_mut(code) {
                *o = one(code);
            }
        }
        return (all && !failed.load(Atomic::Relaxed)).then_some(out);
    }
    let part = |task: usize, out: &mut [bool]| {
        let from = task.saturating_mul(ALLOWED_CODES.get());
        for (at, out) in (from..).step_by(READ_AT_ONCE).zip(out.chunks_mut(READ_AT_ONCE)) {
            if failed.load(Atomic::Relaxed) {
                return;
            }
            let mut read = [f64::NAN; READ_AT_ONCE];
            let read = read.get_mut(..out.len()).unwrap_or(&mut []);
            if let Some(ends) = between
                && plain_numbers(d, at, read)
                // (a NaN is one of them, or a blank's place)
                && bicraft_scan::within(read, ends, out)
            {
                continue;
            }
            for (o, code) in out.iter_mut().zip(at..) {
                *o = one(code);
            }
        }
    };
    if !bicraft_scan::pool::each(out.chunks_mut(ALLOWED_CODES.get()).collect(), part) {
        return None;
    }
    (!failed.load(Atomic::Relaxed)).then_some(out)
}

/// `a op b`; when it asks no more of the position of a text in others than whether it is there
/// (`SEARCH("x", T[c], 1, 0) >= 1`), that alone, which needs no position.
fn found(op: Cmp, a: Box<P>, b: Box<P>, lang: TextOrder) -> P {
    let asked = match (&*a, &*b) {
        (P::Text(TextOf::Position(find, Some(0), Some(other)), of), P::Const(v)) => {
            Some((op, find, other, of, v))
        }
        (P::Const(v), P::Text(TextOf::Position(find, Some(0), Some(other)), of)) => {
            Some((op.flipped(), find, other, of, v))
        }
        _ => None,
    };
    if let Some((op, find, other, of, v)) = asked
        && let Some(least) = plain(v)
        // (a position is 1 or more: it holds for each of them)
        && matches!(op, Cmp::Ge | Cmp::Gt | Cmp::Ne)
        && (least < 1.0 || least == 1.0 && matches!(op, Cmp::Ge))
        && matches!(cmp(lang, op, other, v), Ok(false))
    {
        return P::Text(TextOf::Contains(find.clone()), of.clone());
    }
    P::Cmp(op, a, b, lang)
}

/// Whether `p` compares the column with values by order, or is several such conditions together.
fn limited(p: &P) -> bool {
    match p {
        P::Cmp(Cmp::Lt | Cmp::Le | Cmp::Gt | Cmp::Ge, a, b, _) => {
            matches!(
                (a.as_ref(), b.as_ref()),
                (P::Col, P::Const(_) | P::Part(_)) | (P::Const(_) | P::Part(_), P::Col)
            )
        }
        P::AndThen(a, b) | P::And(a, b) => limited(a) && limited(b),
        _ => false,
    }
}

/// The numbers of `d` that `p`, which is [`limited`], keeps, by their ends. `None`: it compares them with something else than a
/// number, or the column's rows have no ids that follow its numbers.
fn between_limits(p: &P, d: &Arc<ColData>) -> Option<Limits> {
    match p {
        P::AndThen(a, b) | P::And(a, b) => between_limits(a, d)?.and(&between_limits(b, d)?),
        P::Cmp(op, a, b, _) => {
            let (op, with) = match (op, a.as_ref(), b.as_ref()) {
                (Cmp::Lt, P::Col, x) | (Cmp::Gt, x, P::Col) => ("<", x),
                (Cmp::Le, P::Col, x) | (Cmp::Ge, x, P::Col) => ("<=", x),
                (Cmp::Gt, P::Col, x) | (Cmp::Lt, x, P::Col) => (">", x),
                (Cmp::Ge, P::Col, x) | (Cmp::Le, x, P::Col) => (">=", x),
                _ => return None,
            };
            match with.operand(0, &BLANK).ok()?.as_ref() {
                V::Num(x) if x.is_finite() => {}
                V::Cur(_) | V::Whole(_) => {}
                _ => return None,
            }
            Limits::new(d, op, |v| p.holds(0, v).ok())
        }
        _ => None,
    }
}

/// The codes of the few values of `d` equal to the numbers `p` wants the column to be, without a table of every
/// code. `None`: another predicate, or numbers that are not read so.
fn equal_to(p: &P, d: &ColData) -> Option<Vec<u32>> {
    let wanted = p.numbers_wanted()?;
    let card = d.values.len();
    if card < MANY_VALUES {
        return None;
    }
    let is = |r: f64| wanted.contains(&r);
    // (each is one of the values, whatever kinds of numbers are compared)
    let held = |codes: Vec<u32>| {
        let one = |code: &u32| p.holds_code(&d.values, *code as usize) == Some(true);
        codes.iter().all(one).then_some(codes)
    };
    if let Some(ids) = told_by_scale(&wanted, d) {
        return held(ids);
    }
    let task = |task: usize| {
        let from = task.saturating_mul(ALLOWED_CODES.get());
        let to = from.saturating_add(ALLOWED_CODES.get()).min(card);
        let mut found = Vec::new();
        for at in (from..to).step_by(READ_AT_ONCE) {
            let mut read = [f64::NAN; READ_AT_ONCE];
            let read = read.get_mut(..READ_AT_ONCE.min(to.saturating_sub(at)))?;
            if !plain_numbers(d, at, read) {
                return None;
            }
            // (a NaN is one of them, or a blank's place)
            if read.iter().fold(false, |any, r| any | r.is_nan() | is(*r)) {
                let blank = |code: usize| d.values.is_blank(code);
                for (code, r) in (at..).zip(read.iter()) {
                    match r.is_nan() && !blank(code) {
                        true => return None,
                        false if is(*r) && !blank(code) => found.push(u32::try_from(code).ok()?),
                        false => {}
                    }
                }
            }
        }
        Some(found)
    };
    let found = bicraft_scan::pool::map(card.div_ceil(ALLOWED_CODES.get()), task)?;
    held(found.into_iter().collect::<Option<Vec<_>>>()?.concat())
}

/// The codes of the whole numbers `wanted` in a compressed column whose ids are a scale of whole numbers: each has
/// one id, whose code is looked up. `None`: another column.
fn told_by_scale(wanted: &[f64], d: &ColData) -> Option<Vec<u32>> {
    let (first, step) = d.values.linear().filter(|(_, step)| *step != 0)?;
    let ids = d.codes.col_packed()?;
    let (_, currency, whole) = d.kinds();
    if currency || !whole {
        return None;
    }
    let mut codes = Vec::with_capacity(wanted.len());
    for x in wanted {
        let n = *x as i64;
        if x.fract() != 0.0 || !super::whole::is_small(n) {
            return None;
        }
        let far = n.checked_sub(first)?;
        let id = u32::try_from(far.checked_div(step)?);
        if let (Some(0), Ok(id)) = (far.checked_rem(step), id)
            && id >= FIRST_DATA_ID
        {
            // (0: no row holds it)
            codes.push(ids.code_of(id));
        }
    }
    #[cfg(test)]
    BY_SCALE.with(|n| n.set(n.get().saturating_add(1)));
    codes.retain(|c| *c != 0);
    codes.sort_unstable();
    codes.dedup();
    Some(codes)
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
        let least = if other.is_some() {
            MIN_GROUPS.get()
        } else {
            MIN_ROWS
        };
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
                            (a, b) => return Ok(Some(found(k, Box::new(a), Box::new(b), self.lang))),
                        }
                    }
                    return Ok(Some(found(k, a, b, self.lang)));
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
        Ok(self.value_once(e, s).ok())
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
        let on = On {
            tab: None,
            c,
            t: self.col_table(c)?,
            parts: RefCell::default(),
        };
        // (a range of numbers whose codes nobody made yet is looked for row by row)
        let whole = match domain_fc {
            Some(fc) => {
                let reach = self.reach(fc, on.t)?;
                !(fc.filters.iter()).any(|f| reach.get(f.table).copied().unwrap_or(true))
            }
            None => true,
        };
        if whole
            && self.is_waiting(c)
            && let Some(p) = self.compile(pred, &on, s, 0)?
            && let Ok(blank) = p.holds(0, &BLANK)
        {
            let blanks_alone = p.of_blanks().is_some();
            let wanted = p.texts_wanted().map(|(texts, _)| texts);
            let made = match (&p, p.between()) {
                _ if blanks_alone => self.blanks_as_read(c, blank, blank_row)?,
                (_, Some(between)) => self.between_as_read(c, between, (blank, blank_row))?,
                (P::Text(TextOf::Contains(find), of), _) if matches!(**of, P::Col) && find.in_any_case() => {
                    let holds = |texts: bicraft_vertipaq::TextBlock<'_>, out: &mut [bool]| {
                        find.in_texts(texts, |i| {
                            if let Some(o) = out.get_mut(i) {
                                *o = true;
                            }
                        })
                    };
                    self.holding_as_read(
                        c,
                        (&holds, &|t| find.position(t, 0).is_some()),
                        find.letters().as_deref(),
                        (blank, blank_row),
                    )?
                }
                _ => match wanted {
                    Some(texts) if texts.len() <= FEW_WANTED.get() => {
                        let texts: Vec<V> = texts.into_iter().map(|t| V::Text(t.to_string())).collect();
                        self.among_as_read(c, texts.iter())?
                    }
                    _ => None,
                },
            };
            if made.is_some() {
                return Ok(made);
            }
        }
        let d = self.col(c)?;
        if d.values.len() < MIN_ROWS {
            return Ok(None);
        }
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
        // (filters that leave every row of the table leave every value)
        let domain_fc = match domain_fc {
            Some(fc) => {
                let reach = self.reach(fc, on.t)?;
                let reaches = |f: &super::Filter| reach.get(f.table).copied().unwrap_or(true);
                fc.filters.iter().any(reaches).then_some(fc)
            }
            None => None,
        };
        // (the numbers between two limits, of many: no value is compared but some thirty, and none is listed)
        let (_, amounts, wholes) = d.kinds();
        if domain_fc.is_none()
            && (amounts || wholes)
            && d.values.len() >= limits::from()
            && limited(&p)
            && (d.codes.affine().is_some() || self.numbers_in_rows(&d, d.codes.len(), 1))
            && let Some(l) = self.look(&on, s, || between_limits(&p, &d))
        {
            #[cfg(test)]
            CONDITIONS_MADE.with(|n| n.set(n.get().saturating_add(1)));
            // (the blank's own turn: it is one of the values when a row holds it, or the blank row)
            let l = match d.codes.holds_blank() || blank_row && self.has_blank_row(on.t)? {
                true => l,
                false => l.without_blank(),
            };
            return Ok(Some(super::Filter {
                table: on.t,
                cols: Arc::new(vec![c]),
                kind: super::FKind::Limits(Arc::new(l)),
            }));
        }
        if domain_fc.is_none()
            && let Some(blank) = d.codes.known_blank()
        {
            // every value there is, whose codes need no list
            self.tick(d.values.len())?;
            if !d.values.ready() {
                return Ok(None);
            }
            let one = match equal_to(&p, &d) {
                // (the blank's own turn: a blank is equal to zero)
                Some(codes) if matches!(p.holds(0, &BLANK), Ok(false)) => Some(self.codes_filter(c, &codes)?),
                _ => self.texts_looked_up(&p, c, &d)?,
            };
            if let Some(f) = one {
                #[cfg(test)]
                CONDITIONS_MADE.with(|n| n.set(n.get().saturating_add(1)));
                if let Some(k) = kept_as {
                    self.keep_condition(k, &f, d.values.len())?;
                }
                return Ok(Some(f));
            }
            let Some(mut kept) = self.look(&on, s, || {
                let kept = allowed(&p, &d)?;
                // (the blank's own turn: it is one of the values when a row holds it, or the blank row)
                let holds = p.holds(0, &BLANK).ok()?;
                Some((kept, holds))
            }) else {
                return Ok(None);
            };
            let blank = blank || blank_row && self.has_blank_row(on.t)?;
            if let Some(first) = kept.0.first_mut() {
                *first = blank && kept.1;
            }
            let f = self.filter_allowing(c, kept.0)?;
            #[cfg(test)]
            CONDITIONS_MADE.with(|n| n.set(n.get().saturating_add(1)));
            if let Some(k) = kept_as {
                self.keep_condition(k, &f, d.values.len())?;
            }
            return Ok(Some(f));
        }
        let none = super::FCtx::default();
        let domain = self.values_codes(domain_fc.unwrap_or(&none), c, blank_row)?;
        self.tick(domain.len())?;
        // (read here, for the threads that compare them)
        if !d.values.ready() {
            return Ok(None);
        }
        // (texts searched together, when most of them are asked for)
        let together = p.holding().is_some_and(|(find, _)| find.is_sought())
            && d.values.by_parts()
            && domain.len() >= d.values.len() / 4;
        let Some(kept) = self.look(&on, s, || {
            let all = match together {
                true => Some(allowed(&p, &d)?),
                false => None,
            };
            held(domain.len(), |i| {
                let code = domain.get(i).copied().unwrap_or(0) as usize;
                match &all {
                    Some(all) if !d.values.is_blank(code) => all.get(code).copied(),
                    _ => p.holds_code(&d.values, code),
                }
            })
        }) else {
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

    /// The filter that keeps the texts `p` wants of `c`, looked up in the index of its values when an earlier
    /// question made it (`TREATAS`, a slicer): making it takes longer than comparing them all once.
    fn texts_looked_up(&mut self, p: &P, c: ColId, d: &ColData) -> Result<Option<super::Filter>, Fail> {
        let Some((texts, _)) = p.texts_wanted() else {
            return Ok(None);
        };
        // (a blank is equal to an empty text)
        // (another type than a text is an error of the comparison, told where each value is judged)
        if !d.values.texts() || texts.iter().any(|t| t.is_empty()) {
            return Ok(None);
        }
        // (a few are looked for once, and what was found is kept: the list behind a chart asks for the same one)
        if d.derived.get().index.get().is_none()
            && (texts.len() > FEW_WANTED.get() || d.look_for(&texts, &self.text_keys()).is_none())
        {
            return Ok(None);
        }
        let mut codes = Vec::with_capacity(texts.len());
        for t in texts {
            codes.extend(self.code_of(c, &V::Text(t.to_string()))?);
        }
        self.codes_filter(c, &codes).map(Some)
    }

    /// The filter that keeps the codes `allowed` of `c`.
    pub(super) fn filter_allowing(&mut self, c: ColId, allowed: Vec<bool>) -> Result<super::Filter, Fail> {
        let part = |t: &[bool]| usize::from(t.iter().fold(0u8, |n, x| n.wrapping_add(u8::from(*x))));
        if allowed.chunks(128).map(part).sum::<usize>() == 1
            && let Some(one) = allowed.iter().position(|a| *a)
            && let Ok(one) = u32::try_from(one)
        {
            return self.codes_filter(c, &[one]);
        }
        Ok(super::Filter {
            table: self.col_table(c)?,
            cols: Arc::new(vec![c]),
            kind: super::FKind::Codes(Arc::new(allowed)),
        })
    }

    /// Whether the row condition `e`, which reads the one column `c` of `t`, holds for the value of each code of
    /// `c` (the blank's among them, whether a row holds it or not); `None`: another way.
    pub(super) fn codes_holding(
        &mut self,
        t: TabId,
        c: ColId,
        e: &Expr,
        s: &Scope,
    ) -> Result<Option<Vec<bool>>, Fail> {
        let d = self.col(c)?;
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
            let kept = eng.look(&on, s, || {
                let mut kept = allowed(&p, &d)?;
                if p.holds(0, &BLANK).ok()? {
                    for c in d.blank_codes() {
                        if let Some(k) = kept.get_mut(c) {
                            *k = true;
                        }
                    }
                }
                Some(kept)
            });
            Ok(kept)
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
        // (numbers told apart as they were numbered, texts as they are stored: no key is made of any)
        let keys = self.text_keys();
        if d.values.are_keys(&keys) {
            return Ok(*dv.keys.once(|| d.values.present()));
        }
        let _hashes = self.charge_bytes(
            &|| "the keys of a column's values".into(),
            d.values
                .len()
                .saturating_mul(size_of::<u64>())
                .saturating_add(bicraft_scan::pool::sort_bytes::<u64>(d.values.len())),
        )?;
        self.tick(d.values.len())?;
        let mut hashes = d.values.each(|v| {
            // (0: a blank)
            super::Key::related(v, &keys).map_or(0u64, |k| {
                let mut h = std::hash::DefaultHasher::new();
                k.hash(&mut h);
                h.finish().max(1)
            })
        });
        bicraft_scan::pool::sort(&mut hashes);
        let blanks = hashes.partition_point(|h| *h == 0);
        let different = hashes.get(blanks..).unwrap_or_default().chunk_by(|a, b| a == b);
        Ok(*dv.keys.once(|| different.count()))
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
    /// Texts looked for in a column's, those of a part read together ([`allowed`]).
    pub(super) static SEARCHED_TOGETHER: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Lists of values made by comparing each text with a few where it is, as a language tells them apart.
    pub(super) static TOLD_IN_PLACE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Conditions looked at value by value to filter a column (tests).
    static CONDITIONS_MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Conditions compared with the values where they are stored, a block at a time ([`allowed`]).
    pub(super) static ALL_COMPARED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Numbers whose codes were told by the scale of their column's ids (tests).
    static BY_SCALE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many times the codes of numbers were told by a scale on this thread (tests).
#[cfg(test)]
pub(super) fn told_by_a_scale() -> usize {
    BY_SCALE.with(std::cell::Cell::get)
}

/// How many filters were made of conditions so far on this thread (tests).
#[cfg(test)]
pub(super) fn conditions_made() -> usize {
    CONDITIONS_MADE.with(std::cell::Cell::get)
}

#[cfg(test)]
#[path = "preview_eval_pred_tests.rs"]
mod tests;
