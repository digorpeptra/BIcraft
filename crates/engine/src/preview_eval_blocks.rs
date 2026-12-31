//! Row expressions evaluated by blocks of rows on the worker pool (`docs/dev/storage-engine.md`, "Row
//! expressions by blocks"): the body of `SUMX(Sales, Sales[Qty] * (Sales[Price] -
//! RELATED(Product[Cost])))`, the condition of `FILTER(Sales, Sales[Amount] * Sales[Qty] >
//! MAX(…))`, when they read too many different values to be evaluated once per combination.
//!
//! Role: evaluate dax-expression row (fast-path)
//!
//! The expression becomes a [`Program`]: a list of operations, each over the values the earlier
//! ones left for a block of rows. What it computes is the evaluator's own, value by value:
//!
//! - the operators are the evaluator's functions ([`arith`], [`divide`], [`cmp`]…) on the same
//!   values, with a direct form for two numbers only where it is the same operation;
//! - a column is a table of its values by code; a part that reads one column and holds something
//!   else (a text function, `YEAR`) is evaluated by the evaluator once per value of the column; a
//!   part that reads no row (`MAX('Date'[Date])`) once;
//! - an error is a value ([`P::Err`]) that a branch not taken drops, as the evaluator never meets
//!   it there. A row whose result is one gives up: the general path runs, and reports it or not
//!   as before.
//!
//! Whole numbers a double may not hold (`V::Whole`) are values ([`P::Whole`]) that columns hold, that
//! `+`, `-`, `*` and a sign give by the types of their sides, as the evaluator types them, that branches
//! choose and iterators aggregate. Any other function that meets one, or gives one, is left to the
//! general path, which knows more of its arguments.
//!
//! A measure's values by a key of the row (`preview_eval_keyed.rs`) are a column too, under a name of
//! ours.
//!
//! Texts are values by their place among those the program holds (literals, a column's values) or
//! among those a block makes ([`Work::made`]): they are chosen (`IF`, `SWITCH`), joined (`&`) and
//! compared; any other operation on one fails here, and anything not listed in
//! [`Engine::lower_form`] is left to the general path. Texts as a column stores them, which a
//! constant matches in its own way, are compared by the evaluator, once per value.
//!
//! **Iterators** ([`Engine::iterate_blocks`], [`Engine::grouped_blocks`]). The values are computed
//! on the pool. Those of one kind ([`Way`]) are added there too: Currency and whole numbers as they are,
//! decimal numbers without an error but the last rounding ([`scan::RealSum`]). The others are dealt out by
//! cell, each cell added by one thread, or, where the order does not matter (counts, extremes), each task adds
//! its own rows and the few cells of the tasks are added together ([`Cell::merge`]). A sum has the bits the
//! evaluator's has, on any number of threads.

use bicraft_env::seams::Seam;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering as Atomic};
use std::sync::{Arc, Mutex};

use bicraft_dax::ast::Expr;
use bicraft_locale::Locale;
use bicraft_locale::collation::TextOrder;
use bicraft_model::DataType;
use bicraft_scan as scan;
use bicraft_scan::pool::Once as _;

use super::super::currency::Kind;
use super::super::once::{Bound, inside};
use super::super::pred::{Cmp, cmp};
use super::super::tables::{alternate, as_type, chooses, chooses_within};
use super::super::text::MAX_TEXT;
use super::super::textof::TextOf;
use super::super::{
    Bind, INTERVALS, abs_int_sign, arith, as_num, currency, date_diff, date_part, divide, iterate_agg,
    keyword, least_or_greatest, math, mean, negate, order_vals, round, shift_month, text, text_of, timed_out,
    truth, whole,
};
use super::iterx::KPart;
use super::keyed::{ours, own_function};
use super::{
    Acc, Agg, ColData, ColId, Combos, Engine, Entry, EntryKey, Env, FCtx, Fail, Lut, NONE, PredSet, RelKey,
    Scope, Tab, TabId, V, folds, internal, numbered, rel_key,
};
use crate::preview::store::Flat;
use crate::preview::{bound, limit, seam};

#[path = "preview_eval_vectors.rs"]
pub(in crate::preview::general) mod vectors;

#[path = "preview_eval_blocks_held.rs"]
mod held;
use held::Held;
#[cfg(test)]
pub(in crate::preview::general) use held::{AS_READ, held_hits};
#[path = "preview_eval_blocks_placed.rs"]
mod placed;
#[path = "preview_eval_blocks_typed.rs"]
mod typed;
use typed::{Reg, Typed, is_blank};

/// Rows of a block.
const BLOCK: usize = 1024;

/// Rows of a task.
const CHUNK: Seam = seam("blocks::CHUNK", 1 << 16, 512).of(4);

/// Rows of a task whose values are held, waiting to be added in order.
const HELD_ROWS: Seam = seam("blocks::HELD_ROWS", 1 << 14, 1 << 6).of(16);

/// Tasks whose values are held at once.
const WINDOW: Seam = seam("blocks::WINDOW", 64, 3).among(&[1, 2, 3, 5, 64]);

/// Most lists the cells are dealt out to, each added by one thread.
const LISTS: usize = 16;

/// Most cells each task adds for itself first.
const FEW_CELLS: Seam = seam("blocks::FEW_CELLS", 256, 4);

/// Fewest rows evaluated this way.
const MIN_ROWS: Seam = seam("blocks::MIN_ROWS", 4096, 4);

/// Combinations of values up to which the evaluator can evaluate an iterator's body once for each,
/// where it cannot be evaluated by blocks.
pub(super) const MAX_COMBOS: usize = 1 << 22;

/// Rows per combination of values that make evaluating a body once for each, weighed by its rows,
/// cost less than evaluating it by blocks in every row (measured on 1 M rows: 64,000 combinations take
/// 12 ms for one cell and 140 ms for 750, the blocks 5 and 10; 30,000 for ten cells 22 ms, the blocks 5). It
/// changes no answer: sums are exact both ways.
const ROWS_PER_COMBO: Seam = Seam::new("blocks::ROWS_PER_COMBO", 128);

/// The same for one cell, each combination of which is weighed once.
const ROWS_PER_COMBO_OF_A_CELL: Seam = Seam::new("blocks::ROWS_PER_COMBO_OF_A_CELL", 32);

/// Combinations a body is evaluated once for each of, whatever the rows.
const FEW_COMBOS: usize = limit(2048, 64);

/// Most combinations of the values a body reads, over a table of `rows` rows, evaluated once each for the cells
/// of a grouping.
pub(super) fn most_combos(rows: usize) -> usize {
    (rows / ROWS_PER_COMBO.get()).clamp(FEW_COMBOS, MAX_COMBOS)
}

/// [`most_combos`] for one cell.
pub(super) fn most_combos_of_a_cell(rows: usize) -> usize {
    (rows / ROWS_PER_COMBO_OF_A_CELL.get()).clamp(FEW_COMBOS, MAX_COMBOS)
}

/// Most values a condition is judged once for each of, over a table of `rows` rows, before the rows are
/// read: past them it is computed with the rows, on vectors (`preview_eval_vectors.rs`).
fn most_judged(rows: usize) -> usize {
    let beside = ROWS_PER_JUDGED
        .get()
        .saturating_mul(scan::configured_threads().max(1));
    (rows / beside).clamp(FEW_COMBOS, MAX_COMBOS)
}

/// Rows each thread computes on vectors while one judges a value, about.
const ROWS_PER_JUDGED: Seam = Seam::new("blocks::ROWS_PER_JUDGED", 16);

/// Most values of a column of texts, or texts of a part of the expression, that a program holds.
const MAX_PART_VALUES: usize = 1 << 16;

/// Values of a column up to which a part of the expression is evaluated for each, whatever the rows
/// asked for; past them, once the rows asked for are as many ([`Engine::lower_by_value`]).
const FEW_PART_VALUES: Seam = seam("blocks::FEW_PART_VALUES", 1 << 16, 16);

/// Most values of a column a part of the expression is evaluated for, unless it is computed from the values where
/// they are stored ([`Engine::is_of_one`]).
const MAX_LARGE_PART: usize = 1 << 22;

/// Most parts whose values the programs of an evaluation share.
const MAX_PARTS: Seam = Seam::new("blocks::MAX_PARTS", 64);

/// Most columns whose values the programs of an evaluation share, and most values of one.
const MAX_SHARED: Seam = Seam::new("blocks::MAX_SHARED", 8);
const MAX_SHARED_VALUES: Seam = Seam::new("blocks::MAX_SHARED_VALUES", 1 << 20);

/// Most operations of a program.
const MAX_OPS: usize = 256;

/// Cells whose sums no cache holds: when they are as many as the rows, each row waits for its own.
const SCATTERED: Seam = Seam::new("blocks::SCATTERED", 1 << 21);

/// Most cells computed together.
const MAX_CELLS: Seam = Seam::new("blocks::MAX_CELLS", 1 << 20);

/// Largest Currency value (in units) a double holds with its fourth decimal: up to it, a value
/// converted to a double and back is itself.
const SMALL: u64 = 1 << 52;

/// A value of an expression in a row.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum P {
    #[default]
    Blank,
    Num(f64),
    /// A whole number a double may not hold.
    Whole(i64),
    Cur(i64),
    Date(f64),
    Bool(bool),
    /// A text, by its place: among [`Program::texts`], then [`Work::made`].
    Text(u32),
    /// Its evaluation fails.
    Err,
}

impl P {
    /// `None`: a text, or a whole number a double may not hold.
    fn of(v: &V) -> Option<P> {
        Some(match v {
            V::Blank => P::Blank,
            V::Num(x) => P::Num(*x),
            V::Cur(n) => P::Cur(*n),
            V::Date(x) => P::Date(*x),
            V::Bool(b) => P::Bool(*b),
            V::Text(_) | V::Whole(_) | V::Large(_) => return None,
        })
    }

    /// [`P::of`], or a whole number a double may not hold.
    fn held(v: &V) -> Option<P> {
        match v {
            V::Whole(n) => Some(P::Whole(*n)),
            v => P::of(v),
        }
    }

    /// [`P::v`], or a whole number a double may not hold.
    fn any(self) -> Option<V> {
        match self {
            P::Whole(n) => Some(V::Whole(n)),
            p => p.v(),
        }
    }

    /// `None`: an error, a text ([`Program::value`]), or a whole number a double may not hold, which
    /// only what asks for it takes ([`P::any`]).
    fn v(self) -> Option<V> {
        Some(match self {
            P::Blank => V::Blank,
            P::Num(x) => V::Num(x),
            P::Cur(n) => V::Cur(n),
            P::Date(x) => V::Date(x),
            P::Bool(b) => V::Bool(b),
            P::Whole(_) | P::Text(_) | P::Err => return None,
        })
    }

    fn from(r: Result<V, Fail>) -> P {
        r.ok().and_then(|v| P::of(&v)).unwrap_or(P::Err)
    }

    /// `f` of its value.
    fn map(self, f: impl Fn(&V) -> Result<V, Fail>) -> P {
        self.v().map_or(P::Err, |v| P::from(f(&v)))
    }

    /// [`Op::As`]; the largest ones as [`as_type`] has them.
    #[inline]
    fn given_as(self, amount: bool) -> P {
        // (whole numbers whose units a double holds)
        const SMALL: f64 = 1.0e11;
        match (self, amount) {
            (P::Num(_), false) | (P::Cur(_), true) | (P::Blank | P::Err, _) => self,
            (P::Cur(n), false) => P::Num(currency::to_f64(n)),
            (P::Num(x), true) if x.fract() == 0.0 && x.abs() < SMALL => P::Cur((x * currency::SCALE) as i64),
            (_, true) => self.map(|v| Ok(as_type(v, DataType::Int64, DataType::Decimal))),
            (_, false) => self.map(|v| Ok(as_type(v, DataType::Int64, DataType::Double))),
        }
    }

    /// `f` of both values.
    fn with(self, o: P, f: impl Fn(&V, &V) -> Result<V, Fail>) -> P {
        match (self.v(), o.v()) {
            (Some(a), Some(b)) => P::from(f(&a, &b)),
            _ => P::Err,
        }
    }

    /// As a condition; `None`: an error.
    fn truth(self) -> Option<bool> {
        match self {
            P::Bool(b) => Some(b),
            P::Blank => Some(false),
            p => truth(&p.v()?).ok(),
        }
    }

    /// The number a comparison takes it for; `None`: another kind, or an error.
    fn number(self) -> Option<f64> {
        match self {
            P::Blank => Some(0.0),
            P::Num(x) | P::Date(x) => Some(x),
            P::Cur(n) => Some(currency::to_f64(n)),
            P::Whole(_) | P::Bool(_) | P::Text(_) | P::Err => None,
        }
    }
}

/// The types of the sides of an operator by their expressions, as the evaluator asks for them
/// ([`Engine::kind_in`]).
type Sides = (Option<Kind>, Option<Kind>);

/// `a op b` as the evaluator computes it.
fn arithmetic(op: &str, a: P, b: P, of: Sides) -> P {
    let (Some(a), Some(b)) = (a.any(), b.any()) else {
        return P::Err;
    };
    let r = arith(op, &a, &b, |left| if left { of.0 } else { of.1 });
    r.ok().and_then(|v| P::held(&v)).unwrap_or(P::Err)
}

/// [`currency::times`], with no call for the values and the results that are far from the largest.
fn times(n: i64, x: f64) -> Option<i64> {
    let y = n as f64 * x;
    if n.unsigned_abs() < SMALL / 2 && y.abs() < (SMALL / 2) as f64 {
        // (below 2^52 the whole part and what is left of it are exact)
        let whole = y as i64;
        let rest = y - whole as f64;
        return whole.checked_add(i64::from(rest >= 0.5) - i64::from(rest <= -0.5));
    }
    currency::times(n, x)
}

fn small(n: i64) -> bool {
    n.unsigned_abs() < SMALL
}

#[derive(Debug, Clone, Copy)]
enum Ar {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
}

impl Ar {
    fn of(op: &str) -> Option<Ar> {
        Some(match op {
            "+" => Ar::Add,
            "-" => Ar::Sub,
            "*" => Ar::Mul,
            "/" => Ar::Div,
            "^" => Ar::Pow,
            _ => return None,
        })
    }

    /// Whether the types of its sides may change its result.
    fn typed(self) -> bool {
        matches!(self, Ar::Add | Ar::Sub | Ar::Mul)
    }
}

fn add(a: P, b: P, of: Sides) -> P {
    match (a, b) {
        (P::Num(x), P::Num(y)) if !whole::is_past(x + y) => P::Num(x + y),
        (P::Cur(x), P::Cur(y)) if small(x) && small(y) => P::Cur(x.saturating_add(y)),
        _ => arithmetic("+", a, b, of),
    }
}

fn sub(a: P, b: P, of: Sides) -> P {
    match (a, b) {
        (P::Num(x), P::Num(y)) if !whole::is_past(x - y) => P::Num(x - y),
        (P::Cur(x), P::Cur(y)) if small(x) && small(y) => P::Cur(x.saturating_sub(y)),
        _ => arithmetic("-", a, b, of),
    }
}

fn mul(a: P, b: P, of: Sides) -> P {
    match (a, b) {
        (P::Num(x), P::Num(y)) if !whole::is_past(x * y) => P::Num(x * y),
        (P::Cur(n), P::Num(y)) | (P::Num(y), P::Cur(n)) if small(n) => times(n, y).map_or(P::Err, P::Cur),
        // (two Currency values make a decimal number)
        (P::Cur(x), P::Cur(y)) => P::Num(currency::to_f64(x) * currency::to_f64(y)),
        (P::Blank, P::Num(_) | P::Cur(_) | P::Blank) | (P::Num(_) | P::Cur(_), P::Blank) => P::Blank,
        _ => arithmetic("*", a, b, of),
    }
}

fn div(a: P, b: P, of: Sides) -> P {
    match (a, b) {
        (P::Num(x), P::Num(y)) => P::Num(x / y),
        _ => arithmetic("/", a, b, of),
    }
}

fn compare(lang: TextOrder, op: Cmp, a: P, b: P) -> P {
    // (two amounts by their ten-thousandths: a double does not tell the largest apart)
    if !matches!(op, Cmp::StrictEq)
        && !matches!((a, b), (P::Cur(_), P::Cur(_)))
        && let (Some(x), Some(y)) = (a.number(), b.number())
    {
        // (nothing holds with a NaN but that they differ, as [`Cmp::holds`])
        return P::Bool(match op {
            Cmp::Eq | Cmp::StrictEq => x == y,
            Cmp::Ne => x != y,
            Cmp::Lt => x < y,
            Cmp::Le => x <= y,
            Cmp::Gt => x > y,
            Cmp::Ge => x >= y,
        });
    }
    a.with(b, |a, b| cmp(lang, op, a, b).map(V::Bool))
}

/// Most equal rows whose values are added one by one.
const MAX_EQUAL: u32 = 64;

/// Iterator `f` over `times` rows of the one value `x`, as the evaluator gives it.
fn iterate_one(lang: TextOrder, f: &'static str, times: u32, x: P) -> P {
    match (f, x) {
        (_, P::Blank | P::Err) => x,
        ("SUMX" | "AVERAGEX", P::Num(x)) if times == 1 => P::Num(0.0 + x),
        ("SUMX" | "AVERAGEX", P::Cur(_)) if times == 1 => x,
        ("MINX" | "MAXX", P::Num(_) | P::Cur(_) | P::Date(_)) => x,
        // (a sum that may be a whole number a double does not hold)
        ("SUMX" | "AVERAGEX", P::Num(x))
            if whole::is_past(x * f64::from(times)) && whole::of_f64(x).is_some() =>
        {
            P::Err
        }
        _ if times <= MAX_EQUAL => x.map(|v| iterate_agg(lang, f, vec![v.clone(); times as usize])),
        _ => P::Err,
    }
}

/// A function of the evaluator of one value or two, given its name.
pub(in crate::preview::general) type One = fn(&str, &V) -> Result<V, Fail>;
pub(in crate::preview::general) type Two = fn(&str, &V, &V) -> Result<V, Fail>;

/// The function `up` of one value.
pub(in crate::preview::general) fn of_one(up: &str) -> Option<(&'static str, One)> {
    let known: [(&[&'static str], One); 5] = [
        (&["SQRT"], |_, v| text::sqrt(v)),
        (&["HOUR", "MINUTE", "SECOND"], text::time_part),
        (&["YEAR", "MONTH", "DAY", "QUARTER"], date_part),
        (&["EXP"], |_, v| math::exp(v)),
        (&["LN", "LOG10", "LOG"], math::log_of),
    ];
    known
        .into_iter()
        .find_map(|(names, f)| Some((*names.iter().find(|n| **n == up)?, f)))
}

/// The function `up` of two values.
pub(in crate::preview::general) fn of_two(up: &str) -> Option<(&'static str, Two)> {
    let known: [(&[&'static str], Two); 7] = [
        (&["POWER"], |_, a, b| text::power(a, b)),
        (&["MOD"], |_, a, b| text::modulo(a, b, None)),
        (&["TRUNC", "ROUNDUP", "ROUNDDOWN"], text::round_towards),
        (&["LOG"], math::log_in),
        (&["QUOTIENT"], math::quotient),
        (&["CEILING", "FLOOR", "ISO.CEILING", "MROUND"], math::to_multiple),
        (&["EDATE", "EOMONTH"], shift_month),
    ];
    known
        .into_iter()
        .find_map(|(names, f)| Some((*names.iter().find(|n| **n == up)?, f)))
}

/// An operation over the results of earlier ones (their places in the program).
#[derive(Debug, Clone, Copy)]
enum Op {
    /// The values of a [`Leaf`].
    Leaf(usize),
    Const(P),
    Arith(Ar, usize, usize, Sides),
    Cmp(Cmp, usize, usize),
    /// `&&` and `||`: the right side counts in the rows that reach it.
    And(usize, usize),
    Or(usize, usize),
    /// `AND`: both sides count (`OR` stops at the first TRUE, as `||`).
    BothAnd(usize, usize),
    Not(usize),
    Neg(usize),
    If(usize, usize, usize),
    /// `DIVIDE(a, b, alternate)`.
    Divide(usize, usize, usize),
    IsBlank(usize),
    /// The first when it is not blank, else the second.
    Coalesce(usize, usize),
    /// `ABS`, `INT` or `SIGN`.
    Whole(&'static str, usize),
    Round(usize, usize),
    /// `MIN` (`true`) or `MAX` of two values, with the types of their expressions.
    Extreme(bool, usize, usize, Sides),
    /// Whether a case of `SWITCH` (the second) is its value (the first).
    Case(usize, usize),
    /// The second, once the first (a variable) is evaluated.
    After(usize, usize),
    /// `SUMX`, `AVERAGEX`… over that many rows of one value.
    Iterate(&'static str, u32, usize),
    /// The value as an amount (`true`) or a decimal number, the type of an expression it is one result of.
    As(bool, usize),
    /// Another function of one value or two.
    One(&'static str, One, usize),
    Two(&'static str, Two, usize, usize),
    /// `&`, or `CONCATENATE`.
    Join(usize, usize),
    /// A function of a text ([`Program::functions`]).
    Text(usize, usize),
}

/// A function of one text, as [`Engine::text_function`] computes it, on any thread.
#[derive(Debug)]
enum OfText {
    With(TextOf),
    /// `VALUE`, in the language of the model.
    Value(&'static Locale),
}

impl OfText {
    fn of(&self, v: &V) -> Result<V, Fail> {
        match self {
            OfText::With(f) => f.of(v),
            OfText::Value(loc) => text::value_of(v, loc),
        }
    }
}

/// A column read: its place in [`Program::cols`] and the value of each of its codes.
struct Leaf {
    col: usize,
    vals: Arc<Table>,
}

/// The values of a column, read by the codes of another through a lookup or by its own, that the
/// programs of an evaluation share: each cell makes one of its own.
#[derive(Debug)]
pub(in crate::preview::general) struct Shared {
    of: Arc<ColData>,
    by: Option<Arc<Lut>>,
    vals: Arc<Table>,
}

/// A part of an expression that reads one column, in the programs of an evaluation: `HOUR(T[at])` has one
/// value for each of `T[at]`, the same in every cell.
#[derive(Debug)]
pub(in crate::preview::general) struct Part {
    /// The rows it was asked for so far.
    asked: usize,
    /// Its values, once evaluated.
    vals: Option<Arc<Table>>,
    /// They are too many texts to hold.
    never: bool,
}

/// A value by code. A column of numbers (Currency) or blanks takes half the memory, which is read
/// at random.
#[derive(Debug)]
enum Table {
    Flat(Arc<Flat>),
    Any(Vec<P>),
    /// The number of each row, for a column with nearly as many values as rows ([`Source::Rows`]),
    /// and whether some row may have none.
    Rows(Arc<scan::RealValues>, bool),
    /// The whole number or the amount of each row, for such a column too ([`Source::Rows`]).
    Held(Held),
}

/// What stands for a blank among the numbers of a [`Flat`], a NaN no computation gives, and among its
/// Currency amounts, one no column holds.
const BLANK_BITS: u64 = 0x7FF4_B1A2_0000_0001;
const BLANK_UNITS: i64 = i64::MIN;

impl Table {
    /// Whether its values are doubles or blanks, none of them a whole number that no double holds.
    fn doubles(&self) -> bool {
        match self {
            Table::Flat(f) => !f.cur,
            Table::Rows(..) => true,
            Table::Held(h) => !h.cur,
            Table::Any(_) => false,
        }
    }

    /// Bytes of its values.
    fn bytes(&self) -> usize {
        match self {
            Table::Flat(f) => f.bits.len().saturating_mul(size_of::<u64>()),
            Table::Any(v) => v.len().saturating_mul(size_of::<P>()),
            Table::Rows(v, _) => v.bytes(),
            Table::Held(h) => h.of.bytes(),
        }
    }

    fn of(vals: Vec<P>) -> Table {
        match vectors::flat_values(&vals) {
            Some(f) => Table::Flat(Arc::new(f)),
            None => Table::Any(vals),
        }
    }

    fn read(&self, codes: &[u32], out: &mut Vec<P>) {
        match self {
            // (a loop for each type)
            Table::Flat(f) => {
                let value = |c: &u32, cur: bool| {
                    let bits = f.bits.get(*c as usize);
                    bits.map_or(P::Blank, |b| vectors::value_of(*b, cur))
                };
                if f.cur {
                    out.extend(codes.iter().map(|c| value(c, true)));
                } else {
                    out.extend(codes.iter().map(|c| value(c, false)));
                }
            }
            Table::Rows(v, _) => {
                let v = v.by_rows();
                let of = |r: &u32| v.get(*r as usize).copied().and_then(scan::RealValues::present);
                out.extend(codes.iter().map(|r| of(r).map_or(P::Blank, P::Num)));
            }
            Table::Held(h) => {
                let mut ids = Vec::new();
                h.ids(codes, &mut ids);
                out.extend(ids.iter().map(|id| h.of_id(*id)));
            }
            Table::Any(v) => {
                out.extend(
                    codes
                        .iter()
                        .map(|c| v.get(*c as usize).copied().unwrap_or(P::Blank)),
                );
            }
        }
    }
}

/// What the leaves of a program find their values by.
enum Source {
    /// The codes of a column.
    Codes(Arc<ColData>),
    /// The rows' own numbers ([`Table::Rows`], [`Table::Held`]).
    Rows,
}

impl Source {
    /// Adds what finds the values of `rows` to `out`.
    fn of_rows(&self, rows: &[u32], out: &mut Vec<u32>) {
        match self {
            Source::Rows => out.extend_from_slice(rows),
            Source::Codes(d) => {
                let col = d.codes.col();
                out.extend(rows.iter().map(|r| col.get(*r as usize)));
            }
        }
    }
}

/// A row expression as operations over blocks of rows; the last one gives its value.
pub(in crate::preview::general) struct Program {
    cols: Vec<Source>,
    leaves: Vec<Leaf>,
    ops: Vec<Op>,
    /// The texts its constants and leaves hold.
    texts: Vec<String>,
    lang: TextOrder,
    /// Its operations when each gives values of one kind.
    typed: Option<Typed>,
    /// It holds a value read in the filter context, not only literals, variables and columns.
    pub(in crate::preview::general) contextual: bool,
    /// About how many rows it is made for.
    rows: usize,
    /// Its functions of texts, when it is the program of a part ([`Engine::values_of_part`]): each of
    /// their rows makes a text.
    functions: Option<Vec<OfText>>,
    /// Its values are whole numbers, by its expression.
    whole: bool,
}

/// What a worker reuses from block to block.
#[derive(Default)]
struct Work {
    unpacked: Vec<u32>,
    /// The codes of the block's rows, by column.
    codes: Vec<Vec<u32>>,
    /// The results of the operations.
    regs: Vec<Vec<P>>,
    /// The results of the operations of numbers, and whether they are those of this block.
    numbers: Vec<Reg>,
    typed: bool,
    /// The texts made in the block.
    made: Vec<String>,
}

impl Work {
    /// The values of the block's rows.
    fn values(&self) -> &[P] {
        self.regs.last().map_or(&[], Vec::as_slice)
    }

    /// Those of a block of [`Program::typed`].
    fn typed(&self) -> Option<&Reg> {
        self.numbers.last().filter(|_| self.typed)
    }
}

impl Program {
    /// Its values in `k` rows whose codes `read` gives, by column, in `w`.
    fn run(&self, k: usize, w: &mut Work, read: impl Fn(&Source, &mut Vec<u32>, &mut Vec<u32>)) {
        self.read(w, read);
        self.compute(k, w);
    }

    /// The codes `read` gives, by column, in `w`.
    fn read(&self, w: &mut Work, read: impl Fn(&Source, &mut Vec<u32>, &mut Vec<u32>)) {
        w.codes.resize_with(self.cols.len(), Vec::new);
        for (d, codes) in self.cols.iter().zip(&mut w.codes) {
            codes.clear();
            read(d, &mut w.unpacked, codes);
        }
    }

    /// Its values in the `k` rows whose codes `w` holds.
    fn compute(&self, k: usize, w: &mut Work) {
        w.regs.resize_with(self.ops.len(), Vec::new);
        w.made.clear();
        for (i, op) in self.ops.iter().enumerate() {
            let Some((done, [out, ..])) = w.regs.split_at_mut_checked(i) else {
                return;
            };
            out.clear();
            match *op {
                Op::Join(a, b) => self.join(a, b, done, &mut w.made, out),
                Op::Text(f, a) => self.of_text(f, a, done, &mut w.made, out),
                Op::Cmp(op, a, b) => {
                    let at = |i: usize| done.get(i).map_or(&[][..], Vec::as_slice);
                    let two = at(a).iter().zip(at(b));
                    out.extend(two.map(|(x, y)| self.compare(op, *x, *y, &w.made)));
                }
                Op::Case(v, c) => {
                    let at = |i: usize| done.get(i).map_or(&[][..], Vec::as_slice);
                    out.extend(at(v).iter().zip(at(c)).map(|(v, c)| match (*v, *c) {
                        (P::Err, _) | (_, P::Err) => P::Err,
                        (P::Blank, c) => P::Bool(c == P::Blank),
                        (_, P::Blank) => P::Bool(false),
                        (v, c) => self.compare(Cmp::Eq, v, c, &w.made),
                    }));
                }
                op => self.step(op, k, &w.codes, done, out),
            }
        }
    }

    /// The text of place `i`.
    fn text<'t>(&'t self, i: u32, made: &'t [String]) -> Option<&'t str> {
        let i = i as usize;
        let own = self
            .texts
            .get(i)
            .or_else(|| made.get(i.checked_sub(self.texts.len())?));
        own.map(String::as_str)
    }

    /// The value `p` of a block whose texts are `made`; `None`: an error.
    fn value(&self, p: P, made: &[String]) -> Option<V> {
        match p {
            P::Text(i) => self.text(i, made).map(|t| V::Text(t.to_string())),
            p => p.any(),
        }
    }

    fn compare(&self, op: Cmp, a: P, b: P, made: &[String]) -> P {
        if !matches!(a, P::Text(_)) && !matches!(b, P::Text(_)) {
            return compare(self.lang, op, a, b);
        }
        if let (P::Text(x), P::Text(y)) = (a, b)
            && self.text(x, made) == self.text(y, made)
        {
            return P::Bool(matches!(op, Cmp::Eq | Cmp::StrictEq | Cmp::Le | Cmp::Ge));
        }
        match (self.value(a, made), self.value(b, made)) {
            (Some(a), Some(b)) => cmp(self.lang, op, &a, &b).map_or(P::Err, P::Bool),
            _ => P::Err,
        }
    }

    /// The texts of `a` and `b` joined, in each row.
    fn join(&self, a: usize, b: usize, done: &[Vec<P>], made: &mut Vec<String>, out: &mut Vec<P>) {
        let at = |i: usize| done.get(i).map_or(&[][..], Vec::as_slice);
        for (a, b) in at(a).iter().zip(at(b)) {
            // (a date is written in the language of the evaluation, which a worker does not know)
            let joined = match (*a, *b) {
                (P::Blank, P::Blank) => Some(P::Blank),
                (P::Date(_), _) | (_, P::Date(_)) => None,
                (a, b) => self.value(a, made).zip(self.value(b, made)).and_then(|(a, b)| {
                    let t = text_of(&a) + &text_of(&b);
                    let place = self.texts.len().checked_add(made.len())?;
                    let place = u32::try_from(place).ok().filter(|_| t.len() <= MAX_TEXT)?;
                    made.push(t);
                    Some(P::Text(place))
                }),
            };
            out.push(joined.unwrap_or(P::Err));
        }
    }

    /// The function `f` of the text of `a`, in each row.
    fn of_text(&self, f: usize, a: usize, done: &[Vec<P>], made: &mut Vec<String>, out: &mut Vec<P>) {
        let f = self.functions.as_ref().and_then(|of| of.get(f));
        for a in done.get(a).map_or(&[][..], Vec::as_slice) {
            let v = match *a {
                // (written in the language of the evaluation, as in [`Program::join`])
                P::Date(_) => None,
                a => self.value(a, made).zip(f).and_then(|(v, f)| f.of(&v).ok()),
            };
            out.push(match v {
                Some(V::Text(t)) => match u32::try_from(self.texts.len().saturating_add(made.len())) {
                    Ok(place) => {
                        made.push(t);
                        P::Text(place)
                    }
                    Err(_) => P::Err,
                },
                Some(v) => P::of(&v).unwrap_or(P::Err),
                None => P::Err,
            });
        }
    }

    fn step(&self, op: Op, k: usize, codes: &[Vec<u32>], done: &[Vec<P>], out: &mut Vec<P>) {
        let at = |i: usize| done.get(i).map_or(&[][..], Vec::as_slice);
        fn one(a: &[P], out: &mut Vec<P>, f: impl Fn(P) -> P) {
            out.extend(a.iter().map(|x| f(*x)));
        }
        fn two(a: &[P], b: &[P], out: &mut Vec<P>, f: impl Fn(P, P) -> P) {
            out.extend(a.iter().zip(b).map(|(x, y)| f(*x, *y)));
        }
        let logic = |t: Option<bool>| t.map_or(P::Err, P::Bool);
        match op {
            Op::Leaf(l) => {
                let Some(l) = self.leaves.get(l) else { return };
                l.vals.read(codes.get(l.col).map_or(&[][..], Vec::as_slice), out);
            }
            Op::Const(p) => out.resize(k, p),
            Op::Arith(op, a, b, of) => {
                let (a, b) = (at(a), at(b));
                match op {
                    Ar::Add => two(a, b, out, |x, y| add(x, y, of)),
                    Ar::Sub => two(a, b, out, |x, y| sub(x, y, of)),
                    Ar::Mul => two(a, b, out, |x, y| mul(x, y, of)),
                    Ar::Div => two(a, b, out, |x, y| div(x, y, of)),
                    Ar::Pow => two(a, b, out, |x, y| arithmetic("^", x, y, of)),
                }
            }
            Op::And(a, b) => two(at(a), at(b), out, |x, y| match x.truth() {
                Some(true) => logic(y.truth()),
                x => logic(x),
            }),
            Op::Or(a, b) => two(at(a), at(b), out, |x, y| match x.truth() {
                Some(false) => logic(y.truth()),
                x => logic(x),
            }),
            Op::BothAnd(a, b) => two(at(a), at(b), out, |x, y| {
                logic(x.truth().zip(y.truth()).map(|(x, y)| x && y))
            }),
            Op::Not(a) => one(at(a), out, |x| logic(x.truth().map(|x| !x))),
            Op::Neg(a) => one(at(a), out, |x| {
                let v = x.any().and_then(|v| negate(&v).ok());
                v.and_then(|v| P::held(&v)).unwrap_or(P::Err)
            }),
            Op::If(c, a, b) => {
                let sides = at(a).iter().zip(at(b));
                out.extend(at(c).iter().zip(sides).map(|(c, (a, b))| match c.truth() {
                    Some(true) => *a,
                    Some(false) => *b,
                    None => P::Err,
                }));
            }
            Op::Divide(a, b, alt) => {
                let sides = at(a).iter().zip(at(b));
                out.extend(sides.zip(at(alt)).map(|((a, b), alt)| match (*a, *b) {
                    (P::Num(x), P::Num(y)) if y != 0.0 => P::Num(x / y),
                    (a, b) => match a.v().zip(b.v()).map(|(a, b)| divide(&a, &b)) {
                        Some(Ok(Some(v))) => P::of(&v).unwrap_or(P::Err),
                        Some(Ok(None)) => *alt,
                        _ => P::Err,
                    },
                }));
            }
            Op::IsBlank(a) => one(at(a), out, |x| match x {
                P::Err => P::Err,
                x => P::Bool(x == P::Blank),
            }),
            Op::Coalesce(a, b) => two(at(a), at(b), out, |x, y| if x == P::Blank { y } else { x }),
            Op::Whole(f, a) => one(at(a), out, |x| x.map(|v| abs_int_sign(f, v))),
            Op::As(amount, a) => one(at(a), out, |x| x.given_as(amount)),
            Op::Round(a, d) => two(at(a), at(d), out, |x, d| x.with(d, round)),
            Op::Extreme(least, a, b, of) => two(at(a), at(b), out, |x, y| {
                x.with(y, |x, y| {
                    least_or_greatest(least, x, y, |left| if left { of.0 } else { of.1 })
                })
            }),
            Op::After(a, b) => two(at(a), at(b), out, |a, b| if a == P::Err { P::Err } else { b }),
            Op::Iterate(f, times, a) => one(at(a), out, |x| iterate_one(self.lang, f, times, x)),
            Op::One(name, f, a) => one(at(a), out, |x| x.map(|x| f(name, x))),
            Op::Two(name, f, a, b) => two(at(a), at(b), out, |x, y| x.with(y, |x, y| f(name, x, y))),
            // (they read or make texts: [`Program::run`])
            Op::Cmp(..) | Op::Case(..) | Op::Join(..) | Op::Text(..) => {}
        }
    }

    /// Its values in the rows `from + pick` of `picks`, in `w`; `typed`: as numbers when they can be
    /// ([`Work::typed`]).
    fn block(&self, from: usize, picks: &[u32], typed: bool, w: &mut Work) {
        let len = picks.last().map_or(0, |p| (*p as usize).saturating_add(1));
        self.read(w, |of, unpacked, codes| {
            let Source::Codes(d) = of else {
                let row = |p: &u32| u32::try_from(from).unwrap_or(u32::MAX).saturating_add(*p);
                codes.extend(picks.iter().map(row));
                return;
            };
            let col = d.codes.col();
            let all = col.block(from, len, unpacked);
            if picks.len() == len {
                codes.extend_from_slice(all);
            } else {
                codes.extend(picks.iter().map(|p| all.get(*p as usize).copied().unwrap_or(0)));
            }
        });
        w.typed = typed
            && self
                .typed
                .as_ref()
                .is_some_and(|t| t.run(self, picks.len(), &w.codes, &mut w.numbers));
        if !w.typed {
            self.compute(picks.len(), w);
        }
    }

    /// Whether it holds in each of `n` rows, among those of `of` (one more slot, false); `None`: it fails in one.
    fn holds(&self, n: usize, of: Option<&[bool]>) -> Option<Vec<bool>> {
        let mut out = vec![false; n.saturating_add(1)];
        let own = out.get_mut(..n)?;
        let failed = AtomicBool::new(false);
        let truths = self.typed.as_ref().is_some_and(Typed::gives_truths);
        let done = scan::pool::each(own.chunks_mut(CHUNK.get()).collect(), |i, out: &mut [bool]| {
            let mut w = Work::default();
            let mut picks = Vec::with_capacity(BLOCK);
            let first = i.saturating_mul(CHUNK.get());
            for (j, out) in out.chunks_mut(BLOCK).enumerate() {
                let from = first.saturating_add(j.saturating_mul(BLOCK));
                picked(of, from, out.len(), &mut picks);
                self.block(from, &picks, truths, &mut w);
                if let Some(Reg::Truth(v)) = w.typed() {
                    if picks.len() == out.len() && v.len() == out.len() {
                        out.copy_from_slice(v);
                        continue;
                    }
                    for (p, t) in picks.iter().zip(v) {
                        if let Some(o) = out.get_mut(*p as usize) {
                            *o = *t;
                        }
                    }
                    continue;
                }
                for (p, v) in picks.iter().zip(w.values()) {
                    match (v.truth(), out.get_mut(*p as usize)) {
                        (Some(t), Some(o)) => *o = t,
                        _ => failed.store(true, Atomic::Relaxed),
                    }
                }
            }
        });
        (done && !failed.load(Atomic::Relaxed)).then_some(out)
    }

    /// Its values in `rows`; `None`: it fails in one.
    pub(in crate::preview::general) fn values(&self, rows: &[u32]) -> Option<Vec<V>> {
        let of = |rows: &[u32]| -> Option<Vec<V>> {
            let mut w = Work::default();
            let mut out = Vec::with_capacity(rows.len());
            for rows in rows.chunks(BLOCK) {
                self.run(rows.len(), &mut w, |of, _, codes| of.of_rows(rows, codes));
                for v in w.values() {
                    out.push(self.value(*v, &w.made)?);
                }
            }
            Some(out)
        };
        in_tasks(rows, of)
    }

    /// Its value in each of `rows`, `None` where it fails.
    fn values_or_none(&self, rows: &[u32]) -> Option<Vec<Option<V>>> {
        in_tasks(rows, |rows| {
            let mut w = Work::default();
            let mut out = Vec::with_capacity(rows.len());
            for rows in rows.chunks(BLOCK) {
                self.run(rows.len(), &mut w, |of, _, codes| of.of_rows(rows, codes));
                out.extend(w.values().iter().map(|v| self.value(*v, &w.made)));
            }
            Some(out)
        })
    }

    /// The rows of `rows` it holds in; `None`: it fails in one.
    fn kept(&self, rows: &[u32]) -> Option<Vec<u32>> {
        in_tasks(rows, |rows| {
            let mut w = Work::default();
            let mut out = Vec::new();
            for rows in rows.chunks(BLOCK) {
                self.run(rows.len(), &mut w, |of, _, codes| of.of_rows(rows, codes));
                for (r, v) in rows.iter().zip(w.values()) {
                    if v.truth()? {
                        out.push(*r);
                    }
                }
            }
            Some(out)
        })
    }

    /// Its constants, for a cache key: what a program of the same text can differ by.
    pub(in crate::preview::general) fn hash_constants(&self, h: &mut impl Hasher) {
        for op in &self.ops {
            if let Op::Const(p) = op {
                match p {
                    P::Blank => 0u8.hash(h),
                    P::Num(x) => (1u8, x.to_bits()).hash(h),
                    P::Whole(n) => (7u8, n).hash(h),
                    P::Cur(n) => (2u8, n).hash(h),
                    P::Date(x) => (3u8, x.to_bits()).hash(h),
                    P::Bool(b) => (4u8, b).hash(h),
                    P::Err => 5u8.hash(h),
                    P::Text(i) => (6u8, self.text(*i, &[])).hash(h),
                }
            }
        }
    }
}

/// What `of` gives for the shares of `rows`, on the pool, in their order; `None`: one gave none.
fn in_tasks<T: Send>(rows: &[u32], of: impl Fn(&[u32]) -> Option<Vec<T>> + Sync) -> Option<Vec<T>> {
    let tasks: Vec<&[u32]> = rows.chunks(CHUNK.get() / 4).collect();
    let parts = scan::pool::map(tasks.len(), |i| tasks.get(i).and_then(|r| of(r)))?;
    let parts: Vec<Vec<T>> = parts.into_iter().collect::<Option<_>>()?;
    let mut out = Vec::with_capacity(parts.iter().map(Vec::len).sum());
    for mut p in parts {
        out.append(&mut p);
    }
    Some(out)
}

/// `value` of each of `count` cells, on the pool when they are many; `None`: one has none.
fn each_cell(count: usize, value: impl Fn(usize) -> Option<V> + Sync) -> Option<Vec<V>> {
    const PART: usize = 1 << 14;
    if count <= PART {
        return (0..count).map(value).collect();
    }
    let parts = scan::pool::map(count.div_ceil(PART), |i| {
        let from = i.saturating_mul(PART);
        let to = from.saturating_add(PART).min(count);
        (from..to).map(&value).collect::<Option<Vec<V>>>()
    })?;
    let mut out = Vec::with_capacity(count);
    for part in parts {
        out.append(&mut part?);
    }
    Some(out)
}

/// The places in `from..from + len` of the rows `of` holds (all without it).
fn picked(of: Option<&[bool]>, from: usize, len: usize, picks: &mut Vec<u32>) {
    picks.clear();
    let places = 0..u32::try_from(len).unwrap_or(0);
    match of {
        None => picks.extend(places),
        Some(m) => {
            // (each place is written, and kept by moving on: a condition is no branch to foresee)
            let m = m.get(from..).unwrap_or_default();
            picks.resize(len, 0);
            let mut kept = 0usize;
            for (p, k) in places.zip(m) {
                if let Some(at) = picks.get_mut(kept) {
                    *at = p;
                }
                kept = kept.saturating_add(usize::from(*k));
            }
            picks.truncate(kept);
        }
    }
}

/// What an iterator evaluates in the rows of `t`: its expression, and the condition of its `FILTER`.
pub(super) struct Iterated {
    pub(super) t: TabId,
    pub(super) of: Program,
    pub(super) kept: Option<Program>,
    /// How its values are likely to add up.
    way: Way,
    /// Whether the expression is a Currency, its whole numbers too (`Engine::as_currency`).
    currency: bool,
    /// The expression reads few values, and is better evaluated once for each combination of them unless its
    /// condition, which reads many, is computed with it on vectors.
    vectors_only: bool,
}

impl Iterated {
    /// It holds a value read in the filter context: another in each cell.
    pub(super) fn contextual(&self) -> bool {
        self.of.contextual || self.kept.as_ref().is_some_and(|k| k.contextual)
    }
}

/// The values of a cell added so far, as `iterate_agg` adds them.
#[derive(Clone)]
struct Cell {
    count: u64,
    sum: scan::RealSum,
    /// The sum of their magnitudes, whether every value may be a whole number, whether one surely is,
    /// and their sum then.
    size: f64,
    whole: bool,
    sure: bool,
    wholes: i128,
    /// The sum of the Currency values, in units, and whether every value is one.
    units: i128,
    cur: bool,
    /// Whether every value is an amount or a whole number, whose sum is exact in units, and one is an
    /// amount.
    fixed: bool,
    amounts: bool,
    best: P,
}

impl Cell {
    const NEW: Cell = Cell {
        count: 0,
        sum: scan::RealSum::NEW,
        size: 0.0,
        whole: true,
        sure: false,
        wholes: 0,
        units: 0,
        cur: true,
        fixed: true,
        amounts: false,
        best: P::Blank,
    };

    fn add(&mut self, p: P) {
        self.count = self.count.saturating_add(1);
        match p {
            P::Cur(n) => {
                self.sum.add(currency::to_f64(n));
                self.units = self.units.saturating_add(i128::from(n));
                self.whole = false;
                self.amounts = true;
            }
            P::Whole(n) => {
                self.sum.add(n as f64);
                self.size += (n as f64).abs();
                self.wholes = self.wholes.saturating_add(i128::from(n));
                self.sure = true;
                self.cur = false;
            }
            P::Num(x) => {
                self.sum.add(x);
                // (what is not whole is so for good: neither its size nor its sum is read)
                if self.whole || self.fixed {
                    self.size += x.abs();
                    match whole::of_f64(x) {
                        Some(n) => self.wholes = self.wholes.saturating_add(i128::from(n)),
                        None => {
                            self.whole = false;
                            self.fixed = false;
                        }
                    }
                }
                self.cur = false;
            }
            _ => {
                self.sum.add(p.number().unwrap_or(0.0));
                self.whole = false;
                self.fixed = false;
                self.cur = false;
            }
        }
    }

    /// The next value of the cell under `agg`.
    fn take(&mut self, agg: Agg, p: P, lang: TextOrder) {
        match agg {
            Agg::Min | Agg::Max => self.keep(p, agg == Agg::Min, lang),
            _ => self.add(p),
        }
    }

    /// Adds the values of `next`, in any order: every sum is exact.
    fn merge(&mut self, agg: Agg, next: &Cell, lang: TextOrder) {
        if next.count == 0 {
            return;
        }
        if matches!(agg, Agg::Min | Agg::Max) {
            let count = self.count;
            self.keep(next.best, agg == Agg::Min, lang);
            self.count = count.saturating_add(next.count);
            return;
        }
        self.count = self.count.saturating_add(next.count);
        self.sum.merge(&next.sum);
        self.size += next.size;
        self.whole &= next.whole;
        self.sure |= next.sure;
        self.fixed &= next.fixed;
        self.amounts |= next.amounts;
        self.wholes = self.wholes.saturating_add(next.wholes);
        self.units = self.units.saturating_add(next.units);
        self.cur &= next.cur;
    }

    /// Keeps the smallest (largest) value, the first of equal ones.
    fn keep(&mut self, p: P, least: bool, lang: TextOrder) {
        self.count = self.count.saturating_add(1);
        self.fixed = self.fixed
            && match p {
                P::Cur(_) | P::Whole(_) => true,
                P::Num(x) => whole::of_f64(x).is_some(),
                _ => false,
            };
        if let (P::Whole(_), b) | (_, b @ P::Whole(_)) = (p, self.best)
            && b != P::Blank
        {
            let wanted = if least { Ordering::Less } else { Ordering::Greater };
            let order = p.any().zip(self.best.any());
            let order = order.and_then(|(v, b)| order_vals(lang, &v, &b).ok());
            if order == Some(wanted) {
                self.best = p;
            }
            return;
        }
        let wanted = if least { Ordering::Less } else { Ordering::Greater };
        if let (P::Cur(x), P::Cur(b)) = (p, self.best) {
            if x.cmp(&b) == wanted {
                self.best = p;
            }
            return;
        }
        let better = match (p.number(), self.best.number()) {
            _ if self.best == P::Blank => true,
            // (NaN comes after the other numbers: `end_order`)
            (Some(x), Some(b)) => {
                let o = x.partial_cmp(&b).unwrap_or_else(|| x.is_nan().cmp(&b.is_nan()));
                o == wanted
            }
            _ => false,
        };
        if better {
            self.best = p;
        }
    }

    /// The sum of amounts and whole numbers.
    fn fixed_sum(&self) -> f64 {
        whole::units_among(self.units, self.wholes)
    }

    /// `None`: a Currency result past 128 bits. `way`: what the type of the values says of them, which they do not:
    /// whole numbers (`iterate_typed`), or Currency (`Engine::as_currency`).
    fn value(&self, agg: Agg, way: Way) -> Option<V> {
        let n = self.count;
        let typed = way == Way::Wholes;
        let units = self.units.saturating_add(self.wholes.saturating_mul(10_000));
        Some(match agg {
            _ if n == 0 => V::Blank,
            Agg::Count => V::Num(n as f64),
            Agg::Min | Agg::Max => {
                let best = self.best.any()?;
                match best.as_whole() {
                    Some(n) if self.fixed && way == Way::Units => V::amount(whole::units_of(n)),
                    _ => best,
                }
            }
            Agg::Avg if self.cur => V::amount_of(currency::div_wide(self.units, i128::from(n))).ok()?,
            _ if self.cur => V::amount_of(Some(self.units)).ok()?,
            Agg::Avg if self.fixed && way == Way::Units => {
                V::amount_of(currency::div_wide(units, i128::from(n))).ok()?
            }
            _ if self.fixed && way == Way::Units => V::amount_of(Some(units)).ok()?,
            Agg::Avg if self.fixed && self.amounts => V::Num(mean(self.fixed_sum(), n)),
            _ if self.fixed && self.amounts => V::Num(self.fixed_sum()),
            _ if self.whole && whole::is_past(self.size) && (self.sure || typed) => match agg {
                Agg::Avg => V::Num(self.wholes as f64 / n as f64),
                _ => V::whole_result(self.wholes),
            },
            Agg::Avg => V::Num(mean(self.sum.value(), n)),
            _ => V::Num(self.sum.value()),
        })
    }
}

/// How the values of the cells are added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// Currency values alone: their units, in any order.
    Units,
    /// Whole numbers alone, of an expression whose type says so: in any order.
    Wholes,
    /// Decimal numbers alone: added without an error ([`scan::RealSum`]), in any order.
    Reals,
    /// Currency values and numbers: as `Reals`, but for the cells whose values are all Currency.
    Amounts,
    /// Any other values, by one thread.
    Mixed,
}

impl Way {
    /// The way the values of an expression of the type `ty` are likely to add up.
    fn likely(agg: Agg, ty: Option<DataType>) -> Way {
        match ty {
            _ if !matches!(agg, Agg::Sum | Agg::Avg) => Way::Mixed,
            Some(DataType::Decimal) => Way::Units,
            Some(DataType::Int64) => Way::Wholes,
            _ => Way::Reals,
        }
    }

    /// `p` as this way adds it; `None`: a value of another kind.
    fn bits(self, p: P) -> Option<u64> {
        match (self, p) {
            (Way::Units, P::Cur(n)) | (Way::Wholes, P::Whole(n)) => Some(n as u64),
            (Way::Wholes, P::Num(x)) => whole::of_f64(x).map(|n| n as u64),
            (Way::Reals | Way::Amounts, P::Num(x)) => Some(x.to_bits()),
            (Way::Amounts, P::Cur(n)) => Some(n as u64),
            _ => None,
        }
    }

    /// Gives `keep` the cell and the value ([`Way::bits`]) of each row of a block that has one, the cell
    /// marked with [`NUMBER`] where `Amounts` adds a number; `None`: a value of another kind.
    fn each(self, cell: &[u32], w: &Work, mut keep: impl FnMut(u32, u64)) -> Option<()> {
        match (self, w.typed()) {
            (Way::Units | Way::Amounts, Some(Reg::Cur(vals))) => {
                for (c, n) in cell.iter().zip(vals).filter(|(_, n)| **n != BLANK_UNITS) {
                    keep(*c, *n as u64);
                }
            }
            (Way::Reals | Way::Amounts, Some(Reg::Num(vals))) => {
                let mark = if self == Way::Amounts { NUMBER } else { 0 };
                for (c, x) in cell.iter().zip(vals).filter(|(_, x)| !is_blank(**x)) {
                    keep(*c | mark, x.to_bits());
                }
            }
            (Way::Wholes, Some(Reg::Num(vals))) => {
                for (c, x) in cell.iter().zip(vals).filter(|(_, x)| !is_blank(**x)) {
                    // (a value of the cell may be past what a double holds: 2^63 is no whole number)
                    let n = *x as i64;
                    (n as f64 == *x && !whole::is_past(*x)).then(|| keep(*c, n as u64))?;
                }
            }
            (_, Some(_)) => return None,
            (_, None) => {
                for (c, v) in cell.iter().zip(w.values()).filter(|(_, v)| **v != P::Blank) {
                    let number = self == Way::Amounts && matches!(v, P::Num(_));
                    keep(if number { *c | NUMBER } else { *c }, self.bits(*v)?);
                }
            }
        }
        Some(())
    }
}

/// The mark of a cell's number ([`Way::each`]).
const NUMBER: u32 = 1 << 31;

/// The sum of the values of a cell that add up exactly, and their number.
type Exact = (i128, u64);

/// The rows with a value of a task whose cells share a [`share_of`]: their cells, their values
/// ([`Way::bits`]).
type Share = (Vec<u32>, Vec<u64>);

/// What a task gives of its rows.
enum TaskPart {
    /// The sums of its cells, when they are few.
    Sums(Vec<Exact>),
    /// The same of numbers that are not whole.
    Reals(Reals),
    /// Its rows by the share of the cells they are in, each in order.
    Rows(Vec<Share>),
}

/// What is given the cells of the rows of a block and their values; `None`: it gives up.
type Each<'e> = &'e mut dyn FnMut(&[u32], &Work) -> Option<()>;

/// Reads a task block after block, as numbers where they can be ([`Program::block`]); `None`: what it calls gave up.
type Walk<'w> = &'w (dyn Fn(usize, bool, Each<'_>) -> Option<()> + Sync);

/// Most shares of the cells: as many threads add them at once.
const MAX_SHARES: usize = 16;

/// Most cells whose sums each task makes on its own: less work than its rows.
const TASK_CELLS: usize = limit((1 << 14) / 16, 64);

/// The bits a cell's number is shifted by to give its share, for `cells` cells.
fn share_of(cells: usize) -> u32 {
    let bits = usize::BITS.saturating_sub(cells.saturating_sub(1).leading_zeros());
    bits.saturating_sub(MAX_SHARES.trailing_zeros())
}

/// The sums, or the averages, of cells whose values are not all whole numbers, with their amounts ([`Way::Amounts`]).
struct Reals {
    sums: scan::CellSums,
    averages: bool,
    amounts: Vec<Amount>,
    /// Whether the expression is a Currency, its whole numbers too (`Engine::as_currency`).
    currency: bool,
}

impl Reals {
    /// `count` cells without a value.
    fn new(count: usize, averages: bool, amounts: bool, currency: bool) -> Reals {
        Reals {
            sums: scan::CellSums::new(count),
            averages,
            amounts: vec![Amount::NONE; if amounts { count } else { 0 }],
            currency,
        }
    }

    /// Adds the same cells of other rows.
    fn merge(&mut self, other: &mut Reals) {
        self.sums.merge(&mut other.sums);
        for (a, b) in self.amounts.iter_mut().zip(&other.amounts) {
            a.units = a.units.saturating_add(b.units);
            a.some |= b.some;
            a.mixed |= b.mixed;
            a.real |= b.real;
            a.wholes = a.wholes.saturating_add(b.wholes);
        }
    }

    /// Adds `rows`, numbers and, where amounts are kept, Currency, to the cells whose places are the bits `low` of
    /// theirs.
    fn add<'r>(&mut self, rows: impl Iterator<Item = &'r Share>, low: usize) {
        let mut own = Vec::with_capacity(BLOCK);
        let mut block = Vec::with_capacity(BLOCK);
        for (cells, vals) in rows {
            for (cells, vals) in cells.chunks(BLOCK).zip(vals.chunks(BLOCK)) {
                own.clear();
                own.extend(cells.iter().map(|c| c & !NUMBER & low as u32));
                block.clear();
                if self.amounts.is_empty() {
                    block.extend(vals.iter().map(|v| f64::from_bits(*v)));
                } else {
                    for ((c, at), v) in cells.iter().zip(&own).zip(vals) {
                        let amount = self.amounts.get_mut(*at as usize);
                        block.push(amount.map_or(0.0, |a| a.add(c & NUMBER != 0, *v)));
                    }
                }
                self.sums.add(&own, &block);
            }
        }
    }

    /// The value of the cell `i`; `None`: a Currency result past 128 bits.
    fn value(&self, i: usize) -> Option<V> {
        let (sum, n) = self.sums.sum(i);
        let sum = |a: Option<&Amount>| a.map_or_else(|| sum.value(), |a| a.sum(&sum));
        Some(match (n, self.amounts.get(i), self.averages) {
            (0, ..) => V::Blank,
            (n, Some(a), true) if self.currency && !a.real => {
                V::amount_of(currency::div_wide(a.all_units(), i128::from(n))).ok()?
            }
            (_, Some(a), false) if self.currency && !a.real => V::amount_of(Some(a.all_units())).ok()?,
            (n, Some(a), true) if !a.mixed => {
                V::amount_of(currency::div_wide(a.units, i128::from(n))).ok()?
            }
            (_, Some(a), false) if !a.mixed => V::amount_of(Some(a.units)).ok()?,
            (n, a, true) => V::Num(mean(sum(a), n)),
            (_, a, false) => V::Num(sum(a)),
        })
    }
}

/// The sum of the Currency values of a cell, and whether it has a number too ([`Way::Amounts`]).
#[derive(Clone)]
struct Amount {
    units: i128,
    /// Whether it has an amount, a number, and one that is not whole.
    some: bool,
    mixed: bool,
    real: bool,
    /// The sum of its whole numbers.
    wholes: i128,
}

impl Amount {
    const NONE: Amount = Amount {
        units: 0,
        some: false,
        mixed: false,
        real: false,
        wholes: 0,
    };

    /// Adds the number or the amount `v` ([`Way::bits`]): what it is as a double.
    fn add(&mut self, number: bool, v: u64) -> f64 {
        if !number {
            self.units = self.units.saturating_add(i128::from(v as i64));
            self.some = true;
            return currency::to_f64(v as i64);
        }
        let x = f64::from_bits(v);
        self.mixed = true;
        match whole::of_f64(x) {
            Some(n) => self.wholes = self.wholes.saturating_add(i128::from(n)),
            None => self.real = true,
        }
        x
    }

    /// Its amounts and whole numbers in units.
    fn all_units(&self) -> i128 {
        self.units.saturating_add(self.wholes.saturating_mul(10_000))
    }

    /// The sum of its values, whose sum as doubles is `sum`: amounts beside whole numbers add up in units.
    fn sum(&self, sum: &scan::RealSum) -> f64 {
        if self.some && !self.real {
            whole::units_among(self.units, self.wholes)
        } else {
            sum.value()
        }
    }
}

/// The least (greatest) text of each cell that has one.
type Texts = HashMap<u32, String>;

/// What a task gives: the cell and the value of each row that has one, dealt out by cell, and the
/// least (greatest) text of each cell.
#[derive(Default)]
struct Dealt {
    lists: Vec<Vec<(u32, P)>>,
    /// The cells of its rows alone, when they are few and each may be added as one.
    own: Vec<Cell>,
    texts: Texts,
}

/// Keeps `text` for the cell when it comes before (after, unless `least`) the one it has: the first
/// of those that compare equal, as [`order_vals`](super::super::order_vals) orders two texts.
fn keep_text(texts: &mut Texts, cell: u32, text: &str, lang: TextOrder, least: bool) {
    match texts.entry(cell) {
        std::collections::hash_map::Entry::Vacant(e) => {
            e.insert(text.to_string());
        }
        std::collections::hash_map::Entry::Occupied(mut e) => {
            let first = if least { Ordering::Less } else { Ordering::Greater };
            if e.get() != text && lang.compare_without_case(text, e.get()) == first {
                e.insert(text.to_string());
            }
        }
    }
}

/// The aggregation iterator `f` is.
pub(super) fn iterator_agg(f: &str) -> Option<Agg> {
    Some(match f {
        "SUMX" => Agg::Sum,
        "AVERAGEX" => Agg::Avg,
        "COUNTX" | "COUNTAX" => Agg::Count,
        "MINX" => Agg::Min,
        "MAXX" => Agg::Max,
        _ => return None,
    })
}

/// Whether an evaluation error ends the evaluation (time, work, a cancellation) rather than being
/// the value of an expression.
pub(in crate::preview::general) fn stops(f: &Fail) -> bool {
    matches!(f, Fail::Unsupported(r) if timed_out(r) || r.ends_with(crate::CANCELLED) || r.ends_with(super::super::WORK_CAP))
}

/// The variables an expression defines, innermost last: their place in the program, or `None` when
/// the scope holds their value.
type Names = Vec<(String, Option<usize>)>;

impl Engine<'_, '_> {
    /// The expression `e` over the rows of `t` in the scope `s` as a [`Program`]; `None`: it is not
    /// one of those evaluated so.
    pub(in crate::preview::general) fn block_program(
        &mut self,
        e: &Expr,
        t: TabId,
        s: &Scope,
    ) -> Result<Option<Program>, Fail> {
        let rows = self.rows(t)?;
        self.block_program_for(rows, e, t, s)
    }

    /// [`Engine::block_program`] for `rows` of the rows of `t`.
    fn block_program_for(
        &mut self,
        rows: usize,
        e: &Expr,
        t: TabId,
        s: &Scope,
    ) -> Result<Option<Program>, Fail> {
        if off() || self.store.is_none() {
            return Ok(None);
        }
        let mut p = Program {
            cols: Vec::new(),
            leaves: Vec::new(),
            ops: Vec::new(),
            texts: Vec::new(),
            lang: self.lang,
            contextual: false,
            rows,
            functions: None,
            typed: None,
            whole: false,
        };
        if self.lower(e, t, s, &mut Names::new(), &mut p, 0)?.is_none() {
            return Ok(None);
        }
        p.typed = Typed::of(&p);
        Ok(Some(p))
    }

    /// Adds `e` to the program `p`: the place of its value.
    fn lower(
        &mut self,
        e: &Expr,
        t: TabId,
        s: &Scope,
        names: &mut Names,
        p: &mut Program,
        depth: usize,
    ) -> Result<Option<usize>, Fail> {
        if depth > 64 || p.ops.len() > MAX_OPS {
            return Ok(None);
        }
        if let Expr::Name { name, .. } = e {
            let lower = name.to_lowercase();
            if let Some((_, Some(at))) = names.iter().rev().find(|(n, _)| *n == lower) {
                let at = *at;
                // (the last operation is the value)
                return Ok(push(p, Op::After(at, at)));
            }
        }
        if let Expr::Name { name, .. } = e
            && ours(name)
        {
            let Some(Some(k)) = self.facts.by_key.get(name).cloned() else {
                return Ok(None);
            };
            if k.table != t {
                return Ok(None);
            }
            let of = |v: &Option<V>| v.as_ref().map_or(Some(P::Err), P::held);
            let Some(vals) = k.vals.iter().map(of).collect::<Option<Vec<P>>>() else {
                return Ok(None);
            };
            return Ok(match &k.codes {
                Some(d) => leaf(p, Arc::clone(d), vals),
                None => push(p, Op::Const(vals.first().copied().unwrap_or(P::Err))),
            });
        }
        if self.reads_no_row(e, s.env, &Bound::default(), 0) {
            // (the evaluator leaves each result its own type)
            if self.one_type && chooses_within(e, s.env, 0) {
                return Ok(None);
            }
            let v = match self.value_once(e, s) {
                Ok(v) => p.hold(&v),
                Err(f) if stops(&f) => return Err(f),
                Err(_) => Some(P::Err),
            };
            p.contextual |=
                !self.row_deps(s.fc, e, t, s.env, &mut Vec::new(), 0)? || self.is_part(e, s.fc, s.env);
            return Ok(v.and_then(|v| push(p, Op::Const(v))));
        }
        if let Some(c) = self.own_column(e, t) {
            if let Some(vals) = self.numbers_as_read(c) {
                return Ok(rows_leaf(p, vals));
            }
            let d = self.col(c)?;
            return Ok(self.column_leaf(p, &d, None, &d));
        }
        let before = (p.ops.len(), p.leaves.len(), p.cols.len(), p.texts.len());
        if let Some(at) = self.lower_form(e, t, s, names, p, depth.saturating_add(1))? {
            return Ok(Some(at));
        }
        p.ops.truncate(before.0);
        p.leaves.truncate(before.1);
        p.cols.truncate(before.2);
        p.texts.truncate(before.3);
        if self.one_type && chooses_within(e, s.env, 0) {
            return Ok(None);
        }
        self.lower_by_value(e, t, s, p)
    }

    /// [`Engine::lower`] of the operators and functions evaluated by blocks.
    fn lower_form(
        &mut self,
        e: &Expr,
        t: TabId,
        s: &Scope,
        names: &mut Names,
        p: &mut Program,
        d: usize,
    ) -> Result<Option<usize>, Fail> {
        // the place of an operand's value, or `None` for the whole
        macro_rules! at {
            ($e:expr) => {
                match self.lower($e, t, s, names, p, d)? {
                    Some(at) => at,
                    None => return Ok(None),
                }
            };
        }
        let op = match e {
            Expr::Unary { op, operand, .. } => {
                let a = at!(operand);
                match op.to_ascii_uppercase().as_str() {
                    "-" => Op::Neg(a),
                    "+" => Op::After(a, a),
                    "NOT" => Op::Not(a),
                    _ => return Ok(None),
                }
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                let of: fn(usize, usize) -> Op = match op.as_str() {
                    "&&" => Op::And,
                    "||" => Op::Or,
                    _ => {
                        if Ar::of(op).is_none() && Cmp::of(op).is_none() && op != "&" {
                            return Ok(None);
                        }
                        let (a, b) = (at!(lhs), at!(rhs));
                        return Ok(match (Ar::of(op), Cmp::of(op)) {
                            (Some(op), _) => {
                                let of = if op.typed() {
                                    (
                                        self.kind_in(lhs, (s.rc, Some(s.fc)), s.env),
                                        self.kind_in(rhs, (s.rc, Some(s.fc)), s.env),
                                    )
                                } else {
                                    (None, None)
                                };
                                push(p, Op::Arith(op, a, b, of))
                            }
                            (_, Some(op)) => {
                                // (once per value: as its column stores a text, not per row)
                                if (p.is_text(a) || p.is_text(b)) && self.reads_one(e, t, s)? {
                                    return Ok(None);
                                }
                                push(p, Op::Cmp(op, a, b))
                            }
                            _ => push(p, Op::Join(a, b)),
                        });
                    }
                };
                let (a, b) = (at!(lhs), at!(rhs));
                of(a, b)
            }
            Expr::Chain { ops, operands, .. } => {
                let mut rest = operands.iter();
                let Some(first) = rest.next() else {
                    return Ok(None);
                };
                let mut before = at!(first);
                // the type of what stands before an operator, told as far as it was asked for
                let mut types = super::super::tables::ChainType::default();
                for (i, (op, rhs)) in ops.iter().zip(rest).enumerate() {
                    let b = at!(rhs);
                    let step = match (Ar::of(op), Cmp::of(op)) {
                        (Some(op), _) => {
                            let of = match (op.typed(), i) {
                                (false, _) => (None, None),
                                (true, 0) => (
                                    self.kind_in(first, (s.rc, Some(s.fc)), s.env),
                                    self.kind_in(rhs, (s.rc, Some(s.fc)), s.env),
                                ),
                                (true, _) => {
                                    let n = i.saturating_add(1);
                                    let before = self.kind_of_chain(
                                        (ops, operands),
                                        n,
                                        &mut types,
                                        (s.rc, Some(s.fc)),
                                        s.env,
                                    );
                                    (before, self.kind_in(rhs, (s.rc, Some(s.fc)), s.env))
                                }
                            };
                            push(p, Op::Arith(op, before, b, of))
                        }
                        (_, Some(op)) => push(p, Op::Cmp(op, before, b)),
                        _ => None,
                    };
                    match step {
                        Some(at) => before = at,
                        None => return Ok(None),
                    }
                }
                return Ok(Some(before));
            }
            Expr::Var { bindings, body, .. } => return self.lower_var(bindings, body, t, s, names, p, d),
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                let blank = Op::Const(P::Blank);
                let to = match self.one_type && chooses(&up) {
                    true => match self.type_chosen(&up, args, s) {
                        Some(to) => to,
                        None => return Ok(None),
                    },
                    false => None,
                };
                // the place of a result, of the one type there is
                macro_rules! result {
                    ($e:expr) => {{
                        let at = at!($e);
                        // (one that is of the type already is left)
                        match to {
                            Some(to) if self.type_among($e, (s.rc, Some(s.fc)), s.env) != Some(to) => {
                                match given_as(p, at, to) {
                                    Some(at) => at,
                                    None => return Ok(None),
                                }
                            }
                            _ => at,
                        }
                    }};
                }
                if p.functions.is_some()
                    && let Some((f, of)) = self.text_function_of(&up, args, t, s)?
                {
                    let a = at!(of);
                    let Some(functions) = p.functions.as_mut() else {
                        return Ok(None);
                    };
                    functions.push(f);
                    let f = functions.len().saturating_sub(1);
                    return Ok(push(p, Op::Text(f, a)));
                }
                match (up.as_str(), args.as_slice()) {
                    ("RELATED", _) => return self.lower_related(e, args, t, s, p),
                    ("LOOKUPVALUE", [Some(result), Some(search), Some(key)]) => {
                        return self.lower_lookup(result, search, key, t, s, p);
                    }
                    ("IF" | "IF.EAGER", [Some(c), Some(a), rest @ ..]) => {
                        let (c, a) = (at!(c), result!(a));
                        let b = match rest {
                            [Some(b)] => result!(b),
                            [] | [None] => match push(p, blank) {
                                Some(b) => b,
                                None => return Ok(None),
                            },
                            _ => return Ok(None),
                        };
                        Op::If(c, a, b)
                    }
                    ("DIVIDE", [Some(a), Some(b), rest @ ..]) => {
                        let (a, b) = (at!(a), at!(b));
                        let alt = match rest {
                            [Some(alt)] => result!(alt),
                            [] | [None] => match push(p, blank) {
                                Some(alt) => alt,
                                None => return Ok(None),
                            },
                            _ => return Ok(None),
                        };
                        Op::Divide(a, b, alt)
                    }
                    ("CONCATENATE", [Some(a), Some(b)]) => Op::Join(at!(a), at!(b)),
                    ("AND", [Some(a), Some(b)]) => Op::BothAnd(at!(a), at!(b)),
                    ("OR", [Some(a), Some(b)]) => Op::Or(at!(a), at!(b)),
                    ("NOT", [Some(a)]) => Op::Not(at!(a)),
                    ("ISBLANK", [Some(a)]) => Op::IsBlank(at!(a)),
                    ("ABS", [Some(a)]) => Op::Whole("ABS", at!(a)),
                    ("INT", [Some(a)]) => Op::Whole("INT", at!(a)),
                    ("SIGN", [Some(a)]) => Op::Whole("SIGN", at!(a)),
                    ("ROUND", [Some(a), Some(digits)]) => Op::Round(at!(a), at!(digits)),
                    ("MIN" | "MAX", [Some(a), Some(b)]) => {
                        let of = (
                            self.kind_in(a, (s.rc, Some(s.fc)), s.env),
                            self.kind_in(b, (s.rc, Some(s.fc)), s.env),
                        );
                        Op::Extreme(up == "MIN", at!(a), at!(b), of)
                    }
                    (_, [Some(a), Some(Expr::Number { text, .. })]) if ours(name) => {
                        let f = ["SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX", "COUNTAX"];
                        let f = f.into_iter().find(|f| own_function(f) == *name);
                        let (Some(f), Ok(times)) = (f, text.parse()) else {
                            return Ok(None);
                        };
                        Op::Iterate(f, times, at!(a))
                    }
                    ("COALESCE", [Some(first), rest @ ..]) => {
                        let mut a = result!(first);
                        for b in rest {
                            let Some(b) = b else { return Ok(None) };
                            let b = result!(b);
                            let Some(next) = push(p, Op::Coalesce(a, b)) else {
                                return Ok(None);
                            };
                            a = next;
                        }
                        Op::After(a, a)
                    }
                    ("SWITCH", [Some(v), rest @ ..]) => {
                        let v = at!(v);
                        let mut cases = Vec::new();
                        let mut otherwise = blank;
                        for pair in rest.chunks(2) {
                            match pair {
                                [Some(w), Some(r)] => cases.push((at!(w), result!(r))),
                                [Some(x)] => {
                                    let x = result!(x);
                                    otherwise = Op::After(x, x);
                                }
                                _ => return Ok(None),
                            }
                        }
                        let Some(mut r) = push(p, otherwise) else {
                            return Ok(None);
                        };
                        for (w, of) in cases.into_iter().rev() {
                            let next = push(p, Op::Case(v, w)).and_then(|c| push(p, Op::If(c, of, r)));
                            let Some(next) = next else {
                                return Ok(None);
                            };
                            r = next;
                        }
                        Op::After(v, r)
                    }
                    ("DATEDIFF", [Some(a), Some(b), Some(unit)]) => {
                        let unit = keyword(unit).and_then(|k| INTERVALS.into_iter().find(|u| *u == k));
                        let Some(unit) = unit else {
                            return Ok(None);
                        };
                        Op::Two(unit, date_diff, at!(a), at!(b))
                    }
                    (_, [Some(a)]) => match (of_one(&up), up.as_str()) {
                        (Some((name, f)), _) => Op::One(name, f, at!(a)),
                        // (no digits)
                        (None, "TRUNC") => {
                            let a = at!(a);
                            match push(p, blank) {
                                Some(b) => Op::Two("TRUNC", text::round_towards, a, b),
                                None => return Ok(None),
                            }
                        }
                        _ => return Ok(None),
                    },
                    (_, [Some(a), Some(b)]) => match of_two(&up) {
                        Some((name, f)) => Op::Two(name, f, at!(a), at!(b)),
                        None => return Ok(None),
                    },
                    _ => return Ok(None),
                }
            }
            _ => return Ok(None),
        };
        Ok(push(p, op))
    }

    /// `VAR … RETURN body`: each variable evaluated once per row, in order, whether the body reads
    /// it or not.
    #[allow(clippy::too_many_arguments)]
    fn lower_var(
        &mut self,
        bindings: &[bicraft_dax::ast::Binding],
        body: &Expr,
        t: TabId,
        s: &Scope,
        names: &mut Names,
        p: &mut Program,
        d: usize,
    ) -> Result<Option<usize>, Fail> {
        let mut env: Env = s.env.clone();
        let outer = names.len();
        let noted = self.noted_types();
        let mut evaluated = Vec::new();
        for b in bindings {
            let inner = Scope { env: &env, ..*s };
            let at = if self.is_table_expr(&b.value, &env) {
                Ok(None)
            } else {
                self.lower(&b.value, t, &inner, names, p, d)
            };
            let Ok(Some(at)) = at else {
                names.truncate(outer);
                self.forget_types(noted);
                return at;
            };
            evaluated.push(at);
            self.note_type(&b.name, &b.value, (s.rc, Some(s.fc)), &env);
            let name = b.name.to_lowercase();
            // (its name in the scope holds nothing the evaluator could read instead)
            env.push((name.clone(), Bind::T(Tab::rows_of(t, Vec::new()))));
            names.push((name, Some(at)));
        }
        let inner = Scope { env: &env, ..*s };
        let body = self.lower(body, t, &inner, names, p, d);
        names.truncate(outer);
        self.forget_types(noted);
        let Some(mut at) = body? else {
            return Ok(None);
        };
        for b in evaluated {
            match push(p, Op::After(b, at)) {
                Some(next) => at = next,
                None => return Ok(None),
            }
        }
        Ok(Some(at))
    }

    /// `RELATED(D[c])` through the lookup from the foreign key of `t` to the codes of `c`; `None`:
    /// from its values by key.
    fn lower_related(
        &mut self,
        e: &Expr,
        args: &[Option<Expr>],
        t: TabId,
        s: &Scope,
        p: &mut Program,
    ) -> Result<Option<usize>, Fail> {
        let [
            Some(Expr::Column {
                table: Some(tn),
                name,
                variation: None,
                ..
            }),
        ] = args
        else {
            return Ok(None);
        };
        let mut fk = Vec::new();
        let Some(g) = self.col_id(tn, name).filter(|_| s.fc.rels.is_empty()) else {
            return Ok(None);
        };
        if self.col_table(g)? == t || !self.row_deps(s.fc, e, t, s.env, &mut fk, 0)? {
            return Ok(None);
        }
        let Some(l) = self.group_lut(s.fc, t, g)?.filter(|l| fk == [l.col]) else {
            return Ok(None);
        };
        if l.map.is_none() {
            return Ok(None);
        }
        let (d, key) = (self.col(g)?, self.col(l.col)?);
        Ok(self.column_leaf(p, &d, Some(&l), &key))
    }

    /// `LOOKUPVALUE(D[c], D[k], T[x])` of a column of `t`, as a column of its values by the codes of `T[x]`
    /// (`preview_eval_lookup.rs`); `None`: left to the general path.
    fn lower_lookup(
        &mut self,
        result: &Expr,
        search: &Expr,
        key: &Expr,
        t: TabId,
        s: &Scope,
        p: &mut Program,
    ) -> Result<Option<usize>, Fail> {
        // (rows of other tables may be iterated outside: their columns are no column of the rows here)
        let Some(x) = self.own_column(key, t) else {
            return Ok(None);
        };
        let (g, k) = (
            self.col_arg(result, s.rc, "LOOKUPVALUE")?,
            self.col_arg(search, s.rc, "LOOKUPVALUE")?,
        );
        let home = self.col_table(g)?;
        if home != self.col_table(k)? || !self.lookup_removes(s.fc, home, result.span()).is_empty() {
            return Ok(None);
        }
        let Some(map) = self.looked_up_all((x, k, g))? else {
            return Ok(None);
        };
        let (d, key) = (self.col_values(g)?, self.col(x)?);
        let Some(vals) = p.hold_all(&d) else {
            return Ok(None);
        };
        let of = |c: &u32| vals.get(*c as usize).copied().unwrap_or(P::Blank);
        let vals = Arc::new(Table::of(map.iter().map(of).collect()));
        Ok(table_leaf(p, key, vals))
    }

    /// Adds the operation that reads the values of the column `d` by the codes of `key`, through `by`
    /// (`None`: `key` is `d`); `None`: one is not held, or too many texts.
    fn column_leaf(
        &mut self,
        p: &mut Program,
        d: &Arc<ColData>,
        by: Option<&Arc<Lut>>,
        key: &Arc<ColData>,
    ) -> Option<usize> {
        let same = |h: &&Shared| {
            Arc::ptr_eq(&h.of, d)
                && match (&h.by, by) {
                    (None, None) => true,
                    (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                    _ => false,
                }
        };
        if let Some(h) = self.facts.shared.iter().find(same) {
            let vals = Arc::clone(&h.vals);
            return table_leaf(p, Arc::clone(key), vals);
        }
        if by.is_none()
            && let Some(held) = self.held_by_row(d)
        {
            return rows_leaf(p, Table::Held(held));
        }
        if by.is_none()
            && let Some(vals) = self.numbers_by_row(d)
        {
            let blank =
                d.codes.known_blank() != Some(false) || d.nonblank().saturating_add(1) < d.values.len();
            return rows_leaf(p, Table::Rows(vals, blank));
        }
        let texts = p.texts.len();
        let map = by.and_then(|l| l.map.as_ref());
        let vals = match (self.flat(d), map) {
            // (kept with the column)
            (Some(f), None) => return table_leaf(p, Arc::clone(key), Arc::new(Table::Flat(f))),
            (Some(f), Some(map)) => Table::Flat(Arc::new(vectors::flat_through(&f, map)?)),
            (None, _) => {
                let mut vals = p.hold_all(d)?;
                if let Some(map) = map {
                    let of = |c: &u32| vals.get(*c as usize).copied().unwrap_or(P::Blank);
                    vals = map.iter().map(of).collect();
                }
                Table::of(vals)
            }
        };
        let n = map.map_or(d.values.len(), |m| m.len());
        // (a text is known by its place in the program)
        let keep = p.texts.len() == texts
            && n <= MAX_SHARED_VALUES.get()
            && self.facts.shared.len() < MAX_SHARED.get()
            && self.keep_soft(&|| format!("{n} values of a column"), vals.bytes());
        let vals = Arc::new(vals);
        if keep {
            self.facts.shared.push(Shared {
                of: Arc::clone(d),
                by: by.map(Arc::clone),
                vals: Arc::clone(&vals),
            });
        }
        table_leaf(p, Arc::clone(key), vals)
    }

    /// The number of each row of `d`, a column of numbers with nearly as many of them as rows: read in the
    /// order of the rows, it costs less than the table of its values, which no cache holds. `None`: another
    /// column, one with a whole number a double may not hold, or one whose stored ids say its values.
    fn numbers_by_row(&mut self, d: &ColData) -> Option<Arc<scan::RealValues>> {
        let n = d.codes.len();
        if !scan::RealValues::by_row(n, d.values.len()) || !d.only_doubles() || d.codes.affine().is_some() {
            return None;
        }
        let known = d.derived.get().reals.get().cloned();
        let vals = match known {
            Some(v) => v,
            None => {
                let nums: Vec<Option<f64>> = d.values.each(as_num);
                self.real_values(d, &nums, n).ok()?
            }
        }?;
        // (a whole number under 2^52 is one a double holds)
        (vals.keeps_every_row() && (d.only_reals() || vals.under(52))).then_some(vals)
    }

    /// The numbers of the column `d` by code, made once and kept with it while there is room; `None`: it
    /// holds something else.
    pub(in crate::preview::general) fn flat(&mut self, d: &ColData) -> Option<Arc<Flat>> {
        let kept = &d.derived.get().flat;
        if let Some(f) = kept.get() {
            return f.clone();
        }
        let f = match d.only_numbers() {
            true => vectors::flat_of(d).map(Arc::new),
            false => None,
        };
        let n = d.values.len();
        let room =
            |eng: &mut Self| eng.keep_soft(&|| format!("{n} numbers of a column"), n.saturating_mul(8));
        if f.is_some() && !room(self) {
            return f;
        }
        kept.once(|| f).clone()
    }

    /// Any part that reads one column of few values: evaluated by the evaluator on a row of each.
    fn lower_by_value(
        &mut self,
        e: &Expr,
        t: TabId,
        s: &Scope,
        p: &mut Program,
    ) -> Result<Option<usize>, Fail> {
        // a column alone here holds too many texts, or numbers a double may not hold
        if matches!(e, Expr::Column { .. } | Expr::Name { .. }) || p.functions.is_some() {
            return Ok(None);
        }
        let mut deps = Vec::new();
        if !self.row_deps(s.fc, e, t, s.env, &mut deps, 0)? {
            return Ok(None);
        }
        let [c] = deps.as_slice() else {
            return Ok(None);
        };
        let d = self.col(*c)?;
        let count = d.values.len();
        // (a value of the filter context in it is another in the next cell)
        let key = match self.holds_part(e, s, 0) {
            true => None,
            false => {
                let around = self.around_text(&[e], s.fc)?;
                let text = super::super::factrows::cond_text(e, s.env) + &around;
                Some((t, text, rel_key(s.fc)))
            }
        };
        let known = key.as_ref().and_then(|k| self.facts.parts.get(k));
        if let Some(vals) = known.and_then(|k| k.vals.as_ref()) {
            let vals = Arc::clone(vals);
            return Ok(table_leaf(p, d, vals));
        }
        let asked = known.map_or(0, |k| k.asked).saturating_add(p.rows);
        // (more texts than a program holds: not even made)
        if count > bound(MAX_PART_VALUES, 2) && self.static_type(e, 0) == Some(DataType::String) {
            return Ok(None);
        }
        if count > FEW_PART_VALUES.get() {
            let Some(key) = &key else {
                return Ok(None);
            };
            let known = self.facts.parts.get(key);
            let never = known.is_some_and(|k| k.never);
            let large = count > MAX_LARGE_PART && !self.is_of_one(e, t, s)?;
            if asked < count || large || never {
                let vals = None;
                self.keep_part(key.clone(), Part { asked, vals, never });
                return Ok(None);
            }
        }
        if let Some(by_code) = self.part_by_code(e, t, s, &d)? {
            #[cfg(test)]
            PARTS.with(|n| n.set(n.get().saturating_add(1)));
            let vals = Arc::new(Table::of(by_code));
            if let Some(key) = key
                && self.keep_soft(
                    &|| format!("{count} values of a part of an expression"),
                    vals.bytes(),
                )
            {
                let vals = Some(Arc::clone(&vals));
                let never = false;
                self.keep_part(key, Part { asked, vals, never });
            }
            return Ok(table_leaf(p, d, vals));
        }
        let Some(first) = d.rows_of_codes() else {
            return Ok(None);
        };
        #[cfg(test)]
        PARTS.with(|n| n.set(n.get().saturating_add(1)));
        let texts = p.texts.len();
        let held: Vec<(usize, u32)> = first
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, r)| *r != NONE)
            .collect();
        let rows: Vec<u32> = held.iter().map(|(_, r)| *r).collect();
        // those a program gives on the pool, then the others by the evaluator
        let mut known = self.values_of_part(e, t, s, &rows)?;
        let others = match &known {
            Some(v) => rows
                .iter()
                .zip(v)
                .filter(|(_, v)| v.is_none())
                .map(|(r, _)| *r)
                .collect(),
            None => rows,
        };
        let mut many_texts = false;
        let mut hold = |p: &mut Program, v: &V| {
            many_texts |= count > bound(MAX_PART_VALUES, 2) && matches!(v, V::Text(_));
            match many_texts {
                true => internal(),
                false => Ok(p.hold(v)),
            }
        };
        let vals = match self.part_by_plan(t, &others, e, s) {
            Some(made) => {
                let mut each = |v: Result<V, _>| v.map_or(Ok(Some(P::Err)), |v| hold(p, &v));
                made?.into_iter().map(&mut each).collect()
            }
            None => {
                let others = Tab::rows_of(t, others);
                self.each_with(&others, s, |eng, inner| match eng.scalar(e, inner) {
                    Ok(v) => hold(p, &v),
                    Err(f) if stops(&f) => Err(f),
                    Err(_) => Ok(Some(P::Err)),
                })
            }
        };
        let vals = vals.and_then(|others| match known.take() {
            None => Ok(others),
            Some(known) => {
                let mut others = others.into_iter();
                known
                    .iter()
                    .map(|v| match v {
                        Some(v) => hold(p, v),
                        None => Ok(others.next().flatten()),
                    })
                    .collect()
            }
        });
        if let Some(key) = key.as_ref().filter(|_| many_texts) {
            let (vals, never) = (None, true);
            self.keep_part(key.clone(), Part { asked, vals, never });
            return Ok(None);
        }
        let vals = vals?;
        let Some(vals) = vals.into_iter().collect::<Option<Vec<P>>>() else {
            return Ok(None);
        };
        let mut by_code = vec![P::Blank; d.values.len()];
        for ((code, _), v) in held.iter().zip(vals) {
            if let Some(slot) = by_code.get_mut(*code) {
                *slot = v;
            }
        }
        let vals = Arc::new(Table::of(by_code));
        // (a text is known by its place in the program)
        if let Some(key) = key.filter(|_| p.texts.len() == texts)
            && self.keep_soft(
                &|| format!("{count} values of a part of an expression"),
                vals.bytes(),
            )
        {
            let part = Part {
                asked,
                vals: Some(Arc::clone(&vals)),
                never: false,
            };
            self.keep_part(key, part);
        }
        Ok(table_leaf(p, d, vals))
    }

    /// The value of the part `e` for each code of the column `d` it reads, computed from the values where they are
    /// stored ([`Engine::answers_by_code`]); `None`: it is not, or some value is a text.
    fn part_by_code(&mut self, e: &Expr, t: TabId, s: &Scope, d: &ColData) -> Result<Option<Vec<P>>, Fail> {
        let texts = AtomicBool::new(false);
        let told = self.answers_by_code(e, t, s, |v| {
            let v = P::of(&v.v());
            if v.is_none() {
                texts.store(true, Atomic::Relaxed);
            }
            v
        })?;
        let Some(told) = told.filter(|_| !texts.into_inner()) else {
            return Ok(None);
        };
        let left: Vec<usize> = (0..told.len())
            .filter(|c| told.get(*c).is_some_and(Option::is_none))
            .collect();
        let mut out: Vec<P> = told.into_iter().map(Option::unwrap_or_default).collect();
        if left.is_empty() {
            return Ok(Some(out));
        }
        // the evaluator, on a row of each of the others that some row has
        let Some(first) = d.rows_of_codes() else {
            return Ok(None);
        };
        let row = |c: &usize| first.get(*c).copied().filter(|r| *r != NONE).map(|r| (*c, r));
        let left: Vec<(usize, u32)> = left.iter().filter_map(row).collect();
        let rows: Vec<u32> = left.iter().map(|(_, r)| *r).collect();
        let vals = match self.part_by_plan(t, &rows, e, s) {
            Some(made) => {
                let held = |v: Result<V, _>| v.map_or(Some(P::Err), |v| P::held(&v));
                made?.into_iter().map(held).collect()
            }
            None => self.each_with(&Tab::rows_of(t, rows), s, |eng, inner| {
                match eng.scalar(e, inner) {
                    Ok(v) => Ok(P::held(&v)),
                    Err(f) if stops(&f) => Err(f),
                    Err(_) => Ok(Some(P::Err)),
                }
            })?,
        };
        for ((c, _), v) in left.iter().zip(vals) {
            match (v, out.get_mut(*c)) {
                (Some(v), Some(slot)) => *slot = v,
                _ => return Ok(None),
            }
        }
        Ok(Some(out))
    }

    /// The values of the part `e` in each of `rows`, many, by a program over them whose functions of texts are
    /// evaluated too (`None` in a row: it fails there, or the evaluator alone knows); `None`: there is
    /// none.
    fn values_of_part(
        &mut self,
        e: &Expr,
        t: TabId,
        s: &Scope,
        rows: &[u32],
    ) -> Result<Option<Vec<Option<V>>>, Fail> {
        if rows.len() < MIN_ROWS.get() {
            return Ok(None);
        }
        let mut p = Program {
            cols: Vec::new(),
            leaves: Vec::new(),
            ops: Vec::new(),
            texts: Vec::new(),
            lang: self.lang,
            contextual: false,
            rows: rows.len(),
            functions: Some(Vec::new()),
            typed: None,
            whole: false,
        };
        if self.lower(e, t, s, &mut Names::new(), &mut p, 0)?.is_none() {
            return Ok(None);
        }
        self.tick(rows.len())?;
        Ok(p.values_or_none(rows))
    }

    /// The function `up` of a text beside constants, and the argument that is the text.
    fn text_function_of<'e>(
        &mut self,
        up: &str,
        args: &'e [Option<Expr>],
        t: TabId,
        s: &Scope,
    ) -> Result<Option<(OfText, &'e Expr)>, Fail> {
        if let ("VALUE", [Some(e)]) = (up, args) {
            let loc = self.culture(None).ok();
            return Ok(loc.map(|loc| (OfText::Value(loc), e)));
        }
        let Some(at) = TextOf::text_at(up, args.len()) else {
            return Ok(None);
        };
        let Some(Some(of)) = args.get(at) else {
            return Ok(None);
        };
        let mut with = Vec::with_capacity(args.len());
        for (i, a) in args.iter().enumerate() {
            with.push(match a {
                Some(a) if i != at => {
                    let mut deps = Vec::new();
                    if !self.row_deps(s.fc, a, t, s.env, &mut deps, 0)? || !deps.is_empty() {
                        return Ok(None);
                    }
                    match self.value_once(a, s) {
                        Ok(v) => Some(v),
                        Err(f) if stops(&f) => return Err(f),
                        Err(_) => return Ok(None),
                    }
                }
                _ => None,
            });
        }
        Ok(TextOf::new(up, &with).map(|f| (OfText::With(f), of)))
    }

    fn keep_part(&mut self, key: (TabId, String, RelKey), part: Part) {
        if self.facts.parts.len() >= MAX_PARTS.get() && !self.facts.parts.contains_key(&key) {
            self.facts.parts.clear();
        }
        self.facts.parts.insert(key, part);
    }

    /// Whether `e` holds a part of the running condition that reads the filter context.
    fn holds_part(&self, e: &Expr, s: &Scope, depth: usize) -> bool {
        depth > 64
            || self.is_part(e, s.fc, s.env)
            || inside(e)
                .into_iter()
                .any(|x| self.holds_part(x, s, depth.saturating_add(1)))
    }

    /// Whether `e` reads one column of `t`, of few values ([`Engine::lower_by_value`]).
    fn reads_one(&mut self, e: &Expr, t: TabId, s: &Scope) -> Result<bool, Fail> {
        let mut deps = Vec::new();
        let known = self.row_deps(s.fc, e, t, s.env, &mut deps, 0)?;
        Ok(match deps.as_slice() {
            [c] if known => self.col(*c)?.values.len() <= bound(MAX_PART_VALUES, 2),
            _ => false,
        })
    }

    /// `body` in each row of `rows`, rows of a model table: by blocks when it can be, else by the
    /// evaluator. The same values either way.
    #[track_caller]
    pub(in crate::preview::general) fn each_row(
        &mut self,
        rows: &Tab,
        body: &Expr,
        s: &Scope,
    ) -> Result<Vec<V>, Fail> {
        let door = self.enter();
        let r = self.each_row_inside(rows, body, s);
        self.leave(door);
        r
    }

    fn each_row_inside(&mut self, rows: &Tab, body: &Expr, s: &Scope) -> Result<Vec<V>, Fail> {
        if let Tab::Rows {
            table,
            rows: held,
            ext: None,
        } = rows
            && let Some(v) = self.values_by_blocks(*table, held, body, s)?
        {
            return Ok(v);
        }
        self.each_scalar(rows, body, s)
    }

    /// The rows of `t` where `pred` holds, when a program can say it for every one of them.
    pub(in crate::preview::general) fn filter_by_blocks(
        &mut self,
        t: &Tab,
        pred: &Expr,
        s: &Scope,
    ) -> Result<Option<Tab>, Fail> {
        let Tab::Rows {
            table,
            rows,
            ext: None,
        } = t
        else {
            return Ok(None);
        };
        let Some(p) = self.program_over(*table, rows, pred, s)? else {
            return Ok(None);
        };
        let kept = p.kept(rows);
        if kept.is_some() {
            hit(0);
        }
        Ok(kept.map(|k| Tab::rows_of(*table, k)))
    }

    /// The program of `e` over the rows `rows` of `t`, when they are worth one.
    fn program_over(&mut self, t: TabId, rows: &[u32], e: &Expr, s: &Scope) -> Result<Option<Program>, Fail> {
        let n = self.rows(t)?;
        if rows.len() < MIN_ROWS.get() || rows.iter().any(|r| *r as usize >= n) {
            return Ok(None);
        }
        let p = self.block_program_for(rows.len(), e, t, s)?;
        if p.is_some() {
            self.tick(rows.len())?;
        }
        Ok(p)
    }

    fn values_by_blocks(
        &mut self,
        t: TabId,
        rows: &[u32],
        e: &Expr,
        s: &Scope,
    ) -> Result<Option<Vec<V>>, Fail> {
        let Some(p) = self.program_over(t, rows, e, s)? else {
            return Ok(None);
        };
        let v = p.values(rows);
        if v.is_some() {
            hit(0);
        }
        Ok(v)
    }

    /// The rows of `t` where the condition `p` holds, among those of `of` (one more slot, never
    /// kept: the virtual blank row); `None`: it fails in one.
    pub(in crate::preview::general) fn rows_by_blocks(
        &mut self,
        t: TabId,
        p: &Program,
        of: Option<&[bool]>,
    ) -> Result<Option<Vec<bool>>, Fail> {
        let n = self.rows(t)?;
        self.tick_scan(n)?;
        let on_vectors = match of {
            None => vectors::truths(p, n),
            Some(_) => None,
        };
        let m = on_vectors.or_else(|| p.holds(n, of));
        if m.is_some() {
            hit(0);
        }
        self.tick(0)?;
        Ok(m)
    }

    /// The combinations of the values `body` reads over `t`, at most; `None`: it reads something whose
    /// values are not counted.
    fn combinations_read(&mut self, body: &Expr, t: TabId, s: &Scope) -> Result<Option<usize>, Fail> {
        let mut deps = Vec::new();
        if !self.row_deps(s.fc, body, t, s.env, &mut deps, 0)? {
            return Ok(None);
        }
        // (a column with a number of its own on nearly each row: as many as the rows, and nobody counts them)
        if self.are_read_by_row(&deps) {
            return Ok(Some(usize::MAX));
        }
        let mut groups = 1usize;
        for (_, d, l) in self.body_parts(s.fc, t, body, s.env, &deps)? {
            groups = groups.saturating_mul(l.map_or(d.values.len(), |l| l.card).max(1));
        }
        Ok(Some(groups))
    }

    /// Whether `body` over `t` is evaluated by blocks for one cell: it reads something whose values are not
    /// counted, or too many combinations of them ([`most_combos_of_a_cell`]).
    pub(super) fn by_rows(&mut self, body: &Expr, t: TabId, s: &Scope) -> Result<bool, Fail> {
        let most = most_combos_of_a_cell(self.rows(t)?);
        Ok(self.combinations_read(body, t, s)?.is_none_or(|c| c > most))
    }

    /// Whether `body` over the rows of `t` is computed on vectors.
    pub(super) fn on_vectors(&mut self, body: &Expr, t: TabId, s: &Scope) -> Result<bool, Fail> {
        let n = self.rows(t)?;
        let of = self.block_program(body, t, s)?;
        Ok(of.is_some_and(|of| vectors::is_typed(&of, None, n)))
    }

    /// Whether `src` is `FILTER(T, p)` of a condition that reads more values than are judged once each,
    /// computed with `body` on vectors.
    pub(super) fn many_judged(&mut self, src: &Expr, body: &Expr, s: &Scope) -> Result<bool, Fail> {
        let Expr::Call { name, args, .. } = src else {
            return Ok(false);
        };
        let [Some(Expr::Name { name: table, .. }), Some(p)] = args.as_slice() else {
            return Ok(false);
        };
        if off()
            || self.store.is_none()
            || !name.eq_ignore_ascii_case("FILTER")
            || s.env.iter().any(|(n, _)| n.eq_ignore_ascii_case(table))
        {
            return Ok(false);
        }
        let Some(t) = self.table_id(table) else {
            return Ok(false);
        };
        let n = self.rows(t)?;
        if n < MIN_ROWS.get()
            || self
                .combinations_read(p, t, s)?
                .is_none_or(|c| c <= most_judged(n))
        {
            return Ok(false);
        }
        let (Some(of), Some(kept)) = (self.block_program(body, t, s)?, self.block_program(p, t, s)?) else {
            return Ok(false);
        };
        Ok(vectors::is_typed(&of, Some(&kept), n))
    }

    /// The table `src` iterates (`T`, or `FILTER(T, p)`), and what an iterator `agg` of `body` evaluates in its
    /// rows for `cells` cells (`None`: evaluated so whatever the values), when that costs less than the
    /// expression once for each combination of the values it reads in each cell, or when its condition
    /// reads many values ([`most_judged`]) and vectors compute both. `None`: another path.
    pub(super) fn block_iterator(
        &mut self,
        (src, body): (&Expr, &Expr),
        (agg, cells): (Agg, Option<usize>),
        s: &Scope,
    ) -> Result<Option<Iterated>, Fail> {
        if off() || self.store.is_none() {
            return Ok(None);
        }
        let (name, pred) = match src {
            Expr::Name { name, .. } => (name, None),
            Expr::Call {
                name: fname, args, ..
            } if fname.eq_ignore_ascii_case("FILTER") => match args.as_slice() {
                [Some(Expr::Name { name, .. }), Some(p)] => (name, Some(p)),
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        if s.env.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) {
            return Ok(None);
        }
        let Some(t) = self.table_id(name) else {
            return Ok(None);
        };
        let n = self.rows(t)?;
        if n < MIN_ROWS.get() {
            return Ok(None);
        }
        // the body once for each combination of the values it reads, where they are few beside the rows
        let combos = match cells {
            Some(cells) => self
                .combinations_read(body, t, s)?
                .map(|c| c.saturating_mul(cells.max(1))),
            None => None,
        };
        let most = match cells {
            Some(1) => most_combos_of_a_cell(n),
            _ => most_combos(n),
        };
        let weighed = combos.is_some_and(|c| c <= most);
        if weighed {
            let of_condition = match pred {
                Some(p) => self.combinations_read(p, t, s)?.unwrap_or(0),
                None => 0,
            };
            if of_condition <= most_judged(n) {
                return Ok(None);
            }
        }
        let Some(mut of) = self.block_program(body, t, s)? else {
            return Ok(None);
        };
        let mut ty = self.iterated_type(src, body);
        of.whole = ty == Some(DataType::Int64);
        // (a quotient with an alternate result has its type by both)
        if matches!(ty, Some(DataType::Decimal) | None) || alternate(body).is_some() {
            ty = match self.iterated_amount(src, body, s.env) {
                true => Some(DataType::Decimal),
                false => ty.and(Some(DataType::Double)),
            };
        }
        let way = Way::likely(agg, ty);
        let kept = match pred {
            None => None,
            Some(pe) => match self.block_program(pe, t, s)? {
                Some(k) => Some(k),
                None => return Ok(None),
            },
        };
        if weighed && (!vectors::adds(agg) || !vectors::is_typed(&of, kept.as_ref(), n)) {
            return Ok(None);
        }
        Ok(Some(Iterated {
            t,
            of,
            kept,
            way,
            currency: ty == Some(DataType::Decimal),
            vectors_only: weighed,
        }))
    }

    /// `f(src, body)` in the filter context of `s`, whose rows the evaluator would add one by one:
    /// read from the values of every cell that differs from it by the codes of the grouping
    /// columns, computed once. `None`: the general path.
    pub(super) fn iterate_blocks(
        &mut self,
        f: &str,
        src: &Expr,
        body: &Expr,
        s: &Scope,
    ) -> Result<Option<V>, Fail> {
        let Some(agg) = iterator_agg(f) else {
            return Ok(None);
        };
        let Some(it) = self.block_iterator((src, body), (agg, Some(1)), s)? else {
            return Ok(None);
        };
        let (t, contextual) = (it.t, it.contextual());
        let (keys, mut base) = self.split_filters(s.fc, t, 0)?;
        // (cells of one code of each column: their values, once made, do not add up)
        let mut own = Vec::with_capacity(keys.len());
        for k in keys {
            if contextual || k.1.len() > 1 {
                base.extend(k.3);
            } else {
                own.push(k);
            }
        }
        let n = self.rows(t)?;
        while !folds(&own, 1, n)
            || own
                .iter()
                .try_fold(1usize, |a, (_, _, l, _)| a.checked_mul(l.card.max(1)))
                .is_none_or(|n| n > MAX_CELLS.get())
        {
            if !self.drop_largest(&mut own, &mut base) {
                return Ok(None);
            }
        }
        let sets: Vec<Vec<u32>> = own.iter().map(|(_, set, _, _)| set.clone()).collect();
        let cells: Vec<KPart> = own.into_iter().map(|(g, _, l, _)| (g, l)).collect();
        let Some(col) = self.counted_col(t) else {
            return Ok(None);
        };
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (f, super::super::factrows::cond_text(body, s.env)).hash(&mut h);
        super::super::factrows::cond_text(src, s.env).hash(&mut h);
        self.around_text(&[src, body], s.fc)?.hash(&mut h);
        it.of.hash_constants(&mut h);
        if let Some(k) = &it.kept {
            k.hash_constants(&mut h);
        }
        let mut fps = Vec::with_capacity(base.len());
        for f in &base {
            fps.push(self.filter_fp(f)?);
        }
        fps.sort_unstable();
        let key = EntryKey {
            agg,
            col,
            groups: cells.iter().map(|(g, _)| *g).collect(),
            base: fps,
            rels: rel_key(s.fc),
            wanted: self.wanted_fps(&cells),
            // (no term is a constant alone: the key is this expression's)
            terms: vec![(h.finish() as i64, true, Vec::new())],
        };
        if self.store_mut()?.refused.contains(&key) {
            return Ok(None);
        }
        let base_fc = FCtx {
            filters: base,
            rels: s.fc.rels.clone(),
            applied: s.fc.applied.clone(),
            memo: Default::default(),
            untold: Vec::new(),
            back: None,
            visual: false,
        };
        let e = self.cached_entry(key, &cells, |eng, _| {
            let p = eng.pred(&base_fc, t)?;
            let vals = eng.cells_by_blocks(agg, &it, p, &cells)?;
            Ok(vals.map(|vals| Entry {
                cards: cells.iter().map(|(_, l)| l.card).collect(),
                by: None,
                acc: Acc::Values(vals),
            }))
        })?;
        let Some(e) = e else {
            return Ok(None);
        };
        self.tick(1)?;
        let d = self.col(col)?;
        match e.groups_of(&sets).as_slice() {
            [] => Ok(Some(V::Blank)),
            [g] => self.value_of(agg, col, &d, &e, *g).map(Some),
            _ => internal(),
        }
    }

    /// `f(src, body)` for every combination of the grouping `groups` in `fc`, computed in the rows
    /// ([`Engine::block_iterator`]); `None`: another path.
    pub(super) fn grouped_blocks(
        &mut self,
        f: &str,
        (src, body): (&Expr, &Expr),
        s: &Scope,
        fc: &FCtx,
        groups: &[ColId],
        combos: &Combos,
    ) -> Result<Option<Vec<V>>, Fail> {
        match iterator_agg(f) {
            Some(agg) => {
                self.blocks_in_cells((agg, Some(combos.len())), (src, body), (s, fc), groups, combos)
            }
            None => Ok(None),
        }
    }

    /// `agg` of `body` over the rows of `src` for every combination of the grouping `groups` in `fc`, where that costs less than
    /// the expression once for each combination of the values it reads in each of `cells` (`None`: whatever it costs).
    fn blocks_in_cells(
        &mut self,
        (agg, cells): (Agg, Option<usize>),
        (src, body): (&Expr, &Expr),
        (s, fc): (&Scope, &FCtx),
        groups: &[ColId],
        combos: &Combos,
    ) -> Result<Option<Vec<V>>, Fail> {
        let sc = Scope { fc, rc: &[], ..*s };
        let Some(it) = self.block_iterator((src, body), (agg, cells), &sc)? else {
            return Ok(None);
        };
        // (a value read in the filter context: another in each cell)
        if it.contextual() {
            return Ok(None);
        }
        let t = it.t;
        let Some(st) = self.cells_over(t, fc, groups)? else {
            return Ok(None);
        };
        let p = self.pred(&st.rows.context(fc), t)?;
        let Some(vals) = self.cells_by_blocks(agg, &it, p, &st.cell_parts)? else {
            return Ok(None);
        };
        self.tick(combos.len())?;
        let of = |combo: &[u32]| st.cells.of_combo(combo).and_then(|c| vals.get(c).cloned());
        Ok(Some(combos.iter().map(|c| of(c).unwrap_or(V::Blank)).collect()))
    }

    /// The aggregation of the values of `it` over the rows `p` selects, for each combination of the codes of
    /// `cells`: on vectors, else by blocks of numbers, else of any values. `None`: an error in a row, a
    /// boolean or a sum of texts, which the evaluator refuses, or texts and other values in one cell; or what
    /// only vectors may compute, and do not.
    pub(super) fn cells_by_blocks(
        &mut self,
        agg: Agg,
        it: &Iterated,
        p: Option<PredSet>,
        cells: &[KPart],
    ) -> Result<Option<Vec<V>>, Fail> {
        let (t, of, way) = (it.t, &it.of, it.way);
        let n = self.rows(t)?;
        let cards: Vec<usize> = cells.iter().map(|(_, l)| l.card).collect();
        let count = numbered::product(&cards).filter(|c| *c <= MAX_CELLS.get().max(n));
        let Some(count) = count else {
            return Ok(None);
        };
        self.trace_scanned(n);
        // (about as many cells as rows: the arrays' values, put together by cell first, add up sooner)
        let scattered =
            count > n / 2 && count > bound(SCATTERED.get(), 0) && of.typed.is_some() && !it.vectors_only;
        let nth = match agg {
            Agg::Percentile(nth) => Some(nth),
            _ => None,
        };
        if nth.is_none()
            && !scattered
            && let Some(made) = self.totals_by_vectors(agg, it, p.as_ref(), (cells, count))?
        {
            let vals = each_cell(count, |c| made.value(&made.cell(c), agg));
            if vals.is_some() {
                vectors::hit();
                hit(1);
                return Ok(vals);
            }
        }
        if it.vectors_only {
            return Ok(None);
        }
        let what = move || format!("the values of an expression over {n} rows");
        let held = std::mem::size_of::<(u32, P)>()
            .saturating_mul(HELD_ROWS.get().saturating_mul(WINDOW.get()).min(n));
        let _held = self.charge_bytes(
            &what,
            held.saturating_add(n.saturating_mul(2))
                .saturating_add(count.saturating_mul(std::mem::size_of::<Cell>())),
        )?;
        let mut mask = match &p {
            Some(p) => Some(self.materialize(p)?),
            None => None,
        };
        if let Some(k) = &it.kept {
            mask = match self.rows_by_blocks(t, k, mask.as_deref())? {
                Some(m) => Some(m),
                None => return Ok(None),
            };
        }
        let mut keys = Vec::with_capacity(cells.len());
        for (_, l) in cells {
            keys.push((self.col(l.col)?, Arc::clone(l)));
        }
        let walk_rows = |(first, end): (usize, usize), typed: bool, each: Each<'_>| -> Option<()> {
            let mut w = Work::default();
            let mut unpacked = Vec::new();
            let mut picks = Vec::with_capacity(BLOCK);
            let mut cell = Vec::with_capacity(BLOCK);
            for from in (first..end).step_by(BLOCK) {
                picked(
                    mask.as_deref(),
                    from,
                    BLOCK.min(end.saturating_sub(from)),
                    &mut picks,
                );
                let Some(last) = picks.last() else { continue };
                let len = (*last as usize).saturating_add(1);
                cell.clear();
                cell.resize(picks.len(), 0u32);
                for (d, l) in &keys {
                    let col = l.part(d).codes;
                    let codes = col.block(from, len, &mut unpacked);
                    let card = u32::try_from(l.card.max(1)).ok()?;
                    for (c, p) in cell.iter_mut().zip(&picks) {
                        let code = codes.get(*p as usize).copied().unwrap_or(0);
                        let code = match &l.map {
                            Some(m) => m.get(code as usize).copied().unwrap_or(0),
                            None => code,
                        };
                        *c = c.saturating_mul(card).saturating_add(code);
                    }
                }
                of.block(from, &picks, typed, &mut w);
                each(&cell, &w)?;
            }
            Some(())
        };
        if let Some(nth) = nth {
            let vals = self.cells_at_a_place(nth, (n, count, of.whole), &|rows, each| {
                walk_rows(rows, true, each)
            })?;
            if vals.is_some() {
                hit(1);
            }
            return Ok(vals);
        }
        let walk = |task: usize, typed: bool, each: Each<'_>| {
            let first = task.saturating_mul(HELD_ROWS.get());
            walk_rows((first, first.saturating_add(HELD_ROWS.get()).min(n)), typed, each)
        };
        let ways = match way {
            Way::Units | Way::Reals => &[way, Way::Amounts][..],
            Way::Mixed => &[],
            _ => &[way],
        };
        for way in ways {
            if let Some(vals) =
                self.cells_of_one_kind((agg, *way, ways.first() == Some(&Way::Units)), n, count, &walk)?
            {
                hit(1);
                return Ok(Some(vals));
            }
        }
        let least = agg == Agg::Min;
        // (the least and the greatest value are looked for among numbers where the program gives nothing else)
        let extremes = matches!(agg, Agg::Min | Agg::Max);
        // (a power of two: the lowest bits of a cell say its list, the others its place there)
        let lists = count.next_power_of_two().min(LISTS);
        let shift = lists.trailing_zeros();
        // whether each task adds its own rows
        let few = count <= FEW_CELLS.get();
        // the tasks' lists, used again by the next ones: new memory costs more than writing it
        let spare: Mutex<Vec<Dealt>> = Mutex::new(Vec::new());
        let values = |task: usize| -> Option<Dealt> {
            let mut dealt = spare.lock().ok().and_then(|mut s| s.pop()).unwrap_or_default();
            dealt.lists.resize_with(lists, Vec::new);
            dealt.own.resize(if few { count } else { 0 }, Cell::NEW);
            let Dealt {
                lists: out,
                own: cells,
                texts,
            } = &mut dealt;
            walk(task, extremes, &mut |cell, w| {
                let mut keep = |c: u32, v: P| {
                    match v {
                        P::Blank => {}
                        P::Err | P::Bool(_) => return None,
                        P::Text(i) if extremes => {
                            keep_text(texts, c, of.text(i, &w.made)?, of.lang, least);
                        }
                        // (only counted)
                        P::Text(_) if agg != Agg::Count => return None,
                        v if few => {
                            if let Some(cell) = cells.get_mut(c as usize) {
                                cell.take(agg, v, of.lang);
                            }
                        }
                        v => {
                            if let Some(l) = out.get_mut(c as usize & (lists - 1)) {
                                l.push((c, v));
                            }
                        }
                    }
                    Some(())
                };
                match w.typed() {
                    Some(Reg::Num(vals)) => {
                        let mut some = cell.iter().zip(vals).filter(|(_, x)| !is_blank(**x));
                        some.try_for_each(|(c, x)| keep(*c, P::Num(*x)))
                    }
                    Some(Reg::Cur(vals)) => {
                        let mut some = cell.iter().zip(vals).filter(|(_, n)| **n != BLANK_UNITS);
                        some.try_for_each(|(c, n)| keep(*c, P::Cur(*n)))
                    }
                    Some(Reg::Truth(_)) => None,
                    None => cell.iter().zip(w.values()).try_for_each(|(c, v)| keep(*c, *v)),
                }
            })?;
            Some(dealt)
        };
        let in_list = |l: usize| count.saturating_add(lists - 1).saturating_sub(l) >> shift;
        let new = || -> Vec<Mutex<Vec<Cell>>> {
            (0..lists)
                .map(|l| Mutex::new(vec![Cell::NEW; in_list(l)]))
                .collect()
        };
        let mut sums = new();
        let mut texts = Texts::new();
        let tasks = n.div_ceil(HELD_ROWS.get());
        let mut from = 0;
        // (few at first: how the values add up shows there)
        let mut window = scan::configured_threads().clamp(1, WINDOW.get());
        while from < tasks {
            let len = window.min(tasks.saturating_sub(from));
            self.tick(len.saturating_mul(HELD_ROWS.get()))?;
            let Some(done) = scan::pool::map(len, |i| values(from.saturating_add(i))) else {
                return internal();
            };
            let Some(mut done) = done.into_iter().collect::<Option<Vec<Dealt>>>() else {
                return Ok(None);
            };
            if few {
                // the tasks' cells
                for d in &done {
                    for (c, next) in d.own.iter().enumerate() {
                        let list = sums.get_mut(c & (lists - 1)).and_then(|l| l.get_mut().ok());
                        if let Some(cell) = list.and_then(|l| l.get_mut(c >> shift)) {
                            cell.merge(agg, next, of.lang);
                        }
                    }
                }
            } else {
                let added = scan::pool::map(lists, |l| {
                    let mut cells = sums.get(l)?.lock().ok()?;
                    for (c, v) in done.iter().filter_map(|d| d.lists.get(l)).flatten() {
                        if let Some(cell) = cells.get_mut(*c as usize >> shift) {
                            cell.take(agg, *v, of.lang);
                        }
                    }
                    Some(())
                });
                if !added.is_some_and(|a| a.iter().all(Option::is_some)) {
                    return internal();
                }
            }
            for d in &mut done {
                for (c, t) in d.texts.drain() {
                    keep_text(&mut texts, c, &t, of.lang, least);
                }
                d.own.clear();
                d.lists.iter_mut().for_each(Vec::clear);
            }
            if let Ok(mut s) = spare.lock() {
                s.append(&mut done);
            }
            from = from.saturating_add(len);
            window = window.saturating_mul(2).min(WINDOW.get());
        }
        let sums: Option<Vec<Vec<Cell>>> = sums.into_iter().map(|l| l.into_inner().ok()).collect();
        let Some(sums) = sums else {
            return internal();
        };
        let cell = |c: usize| sums.get(c & (lists - 1)).and_then(|l| l.get(c >> shift));
        let told = if it.currency { Way::Units } else { way };
        let vals: Option<Vec<V>> = (0..count).map(|c| cell(c)?.value(agg, told)).collect();
        let Some(mut vals) = vals else {
            return Ok(None);
        };
        for (c, t) in texts {
            match vals.get_mut(c as usize) {
                Some(v) if v.is_blank() => *v = V::Text(t),
                _ => return Ok(None),
            }
        }
        hit(1);
        Ok(Some(vals))
    }

    /// The sum or average of each of `count` cells over `n` rows, their values all of the kind `way`
    /// says, as [`Cell`] gives them: `walk` gives those of a task. `None`: one is of another kind, or a
    /// sum is too large.
    fn cells_of_one_kind(
        &mut self,
        (agg, way, currency): (Agg, Way, bool),
        n: usize,
        count: usize,
        walk: Walk<'_>,
    ) -> Result<Option<Vec<V>>, Fail> {
        let shift = share_of(count);
        let width = 1usize.checked_shl(shift).unwrap_or(usize::MAX);
        let shares = count.div_ceil(width).max(1);
        let exact = matches!(way, Way::Units | Way::Wholes);
        let few = count <= TASK_CELLS;
        let bounded = agg == Agg::Avg && !exact;
        if count >= NUMBER as usize {
            return Ok(None);
        }
        let other = AtomicBool::new(false);
        let task = |i: usize| -> Option<TaskPart> {
            let mut sums: Vec<Exact> = vec![(0, 0); if few && exact { count } else { 0 }];
            let mut reals = Reals::new(
                if few && !exact { count } else { 0 },
                bounded,
                way == Way::Amounts,
                currency,
            );
            let mut block: Share = Default::default();
            // (the last task may have few rows)
            let left = n.saturating_sub(i.saturating_mul(HELD_ROWS.get()));
            let room = HELD_ROWS.get().min(left) / shares;
            let mut rows: Vec<Share> = (0..if few { 0 } else { shares })
                .map(|_| (Vec::with_capacity(room), Vec::with_capacity(room)))
                .collect();
            let done = walk(i, true, &mut |cell, w| {
                if other.load(Atomic::Relaxed) {
                    return None;
                }
                if few && !exact {
                    block.0.clear();
                    block.1.clear();
                    way.each(cell, w, |c, bits| {
                        block.0.push(c);
                        block.1.push(bits);
                    })?;
                    reals.add(std::iter::once(&block), usize::MAX);
                    return Some(());
                }
                if few {
                    return way.each(cell, w, |c, bits| {
                        if let Some((sum, k)) = sums.get_mut(c as usize) {
                            *sum = sum.saturating_add(i128::from(bits as i64));
                            *k = k.saturating_add(1);
                        }
                    });
                }
                way.each(cell, w, |c, bits| {
                    if let Some((cells, vals)) = rows.get_mut(((c & !NUMBER) >> shift) as usize) {
                        cells.push(c);
                        vals.push(bits);
                    }
                })
            });
            if done.is_none() {
                other.store(true, Atomic::Relaxed);
                return None;
            }
            Some(match (few, exact) {
                (true, true) => TaskPart::Sums(sums),
                (true, false) => TaskPart::Reals(reals),
                _ => TaskPart::Rows(rows),
            })
        };
        let mut sums: Vec<Exact> = vec![(0, 0); if exact { count } else { 0 }];
        // (those of each share of the cells, one when they are few)
        let of_share = if few { count } else { width };
        let mut reals: Vec<Reals> = (0..if exact { 0 } else { count })
            .step_by(of_share.max(1))
            .map(|from| {
                Reals::new(
                    of_share.min(count.saturating_sub(from)),
                    bounded,
                    way == Way::Amounts,
                    currency,
                )
            })
            .collect();
        let tasks = n.div_ceil(HELD_ROWS.get());
        for from in (0..tasks).step_by(WINDOW.get()) {
            let len = WINDOW.get().min(tasks.saturating_sub(from));
            self.tick(len.saturating_mul(HELD_ROWS.get()))?;
            let Some(parts) = scan::pool::map(len, |i| task(from.saturating_add(i))) else {
                return internal();
            };
            let Some(mut parts) = parts.into_iter().collect::<Option<Vec<TaskPart>>>() else {
                return Ok(None);
            };
            // each share of the cells by one thread
            let rows_of = |share: usize| {
                parts.iter().filter_map(move |p| match p {
                    TaskPart::Rows(rows) => rows.get(share),
                    TaskPart::Sums(_) | TaskPart::Reals(_) => None,
                })
            };
            let place = |c: u32| ((c & !NUMBER) as usize) & width.wrapping_sub(1);
            let done = if few {
                for part in &mut parts {
                    match part {
                        TaskPart::Reals(more) => {
                            if let [all] = reals.as_mut_slice() {
                                all.merge(more);
                            }
                        }
                        TaskPart::Sums(more) => {
                            for ((sum, k), (s, n)) in sums.iter_mut().zip(more) {
                                *sum = sum.saturating_add(*s);
                                *k = k.saturating_add(*n);
                            }
                        }
                        TaskPart::Rows(_) => {}
                    }
                }
                true
            } else if exact {
                scan::pool::each(sums.chunks_mut(width).collect(), |i, sums: &mut [Exact]| {
                    for (cells, vals) in rows_of(i) {
                        for (c, v) in cells.iter().zip(vals) {
                            if let Some((sum, k)) = sums.get_mut(place(*c)) {
                                *sum = sum.saturating_add(i128::from(*v as i64));
                                *k = k.saturating_add(1);
                            }
                        }
                    }
                })
            } else {
                scan::pool::each(reals.iter_mut().collect(), |i, share: &mut Reals| {
                    share.add(rows_of(i), width.wrapping_sub(1));
                })
            };
            if !done {
                return internal();
            }
        }
        if !exact {
            let of = |i: usize| reals.get(i / of_share.max(1))?.value(i % of_share.max(1));
            return Ok(each_cell(count, of));
        }
        let of = |(sum, k): &Exact| {
            Some(match (way, agg) {
                _ if *k == 0 => V::Blank,
                (Way::Units, Agg::Avg) => V::amount_of(currency::div_wide(*sum, i128::from(*k))).ok()?,
                (Way::Units, _) => V::amount_of(Some(*sum)).ok()?,
                (_, Agg::Avg) => V::Num(*sum as f64 / *k as f64),
                _ => V::whole_result(*sum),
            })
        };
        Ok(sums.iter().map(of).collect())
    }
}

/// Which of `n` rows hold one of the combinations `kept` of the codes of `datas` (one more slot,
/// never kept: the virtual blank row).
pub(in crate::preview::general) fn rows_of_combos(
    n: usize,
    datas: &[Arc<ColData>],
    kept: &[Vec<u32>],
) -> Option<Vec<bool>> {
    let cards: Vec<usize> = datas.iter().map(|d| d.values.len().max(1)).collect();
    let id = |codes: &mut dyn Iterator<Item = u32>| {
        codes.zip(&cards).fold(0usize, |id, (c, card)| {
            id.saturating_mul(*card).saturating_add(c as usize)
        })
    };
    let all = cards.iter().try_fold(1usize, |a, c| a.checked_mul(*c))?;
    let mut table = vec![false; all];
    for k in kept {
        *table.get_mut(id(&mut k.iter().copied()))? = true;
    }
    let mut out = vec![false; n];
    let done = scan::pool::each(out.chunks_mut(CHUNK.get()).collect(), |i, out: &mut [bool]| {
        let mut unpacked = Vec::new();
        let mut ids = Vec::with_capacity(BLOCK);
        for (j, out) in out.chunks_mut(BLOCK).enumerate() {
            let from = i
                .saturating_mul(CHUNK.get())
                .saturating_add(j.saturating_mul(BLOCK));
            ids.clear();
            ids.resize(out.len(), 0usize);
            for (d, card) in datas.iter().zip(&cards) {
                let col = d.codes.col();
                for (id, c) in ids.iter_mut().zip(col.block(from, out.len(), &mut unpacked)) {
                    *id = id.saturating_mul(*card).saturating_add(*c as usize);
                }
            }
            for (o, id) in out.iter_mut().zip(&ids) {
                *o = table.get(*id).copied().unwrap_or(false);
            }
        }
    });
    out.push(false);
    done.then_some(out)
}

impl Program {
    /// `v` among its values.
    fn hold(&mut self, v: &V) -> Option<P> {
        let V::Text(t) = v else {
            return P::held(v);
        };
        let place = u32::try_from(self.texts.len()).ok()?;
        self.texts.push(t.clone());
        Some(P::Text(place))
    }

    /// The values of the column `d`, by code; `None`: one is not held, or too many texts.
    fn hold_all(&mut self, d: &ColData) -> Option<Vec<P>> {
        if d.values.texts() && d.values.len() > bound(MAX_PART_VALUES, 2) {
            return None;
        }
        if d.values.texts() {
            return d.values.cells().map(|v| self.hold(&V::of_cell(&v))).collect();
        }
        let other = AtomicBool::new(false);
        let vals = d.values.each(|v| {
            P::held(&V::of_cell(v)).unwrap_or_else(|| {
                other.store(true, Atomic::Relaxed);
                P::Blank
            })
        });
        (!other.into_inner()).then_some(vals)
    }

    /// Whether the value at `at` may be a text.
    fn is_text(&self, at: usize) -> bool {
        let text = |p: &P| matches!(p, P::Text(_));
        match self.ops.get(at) {
            Some(Op::Join(..)) => true,
            Some(Op::Const(p)) => text(p),
            Some(Op::Leaf(l)) => self.leaves.get(*l).is_some_and(|l| match &*l.vals {
                Table::Any(v) => v.iter().any(text),
                Table::Flat(_) | Table::Rows(..) | Table::Held(_) => false,
            }),
            Some(Op::If(_, a, b) | Op::Divide(_, a, b) | Op::Coalesce(a, b)) => {
                self.is_text(*a) || self.is_text(*b)
            }
            Some(Op::After(_, b)) => self.is_text(*b),
            _ => false,
        }
    }
}

/// Adds an operation; `None`: too many.
fn push(p: &mut Program, op: Op) -> Option<usize> {
    let at = p.ops.len();
    if at >= MAX_OPS {
        return None;
    }
    p.ops.push(op);
    Some(at)
}

/// The value at `at` as one of the type `to` of the expression it is a result of ([`Op::As`]); `None`: too many operations.
fn given_as(p: &mut Program, at: usize, to: DataType) -> Option<usize> {
    let amount = match to {
        DataType::Decimal => true,
        DataType::Double => false,
        _ => return Some(at),
    };
    match p.ops.get(at) {
        Some(Op::Const(k)) => {
            let k = k.given_as(amount);
            push(p, Op::Const(k))
        }
        // (a column of doubles)
        Some(Op::Leaf(l)) if !amount && p.leaves.get(*l).is_some_and(|l| l.vals.doubles()) => Some(at),
        _ => push(p, Op::As(amount, at)),
    }
}

/// Adds the operation that reads `vals`, one per code of the column `d`.
fn leaf(p: &mut Program, d: Arc<ColData>, vals: Vec<P>) -> Option<usize> {
    table_leaf(p, d, Arc::new(Table::of(vals)))
}

fn table_leaf(p: &mut Program, d: Arc<ColData>, vals: Arc<Table>) -> Option<usize> {
    let known = |c: &Source| matches!(c, Source::Codes(c) if Arc::ptr_eq(c, &d));
    let col = match p.cols.iter().position(known) {
        Some(i) => i,
        None => {
            p.cols.push(Source::Codes(d));
            p.cols.len().saturating_sub(1)
        }
    };
    add_leaf(p, col, vals)
}

/// Adds the operation that reads the numbers `vals` of the rows.
fn rows_leaf(p: &mut Program, vals: Table) -> Option<usize> {
    let col = match p.cols.iter().position(|c| matches!(c, Source::Rows)) {
        Some(i) => i,
        None => {
            p.cols.push(Source::Rows);
            p.cols.len().saturating_sub(1)
        }
    };
    add_leaf(p, col, Arc::new(vals))
}

fn add_leaf(p: &mut Program, col: usize, vals: Arc<Table>) -> Option<usize> {
    let at = p.leaves.len();
    p.leaves.push(Leaf { col, vals });
    push(p, Op::Leaf(at))
}

#[cfg(test)]
thread_local! {
    /// (row lists and conditions, iterators) evaluated by blocks, for the tests.
    static HITS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

/// One more condition (`0`) or iterator (`1`) evaluated by blocks.
#[cfg(test)]
fn hit(path: usize) {
    HITS.with(|h| {
        let (a, b) = h.get();
        h.set(if path == 0 { (a + 1, b) } else { (a, b + 1) });
    });
}

#[cfg(not(test))]
fn hit(_path: usize) {}

#[cfg(test)]
thread_local! {
    /// The path turned off (the general one everywhere), for the tests.
    static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Turns the path off (`true`) or on, on this thread (tests).
#[cfg(test)]
pub(in crate::preview::general) fn set_blocks_off(off: bool) {
    OFF.with(|o| o.set(off));
}

fn off() -> bool {
    #[cfg(test)]
    {
        OFF.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        false
    }
}

/// Conditions and iterators evaluated by blocks so far on this thread.
#[cfg(test)]
pub(in crate::preview::general) fn blocks_hits() -> (usize, usize) {
    HITS.with(std::cell::Cell::get)
}

#[cfg(test)]
thread_local! {
    /// Parts evaluated once for each value of a column, for the tests.
    static PARTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Parts of expressions evaluated once for each value of a column so far on this thread.
#[cfg(test)]
pub(in crate::preview::general) fn parts_made() -> usize {
    PARTS.with(std::cell::Cell::get)
}
