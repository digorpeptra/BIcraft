//! General measure evaluator for the data preview ([`super`]): a DAX filter context, `CALCULATE`
//! and time intelligence. Used when the fast path (one grouped pass over a table, see `Compiler`)
//! cannot express a visual's measures.
//!
//! Role: evaluate dax-expression measure
//!
//! A visual is evaluated like `SUMMARIZECOLUMNS`: the candidate rows are the existing
//! combinations of the grouping columns of each table (plus the blank row of a table that has
//! unmatched related rows), crossed between tables; every value field is evaluated in the filter
//! context of each candidate, and candidates whose values are all blank are dropped.
//!
//! Filter context: a list of filters, each on one table — allowed values of one column, or
//! allowed rows of the table (a table filter, a context transition, a multi-column filter).
//! The rows of a table visible in a context are its own filters, plus the filters of the tables
//! filtering it through active relationships (into the many side always, into the one side when
//! the relationship filters both ways), recursively. Every table has a virtual blank row (the last
//! slot of a row mask) that rows with unmatched keys relate to.
//!
//! `CALCULATE` follows the DAX order: filter arguments are evaluated in the outer context, then
//! context transition, then `ALL`/`REMOVEFILTERS`/`ALLEXCEPT`/`USERELATIONSHIP`/`CROSSFILTER`,
//! then the filter arguments replace the filters on their columns (`KEEPFILTERS` intersects).
//! A filter on the date column of a date table (marked as such, or a date column on the one side
//! of a relationship) also removes the filters on the rest of that table, as DAX does.
//!
//! Work is bounded: measure and expression nesting, the number of candidates, row visits and time
//! per visual. Anything not evaluated is `unsupported` with a reason naming the function.

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::hash::BuildHasherDefault;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_dax::ast::Expr;
use bicraft_dax::types::{Returns, ValueType};
use bicraft_locale::collation::{self, TextOrder};
use bicraft_locale::{Locale, calendar};
use bicraft_model::{DataType, SemanticModel};
use bicraft_report::{FieldRef, Visual};
use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use self::storage::cells::CellItem;
use self::tuples::Tuples;
use super::columns::{AsColumns, Cells, ColumnRows, Numbers, Ordered, sort_by};
use super::currency::{self, Kind};
use super::dq::codes::Mix;
use super::filters::{CmpOp, Cond, Item, Operand, TextOp, TopN, Val};
use super::store::{ColData, Key, Miss};
use super::whole;
use super::{
    Agg, Ctx, Fail, Grid, MAX_HOPS, Out, Query, agg_label, agg_of_pbir, as_num, data_type_name, number_order,
    unsupported,
};

type ColId = usize;
type TabId = usize;

/// "No matching code" in relationship code maps.
const NONE: u32 = u32::MAX;
/// Deepest nesting of measure references.
const MAX_MEASURE_DEPTH: usize = 24;
/// Deepest expression nesting, measure bodies included.
const MAX_EXPR_DEPTH: usize = 160;
/// Most candidate rows (group combinations) evaluated for one visual.
const MAX_CANDIDATES: usize = 20_000;
/// How a refusal for more candidates than [`MAX_CANDIDATES`] ends (`combos`): an export may then
/// read its first rows instead ([`first::first_rows`]).
pub(super) const CANDIDATES_CAP: &str = "combinations of grouping values to evaluate";

/// The refusal of an evaluation past its work cap ([`Engine::tick`]): an export may then read its
/// first rows instead ([`first::first_rows`]).
pub(super) const WORK_CAP: &str = "the measures need more work than the preview allows";

/// How the stop of an evaluation past its time cap ends ([`Engine::tick`]). It depends on the
/// machine's load, not on the visual: the viewer reports it and never takes another path for it
/// (the row-by-row evaluator, the visual without its filters), which could give other rows.
pub(super) const TIME_CAP: &str = "the measures take longer than the preview allows";

/// Whether refusal `r` is a stop at the time cap ([`TIME_CAP`], also inside a measure's error).
pub(super) fn timed_out(r: &str) -> bool {
    r.ends_with(TIME_CAP)
}

#[cfg(test)]
thread_local! {
    /// Tests lower the candidates cap, so small visuals take the paths past it.
    static CANDIDATES: Cell<Option<usize>> = const { Cell::new(None) };
    /// Tests lower the time cap, as a loaded machine reaches it.
    static TIME: Cell<Option<Duration>> = const { Cell::new(None) };
}

/// Caps the time of the evaluations made on this thread at `d` instead of [`MAX_TIME`] (tests).
#[cfg(test)]
pub(super) fn set_time_cap(d: Option<Duration>) {
    TIME.with(|c| c.set(d));
}

/// The time cap of an evaluation ([`MAX_TIME`], lower in some tests).
fn max_time() -> Duration {
    #[cfg(test)]
    {
        TIME.with(Cell::get).unwrap_or(MAX_TIME)
    }
    #[cfg(not(test))]
    {
        MAX_TIME
    }
}

/// Caps the candidates of the visuals evaluated on this thread at `cap` instead of
/// [`MAX_CANDIDATES`] (tests).
#[cfg(test)]
pub(super) fn set_candidates_cap(cap: Option<usize>) {
    CANDIDATES.with(|c| c.set(cap));
}

/// Most combinations of grouping values of a visual whose values are computed over all of them at
/// once ([`column_rows`]): a few grouped scans, then tens of nanoseconds per combination and value.
const MAX_COLUMN_CANDIDATES: usize = 5_000_000;

#[cfg(test)]
thread_local! {
    /// Whether the cap a test sets ([`set_candidates_cap`]) leaves [`MAX_COLUMN_CANDIDATES`] as it is:
    /// a test lowers the first to reach what comes after both.
    static WIDE: Cell<bool> = const { Cell::new(false) };
}

/// Keeps [`MAX_COLUMN_CANDIDATES`] under a lower candidates cap on this thread (tests).
#[cfg(test)]
fn set_wide(on: bool) {
    WIDE.with(|c| c.set(on));
}

/// [`MAX_COLUMN_CANDIDATES`], or the candidates cap a test sets.
fn max_column_candidates() -> usize {
    #[cfg(test)]
    if !WIDE.with(Cell::get) {
        return CANDIDATES.with(Cell::get).unwrap_or(MAX_COLUMN_CANDIDATES);
    }
    MAX_COLUMN_CANDIDATES
}

/// The candidates cap of a visual ([`MAX_CANDIDATES`], lower in some tests).
fn max_candidates() -> usize {
    #[cfg(test)]
    {
        CANDIDATES.with(Cell::get).unwrap_or(MAX_CANDIDATES)
    }
    #[cfg(not(test))]
    {
        MAX_CANDIDATES
    }
}
/// Most row visits for one visual.
const MAX_WORK: u64 = 400_000_000;
/// Longest time spent on one visual.
const MAX_TIME: Duration = Duration::from_secs(5);
/// Relationship hops a filter propagates through.
const MAX_FILTER_HOPS: usize = 8;
/// Largest shift (in intervals) a time-intelligence function accepts.
const MAX_SHIFT: i64 = 100_000;

// ---------------------------------------------------------------------------------------------
// values
// ---------------------------------------------------------------------------------------------

thread_local! {
    /// Culture of the implicit conversions between text and numbers or dates (`"3/5/2024" + 0`,
    /// `DATE(2024, 3, 5) & ""`) of the evaluator running on this thread: its model's culture
    /// (set by [`Engine::new`]).
    static CONVERT_LOCALE: Cell<&'static Locale> = Cell::new(Locale::en_us());
}

fn convert_locale() -> &'static Locale {
    CONVERT_LOCALE.with(Cell::get)
}

thread_local! {
    /// Whether evaluators on this thread use the storage engine (`preview_eval_storage.rs`);
    /// off, every aggregation scans its table in its own filter context (the reference path).
    static STORAGE_ENGINE: Cell<bool> = const { Cell::new(true) };
}

/// Turns the storage engine on or off for the evaluators of this thread (tests and
/// micro-benchmarks compare both paths).
#[cfg(test)]
pub(crate) fn set_storage_engine(on: bool) {
    STORAGE_ENGINE.with(|c| c.set(on));
}

fn storage_engine() -> bool {
    STORAGE_ENGINE.with(Cell::get)
}

/// A scalar value.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum V {
    Blank,
    /// A decimal number, or a whole one below [`whole::FROM`].
    Num(f64),
    /// A whole number a double may not hold ([`V::whole`] makes it, from [`whole::FROM`] on).
    Whole(i64),
    /// Currency (fixed decimal): 1/10 000 units.
    Cur(i64),
    /// Days since 1899-12-30.
    Date(f64),
    Text(String),
    Bool(bool),
}

impl V {
    /// The whole number `n`.
    fn whole(n: i64) -> V {
        if whole::is_small(n) {
            V::Num(n as f64)
        } else {
            V::Whole(n)
        }
    }

    /// A result of whole numbers: past 64 bits, the nearest double (docs/gaps-open.md, G286).
    fn whole_result(n: i128) -> V {
        i64::try_from(n).map_or(V::Num(n as f64), V::whole)
    }

    /// The whole number it is, or may be: a small one may be a decimal number without a fraction.
    fn as_whole(&self) -> Option<i64> {
        match self {
            V::Whole(n) => Some(*n),
            V::Num(x) => whole::of_f64(*x),
            V::Bool(b) => Some(i64::from(*b)),
            _ => None,
        }
    }

    /// The whole number of a double without a fraction, of a function whose results are whole.
    fn whole_of(x: f64) -> V {
        // (2^63 is a double, the most a whole number holds is not)
        if whole::is_past(x) && x.abs() < 9_223_372_036_854_775_808.0 {
            V::whole(x as i64)
        } else {
            V::Num(x)
        }
    }

    /// A number literal; `None` for a text that is none.
    fn literal(text: &str) -> Option<V> {
        let x: f64 = text.parse().ok()?;
        Some(match whole::is_past(x).then(|| text.parse().ok()).flatten() {
            Some(n) => V::whole(n),
            None => V::Num(x),
        })
    }

    fn of_cell(c: &CellValue) -> V {
        match c {
            CellValue::Null => V::Blank,
            CellValue::Int(n) => V::whole(*n),
            CellValue::Real(x) => V::Num(*x),
            CellValue::Decimal(n) => V::Cur(*n),
            CellValue::DateTime(x) => V::Date(*x),
            CellValue::Text(s) => V::Text(s.clone()),
            CellValue::Bool(b) => V::Bool(*b),
        }
    }

    fn to_cell(&self) -> CellValue {
        match self {
            V::Blank => CellValue::Null,
            V::Num(x) => CellValue::Real(*x),
            V::Whole(n) => CellValue::Int(*n),
            V::Cur(n) => CellValue::Decimal(*n),
            V::Date(x) => CellValue::DateTime(*x),
            V::Text(s) => CellValue::Text(s.clone()),
            V::Bool(b) => CellValue::Bool(*b),
        }
    }

    /// The key of the value as the engine identifies stored values (`DISTINCT`, grouping): texts
    /// are one value when `keys` stores them as one (en-US: equal up to ASCII case only).
    fn stored_key(&self, keys: &bicraft_vertipaq::system::TextStorage) -> Option<Key> {
        match self {
            V::Text(t) => Some(Key::Related(keys.equivalence_key(t))),
            other => Key::of(&other.to_cell()),
        }
    }

    /// The key of the value as `=` compares it: case ignored in every script, a ligature equal
    /// to its letters.
    fn equal_key(&self) -> Option<Key> {
        match self {
            V::Text(t) => Some(Key::Equal(collation::equality_key(t))),
            other => Key::of(&other.to_cell()),
        }
    }

    fn is_blank(&self) -> bool {
        matches!(self, V::Blank)
    }

    fn out(self) -> Out {
        match self {
            V::Blank => Out::Blank,
            V::Num(x) => Out::Num(x),
            V::Cur(n) => Out::Num(currency::to_f64(n)),
            other => Out::Cell(other.to_cell()),
        }
    }
}

fn dax_error<T>(msg: impl Into<String>) -> Result<T, Fail> {
    Err(Fail::Miss(Miss::Error(msg.into())))
}

fn internal<T>() -> Result<T, Fail> {
    dax_error("internal error in the preview evaluator")
}

/// A number (blank: `None`); text that is not a number is an error, as in DAX.
fn num(v: &V) -> Result<Option<f64>, Fail> {
    match v {
        V::Blank => Ok(None),
        V::Num(x) | V::Date(x) => Ok(Some(*x)),
        V::Whole(n) => Ok(Some(*n as f64)),
        V::Cur(n) => Ok(Some(currency::to_f64(*n))),
        V::Bool(b) => Ok(Some(if *b { 1.0 } else { 0.0 })),
        // A number, else a date or a time (`"2024-01-15" + 0` is 45306, `"14:30" + 0` 0.604…;
        // Desktop 2.159).
        V::Text(s) => match s.trim().parse::<f64>() {
            Ok(x) => Ok(Some(x)),
            Err(_) => match math::text_date(s, convert_locale()) {
                Some(x) => Ok(Some(x)),
                None => dax_error(format!("cannot convert value '{s}' of type Text to type Number")),
            },
        },
    }
}

/// The whole number a double may not hold that `v` is, or that its text writes.
fn big_whole(v: &V) -> Option<i64> {
    match v {
        V::Whole(n) => Some(*n),
        V::Text(t) => t.trim().parse().ok().filter(|n| !whole::is_small(*n)),
        _ => None,
    }
}

/// A value as a condition: text converts when it is empty (FALSE) or names a truth value
/// (`"TRUE"`, `"false"`; Desktop 2.159).
fn truth(v: &V) -> Result<bool, Fail> {
    match v {
        V::Blank => Ok(false),
        V::Bool(b) => Ok(*b),
        V::Num(x) | V::Date(x) => Ok(*x != 0.0),
        V::Cur(n) | V::Whole(n) => Ok(*n != 0),
        V::Text(t) if t.is_empty() || t.eq_ignore_ascii_case("false") => Ok(false),
        V::Text(t) if t.eq_ignore_ascii_case("true") => Ok(true),
        V::Text(_) => dax_error("cannot convert a text value to True/False"),
    }
}

/// The texts of column `i` of `rows` as the engine stores a column: texts equal under `keys` (the
/// model's culture; en-US: ASCII case only) take the first spelling met. Desktop 2.161.732.0 gave
/// `{"apple", "Apple"}` back as `apple` twice (docs/formats/export-data.md).
fn one_spelling(rows: &mut [Vec<V>], i: usize, keys: &bicraft_vertipaq::system::TextStorage) {
    let texts = rows.iter_mut().filter_map(|r| match r.get_mut(i) {
        Some(V::Text(t)) => Some(t),
        _ => None,
    });
    spell_once(texts, keys);
}

/// Gives the `texts` of a column that are equal under `keys` the first spelling met
/// ([`one_spelling`]).
fn spell_once<'t>(texts: impl Iterator<Item = &'t mut String>, keys: &bicraft_vertipaq::system::TextStorage) {
    let mut first: HashMap<bicraft_vertipaq::system::EquivalenceKey, String> = HashMap::new();
    for t in texts {
        let s = first.entry(keys.equivalence_key(t)).or_insert_with(|| t.clone());
        if s != t {
            t.clone_from(s);
        }
    }
}

/// A value as text, as DAX converts it (`&`, text functions): decimal numbers with up to 15
/// significant digits, whole ones with all theirs, dates in the culture's general date format
/// (`3/5/2024`, `3/5/2024 2:30:00 PM`, `2:30:00 PM` for a time alone), `TRUE`/`FALSE` (Desktop
/// 2.159).
fn text_of(v: &V) -> String {
    match v {
        V::Blank => String::new(),
        V::Cur(n) => math::number_text(currency::to_f64(*n)),
        V::Num(x) => math::number_text(*x),
        V::Whole(n) => n.to_string(),
        V::Date(x) => {
            text::format_value(v, "General Date", convert_locale()).unwrap_or_else(|| math::number_text(*x))
        }
        V::Text(s) => s.clone(),
        V::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
    }
}

/// DAX `<` … comparison: blank is 0, "" or FALSE next to a value of that type. Texts go by the
/// model's language (`lang`; docs/formats/export-data.md, "Text order"); `=` is
/// [`equal_vals`].
fn compare_vals(lang: TextOrder, a: &V, b: &V) -> Result<Ordering, Fail> {
    use V::*;
    Ok(match (a, b) {
        (Blank, Blank) => Ordering::Equal,
        (Text(x), Text(y)) => lang.compare_without_case(x, y),
        (Text(x), Blank) => lang.compare_without_case(x, ""),
        (Blank, Text(y)) => lang.compare_without_case("", y),
        (Bool(x), Bool(y)) => x.cmp(y),
        (Bool(x), Blank) => x.cmp(&false),
        (Blank, Bool(y)) => false.cmp(y),
        (Text(_), _) | (_, Text(_)) => return dax_error("cannot compare a text value with a number"),
        (Bool(_), _) | (_, Bool(_)) => return dax_error("cannot compare True/False with a number"),
        // (beside a decimal number, a whole one is compared as a double)
        (Whole(x), Whole(y)) => x.cmp(y),
        _ => {
            let x = num(a)?.unwrap_or(0.0);
            let y = num(b)?.unwrap_or(0.0);
            x.partial_cmp(&y).unwrap_or(Ordering::Equal)
        }
    })
}

/// DAX `=`: the same in a model of any language (`collation::equal`).
fn equal_vals(a: &V, b: &V) -> Result<bool, Fail> {
    Ok(compare_vals(TextOrder::default(), a, b)? == Ordering::Equal)
}

/// What tells apart two numbers of one double in a sort ([`whole::Place`]).
fn tie(v: &V) -> i64 {
    match v {
        V::Whole(n) => *n,
        V::Num(x) => whole::place_f64(*x).1,
        _ => 0,
    }
}

/// The order a sort gives two values: [`compare_vals`]'s, with NaN before the other numbers
/// ([`number_order`]), and whole numbers in their own order between decimal ones.
fn order_vals(lang: TextOrder, a: &V, b: &V) -> Result<Ordering, Fail> {
    let nan = |v: &V| matches!(v, V::Num(x) | V::Date(x) if x.is_nan());
    Ok(compare_vals(lang, a, b)?
        .then_with(|| nan(b).cmp(&nan(a)))
        .then_with(|| tie(a).cmp(&tie(b))))
}

/// Whether DAX's `a op b` holds as the evaluator's operators compute it (`op` one of `=`, `==`,
/// `<>`, `<`, `<=`, `>`, `>=`) in a model of `lang`; `None` for another operator or a comparison
/// that fails.
pub(super) fn compares(lang: TextOrder, op: &str, a: &V, b: &V) -> Option<bool> {
    match op {
        "==" => return strictly_equal(a, b).ok(),
        "=" => return equal_vals(a, b).ok(),
        "<>" => return equal_vals(a, b).ok().map(|x| !x),
        _ => {}
    }
    let o = compare_vals(lang, a, b).ok()?;
    Some(match op {
        "<" => o == Ordering::Less,
        "<=" => o != Ordering::Greater,
        ">" => o == Ordering::Greater,
        ">=" => o != Ordering::Less,
        _ => return None,
    })
}

/// DAX `==`: blank equals only blank.
fn strictly_equal(a: &V, b: &V) -> Result<bool, Fail> {
    if a.is_blank() || b.is_blank() {
        return Ok(a.is_blank() && b.is_blank());
    }
    equal_vals(a, b)
}

/// `a == b` (`strict`) or `a = b` where a model column is compared with a constant: two texts are
/// equal when the column stores them as one value (`keys`; en-US: equal up to ASCII case only),
/// as Desktop 2.161.732.0's engine looked constants up in a column (`Words[Word] = "ωmega"` kept
/// `ωmega`, not `Ωmega`; docs/formats/export-data.md). Other values compare as the operator does.
fn same_value(
    a: &V,
    b: &V,
    keys: &bicraft_vertipaq::system::TextStorage,
    strict: bool,
) -> Result<bool, Fail> {
    match (a, b) {
        (V::Text(x), V::Text(y)) => Ok(keys.equivalent(x, y)),
        _ if strict => strictly_equal(a, b),
        _ => equal_vals(a, b),
    }
}

/// The Currency kind of a value for [`currency::binary`] (`None`: text or a date, which Currency
/// rules do not cover). A blank counts as the whole number 0.
fn kind_of(v: &V) -> Option<(f64, Kind)> {
    match v {
        V::Blank => Some((0.0, Kind::Int)),
        V::Bool(b) => Some((f64::from(u8::from(*b)), Kind::Int)),
        V::Num(x) => Some((*x, Kind::of_value(*x))),
        V::Whole(n) => Some((*n as f64, Kind::Int)),
        V::Cur(n) => Some((currency::to_f64(*n), Kind::Currency)),
        V::Date(_) | V::Text(_) => None,
    }
}

fn overflow<T>() -> Result<T, Fail> {
    dax_error("the result of a Currency operation is too large or too small")
}

/// The Currency result of `a op b`, when the operation gives one (see [`currency::binary`]).
fn currency_arith(op: &str, a: &V, b: &V) -> Result<Option<V>, Fail> {
    if !matches!(a, V::Cur(_)) && !matches!(b, V::Cur(_)) {
        return Ok(None);
    }
    let c = match op {
        "+" => '+',
        "-" => '-',
        "*" => '*',
        "/" => '/',
        _ => return Ok(None),
    };
    // BLANK * x, x * BLANK and BLANK / x are blank: the double path handles them.
    if (c == '*' && (a.is_blank() || b.is_blank())) || (c == '/' && a.is_blank()) {
        return Ok(None);
    }
    let (Some((x, kx)), Some((y, ky))) = (kind_of(a), kind_of(b)) else {
        return Ok(None);
    };
    if c == '/' && kx == Kind::Currency && y == 0.0 {
        return dax_error("division by zero");
    }
    match currency::binary(c, x, kx, y, ky) {
        None => Ok(None),
        Some(Some(n)) => Ok(Some(V::Cur(n))),
        Some(None) => overflow(),
    }
}

/// `a op b` on whole numbers, when both may be ones and a double may not give it: `+`, `-` and `*`
/// of two whole numbers are whole
/// (<https://learn.microsoft.com/power-bi/connect-data/desktop-data-types>, implicit
/// conversions). `None`: the double's result.
fn whole_arith(op: &str, a: &V, b: &V) -> Option<i128> {
    let (x, y) = match (a, b, op) {
        (V::Blank, V::Blank, _) => return None,
        // BLANK * x is blank
        (V::Blank, y, "+" | "-") => (0, y.as_whole()?),
        (x, V::Blank, "+" | "-") => (x.as_whole()?, 0),
        (x, y, _) => (x.as_whole()?, y.as_whole()?),
    };
    let (x, y) = (i128::from(x), i128::from(y));
    // (64 bits by 64 bits: within 128)
    let r = match op {
        "+" => x.checked_add(y)?,
        "-" => x.checked_sub(y)?,
        "*" => x.checked_mul(y)?,
        _ => return None,
    };
    let held = |v: &V| !matches!(v, V::Whole(_));
    let past = i64::try_from(r).map_or(true, |n| !whole::is_small(n));
    (past || !held(a) || !held(b)).then_some(r)
}

/// Whether the operands of an operator are whole numbers, where their values leave it open:
/// `is(left)` tells for one side by its expression (`None`: not known). Not known, a number is
/// whole beside a whole number a double may not hold, else decimal.
pub(super) fn whole_operands(a: &V, b: &V, mut is: impl FnMut(bool) -> Option<bool>) -> bool {
    let sure = matches!(a, V::Whole(_)) || matches!(b, V::Whole(_));
    let mut side = |v: &V, left: bool| match v {
        V::Num(_) => is(left).unwrap_or(sure),
        _ => true,
    };
    side(a, true) && side(b, false)
}

/// `a op b`; `is`: see [`whole_operands`].
pub(super) fn arith(op: &str, a: &V, b: &V, is: impl FnMut(bool) -> Option<bool>) -> Result<V, Fail> {
    if let Some(v) = currency_arith(op, a, b)? {
        return Ok(v);
    }
    let v = double_arith(op, a, b)?;
    let near = |v: &V| match v {
        V::Whole(_) => true,
        V::Num(x) => whole::is_past(*x),
        _ => false,
    };
    if (near(&v) || matches!(a, V::Whole(_)) || matches!(b, V::Whole(_)))
        && let Some(n) = whole_arith(op, a, b)
        && whole_operands(a, b, is)
    {
        return Ok(V::whole_result(n));
    }
    Ok(v)
}

/// `a op b` with numbers as doubles.
fn double_arith(op: &str, a: &V, b: &V) -> Result<V, Fail> {
    // A date plus a number, or a date minus anything, is a date (the difference of two dates is
    // an interval counted from 1899-12-30); a number minus a date is a number (Desktop 2.159).
    let date = matches!(a, V::Date(_)) || (op == "+" && matches!(b, V::Date(_)));
    match op {
        // BLANK() & BLANK() is blank (Desktop 2.158).
        "&" if a.is_blank() && b.is_blank() => Ok(V::Blank),
        "&" => Ok(V::Text(format!("{}{}", text_of(a), text_of(b)))),
        "+" | "-" => {
            if a.is_blank() && b.is_blank() {
                return Ok(V::Blank);
            }
            let (x, y) = (num(a)?.unwrap_or(0.0), num(b)?.unwrap_or(0.0));
            let r = if op == "+" { x + y } else { x - y };
            Ok(if date { V::Date(r) } else { V::Num(r) })
        }
        "*" => match (num(a)?, num(b)?) {
            (Some(x), Some(y)) => Ok(V::Num(x * y)),
            _ => Ok(V::Blank),
        },
        "/" => match num(a)? {
            None => Ok(V::Blank),
            Some(x) => Ok(V::Num(x / num(b)?.unwrap_or(0.0))),
        },
        "^" => match num(a)? {
            None => Ok(V::Blank),
            Some(x) => Ok(V::Num(x.powf(num(b)?.unwrap_or(0.0)))),
        },
        other => unsupported(format!("operator `{other}`")),
    }
}

/// `DIVIDE(a, b)`; `None`: its alternate result (`b` is blank or 0).
fn divide(a: &V, b: &V) -> Result<Option<V>, Fail> {
    match (num(a)?, num(b)?) {
        (_, None) | (_, Some(0.0)) => Ok(None),
        (None, Some(_)) => Ok(Some(V::Blank)),
        (Some(x), Some(y)) => Ok(Some(currency_arith("/", a, b)?.unwrap_or(V::Num(x / y)))),
    }
}

/// `-v`.
pub(super) fn negate(v: &V) -> Result<V, Fail> {
    match (num(v)?, v) {
        (None, _) => Ok(V::Blank),
        (_, V::Cur(n)) => n.checked_neg().map_or_else(overflow, |m| Ok(V::Cur(m))),
        (_, V::Whole(n)) => Ok(V::whole_result(-i128::from(*n))),
        (Some(x), _) => Ok(V::Num(-x)),
    }
}

/// `MIN(a, b)` (`least`) or `MAX(a, b)`; `whole`: both as whole numbers, when they are and a double
/// may not hold one ([`Engine::whole_args`]).
fn least_or_greatest(least: bool, a: &V, b: &V, whole: Option<(i64, i64)>) -> Result<V, Fail> {
    if a.is_blank() && b.is_blank() {
        return Ok(V::Blank);
    }
    if let (V::Cur(x), V::Cur(y)) = (a, b) {
        return Ok(V::Cur(if least { *x.min(y) } else { *x.max(y) }));
    }
    let (x, y) = (num(a)?.unwrap_or(0.0), num(b)?.unwrap_or(0.0));
    if let Some((x, y)) = whole {
        return Ok(V::whole(if least { x.min(y) } else { x.max(y) }));
    }
    Ok(V::Num(if least { x.min(y) } else { x.max(y) }))
}

/// `ABS(v)`, `INT(v)` or `SIGN(v)`, as `up` says; ABS and INT of Currency stay Currency.
pub(super) fn abs_int_sign(up: &str, v: &V) -> Result<V, Fail> {
    match v {
        V::Cur(n) if up != "SIGN" => {
            let r = if up == "ABS" {
                n.checked_abs()
            } else {
                n.checked_sub(n.rem_euclid(10_000))
            };
            r.map_or_else(overflow, |m| Ok(V::Cur(m)))
        }
        V::Whole(n) if up != "SIGN" => Ok(V::whole_result(match up {
            "ABS" => i128::from(n.unsigned_abs()),
            _ => i128::from(*n),
        })),
        v => match num(v)? {
            None => Ok(V::Blank),
            Some(x) => Ok(match up {
                "ABS" => V::Num(x.abs()),
                "INT" => V::whole_of(x.floor()),
                _ => V::Num(x.signum() * f64::from(u8::from(x != 0.0))),
            }),
        },
    }
}

/// `ROUND(v, digits)`.
pub(super) fn round(v: &V, digits: &V) -> Result<V, Fail> {
    let x = num(v)?;
    let d = num(digits)?.unwrap_or(0.0);
    let Some(x) = x else {
        return Ok(V::Num(0.0));
    };
    let d = d.clamp(-15.0, 15.0).trunc() as i32;
    if let V::Cur(n) = v {
        // Currency stays Currency: round the scaled integer.
        if d >= 4 {
            return Ok(V::Cur(*n));
        }
        // d in -15..=3: one unit of the result is 10^(4 - d) units of Currency
        let unit = 10i128.pow(4u32.saturating_add_signed(-d));
        return match currency::div_round(i128::from(*n), unit)
            .and_then(|q| i128::from(q).checked_mul(unit))
            .and_then(|r| i64::try_from(r).ok())
        {
            Some(r) => Ok(V::Cur(r)),
            None => overflow(),
        };
    }
    if let V::Whole(n) = v {
        return Ok(V::whole_result(whole::round(*n, d, whole::Round::Half)));
    }
    let p = 10f64.powi(d);
    Ok(V::Num((x * p).round() / p))
}

// ---------------------------------------------------------------------------------------------
// dates (days since 1899-12-30)
// ---------------------------------------------------------------------------------------------

/// (year, month 1-12, day 1-31) of a day number (`bicraft_locale::calendar`, through jiff).
fn ymd(x: i64) -> (i64, i64, i64) {
    calendar::civil_from_serial(x)
}

/// Day number of a civil date (month 1-12, day 1-31).
fn serial(y: i64, m: i64, d: i64) -> i64 {
    calendar::serial_from_civil(y, m, d)
}

fn days_in_month(y: i64, m: i64) -> i64 {
    calendar::days_in_month(y, m)
}

/// Months since year 0 (`y * 12 + m - 1`).
fn month_index(x: i64) -> i64 {
    calendar::month_index(x)
}

fn month_start(mi: i64) -> i64 {
    calendar::month_start(mi)
}

fn month_end(mi: i64) -> i64 {
    calendar::month_end(mi)
}

fn quarter_index(x: i64) -> i64 {
    month_index(x).div_euclid(3)
}

fn is_month_end(x: i64) -> bool {
    calendar::is_month_end(x)
}

/// `x` moved by `k` months, the day clipped to the target month.
fn shift_clip(x: i64, k: i64) -> i64 {
    calendar::add_months_clip(x, k)
}

/// `x` moved by `k` months; the last day of a month maps to the last day of the target month.
fn shift_eom(x: i64, k: i64) -> i64 {
    if is_month_end(x) {
        month_end(month_index(x) + k)
    } else {
        shift_clip(x, k)
    }
}

/// Last day of the fiscal year ending (month, day) in calendar year `y`.
fn year_end_in(y: i64, (m, d): (i64, i64)) -> i64 {
    serial(y, m, d.min(days_in_month(y, m)))
}

/// (first, last) day of the fiscal year containing `x`.
fn fiscal_year(x: i64, ye: (i64, i64)) -> (i64, i64) {
    let (y, _, _) = ymd(x);
    let e = year_end_in(y, ye);
    if x <= e {
        (year_end_in(y - 1, ye) + 1, e)
    } else {
        (e + 1, year_end_in(y + 1, ye))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Interval {
    Day,
    Month,
    Quarter,
    Year,
}

impl Interval {
    fn months(self) -> i64 {
        match self {
            Interval::Day => 0,
            Interval::Month => 1,
            Interval::Quarter => 3,
            Interval::Year => 12,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// tables, row and filter contexts
// ---------------------------------------------------------------------------------------------

/// A column of a table value.
#[derive(Debug, Clone, PartialEq)]
struct TCol {
    /// The model column it comes from (its lineage: what filters and context transition use).
    lin: Option<ColId>,
    /// Its name in the table; `None`: the lineage column's name.
    name: Option<String>,
    /// Its data type, when known (for calculated tables).
    ty: Option<DataType>,
    /// Named by its qualified reference (`T[C]`, an unnamed `SELECTCOLUMNS` column): a
    /// calculated table calls it `T_C` (observed on the engine of Desktop 2.158).
    qualified: bool,
    /// Without lineage, the model column a calculated table still names as this column's
    /// source (`UNION` keeps the first table's column; Desktop 2.158).
    origin: Option<ColId>,
}

impl TCol {
    fn of(c: ColId) -> TCol {
        TCol {
            lin: Some(c),
            name: None,
            ty: None,
            qualified: false,
            origin: None,
        }
    }

    fn named(name: impl Into<String>, ty: Option<DataType>) -> TCol {
        TCol {
            lin: None,
            name: Some(name.into()),
            ty,
            qualified: false,
            origin: None,
        }
    }
}

type Cols = Arc<Vec<TCol>>;

/// Combinations of grouping codes, `width` codes each, stored flat: 4 bytes per code instead of
/// a vector per combination (a grouping by customer at 10 M customers held 10 M vectors).
#[derive(Debug, Default)]
pub(super) struct Combos {
    width: usize,
    len: usize,
    codes: Vec<u32>,
    /// Their bytes, reserved against the query's memory cap (`preview_eval_mem.rs`).
    charge: mem::Charge,
}

impl Combos {
    fn new(width: usize) -> Combos {
        Combos {
            width,
            len: 0,
            codes: Vec::new(),
            charge: mem::Charge::default(),
        }
    }

    fn with_capacity(width: usize, n: usize) -> Combos {
        Combos {
            width,
            len: 0,
            codes: Vec::with_capacity(width.saturating_mul(n)),
            charge: mem::Charge::default(),
        }
    }

    /// Bytes `n` combinations of `width` codes take.
    fn bytes_for(width: usize, n: usize) -> usize {
        width.max(1).saturating_mul(n).saturating_mul(4)
    }

    /// Carries the reservation of its bytes.
    fn charged(mut self, c: mem::Charge) -> Combos {
        self.charge = c;
        self
    }

    /// Appends one combination (missing codes are 0, extra ones ignored).
    fn push(&mut self, c: &[u32]) {
        for i in 0..self.width {
            self.codes.push(c.get(i).copied().unwrap_or(0));
        }
        self.len = self.len.saturating_add(1);
    }

    /// Appends the combination of one code (a grouping of one column).
    fn push_one(&mut self, code: u32) {
        if self.width == 1 {
            self.codes.push(code);
            self.len = self.len.saturating_add(1);
        } else {
            self.push(&[code]);
        }
    }

    fn len(&self) -> usize {
        self.len
    }

    fn get(&self, i: usize) -> Option<&[u32]> {
        if i >= self.len {
            return None;
        }
        let at = i.checked_mul(self.width)?;
        self.codes.get(at..at.checked_add(self.width)?)
    }

    fn iter(&self) -> impl Iterator<Item = &[u32]> + '_ {
        (0..self.len).filter_map(|i| self.get(i))
    }

    /// Bytes it holds.
    fn bytes(&self) -> usize {
        self.codes.capacity().saturating_mul(4)
    }
}

/// Columns added to the rows of a model table (`ADDCOLUMNS`): one row of values per row.
#[derive(Debug)]
struct Ext {
    cols: Cols,
    vals: Vec<Vec<V>>,
}

/// A table value.
#[derive(Debug, Clone)]
enum Tab {
    /// Rows of a model table (row `n` of an `n`-row table is its virtual blank row), with the
    /// columns an iterator added to them.
    Rows {
        table: TabId,
        rows: Arc<Vec<u32>>,
        ext: Option<Arc<Ext>>,
    },
    /// Rows of values; each column may carry the lineage of a model column.
    Tuples {
        cols: Cols,
        rows: Tuples,
        /// The subtotal levels of a `SUMMARIZE` with `ROLLUP` (see [`Levels`]).
        levels: Option<Arc<Levels>>,
    },
}

/// The rows of a `SUMMARIZE` with `ROLLUP` whose expressions read nothing but some of its
/// group-by columns: the engine builds such a table with only the columns its reader uses,
/// rows that agree on them and on their subtotal level merged (Desktop 2.160:
/// `COUNTROWS(SUMMARIZE(Sales, ROLLUP(Sales[Region])))` counts the detail level and the grand
/// total, 2; `SELECTCOLUMNS` of one column keeps one row per value and level). An output that
/// lists every column, as a query's, keeps every row.
#[derive(Debug)]
struct Levels {
    /// Per row: its subtotal level (with its position in the other tables of a cross join or
    /// union).
    at: Vec<u64>,
    /// Per column: read by the expressions applied so far (the table's own, `FILTER`'s,
    /// `ADDCOLUMNS`'s).
    read: Vec<bool>,
    /// The expressions read more than the columns: a reader sees every row.
    whole: bool,
}

impl Tab {
    fn len(&self) -> usize {
        match self {
            Tab::Rows { rows, .. } => rows.len(),
            Tab::Tuples { rows, .. } => rows.len(),
        }
    }

    fn rows_of(table: TabId, rows: Vec<u32>) -> Tab {
        Tab::Rows {
            table,
            rows: Arc::new(rows),
            ext: None,
        }
    }

    fn tuples(cols: Vec<TCol>, rows: Vec<Vec<V>>) -> Tab {
        Tab::Tuples {
            cols: Arc::new(cols),
            rows: rows.into(),
            levels: None,
        }
    }

    /// The values of the codes `codes` of the model column `c`, whose data is `d`.
    fn of_codes(c: ColId, d: Arc<ColData>, codes: Vec<u32>) -> Tab {
        Tab::Tuples {
            cols: Arc::new(vec![TCol::of(c)]),
            rows: Tuples::of_codes(c, d, codes),
            levels: None,
        }
    }

    fn empty_of(col: ColId) -> Tab {
        Tab::tuples(vec![TCol::of(col)], Vec::new())
    }
}

/// One row context.
#[derive(Debug, Clone)]
enum RowB {
    Row { table: TabId, row: u32 },
    Tuple { cols: Cols, vals: Vec<V> },
}

#[derive(Debug, Clone)]
enum Bind {
    S(V),
    /// A scalar computed from the model's data ([`reads_data`]): a column compared with it
    /// compares by `=`, not as a constant (Power BI Desktop 2.161.732.0, dax_text_more.json).
    C(V),
    T(Tab),
    /// A table evaluated on first use (`topn::Lazy`).
    L(Rc<topn::Lazy>),
}

type Env = Vec<(String, Bind)>;

/// Whether `e` reads the model's data: a column, a measure, a table, or a variable holding a
/// table or a value computed from data ([`Bind::C`]); literals, variables holding constants and
/// functions over them do not. Desktop 2.161.732.0 matched a stored column against
/// `VAR v = UPPER("ω")` as against a constant, and by `=` against `VAR v = UPPER(Pairs[A])` or
/// `VAR v = MAXX(…)` (dax_text_more.json).
fn reads_data(e: &Expr, env: &Env, depth: usize) -> bool {
    if depth > 64 {
        return true;
    }
    let d = depth.saturating_add(1);
    match e {
        Expr::Number { .. } | Expr::Str { .. } | Expr::Bool { .. } => false,
        Expr::Name { name, .. } => {
            let lower = name.to_lowercase();
            !matches!(env.iter().rev().find(|(n, _)| *n == lower), Some((_, Bind::S(_))))
        }
        Expr::Unary { operand, .. } => reads_data(operand, env, d),
        Expr::Binary { lhs, rhs, .. } => reads_data(lhs, env, d) || reads_data(rhs, env, d),
        Expr::Call { args, .. } => args.iter().flatten().any(|a| reads_data(a, env, d)),
        Expr::TableCtor { rows: items, .. }
        | Expr::Tuple { items, .. }
        | Expr::Chain { operands: items, .. } => items.iter().any(|a| reads_data(a, env, d)),
        // a nested `VAR` (BIcraft's reading: taken as reading data)
        Expr::Column { .. } | Expr::Var { .. } => true,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dir {
    None,
    Single,
    Both,
}

/// One filter of a filter context.
#[derive(Debug, Clone)]
struct Filter {
    table: TabId,
    /// Columns the filter constrains (what `ALL`/`REMOVEFILTERS` and overriding filters act on).
    cols: Arc<Vec<ColId>>,
    kind: FKind,
}

#[derive(Debug, Clone)]
enum FKind {
    /// Allowed codes of the single column `cols[0]`.
    Codes(Arc<Vec<bool>>),
    /// The one allowed code of the single column `cols[0]` (a grouping cell, a context
    /// transition, `T[c] = value`): what the storage engine groups by.
    Code(u32),
    /// Allowed rows of the table (one more slot: the virtual blank row).
    Rows(Arc<Vec<bool>>),
    /// The part of a table filter (or a context transition) over a table its expanded table
    /// reached through a relationship another one could replace: under other relationships a
    /// row stays only while it reaches the same row of that table (G204).
    Link(Arc<Link>),
    /// The rows a filter over a fact table keeps of the table at this place of its expanded table
    /// (0: the fact itself), as the filters that select them (`preview_eval_factrows.rs`).
    Fact(Arc<factrows::FactRows>, usize),
    /// The rows where a condition on `cols`, several columns of the table, holds: one of the filters
    /// a [`FKind::Fact`] is made of, never one of a context's own.
    Cond(Arc<factrows::CondRows>),
}

/// [`FKind::Link`]: the rows of `to` the filter's table reached through `hops` when the filter
/// was made.
#[derive(Debug)]
struct Link {
    to: TabId,
    /// The relationships followed from the filter's table to `to`.
    hops: Vec<usize>,
    /// The row of `to` each row reached, or [`NONE`].
    rows: Vec<u32>,
    /// `to`'s columns: removing all of them drops the link.
    cols: Vec<ColId>,
    /// Its content hash ([`Engine::filter_fp`]), once computed.
    fp: std::sync::OnceLock<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RelOverride {
    rel: usize,
    active: Option<bool>,
    dir: Option<Dir>,
}

/// A filter context. Immutable once built; visible-row masks are memoized.
#[derive(Debug, Default)]
struct FCtx {
    filters: Vec<Filter>,
    rels: Vec<RelOverride>,
    /// Calculation groups already applied in this evaluation (bit `i`: group `i` of
    /// `Engine::groups`; see `preview_eval_calc.rs`).
    applied: u64,
    memo: RefCell<HashMap<TabId, Option<Arc<Vec<bool>>>>>,
}

impl FCtx {
    fn child(&self) -> FCtx {
        FCtx {
            filters: self.filters.clone(),
            rels: self.rels.clone(),
            applied: self.applied,
            memo: RefCell::new(HashMap::new()),
        }
    }

    /// The filters on table `t` alone, none reaching it through a relationship.
    fn on_table(&self, t: TabId) -> FCtx {
        FCtx {
            filters: self.filters.iter().filter(|f| f.table == t).cloned().collect(),
            rels: Vec::new(),
            applied: self.applied,
            memo: RefCell::new(HashMap::new()),
        }
    }
}

/// Which filters narrow the rows of a table that the candidates of a grouping come from
/// ([`Engine::combos`]).
#[derive(Clone, Copy)]
enum Narrowed {
    /// Every filter that reaches it.
    All,
    /// Those on its own columns.
    Own,
    /// Those on its own columns when it is joined one-to-one to another table, else all.
    OwnWithPartner,
}

#[derive(Clone, Copy)]
struct Scope<'s> {
    fc: &'s FCtx,
    rc: &'s [RowB],
    env: &'s Env,
    depth: usize,
    mdepth: usize,
}

impl<'s> Scope<'s> {
    fn deeper(&self) -> Result<Scope<'s>, Fail> {
        if self.depth >= MAX_EXPR_DEPTH {
            return unsupported("the expression nests too deeply");
        }
        Ok(Scope {
            depth: self.depth.saturating_add(1),
            ..*self
        })
    }
}

/// What one `CALCULATE` filter argument does.
enum ArgEff {
    RemoveAll,
    Remove(HashSet<ColId>),
    Rel(RelOverride, Vec<RelOverride>),
    Set {
        filters: Vec<Filter>,
        keep: bool,
        also_remove: Vec<ColId>,
    },
}

// ---------------------------------------------------------------------------------------------
// the engine
// ---------------------------------------------------------------------------------------------

#[derive(Clone)]
struct TabInfo {
    name: String,
    /// `name`, lower-cased (the key of the session's per-table caches).
    lower: String,
    cols: Vec<ColId>,
    rows: Option<usize>,
    blank_row: Option<bool>,
    /// Under View as with several roles: the blank row is hidden (`blank_row` false) but still
    /// takes the facts whose key matches none of the rows (`preview_eval_rls.rs`).
    hidden_blank: bool,
    /// Some column holds a distinct non-blank value per row.
    unique_col: Option<Option<ColId>>,
    date_table: bool,
    /// Its rows are imported: the table is not DirectQuery ([`Engine::imported_col`]).
    imported: bool,
    /// A `TABLE` of the query being evaluated, not of the model ([`query_tables`]).
    query: bool,
}

#[derive(Clone)]
struct ColInfo {
    table: TabId,
    name: String,
    date: bool,
    /// The hidden row-number column of a table (not a value of its rows).
    row_number: bool,
    data: Option<Arc<ColData>>,
    index: Option<Arc<HashMap<Key, u32>>>,
    nums: Option<Arc<Vec<Option<f64>>>>,
    ranks: Option<Arc<Vec<u32>>>,
    /// Sorted (day, value) of the non-blank values.
    dates: Option<Arc<Vec<(i64, f64)>>>,
}

#[derive(Clone)]
struct Rel {
    from: ColId,
    to: ColId,
    from_t: TabId,
    to_t: TabId,
    active: bool,
    dir: Dir,
    from_one: bool,
    to_one: bool,
    /// from code → to code, to code → from code (with: some non-blank code maps to none).
    maps: [Option<(Arc<Vec<u32>>, bool)>; 2],
}

struct MeasureDef {
    name: String,
    expr: Option<Expr>,
    /// A measure of the session's model, as saved (not one a query defines or redefines).
    in_model: bool,
    /// Static format string.
    format: Option<String>,
    /// Dynamic format string expression.
    format_expr: Option<Expr>,
}

/// A reference `Table[Name]` or `Table[Name].[Variation]` resolved to a column, as it is written:
/// it names the same column wherever it is, whatever the row context (`[Name]` alone is not kept).
struct KnownRef {
    table: Option<String>,
    variation: Option<String>,
    col: ColId,
}

struct Engine<'c, 'a> {
    /// The order of texts in the model's language: what every comparison and sort takes.
    lang: TextOrder,
    ctx: &'c mut Ctx<'a>,
    model: &'a SemanticModel,
    tabs: Vec<TabInfo>,
    cols: Vec<ColInfo>,
    tab_ix: Arc<HashMap<String, TabId>>,
    col_ix: Arc<HashMap<(String, String), ColId>>,
    rels: Vec<Rel>,
    measures: HashMap<String, Option<Rc<MeasureDef>>>,
    /// Column references already resolved, by the name written ([`Engine::known_ref`]):
    /// looked up for each reference on each row, hence the quick hash.
    refs: HashMap<String, Vec<KnownRef>, BuildHasherDefault<Mix>>,
    group_cols: Vec<ColId>,
    /// The `SUMMARIZE` group rows being evaluated, innermost last: the columns of their row
    /// context (the tuple's) and the columns their subtotal row rolls up (`ISSUBTOTAL`).
    rolled: Vec<(Cols, Vec<ColId>)>,
    /// The columns of the table whose rows an expression's type is guessed for (`[Name]`).
    type_scope: Vec<TCol>,
    /// The variables in scope where an expression's type is guessed, by name: the columns of the
    /// table one holds (`None`: not a table, or its columns are not known without evaluating it)
    /// and the type of the scalar one holds (`None`: not a scalar, or its type is not known so).
    type_tables: Vec<(String, Option<Vec<TCol>>, Option<DataType>)>,
    /// The visual's outer filters (report, page, visual filters and slicers): what
    /// `ALLSELECTED` restores.
    outer: FCtx,
    /// Ambiguous `a/b` fiscal year ends read as day/month.
    day_first: bool,
    work: u64,
    start: Instant,
    /// Caps (the preview's by default; `dax.evaluate` sets its own).
    max_time: Duration,
    max_work: u64,
    max_candidates: usize,
    /// Data types of columns that are not in the model (query `COLUMN` definitions).
    col_types: HashMap<ColId, DataType>,
    /// Iterators and `SUMMARIZECOLUMNS` set the filters `ALLSELECTED` restores (their shadow
    /// filter context), as in a DAX query; the viewer keeps the visual's outer filters instead.
    shadow: bool,
    /// The model's calculation groups.
    groups: Vec<calc::CalcGroup>,
    /// The measures calculation items (or format strings) are evaluated for, innermost last.
    selected: Vec<Rc<MeasureDef>>,
    /// The storage engine's caches (`preview_eval_storage.rs`); `None`: it is off.
    store: Option<storage::Store>,
    /// The smallest fact that gets report-derived aggregations in this evaluation
    /// (`usize::MAX`: they are off), resolved once (`preview_eval_aggs.rs`).
    agg_floor: usize,
    /// The session's relationship indexes were synchronized with this model and data
    /// (`preview_eval_rels.rs`).
    rels_synced: bool,
    /// This evaluation's formula-engine memory, counted against its cap (`preview_eval_mem.rs`).
    mem: mem::QueryMem,
    /// How many measures of the model (not of a query's `DEFINE`) are being evaluated: the
    /// query-only `INFO.*` functions fail inside one (`preview_eval_info.rs`).
    in_model_measure: u32,
    /// The hidden blank rows of View as count as blank rows ([`TabInfo::hidden_blank`]): while
    /// `SUMMARIZECOLUMNS` lists its combinations for measures, and while `CALCULATE`'s filter
    /// arguments are evaluated (Desktop 2.160 groups and filters the unmatched facts there).
    show_hidden_blank: bool,
    /// Columns whose filters change slowest between the evaluations of this engine (an export's
    /// leading grouping columns, `preview_eval_first.rs`): a grouped aggregation that must move a
    /// filter back to its base moves theirs first, so its cached scan serves the next groups too.
    slow: Vec<ColId>,
    /// The different row filters met on each small table (content hashes, at most
    /// [`storage::ROW_FILTERS`]): once they are more, a grouped scan by the table's key serves
    /// them all ([`Engine::row_codes`]).
    row_filters: HashMap<TabId, Vec<u64>>,
    /// An export evaluates groups of one table's columns one after another (`preview_eval_first.rs`):
    /// the distinct values of a column in a group's context are read from one scan grouped by
    /// the group's column ([`Engine::values_by_group`]).
    group_values: bool,
    /// The codes of grouping columns an export asks for, each column once (`preview_eval_first.rs`):
    /// a grouped scan or grouped distinct values by such a column keep those codes' groups only
    /// ([`storage::Wanted`]).
    wanted: Vec<storage::Wanted>,
    /// The parts of the running `FILTER` conditions that read no row, innermost last
    /// (`preview_eval_once.rs`).
    once: Vec<once::Parts>,
    /// The filters over fact tables met (`preview_eval_factrows.rs`).
    facts: factrows::Facts,
}

impl Drop for Engine<'_, '_> {
    /// Hands the storage engine's caches back to the session (for the next query).
    fn drop(&mut self) {
        self.ctx.st.activity.end();
        if self.mem.on() {
            let m = &mut self.ctx.st.memory;
            m.query_last_peak = self.mem.peak();
            m.query_peak = m.query_peak.max(self.mem.peak());
            m.query_refused = m.query_refused.saturating_add(self.mem.refused);
        }
        // the query's reservations go first: what it kept in the storage cache is then counted
        // with what the session keeps (lot 5)
        drop(std::mem::take(&mut self.mem));
        if let Some(gate) = super::store::UNPACK.with(|u| u.borrow_mut().take()) {
            if let Some(e) = gate.refused {
                self.ctx.st.memory.unpack_refused = Some(e);
            }
            drop(gate.held);
        }
        self.ctx.st.in_query = false;
        if let Some(mut s) = self.store.take()
            && !s.private
        {
            s.end_evaluation();
            s.sync_res();
            self.ctx.st.storage = Some(s);
        }
        // the columns this evaluation held are released: the memory budget may evict them now
        if self.ctx.st.memory.budget().is_some() {
            for c in &mut self.cols {
                c.data = None;
            }
            self.ctx.st.enforce_budget();
        }
        self.ctx.st.sync_aggs_res();
        // what the session now keeps may not fit beside the other sessions': it frees the rest
        let pool = self.ctx.st.memory.pool();
        if let Some(limit) = pool.limit() {
            let used = pool.stats().used;
            if used > limit {
                self.ctx.st.evict_kept(used.saturating_sub(limit));
            }
        }
    }
}

/// The relationships an expanded table (`Engine::expanded`) follows from its table to `target`,
/// in order; `None` when it does not reach `target`.
fn hops_to(path: &[(TabId, Option<(usize, TabId)>)], target: TabId) -> Option<Vec<usize>> {
    let mut at = path.iter().position(|(t, _)| *t == target)?;
    let mut hops = Vec::new();
    while let Some((_, Some((r, from)))) = path.get(at) {
        hops.push(*r);
        match path.iter().position(|(t, _)| t == from) {
            Some(p) => at = p,
            None => break,
        }
    }
    hops.reverse();
    Some(hops)
}

fn and_into(acc: &mut Option<Vec<bool>>, m: Vec<bool>) {
    match acc {
        None => *acc = Some(m),
        Some(a) => {
            for (x, y) in a.iter_mut().zip(m) {
                *x &= y;
            }
        }
    }
}

fn visible(mask: Option<&Arc<Vec<bool>>>, row: usize) -> bool {
    mask.is_none_or(|m| m.get(row).copied().unwrap_or(false))
}

fn arg(args: &[Option<Expr>], i: usize) -> Option<&Expr> {
    args.get(i).and_then(Option::as_ref)
}

/// A short name of a table expression for messages: `FILTER()`, `'Sales'`, a variable's name.
fn expr_label(e: &Expr) -> String {
    match e {
        Expr::Call { name, .. } => format!("{}()", name.to_ascii_uppercase()),
        Expr::Name { name, .. } => format!("'{name}'"),
        Expr::TableCtor { .. } => "a table constructor".into(),
        Expr::Var { .. } => "a VAR expression".into(),
        _ => "an expression".into(),
    }
}

fn need<'e>(args: &'e [Option<Expr>], i: usize, f: &str) -> Result<&'e Expr, Fail> {
    match arg(args, i) {
        Some(e) => Ok(e),
        None => unsupported(format!("{f}() with a missing argument")),
    }
}

/// The arguments of the `CALCULATE` that `TOTALYTD(body, dates, …)` (or `TOTALQTD`, `TOTALMTD`) is.
fn to_date_args(e: &Expr, up: &str, args: &[Option<Expr>]) -> Result<Vec<Option<Expr>>, Fail> {
    let body = need(args, 0, up)?;
    let dates = need(args, 1, up)?;
    let span = e.span();
    let mut filter = None;
    let mut year_end = None;
    for a in args.iter().skip(2).flatten() {
        if matches!(a, Expr::Str { .. }) && up == "TOTALYTD" {
            year_end = Some(a.clone());
        } else {
            filter = Some(a.clone());
        }
    }
    let fname = match up {
        "TOTALYTD" => "DATESYTD",
        "TOTALQTD" => "DATESQTD",
        _ => "DATESMTD",
    };
    let mut dargs = vec![Some(dates.clone())];
    if let Some(y) = year_end {
        dargs.push(Some(y));
    }
    let call = Expr::Call {
        name: fname.to_string(),
        name_span: span,
        args: dargs,
        span,
    };
    let mut cargs = vec![Some(body.clone()), Some(call)];
    if let Some(f) = filter {
        cargs.push(Some(f));
    }
    Ok(cargs)
}

fn is_table_function(name: &str) -> bool {
    bicraft_dax::signature(name).is_some_and(|s| matches!(s.returns, Returns::Fixed(ValueType::Table)))
}

/// The place of `x` among the values `RANKX` ranks among ([`Engine::rank_values`]).
fn rank_among(ranked: &storage::Ranked, x: whole::Place, asc: bool, dense: bool) -> V {
    V::Num(ranked.better(x, asc, dense) as f64 + 1.0)
}

/// The place of a value among numbers (blank: 0), as `RANKX` ranks it.
fn place_of(v: &V) -> Result<whole::Place, Fail> {
    Ok(match v {
        V::Whole(n) => whole::place(*n),
        _ => whole::place_f64(num(v)?.unwrap_or(0.0)),
    })
}

fn keyword(e: &Expr) -> Option<String> {
    match e {
        Expr::Name { name, .. } => Some(name.to_ascii_uppercase()),
        _ => None,
    }
}

/// Pushes the row contexts of row `i` of `t` (a model row, plus the columns added to it);
/// returns how many.
fn push_row(t: &Tab, i: usize, rc: &mut Vec<RowB>) -> usize {
    match t {
        Tab::Rows { table, rows, ext } => {
            let Some(r) = rows.get(i) else {
                return 0;
            };
            rc.push(RowB::Row {
                table: *table,
                row: *r,
            });
            match ext {
                Some(e) => {
                    rc.push(RowB::Tuple {
                        cols: Arc::clone(&e.cols),
                        vals: e.vals.get(i).cloned().unwrap_or_default(),
                    });
                    2
                }
                None => 1,
            }
        }
        Tab::Tuples { cols, rows, .. } => match rows.row(i) {
            Some(vals) => {
                rc.push(RowB::Tuple {
                    cols: Arc::clone(cols),
                    vals,
                });
                1
            }
            None => 0,
        },
    }
}

/// The rows `picked` (positions) of `t`, in that order.
fn subset(t: &Tab, picked: &[usize]) -> Tab {
    match t {
        Tab::Rows { table, rows, ext } => Tab::Rows {
            table: *table,
            rows: Arc::new(picked.iter().filter_map(|i| rows.get(*i).copied()).collect()),
            ext: ext.as_ref().map(|e| {
                Arc::new(Ext {
                    cols: Arc::clone(&e.cols),
                    vals: picked
                        .iter()
                        .map(|i| e.vals.get(*i).cloned().unwrap_or_default())
                        .collect(),
                })
            }),
        },
        Tab::Tuples { cols, rows, .. } => Tab::Tuples {
            cols: Arc::clone(cols),
            rows: rows.subset(picked),
            levels: None,
        },
    }
}

impl<'c, 'a> Engine<'c, 'a> {
    fn new(ctx: &'c mut Ctx<'a>) -> Self {
        let model: &'a SemanticModel = ctx.model;
        let reg = Registry::of_ctx(ctx);
        CONVERT_LOCALE.with(|c| c.set(reg.locale));
        let mut tabs = reg.tabs.clone();
        // under View as, the blank rows the roles leave (`preview_eval_rls.rs`)
        if let Some(sec) = ctx.st.security.as_ref() {
            for t in &mut tabs {
                if let Some(b) = sec.blank_row_of(&t.lower) {
                    t.blank_row = Some(b);
                }
                t.hidden_blank = sec.hidden_blank_of(&t.lower);
            }
        }
        Engine {
            lang: ctx.text_order(),
            ctx,
            model,
            tabs,
            cols: reg.cols.clone(),
            tab_ix: Arc::clone(&reg.tab_ix),
            col_ix: Arc::clone(&reg.col_ix),
            rels: reg.rels.clone(),
            measures: HashMap::new(),
            refs: HashMap::default(),
            group_cols: Vec::new(),
            rolled: Vec::new(),
            type_scope: Vec::new(),
            type_tables: Vec::new(),
            outer: FCtx::default(),
            day_first: reg.day_first,
            work: 0,
            start: Instant::now(),
            max_time: max_time(),
            max_work: MAX_WORK,
            max_candidates: max_candidates(),
            col_types: HashMap::new(),
            shadow: false,
            // calculation items hold parsed expressions, not shared across threads: per query
            // (a pass over the tables without calculation groups)
            groups: calc::load(model, |t, c| {
                reg.col_ix.get(&(t.to_lowercase(), c.to_lowercase())).copied()
            }),
            selected: Vec::new(),
            store: None,
            agg_floor: usize::MAX,
            rels_synced: false,
            mem: mem::QueryMem::default(),
            in_model_measure: 0,
            show_hidden_blank: false,
            slow: Vec::new(),
            row_filters: HashMap::new(),
            group_values: false,
            wanted: Vec::new(),
            once: Vec::new(),
            facts: factrows::Facts::default(),
        }
        .with_store()
    }
}

/// What an evaluation reads of the model's shape (tables, columns, relationships, culture), without data: built once per model and kept by the session for its own model
/// (by model hash: any edit builds it again), instead of once per query, which costs
/// O(model columns) (`docs/storage-engine.md`, "Per-query costs").
pub(super) struct Registry {
    /// The hash of the model it was built from (0: not the session's model).
    model: u64,
    tabs: Vec<TabInfo>,
    cols: Vec<ColInfo>,
    tab_ix: Arc<HashMap<String, TabId>>,
    col_ix: Arc<HashMap<(String, String), ColId>>,
    rels: Vec<Rel>,
    day_first: bool,
    locale: &'static Locale,
}

impl Registry {
    /// The registry of the evaluation's model: the session's kept one when the model is the
    /// session's own and unchanged, else built (and kept, for the session's model).
    fn of_ctx(ctx: &mut Ctx<'_>) -> Arc<Registry> {
        let own = ctx.s.model.as_ref().is_some_and(|m| std::ptr::eq(m, ctx.model));
        if !own {
            return Arc::new(Registry::of(ctx.model, 0));
        }
        let hash = ctx.st.model_hash(ctx.s);
        if let Some(r) = &ctx.st.registry
            && r.model == hash
        {
            return Arc::clone(r);
        }
        let r = Arc::new(Registry::of(ctx.model, hash));
        ctx.st.registry = Some(Arc::clone(&r));
        r
    }

    fn of(model: &SemanticModel, hash: u64) -> Registry {
        let mut tabs = Vec::new();
        let mut cols = Vec::new();
        let mut tab_ix = HashMap::new();
        let mut col_ix = HashMap::new();
        for t in &model.tables {
            let ti = tabs.len();
            let lower = t.name.to_lowercase();
            tab_ix.entry(lower.clone()).or_insert(ti);
            let mut ids = Vec::new();
            for c in &t.columns {
                let ci = cols.len();
                cols.push(ColInfo {
                    table: ti,
                    name: c.name.clone(),
                    date: c.data_type == DataType::DateTime,
                    row_number: c.extra.get("type").and_then(Value::as_str) == Some("rowNumber"),
                    data: None,
                    index: None,
                    nums: None,
                    ranks: None,
                    dates: None,
                });
                col_ix.entry((lower.clone(), c.name.to_lowercase())).or_insert(ci);
                ids.push(ci);
            }
            let date_table = t
                .extra
                .get("dataCategory")
                .and_then(Value::as_str)
                .is_some_and(|c| c.eq_ignore_ascii_case("time"));
            tabs.push(TabInfo {
                name: t.name.clone(),
                lower: lower.clone(),
                cols: ids,
                rows: None,
                blank_row: None,
                hidden_blank: false,
                unique_col: None,
                date_table,
                imported: !crate::storage_mode::is_direct_query(model, t),
                query: false,
            });
        }
        let mut rels = Vec::new();
        for r in &model.relationships {
            let from = col_ix.get(&(r.from_table.to_lowercase(), r.from_column.to_lowercase()));
            let to = col_ix.get(&(r.to_table.to_lowercase(), r.to_column.to_lowercase()));
            let (Some(&from), Some(&to)) = (from, to) else {
                continue;
            };
            let (Some(from_t), Some(to_t)) = (
                cols.get(from).map(|c: &ColInfo| c.table),
                cols.get(to).map(|c: &ColInfo| c.table),
            ) else {
                continue;
            };
            if from_t == to_t {
                continue;
            }
            let is = |c: Option<&str>, v: &str| c.is_some_and(|c| c.eq_ignore_ascii_case(v));
            rels.push(Rel {
                from,
                to,
                from_t,
                to_t,
                active: r.is_active,
                dir: if is(r.cross_filtering_behavior.as_deref(), "bothDirections") {
                    Dir::Both
                } else {
                    Dir::Single
                },
                from_one: is(r.from_cardinality.as_deref(), "one"),
                to_one: !is(r.to_cardinality.as_deref(), "many"),
                maps: [None, None],
            });
        }
        let day_first = !model
            .culture
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case("en-US"));
        let locale = model
            .culture
            .as_deref()
            .and_then(Locale::find)
            .unwrap_or(Locale::en_us());
        Registry {
            model: hash,
            tabs,
            cols,
            tab_ix: Arc::new(tab_ix),
            col_ix: Arc::new(col_ix),
            rels,
            day_first,
            locale,
        }
    }
}

impl<'c, 'a> Engine<'c, 'a> {
    /// The storage engine's caches: those the session kept for this model and data.
    fn with_store(mut self) -> Self {
        self.ctx.st.activity.begin();
        let m = &self.ctx.st.memory;
        self.mem = mem::QueryMem::new(m.query_cap(), m.pool(), m.background);
        // under a memory limit, the codes this evaluation unpacks are reserved too (lot 5)
        self.ctx.st.memory.unpack_refused = None;
        self.ctx.st.in_query = true;
        self.ctx.st.memory.begin_evaluation();
        let m = &self.ctx.st.memory;
        if m.pool().limit().is_some() {
            let gate = super::store::UnpackGate {
                pool: m.pool(),
                class: m.kept_class(),
                held: Vec::new(),
                refused: None,
            };
            super::store::UNPACK.with(|u| *u.borrow_mut() = Some(gate));
        }
        // a backup still to move to its file (no background work ran since it was opened)
        if self.ctx.st.memory.spill_pending {
            self.ctx.st.spill_now();
        }
        self.agg_floor = storage::aggs::agg_floor(&self.ctx.st.aggs_config);
        if storage_engine() {
            let key = {
                let s = self.ctx.s;
                let st = &mut *self.ctx.st;
                let mut h = std::collections::hash_map::DefaultHasher::new();
                std::hash::Hash::hash(&(st.model_hash(s), st.generation), &mut h);
                std::hash::Hasher::finish(&h)
            };
            let kept = self.ctx.st.storage.take();
            let (pool, class) = (self.ctx.st.memory.pool(), self.ctx.st.memory.kept_class());
            let mut store = storage::Store::reuse(kept, key, pool, class);
            // what the measures of this evaluation say (a query may redefine some): part of the
            // keys of results kept by expression text
            store.measures = self.measure_facts().fingerprint;
            // under a memory budget its cached aggregations take at most a quarter of it
            store.cap = self.ctx.st.memory.budget().map_or(0, |b| (b / 4).max(1));
            self.store = Some(store);
        }
        self
    }

    fn tick(&mut self, n: usize) -> Result<(), Fail> {
        self.work = self.work.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
        if self.work > self.max_work {
            return unsupported(WORK_CAP);
        }
        if self.start.elapsed() > self.max_time {
            return unsupported(TIME_CAP);
        }
        if self.ctx.s.is_cancelled() {
            return unsupported(crate::CANCELLED);
        }
        Ok(())
    }

    // --- registry ---------------------------------------------------------------------------

    fn table_id(&self, name: &str) -> Option<TabId> {
        self.tab_ix.get(&name.to_lowercase()).copied()
    }

    fn col_id(&self, table: &str, col: &str) -> Option<ColId> {
        self.col_ix
            .get(&(table.to_lowercase(), col.to_lowercase()))
            .copied()
    }

    fn col_table(&self, c: ColId) -> Result<TabId, Fail> {
        match self.cols.get(c) {
            Some(i) => Ok(i.table),
            None => internal(),
        }
    }

    fn col_name(&self, c: ColId) -> String {
        let Some(i) = self.cols.get(c) else {
            return String::new();
        };
        let t = self.tabs.get(i.table).map_or("", |t| t.name.as_str());
        format!("'{t}'[{}]", i.name)
    }

    fn table_cols(&self, t: TabId) -> Vec<ColId> {
        self.tabs.get(t).map(|t| t.cols.clone()).unwrap_or_default()
    }

    /// The columns whose values a row of `t` holds (all but the row number).
    fn value_cols(&self, t: TabId) -> Vec<ColId> {
        self.table_cols(t)
            .into_iter()
            .filter(|c| self.cols.get(*c).is_some_and(|i| !i.row_number))
            .collect()
    }

    /// The columns of a table value, in the order of [`Engine::tab_values`].
    fn tab_cols(&self, t: &Tab) -> Vec<TCol> {
        match t {
            Tab::Rows { table, ext, .. } => {
                let mut out: Vec<TCol> = self.value_cols(*table).into_iter().map(TCol::of).collect();
                if let Some(e) = ext {
                    out.extend(e.cols.iter().cloned());
                }
                out
            }
            Tab::Tuples { cols, .. } => cols.as_ref().clone(),
        }
    }

    /// The name of a column of a table value.
    fn tcol_name(&self, c: &TCol) -> String {
        match (&c.name, c.lin.and_then(|l| self.cols.get(l))) {
            (Some(n), _) => n.clone(),
            (None, Some(i)) => i.name.clone(),
            (None, None) => "Value".to_string(),
        }
    }

    /// The value of the column `[name]` an iterator added (no lineage) or of a query's own table
    /// ([`query_tables`]), from the innermost row context that has a column of that name; `None`
    /// when that is a model column (or none).
    fn ext_value(&self, name: &str, rc: &[RowB]) -> Option<V> {
        for b in rc.iter().rev() {
            match b {
                RowB::Row { table, row } => {
                    let t = self.tabs.get(*table);
                    let own = t
                        .into_iter()
                        .flat_map(|t| &t.cols)
                        .find_map(|c| self.cols.get(*c).filter(|i| i.name.eq_ignore_ascii_case(name)));
                    if let Some(c) = own {
                        // a query's own table: its column, even where a measure has its name
                        let d = c.data.as_ref().filter(|_| t.is_some_and(|t| t.query))?;
                        let code = d.codes.get(*row as usize).unwrap_or(0);
                        return Some(d.values.get(code as usize).map_or(V::Blank, V::of_cell));
                    }
                }
                RowB::Tuple { cols, vals } => {
                    if let Some(i) = cols
                        .iter()
                        .position(|c| self.tcol_name(c).eq_ignore_ascii_case(name))
                    {
                        let c = cols.get(i)?;
                        return if c.lin.is_none() {
                            Some(vals.get(i).cloned().unwrap_or(V::Blank))
                        } else {
                            None
                        };
                    }
                }
            }
        }
        None
    }

    /// Runs `f`, a load of the model's data (a table's rows, a column), outside the time cap: the
    /// load is not the evaluation's work, and how long it takes depends on the machine's load
    /// (a Power Query table of 200,000 rows loaded in 1 s on a quiet machine and past the 5 s
    /// cap on a loaded one, measured); the time it took is given back to the evaluation.
    fn loading<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let started = Instant::now();
        let r = f(self);
        self.start = self.start.checked_add(started.elapsed()).unwrap_or(self.start);
        r
    }

    fn rows(&mut self, t: TabId) -> Result<usize, Fail> {
        let Some(info) = self.tabs.get(t) else {
            return internal();
        };
        if let Some(n) = info.rows {
            return Ok(n);
        }
        if let Some(n) = self.group_rows(t) {
            return Ok(n);
        }
        let name = info.name.clone();
        let n = self.loading(|e| e.ctx.rows(&name))?;
        if let Some(info) = self.tabs.get_mut(t) {
            info.rows = Some(n);
        }
        Ok(n)
    }

    fn col(&mut self, c: ColId) -> Result<Arc<ColData>, Fail> {
        let Some(info) = self.cols.get(c) else {
            return internal();
        };
        if let Some(d) = &info.data {
            return Ok(Arc::clone(d));
        }
        let (t, name) = (info.table, info.name.clone());
        let tname = self.tabs.get(t).map(|t| t.name.clone()).unwrap_or_default();
        // a calculation group's rows are its items (never the stored ones)
        let d = match self.group_col_data(c) {
            Some(d) => Arc::new(d?),
            None => self.loading(|e| e.ctx.column(&tname, &name))?,
        };
        if d.rows() != self.rows(t)? {
            return dax_error(format!("columns of '{tname}' have different lengths"));
        }
        if let Some(info) = self.cols.get_mut(c) {
            info.data = Some(Arc::clone(&d));
        }
        Ok(d)
    }

    fn index(&mut self, c: ColId) -> Result<Arc<HashMap<Key, u32>>, Fail> {
        if let Some(i) = self.cols.get(c).and_then(|i| i.index.clone()) {
            return Ok(i);
        }
        let d = self.col(c)?;
        let dv = d.derived.get();
        if dv.index.get().is_none() {
            // part of the column once built (lot 5: reserved first, counted with it after the query)
            self.keep_charge(
                &|| "a column's value index".into(),
                d.values.len().saturating_mul(48),
            )?;
        }
        // texts keyed as the column stores them (en-US: ASCII case only), so every stored value
        // has its own key: a value looked up (`TREATAS`, a table of values as a filter) finds the
        // stored value it is, as Desktop 2.161.732.0 matched `TREATAS({"ΩMEGA"}, …)` to `Ωmega`
        // only (docs/formats/export-data.md)
        let keys = self.text_keys();
        let m = Arc::clone(dv.index.get_or_init(|| {
            let mut m = HashMap::with_capacity(d.values.len());
            for (code, v) in d.values.iter().enumerate().skip(1) {
                if let (Some(k), Ok(code)) = (V::of_cell(v).stored_key(&keys), u32::try_from(code)) {
                    m.entry(k).or_insert(code);
                }
            }
            Arc::new(m)
        }));
        if let Some(info) = self.cols.get_mut(c) {
            info.index = Some(Arc::clone(&m));
        }
        Ok(m)
    }

    fn nums(&mut self, c: ColId) -> Result<Arc<Vec<Option<f64>>>, Fail> {
        if let Some(n) = self.cols.get(c).and_then(|i| i.nums.clone()) {
            return Ok(n);
        }
        let d = self.col(c)?;
        let dv = d.derived.get();
        if dv.nums.get().is_none() {
            self.keep_charge(&|| "a column's numbers".into(), d.values.len().saturating_mul(16))?;
        }
        let n = Arc::clone(
            dv.nums
                .get_or_init(|| Arc::new(d.values.iter().map(as_num).collect::<Vec<_>>())),
        );
        if let Some(info) = self.cols.get_mut(c) {
            info.nums = Some(Arc::clone(&n));
        }
        Ok(n)
    }

    fn ranks(&mut self, c: ColId) -> Result<Arc<Vec<u32>>, Fail> {
        if let Some(r) = self.cols.get(c).and_then(|i| i.ranks.clone()) {
            return Ok(r);
        }
        let d = self.col(c)?;
        if d.derived.get().ranks.get().is_none() {
            // the ranks, the codes by rank and the sort's order
            self.keep_charge(
                &|| "a column's sort ranks".into(),
                d.values.len().saturating_mul(16),
            )?;
        }
        let rank = Arc::new(self.rank_table(&d).0.clone());
        if let Some(info) = self.cols.get_mut(c) {
            info.ranks = Some(Arc::clone(&rank));
        }
        Ok(rank)
    }

    /// Sorted (day, value) of every non-blank value of a date column.
    fn all_dates(&mut self, c: ColId) -> Result<Arc<Vec<(i64, f64)>>, Fail> {
        if let Some(d) = self.cols.get(c).and_then(|i| i.dates.clone()) {
            return Ok(d);
        }
        let d = self.col(c)?;
        let mut out: Vec<(i64, f64)> = d
            .values
            .iter()
            .skip(1)
            .filter_map(as_num)
            .filter(|x| x.is_finite() && x.abs() < 3_000_000.0)
            .map(|x| (x.floor() as i64, x))
            .collect();
        out.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then(a.1.partial_cmp(&b.1).unwrap_or(Ordering::Equal))
        });
        out.dedup_by_key(|p| p.0);
        let out = Arc::new(out);
        if let Some(info) = self.cols.get_mut(c) {
            info.dates = Some(Arc::clone(&out));
        }
        Ok(out)
    }

    /// Code of a value in a column (`Some(0)`: blank; `None`: not in the column).
    fn code_of(&mut self, c: ColId, v: &V) -> Result<Option<u32>, Fail> {
        let Some(k) = v.stored_key(&self.text_keys()) else {
            return Ok(Some(0));
        };
        Ok(self.index(c)?.get(&k).copied())
    }

    /// Whether `e` is a constant: it reads no column (of `t` or any other) and is pure, as the
    /// predicate compiler takes constants (literals, scalar variables, operators and pure
    /// functions over them).
    /// A variable counts when its own expression did ([`reads_data`]).
    fn is_constant(&mut self, e: &Expr, t: TabId, s: &Scope) -> Result<bool, Fail> {
        if reads_data(e, s.env, 0) {
            return Ok(false);
        }
        let mut deps = Vec::new();
        Ok(self.row_deps(s.fc, e, t, s.env, &mut deps, 0)? && deps.is_empty())
    }

    /// The binding of a scalar variable: [`Bind::C`] when its expression reads data.
    fn scalar_bind(&mut self, e: &Expr, s: &Scope) -> Result<Bind, Fail> {
        let v = self.scalar(e, s)?;
        Ok(if reads_data(e, s.env, 0) {
            Bind::C(v)
        } else {
            Bind::S(v)
        })
    }

    /// Whether `col` names a model column and `value` is a constant: `col = value`, `==`, `<>`
    /// and `IN` then match texts as the column stores them ([`same_value`]). Desktop
    /// 2.161.732.0 did so for literals, a variable holding one and `"ЖуК" & ""`, but compared by
    /// `=` (case ignored in every script) a value read from a row or computed from columns
    /// (`UPPER(Words[Word])`, `MINX(…)`, `[W]`), and ranges always (docs/formats/export-data.md).
    fn column_against_constant(&mut self, col: &Expr, value: &Expr, s: &Scope) -> Result<bool, Fail> {
        // asked for each row: what the expressions' forms tell comes first
        if !matches!(col, Expr::Column { .. }) || reads_data(value, s.env, 0) {
            return Ok(false);
        }
        match self.model_col_of(col, s).filter(|c| self.imported_col(*c)) {
            Some(_) if matches!(value, Expr::Str { .. }) => Ok(true),
            Some(c) => {
                let t = self.col_table(c)?;
                self.is_constant(value, t, s)
            }
            None => Ok(false),
        }
    }

    /// Whether column `c` holds imported rows (its table is not DirectQuery): such a column
    /// stores its texts as the engine identifies them, which a constant is matched against
    /// ([`same_value`]). A DirectQuery column compares by `=`, as its source is folded
    /// (`preview_dq.rs`; Desktop's own rule was observed on an imported column only).
    fn imported_col(&self, c: ColId) -> bool {
        self.cols
            .get(c)
            .and_then(|i| self.tabs.get(i.table))
            .is_some_and(|t| t.imported)
    }

    /// The model column `e` reads: `T[c]`, or `[c]` naming one in the row context
    /// (`FILTER(ALL(T[c]), [c] = …)`); `None` for anything else.
    fn model_col_of(&mut self, e: &Expr, s: &Scope) -> Option<ColId> {
        match e {
            Expr::Column {
                table: None,
                name,
                variation: None,
                ..
            } if self.measure_def(None, name).is_none() => self.resolve_col(e, None, name, s.rc).ok(),
            _ => self.col_ref(e),
        }
    }

    /// Whether `lhs IN rhs` matches texts as a column stores them ([`same_value`]): each item of
    /// `lhs` (one, or a tuple's) is a model column against a constructor whose cells in its place
    /// are constants (`Words[Word] IN {"x"}`, `(T[a], T[b]) IN {("x", "y")}`), or each is a
    /// constant against a table whose column in its place is a model column's (`"x" IN
    /// VALUES(Words[Word])`, `("x", "y") IN SUMMARIZE(T, T[a], T[b])`). Desktop 2.161.732.0
    /// matched these so, and by `=` a row's values (`[W] IN VALUES(…)`, `(T[a], T[b]) IN {([p],
    /// [q])}`), a computed table (`"x" IN {"X"}`) and a tuple with one computed item, its other
    /// items too (`(UPPER(T[a]), T[b]) IN {("Ω", "Ж")}` kept `ω, Ж` and `Ω, ж`).
    fn in_stored(&mut self, lhs: &Expr, rhs: &Expr, t: &Tab, s: &Scope) -> Result<bool, Fail> {
        Ok(self.in_stored_items(lhs, rhs, t, s)?.iter().all(|b| *b))
    }

    /// [`Engine::in_stored`] item by item.
    fn in_stored_items(&mut self, lhs: &Expr, rhs: &Expr, t: &Tab, s: &Scope) -> Result<Vec<bool>, Fail> {
        let items: Vec<&Expr> = match lhs {
            Expr::Tuple { items, .. } => items.iter().collect(),
            other => vec![other],
        };
        let mut out = Vec::with_capacity(items.len());
        if let Expr::TableCtor { rows, .. } = rhs {
            for (i, item) in items.iter().enumerate() {
                let mut stored = self.model_col_of(item, s).is_some();
                for r in rows {
                    if !stored {
                        break;
                    }
                    let cell = match r {
                        Expr::Tuple { items: cells, .. } => cells.get(i),
                        other if items.len() == 1 => Some(other),
                        _ => None,
                    };
                    stored = match cell {
                        Some(c) => self.column_against_constant(item, c, s)?,
                        None => false,
                    };
                }
                out.push(stored);
            }
            return Ok(out);
        }
        let cols = self.tab_cols(t);
        for (i, item) in items.iter().enumerate() {
            let lin = cols
                .get(i)
                .filter(|_| cols.len() == items.len())
                .and_then(|c| c.lin)
                .filter(|c| self.imported_col(*c));
            out.push(match lin {
                Some(c) => {
                    let tt = self.col_table(c)?;
                    self.is_constant(item, tt, s)?
                }
                None => false,
            });
        }
        Ok(out)
    }

    /// How the engine stores the texts DAX computes in this model ([`V::stored_key`]): texts
    /// equal under the model culture's `TextStorage` (en-US: ASCII case only) are one value.
    fn text_keys(&self) -> bicraft_vertipaq::system::TextStorage {
        bicraft_vertipaq::system::TextStorage::for_culture(
            self.model.culture.as_deref().unwrap_or("en-US"),
            false,
        )
    }

    /// Code map of a relationship: `from_to` maps from-column codes to to-column codes.
    fn rel_map(&mut self, r: usize, from_to: bool) -> Result<Arc<Vec<u32>>, Fail> {
        Ok(self.rel_entry(r, from_to)?.0)
    }

    /// [`Engine::rel_map`], with: some non-blank code maps to none. Kept by the session for
    /// every later query on the same model and data (`preview_eval_rels.rs`).
    fn rel_entry(&mut self, r: usize, from_to: bool) -> Result<(Arc<Vec<u32>>, bool), Fail> {
        let slot = usize::from(!from_to);
        let Some(rel) = self.rels.get(r) else {
            return internal();
        };
        if let Some(m) = rel.maps.get(slot).and_then(Clone::clone) {
            return Ok(m);
        }
        let (src, dst) = if from_to {
            (rel.from, rel.to)
        } else {
            (rel.to, rel.from)
        };
        let src = self.col(src)?;
        let dst = self.col(dst)?;
        let m = self.rel_map_of(&src, &dst);
        let m = (m.map, m.unmatched);
        if let Some(s) = self.rels.get_mut(r).and_then(|rel| rel.maps.get_mut(slot)) {
            *s = Some(m.clone());
        }
        Ok(m)
    }

    /// Whether `t` has a virtual blank row: some active relationship where it is the one side
    /// has keys on the other side that it does not hold, or a table joined to it one-to-one
    /// (through active one-to-one relationships) has one: the engine gives both sides of a
    /// one-to-one relationship a blank row when either has one (Desktop 2.160).
    /// Whether View as hides `t`'s blank row ([`TabInfo::hidden_blank`]).
    fn hides_blank(&self, t: TabId) -> bool {
        self.tabs.get(t).is_some_and(|i| i.hidden_blank)
    }

    fn has_blank_row(&mut self, t: TabId) -> Result<bool, Fail> {
        if self.show_hidden_blank && self.hides_blank(t) {
            return Ok(true);
        }
        if let Some(b) = self.tabs.get(t).and_then(|i| i.blank_row) {
            return Ok(b);
        }
        // the tables joined one-to-one to `t`, `t` first
        let mut group = vec![t];
        let mut i = 0;
        while let Some(x) = group.get(i).copied() {
            i = i.saturating_add(1);
            for r in &self.rels {
                if !(r.active && r.from_one && r.to_one) {
                    continue;
                }
                let y = if r.from_t == x {
                    r.to_t
                } else if r.to_t == x {
                    r.from_t
                } else {
                    continue;
                };
                if !group.contains(&y) {
                    group.push(y);
                }
            }
        }
        let mut any = false;
        for x in &group {
            any |= match self.tabs.get(*x).and_then(|i| i.blank_row) {
                Some(b) => b,
                None => self.own_blank_row(*x, 0)?,
            };
        }
        for x in group {
            if let Some(info) = self.tabs.get_mut(x)
                && info.blank_row.is_none()
            {
                info.blank_row = Some(any);
            }
        }
        Ok(self.tabs.get(t).and_then(|i| i.blank_row).unwrap_or(any))
    }

    /// [`Engine::has_blank_row`] from `t`'s own relationships: some active relationship where
    /// it is the one side has keys on the other side that it does not hold, or a blank row on
    /// the other side (its key is blank: a snowflake's blank row reaches the next table, Power
    /// BI Desktop 2.161.851.0, `tests/dax_related_active`), `depth` tables away at most
    /// [`MAX_HOPS`].
    fn own_blank_row(&mut self, t: TabId, depth: usize) -> Result<bool, Fail> {
        let mut found = false;
        for r in 0..self.rels.len() {
            let Some(rel) = self.rels.get(r) else {
                continue;
            };
            if !rel.active {
                continue;
            }
            let other_from = if rel.to_t == t && rel.to_one {
                true
            } else if rel.from_t == t && rel.from_one {
                false
            } else {
                continue;
            };
            let other_col = if other_from { rel.from } else { rel.to };
            let (other_t, other_one) = if other_from {
                (rel.from_t, rel.from_one)
            } else {
                (rel.to_t, rel.to_one)
            };
            let (_, unmatched_value) = self.rel_entry(r, other_from)?;
            let data = self.col(other_col)?;
            let blank_key = self.blank_code_kept(&data)?;
            if unmatched_value || blank_key {
                found = true;
                break;
            }
            if !other_one && other_t != t && depth < MAX_HOPS {
                let other_blank = match self.tabs.get(other_t).and_then(|i| i.blank_row) {
                    Some(b) => b,
                    None => self.own_blank_row(other_t, depth.saturating_add(1))?,
                };
                if other_blank {
                    found = true;
                    break;
                }
            }
        }
        Ok(found)
    }

    fn unique_col(&mut self, t: TabId) -> Result<Option<ColId>, Fail> {
        if let Some(u) = self.tabs.get(t).and_then(|i| i.unique_col) {
            return Ok(u);
        }
        let n = self.rows(t)?;
        let mut found = None;
        for c in self.table_cols(t) {
            let Ok(d) = self.col(c) else {
                continue;
            };
            // (whether some row is blank is kept by the session: a scan of the rows otherwise)
            if d.values.len() == n.saturating_add(1)
                && !self.blank_code_kept(&d).unwrap_or_else(|_| d.codes.contains(&0))
            {
                found = Some(c);
                break;
            }
        }
        if let Some(info) = self.tabs.get_mut(t) {
            info.unique_col = Some(found);
        }
        Ok(found)
    }

    /// `t` and the tables it reaches through active many-to-one relationships (its expanded
    /// table).
    fn expanded(&self, t: TabId) -> Vec<(TabId, Option<(usize, TabId)>)> {
        self.expanded_by(t, &|_, r| r.active)
    }

    /// [`Self::expanded`] through the relationships `fc` leaves usable: active there
    /// (`USERELATIONSHIP` activates one) and not cut by `CROSSFILTER(…, NONE)`, what `RELATED`
    /// follows (Power BI Desktop 2.161.851.0, `tests/dax_related_active`).
    fn expanded_in(&self, fc: &FCtx, t: TabId) -> Vec<(TabId, Option<(usize, TabId)>)> {
        if fc.rels.is_empty() {
            return self.expanded(t);
        }
        self.expanded_by(t, &|i, _| {
            let (active, dir) = self.rel_state(fc, i);
            active && dir != Dir::None
        })
    }

    fn expanded_by(
        &self,
        t: TabId,
        usable: &dyn Fn(usize, &Rel) -> bool,
    ) -> Vec<(TabId, Option<(usize, TabId)>)> {
        let mut out: Vec<(TabId, Option<(usize, TabId)>)> = vec![(t, None)];
        let mut frontier = vec![t];
        for _ in 0..MAX_HOPS {
            let mut next = Vec::new();
            for x in &frontier {
                for (ri, r) in self.rels.iter().enumerate() {
                    if usable(ri, r) && r.from_t == *x && r.to_one && !out.iter().any(|(y, _)| *y == r.to_t) {
                        out.push((r.to_t, Some((ri, *x))));
                        next.push(r.to_t);
                    }
                }
            }
            frontier = next;
        }
        out
    }

    fn expanded_cols(&self, t: TabId) -> HashSet<ColId> {
        self.expanded(t)
            .iter()
            .flat_map(|(x, _)| self.table_cols(*x))
            .collect()
    }

    // --- masks ------------------------------------------------------------------------------

    fn rel_state(&self, fc: &FCtx, r: usize) -> (bool, Dir) {
        let Some(rel) = self.rels.get(r) else {
            return (false, Dir::None);
        };
        let mut st = (rel.active, rel.dir);
        for o in fc.rels.iter().filter(|o| o.rel == r) {
            if let Some(a) = o.active {
                st.0 = a;
            }
            if let Some(d) = o.dir {
                st.1 = d;
            }
        }
        st
    }

    /// Visible rows of `t` (one more slot: the virtual blank row); `None`: all rows.
    fn mask(&mut self, fc: &FCtx, t: TabId) -> Result<Option<Arc<Vec<bool>>>, Fail> {
        if fc.filters.is_empty() {
            return Ok(None);
        }
        if let Some(m) = fc.memo.borrow().get(&t) {
            return Ok(m.clone());
        }
        let m = if self.store.is_some() {
            match self.pred(fc, t)? {
                Some(p) => Some(Arc::new(self.materialize(&p)?)),
                None => None,
            }
        } else {
            let mut visited = vec![false; self.tabs.len()];
            self.mask_from(fc, t, None, &mut visited, 0)?.map(Arc::new)
        };
        if let Some(m) = &m {
            let n = m.len();
            self.hold_mask(m, &move || format!("a row mask of {n} rows"))?;
        }
        fc.memo.borrow_mut().insert(t, m.clone());
        Ok(m)
    }

    fn mask_from(
        &mut self,
        fc: &FCtx,
        t: TabId,
        via: Option<usize>,
        visited: &mut [bool],
        depth: usize,
    ) -> Result<Option<Vec<bool>>, Fail> {
        let n = self.rows(t)?;
        let mut acc: Option<Vec<bool>> = None;
        for f in fc.filters.iter().filter(|f| f.table == t) {
            let m = self.filter_rows(fc, f, n)?;
            and_into(&mut acc, m);
        }
        if depth >= MAX_FILTER_HOPS {
            return Ok(acc);
        }
        if let Some(v) = visited.get_mut(t) {
            *v = true;
        }
        for r in 0..self.rels.len() {
            if via == Some(r) {
                continue;
            }
            let (active, dir) = self.rel_state(fc, r);
            if !active || dir == Dir::None {
                continue;
            }
            let Some(rel) = self.rels.get(r) else {
                continue;
            };
            let (other, t_is_from) = if rel.from_t == t {
                (rel.to_t, true)
            } else if rel.to_t == t {
                (rel.from_t, false)
            } else {
                continue;
            };
            // filters flow into the from (many) side, and into the to side when both ways
            if !t_is_from && dir != Dir::Both {
                continue;
            }
            if visited.get(other).copied().unwrap_or(true) {
                continue;
            }
            let Some(sub) = self.mask_from(fc, other, Some(r), visited, depth.saturating_add(1))? else {
                continue;
            };
            let m = self.propagate(r, !t_is_from, &sub, n)?;
            and_into(&mut acc, m);
        }
        if let Some(v) = visited.get_mut(t) {
            *v = false;
        }
        Ok(acc)
    }

    /// Rows of the table at one end of relationship `r` allowed by the visible rows `sub` of the
    /// table at the other end (`other_is_from`: `sub` is the from side's).
    fn propagate(
        &mut self,
        r: usize,
        other_is_from: bool,
        sub: &[bool],
        n_t: usize,
    ) -> Result<Vec<bool>, Fail> {
        let (tc, t_ok, t_blank) = self.propagate_codes(r, other_is_from, sub)?;
        let tcd = self.col(tc)?;
        self.tick(tcd.codes.len())?;
        let mut m: Vec<bool> = tcd
            .codes
            .iter()
            .map(|c| t_ok.get(*c as usize).copied().unwrap_or(false))
            .collect();
        m.resize(n_t, false);
        m.push(t_blank);
        Ok(m)
    }

    /// [`Engine::propagate`] as allowed codes: the column of `t` at its end of `r`, which of its
    /// codes are allowed, and whether `t`'s virtual blank row is.
    fn propagate_codes(
        &mut self,
        r: usize,
        other_is_from: bool,
        sub: &[bool],
    ) -> Result<(ColId, Vec<bool>, bool), Fail> {
        let Some(rel) = self.rels.get(r) else {
            return internal();
        };
        let (oc, tc) = if other_is_from {
            (rel.from, rel.to)
        } else {
            (rel.to, rel.from)
        };
        let (other_one, t_one) = if other_is_from {
            (rel.from_one, rel.to_one)
        } else {
            (rel.to_one, rel.from_one)
        };
        let ocd = self.col(oc)?;
        self.tick(ocd.codes.len())?;
        let mut o_ok = vec![false; ocd.values.len()];
        for (row, code) in ocd.codes.iter().enumerate() {
            if sub.get(row).copied().unwrap_or(false)
                && let Some(s) = o_ok.get_mut(*code as usize)
            {
                *s = true;
            }
        }
        let o_blank = sub.get(ocd.codes.len()).copied().unwrap_or(false);
        // t codes → o codes
        let t2o = self.rel_map(r, !other_is_from)?;
        let t_ok: Vec<bool> = t2o
            .iter()
            .map(|oc| {
                if *oc == NONE {
                    other_one && o_blank
                } else {
                    o_ok.get(*oc as usize).copied().unwrap_or(false)
                }
            })
            .collect();
        let t_blank = if t_one && other_one {
            // one-to-one: the blank rows go together; a row without a partner goes with the
            // other side's blank row, never the other way (Desktop 2.160)
            o_blank
        } else if t_one {
            // a key without a row, or the other side's own blank row (its key is blank: a
            // snowflake's blank row reaches the next table's, Power BI Desktop 2.161.851.0,
            // `tests/dax_related_active`)
            let o2t = self.rel_map(r, other_is_from)?;
            o_blank || o_ok.iter().zip(o2t.iter()).any(|(ok, m)| *ok && *m == NONE)
        } else {
            t_ok.first().copied().unwrap_or(false)
        };
        Ok((tc, t_ok, t_blank))
    }

    fn filter_rows(&mut self, fc: &FCtx, f: &Filter, n: usize) -> Result<Vec<bool>, Fail> {
        match &f.kind {
            FKind::Link(l) => Ok(match self.link_rows(fc, f.table, l, n)? {
                Some(m) => m,
                None => vec![true; n.saturating_add(1)],
            }),
            FKind::Codes(allowed) => {
                let Some(c) = f.cols.first().copied() else {
                    return internal();
                };
                let d = self.col(c)?;
                self.tick(n)?;
                let mut m: Vec<bool> = d
                    .codes
                    .iter()
                    .map(|code| allowed.get(*code as usize).copied().unwrap_or(false))
                    .collect();
                m.resize(n, false);
                m.push(allowed.first().copied().unwrap_or(false));
                Ok(m)
            }
            FKind::Code(x) => {
                let Some(c) = f.cols.first().copied() else {
                    return internal();
                };
                let d = self.col(c)?;
                self.tick(n)?;
                let mut m: Vec<bool> = d.codes.iter().map(|code| code == x).collect();
                m.resize(n, false);
                m.push(*x == 0);
                Ok(m)
            }
            FKind::Rows(m) => {
                let mut m = m.as_ref().clone();
                m.resize(n.saturating_add(1), false);
                Ok(m)
            }
            FKind::Fact(k, i) => Ok(self.fact_mask(k, *i)?.as_ref().clone()),
            FKind::Cond(k) => Ok(self.cond_mask(k)?.as_ref().clone()),
        }
    }

    /// Distinct codes of a column among the rows visible in `fc` (with the virtual blank row
    /// when `blank_row` and it is visible).
    fn values_codes(&mut self, fc: &FCtx, c: ColId, blank_row: bool) -> Result<Vec<u32>, Fail> {
        if self.store.is_some()
            && let Some(codes) = self.values_codes_storage(fc, c, blank_row)?
        {
            return Ok(codes);
        }
        let t = self.col_table(c)?;
        let d = self.col(c)?;
        let mask = self.mask(fc, t)?;
        self.tick(d.codes.len())?;
        let mut seen = vec![false; d.values.len()];
        for (row, code) in d.codes.iter().enumerate() {
            if visible(mask.as_ref(), row)
                && let Some(s) = seen.get_mut(*code as usize)
            {
                *s = true;
            }
        }
        if blank_row
            && visible(mask.as_ref(), d.codes.len())
            && self.has_blank_row(t)?
            && let Some(s) = seen.first_mut()
        {
            *s = true;
        }
        Ok(seen
            .iter()
            .enumerate()
            .filter(|(_, s)| **s)
            .filter_map(|(i, _)| u32::try_from(i).ok())
            .collect())
    }

    fn value_of_code(&mut self, c: ColId, code: u32) -> Result<V, Fail> {
        Ok(self
            .col(c)?
            .values
            .get(code as usize)
            .map_or(V::Blank, V::of_cell))
    }

    fn visible_rows(&mut self, fc: &FCtx, t: TabId) -> Result<Vec<u32>, Fail> {
        if self.store.is_some() {
            return self.visible_rows_storage(fc, t);
        }
        let n = self.rows(t)?;
        let mask = self.mask(fc, t)?;
        self.tick(n)?;
        Ok((0..n)
            .filter(|r| visible(mask.as_ref(), *r))
            .filter_map(|r| u32::try_from(r).ok())
            .collect())
    }

    // --- filters ----------------------------------------------------------------------------

    fn codes_filter(&mut self, c: ColId, codes: &[u32]) -> Result<Filter, Fail> {
        if let Some(first) = codes.first().copied()
            && codes.iter().all(|x| *x == first)
        {
            return Ok(Filter {
                table: self.col_table(c)?,
                cols: Arc::new(vec![c]),
                kind: FKind::Code(first),
            });
        }
        let d = self.col(c)?;
        let mut allowed = vec![false; d.values.len()];
        for code in codes {
            if let Some(s) = allowed.get_mut(*code as usize) {
                *s = true;
            }
        }
        Ok(Filter {
            table: self.col_table(c)?,
            cols: Arc::new(vec![c]),
            kind: FKind::Codes(Arc::new(allowed)),
        })
    }

    /// The filters a table value places when used as a filter.
    fn tab_filters(&mut self, fc: &FCtx, tab: &Tab) -> Result<Vec<Filter>, Fail> {
        match tab {
            Tab::Rows { table, rows, .. } => {
                let n = self.rows(*table)?;
                let mut m = vec![false; n.saturating_add(1)];
                for r in rows.iter() {
                    if let Some(s) = m.get_mut(*r as usize) {
                        *s = true;
                    }
                }
                self.rows_filters(fc, *table, m)
            }
            Tab::Tuples { cols, rows, .. } => {
                // Columns without lineage (computed ones) filter nothing.
                let at: Vec<usize> = (0..cols.len())
                    .filter(|i| cols.get(*i).is_some_and(|c| c.lin.is_some()))
                    .collect();
                let lineage: Vec<ColId> = cols.iter().filter_map(|c| c.lin).collect();
                // none at all: no filter (`CALCULATE(…, {"East"})`; Desktop 2.160)
                let Some(first) = lineage.first().copied() else {
                    return Ok(Vec::new());
                };
                if lineage.len() == 1
                    && let Some(codes) = self.tuple_codes(tab, first)?
                {
                    // held as codes: the codes the lookups below would give
                    return Ok(vec![self.codes_filter(first, &codes)?]);
                }
                let projected: Vec<Vec<V>>;
                let rows: &Vec<Vec<V>> = if at.len() == cols.len() {
                    rows
                } else {
                    projected = rows
                        .iter()
                        .map(|r| {
                            at.iter()
                                .map(|i| r.get(*i).cloned().unwrap_or(V::Blank))
                                .collect()
                        })
                        .collect();
                    &projected
                };
                let t = self.col_table(first)?;
                for c in &lineage {
                    if self.col_table(*c)? != t {
                        return unsupported("a filter table whose columns come from several tables");
                    }
                }
                if lineage.len() == 1 {
                    let mut codes = Vec::with_capacity(rows.len());
                    for r in rows.iter() {
                        if let Some(code) = self.code_of(first, r.first().unwrap_or(&V::Blank))? {
                            codes.push(code);
                        }
                    }
                    return Ok(vec![self.codes_filter(first, &codes)?]);
                }
                let mut set: HashSet<Vec<u32>> = HashSet::new();
                for r in rows.iter() {
                    let mut key = Vec::with_capacity(lineage.len());
                    for (c, v) in lineage.iter().zip(r) {
                        match self.code_of(*c, v)? {
                            Some(code) => key.push(code),
                            None => break,
                        }
                    }
                    if key.len() == lineage.len() {
                        set.insert(key);
                    }
                }
                let datas = lineage
                    .iter()
                    .map(|c| self.col(*c))
                    .collect::<Result<Vec<_>, _>>()?;
                let n = self.rows(t)?;
                self.tick(n.saturating_mul(lineage.len()))?;
                let mut m: Vec<bool> = (0..n)
                    .map(|row| {
                        let key: Vec<u32> = datas.iter().map(|d| d.codes.get(row).unwrap_or(0)).collect();
                        set.contains(&key)
                    })
                    .collect();
                m.push(set.contains(&vec![0; lineage.len()]));
                Ok(vec![Filter {
                    table: t,
                    cols: Arc::new(lineage),
                    kind: FKind::Rows(Arc::new(m)),
                }])
            }
        }
    }

    /// A row filter on `t` covering all its columns, plus the filters it places on the tables of
    /// its expanded table.
    fn rows_filters(&mut self, fc: &FCtx, t: TabId, m: Vec<bool>) -> Result<Vec<Filter>, Fail> {
        let mut masks: HashMap<TabId, Vec<bool>> = HashMap::new();
        masks.insert(t, m.clone());
        let mut out = vec![Filter {
            table: t,
            cols: Arc::new(self.table_cols(t)),
            kind: FKind::Rows(Arc::new(m)),
        }];
        let path = self.expanded_in(fc, t);
        for &(d, how) in &path {
            let Some((r, from)) = how else {
                continue;
            };
            let Some(sub) = masks.get(&from).cloned() else {
                continue;
            };
            let n = self.rows(d)?;
            let dm = self.propagate(r, true, &sub, n)?;
            masks.insert(d, dm.clone());
            out.push(Filter {
                table: d,
                cols: Arc::new(self.table_cols(d)),
                kind: FKind::Rows(Arc::new(dm)),
            });
        }
        let cols = Arc::new(self.table_cols(t));
        out.extend(self.replaceable_links(t, &path)?.into_iter().map(|l| Filter {
            table: t,
            cols: Arc::clone(&cols),
            kind: FKind::Link(l),
        }));
        Ok(out)
    }

    /// What each row of `t` reached through a relationship of its `path` another could replace,
    /// for when another one is active (`USERELATIONSHIP`): the engine keeps the expanded table's
    /// rows as they were made (Power BI Desktop 2.161.851.0, `tests/dax_related_active`).
    fn replaceable_links(
        &mut self,
        t: TabId,
        path: &[(TabId, Option<(usize, TabId)>)],
    ) -> Result<Vec<Arc<Link>>, Fail> {
        let mut out = Vec::new();
        for &(d, how) in path {
            if how.is_none() {
                continue;
            }
            let Some(hops) = hops_to(path, d) else {
                continue;
            };
            if !hops.iter().any(|r| self.has_sibling(*r)) {
                continue;
            }
            let n = self.rows(t)?;
            let rows = self
                .rows_via(&hops, n)?
                .into_iter()
                .map(|r| r.unwrap_or(NONE))
                .collect();
            out.push(Arc::new(Link {
                to: d,
                hops,
                rows,
                cols: self.table_cols(d),
                fp: Default::default(),
            }));
        }
        Ok(out)
    }

    /// Whether another relationship links the two tables relationship `r` links.
    fn has_sibling(&self, r: usize) -> bool {
        self.same_pair(r).len() > 1
    }

    /// The relationships linking the two tables relationship `r` links, `r` among them.
    fn same_pair(&self, r: usize) -> Vec<usize> {
        let Some(x) = self.rels.get(r) else {
            return Vec::new();
        };
        self.rels
            .iter()
            .enumerate()
            .filter(|(_, y)| {
                (y.from_t == x.from_t && y.to_t == x.to_t) || (y.from_t == x.to_t && y.to_t == x.from_t)
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// The relationship arguments of one `CALCULATE` the engine refuses together (Power BI Desktop
    /// 2.161.851.0, `tests/dax_related_active`): `USERELATIONSHIP` and `CROSSFILTER(…, NONE)` of
    /// the same relationship, and two `USERELATIONSHIP` of relationships that follow each other
    /// (one's one side the other's many side), each replacing a relationship active in `fc`.
    fn check_rel_args(&self, effects: &[ArgEff], fc: &FCtx) -> Result<(), Fail> {
        let rels: Vec<(&RelOverride, &Vec<RelOverride>)> = effects
            .iter()
            .filter_map(|e| match e {
                ArgEff::Rel(o, others) => Some((o, others)),
                _ => None,
            })
            .collect();
        let used: Vec<(usize, bool)> = rels
            .iter()
            .filter(|(o, _)| o.active == Some(true))
            .map(|(o, others)| (o.rel, others.iter().any(|x| self.rel_state(fc, x.rel).0)))
            .collect();
        for (o, _) in &rels {
            if o.dir == Some(Dir::None) && used.iter().any(|(r, _)| *r == o.rel) {
                return dax_error(
                    "USERELATIONSHIP and CROSSFILTER(…, NONE) of the same relationship in one CALCULATE",
                );
            }
        }
        let replacing: Vec<&Rel> = used
            .iter()
            .filter(|(_, replaces)| *replaces)
            .filter_map(|(r, _)| self.rels.get(*r))
            .collect();
        for a in &replacing {
            if replacing.iter().any(|b| a.to_t == b.from_t) {
                return dax_error(
                    "two USERELATIONSHIP in one CALCULATE over relationships that follow each other leave \
                     two paths between tables",
                );
            }
        }
        Ok(())
    }

    /// [`FKind::Link`] in `fc`: the rows of `root` reaching the same row of `l.to` as when the
    /// filter was made; `None` (every row) when `fc` follows the same relationships to it or
    /// none reaches it.
    fn link_rows(&mut self, fc: &FCtx, root: TabId, l: &Link, n: usize) -> Result<Option<Vec<bool>>, Fail> {
        let path = self.expanded_in(fc, root);
        let Some(hops) = hops_to(&path, l.to) else {
            return Ok(None);
        };
        if hops == l.hops {
            return Ok(None);
        }
        let cur = self.rows_via(&hops, n)?;
        let mut m: Vec<bool> = (0..n)
            .map(|i| cur.get(i).copied().flatten().unwrap_or(NONE) == l.rows.get(i).copied().unwrap_or(NONE))
            .collect();
        m.push(true);
        Ok(Some(m))
    }

    /// Removes the filters on `cols` (a multi-column filter keeps its other columns).
    fn remove_cols(&mut self, filters: &mut Vec<Filter>, cols: &HashSet<ColId>) -> Result<(), Fail> {
        let mut out = Vec::with_capacity(filters.len());
        for f in filters.drain(..) {
            let hit = f.cols.iter().filter(|c| cols.contains(c)).count();
            if let FKind::Link(l) = &f.kind {
                // a link compares rows of its table with rows of the table it reached: it goes
                // with a filter on either (`ALL(Dim)` drops what a filter on `Sales` reached)
                if hit == 0 && !l.cols.iter().all(|c| cols.contains(c)) {
                    out.push(f);
                }
                continue;
            }
            if hit == 0 {
                out.push(f);
            } else if hit < f.cols.len()
                && let Some(p) = self.project(&f, cols)?
            {
                out.push(p);
            }
        }
        *filters = out;
        Ok(())
    }

    fn project(&mut self, f: &Filter, removed: &HashSet<ColId>) -> Result<Option<Filter>, Fail> {
        let m = match &f.kind {
            FKind::Rows(m) => Arc::clone(m),
            FKind::Fact(k, i) => self.fact_mask(k, *i)?,
            _ => return Ok(None),
        };
        let mut keep = Vec::new();
        let mut datas = Vec::new();
        for c in f.cols.iter().filter(|c| !removed.contains(c)) {
            if let Ok(d) = self.col(*c) {
                keep.push(*c);
                datas.push(d);
            }
        }
        if keep.is_empty() {
            return Ok(None);
        }
        let n = self.rows(f.table)?;
        self.tick(n.saturating_mul(keep.len()).saturating_mul(2))?;
        let key = |row: usize| -> Vec<u32> { datas.iter().map(|d| d.codes.get(row).unwrap_or(0)).collect() };
        let set: HashSet<Vec<u32>> = (0..n)
            .filter(|r| m.get(*r).copied().unwrap_or(false))
            .map(&key)
            .collect();
        let mut nm: Vec<bool> = (0..n).map(|r| set.contains(&key(r))).collect();
        nm.push(m.get(n).copied().unwrap_or(false));
        Ok(Some(Filter {
            table: f.table,
            cols: Arc::new(keep),
            kind: FKind::Rows(Arc::new(nm)),
        }))
    }

    /// Filters equivalent to the row contexts (context transition). An inner row context
    /// overrides the filters an outer one puts on the same columns, as CALCULATE filters do
    /// (`RANKX(ALL(T[c]), [M])` in the row context of `VALUES(T[c])`).
    fn transition(&mut self, fc: &FCtx, rc: &[RowB]) -> Result<Vec<Filter>, Fail> {
        let mut out: Vec<Filter> = Vec::new();
        for b in rc {
            let mut one = self.transition_one(fc, b)?;
            let cols: HashSet<ColId> = one.iter().flat_map(|f| f.cols.iter().copied()).collect();
            if !out.is_empty() && !cols.is_empty() {
                self.remove_cols(&mut out, &cols)?;
            }
            out.append(&mut one);
        }
        Ok(out)
    }

    /// The filters of one row context.
    fn transition_one(&mut self, fc: &FCtx, b: &RowB) -> Result<Vec<Filter>, Fail> {
        let mut out = Vec::new();
        {
            match b {
                RowB::Row { table, row } => {
                    let n = self.rows(*table)?;
                    let row = *row as usize;
                    let mut m = vec![false; n.saturating_add(1)];
                    if row >= n {
                        // the virtual blank row
                        if let Some(s) = m.get_mut(n) {
                            *s = true;
                        }
                    } else if let Some(u) = self.unique_col(*table)? {
                        let d = self.col(u)?;
                        let code = d.codes.get(row);
                        self.tick(n)?;
                        for (r, c) in d.codes.iter().enumerate() {
                            if Some(*c) == code
                                && let Some(s) = m.get_mut(r)
                            {
                                *s = true;
                            }
                        }
                    } else {
                        let mut datas = Vec::new();
                        for c in self.table_cols(*table) {
                            if let Ok(d) = self.col(c) {
                                datas.push(d);
                            }
                        }
                        self.tick(n.saturating_mul(datas.len().max(1)))?;
                        let key = |r: usize| -> Vec<u32> {
                            datas.iter().map(|d| d.codes.get(r).unwrap_or(0)).collect()
                        };
                        let target = key(row);
                        for (r, s) in m.iter_mut().enumerate().take(n) {
                            *s = key(r) == target;
                        }
                    }
                    out.extend(self.rows_filters(fc, *table, m)?);
                }
                RowB::Tuple { cols, vals } => {
                    // the columns a `SUMMARIZE` subtotal row rolls up filter nothing (Desktop
                    // 2.160: the grand total of a measure is over every group)
                    let rolled: Vec<ColId> = self
                        .rolled
                        .iter()
                        .rev()
                        .find(|(g, _)| Arc::ptr_eq(g, cols))
                        .map(|(_, r)| r.clone())
                        .unwrap_or_default();
                    for (c, v) in cols.iter().zip(vals) {
                        let Some(c) = &c.lin else {
                            continue;
                        };
                        if rolled.contains(c) {
                            continue;
                        }
                        let code = self.code_of(*c, v)?;
                        let codes: Vec<u32> = code.into_iter().collect();
                        out.push(self.codes_filter(*c, &codes)?);
                    }
                }
            }
        }
        Ok(out)
    }

    /// `fc` with the row contexts turned into filters (context transition).
    fn transitioned(&mut self, fc: &FCtx, rc: &[RowB]) -> Result<FCtx, Fail> {
        let filters = self.transition(fc, rc)?;
        let mut out = fc.child();
        let cols: HashSet<ColId> = filters.iter().flat_map(|f| f.cols.iter().copied()).collect();
        self.reset_groups(&mut out, &mut cols.iter().copied());
        self.remove_cols(&mut out.filters, &cols)?;
        out.filters.extend(filters);
        Ok(out)
    }

    /// Whether a filter on column `c` also removes the filters on the rest of its table.
    fn is_date_key(&self, c: ColId) -> bool {
        let Some(info) = self.cols.get(c) else {
            return false;
        };
        if !info.date {
            return false;
        }
        if self.tabs.get(info.table).is_some_and(|t| t.date_table) {
            return true;
        }
        self.rels
            .iter()
            .any(|r| (r.to == c && r.to_one) || (r.from == c && r.from_one))
    }

    // --- measures and column references ------------------------------------------------------

    fn measure_def(&mut self, table: Option<&str>, name: &str) -> Option<Rc<MeasureDef>> {
        let lower = name.to_lowercase();
        let key = format!("{}\u{0}{lower}", table.map(str::to_lowercase).unwrap_or_default());
        if let Some(m) = self.measures.get(&key) {
            return m.clone();
        }
        let in_table = |t: &bicraft_model::Table| {
            t.measures
                .iter()
                .find(|m| m.name.to_lowercase() == lower)
                .map(|m| {
                    (
                        t.name.clone(),
                        m.name.clone(),
                        m.expression.clone(),
                        (m.format_string.clone(), calc::measure_format_expr(self.model, m)),
                    )
                })
        };
        let found = table
            .and_then(|t| self.table_id(t))
            .and_then(|ti| self.model.tables.get(ti))
            .and_then(in_table)
            .or_else(|| self.model.tables.iter().find_map(in_table));
        let def = found
            .filter(|(home, _, _, _)| table.is_none_or(|t| t.to_lowercase() == home.to_lowercase()))
            .map(|(home, name, text, (format, format_expr))| {
                let (expr, diags) =
                    bicraft_dax::parse_expression(&crate::udf::expand_calls(self.model, &text));
                let errors = diags.iter().any(|d| d.severity == bicraft_dax::Severity::Error);
                // the session's own model has it, unchanged: not a query's `DEFINE MEASURE`
                let in_model = self
                    .ctx
                    .s
                    .model
                    .as_ref()
                    .and_then(|m| m.table(&home))
                    .is_some_and(|t| {
                        t.measures
                            .iter()
                            .any(|m| m.name.eq_ignore_ascii_case(&name) && m.expression == text)
                    });
                Rc::new(MeasureDef {
                    name,
                    in_model,
                    expr: expr.filter(|_| !errors),
                    format,
                    format_expr,
                })
            });
        self.measures.insert(key, def.clone());
        def
    }

    fn eval_measure(&mut self, def: &Rc<MeasureDef>, s: &Scope) -> Result<V, Fail> {
        if s.mdepth >= MAX_MEASURE_DEPTH {
            return unsupported("measure references nest too deeply");
        }
        let transitioned;
        let fc = if s.rc.is_empty() {
            s.fc
        } else {
            transitioned = self.transitioned(s.fc, s.rc)?;
            &transitioned
        };
        if let Some(v) = self.measure_with_items(def, fc, s)? {
            return Ok(v);
        }
        self.measure_body(def, fc, s)
    }

    /// A measure's own expression in `fc` (row contexts already transitioned).
    fn measure_body(&mut self, def: &MeasureDef, fc: &FCtx, s: &Scope) -> Result<V, Fail> {
        if s.mdepth >= MAX_MEASURE_DEPTH {
            return unsupported("measure references nest too deeply");
        }
        let Some(expr) = &def.expr else {
            return unsupported(format!("measure [{}] does not parse", def.name));
        };
        let env = Env::new();
        let inner = Scope {
            fc,
            rc: &[],
            env: &env,
            depth: s.depth.saturating_add(1),
            mdepth: s.mdepth.saturating_add(1),
        };
        if def.in_model {
            self.in_model_measure = self.in_model_measure.saturating_add(1);
        }
        let v = self.scalar(expr, &inner);
        if def.in_model {
            self.in_model_measure = self.in_model_measure.saturating_sub(1);
        }
        v.map_err(|e| match e {
            Fail::Unsupported(r) if !r.starts_with("measure [") => {
                Fail::Unsupported(format!("measure [{}]: {r}", def.name))
            }
            other => other,
        })
    }

    /// The column of a variation reference `T[c].[v]` (auto date/time): column `v` of the table
    /// `T[c]`'s variation points to. `[c].[v]` takes the first column named `c`.
    fn variation_col(&self, table: Option<&str>, name: &str, v: &str) -> Result<ColId, Fail> {
        let base = match table {
            Some(t) => self.model.table(t).map(|t| t.name.as_str()),
            None => self
                .model
                .tables
                .iter()
                .find(|t| t.column(name).is_some())
                .map(|t| t.name.as_str()),
        };
        let found = base
            .and_then(|t| self.model.variation_column(t, name, v))
            .and_then(|(vt, vc)| self.col_id(&vt.name, &vc.name));
        match found {
            Some(c) => Ok(c),
            None => unsupported(format!(
                "the variation [{name}].[{v}] does not resolve to a column of the model"
            )),
        }
    }

    /// The column a reference written this way was resolved to; no measure has its name.
    pub(super) fn known_ref(
        &self,
        table: Option<&str>,
        name: &str,
        variation: Option<&str>,
    ) -> Option<ColId> {
        self.refs
            .get(name)?
            .iter()
            .find(|r| r.table.as_deref() == table && r.variation.as_deref() == variation)
            .map(|r| r.col)
    }

    /// Keeps the column a reference names for [`Engine::known_ref`], unless a measure has its
    /// name: which of the two it reads depends on where it is written.
    fn keep_ref(&mut self, table: Option<&str>, name: &str, variation: Option<&str>, col: ColId) {
        if variation.is_none() && self.measure_def(table, name).is_some() {
            return;
        }
        self.refs.entry(name.to_string()).or_default().push(KnownRef {
            table: table.map(str::to_string),
            variation: variation.map(str::to_string),
            col,
        });
    }

    /// The column a reference names: `T[c]`, or `[c]` resolved against the row contexts; for
    /// a variation `T[c].[v]`, the variation table's column.
    fn resolve_col(&mut self, e: &Expr, table: Option<&str>, name: &str, rc: &[RowB]) -> Result<ColId, Fail> {
        let variation = match e {
            Expr::Column { variation, .. } => variation.as_ref().map(|v| v.name.as_str()),
            _ => None,
        };
        if let Some(c) = self.known_ref(table, name, variation) {
            return Ok(c);
        }
        if let Some(v) = variation {
            let c = self.variation_col(table, name, v)?;
            self.keep_ref(table, name, variation, c);
            return Ok(c);
        }
        match table {
            Some(t) => match self.col_id(t, name) {
                Some(c) => {
                    self.keep_ref(table, name, None, c);
                    Ok(c)
                }
                None if self.repeated_column(t, name) => {
                    unsupported(format!("table '{t}' has several columns named [{name}]"))
                }
                None => unsupported(format!("unknown column '{t}'[{name}]")),
            },
            None => {
                let lower = name.to_lowercase();
                for b in rc.iter().rev() {
                    match b {
                        RowB::Row { table, .. } => {
                            if let Some(c) = self
                                .table_cols(*table)
                                .into_iter()
                                .find(|c| self.cols.get(*c).is_some_and(|i| i.name.to_lowercase() == lower))
                            {
                                return Ok(c);
                            }
                        }
                        RowB::Tuple { cols, .. } => {
                            if let Some(c) = cols
                                .iter()
                                .find(|c| c.lin.is_some() && self.tcol_name(c).to_lowercase() == lower)
                                .and_then(|c| c.lin)
                            {
                                return Ok(c);
                            }
                        }
                    }
                }
                unsupported(format!(
                    "[{name}] is neither a measure nor a column in row context"
                ))
            }
        }
    }

    /// A column argument (`T[c]`) of a function.
    fn col_arg(&mut self, e: &Expr, rc: &[RowB], f: &str) -> Result<ColId, Fail> {
        match e {
            Expr::Column { table, name, .. } => self.resolve_col(e, table.as_deref(), name, rc),
            _ => unsupported(format!("{f}() of something other than a column")),
        }
    }

    /// The value of a column in the row contexts.
    fn row_value(&mut self, c: ColId, rc: &[RowB]) -> Result<V, Fail> {
        let t = self.col_table(c)?;
        for b in rc.iter().rev() {
            match b {
                RowB::Row { table, row } if *table == t => {
                    let d = self.col(c)?;
                    let code = d.codes.get(*row as usize).unwrap_or(0);
                    return Ok(d.values.get(code as usize).map_or(V::Blank, V::of_cell));
                }
                RowB::Tuple { cols, vals } => {
                    if let Some(i) = cols.iter().position(|x| x.lin == Some(c)) {
                        return Ok(vals.get(i).cloned().unwrap_or(V::Blank));
                    }
                }
                RowB::Row { .. } => {}
            }
        }
        dax_error(format!(
            "a single value for column {} cannot be determined (no row context)",
            self.col_name(c)
        ))
    }

    // --- scalar expressions -------------------------------------------------------------------

    fn scalar(&mut self, e: &Expr, s: &Scope) -> Result<V, Fail> {
        if !self.once.is_empty()
            && let Some(v) = self.part_value(e, s)?
        {
            return Ok(v);
        }
        let s = s.deeper()?;
        match e {
            Expr::Number { text, .. } => match V::literal(text) {
                Some(v) => Ok(v),
                None => unsupported(format!("number `{text}`")),
            },
            Expr::Str { value, .. } => Ok(V::Text(value.clone())),
            Expr::Bool { value, .. } => Ok(V::Bool(*value)),
            Expr::Name { name, .. } => {
                let lower = name.to_lowercase();
                match s.env.iter().rev().find(|(n, _)| *n == lower) {
                    Some((_, Bind::S(v) | Bind::C(v))) => Ok(v.clone()),
                    Some((_, Bind::T(t))) => {
                        let t = t.clone();
                        self.tab_scalar(&t)
                    }
                    Some((_, Bind::L(l))) => {
                        let l = Rc::clone(l);
                        let t = self.force_lazy(&l)?;
                        self.tab_scalar(&t)
                    }
                    None => unsupported(format!("`{name}` is not a value the preview evaluates")),
                }
            }
            Expr::Column {
                table,
                name,
                variation: Some(_),
                ..
            } => {
                // In a row context of the variation's own table, its value; in a row context of
                // the base table, the related value (the engine follows the variation's
                // relationship, like RELATED).
                let c = self.resolve_col(e, table.as_deref(), name, s.rc)?;
                let t = self.col_table(c)?;
                let own_row = s.rc.iter().any(|b| match b {
                    RowB::Row { table, .. } => *table == t,
                    RowB::Tuple { cols, .. } => cols.iter().any(|x| x.lin == Some(c)),
                });
                if own_row {
                    self.row_value(c, s.rc)
                } else {
                    self.related_value(c, s.rc, s.fc, true)
                }
            }
            Expr::Column { table, name, .. } => {
                if table.is_none()
                    && let Some(v) = self.ext_value(name, s.rc)
                {
                    return Ok(v);
                }
                if let Some(c) = self.known_ref(table.as_deref(), name, None) {
                    return self.row_value(c, s.rc);
                }
                if let Some(def) = self.measure_def(table.as_deref(), name) {
                    return self.eval_measure(&def, &s);
                }
                // `[_<measure> FormatString]`: the measure's format string
                if let Some(def) = bicraft_dax::format_string_ref(name)
                    .and_then(|m| self.measure_def(table.as_deref(), m))
                    .filter(|_| self.col_id(table.as_deref().unwrap_or_default(), name).is_none())
                {
                    let transitioned;
                    let fc = if s.rc.is_empty() {
                        s.fc
                    } else {
                        transitioned = self.transitioned(s.fc, s.rc)?;
                        &transitioned
                    };
                    return self.format_of(&def, fc, &s);
                }
                let c = self.resolve_col(e, table.as_deref(), name, s.rc)?;
                self.row_value(c, s.rc)
            }
            Expr::Unary { op, operand, .. } => {
                let v = self.scalar(operand, &s)?;
                match op.to_ascii_uppercase().as_str() {
                    "-" => negate(&v),
                    "+" => Ok(v),
                    "NOT" => Ok(V::Bool(!truth(&v)?)),
                    other => unsupported(format!("operator `{other}`")),
                }
            }
            Expr::Binary { op, lhs, rhs, .. } => self.binary(op, lhs, rhs, &s),
            Expr::Chain { operands, ops, .. } => {
                let mut rest = operands.iter();
                let mut v = match rest.next() {
                    Some(x) => self.scalar(x, &s)?,
                    None => V::Blank,
                };
                // whether the first `told` operands make a whole number, as `is_whole` tells it of
                // the tree this stands for; asked only when a double may not hold the result
                let (mut told, mut so_far) = (0usize, Some(true));
                for (i, (op, x)) in ops.iter().zip(rest).enumerate() {
                    let b = self.scalar(x, &s)?;
                    v = arith(op, &v, &b, |left| {
                        if !left {
                            return self.is_whole(x, s.rc);
                        }
                        while told <= i {
                            let of = self.is_whole(operands.get(told)?, s.rc);
                            let divided = told.checked_sub(1).and_then(|k| ops.get(k)) == Some(&"/");
                            so_far = match (so_far, of) {
                                _ if divided => Some(false),
                                (Some(false), _) | (_, Some(false)) => Some(false),
                                (Some(true), Some(true)) => Some(true),
                                _ => None,
                            };
                            told = told.saturating_add(1);
                        }
                        so_far
                    })?;
                }
                Ok(v)
            }
            Expr::Var { bindings, body, .. } => {
                let mut env = s.env.clone();
                for b in bindings {
                    let val = {
                        let inner = Scope { env: &env, ..s };
                        if self.is_table_expr(&b.value, &env) {
                            self.table_bind(&b.value, &inner)?
                        } else {
                            self.scalar_bind(&b.value, &inner)?
                        }
                    };
                    env.push((b.name.to_lowercase(), val));
                }
                let inner = Scope { env: &env, ..s };
                self.scalar(body, &inner)
            }
            Expr::Call { name, args, .. } => self.call(e, name, args, &s),
            Expr::TableCtor { .. } => {
                let t = self.table(e, &s)?;
                self.tab_scalar(&t)
            }
            Expr::Tuple { .. } => unsupported("a row value where a scalar is expected"),
        }
    }

    /// A one-cell table as a scalar.
    fn tab_scalar(&mut self, t: &Tab) -> Result<V, Fail> {
        match t {
            Tab::Tuples { cols, rows, .. } if cols.len() == 1 => match rows.len() {
                0 => Ok(V::Blank),
                1 => Ok(rows.first().and_then(|r| r.first()).cloned().unwrap_or(V::Blank)),
                _ => dax_error("a table of multiple values was supplied where a single value was expected"),
            },
            Tab::Rows { rows, .. } if rows.is_empty() => Ok(V::Blank),
            Tab::Tuples { rows, .. } if rows.is_empty() => Ok(V::Blank),
            _ => dax_error("a table of multiple values was supplied where a single value was expected"),
        }
    }

    fn binary(&mut self, op: &str, lhs: &Expr, rhs: &Expr, s: &Scope) -> Result<V, Fail> {
        // on every row: the parser writes `IN` in capitals, the other operators have no letters
        match op {
            "&&" => {
                let a = truth(&self.scalar(lhs, s)?)?;
                Ok(V::Bool(a && truth(&self.scalar(rhs, s)?)?))
            }
            "||" => {
                let a = truth(&self.scalar(lhs, s)?)?;
                Ok(V::Bool(a || truth(&self.scalar(rhs, s)?)?))
            }
            "IN" => {
                let left: Vec<V> = match lhs {
                    Expr::Tuple { items, .. } => items
                        .iter()
                        .map(|i| self.scalar(i, s))
                        .collect::<Result<_, _>>()?,
                    other => vec![self.scalar(other, s)?],
                };
                let t = self.table(rhs, s)?;
                let stored = self.in_stored(lhs, rhs, &t, s)?;
                let keys = self.text_keys();
                let rows = self.tab_values(&t)?;
                for r in rows.iter() {
                    if r.len() != left.len() {
                        return dax_error("IN compares rows of different widths");
                    }
                    let mut all = true;
                    for (a, b) in left.iter().zip(r) {
                        let same = if stored {
                            same_value(a, b, &keys, true)?
                        } else {
                            strictly_equal(a, b)?
                        };
                        if !same {
                            all = false;
                            break;
                        }
                    }
                    if all {
                        return Ok(V::Bool(true));
                    }
                }
                Ok(V::Bool(false))
            }
            "=" | "==" | "<>" | "<" | "<=" | ">" | ">=" => {
                let a = self.scalar(lhs, s)?;
                let b = self.scalar(rhs, s)?;
                if matches!(op, "=" | "==" | "<>")
                    && matches!((&a, &b), (V::Text(_), V::Text(_)))
                    && (self.column_against_constant(lhs, rhs, s)?
                        || self.column_against_constant(rhs, lhs, s)?)
                {
                    let same = same_value(&a, &b, &self.text_keys(), true)?;
                    return Ok(V::Bool(same != (op == "<>")));
                }
                if op == "==" {
                    return Ok(V::Bool(strictly_equal(&a, &b)?));
                }
                if matches!(op, "=" | "<>") {
                    return Ok(V::Bool(equal_vals(&a, &b)? == (op == "=")));
                }
                let o = compare_vals(self.lang, &a, &b)?;
                Ok(V::Bool(match op {
                    "<" => o == Ordering::Less,
                    "<=" => o != Ordering::Greater,
                    ">" => o == Ordering::Greater,
                    _ => o != Ordering::Less,
                }))
            }
            _ => {
                let a = self.scalar(lhs, s)?;
                let b = self.scalar(rhs, s)?;
                arith(op, &a, &b, |left| {
                    self.is_whole(if left { lhs } else { rhs }, s.rc)
                })
            }
        }
    }

    /// Rows of a table as values (for `IN`, `TREATAS`), in the order of [`Engine::tab_cols`].
    fn tab_values(&mut self, t: &Tab) -> Result<Tuples, Fail> {
        match t {
            Tab::Tuples { rows, .. } => Ok(rows.clone()),
            Tab::Rows { table, rows, ext } => {
                let cols = self.value_cols(*table);
                let datas = cols.iter().map(|c| self.col(*c)).collect::<Result<Vec<_>, _>>()?;
                self.tick(rows.len().saturating_mul(cols.len().max(1)))?;
                let width = cols
                    .len()
                    .saturating_add(ext.as_ref().map_or(0, |e| e.cols.len()));
                let n = rows.len();
                let name = match self.mem.on() {
                    true => self.tabs.get(*table).map(|t| t.name.clone()).unwrap_or_default(),
                    false => String::new(),
                };
                let what = move || format!("the {n} rows of '{name}' as values");
                let charge = self.charge_bytes(&what, n.saturating_mul(mem::row_bytes(width)))?;
                let values: Vec<Vec<V>> = rows
                    .iter()
                    .enumerate()
                    .map(|(i, r)| {
                        let mut vals: Vec<V> = datas
                            .iter()
                            .map(|d| {
                                let code = d.codes.get(*r as usize).unwrap_or(0);
                                d.values.get(code as usize).map_or(V::Blank, V::of_cell)
                            })
                            .collect();
                        if let Some(e) = ext {
                            vals.extend(e.vals.get(i).cloned().unwrap_or_default());
                        }
                        vals
                    })
                    .collect();
                let values = Tuples::from(values);
                drop(charge);
                self.hold_rows(&values, width, &what)?;
                Ok(values)
            }
        }
    }

    fn is_table_expr(&self, e: &Expr, env: &Env) -> bool {
        match e {
            Expr::Name { name, .. } => {
                let lower = name.to_lowercase();
                match env.iter().rev().find(|(n, _)| *n == lower) {
                    Some((_, b)) => matches!(b, Bind::T(_) | Bind::L(_)),
                    None => self.table_id(name).is_some(),
                }
            }
            Expr::Call { name, .. } => is_table_function(name),
            Expr::TableCtor { .. } => true,
            Expr::Var { body, .. } => self.is_table_expr(body, env),
            _ => false,
        }
    }

    fn call(&mut self, e: &Expr, name: &str, args: &[Option<Expr>], s: &Scope) -> Result<V, Fail> {
        let up = name.to_ascii_uppercase();
        let n = args.len();
        if let Some(agg) = agg_function(&up, n) {
            let c = self.col_arg(need(args, 0, &up)?, s.rc, &up)?;
            return self.aggregate(agg, c, s.fc);
        }
        match up.as_str() {
            "COUNTROWS" => {
                if self.store.is_some()
                    && let Some(Expr::Name { name, .. }) = arg(args, 0)
                    && !s.env.iter().any(|(n, _)| n.eq_ignore_ascii_case(name))
                    && let Some(t) = self.table_id(name)
                    && let Some(c) = self.value_cols(t).first().copied()
                    && self.col(c).is_ok()
                {
                    return self.aggregate(Agg::CountRows, c, s.fc);
                }
                if let Some(v) = self.count_grouping(need(args, 0, &up)?, s)? {
                    return Ok(v);
                }
                let t = self.table(need(args, 0, &up)?, s)?;
                let t = self.level_view(t, &[])?;
                Ok(match t.len() {
                    0 => V::Blank,
                    k => V::Num(k as f64),
                })
            }
            "SUMX" | "AVERAGEX" | "MINX" | "MAXX" | "COUNTX" | "COUNTAX" => {
                if let Some(v) = self.iterate_table(&up, need(args, 0, &up)?, need(args, 1, &up)?, s)? {
                    return Ok(v);
                }
                let t = self.table(need(args, 0, &up)?, s)?;
                let body = need(args, 1, &up)?;
                let t = self.level_view_of(t, &[body])?;
                if let Some(v) = self.iterate_by_codes(&up, &t, need(args, 0, &up)?, body, s)? {
                    return Ok(v);
                }
                let vals = self.each(&t, body, s)?;
                self.iterate_agg(&up, vals, need(args, 0, &up)?, body)
            }
            "RANKX" => self.rankx(args, s),
            "CONCATENATEX" => self.concatenatex(args, s),
            "CALCULATE" => {
                let fc = self.calc_ctx(args, s)?;
                // The row contexts became filters (context transition): the expression no longer sees
                // them, so a measure in it does not transition again (Desktop 2.158).
                let inner = Scope {
                    fc: &fc,
                    rc: &[],
                    ..*s
                };
                self.scalar(need(args, 0, &up)?, &inner)
            }
            "TOTALYTD" | "TOTALQTD" | "TOTALMTD" | "TOTALWTD" => self.total_to_date(e, &up, args, s),
            "DIVIDE" => {
                let va = self.scalar(need(args, 0, &up)?, s)?;
                let vb = self.scalar(need(args, 1, &up)?, s)?;
                match (divide(&va, &vb)?, arg(args, 2)) {
                    (Some(v), _) => Ok(v),
                    (None, Some(alt)) => self.scalar(alt, s),
                    (None, None) => Ok(V::Blank),
                }
            }
            "CURRENCY" => match self.scalar(need(args, 0, &up)?, s)? {
                V::Blank => Ok(V::Blank),
                V::Cur(n) => Ok(V::Cur(n)),
                v => match num(&v)?.map(currency::from_f64) {
                    Some(Some(n)) => Ok(V::Cur(n)),
                    _ => overflow(),
                },
            },
            // outside SUMMARIZECOLUMNS (which reads it), IGNORE is its argument
            "IGNORE" => self.scalar(need(args, 0, &up)?, s),
            "IF" | "IF.EAGER" => {
                let c = truth(&self.scalar(need(args, 0, &up)?, s)?)?;
                if c {
                    self.scalar(need(args, 1, &up)?, s)
                } else {
                    match arg(args, 2) {
                        Some(x) => self.scalar(x, s),
                        None => Ok(V::Blank),
                    }
                }
            }
            "SWITCH" => {
                let v = self.scalar(need(args, 0, &up)?, s)?;
                let mut i = 1usize;
                while i.saturating_add(1) < n {
                    let w = self.scalar(need(args, i, &up)?, s)?;
                    let hit = if v.is_blank() || w.is_blank() {
                        v.is_blank() && w.is_blank()
                    } else {
                        equal_vals(&v, &w)?
                    };
                    if hit {
                        return self.scalar(need(args, i.saturating_add(1), &up)?, s);
                    }
                    i = i.saturating_add(2);
                }
                match arg(args, i).filter(|_| i < n) {
                    Some(x) => self.scalar(x, s),
                    None => Ok(V::Blank),
                }
            }
            "SELECTEDVALUE" => {
                let c = self.col_arg(need(args, 0, &up)?, s.rc, &up)?;
                let codes = self.values_codes(s.fc, c, true)?;
                match codes.as_slice() {
                    [one] => self.value_of_code(c, *one),
                    _ => match arg(args, 1) {
                        Some(x) => self.scalar(x, s),
                        None => Ok(V::Blank),
                    },
                }
            }
            "HASONEVALUE" => {
                let c = self.col_arg(need(args, 0, &up)?, s.rc, &up)?;
                Ok(V::Bool(self.values_codes(s.fc, c, true)?.len() == 1))
            }
            "ISFILTERED" => {
                let target = need(args, 0, &up)?;
                let cols: HashSet<ColId> = match target {
                    Expr::Name { name, .. } => match self.table_id(name) {
                        Some(t) => self.table_cols(t).into_iter().collect(),
                        None => return unsupported("ISFILTERED() of something other than a table or column"),
                    },
                    other => HashSet::from([self.col_arg(other, s.rc, &up)?]),
                };
                Ok(V::Bool(
                    s.fc.filters
                        .iter()
                        .any(|f| f.cols.iter().any(|c| cols.contains(c))),
                ))
            }
            "ISINSCOPE" => {
                let c = self.col_arg(need(args, 0, &up)?, s.rc, &up)?;
                Ok(V::Bool(self.group_cols.contains(&c)))
            }
            // Only in a `SUMMARIZE` expression, on a column of its row context (Desktop
            // 2.160): the innermost row context holding the column must be SUMMARIZE's; any
            // other (an iterator's, none at all as in SUMMARIZECOLUMNS or a measure) is an error.
            "ISSUBTOTAL" => {
                let c = self.col_arg(need(args, 0, &up)?, s.rc, &up)?;
                let t = self.col_table(c)?;
                for b in s.rc.iter().rev() {
                    match b {
                        RowB::Row { table, .. } if *table == t => break,
                        RowB::Tuple { cols, .. } if cols.iter().any(|x| x.lin == Some(c)) => {
                            if let Some((_, rolled)) =
                                self.rolled.iter().rev().find(|(g, _)| Arc::ptr_eq(g, cols))
                            {
                                return Ok(V::Bool(rolled.contains(&c)));
                            }
                            break;
                        }
                        _ => {}
                    }
                }
                dax_error(format!(
                    "ISSUBTOTAL() can only be used in an expression of SUMMARIZE(), on one of its \
                     group-by columns ({})",
                    self.col_name(c)
                ))
            }
            "ISBLANK" => Ok(V::Bool(self.scalar(need(args, 0, &up)?, s)?.is_blank())),
            "ISEMPTY" => Ok(V::Bool(self.table(need(args, 0, &up)?, s)?.len() == 0)),
            "COALESCE" => {
                for a in args.iter().flatten() {
                    let v = self.scalar(a, s)?;
                    if !v.is_blank() {
                        return Ok(v);
                    }
                }
                Ok(V::Blank)
            }
            "BLANK" => Ok(V::Blank),
            "TRUE" => Ok(V::Bool(true)),
            "FALSE" => Ok(V::Bool(false)),
            "NOT" => Ok(V::Bool(!truth(&self.scalar(need(args, 0, &up)?, s)?)?)),
            "AND" | "OR" => {
                let a = truth(&self.scalar(need(args, 0, &up)?, s)?)?;
                let b = truth(&self.scalar(need(args, 1, &up)?, s)?)?;
                Ok(V::Bool(if up == "AND" { a && b } else { a || b }))
            }
            "MIN" | "MAX" => {
                let a = self.scalar(need(args, 0, &up)?, s)?;
                let b = self.scalar(need(args, 1, &up)?, s)?;
                let whole = self.whole_args(&a, &b, args, s);
                least_or_greatest(up == "MIN", &a, &b, whole)
            }
            "ABS" | "INT" | "SIGN" => abs_int_sign(&up, &self.scalar(need(args, 0, &up)?, s)?),
            "ROUND" => {
                let v = self.scalar(need(args, 0, &up)?, s)?;
                let digits = match arg(args, 1) {
                    Some(d) => self.scalar(d, s)?,
                    None => V::Blank,
                };
                round(&v, &digits)
            }
            "DATE" => {
                // Arguments are rounded half away from zero; years 0–49 are 2000–2049, 50–99 are
                // 1950–1999 and negative years count back from 1900; months and days out of range
                // carry into the next or previous ones, but a day of 0 is an error, and so is a
                // result after 9999 (Desktop 2.159).
                let mut part = [0i64; 3];
                for (i, slot) in part.iter_mut().enumerate() {
                    let x = num(&self.scalar(need(args, i, &up)?, s)?)?.unwrap_or(0.0);
                    if !x.is_finite() || x.abs() > 1.0e6 {
                        return dax_error("DATE() argument out of range");
                    }
                    *slot = x.round() as i64;
                }
                let [y, m, d] = part;
                let y = match y {
                    0..=49 => y + 2000,
                    50..=99 => y + 1900,
                    _ if y < 0 => y + 1900,
                    _ => y,
                };
                if d == 0 || !(1..=9999).contains(&y) {
                    return dax_error("an argument of DATE() is out of range");
                }
                let mi = y * 12 + m - 1;
                let x = month_start(mi) + d - 1;
                if ymd(x).0 > 9999 || x < -657_434 {
                    return dax_error("an argument of DATE() is out of range");
                }
                Ok(V::Date(x as f64))
            }
            "YEAR" | "MONTH" | "DAY" | "QUARTER" => {
                let Some(x) = self.day_arg(need(args, 0, &up)?, s)? else {
                    return Ok(V::Blank);
                };
                let (y, m, d) = ymd(x);
                Ok(V::Num(match up.as_str() {
                    "YEAR" => y,
                    "MONTH" => m,
                    "DAY" => d,
                    _ => (m - 1) / 3 + 1,
                } as f64))
            }
            "EOMONTH" | "EDATE" => {
                let Some(x) = self.day_arg(need(args, 0, &up)?, s)? else {
                    return Ok(V::Blank);
                };
                let k = self.int_arg(need(args, 1, &up)?, s)?;
                Ok(V::Date(if up == "EOMONTH" {
                    month_end(month_index(x) + k)
                } else {
                    shift_clip(x, k)
                } as f64))
            }
            // The session's clock: `as_of`, else the system clock. Desktop's TODAY()/NOW() are
            // the machine's local time, UTCTODAY()/UTCNOW() UTC (Desktop 2.159); the offset
            // between them is the caller's `utc_offset_minutes` (0 by default).
            "TODAY" => Ok(V::Date(self.ctx.limits.now.floor())),
            "NOW" => Ok(V::Date(self.ctx.limits.now)),
            "UTCTODAY" => Ok(V::Date(
                (self.ctx.limits.now - self.ctx.limits.utc_offset).floor(),
            )),
            "UTCNOW" => Ok(V::Date(self.ctx.limits.now - self.ctx.limits.utc_offset)),
            // View as's "Other user" (empty without one); outside View as there is no user
            "USERPRINCIPALNAME" | "USERNAME" => match &self.ctx.st.user {
                Some(u) => Ok(V::Text(u.clone())),
                None => unsupported(format!(
                    "{up}() has no signed-in user here: use View as with Other user"
                )),
            },
            // the text a server gives its reader; blank when the connection gives none (Microsoft
            // Learn, "CUSTOMDATA")
            "CUSTOMDATA" => Ok(match &self.ctx.st.custom_data {
                Some(d) => V::Text(d.clone()),
                None => V::Blank,
            }),
            "DATEDIFF" => self.datediff(args, s),
            "SELECTEDMEASURE"
            | "SELECTEDMEASURENAME"
            | "ISSELECTEDMEASURE"
            | "SELECTEDMEASUREFORMATSTRING" => self.selected_measure(&up, args, s),
            "RELATED" => self.related(need(args, 0, &up)?, s),
            "NAMEOF" => self.nameof(args, s),
            _ if window::handles_scalar(&up) => self.window_scalar(&up, args, s),
            _ if text::handles(&up) => self.text_function(&up, args, s),
            _ if math::handles(&up) => self.math_function(&up, args, s),
            _ if more::handles(&up) => self.more_function(&up, args, s),
            _ if is_table_function(&up) => {
                let t = self.table(e, s)?;
                self.tab_scalar(&t)
            }
            _ => unsupported(format!("{up}() is not evaluated by the preview")),
        }
    }

    /// The values `a` and `b` of the first two arguments of a function as whole numbers (blank: 0),
    /// when a double may not hold one of them and the other is whole too.
    fn whole_args(&mut self, a: &V, b: &V, args: &[Option<Expr>], s: &Scope) -> Option<(i64, i64)> {
        if !matches!(a, V::Whole(_)) && !matches!(b, V::Whole(_)) {
            return None;
        }
        let of = |v: &V| if v.is_blank() { Some(0) } else { v.as_whole() };
        let both = (of(a)?, of(b)?);
        whole_operands(a, b, |left| {
            arg(args, usize::from(!left)).and_then(|e| self.is_whole(e, s.rc))
        })
        .then_some(both)
    }

    fn day_arg(&mut self, e: &Expr, s: &Scope) -> Result<Option<i64>, Fail> {
        match num(&self.scalar(e, s)?)? {
            None => Ok(None),
            Some(x) if x.is_finite() && x.abs() < 3_000_000.0 => Ok(Some(x.floor() as i64)),
            Some(_) => dax_error("date out of range"),
        }
    }

    /// `DATEDIFF(start, end, interval)`: interval boundaries crossed from `start` to `end`
    /// (negative when `end` is earlier); blank when either date is blank.
    fn datediff(&mut self, args: &[Option<Expr>], s: &Scope) -> Result<V, Fail> {
        let date = |eng: &mut Self, i: usize| -> Result<Option<f64>, Fail> {
            match num(&eng.scalar(need(args, i, "DATEDIFF")?, s)?)? {
                None => Ok(None),
                Some(x) if x.is_finite() && x.abs() < 3_000_000.0 => Ok(Some(x)),
                Some(_) => dax_error("date out of range"),
            }
        };
        let (Some(a), Some(b)) = (date(self, 0)?, date(self, 1)?) else {
            return Ok(V::Blank);
        };
        let Some(unit) = need(args, 2, "DATEDIFF").map(keyword)? else {
            return unsupported("DATEDIFF() with an interval that is not a keyword");
        };
        let (da, db) = (a.floor() as i64, b.floor() as i64);
        // weeks start on Sunday; day 1 (1899-12-31) is a Sunday
        let week = |d: i64| (d - 1).div_euclid(7);
        let n = match unit.as_str() {
            "SECOND" => (b * 86_400.0).round() as i64 - (a * 86_400.0).round() as i64,
            "MINUTE" => (b * 1440.0 + 1e-9).floor() as i64 - (a * 1440.0 + 1e-9).floor() as i64,
            "HOUR" => (b * 24.0 + 1e-9).floor() as i64 - (a * 24.0 + 1e-9).floor() as i64,
            "DAY" => db - da,
            "WEEK" => week(db) - week(da),
            "MONTH" => month_index(db) - month_index(da),
            "QUARTER" => quarter_index(db) - quarter_index(da),
            "YEAR" => ymd(db).0 - ymd(da).0,
            other => return unsupported(format!("DATEDIFF() interval {other}")),
        };
        Ok(V::Num(n as f64))
    }

    fn int_arg(&mut self, e: &Expr, s: &Scope) -> Result<i64, Fail> {
        let x = num(&self.scalar(e, s)?)?.unwrap_or(0.0);
        if !x.is_finite() || x.abs() > MAX_SHIFT as f64 {
            return unsupported("an interval count out of range");
        }
        Ok(x.trunc() as i64)
    }

    /// Evaluates `body` for each row of `t` (row context added).
    fn each(&mut self, t: &Tab, body: &Expr, s: &Scope) -> Result<Vec<V>, Fail> {
        if let Some(v) = self.each_direct(t, body, s)? {
            return Ok(v);
        }
        if let Some(v) = self.each_by_codes(t, body, s)? {
            return Ok(v);
        }
        self.each_with(t, s, |eng, inner| eng.scalar(body, inner))
    }

    /// Calls `f` for each row of `t`, with that row added to the row contexts.
    fn each_with<R>(
        &mut self,
        t: &Tab,
        s: &Scope,
        mut f: impl FnMut(&mut Self, &Scope) -> Result<R, Fail>,
    ) -> Result<Vec<R>, Fail> {
        let mut out = Vec::with_capacity(t.len());
        let mut rc: Vec<RowB> = s.rc.to_vec();
        self.tick(t.len())?;
        // The shadow filter context: the context of the iteration and the iterated rows.
        let saved = if self.shadow {
            let mut sc = s.fc.child();
            // rows without model lineage (GENERATESERIES, CALENDAR…) filter nothing
            let lineage = match t {
                Tab::Rows { .. } => true,
                Tab::Tuples { cols, .. } => cols.iter().any(|c| c.lin.is_some()),
            };
            if lineage {
                sc.filters.extend(self.tab_filters(s.fc, t)?);
            }
            Some(std::mem::replace(&mut self.outer, sc))
        } else {
            None
        };
        let mut failed = None;
        for i in 0..t.len() {
            let pushed = push_row(t, i, &mut rc);
            let inner = Scope { rc: &rc, ..*s };
            let v = f(self, &inner);
            rc.truncate(rc.len().saturating_sub(pushed));
            match v {
                Ok(v) => out.push(v),
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        if let Some(o) = saved {
            self.outer = o;
        }
        match failed {
            Some(e) => Err(e),
            None => Ok(out),
        }
    }

    /// `CONCATENATEX(table, expr [, delimiter [, orderBy [, ASC|DESC]]…])`: the text of `expr`
    /// for each row, joined by `delimiter`, rows sorted by the order keys (stable; table order
    /// otherwise); blank for an empty table.
    fn concatenatex(&mut self, args: &[Option<Expr>], s: &Scope) -> Result<V, Fail> {
        let t = self.table(need(args, 0, "CONCATENATEX")?, s)?;
        let body = need(args, 1, "CONCATENATEX")?;
        let delim = match arg(args, 2) {
            Some(d) => text_of(&self.scalar(d, s)?),
            None => String::new(),
        };
        // (key expression, descending) pairs
        let mut keys: Vec<(&Expr, bool)> = Vec::new();
        let mut i = 3usize;
        while let Some(k) = arg(args, i) {
            // an order keyword after the key, else the next argument is another key
            let desc = match arg(args, i.saturating_add(1)).and_then(keyword).as_deref() {
                Some("DESC") => Some(true),
                Some("ASC") => Some(false),
                _ => None,
            };
            i = i.saturating_add(if desc.is_some() { 2 } else { 1 });
            keys.push((k, desc.unwrap_or(false)));
        }
        let mut read: Vec<&Expr> = vec![body];
        read.extend(keys.iter().map(|(k, _)| *k));
        let t = self.level_view_of(t, &read)?;
        let rows = self.each_with(&t, s, |eng, inner| {
            let v = eng.scalar(body, inner)?;
            let mut ks = Vec::with_capacity(keys.len());
            for (k, _) in &keys {
                ks.push(eng.scalar(k, inner)?);
            }
            Ok((v, ks))
        })?;
        if rows.is_empty() {
            return Ok(V::Blank);
        }
        let mut order: Vec<usize> = (0..rows.len()).collect();
        if !keys.is_empty() {
            let lang = self.lang;
            let sort = |order: &mut Vec<usize>, by_type: bool| -> Result<(), Fail> {
                let mut failed = None;
                order.sort_by(|a, b| {
                    let (Some((_, ka)), Some((_, kb))) = (rows.get(*a), rows.get(*b)) else {
                        return Ordering::Equal;
                    };
                    for (j, (_, desc)) in keys.iter().enumerate() {
                        let (Some(x), Some(y)) = (ka.get(j), kb.get(j)) else {
                            continue;
                        };
                        let o = match order_vals(lang, x, y) {
                            Ok(o) if !by_type => o,
                            Ok(_) => tables::sort_cmp(lang, x, y),
                            Err(e) => {
                                failed.get_or_insert(e);
                                tables::sort_cmp(lang, x, y)
                            }
                        };
                        let o = if *desc { o.reverse() } else { o };
                        if o != Ordering::Equal {
                            return o;
                        }
                    }
                    Ordering::Equal
                });
                failed.map_or(Ok(()), Err)
            };
            // values of two types are an error once compared, and a blank equal to values of both
            // leaves no order: a sort by type, then by value, finds the error
            let mixed = (0..keys.len()).any(|j| {
                let mut vs = rows
                    .iter()
                    .filter_map(|(_, ks)| ks.get(j))
                    .filter(|v| !v.is_blank());
                let first = vs.next();
                first.is_some_and(|f| vs.any(|v| compare_vals(lang, f, v).is_err()))
            });
            if mixed {
                sort(&mut order.clone(), true)?;
            }
            sort(&mut order, false)?;
        }
        let mut out = String::new();
        for (n, i) in order.iter().enumerate() {
            if n > 0 {
                out.push_str(&delim);
            }
            if let Some((v, _)) = rows.get(*i) {
                out.push_str(&text_of(v));
            }
            if out.len() > text::MAX_TEXT {
                return dax_error(format!("a text value longer than {} bytes", text::MAX_TEXT));
            }
        }
        Ok(V::Text(out))
    }

    fn rankx(&mut self, args: &[Option<Expr>], s: &Scope) -> Result<V, Fail> {
        // the values ranked among, sorted, kept by the storage engine for every row of a grouping
        let ranked = self.rank_values(args, s)?;
        let vals = match &ranked {
            Some(_) => Vec::new(),
            None => {
                let t = self.table(need(args, 0, "RANKX")?, s)?;
                self.each(&t, need(args, 1, "RANKX")?, s)?
            }
        };
        let body = need(args, 1, "RANKX")?;
        let v = match arg(args, 2) {
            Some(x) => self.scalar(x, s)?,
            None => self.scalar(body, s)?,
        };
        let asc = match arg(args, 3) {
            None => false,
            Some(e) => match keyword(e).as_deref() {
                Some("ASC") => true,
                Some("DESC") => false,
                _ => truth(&self.scalar(e, s)?)?,
            },
        };
        let dense = match arg(args, 4).and_then(keyword).as_deref() {
            None | Some("SKIP") => false,
            Some("DENSE") => true,
            Some(other) => return unsupported(format!("RANKX ties `{other}`")),
        };
        let x = place_of(&v)?;
        if let Some(r) = ranked
            && !x.0.is_nan()
        {
            return Ok(rank_among(&r, x, asc, dense));
        }
        let vals = if vals.is_empty() {
            let t = self.table(need(args, 0, "RANKX")?, s)?;
            self.each(&t, body, s)?
        } else {
            vals
        };
        let mut better: Vec<whole::Place> = Vec::new();
        for w in &vals {
            let y = place_of(w)?;
            if (asc && y < x) || (!asc && y > x) {
                better.push(y);
            }
        }
        if dense {
            better.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
            better.dedup();
        }
        Ok(V::Num(better.len() as f64 + 1.0))
    }

    fn total_to_date(&mut self, e: &Expr, up: &str, args: &[Option<Expr>], s: &Scope) -> Result<V, Fail> {
        // a calendar reference: calendar-based time intelligence (`preview_eval_calendar.rs`)
        if let Some(cal) = arg(args, 1).and_then(|a| self.calendar_of(a)) {
            return self.calendar_total(up, &cal, args, s);
        }
        self.refuse_nested_calendar(up, arg(args, 1))?;
        if up == "TOTALWTD" {
            return dax_error(
                "TOTALWTD() needs a calendar: week functions only work with calendar-based time intelligence",
            );
        }
        let cargs = to_date_args(e, up, args)?;
        let fc = self.calc_ctx(&cargs, s)?;
        let inner = Scope { fc: &fc, ..*s };
        self.scalar(need(args, 0, up)?, &inner)
    }

    fn related(&mut self, e: &Expr, s: &Scope) -> Result<V, Fail> {
        let c = self.col_arg(e, s.rc, "RELATED")?;
        // not from a row of the column's own table: an outer row context reaching it is taken
        // (Power BI Desktop 2.161.851.0, `tests/dax_related_active`, `rd-filter-iter-row`)
        self.related_value(c, s.rc, s.fc, false)
    }

    /// The value of column `c` on the row related (many-to-one) to the innermost row context
    /// that reaches `c`'s table through the relationships `fc` leaves usable
    /// ([`Self::expanded_in`]); `own`: a row of `c`'s own table gives its own value.
    fn related_value(&mut self, c: ColId, rc: &[RowB], fc: &FCtx, own: bool) -> Result<V, Fail> {
        let target = self.col_table(c)?;
        for b in rc.iter().rev() {
            let RowB::Row { table, row } = b else {
                continue;
            };
            if !own && *table == target {
                continue;
            }
            let path = self.expanded_in(fc, *table);
            let Some(hops) = hops_to(&path, target) else {
                continue;
            };
            let mut cur = Some(*row as usize);
            for r in hops {
                let Some(rel) = self.rels.get(r) else {
                    return internal();
                };
                let (fc, tc) = (rel.from, rel.to);
                let fd = self.col(fc)?;
                let map = self.rel_map(r, true)?;
                let td = self.col(tc)?;
                // the first row holding the key's code, from the column's table of first rows
                // (built once per column: one pass instead of a search of the rows per call)
                match td.rows_of_codes() {
                    Some(rows_of) => {
                        cur = cur.and_then(|rw| {
                            let code = fd.codes.get(rw)?;
                            let tcode = map.get(code as usize).copied().filter(|m| *m != NONE)?;
                            let r = rows_of.get(tcode as usize).copied().filter(|r| *r != u32::MAX)?;
                            Some(r as usize)
                        });
                        self.tick(1)?;
                    }
                    None => {
                        cur = cur.and_then(|rw| {
                            let code = fd.codes.get(rw)?;
                            let tcode = map.get(code as usize).copied().filter(|m| *m != NONE)?;
                            td.codes.iter().position(|x| *x == tcode)
                        });
                        self.tick(td.codes.len())?;
                    }
                }
            }
            return match cur {
                Some(rw) => {
                    let d = self.col(c)?;
                    let code = d.codes.get(rw).unwrap_or(0);
                    Ok(d.values.get(code as usize).map_or(V::Blank, V::of_cell))
                }
                None => Ok(V::Blank),
            };
        }
        dax_error(format!(
            "RELATED({}) needs a row context of a related table",
            self.col_name(c)
        ))
    }

    /// An aggregation of a column over the rows visible in `fc`.
    fn aggregate(&mut self, agg: Agg, c: ColId, fc: &FCtx) -> Result<V, Fail> {
        if self.store.is_some()
            && let Some(v) = self.aggregate_storage(agg, c, fc)?
        {
            return Ok(v);
        }
        let t = self.col_table(c)?;
        let d = self.col(c)?;
        let mask = self.mask(fc, t)?;
        self.tick(d.codes.len())?;
        let mut counts = vec![0u64; d.values.len()];
        for (row, code) in d.codes.iter().enumerate() {
            if visible(mask.as_ref(), row)
                && let Some(n) = counts.get_mut(*code as usize)
            {
                *n = n.saturating_add(1);
            }
        }
        self.finish(agg, c, &d, &counts)
    }

    /// An aggregation of column `c` (data `d`) from the visible rows per code (`counts[code]`).
    fn finish(&mut self, agg: Agg, c: ColId, d: &ColData, counts: &[u64]) -> Result<V, Fail> {
        let blank_or = |n: u64| if n == 0 { V::Blank } else { V::Num(n as f64) };
        Ok(match agg {
            Agg::CountRows => blank_or(counts.iter().sum()),
            Agg::Count => blank_or(counts.iter().skip(1).sum()),
            Agg::CountBlank => blank_or(counts.first().copied().unwrap_or(0)),
            Agg::Distinct => blank_or(counts.iter().filter(|n| **n > 0).count() as u64),
            Agg::DistinctNoBlank => blank_or(counts.iter().skip(1).filter(|n| **n > 0).count() as u64),
            Agg::Min | Agg::Max if self.ends_by_comparing(d) => {
                let held = |code: u32| counts.get(code as usize).is_some_and(|n| *n > 0);
                let met = counts.iter().skip(1).filter(|n| **n > 0).count();
                self.end_code_among(d, agg == Agg::Max, (met, counts.len()), held)
                    .and_then(|code| d.values.get(code as usize))
                    .map_or(V::Blank, V::of_cell)
            }
            Agg::Min | Agg::Max => {
                let ranks = self.ranks(c)?;
                let mut best: Option<(u32, usize)> = None;
                for (code, n) in counts.iter().enumerate().skip(1) {
                    if *n == 0 {
                        continue;
                    }
                    let r = ranks.get(code).copied().unwrap_or(0);
                    let better = best.is_none_or(|(br, _)| if agg == Agg::Min { r < br } else { r > br });
                    if better {
                        best = Some((r, code));
                    }
                }
                best.and_then(|(_, code)| d.values.get(code))
                    .map_or(V::Blank, V::of_cell)
            }
            Agg::Sum | Agg::Avg | Agg::StdDev | Agg::Var | Agg::StdDevP | Agg::VarP | Agg::Median => {
                let nums = self.spread_nums(agg, c, d)?;
                let held = counts.iter().enumerate().filter(|(_, n)| **n > 0);
                let held = held.filter_map(|(code, n)| Some((u32::try_from(code).ok()?, *n)));
                spread(agg, d, nums.as_deref().map(Vec::as_slice), held)?
            }
        })
    }

    /// The numbers [`spread`] reads for `agg` over the column `c`; `None`: it adds Currency.
    #[allow(clippy::type_complexity)]
    fn spread_nums(
        &mut self,
        agg: Agg,
        c: ColId,
        d: &ColData,
    ) -> Result<Option<Arc<Vec<Option<f64>>>>, Fail> {
        if d.kinds().0 && !matches!(agg, Agg::Var | Agg::VarP) {
            return Ok(None);
        }
        self.nums(c).map(Some)
    }

    // --- CALCULATE --------------------------------------------------------------------------

    /// The filter context of `CALCULATE(args[0], args[1..])` evaluated in `s`.
    fn calc_ctx(&mut self, args: &[Option<Expr>], s: &Scope) -> Result<FCtx, Fail> {
        let filters: Vec<&Expr> = args.iter().skip(1).flatten().collect();
        self.calc_ctx_with(&filters, Vec::new(), s)
    }

    /// The context of `CALCULATE(…, filters…, tabs…)`: the filter arguments `filters`, then
    /// tables already evaluated (`tabs`, each a filter argument, as the balance functions'
    /// dates).
    fn calc_ctx_with(&mut self, filters: &[&Expr], tabs: Vec<Tab>, s: &Scope) -> Result<FCtx, Fail> {
        self.calc_ctx_removing(filters, tabs, None, s)
    }

    /// [`Engine::calc_ctx_with`] for calendar-based time intelligence when `removed` is given: the
    /// filters on those columns are removed first (as a `REMOVEFILTERS` of them before the other
    /// arguments), and the tables' filters do not remove the rest of a date table's filters
    /// (its untagged columns keep theirs).
    fn calc_ctx_removing(
        &mut self,
        filters: &[&Expr],
        tabs: Vec<Tab>,
        removed: Option<HashSet<ColId>>,
        s: &Scope,
    ) -> Result<FCtx, Fail> {
        let mut effects = Vec::new();
        let calendar = removed.is_some();
        if let Some(r) = removed {
            effects.push(ArgEff::Remove(r));
        }
        // View as's hidden blank rows take the unmatched facts in filter arguments (Desktop
        // 2.160: `CALCULATE(…, ISBLANK(Dim[Key]))` keeps them though `VALUES` lists no blank)
        let shown = self.show_hidden_blank;
        self.show_hidden_blank = true;
        let mut failed = None;
        for a in filters {
            if let Err(e) = self.filter_arg(a, s, false, &mut effects) {
                failed = Some(e);
                break;
            }
        }
        self.show_hidden_blank = shown;
        if let Some(e) = failed {
            return Err(e);
        }
        for tab in tabs {
            let filters = self.tab_filters(s.fc, &tab)?;
            effects.push(if calendar {
                ArgEff::Set {
                    filters,
                    keep: false,
                    also_remove: Vec::new(),
                }
            } else {
                self.set_effect(filters, false)
            });
        }
        let mut fc = if s.rc.is_empty() {
            s.fc.child()
        } else {
            self.transitioned(s.fc, s.rc)?
        };
        self.check_rel_args(&effects, &fc)?;
        for eff in &effects {
            match eff {
                ArgEff::RemoveAll => {
                    fc.filters.clear();
                    fc.applied = 0;
                }
                ArgEff::Remove(cols) => {
                    self.reset_groups(&mut fc, &mut cols.iter().copied());
                    self.remove_cols(&mut fc.filters, cols)?;
                }
                ArgEff::Rel(o, others) => {
                    // `CROSSFILTER(…, NONE)` of a relationship an outer `USERELATIONSHIP`
                    // activated cancels it: the relationships it replaced are back (Power BI
                    // Desktop 2.161.851.0, `tests/dax_related_active`, `ra-nest-crossfilter-none`)
                    let inactive = self.rels.get(o.rel).is_some_and(|r| !r.active);
                    if o.active.is_none()
                        && o.dir == Some(Dir::None)
                        && inactive
                        && self.rel_state(&fc, o.rel).0
                    {
                        let back: Vec<RelOverride> = self
                            .same_pair(o.rel)
                            .into_iter()
                            .map(|i| RelOverride {
                                rel: i,
                                active: Some(self.rels.get(i).is_some_and(|r| r.active)),
                                dir: None,
                            })
                            .collect();
                        fc.rels.extend(back);
                        continue;
                    }
                    fc.rels.push(*o);
                    fc.rels.extend(others.iter().copied());
                }
                ArgEff::Set { .. } => {}
            }
        }
        let mut removed: HashSet<ColId> = HashSet::new();
        for eff in &effects {
            if let ArgEff::Set {
                filters,
                keep: false,
                also_remove,
            } = eff
            {
                removed.extend(filters.iter().flat_map(|f| f.cols.iter().copied()));
                removed.extend(also_remove.iter().copied());
            }
        }
        if !removed.is_empty() {
            self.remove_cols(&mut fc.filters, &removed)?;
        }
        for eff in effects {
            if let ArgEff::Set { filters, .. } = eff {
                let cols: Vec<ColId> = filters.iter().flat_map(|f| f.cols.iter().copied()).collect();
                self.reset_groups(&mut fc, &mut cols.into_iter());
                fc.filters.extend(filters);
            }
        }
        Ok(fc)
    }

    fn filter_arg(&mut self, e: &Expr, s: &Scope, keep: bool, out: &mut Vec<ArgEff>) -> Result<(), Fail> {
        if let Expr::Call { name, args, .. } = e {
            let up = name.to_ascii_uppercase();
            match up.as_str() {
                "KEEPFILTERS" => return self.filter_arg(need(args, 0, &up)?, s, true, out),
                "ALL" | "REMOVEFILTERS" | "ALLSELECTED" | "ALLNOBLANKROW" | "ALLCROSSFILTERED" => {
                    if args.iter().all(Option::is_none) {
                        out.push(ArgEff::RemoveAll);
                        if up == "ALLSELECTED" {
                            // back to the visual's outer filters
                            let filters = self.outer_on(None)?;
                            out.push(ArgEff::Set {
                                filters,
                                keep: true,
                                also_remove: Vec::new(),
                            });
                        }
                        return Ok(());
                    }
                    let mut cols = HashSet::new();
                    for a in args.iter().flatten() {
                        match a {
                            Expr::Name { name, .. } => match self.table_id(name) {
                                Some(t) => cols.extend(self.expanded_cols(t)),
                                None => return unsupported(format!("{up}() of `{name}`")),
                            },
                            other => {
                                cols.insert(self.col_arg(other, s.rc, &up)?);
                            }
                        }
                    }
                    let restore = if up == "ALLSELECTED" {
                        self.outer_on(Some(&cols))?
                    } else {
                        Vec::new()
                    };
                    out.push(ArgEff::Remove(cols));
                    if !restore.is_empty() {
                        out.push(ArgEff::Set {
                            filters: restore,
                            keep: true,
                            also_remove: Vec::new(),
                        });
                    }
                    return Ok(());
                }
                "ALLEXCEPT" => {
                    let Some(Expr::Name { name: t, .. }) = arg(args, 0) else {
                        return unsupported("ALLEXCEPT() of something other than a table");
                    };
                    let Some(t) = self.table_id(t) else {
                        return unsupported(format!("ALLEXCEPT() of unknown table `{t}`"));
                    };
                    let mut cols = self.expanded_cols(t);
                    for a in args.iter().skip(1).flatten() {
                        match a {
                            Expr::Name { name, .. } => {
                                if let Some(x) = self.table_id(name) {
                                    for c in self.table_cols(x) {
                                        cols.remove(&c);
                                    }
                                }
                            }
                            other => {
                                let c = self.col_arg(other, s.rc, &up)?;
                                cols.remove(&c);
                            }
                        }
                    }
                    out.push(ArgEff::Remove(cols));
                    return Ok(());
                }
                "USERELATIONSHIP" | "CROSSFILTER" => {
                    let a = self.col_arg(need(args, 0, &up)?, s.rc, &up)?;
                    let b = self.col_arg(need(args, 1, &up)?, s.rc, &up)?;
                    let Some(r) = self
                        .rels
                        .iter()
                        .position(|r| (r.from == a && r.to == b) || (r.from == b && r.to == a))
                    else {
                        return unsupported(format!("{up}() without a relationship between its columns"));
                    };
                    if up == "USERELATIONSHIP" {
                        let (ft, tt) = self.rels.get(r).map_or((0, 0), |x| (x.from_t, x.to_t));
                        let others = self
                            .rels
                            .iter()
                            .enumerate()
                            .filter(|(i, x)| {
                                *i != r
                                    && ((x.from_t == ft && x.to_t == tt) || (x.from_t == tt && x.to_t == ft))
                            })
                            .map(|(i, _)| RelOverride {
                                rel: i,
                                active: Some(false),
                                dir: None,
                            })
                            .collect();
                        out.push(ArgEff::Rel(
                            RelOverride {
                                rel: r,
                                active: Some(true),
                                dir: None,
                            },
                            others,
                        ));
                    } else {
                        let dir = match arg(args, 2).and_then(keyword).as_deref() {
                            Some("NONE") => Dir::None,
                            Some("BOTH") => Dir::Both,
                            Some("ONEWAY") => Dir::Single,
                            other => {
                                return unsupported(format!(
                                    "CROSSFILTER direction `{}`",
                                    other.unwrap_or("?")
                                ));
                            }
                        };
                        out.push(ArgEff::Rel(
                            RelOverride {
                                rel: r,
                                active: None,
                                dir: Some(dir),
                            },
                            Vec::new(),
                        ));
                    }
                    return Ok(());
                }
                _ => {}
            }
        }
        // a calendar-based time intelligence function (`preview_eval_calendar.rs`)
        if self.calendar_filter(e, s, keep, out)? {
            return Ok(());
        }
        // a filter over one column's values, or a fact table's rows: straight from its codes when
        // it compiles (also a query variable not evaluated yet, Desktop's `VAR __DS0FilterTable =
        // FILTER(…)`, in the context it is defined in)
        let lazy_filters = match e {
            Expr::Name { name, .. } => match s.env.iter().rev().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
                Some((_, Bind::L(l))) if l.fact.is_some() => l.fact_filters(s.fc),
                Some((_, Bind::L(l))) if l.cell.get().is_none() => {
                    let l = Rc::clone(l);
                    let fc = FCtx::default();
                    let scope = Scope {
                        fc: &fc,
                        rc: &[],
                        env: &l.env,
                        depth: 0,
                        mdepth: 0,
                    };
                    let saved = self.take_dynamic();
                    let r = self.compiled_filters(&l.expr, &scope);
                    self.restore_dynamic(saved);
                    r?
                }
                _ => None,
            },
            _ => None,
        };
        let compiled = match lazy_filters {
            Some(f) => Some(f),
            None => self.compiled_filters(e, s)?,
        };
        let filters = match compiled {
            Some(f) => f,
            None => {
                let tab = if self.is_table_expr(e, s.env) {
                    self.table(e, s)?
                } else {
                    self.predicate_table(e, s)?
                };
                self.tab_filters(s.fc, &tab)?
            }
        };
        out.push(self.set_effect(filters, keep));
        Ok(())
    }

    /// The filters of the filter argument `e` made without its rows; `None`: from its table.
    fn compiled_filters(&mut self, e: &Expr, s: &Scope) -> Result<Option<Vec<Filter>>, Fail> {
        match self.filter_codes_arg(e, s)? {
            Some(f) => Ok(Some(vec![f])),
            None => self.fact_filters(e, s),
        }
    }

    /// The effect of a filter argument that sets `filters`; a filter on the date key of a date
    /// table also removes the filters on the rest of that table.
    fn set_effect(&self, filters: Vec<Filter>, keep: bool) -> ArgEff {
        let mut also_remove = Vec::new();
        if let [f] = filters.as_slice()
            && let (FKind::Codes(_) | FKind::Code(_), Some(c)) = (&f.kind, f.cols.first())
            && self.is_date_key(*c)
        {
            also_remove = self.table_cols(f.table);
        }
        ArgEff::Set {
            filters,
            keep,
            also_remove,
        }
    }

    /// A boolean filter argument as the table `FILTER(ALL(columns), predicate)`.
    fn predicate_table(&mut self, e: &Expr, s: &Scope) -> Result<Tab, Fail> {
        let mut found: Vec<ColId> = Vec::new();
        self.predicate_cols(e, &mut found, 0)?;
        let Some(first) = found.first().copied() else {
            return unsupported("a CALCULATE filter that references no column");
        };
        let t = self.col_table(first)?;
        for c in &found {
            if self.col_table(*c)? != t {
                return unsupported("a CALCULATE filter over columns of several tables");
            }
        }
        let all = self.all_tuples(&found)?;
        self.filter_tab(&all, e, s)
    }

    fn predicate_cols(&mut self, e: &Expr, out: &mut Vec<ColId>, depth: usize) -> Result<(), Fail> {
        if depth > MAX_EXPR_DEPTH {
            return unsupported("the expression nests too deeply");
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Column {
                table,
                name,
                variation: Some(v),
                ..
            } => {
                let c = self.variation_col(table.as_deref(), name, &v.name)?;
                if !out.contains(&c) {
                    out.push(c);
                }
            }
            Expr::Column { table, name, .. } => {
                if self.measure_def(table.as_deref(), name).is_none()
                    && let Some(t) = table
                    && let Some(c) = self.col_id(t, name)
                    && !out.contains(&c)
                {
                    out.push(c);
                }
            }
            Expr::Unary { operand, .. } => self.predicate_cols(operand, out, d)?,
            Expr::Binary { lhs, rhs, .. } => {
                self.predicate_cols(lhs, out, d)?;
                self.predicate_cols(rhs, out, d)?;
            }
            Expr::Chain { operands, .. } => {
                for x in operands {
                    self.predicate_cols(x, out, d)?;
                }
            }
            Expr::Call { name, args, .. } => {
                // aggregations inside the predicate are evaluated in the outer filter context
                let up = name.to_ascii_uppercase();
                let row_level = matches!(
                    up.as_str(),
                    "IF" | "SWITCH"
                        | "NOT"
                        | "AND"
                        | "OR"
                        | "ISBLANK"
                        | "YEAR"
                        | "MONTH"
                        | "DAY"
                        | "QUARTER"
                        | "ABS"
                        | "INT"
                        | "ROUND"
                        | "COALESCE"
                        | "DATE"
                        | "EOMONTH"
                        | "EDATE"
                        | "CONTAINSSTRING"
                        | "LEFT"
                        | "RIGHT"
                        | "UPPER"
                        | "LOWER"
                        | "TRIM"
                        | "LEN"
                        | "SEARCH"
                        | "FIND"
                );
                if row_level {
                    for a in args.iter().flatten() {
                        self.predicate_cols(a, out, d)?;
                    }
                }
            }
            Expr::Tuple { items, .. } => {
                for i in items {
                    self.predicate_cols(i, out, d)?;
                }
            }
            Expr::Var { bindings, body, .. } => {
                for b in bindings {
                    self.predicate_cols(&b.value, out, d)?;
                }
                self.predicate_cols(body, out, d)?;
            }
            _ => {}
        }
        Ok(())
    }

    /// `ALL(cols)` (columns of one table): their existing combinations, with the blank row.
    fn all_tuples(&mut self, cols: &[ColId]) -> Result<Tab, Fail> {
        let Some(first) = cols.first().copied() else {
            return unsupported("ALL() without columns");
        };
        if let Some(t) = self.all_tuples_storage(cols)? {
            return Ok(t);
        }
        let t = self.col_table(first)?;
        let blank = self.has_blank_row(t)?;
        let datas = cols.iter().map(|c| self.col(*c)).collect::<Result<Vec<_>, _>>()?;
        let n = self.rows(t)?;
        self.tick(n.saturating_mul(cols.len()))?;
        let mut seen: HashSet<Vec<u32>> = HashSet::new();
        let mut keys: Vec<Vec<u32>> = Vec::new();
        for row in 0..n {
            let key: Vec<u32> = datas.iter().map(|d| d.codes.get(row).unwrap_or(0)).collect();
            if seen.insert(key.clone()) {
                keys.push(key);
            }
        }
        let zero = vec![0u32; cols.len()];
        if blank && !seen.contains(&zero) {
            keys.push(zero);
        }
        let rows: Vec<Vec<V>> = keys
            .iter()
            .map(|k| {
                datas
                    .iter()
                    .zip(k)
                    .map(|(d, code)| d.values.get(*code as usize).map_or(V::Blank, V::of_cell))
                    .collect()
            })
            .collect();
        Ok(Tab::tuples(cols.iter().map(|c| TCol::of(*c)).collect(), rows))
    }

    /// The rows of `t` where `pred` is true.
    fn filter_tab(&mut self, t: &Tab, pred: &Expr, s: &Scope) -> Result<Tab, Fail> {
        if let Some(pred) = self.row_vars(pred, t)? {
            return self.filter_tab(t, &pred, s);
        }
        let rows = once::Rows::of(t);
        if let Some((env, body)) = self.free_vars(pred, s, &rows) {
            return self.filter_tab(t, body, &Scope { env: &env, ..*s });
        }
        self.with_parts(pred, s, &rows, |eng| eng.rows_kept(t, pred, s))
    }

    fn rows_kept(&mut self, t: &Tab, pred: &Expr, s: &Scope) -> Result<Tab, Fail> {
        if let Some(t) = self.filter_by_codes(t, pred, s)? {
            return Ok(t);
        }
        if let Some(t) = self.filter_values(t, pred, s)? {
            return Ok(t);
        }
        let keep = self.each(t, pred, s)?;
        let mut picked = Vec::new();
        for (i, k) in keep.iter().enumerate() {
            if truth(k)? {
                picked.push(i);
            }
        }
        Ok(subset(t, &picked))
    }

    // --- table expressions ------------------------------------------------------------------

    /// The table `e` evaluates to, counted against the query's memory cap while it lives
    /// (`preview_eval_mem.rs`).
    fn table(&mut self, e: &Expr, s: &Scope) -> Result<Tab, Fail> {
        let t = self.table_of(e, s)?;
        if self.mem.on() {
            let n = t.len();
            self.hold_tab(&t, &|| format!("the table of {} ({n} rows)", expr_label(e)))?;
        }
        Ok(t)
    }

    fn table_of(&mut self, e: &Expr, s: &Scope) -> Result<Tab, Fail> {
        let s = s.deeper()?;
        match e {
            Expr::Name { name, .. } => {
                let lower = name.to_lowercase();
                if let Some((_, b)) = s.env.iter().rev().find(|(n, _)| *n == lower) {
                    return match b {
                        Bind::T(t) => Ok(t.clone()),
                        Bind::L(l) => {
                            let l = Rc::clone(l);
                            self.force_lazy(&l)
                        }
                        Bind::S(_) | Bind::C(_) => {
                            unsupported(format!("`{name}` is a scalar where a table is expected"))
                        }
                    };
                }
                match self.table_id(name) {
                    Some(t) => {
                        let rows = self.visible_rows(s.fc, t)?;
                        Ok(Tab::rows_of(t, rows))
                    }
                    None => unsupported(format!("unknown table `{name}`")),
                }
            }
            Expr::TableCtor { rows, .. } => {
                let mut out = Vec::with_capacity(rows.len());
                let mut width = None;
                for r in rows {
                    let vals: Vec<V> = match r {
                        Expr::Tuple { items, .. } => items
                            .iter()
                            .map(|i| self.scalar(i, &s))
                            .collect::<Result<_, _>>()?,
                        other => vec![self.scalar(other, &s)?],
                    };
                    if *width.get_or_insert(vals.len()) != vals.len() {
                        return dax_error("table constructor rows of different widths");
                    }
                    out.push(vals);
                }
                let cols = self.ctor_cols(rows, width.unwrap_or(1), 0);
                let keys = self.text_keys();
                for (i, c) in cols.iter().enumerate() {
                    if c.ty == Some(DataType::String) {
                        for r in &mut out {
                            if let Some(v) = r.get_mut(i)
                                && !matches!(v, V::Blank | V::Text(_))
                            {
                                *v = V::Text(text_of(v));
                            }
                        }
                        one_spelling(&mut out, i, &keys);
                    }
                }
                Ok(Tab::tuples(cols, out))
            }
            Expr::Var { bindings, body, .. } => {
                let mut env = s.env.clone();
                for b in bindings {
                    let val = {
                        let inner = Scope { env: &env, ..s };
                        if self.is_table_expr(&b.value, &env) {
                            self.table_bind(&b.value, &inner)?
                        } else {
                            self.scalar_bind(&b.value, &inner)?
                        }
                    };
                    env.push((b.name.to_lowercase(), val));
                }
                let inner = Scope { env: &env, ..s };
                self.table(body, &inner)
            }
            Expr::Call { name, args, .. } => self.table_call(name, args, &s),
            _ => unsupported("an expression that is not a table where a table is expected"),
        }
    }

    fn table_call(&mut self, name: &str, args: &[Option<Expr>], s: &Scope) -> Result<Tab, Fail> {
        let up = name.to_ascii_uppercase();
        match up.as_str() {
            "FILTER" => {
                let t = self.table(need(args, 0, &up)?, s)?;
                let pred = need(args, 1, &up)?;
                if matches!(t, Tab::Tuples { levels: Some(_), .. }) {
                    // the rows of a SUMMARIZE with ROLLUP keep their levels, with the columns
                    // the condition reads (`preview_eval_levels.rs`)
                    let rows = once::Rows::of(&t);
                    let keep = self.with_parts(pred, s, &rows, |eng| eng.each(&t, pred, s))?;
                    let mut picked = Vec::new();
                    for (i, k) in keep.iter().enumerate() {
                        if truth(k)? {
                            picked.push(i);
                        }
                    }
                    let out = subset(&t, &picked);
                    return self.keep_levels(&t, out, Some(&picked), &[pred]);
                }
                self.filter_tab(&t, pred, s)
            }
            "VALUES" | "DISTINCT" => match need(args, 0, &up)? {
                e @ Expr::Column { table, name, .. }
                    if table.is_some() || self.ext_value(name, s.rc).is_none() =>
                {
                    let c = self.col_arg(e, s.rc, &up)?;
                    let codes = self.values_codes(s.fc, c, up == "VALUES")?;
                    let d = self.col(c)?;
                    Ok(Tab::of_codes(c, d, codes))
                }
                other => self.values_table(&up, other, s),
            },
            "ALL" | "ALLNOBLANKROW" | "ALLSELECTED" | "REMOVEFILTERS" | "ALLCROSSFILTERED" => {
                let first = need(args, 0, &up)?;
                if up == "ALLSELECTED" && !self.outer.filters.is_empty() {
                    // the rows or values the visual's outer filters leave
                    let outer = self.outer.child();
                    if let Expr::Name { name, .. } = first {
                        let Some(t) = self.table_id(name) else {
                            return unsupported(format!("{up}() of `{name}`"));
                        };
                        let rows = self.visible_rows(&outer, t)?;
                        return Ok(Tab::rows_of(t, rows));
                    }
                    if args.len() == 1 {
                        let c = self.col_arg(first, s.rc, &up)?;
                        let codes = self.values_codes(&outer, c, true)?;
                        return Ok(Tab::of_codes(c, self.col(c)?, codes));
                    }
                }
                if let Expr::Name { name, .. } = first {
                    let Some(t) = self.table_id(name) else {
                        return unsupported(format!("{up}() of `{name}`"));
                    };
                    let n = self.rows(t)?;
                    let mut rows: Vec<u32> = (0..n).filter_map(|r| u32::try_from(r).ok()).collect();
                    // ALL(table) includes the virtual blank row when it exists.
                    if up != "ALLNOBLANKROW"
                        && self.has_blank_row(t)?
                        && let Ok(b) = u32::try_from(n)
                    {
                        rows.push(b);
                    }
                    return Ok(Tab::rows_of(t, rows));
                }
                let mut cols = Vec::new();
                for a in args.iter().flatten() {
                    cols.push(self.col_arg(a, s.rc, &up)?);
                }
                let t = self.all_tuples(&cols)?;
                if up != "ALLNOBLANKROW" {
                    return Ok(t);
                }
                let Tab::Tuples { cols, rows, .. } = t else {
                    return Ok(t);
                };
                Ok(Tab::Tuples {
                    cols,
                    rows: rows
                        .iter()
                        .filter(|r| !r.iter().all(V::is_blank))
                        .cloned()
                        .collect::<Vec<_>>()
                        .into(),
                    levels: None,
                })
            }
            "CALCULATETABLE" => {
                let fc = self.calc_ctx(args, s)?;
                let inner = Scope {
                    fc: &fc,
                    rc: &[],
                    ..*s
                };
                self.table(need(args, 0, &up)?, &inner)
            }
            "KEEPFILTERS" => self.table(need(args, 0, &up)?, s),
            // Desktop's line charts sample a large axis down to `size` points; a table that is
            // not larger is returned as it is (Desktop 2.159). Sampling itself is not evaluated.
            "SAMPLEAXISWITHLOCALMINMAX" => {
                let size = num(&self.scalar(need(args, 0, &up)?, s)?)?.unwrap_or(0.0);
                let t = self.table(need(args, 1, &up)?, s)?;
                if (t.len() as f64) <= size {
                    Ok(t)
                } else {
                    unsupported(format!(
                        "SAMPLEAXISWITHLOCALMINMAX() sampling {} rows down to {size}",
                        t.len()
                    ))
                }
            }
            "TREATAS" => {
                let t = self.table(need(args, 0, &up)?, s)?;
                let rows = self.tab_values(&t)?;
                let mut cols = Vec::new();
                for a in args.iter().skip(1).flatten() {
                    cols.push(TCol::of(self.col_arg(a, s.rc, &up)?));
                }
                if rows.first().is_some_and(|r| r.len() != cols.len()) {
                    return dax_error("TREATAS() column count does not match the table");
                }
                Ok(Tab::Tuples {
                    cols: Arc::new(cols),
                    rows,
                    levels: None,
                })
            }
            _ if window::handles_table(&up) => self.window_table(&up, args, s),
            _ if pick::handles_table(&up) => self.pick_table(&up, args, s),
            _ => match self.table_function(&up, args, s)? {
                Some(t) => Ok(t),
                None => match self.more_table(&up, args, s)? {
                    Some(t) => Ok(t),
                    None => match self.info_table(&up, args, s)? {
                        Some(t) => Ok(t),
                        None => self.time_intelligence(&up, args, s),
                    },
                },
            },
        }
    }

    // --- time intelligence ------------------------------------------------------------------

    /// The date column and the sorted days of a `dates` argument.
    fn dates_arg(&mut self, e: &Expr, s: &Scope, f: &str) -> Result<(ColId, Vec<i64>), Fail> {
        let (c, vals): (ColId, Vec<V>) = match e {
            Expr::Column { table, name, .. } if self.measure_def(table.as_deref(), name).is_none() => {
                let c = self.resolve_col(e, table.as_deref(), name, s.rc)?;
                // a column argument is CALCULATETABLE(DISTINCT(column)): context transition
                let codes = if s.rc.is_empty() {
                    self.values_codes(s.fc, c, false)?
                } else {
                    let fc = self.transitioned(s.fc, s.rc)?;
                    self.values_codes(&fc, c, false)?
                };
                let vals = codes
                    .iter()
                    .map(|code| self.value_of_code(c, *code))
                    .collect::<Result<_, _>>()?;
                (c, vals)
            }
            other => match self.table(other, s)? {
                Tab::Tuples { cols, rows, .. } if cols.len() == 1 => match cols.first().and_then(|c| c.lin) {
                    Some(c) => (c, rows.iter().filter_map(|r| r.first().cloned()).collect()),
                    None => return unsupported(format!("{f}() of a table without a date column")),
                },
                _ => return unsupported(format!("{f}() of a table that is not one date column")),
            },
        };
        let mut days: Vec<i64> = vals
            .iter()
            .filter_map(|v| num(v).ok().flatten())
            .filter(|x| x.is_finite() && x.abs() < 3_000_000.0)
            .map(|x| x.floor() as i64)
            .collect();
        days.sort_unstable();
        days.dedup();
        Ok((c, days))
    }

    /// The dates of column `c` within the union of `ranges`.
    fn dates_in(&mut self, c: ColId, ranges: &[(i64, i64)]) -> Result<Tab, Fail> {
        let all = self.all_dates(c)?;
        let mut picked: Vec<(i64, f64)> = Vec::new();
        for (lo, hi) in ranges {
            if lo > hi {
                continue;
            }
            let start = all.partition_point(|(d, _)| d < lo);
            for p in all.iter().skip(start) {
                if p.0 > *hi {
                    break;
                }
                picked.push(*p);
            }
        }
        picked.sort_by_key(|a| a.0);
        picked.dedup_by_key(|p| p.0);
        self.tick(picked.len())?;
        Ok(Tab::tuples(
            vec![TCol::of(c)],
            picked.into_iter().map(|(_, x)| vec![V::Date(x)]).collect(),
        ))
    }

    fn interval(&self, e: Option<&Expr>, f: &str) -> Result<Interval, Fail> {
        match e.and_then(keyword).as_deref() {
            Some("DAY") => Ok(Interval::Day),
            Some("MONTH") => Ok(Interval::Month),
            Some("QUARTER") => Ok(Interval::Quarter),
            Some("YEAR") => Ok(Interval::Year),
            _ => unsupported(format!("{f}() interval")),
        }
    }

    /// The fiscal year end (month, day) of an optional `year_end_date` argument.
    fn year_end(&mut self, e: Option<&Expr>, s: &Scope) -> Result<(i64, i64), Fail> {
        let Some(e) = e else {
            return Ok((12, 31));
        };
        let text = match self.scalar(e, s)? {
            V::Text(t) => t,
            V::Date(x) => {
                let (_, m, d) = ymd(x.floor() as i64);
                return Ok((m, d));
            }
            V::Blank => return Ok((12, 31)),
            _ => return unsupported("a year-end date that is not text"),
        };
        let parts: Vec<i64> = text
            .split(['/', '-', '.', ' '])
            .filter(|p| !p.is_empty())
            .take(2)
            .map(|p| p.trim().parse::<i64>())
            .collect::<Result<_, _>>()
            .map_err(|_| Fail::Unsupported(format!("year-end date `{text}`")))?;
        let [a, b] = parts.as_slice() else {
            return unsupported(format!("year-end date `{text}`"));
        };
        let (m, d) = if *a > 12 {
            (*b, *a)
        } else if *b > 12 || !self.day_first {
            (*a, *b)
        } else {
            (*b, *a)
        };
        if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
            return unsupported(format!("year-end date `{text}`"));
        }
        Ok((m, d))
    }

    fn time_intelligence(&mut self, up: &str, args: &[Option<Expr>], s: &Scope) -> Result<Tab, Fail> {
        let f = up;
        // a calendar reference: calendar-based time intelligence (`preview_eval_calendar.rs`)
        if calendar_ti::takes_calendar(up)
            && let Some(cal) = arg(args, 0).and_then(|a| self.calendar_of(a))
        {
            return Ok(self.calendar_table(up, &cal, args, s)?.0);
        }
        if calendar_ti::takes_calendar(up) {
            self.refuse_nested_calendar(up, arg(args, 0))?;
        }
        if matches!(
            up,
            "DATESWTD" | "STARTOFWEEK" | "ENDOFWEEK" | "PREVIOUSWEEK" | "NEXTWEEK"
        ) {
            return dax_error(format!(
                "{up}() needs a calendar: week functions only work with calendar-based time intelligence"
            ));
        }
        match up {
            "DATESYTD" | "DATESQTD" | "DATESMTD" => {
                let (c, d) = self.dates_arg(need(args, 0, f)?, s, f)?;
                let Some(&last) = d.last() else {
                    return Ok(Tab::empty_of(c));
                };
                let start = match up {
                    "DATESYTD" => {
                        let ye = self.year_end(arg(args, 1), s)?;
                        fiscal_year(last, ye).0
                    }
                    "DATESQTD" => month_start(quarter_index(last) * 3),
                    _ => month_start(month_index(last)),
                };
                self.dates_in(c, &[(start, last)])
            }
            "SAMEPERIODLASTYEAR" | "DATEADD" => {
                let (c, d) = self.dates_arg(need(args, 0, f)?, s, f)?;
                let (k, iv) = if up == "DATEADD" {
                    let k = self.int_arg(need(args, 1, f)?, s)?;
                    (k, self.interval(arg(args, 2), f)?)
                } else {
                    (-1, Interval::Year)
                };
                let ranges = shift_blocks(&d, k, iv);
                self.dates_in(c, &ranges)
            }
            "PARALLELPERIOD" => {
                let (c, d) = self.dates_arg(need(args, 0, f)?, s, f)?;
                let k = self.int_arg(need(args, 1, f)?, s)?;
                let iv = self.interval(arg(args, 2), f)?;
                let (Some(&lo), Some(&hi)) = (d.first(), d.last()) else {
                    return Ok(Tab::empty_of(c));
                };
                let range = match iv {
                    Interval::Month => (month_start(month_index(lo) + k), month_end(month_index(hi) + k)),
                    Interval::Quarter => (
                        month_start((quarter_index(lo) + k) * 3),
                        month_end((quarter_index(hi) + k) * 3 + 2),
                    ),
                    Interval::Year => {
                        let (ylo, _, _) = ymd(lo);
                        let (yhi, _, _) = ymd(hi);
                        (serial(ylo + k, 1, 1), serial(yhi + k, 12, 31))
                    }
                    Interval::Day => return unsupported("PARALLELPERIOD() by day"),
                };
                self.dates_in(c, &[range])
            }
            "PREVIOUSDAY" | "PREVIOUSMONTH" | "PREVIOUSQUARTER" | "PREVIOUSYEAR" | "NEXTDAY"
            | "NEXTMONTH" | "NEXTQUARTER" | "NEXTYEAR" => {
                let (c, d) = self.dates_arg(need(args, 0, f)?, s, f)?;
                let (Some(&lo), Some(&hi)) = (d.first(), d.last()) else {
                    return Ok(Tab::empty_of(c));
                };
                let range = match up {
                    "PREVIOUSDAY" => (lo - 1, lo - 1),
                    "NEXTDAY" => (hi + 1, hi + 1),
                    "PREVIOUSMONTH" => (month_start(month_index(lo) - 1), month_end(month_index(lo) - 1)),
                    "NEXTMONTH" => (month_start(month_index(hi) + 1), month_end(month_index(hi) + 1)),
                    "PREVIOUSQUARTER" => {
                        let q = quarter_index(lo) - 1;
                        (month_start(q * 3), month_end(q * 3 + 2))
                    }
                    "NEXTQUARTER" => {
                        let q = quarter_index(hi) + 1;
                        (month_start(q * 3), month_end(q * 3 + 2))
                    }
                    "PREVIOUSYEAR" => {
                        let ye = self.year_end(arg(args, 1), s)?;
                        let end = fiscal_year(lo, ye).0 - 1;
                        (fiscal_year(end, ye).0, end)
                    }
                    _ => {
                        let ye = self.year_end(arg(args, 1), s)?;
                        let start = fiscal_year(hi, ye).1 + 1;
                        (start, fiscal_year(start, ye).1)
                    }
                };
                self.dates_in(c, &[range])
            }
            "DATESINPERIOD" => {
                let c = self.col_arg(need(args, 0, f)?, s.rc, f)?;
                let Some(start) = self.day_arg(need(args, 1, f)?, s)? else {
                    return Ok(Tab::empty_of(c));
                };
                let k = self.int_arg(need(args, 2, f)?, s)?;
                let iv = self.interval(arg(args, 3), f)?;
                let range = match (iv, k.cmp(&0)) {
                    (_, Ordering::Equal) => return Ok(Tab::empty_of(c)),
                    (Interval::Day, Ordering::Less) => (start + k + 1, start),
                    (Interval::Day, Ordering::Greater) => (start, start + k - 1),
                    (iv, Ordering::Less) => (shift_eom(start, k * iv.months()) + 1, start),
                    (iv, Ordering::Greater) => (start, shift_eom(start, k * iv.months()) - 1),
                };
                self.dates_in(c, &[range])
            }
            "DATESBETWEEN" => {
                let c = self.col_arg(need(args, 0, f)?, s.rc, f)?;
                let all = self.all_dates(c)?;
                let lo = match self.day_arg(need(args, 1, f)?, s)? {
                    Some(x) => x,
                    None => all.first().map_or(0, |p| p.0),
                };
                let hi = match self.day_arg(need(args, 2, f)?, s)? {
                    Some(x) => x,
                    None => all.last().map_or(0, |p| p.0),
                };
                self.dates_in(c, &[(lo, hi)])
            }
            "FIRSTDATE" | "LASTDATE" => {
                let (c, d) = self.dates_arg(need(args, 0, f)?, s, f)?;
                let pick = if up == "FIRSTDATE" { d.first() } else { d.last() };
                match pick {
                    Some(x) => self.dates_in(c, &[(*x, *x)]),
                    None => Ok(Tab::empty_of(c)),
                }
            }
            "STARTOFMONTH" | "STARTOFQUARTER" | "STARTOFYEAR" | "ENDOFMONTH" | "ENDOFQUARTER"
            | "ENDOFYEAR" => {
                let (c, d) = self.dates_arg(need(args, 0, f)?, s, f)?;
                let start = up.starts_with("START");
                let pivot = if start { d.first() } else { d.last() };
                let Some(&x) = pivot else {
                    return Ok(Tab::empty_of(c));
                };
                let (lo, hi) = match up {
                    _ if up.ends_with("MONTH") => (month_start(month_index(x)), month_end(month_index(x))),
                    _ if up.ends_with("QUARTER") => {
                        let q = quarter_index(x);
                        (month_start(q * 3), month_end(q * 3 + 2))
                    }
                    _ => {
                        let ye = self.year_end(arg(args, 1), s)?;
                        fiscal_year(x, ye)
                    }
                };
                let Tab::Tuples { rows, .. } = self.dates_in(c, &[(lo, hi)])? else {
                    return internal();
                };
                let one = if start { rows.first() } else { rows.last() };
                Ok(Tab::tuples(vec![TCol::of(c)], one.cloned().into_iter().collect()))
            }
            _ => unsupported(format!("{up}() is not evaluated by the preview")),
        }
    }
}

/// `DATEADD` ranges: each run of consecutive days moves by `k` intervals; a run of several days
/// ending on a month's last day ends on the target month's last day.
fn shift_blocks(days: &[i64], k: i64, iv: Interval) -> Vec<(i64, i64)> {
    let mut blocks: Vec<(i64, i64)> = Vec::new();
    for d in days {
        match blocks.last_mut() {
            Some((_, e)) if *e + 1 == *d => *e = *d,
            _ => blocks.push((*d, *d)),
        }
    }
    let months = k * iv.months();
    blocks
        .into_iter()
        .map(|(s, e)| {
            if iv == Interval::Day {
                (s + k, e + k)
            } else if s == e {
                let x = shift_clip(s, months);
                (x, x)
            } else {
                let end = if is_month_end(e) {
                    month_end(month_index(e) + months)
                } else {
                    shift_clip(e, months)
                };
                (shift_clip(s, months), end)
            }
        })
        .collect()
}

/// The aggregation a function call with `n` arguments computes over a column (`SUM(T[c])`).
fn agg_function(up: &str, n: usize) -> Option<Agg> {
    Some(match up {
        "SUM" => Agg::Sum,
        "AVERAGE" => Agg::Avg,
        "MIN" if n == 1 => Agg::Min,
        "MAX" if n == 1 => Agg::Max,
        "MEDIAN" => Agg::Median,
        "STDEV.S" => Agg::StdDev,
        "VAR.S" => Agg::Var,
        "STDEV.P" => Agg::StdDevP,
        "VAR.P" => Agg::VarP,
        "COUNT" | "COUNTA" => Agg::Count,
        "COUNTBLANK" => Agg::CountBlank,
        "DISTINCTCOUNT" => Agg::Distinct,
        "DISTINCTCOUNTNOBLANK" => Agg::DistinctNoBlank,
        _ => return None,
    })
}

impl Engine<'_, '_> {
    /// [`iterate_agg`] of the values of `body` over `src`, whole numbers added as such.
    fn iterate_agg(&mut self, f: &str, vals: Vec<V>, src: &Expr, body: &Expr) -> Result<V, Fail> {
        let lang = self.lang;
        iterate_typed(lang, f, vals, || {
            self.iterated_type(src, body) == Some(DataType::Int64)
        })
    }

    /// `SUMX` or `AVERAGEX` of the values of `body` over `src`, each counted for some rows, when
    /// they are whole numbers; `None`: decimal ones.
    fn whole_iterated<'v>(
        &mut self,
        f: &str,
        vals: impl Iterator<Item = (&'v V, u64)> + Clone,
        src: &Expr,
        body: &Expr,
    ) -> Option<V> {
        whole_iterated(f, vals, || self.iterated_type(src, body) == Some(DataType::Int64))
    }
}

/// [`Engine::iterate_agg`], `whole` saying whether the values are whole numbers when they do not.
fn iterate_typed(lang: TextOrder, f: &str, vals: Vec<V>, whole: impl FnOnce() -> bool) -> Result<V, Fail> {
    // (what a double may not add: rare, and found while adding)
    let past = matches!(f, "SUMX" | "AVERAGEX")
        && whole::is_past(
            vals.iter()
                .map(|v| match v {
                    V::Num(x) => x.abs(),
                    V::Whole(n) => (*n as f64).abs(),
                    _ => 0.0,
                })
                .sum(),
        );
    if past && let Some(v) = whole_iterated(f, vals.iter().map(|v| (v, 1)), whole) {
        return Ok(v);
    }
    iterate_agg(lang, f, vals)
}

/// [`Engine::whole_iterated`], `whole` as in [`iterate_typed`].
fn whole_iterated<'v>(
    f: &str,
    vals: impl Iterator<Item = (&'v V, u64)> + Clone,
    whole: impl FnOnce() -> bool,
) -> Option<V> {
    let (sum, sure) = whole_sum(vals.clone())?;
    if !sure && !whole() {
        return None;
    }
    Some(if f == "AVERAGEX" {
        let n = vals
            .filter(|(v, _)| !v.is_blank())
            .fold(0u64, |n, (_, k)| n.saturating_add(k));
        V::Num(sum as f64 / n as f64)
    } else {
        V::whole_result(sum)
    })
}

fn iterate_agg(lang: TextOrder, f: &str, vals: Vec<V>) -> Result<V, Fail> {
    let present: Vec<V> = vals.into_iter().filter(|v| !v.is_blank()).collect();
    // the engine refuses booleans there (Desktop 2.160)
    if matches!(f, "SUMX" | "AVERAGEX" | "COUNTX" | "MINX" | "MAXX")
        && present.iter().any(|v| matches!(v, V::Bool(_)))
    {
        return dax_error(format!("{f}() cannot work with values of type Boolean"));
    }
    match f {
        "COUNTX" | "COUNTAX" => Ok(if present.is_empty() {
            V::Blank
        } else {
            V::Num(present.len() as f64)
        }),
        "MINX" | "MAXX" => {
            let mut best: Option<V> = None;
            for v in present {
                let better = match &best {
                    None => true,
                    Some(b) => {
                        let o = order_vals(lang, &v, b)?;
                        if f == "MINX" {
                            o == Ordering::Less
                        } else {
                            o == Ordering::Greater
                        }
                    }
                };
                if better {
                    best = Some(v);
                }
            }
            Ok(best.unwrap_or(V::Blank))
        }
        _ if !present.is_empty() && present.iter().all(|v| matches!(v, V::Cur(_))) => {
            let total: i128 = present
                .iter()
                .map(|v| if let V::Cur(n) = v { i128::from(*n) } else { 0 })
                .sum();
            let count = i128::try_from(present.len()).unwrap_or(i128::MAX);
            let r = if f == "AVERAGEX" {
                currency::div_round(total, count)
            } else {
                i64::try_from(total).ok()
            };
            r.map_or_else(overflow, |n| Ok(V::Cur(n)))
        }
        _ => {
            let mut sum = 0.0;
            let mut n = 0u64;
            for v in &present {
                if let Some(x) = num(v)? {
                    sum += x;
                    n = n.saturating_add(1);
                }
            }
            Ok(match (n, f) {
                (0, _) => V::Blank,
                (_, "AVERAGEX") => V::Num(sum / n as f64),
                _ => V::Num(sum),
            })
        }
    }
}

/// `SUM`, `AVERAGE` or `MEDIAN` of a whole-number column (`items`: the values met and the
/// rows of each)
/// whose values add up past what a double holds: the sum is exact and whole, the average is that sum
/// divided as doubles, and the median is a value of the column or, between two, a decimal number
/// (<https://learn.microsoft.com/dax/convert-function-dax>: `MEDIAN` of an integer column gives an
/// integer or a double).
fn whole_aggregate(agg: Agg, mut items: Vec<(i64, u64)>) -> V {
    let count = items.iter().map(|(_, n)| *n).fold(0, u64::saturating_add);
    if count == 0 {
        return V::Blank;
    }
    if agg == Agg::Median {
        items.sort_unstable();
        return whole_median(&items, count);
    }
    let total = items
        .iter()
        .map(|(x, n)| i128::from(*x).saturating_mul(i128::from(*n)))
        .fold(0i128, i128::saturating_add);
    if agg == Agg::Avg {
        V::Num(total as f64 / count as f64)
    } else {
        V::whole_result(total)
    }
}

/// The median of sorted whole numbers, each counted for some rows (`count` in all).
fn whole_median(items: &[(i64, u64)], count: u64) -> V {
    let nth = |k: u64| {
        let mut seen = 0u64;
        for (x, n) in items {
            seen = seen.saturating_add(*n);
            if seen > k {
                return *x;
            }
        }
        items.last().map_or(0, |p| p.0)
    };
    let hi = nth(count / 2);
    if count % 2 == 1 {
        return V::whole(hi);
    }
    let lo = nth((count / 2).saturating_sub(1));
    V::Num((i128::from(lo) + i128::from(hi)) as f64 / 2.0)
}

/// The sum of whole numbers (blanks aside), each counted for some rows, and whether one of them is
/// surely whole; `None` when some value is not one.
fn whole_sum<'v>(vals: impl Iterator<Item = (&'v V, u64)>) -> Option<(i128, bool)> {
    let (mut sum, mut sure) = (0i128, false);
    for (v, n) in vals {
        if v.is_blank() {
            continue;
        }
        sum = sum.saturating_add(i128::from(v.as_whole()?).saturating_mul(i128::from(n)));
        sure |= matches!(v, V::Whole(_));
    }
    Some((sum, sure))
}

/// A sum, average, median, standard deviation or variance of a column from the codes met,
/// ascending, and the rows of each: over `nums`, its values by code, or over Currency without them.
fn spread(
    agg: Agg,
    d: &ColData,
    nums: Option<&[Option<f64>]>,
    held: impl Iterator<Item = (u32, u64)>,
) -> Result<V, Fail> {
    let Some(nums) = nums else {
        return currency_aggregate(agg, &d.values, held);
    };
    let held: Vec<(u32, u64)> = held.collect();
    let mut items: Vec<(f64, u64)> = held
        .iter()
        .filter_map(|(code, n)| Some((nums.get(*code as usize).copied().flatten()?, *n)))
        .collect();
    let count: u64 = items.iter().map(|(_, n)| *n).sum();
    if count == 0 {
        return Ok(V::Blank);
    }
    let total: f64 = items.iter().map(|(x, n)| x * *n as f64).sum();
    if matches!(agg, Agg::Sum | Agg::Avg | Agg::Median)
        && d.kinds().2
        && whole::is_past(items.iter().map(|(x, n)| x.abs() * *n as f64).sum())
    {
        let whole = held
            .iter()
            .filter_map(|(code, n)| match d.values.get(*code as usize) {
                Some(CellValue::Int(x)) => Some((*x, *n)),
                _ => None,
            })
            .collect();
        return Ok(whole_aggregate(agg, whole));
    }
    let nf = count as f64;
    Ok(match agg {
        Agg::Sum => V::Num(total),
        Agg::Avg => V::Num(total / nf),
        Agg::Median => {
            items.sort_by(|a, b| number_order(a.0, b.0));
            let nth = |k: u64| {
                let mut seen = 0u64;
                for (x, n) in &items {
                    seen = seen.saturating_add(*n);
                    if seen > k {
                        return *x;
                    }
                }
                items.last().map_or(0.0, |p| p.0)
            };
            if count % 2 == 1 {
                V::Num(nth(count / 2))
            } else {
                V::Num((nth(count / 2 - 1) + nth(count / 2)) / 2.0)
            }
        }
        _ => {
            let population = matches!(agg, Agg::StdDevP | Agg::VarP);
            if count < if population { 1 } else { 2 } {
                return Ok(V::Blank);
            }
            let mean = total / nf;
            let ss: f64 = items
                .iter()
                .map(|(x, n)| (x - mean) * (x - mean) * *n as f64)
                .sum();
            let var = ss / if population { nf } else { nf - 1.0 };
            V::Num(if matches!(agg, Agg::StdDev | Agg::StdDevP) {
                var.sqrt()
            } else {
                var
            })
        }
    })
}

/// `SUM`, `AVERAGE`, `MEDIAN`, `STDEV.S` of a Currency column (`held`: the codes met
/// and the visible rows of each): Currency results, exact sums, rounded half away from zero to 4 decimals as the engine
/// does. `VAR.S` is a double and takes the double path.
fn currency_aggregate(
    agg: Agg,
    values: &[CellValue],
    held: impl Iterator<Item = (u32, u64)>,
) -> Result<V, Fail> {
    let mut items: Vec<(i64, u64)> = Vec::new();
    for (code, n) in held {
        match values.get(code as usize) {
            Some(CellValue::Decimal(x)) => items.push((*x, n)),
            Some(CellValue::Null) | None => {}
            Some(other) => match as_num(other).and_then(currency::from_f64) {
                Some(x) => items.push((x, n)),
                None => return overflow(),
            },
        }
    }
    let count: u64 = items.iter().map(|(_, n)| *n).sum();
    if count == 0 {
        return Ok(V::Blank);
    }
    let total: i128 = items
        .iter()
        .map(|(x, n)| i128::from(*x).saturating_mul(i128::from(*n)))
        .fold(0i128, i128::saturating_add);
    let count_i = i128::from(count);
    let r = match agg {
        Agg::Sum => i64::try_from(total).ok(),
        Agg::Avg => currency::div_round(total, count_i),
        Agg::Median => {
            items.sort_by_key(|(x, _)| *x);
            let nth = |k: u64| {
                let mut seen = 0u64;
                for (x, n) in &items {
                    seen = seen.saturating_add(*n);
                    if seen > k {
                        return *x;
                    }
                }
                items.last().map_or(0, |p| p.0)
            };
            if count % 2 == 1 {
                Some(nth(count / 2))
            } else {
                currency::div_round(i128::from(nth(count / 2 - 1)) + i128::from(nth(count / 2)), 2)
            }
        }
        _ => {
            let population = agg == Agg::StdDevP;
            if count < if population { 1 } else { 2 } {
                return Ok(V::Blank);
            }
            let nf = count as f64;
            let mean = currency::to_f64(i64::try_from(total).unwrap_or(0)) / nf;
            let ss: f64 = items
                .iter()
                .map(|(x, n)| {
                    let d = currency::to_f64(*x) - mean;
                    d * d * *n as f64
                })
                .sum();
            currency::from_f64((ss / if population { nf } else { nf - 1.0 }).sqrt())
        }
    };
    r.map_or_else(overflow, |n| Ok(V::Cur(n)))
}

// ---------------------------------------------------------------------------------------------
// report filters and slicers
// ---------------------------------------------------------------------------------------------

fn val_v(v: &Val) -> V {
    match v {
        Val::Null => V::Blank,
        Val::Num(x) => V::Num(*x),
        Val::Whole(n) => V::whole(*n),
        Val::Text(t) => V::Text(t.clone()),
        Val::Bool(b) => V::Bool(*b),
        Val::Date(x) => V::Date(*x),
    }
}

/// How the texts of a filter's operand match the ones the filter lists: as its column stores
/// texts (an imported column against a constant, [`same_value`]), or by `=` for `None` (a
/// measure's value, a DirectQuery column).
pub(super) type Texts = Option<bicraft_vertipaq::system::TextStorage>;

/// What tells most texts apart from the ones a filter lists without their keys: a culture's keys
/// cost more than the rest of a filter over a column of millions of texts.
pub(super) struct Near {
    /// The listed texts' lengths in UTF-16 units: texts stored as one value have the same.
    units: HashSet<usize>,
    /// The listed texts in lower case, when all are printable ASCII ([`printable`]).
    ascii: Option<HashSet<String>>,
}

/// `t` in lower case when it is printable ASCII: two such texts are never stored as one value
/// when they differ by more than case, in any culture.
fn printable(t: &str) -> Option<String> {
    t.bytes()
        .all(|b| matches!(b, b' '..=b'~'))
        .then(|| t.to_ascii_lowercase())
}

fn utf16_units(t: &str) -> usize {
    if t.is_ascii() {
        t.len()
    } else {
        t.encode_utf16().count()
    }
}

impl Near {
    fn to<'v>(listed: impl Iterator<Item = &'v V>) -> Near {
        let texts: Vec<&str> = listed
            .filter_map(|v| match v {
                V::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        Near {
            units: texts.iter().map(|t| utf16_units(t)).collect(),
            ascii: texts.iter().map(|t| printable(t)).collect(),
        }
    }

    /// `v` is a text no listed one is stored as one value with.
    fn refuses(&self, v: &V) -> bool {
        let V::Text(t) = v else {
            return false;
        };
        !self.units.contains(&utf16_units(t))
            || self
                .ascii
                .as_ref()
                .zip(printable(t))
                .is_some_and(|(listed, t)| !listed.contains(&t))
    }
}

/// A filter condition compiled against value positions.
pub(super) enum CCond {
    In {
        at: Vec<usize>,
        set: HashSet<Vec<Option<Key>>>,
        texts: Texts,
        /// Per position, when `texts` says how a column stores them.
        near: Vec<Near>,
    },
    Cmp {
        at: usize,
        op: CmpOp,
        right: V,
        texts: Texts,
        near: Near,
        /// How texts order (`=` does not depend on it).
        lang: TextOrder,
    },
    Text {
        at: usize,
        op: TextOp,
        right: String,
    },
    Not(Box<CCond>),
    And(Box<CCond>, Box<CCond>),
    Or(Box<CCond>, Box<CCond>),
}

impl CCond {
    /// `pos`: the position of an operand's value; `texts`: how its texts match (a tuple with one
    /// operand compared by `=` is compared by `=` whole, as DAX's `IN`); `lang`: how texts order.
    pub(super) fn compile(
        c: &Cond,
        pos: &dyn Fn(&Operand) -> Option<usize>,
        texts: &dyn Fn(&Operand) -> Texts,
        lang: TextOrder,
    ) -> Option<CCond> {
        let both = |a: &Cond, b: &Cond| {
            Some((
                Box::new(Self::compile(a, pos, texts, lang)?),
                Box::new(Self::compile(b, pos, texts, lang)?),
            ))
        };
        Some(match c {
            Cond::In { exprs, rows } => {
                let at = exprs.iter().map(pos).collect::<Option<Vec<_>>>()?;
                let texts = exprs.iter().map(texts).reduce(Option::and).flatten();
                let rows: Vec<Vec<V>> = rows.iter().map(|r| r.iter().map(val_v).collect()).collect();
                let near = match texts {
                    Some(_) => (0..at.len())
                        .map(|i| Near::to(rows.iter().filter_map(|r| r.get(i))))
                        .collect(),
                    None => Vec::new(),
                };
                let set = rows
                    .iter()
                    .map(|r| r.iter().map(|v| text_key(v, &texts)).collect())
                    .collect();
                CCond::In { at, set, texts, near }
            }
            Cond::Cmp { op, left, right } => {
                let right = val_v(right);
                CCond::Cmp {
                    at: pos(left)?,
                    op: *op,
                    near: Near::to(std::iter::once(&right)),
                    right,
                    texts: texts(left),
                    lang,
                }
            }
            Cond::Text { op, left, right } => CCond::Text {
                at: pos(left)?,
                op: *op,
                right: right.to_lowercase(),
            },
            Cond::Not(x) => CCond::Not(Box::new(Self::compile(x, pos, texts, lang)?)),
            Cond::And(a, b) => both(a, b).map(|(a, b)| CCond::And(a, b))?,
            Cond::Or(a, b) => both(a, b).map(|(a, b)| CCond::Or(a, b))?,
        })
    }

    /// Whether the values satisfy the condition (Power BI filter semantics: DAX comparisons,
    /// `= blank` is "is blank", texts matched as [`Texts`] says).
    pub(super) fn holds(&self, vals: &[V]) -> bool {
        let at = |i: &usize| vals.get(*i).unwrap_or(&V::Blank);
        match self {
            CCond::In {
                at: idx,
                set,
                texts,
                near,
            } => {
                if idx.iter().zip(near).any(|(i, near)| near.refuses(at(i))) {
                    return false;
                }
                let key: Vec<Option<Key>> = idx.iter().map(|i| text_key(at(i), texts)).collect();
                set.contains(&key)
            }
            CCond::Cmp {
                at: i,
                op,
                right,
                texts,
                near,
                lang,
            } => {
                let v = at(i);
                if right.is_blank() && *op == CmpOp::Eq {
                    return v.is_blank();
                }
                if let (CmpOp::Eq, V::Text(a), V::Text(b), Some(keys)) = (op, v, right, texts) {
                    return !near.refuses(v) && keys.equivalent(a, b);
                }
                if *op == CmpOp::Eq {
                    return equal_vals(v, right).unwrap_or(false);
                }
                let Ok(o) = compare_vals(*lang, v, right) else {
                    return false;
                };
                match op {
                    CmpOp::Eq => o == Ordering::Equal,
                    CmpOp::Gt => o == Ordering::Greater,
                    CmpOp::Ge => o != Ordering::Less,
                    CmpOp::Lt => o == Ordering::Less,
                    CmpOp::Le => o != Ordering::Greater,
                }
            }
            CCond::Text { at: i, op, right } => {
                let v = at(i);
                if v.is_blank() {
                    return false;
                }
                let t = text_of(v).to_lowercase();
                match op {
                    TextOp::Contains => t.contains(right.as_str()),
                    TextOp::StartsWith => t.starts_with(right.as_str()),
                    TextOp::EndsWith => t.ends_with(right.as_str()),
                }
            }
            CCond::Not(x) => !x.holds(vals),
            CCond::And(a, b) => a.holds(vals) && b.holds(vals),
            CCond::Or(a, b) => a.holds(vals) || b.holds(vals),
        }
    }
}

/// The key a filter's list finds a value by.
fn text_key(v: &V, texts: &Texts) -> Option<Key> {
    match texts {
        Some(keys) => v.stored_key(keys),
        None => v.equal_key(),
    }
}

/// How the texts of the model column `c` of table `t` match a filter's ([`Texts`]).
pub(super) fn column_texts(model: &SemanticModel, t: &str) -> Texts {
    let direct = model
        .tables
        .iter()
        .find(|x| x.name.eq_ignore_ascii_case(t))
        .is_some_and(|x| crate::storage_mode::is_direct_query(model, x));
    (!direct).then(|| crate::datasrc::relationship_keys(model))
}

/// A row value as a condition operand.
pub(super) fn out_v(o: &Out) -> V {
    match o {
        Out::Blank => V::Blank,
        Out::Num(x) => V::Num(*x),
        Out::Cell(c) => V::of_cell(c),
    }
}

impl Engine<'_, '_> {
    /// The candidate rows of a visual or `SUMMARIZECOLUMNS` (codes of `groups`): the existing
    /// combinations of each table's group columns among the rows visible in `fc` (plus the
    /// table's blank row when visible), crossed between tables. With [`Narrowed::Own`], a table's
    /// rows are narrowed only by the filters on its own columns, as the engine builds the
    /// candidates of `SUMMARIZECOLUMNS` (Desktop 2.160: a filter on `Region` does not narrow
    /// `Sales[Product]`). So are, with [`Narrowed::OwnWithPartner`], those of a table joined
    /// one-to-one to another: a filter on the other does not keep its blank row for the rows it
    /// leaves without a partner, whose values show there all the same (the measured rule of
    /// [`Engine::propagate_codes`]).
    fn combos(&mut self, fc: &FCtx, groups: &[ColId], narrowed: Narrowed) -> Result<Combos, Fail> {
        let mut by_table: Vec<(TabId, Vec<usize>)> = Vec::new();
        for (gi, c) in groups.iter().enumerate() {
            let t = self.col_table(*c)?;
            match by_table.iter_mut().find(|(x, _)| *x == t) {
                Some((_, v)) => v.push(gi),
                None => by_table.push((t, vec![gi])),
            }
        }
        let mut candidates = Combos::new(groups.len());
        candidates.push(&[]);
        for (t, gis) in &by_table {
            let cols: Vec<ColId> = gis.iter().filter_map(|g| groups.get(*g).copied()).collect();
            let partner = |r: &Rel| r.active && r.from_one && r.to_one && (r.from_t == *t || r.to_t == *t);
            let own = match narrowed {
                Narrowed::All => false,
                Narrowed::Own => true,
                Narrowed::OwnWithPartner => self.rels.iter().any(partner),
            };
            let own = own.then(|| fc.on_table(*t));
            let fc = own.as_ref().unwrap_or(fc);
            let tuples = match self.store.is_some() {
                true => self.combos_storage(fc, *t, &cols)?,
                false => None,
            };
            let tuples = match tuples {
                Some(t) => t,
                None => {
                    // past this many tuples the candidates are refused below: no need for the rest
                    let cap = match candidates.len() {
                        0 => usize::MAX,
                        c => self.max_candidates / c,
                    };
                    self.combos_table(fc, *t, &cols, cap)?
                }
            };
            let total = candidates.len().saturating_mul(tuples.len());
            if total > self.max_candidates {
                return unsupported(format!("more than {} {CANDIDATES_CAP}", self.max_candidates));
            }
            // one table holding every grouping column, in order: its tuples are the candidates
            if by_table.len() == 1 && gis.iter().enumerate().all(|(i, g)| i == *g) {
                return Ok(tuples);
            }
            let charge = self.charge_bytes(
                &|| format!("the {total} combinations of {} grouping columns", groups.len()),
                Combos::bytes_for(groups.len(), total),
            )?;
            let mut next = Combos::with_capacity(groups.len(), total).charged(charge);
            let mut c: Vec<u32> = Vec::with_capacity(groups.len());
            for cand in candidates.iter() {
                for tup in tuples.iter() {
                    c.clear();
                    c.extend_from_slice(cand);
                    for (gi, code) in gis.iter().zip(tup) {
                        if let Some(slot) = c.get_mut(*gi) {
                            *slot = *code;
                        }
                    }
                    next.push(&c);
                }
            }
            candidates = next;
        }
        Ok(candidates)
    }

    /// `list` run while the combinations of a grouping are listed; `valued`: for values, which the facts
    /// matching no row of a table whose blank row View as hides still have, under blank (Desktop 2.160,
    /// [`TabInfo::hidden_blank`]).
    fn listing<T>(
        &mut self,
        valued: bool,
        list: impl FnOnce(&mut Self) -> Result<T, Fail>,
    ) -> Result<T, Fail> {
        let shown = self.show_hidden_blank;
        self.show_hidden_blank = shown || valued;
        let r = list(self);
        self.show_hidden_blank = shown;
        r
    }

    /// The existing combinations of `cols` (columns of `t`) among its rows visible in `fc`, in
    /// the order of their first row, then the blank row's when it is visible; only the first
    /// `cap + 1` when there are more than `cap` (the caller refuses them, G142).
    fn combos_table(&mut self, fc: &FCtx, t: TabId, cols: &[ColId], cap: usize) -> Result<Combos, Fail> {
        let t = &t;
        {
            let datas = cols.iter().map(|c| self.col(*c)).collect::<Result<Vec<_>, _>>()?;
            let n = self.rows(*t)?;
            let mask = self.mask(fc, *t)?;
            self.tick(n)?;
            let mut seen: HashSet<Vec<u32>> = HashSet::new();
            let mut tuples = Combos::new(cols.len());
            // reserved by blocks before they are built: the combination and its entry in `seen`
            let per = Combos::bytes_for(cols.len(), 1).saturating_add(64);
            let mut charges: Vec<mem::Charge> = Vec::new();
            for row in 0..n {
                if !visible(mask.as_ref(), row) {
                    continue;
                }
                let k: Vec<u32> = datas.iter().map(|d| d.codes.get(row).unwrap_or(0)).collect();
                if !seen.contains(&k) {
                    if tuples.len().is_multiple_of(65_536) && self.mem.on() {
                        let at = tuples.len();
                        charges.push(self.charge_bytes(
                            &|| format!("the combinations of {} grouping columns (over {at})", cols.len()),
                            per.saturating_mul(65_536),
                        )?);
                    }
                    tuples.push(&k);
                    seen.insert(k);
                    if tuples.len() > cap {
                        return Ok(tuples);
                    }
                }
            }
            let zero = vec![0u32; cols.len()];
            if visible(mask.as_ref(), n) && self.has_blank_row(*t)? && !seen.contains(&zero) {
                tuples.push(&zero);
            }
            drop(seen);
            drop(charges);
            let bytes = tuples.bytes();
            let c = self.charge_bytes(
                &|| format!("the combinations of {} grouping columns", cols.len()),
                bytes,
            )?;
            Ok(tuples.charged(c))
        }
    }

    /// The outer filters on `cols` (all of them for `None`), projected on those columns.
    fn outer_on(&mut self, cols: Option<&HashSet<ColId>>) -> Result<Vec<Filter>, Fail> {
        let outer: Vec<Filter> = self.outer.filters.clone();
        let Some(set) = cols else {
            return Ok(outer);
        };
        let mut out = Vec::new();
        for f in &outer {
            let hit = f.cols.iter().filter(|c| set.contains(c)).count();
            if hit == f.cols.len() {
                out.push(f.clone());
            } else if hit > 0 {
                let others: HashSet<ColId> = f.cols.iter().filter(|c| !set.contains(c)).copied().collect();
                if let Some(p) = self.project(f, &others)? {
                    out.push(p);
                }
            }
        }
        Ok(out)
    }

    /// The filter-context filters of a condition over columns (`Err`: why it is not applied):
    /// one filter on their table, or [`Self::cross_filters`] when they come from several.
    fn cond_filter(&mut self, c: &Cond) -> Result<Result<Vec<Filter>, String>, Fail> {
        let ops = c.operands();
        let mut cols: Vec<ColId> = Vec::new();
        for o in &ops {
            let Operand::Col { table, column } = o else {
                return Ok(Err("a condition mixing columns and measures".into()));
            };
            let Some(id) = self.col_id(table, column) else {
                return Ok(Err(format!("a filter on unknown column '{table}'[{column}]")));
            };
            cols.push(id);
        }
        let Some(first) = cols.first().copied() else {
            return Ok(Err("a condition without a column".into()));
        };
        let t = self.col_table(first)?;
        let model = self.model;
        let texts = |o: &Operand| match o {
            Operand::Col { table, .. } => column_texts(model, table),
            _ => None,
        };
        let Some(cc) = CCond::compile(c, &|o| ops.iter().position(|x| *x == o), &texts, self.lang) else {
            return internal();
        };
        for x in &cols {
            if self.col_table(*x)? != t {
                return self.cross_filters(&cc, &cols);
            }
        }
        if cols.len() == 1 {
            let d = self.col(first)?;
            self.tick(d.values.len())?;
            let allowed: Vec<bool> = d
                .values
                .iter()
                .map(|x| cc.holds(std::slice::from_ref(&V::of_cell(x))))
                .collect();
            return Ok(Ok(vec![Filter {
                table: t,
                cols: Arc::new(cols),
                kind: FKind::Codes(Arc::new(allowed)),
            }]));
        }
        let datas = cols.iter().map(|x| self.col(*x)).collect::<Result<Vec<_>, _>>()?;
        let n = self.rows(t)?;
        self.tick(n.saturating_mul(cols.len()))?;
        let mut m: Vec<bool> = (0..n)
            .map(|row| {
                let vals: Vec<V> = datas
                    .iter()
                    .map(|d| {
                        d.codes
                            .get(row)
                            .and_then(|code| d.values.get(code as usize))
                            .map_or(V::Blank, V::of_cell)
                    })
                    .collect();
                cc.holds(&vals)
            })
            .collect();
        m.push(cc.holds(&vec![V::Blank; cols.len()]));
        Ok(Ok(vec![Filter {
            table: t,
            cols: Arc::new(cols),
            kind: FKind::Rows(Arc::new(m)),
        }]))
    }

    /// A condition over columns of several tables (a data-point selection's whole tuples,
    /// docs/view-snapshot.md "Interactions"): applied on each table whose active many-to-one
    /// relationships reach every one of those tables (its expanded table holds all the columns,
    /// where DAX applies a filter table over columns of several tables), its rows kept when
    /// their related values meet the condition. A table that reaches another such table is left
    /// out: the filter flows to it from that one. When no table reaches them all, each table is
    /// filtered by the part over the columns it reaches ([`Self::projection_filters`]).
    fn cross_filters(&mut self, cc: &CCond, cols: &[ColId]) -> Result<Result<Vec<Filter>, String>, Fail> {
        let mut need: Vec<TabId> = Vec::new();
        for c in cols {
            let t = self.col_table(*c)?;
            if !need.contains(&t) {
                need.push(t);
            }
        }
        let reaches = |e: &Self, from: TabId, to: &[TabId]| {
            let ex = e.expanded(from);
            to.iter().all(|t| ex.iter().any(|(x, _)| x == t))
        };
        let homes: Vec<TabId> = (0..self.tabs.len())
            .filter(|t| reaches(self, *t, &need))
            .collect();
        let homes: Vec<TabId> = homes
            .iter()
            .copied()
            .filter(|h| !homes.iter().any(|o| o != h && reaches(self, *h, &[*o])))
            .collect();
        if homes.is_empty() {
            return self.projection_filters(cc, cols, &need);
        }
        let mut out = Vec::new();
        for h in homes {
            let n = self.rows(h)?;
            self.tick(n.saturating_mul(cols.len()))?;
            let mut values: Vec<Vec<V>> = Vec::with_capacity(cols.len());
            for c in cols {
                values.push(self.values_from(h, *c, n)?);
            }
            let mut m: Vec<bool> = (0..n)
                .map(|row| {
                    let vals: Vec<V> = values
                        .iter()
                        .map(|v| v.get(row).cloned().unwrap_or(V::Blank))
                        .collect();
                    cc.holds(&vals)
                })
                .collect();
            m.push(cc.holds(&vec![V::Blank; cols.len()]));
            out.push(Filter {
                table: h,
                cols: Arc::new(self.table_cols(h)),
                kind: FKind::Rows(Arc::new(m)),
            });
        }
        Ok(Ok(out))
    }

    /// The value of column `c` on the row related (many-to-one) to each of the `n` rows of
    /// `home` (blank where no row is related): [`Self::related_value`] for a whole table, each
    /// relationship's key map followed once.
    fn values_from(&mut self, home: TabId, c: ColId, n: usize) -> Result<Vec<V>, Fail> {
        let target = self.col_table(c)?;
        let path = self.expanded(home);
        let Some(hops) = hops_to(&path, target) else {
            return Ok(vec![V::Blank; n]);
        };
        let cur = self.rows_via(&hops, n)?;
        let d = self.col(c)?;
        Ok(cur
            .iter()
            .map(|rw| {
                rw.and_then(|rw| d.codes.get(rw as usize))
                    .and_then(|code| d.values.get(code as usize))
                    .map_or(V::Blank, V::of_cell)
            })
            .collect())
    }

    /// The row reached from each of the `n` rows of a table through the relationships `hops`
    /// (many-to-one, in order): `None` where some step finds no row.
    fn rows_via(&mut self, hops: &[usize], n: usize) -> Result<Vec<Option<u32>>, Fail> {
        let mut cur: Vec<Option<u32>> = (0..n).map(|r| u32::try_from(r).ok()).collect();
        for &r in hops {
            let Some(rel) = self.rels.get(r) else {
                return internal();
            };
            let (fc, tc) = (rel.from, rel.to);
            let fd = self.col(fc)?;
            let map = self.rel_map(r, true)?;
            let td = self.col(tc)?;
            // the first row holding each key code
            let first: Arc<Vec<u32>> = match td.rows_of_codes() {
                Some(f) => f,
                None => {
                    let mut f = vec![NONE; td.values.len()];
                    for (row, code) in td.codes.iter().enumerate() {
                        if let (Some(s), Ok(row)) = (f.get_mut(*code as usize), u32::try_from(row))
                            && *s == NONE
                        {
                            *s = row;
                        }
                    }
                    Arc::new(f)
                }
            };
            self.tick(n.saturating_add(td.codes.len()))?;
            for x in &mut cur {
                *x = x.and_then(|rw| {
                    let code = fd.codes.get(rw as usize)?;
                    let t = map.get(code as usize).copied().filter(|m| *m != NONE)?;
                    first.get(t as usize).copied().filter(|r| *r != NONE)
                });
            }
        }
        Ok(cur)
    }

    /// The value of a measure or aggregation operand in `fc`.
    fn operand_value(&mut self, o: &Operand, fc: &FCtx) -> Result<Result<V, String>, Fail> {
        match o {
            Operand::Measure { table, name } => {
                let Some(def) = self
                    .measure_def(Some(table), name)
                    .or_else(|| self.measure_def(None, name))
                else {
                    return Ok(Err(format!("a filter on unknown measure [{name}]")));
                };
                let env = Env::new();
                let scope = Scope {
                    fc,
                    rc: &[],
                    env: &env,
                    depth: 0,
                    mdepth: 0,
                };
                self.eval_measure(&def, &scope).map(Ok)
            }
            Operand::Agg {
                table,
                column,
                function,
            } => {
                let (Some(agg), Some(c)) = (agg_of_pbir(function), self.col_id(table, column)) else {
                    return Ok(Err(format!("a filter on {function}('{table}'[{column}])")));
                };
                self.aggregate(agg, c, fc).map(Ok)
            }
            Operand::Col { .. } => Ok(Err("a top N filter ordered by a column".into())),
        }
    }

    /// The codes filter of a top N filter, evaluated in `fc` (ties at the N-th value are kept,
    /// as `TOPN` does; blank values are never kept).
    fn top_n(&mut self, t: &TopN, fc: &FCtx) -> Result<Result<Filter, String>, Fail> {
        let Some(c) = self.col_id(&t.table, &t.column) else {
            return Ok(Err(format!(
                "a top N filter on unknown column '{}'[{}]",
                t.table, t.column
            )));
        };
        let codes = self.values_codes(fc, c, true)?;
        if codes.len() > MAX_CANDIDATES {
            return Ok(Err(format!(
                "a top N filter over more than {MAX_CANDIDATES} values"
            )));
        }
        let mut scored: Vec<(u32, V)> = Vec::with_capacity(codes.len());
        for code in codes {
            let mut sub = fc.child();
            sub.filters.push(self.codes_filter(c, &[code])?);
            match self.operand_value(&t.by, &sub)? {
                Ok(v) if !v.is_blank() => scored.push((code, v)),
                Ok(_) => {}
                Err(e) => return Ok(Err(e)),
            }
        }
        let lang = self.lang;
        let cmp = |a: &V, b: &V| tables::sort_cmp(lang, a, b);
        scored.sort_by(|a, b| if t.desc { cmp(&b.1, &a.1) } else { cmp(&a.1, &b.1) });
        let keep: Vec<u32> = if t.n == 0 {
            Vec::new()
        } else {
            match scored.get(t.n.saturating_sub(1)) {
                None => scored.iter().map(|(code, _)| *code).collect(),
                Some((_, nth)) => {
                    let nth = nth.clone();
                    scored
                        .iter()
                        .filter(|(_, v)| {
                            let o = cmp(v, &nth);
                            if t.desc {
                                o != Ordering::Less
                            } else {
                                o != Ordering::Greater
                            }
                        })
                        .map(|(code, _)| *code)
                        .collect()
                }
            }
        };
        Ok(Ok(self.codes_filter(c, &keep)?))
    }

    /// The filter context of a visual's outer filters (column conditions, then top N filters
    /// evaluated in them). Filters that cannot be applied are named in `ignored`.
    fn outer_ctx(&mut self, items: &[Item], ignored: &mut Vec<String>) -> Result<FCtx, Fail> {
        let mut fc = FCtx::default();
        for it in items {
            if let Item::Cond(c) = it {
                match self.cond_filter(c)? {
                    Ok(f) => fc.filters.extend(f),
                    Err(e) => ignored.push(e),
                }
            }
        }
        let mut tops = Vec::new();
        for it in items {
            if let Item::TopN(t) = it {
                match self.top_n(t, &fc)? {
                    Ok(f) => tops.push(f),
                    Err(e) => ignored.push(e),
                }
            }
        }
        // scoring the top N memoized visible rows without them: the context changes here
        if !tops.is_empty() {
            fc.memo.get_mut().clear();
        }
        fc.filters.extend(tops);
        self.outer = fc.child();
        Ok(fc)
    }
}

/// Visible rows of tables (by lower-cased name) under a visual's outer filters; `None`: nothing
/// filters the table.
pub(super) type Masks = HashMap<String, Option<Arc<Vec<bool>>>>;

/// The visible rows of `tables` under the outer filters `items`, for the fast path, and the
/// filters not applied.
pub(super) fn masks(
    ctx: &mut Ctx<'_>,
    items: &[Item],
    tables: &[String],
) -> Result<(Masks, Vec<String>), Fail> {
    let mut eng = Engine::new(ctx);
    let mut ignored = Vec::new();
    let fc = eng.outer_ctx(items, &mut ignored)?;
    let mut out = Masks::new();
    for t in tables {
        let Some(ti) = eng.table_id(t) else {
            continue;
        };
        out.insert(t.to_lowercase(), eng.mask(&fc, ti)?);
    }
    Ok((out, ignored))
}

// ---------------------------------------------------------------------------------------------
// visuals
// ---------------------------------------------------------------------------------------------

/// A value field of a visual.
enum Field {
    Group(usize),
    Measure(Rc<MeasureDef>),
    Agg(Agg, ColId),
}

impl Field {
    /// What a value field is computed from.
    fn item(&self) -> Option<CellItem<'_>> {
        match self {
            Field::Group(_) => None,
            Field::Measure(def) => Some(CellItem::Measure(def)),
            Field::Agg(agg, c) => Some(CellItem::Agg(*agg, *c)),
        }
    }
}

/// A visual's fields as the general evaluator reads them ([`visual_fields`]): each field (its
/// grouping columns in [`Engine::group_cols`]), the visible fields' `data.columns`, and the
/// model (table, column) of each grouping field.
type Fields = (Vec<Field>, Vec<Value>, Vec<Option<(String, String)>>);

/// Evaluates a visual like `SUMMARIZECOLUMNS(group columns, outer filters, values…)`, plus the
/// query's hidden fields. `wide`: up to [`MAX_COLUMN_CANDIDATES`] combinations, their values
/// computed over all of them at once ([`column_rows`]) or refused as past the cap.
pub(super) fn evaluate(ctx: &mut Ctx<'_>, v: &Visual, q: &Query<'_>, wide: bool) -> Result<Grid, Fail> {
    let mut eng = Engine::new(ctx);
    let (fields, columns_json, group_names) = visual_fields(&mut eng, v, q)?;
    let shown = v.fields.len();
    let mut ignored = Vec::new();
    let base = eng.outer_ctx(q.filters, &mut ignored)?;

    // candidate rows: existing combinations per table among the rows the outer filters leave,
    // crossed between tables
    let groups = eng.group_cols.clone();
    let cap = eng.max_candidates;
    if wide {
        eng.max_candidates = max_column_candidates();
    }
    // (without a value, no candidate is dropped after)
    let valued = fields.iter().take(shown).any(|f| !matches!(f, Field::Group(_)));
    let narrowed = match valued {
        true => Narrowed::OwnWithPartner,
        false => Narrowed::All,
    };
    let candidates = eng.listing(valued, |eng| eng.combos(&base, &groups, narrowed))?;
    let values = fields.iter().filter_map(Field::item);
    eng.read_dates_first(values, &base, &groups, &candidates)?;
    let is_group: Vec<bool> = fields.iter().map(|f| matches!(f, Field::Group(_))).collect();
    let order = (v, is_group.as_slice(), group_names.as_slice());
    let mut total = super::Total::All;
    let table = match column_rows(&mut eng, &fields, shown, &base, &groups, &candidates, order)? {
        Some((rows, all)) => {
            total = all;
            rows
        }
        None if wide => return unsupported(format!("more than {cap} {CANDIDATES_CAP}")),
        None => {
            let mut rows: Vec<Vec<Out>> = Vec::new();
            for cand in candidates.iter() {
                rows.extend(candidate_row(
                    &mut eng, &fields, shown, &base, &groups, cand, false,
                )?);
            }
            rows
        }
    };
    Ok(Grid {
        columns: columns_json,
        is_group,
        groups: group_names,
        rows: table,
        ignored,
        total,
        reduced: None,
    })
}

/// The row of candidate `cand` (a code per grouping column of `groups`): each of
/// `fields` evaluated in the outer context `base` narrowed to the candidate's codes; `None` when
/// every visible value is blank (the visual drops that row). `held`: some row of the grouping
/// columns' one table holds the candidate under `base` (an export's group,
/// `preview_eval_first.rs`), so their distinct values in its context are its codes.
fn candidate_row(
    eng: &mut Engine<'_, '_>,
    fields: &[Field],
    shown: usize,
    base: &FCtx,
    groups: &[ColId],
    cand: &[u32],
    held: bool,
) -> Result<Option<Vec<Out>>, Fail> {
    let env = Env::new();
    let mut fc = base.child();
    for (c, code) in groups.iter().zip(cand) {
        fc.filters.push(eng.codes_filter(*c, &[*code])?);
    }
    if held {
        let known: Vec<(ColId, u32)> = groups.iter().copied().zip(cand.iter().copied()).collect();
        eng.seed_values(&fc, &known)?;
    }
    let scope = Scope {
        fc: &fc,
        rc: &[],
        env: &env,
        depth: 0,
        mdepth: 0,
    };
    row_of(eng, fields, shown, groups, cand, |eng, _, f| match f {
        Field::Group(_) => internal(),
        Field::Measure(def) => eng.eval_measure(def, &scope),
        Field::Agg(agg, c) => eng.aggregate(*agg, *c, &fc),
    })
}

/// The row of candidate `cand`, `value` giving each value field (by its place); `None` when every
/// visible value is blank.
fn row_of(
    eng: &mut Engine<'_, '_>,
    fields: &[Field],
    shown: usize,
    groups: &[ColId],
    cand: &[u32],
    mut value: impl FnMut(&mut Engine<'_, '_>, usize, &Field) -> Result<V, Fail>,
) -> Result<Option<Vec<Out>>, Fail> {
    let has_values = fields.iter().take(shown).any(|f| !matches!(f, Field::Group(_)));
    let mut row = Vec::with_capacity(fields.len());
    let mut any_value = false;
    for (i, f) in fields.iter().enumerate() {
        let cell = match f {
            Field::Group(gi) => {
                let c = groups.get(*gi).copied().unwrap_or(0);
                let code = cand.get(*gi).copied().unwrap_or(0);
                eng.value_of_code(c, code)?.out()
            }
            _ => value(eng, i, f)?.out(),
        };
        if i < shown && !matches!(f, Field::Group(_)) {
            any_value |= cell != Out::Blank;
        }
        row.push(cell);
    }
    if has_values && !any_value && !groups.is_empty() {
        return Ok(None);
    }
    Ok(Some(row))
}

/// The rows of `candidates`, as [`candidate_row`] gives them, each value field computed for all of
/// them at once ([`Engine::cell_form`]), with how many there are; `None` when one cannot be, or no
/// field is a value. A whole result asked for as columns (`preview_columns.rs`) is kept so when it
/// can be, `order` saying how its rows sort: no rows are given then.
fn column_rows(
    eng: &mut Engine<'_, '_>,
    fields: &[Field],
    shown: usize,
    base: &FCtx,
    groups: &[ColId],
    candidates: &Combos,
    order: Ordered<'_>,
) -> Result<Option<Counted>, Fail> {
    let env = Env::new();
    let scope = Scope {
        fc: base,
        rc: &[],
        env: &env,
        depth: 0,
        mdepth: 0,
    };
    let items: Vec<Option<CellItem<'_>>> = fields.iter().map(Field::item).collect();
    if items.iter().all(Option::is_none) || !eng.cells_apply(&scope, groups, candidates) {
        return Ok(None);
    }
    // the sums of several columns in one pass
    let mut sums = Vec::new();
    for item in items.iter().flatten() {
        eng.cell_sums(*item, &env, &mut sums, 0);
    }
    eng.prefetch_sums(&sums, base, groups)?;
    let mut columns: Vec<Option<(Vec<V>, mem::Charge)>> = Vec::with_capacity(fields.len());
    for item in items {
        columns.push(match item {
            None => None,
            Some(item) => match eng.cell_form(item, &scope, base, groups, candidates)? {
                Some(c) => Some(c),
                None => return Ok(None),
            },
        });
    }
    if matches!(eng.ctx.st.as_columns, AsColumns::Wanted)
        && let Some((made, n)) = kept_as_columns(eng, fields, groups, candidates, &columns, order)?
    {
        eng.ctx.st.as_columns = AsColumns::Made(made);
        return Ok(Some((Vec::new(), super::Total::Counted(n))));
    }
    let mut rows = Vec::new();
    let mut charges = Vec::new();
    for (i, cand) in candidates.iter().enumerate() {
        if i % 4096 == 0 {
            eng.tick(0)?;
            let block = candidates.len().saturating_sub(i).min(4096);
            match eng.charge_bytes(
                &|| format!("the rows of a visual (over {i} of {})", candidates.len()),
                block.saturating_mul(mem::row_bytes(fields.len())),
            ) {
                Ok(c) => charges.push(c),
                Err(_) => return Ok(None),
            }
        }
        let row = row_of(eng, fields, shown, groups, cand, |_, f, _| {
            match columns.get_mut(f).and_then(|c| c.as_mut()?.0.get_mut(i)) {
                Some(v) => Ok(std::mem::replace(v, V::Blank)),
                None => internal(),
            }
        })?;
        rows.extend(row);
    }
    Ok(Some((rows, super::Total::All)))
}

/// A visual's rows, and how many it has.
type Counted = (Vec<Vec<Out>>, super::Total);

/// The rows of [`column_rows`] kept as columns, and how many there are; `None` for a value that is
/// not a number or an order they do not make.
fn kept_as_columns(
    eng: &mut Engine<'_, '_>,
    fields: &[Field],
    groups: &[ColId],
    candidates: &Combos,
    columns: &[Option<(Vec<V>, mem::Charge)>],
    order: Ordered<'_>,
) -> Result<Option<(ColumnRows, usize)>, Fail> {
    let cap = eng.ctx.limits.rows_per_visual;
    let mut cells = Vec::with_capacity(fields.len());
    for (f, column) in fields.iter().zip(columns) {
        cells.push(match (f, column) {
            (Field::Group(g), _) => match groups.get(*g) {
                Some(c) => Cells::Group(*g, eng.col(*c)?),
                None => return internal(),
            },
            (_, Some((values, _))) => {
                let mut kept = Numbers::with_capacity(values.len());
                for x in values {
                    kept.push(match x {
                        V::Blank => None,
                        V::Num(x) => Some(*x),
                        V::Cur(n) => Some(currency::to_f64(*n)),
                        V::Whole(n) => {
                            kept.push_whole(*n);
                            continue;
                        }
                        _ => return Ok(None),
                    });
                }
                Cells::Numbers(kept)
            }
            _ => return internal(),
        });
    }
    let Some(by) = sort_by(eng.ctx, order, &cells) else {
        return Ok(None);
    };
    eng.tick(candidates.len())?;
    let shown = |c: &CellValue| super::out_json(&V::of_cell(c).out());
    Ok(ColumnRows::sorted(
        cells,
        candidates.codes.clone(),
        candidates.width,
        &by,
        cap,
        shown,
    ))
}

/// The fields of visual `v` and the query's hidden ones, read for the general evaluator.
fn visual_fields(eng: &mut Engine<'_, '_>, v: &Visual, q: &Query<'_>) -> Result<Fields, Fail> {
    let model = eng.model;
    let mut fields: Vec<Field> = Vec::new();
    let mut columns_json = Vec::new();
    let mut group_names: Vec<Option<(String, String)>> = Vec::new();
    let shown = v.fields.len();
    let all = v
        .fields
        .iter()
        .map(|b| (b.role.as_str(), &b.field))
        .chain(q.extra.iter().map(|f| ("", f)));
    for (i, (role, field)) in all.enumerate() {
        let display = v.fields.get(i).and_then(|b| b.display_name.clone());
        let mut group_name = None;
        let (field, kind, name, data_type) = match field {
            FieldRef::Column { table, column } => {
                let Some(c) = eng.col_id(table, column) else {
                    return unsupported(format!("unknown column '{table}'[{column}]"));
                };
                let gi = match eng.group_cols.iter().position(|x| *x == c) {
                    Some(gi) => gi,
                    None => {
                        eng.group_cols.push(c);
                        eng.group_cols.len().saturating_sub(1)
                    }
                };
                let (t, cn) = eng
                    .cols
                    .get(c)
                    .map(|i| {
                        (
                            eng.tabs.get(i.table).map(|t| t.name.clone()).unwrap_or_default(),
                            i.name.clone(),
                        )
                    })
                    .unwrap_or_default();
                let dt = data_type_name(model, &t, &cn);
                group_name = Some((t, cn.clone()));
                (Field::Group(gi), "column", cn, dt)
            }
            FieldRef::Measure { table, measure } => {
                let Some(def) = eng
                    .measure_def(Some(table), measure)
                    .or_else(|| eng.measure_def(None, measure))
                else {
                    return unsupported(format!("unknown measure [{measure}]"));
                };
                (
                    Field::Measure(def),
                    "measure",
                    measure.clone(),
                    "double".to_string(),
                )
            }
            FieldRef::Aggregation {
                table,
                column,
                function,
            } => {
                let Some(agg) = agg_of_pbir(function) else {
                    return unsupported(format!("aggregation `{function}`"));
                };
                let Some(c) = eng.col_id(table, column) else {
                    return unsupported(format!("unknown column '{table}'[{column}]"));
                };
                let cn = eng.cols.get(c).map(|i| i.name.clone()).unwrap_or_default();
                let dt = match agg {
                    Agg::Min | Agg::Max => data_type_name(model, table, &cn),
                    Agg::Count | Agg::Distinct => "int64".to_string(),
                    _ => "double".to_string(),
                };
                let label = format!("{} of {cn}", agg_label(function));
                (Field::Agg(agg, c), "aggregation", label, dt)
            }
            FieldRef::Other { .. } => {
                return unsupported(format!(
                    "field {} of role {} (hierarchy or expression)",
                    i.saturating_add(1),
                    role
                ));
            }
        };
        if i < shown {
            columns_json.push(json!({
                "name": display.unwrap_or(name),
                "role": role,
                "kind": kind,
                "data_type": data_type,
            }));
        }
        group_names.push(group_name);
        fields.push(field);
    }
    Ok((fields, columns_json, group_names))
}

/// The grand-total row of a table visual: each visible value field evaluated in the visual's
/// outer filter context (`filters`) without its grouping columns, as Desktop's total row is
/// (`ALLSELECTED` sees the outer filters, `ISINSCOPE` is false); blank under grouping columns.
pub(super) fn totals(ctx: &mut Ctx<'_>, v: &Visual, filters: &[Item]) -> Result<Vec<Out>, Fail> {
    let fields: Vec<FieldRef> = v.fields.iter().map(|b| b.field.clone()).collect();
    values_in(ctx, &fields, filters)
}

/// Whether the values of each of `fields` are whole numbers, by its type; `None`: not known.
pub(super) fn whole_fields(ctx: &mut Ctx<'_>, fields: &[FieldRef]) -> Vec<Option<bool>> {
    let mut eng = Engine::new(ctx);
    let whole = |t: DataType| matches!(t, DataType::Int64 | DataType::Boolean);
    let of = |eng: &mut Engine<'_, '_>, table: &str, column: &str| {
        let c = eng.col_id(table, column)?;
        eng.col_type(c).map(whole)
    };
    fields
        .iter()
        .map(|f| match f {
            FieldRef::Column { table, column } => of(&mut eng, table, column),
            FieldRef::Aggregation {
                table,
                column,
                function,
            } => match agg_of_pbir(function)? {
                Agg::Sum | Agg::Min | Agg::Max => of(&mut eng, table, column),
                Agg::CountRows | Agg::Count | Agg::CountBlank | Agg::Distinct | Agg::DistinctNoBlank => {
                    Some(true)
                }
                _ => Some(false),
            },
            FieldRef::Measure { table, measure } => {
                let def = eng
                    .measure_def(Some(table), measure)
                    .or_else(|| eng.measure_def(None, measure))?;
                eng.static_type(def.expr.as_ref()?, 0).map(whole)
            }
            FieldRef::Other { .. } => None,
        })
        .collect()
}

/// Each of `fields` evaluated in the visual's outer filter context (`filters`) without
/// grouping (a column is blank): the grand totals, and the values a whole-visual conditional
/// format (a title, a background) reads.
pub(super) fn values_in(ctx: &mut Ctx<'_>, fields: &[FieldRef], filters: &[Item]) -> Result<Vec<Out>, Fail> {
    let mut eng = Engine::new(ctx);
    let mut ignored = Vec::new();
    let base = eng.outer_ctx(filters, &mut ignored)?;
    let env = Env::new();
    let scope = Scope {
        fc: &base,
        rc: &[],
        env: &env,
        depth: 0,
        mdepth: 0,
    };
    let mut out = Vec::with_capacity(fields.len());
    for field in fields {
        let cell = match field {
            FieldRef::Column { .. } => Out::Blank,
            FieldRef::Measure { table, measure } => {
                let Some(def) = eng
                    .measure_def(Some(table), measure)
                    .or_else(|| eng.measure_def(None, measure))
                else {
                    return unsupported(format!("unknown measure [{measure}]"));
                };
                eng.eval_measure(&def, &scope)?.out()
            }
            FieldRef::Aggregation {
                table,
                column,
                function,
            } => {
                let (Some(agg), Some(c)) = (agg_of_pbir(function), eng.col_id(table, column)) else {
                    return unsupported(format!("aggregation `{function}` of '{table}'[{column}]"));
                };
                eng.aggregate(agg, c, &base)?.out()
            }
            FieldRef::Other { .. } => return unsupported("a hierarchy or expression field"),
        };
        out.push(cell);
    }
    Ok(out)
}

#[path = "preview_eval_first.rs"]
pub(super) mod first;

#[path = "preview_eval_formats.rs"]
pub(super) mod formats;

#[path = "preview_eval_struct.rs"]
pub(crate) mod structural;

#[path = "preview_eval_rls.rs"]
pub(super) mod rls;

#[path = "preview_eval_rows.rs"]
pub(super) mod rows_calc;

#[path = "preview_eval_tables.rs"]
mod tables;

#[path = "preview_eval_levels.rs"]
mod levels;

#[path = "preview_eval_info.rs"]
mod info;

#[path = "preview_eval_mem.rs"]
mod mem;
#[path = "preview_eval_topn.rs"]
mod topn;

#[path = "dax_query.rs"]
pub(crate) mod query;

#[path = "preview_eval_query_tables.rs"]
mod query_tables;

#[path = "preview_eval_nameof.rs"]
mod nameof;

#[path = "preview_eval_text.rs"]
mod text;

#[path = "preview_eval_math.rs"]
mod math;

#[path = "preview_eval_calc.rs"]
mod calc;

#[path = "preview_eval_more.rs"]
mod more;

#[path = "preview_eval_window.rs"]
mod window;

#[path = "preview_eval_pick.rs"]
mod pick;

#[path = "preview_eval_calendar.rs"]
mod calendar_ti;

#[path = "preview_eval_storage.rs"]
pub(super) mod storage;

#[path = "preview_eval_trace.rs"]
pub(super) mod trace;

#[path = "preview_eval_pred.rs"]
mod pred;

#[path = "preview_eval_once.rs"]
mod once;

#[path = "preview_eval_cross.rs"]
mod cross;

#[path = "preview_eval_factrows.rs"]
mod factrows;

#[path = "preview_eval_rowmeasure.rs"]
mod rowmeasure;

#[path = "preview_eval_groupcodes.rs"]
mod groupcodes;

#[path = "preview_eval_ranks.rs"]
mod ranks;

#[path = "preview_eval_tuples.rs"]
mod tuples;

#[path = "preview_eval_sets.rs"]
mod sets;

#[path = "preview_eval_manyrows.rs"]
mod manyrows;

#[path = "preview_eval_rels.rs"]
pub(super) mod rels;

#[cfg(test)]
#[path = "preview_eval_rels_tests.rs"]
mod rels_tests;

#[cfg(test)]
#[path = "preview_eval_storage_tests.rs"]
mod storage_tests;

#[cfg(test)]
#[path = "preview_eval_factrows_tests.rs"]
mod factrows_tests;

#[cfg(test)]
#[path = "preview_eval_same_tests.rs"]
mod same_tests;

#[cfg(test)]
#[path = "preview_eval_whole_tests.rs"]
mod whole_tests;

#[cfg(test)]
#[path = "preview_eval_storage_fuzz.rs"]
mod storage_fuzz;

#[cfg(test)]
#[path = "preview_eval_trace_tests.rs"]
mod trace_tests;

#[cfg(test)]
#[path = "preview_eval_bigdim_tests.rs"]
mod bigdim_tests;

#[cfg(test)]
#[path = "preview_eval_aggs_tests.rs"]
mod aggs_tests;

#[cfg(test)]
#[path = "preview_eval_mem_tests.rs"]
mod mem_tests;
#[cfg(test)]
#[path = "preview_eval_topn_tests.rs"]
mod topn_tests;

#[cfg(test)]
#[path = "preview_eval_spread_tests.rs"]
mod spread_tests;

#[cfg(test)]
#[path = "preview_eval_blocks_tests.rs"]
mod blocks_tests;

#[cfg(test)]
#[path = "preview_eval_iterx_tests.rs"]
mod iterx_tests;

#[cfg(test)]
#[path = "preview_eval_once_tests.rs"]
mod once_tests;

#[cfg(test)]
#[path = "preview_eval_cells_tests.rs"]
mod cells_tests;

#[cfg(test)]
#[path = "preview_eval_refold_tests.rs"]
mod refold_tests;

#[cfg(test)]
#[path = "preview_eval_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "preview_eval_text_tests.rs"]
mod text_tests;

#[cfg(test)]
#[path = "preview_eval_nan_tests.rs"]
mod nan_tests;

#[cfg(test)]
#[path = "preview_eval_rowkeys_tests.rs"]
mod rowkeys_tests;

#[cfg(test)]
#[path = "preview_eval_texteq_tests.rs"]
mod texteq_tests;

#[cfg(test)]
#[path = "preview_eval_ranks_tests.rs"]
mod ranks_tests;

#[cfg(test)]
#[path = "preview_eval_customers_tests.rs"]
mod customers_tests;
