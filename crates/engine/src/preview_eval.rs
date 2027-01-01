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
use std::collections::{BTreeSet, HashMap, HashSet};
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
use bicraft_scan::pool::{Looking as _, Once as _};
use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use self::storage::cells::CellItem;
use self::tuples::Tuples;
use super::columns::{AsColumns, Cells, ColumnRows, Ordered, sort_by};
use super::currency::{self, Kind};
use super::dq::codes::Mix;
use super::filters::{CmpOp, Cond, Item, Operand, TextOp, TopN, Val};
use super::store::{CodeIndex, ColData, Key, Miss};
use super::whole;
use super::{
    Agg, Ctx, Fail, Grid, MAX_HOPS, Out, Query, agg_label, agg_of_pbir, as_num, data_type_name, number_order,
    unsupported,
};

type ColId = usize;
type TabId = usize;

/// "No matching code" in relationship code maps.
const NONE: u32 = u32::MAX;
/// Deepest nesting of measure references: more than any model written by hand or by a tool. The
/// stack they take is bounded apart (`preview_eval_stack.rs`).
const MAX_MEASURE_DEPTH: usize = 4096;
/// Deepest nesting of the expressions being evaluated, measure bodies included.
const MAX_LEVELS: usize = 16 * MAX_MEASURE_DEPTH;
/// Deepest nesting a walk over an expression follows, without evaluating it.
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
/// (the row-by-row evaluator), which could give other rows.
pub(super) const TIME_CAP: &str = "the measures take longer than the preview allows";

#[cfg(test)]
thread_local! {
    /// How many more times this thread's questions look at the clock before one is stopped, and the words it then has:
    /// a stop in the middle of whatever way it is on, at the same place each time.
    static STOP: std::cell::Cell<Option<(u64, &'static str)>> = const { std::cell::Cell::new(None) };
}

/// Has this thread's questions stop with `words` once they looked at the clock so many times, or no longer; gives what is
/// left of the last such order, 0 once it stopped one.
#[cfg(test)]
pub(super) fn stop_after(order: Option<(u64, &'static str)>) -> Option<u64> {
    STOP.replace(order).map(|(n, _)| n)
}

#[cfg(test)]
fn stopped_here() -> Option<&'static str> {
    let (left, words) = STOP.get()?;
    STOP.set(Some((left.saturating_sub(1), words)));
    (left <= 1).then_some(words)
}

/// Whether refusal `r` is a stop at the time cap ([`TIME_CAP`], also inside a measure's error).
pub(super) fn timed_out(r: &str) -> bool {
    r.ends_with(TIME_CAP)
}

#[cfg(test)]
thread_local! {
    /// Tests lower the candidates cap, so small visuals take the paths past it.
    static CANDIDATES: Cell<Option<usize>> = const { Cell::new(None) };
    /// Tests lower the work cap, so few rows reach it.
    static WORK: Cell<u64> = const { Cell::new(MAX_WORK) };
    /// Tests lower the time cap, as a loaded machine reaches it.
    static TIME: Cell<Option<Duration>> = const { Cell::new(None) };
}

/// Caps the work of the visuals evaluated on this thread at `most` instead of [`MAX_WORK`] (tests).
#[cfg(test)]
pub(super) fn set_work_cap(most: Option<u64>) {
    WORK.with(|c| c.set(most.unwrap_or(MAX_WORK)));
}

/// The work cap of a visual ([`MAX_WORK`], lower in some tests).
fn visual_work() -> u64 {
    #[cfg(test)]
    {
        WORK.with(Cell::get)
    }
    #[cfg(not(test))]
    {
        MAX_WORK
    }
}

/// Caps the time of the evaluations made on this thread at `d` instead of [`MAX_TIME`] (tests).
#[cfg(test)]
pub(super) fn set_time_cap(d: Option<Duration>) {
    TIME.with(|c| c.set(d));
}

/// The time cap of an evaluation ([`visual_time`], lower in some tests).
fn max_time() -> Duration {
    #[cfg(test)]
    {
        TIME.with(Cell::get)
            .unwrap_or_else(|| query::time_budget(visual_time()))
    }
    #[cfg(not(test))]
    {
        visual_time()
    }
}

/// [`MAX_TIME`], or `BICRAFT_VISUAL_SECONDS` (1 to 3600) for the whole process: a test that compares
/// what visuals show must not see a busy machine's refusals (`cargo xtask ci` sets it).
pub(super) fn visual_time() -> Duration {
    static SET: std::sync::OnceLock<Duration> = std::sync::OnceLock::new();
    *SET.once(|| {
        bicraft_env::var("BICRAFT_VISUAL_SECONDS")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map_or(MAX_TIME, |s| Duration::from_secs(s.clamp(1, 3600)))
    })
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
/// The same by blocks, whose values are held as columns.
const MAX_HELD_CANDIDATES: usize = 16_000_000;
/// Bytes of a value of a visual, as the plan by blocks holds it and as it is kept.
const VALUE_BYTES: usize = 18;

/// Most rows of a visual whose values are computed over all of them at once.
pub(crate) fn most_rows() -> usize {
    match by_blocks() {
        true => MAX_HELD_CANDIDATES,
        false => MAX_COLUMN_CANDIDATES,
    }
}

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
        return CANDIDATES.with(Cell::get).unwrap_or(most_rows());
    }
    most_rows()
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
/// Most row visits for one visual: rows the evaluator looks at one by one, or as much work.
const MAX_WORK: u64 = 400_000_000;
/// Rows a pass over a table's columns reads in the time of one row visit, or less: about a nanosecond
/// each on one thread, where a visited row takes ten or more.
const SCANNED_PER_VISIT: usize = 8;
/// Longest time spent on one visual ([`visual_time`]).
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
    /// The units of a computed amount past what a Currency holds, exact ([`V::amount`] makes it): shown with a note
    /// (docs/formats/dax-functions.md, "Past the largest amount").
    Large(Box<i128>),
    /// Days since 1899-12-30.
    Date(f64),
    Text(String),
    Bool(bool),
}

impl V {
    /// The whole number `n`.
    pub(super) fn whole(n: i64) -> V {
        if whole::is_small(n) {
            V::Num(n as f64)
        } else {
            V::Whole(n)
        }
    }

    /// The amount of `units`: a Currency, or a [`V::Large`] past what one holds.
    pub(super) fn amount(units: i128) -> V {
        i64::try_from(units).map_or_else(|_| V::Large(Box::new(units)), V::Cur)
    }

    /// [`V::amount`] of units added up or multiplied; an error past 128 bits, where they stop.
    pub(super) fn amount_of(units: Option<i128>) -> Result<V, currency::Wrong> {
        let units = units.ok_or(currency::Wrong::TooLarge)?;
        Ok(V::amount(currency::held(units)?))
    }

    /// The units of an amount.
    pub(super) fn units(&self) -> Option<i128> {
        match self {
            V::Cur(n) => Some(i128::from(*n)),
            V::Large(n) => Some(**n),
            _ => None,
        }
    }

    /// Whether it is an amount: a Currency by its type.
    pub(super) fn is_amount(&self) -> bool {
        matches!(self, V::Cur(_) | V::Large(_))
    }

    /// A result of whole numbers: past 64 bits, the nearest double (docs/gaps-open.md, G286).
    pub(super) fn whole_result(n: i128) -> V {
        i64::try_from(n).map_or(V::Num(n as f64), V::whole)
    }

    /// The whole number it is, or may be: a small one may be a decimal number without a fraction.
    pub(super) fn as_whole(&self) -> Option<i64> {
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
    pub(super) fn literal(text: &str) -> Option<V> {
        let x: f64 = text.parse().ok()?;
        Some(match whole::is_past(x).then(|| text.parse().ok()).flatten() {
            Some(n) => V::whole(n),
            None => V::Num(x),
        })
    }

    pub(super) fn of_cell(c: &CellValue) -> V {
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

    /// The value of `code` among a column's values.
    fn of_code(values: &super::store::Values, code: u32) -> V {
        match values.cell(code as usize) {
            std::borrow::Cow::Owned(CellValue::Text(s)) => V::Text(s),
            v => V::of_cell(&v),
        }
    }

    fn to_cell(&self) -> CellValue {
        match self {
            V::Blank => CellValue::Null,
            V::Num(x) => CellValue::Real(*x),
            V::Whole(n) => CellValue::Int(*n),
            V::Cur(n) => CellValue::Decimal(*n),
            // (a column holds none: what stores it refuses it first)
            V::Large(n) => CellValue::Real(currency::wide_to_f64(**n)),
            V::Date(x) => CellValue::DateTime(*x),
            V::Text(s) => CellValue::Text(s.clone()),
            V::Bool(b) => CellValue::Bool(*b),
        }
    }

    /// The value as a column holds it: an error for an amount past the largest one.
    fn stored(&self) -> Result<CellValue, Fail> {
        match self {
            V::Large(n) => dax_error(format!(
                "a column cannot hold the amount {}: the largest is 922,337,203,685,477.5807",
                math::number_text(currency::wide_to_f64(**n))
            )),
            v => Ok(v.to_cell()),
        }
    }

    /// The key of an amount past a Currency: that of the double that is it, or its own.
    fn large_key(n: i128) -> Option<Key> {
        let x = currency::wide_to_f64(n);
        match currency::wide_from_f64(x) == Some(n) {
            true => Key::of(&CellValue::Real(x)),
            false => Some(Key::Amount(Box::new(n))),
        }
    }

    /// The key of the value as the engine identifies stored values (`DISTINCT`, grouping): texts
    /// are one value when `keys` stores them as one (en-US: equal up to ASCII case only).
    pub(super) fn stored_key(&self, keys: &bicraft_vertipaq::system::TextStorage) -> Option<Key> {
        match self {
            V::Text(t) => Some(Key::Related(keys.equivalence_key(t))),
            V::Large(n) => V::large_key(**n),
            other => Key::of(&other.to_cell()),
        }
    }

    /// The key of the value as `=` compares it: case ignored in every script, a ligature equal
    /// to its letters.
    fn equal_key(&self) -> Option<Key> {
        match self {
            V::Text(t) => Some(Key::Equal(collation::equality_key(t))),
            V::Large(n) => V::large_key(**n),
            other => Key::of(&other.to_cell()),
        }
    }

    pub(super) fn is_blank(&self) -> bool {
        matches!(self, V::Blank)
    }

    pub(super) fn out(self) -> Out {
        match self {
            V::Blank => Out::Blank,
            // (a zero is one value, whichever row of its group had a minus)
            V::Num(x) => Out::Num(x + 0.0),
            V::Cur(n) => super::currency_out(n),
            V::Large(n) => Out::Large(n),
            other => Out::Cell(other.to_cell()),
        }
    }
}

/// An error DAX gives: `IFERROR` catches it, and a visual shows it instead of its values.
fn dax_error<T>(msg: impl Into<String>) -> Result<T, Fail> {
    Err(Fail::dax(msg))
}

fn internal<T>() -> Result<T, Fail> {
    Err(Fail::Miss(Miss::Error(
        "internal error in the preview evaluator".into(),
    )))
}

/// A number (blank: `None`); text that is not a number is an error, as in DAX.
pub(super) fn num(v: &V) -> Result<Option<f64>, Fail> {
    match v {
        V::Blank => Ok(None),
        V::Num(x) | V::Date(x) => Ok(Some(*x)),
        V::Whole(n) => Ok(Some(*n as f64)),
        V::Cur(n) => Ok(Some(currency::to_f64(*n))),
        V::Large(n) => Ok(Some(currency::wide_to_f64(**n))),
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
pub(super) fn truth(v: &V) -> Result<bool, Fail> {
    match v {
        V::Blank => Ok(false),
        V::Bool(b) => Ok(*b),
        V::Num(x) | V::Date(x) => Ok(*x != 0.0),
        V::Cur(n) | V::Whole(n) => Ok(*n != 0),
        V::Large(_) => Ok(true),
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
pub(super) fn text_of(v: &V) -> String {
    match v {
        V::Blank => String::new(),
        V::Cur(n) => math::number_text(currency::to_f64(*n)),
        V::Large(n) => math::number_text(currency::wide_to_f64(**n)),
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
/// [`equal_vals`]. `None`: one of them is not a number (NaN), and no comparison holds, not even with itself
/// (Power BI Desktop 2.161.851.0, 2026-12-29; docs/formats/dax-functions.md, "Not a number").
fn compare_vals(lang: TextOrder, a: &V, b: &V) -> Result<Option<Ordering>, Fail> {
    use V::*;
    Ok(Some(match (a, b) {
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
        // two amounts by their ten-thousandths, past what a double tells apart too (Desktop 2.161.851.0)
        (Cur(x), Cur(y)) => x.cmp(y),
        // (an amount past a Currency is past every Currency, though a double may not tell)
        (Large(_), Large(_) | Cur(_)) | (Cur(_), Large(_)) => a.units().cmp(&b.units()),
        _ => {
            let x = num(a)?.unwrap_or(0.0);
            let y = num(b)?.unwrap_or(0.0);
            return Ok(x.partial_cmp(&y));
        }
    }))
}

/// DAX `=`: the same in a model of any language (`collation::equal`).
fn equal_vals(a: &V, b: &V) -> Result<bool, Fail> {
    Ok(compare_vals(TextOrder::default(), a, b)? == Some(Ordering::Equal))
}

/// What tells apart two numbers of one double in a sort ([`whole::Place`]).
fn tie(v: &V) -> i64 {
    match v {
        V::Whole(n) => *n,
        V::Num(x) => whole::place_f64(*x).1,
        // (its place beside a decimal number, which may stand between two amounts of one double)
        V::Cur(n) => currency::place(*n).1,
        V::Large(n) => currency::wide_place(**n).1,
        _ => 0,
    }
}

/// The order a sort gives two values: [`compare_vals`]'s, with NaN before the other numbers
/// ([`number_order`]), and whole numbers and amounts in their own order between decimal ones.
fn order_vals(lang: TextOrder, a: &V, b: &V) -> Result<Ordering, Fail> {
    let nan = |v: &V| matches!(v, V::Num(x) | V::Date(x) if x.is_nan());
    Ok(match compare_vals(lang, a, b)? {
        Some(o) => o.then_with(|| tie(a).cmp(&tie(b))),
        None => nan(b).cmp(&nan(a)),
    })
}

/// [`order_vals`] for `MINX` and `MAXX`: two amounts of one double in their own order, so that the end does not depend on
/// which is met first; and NaN after every number ([`least_of`]).
fn end_order(lang: TextOrder, a: &V, b: &V) -> Result<Ordering, Fail> {
    let nan = |v: &V| matches!(v, V::Num(x) | V::Date(x) if x.is_nan());
    if nan(a) || nan(b) {
        // (a text beside it is an error still)
        compare_vals(lang, a, b)?;
        return Ok(nan(a).cmp(&nan(b)));
    }
    let amounts = || match (a.units(), b.units()) {
        (Some(x), Some(y)) => x.cmp(&y),
        _ => Ordering::Equal,
    };
    Ok(order_vals(lang, a, b)?.then_with(amounts))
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
    matches!(op, "<" | "<=" | ">" | ">=").then(|| holds(op, o))
}

/// Whether `op`, one of `<`, `<=`, `>` and `>=`, holds between two values in the order `o` ([`compare_vals`]).
fn holds(op: &str, o: Option<Ordering>) -> bool {
    o.is_some_and(|o| match op {
        "<" => o == Ordering::Less,
        "<=" => o != Ordering::Greater,
        ">" => o == Ordering::Greater,
        _ => o != Ordering::Less,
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

/// A value as a side of [`currency::binary`] (`None`: text or a date, which Currency
/// rules do not cover). A blank counts as the whole number 0.
fn side_of(v: &V) -> Option<currency::Side> {
    use currency::Side;
    match v {
        V::Blank => Some(Side::Int(0.0)),
        V::Bool(b) => Some(Side::Int(f64::from(u8::from(*b)))),
        V::Num(x) => Some(Side::of_value(*x)),
        V::Whole(n) => Some(Side::Whole(*n)),
        V::Cur(n) => Some(Side::Currency(*n)),
        V::Large(n) => Some(Side::Wide(**n)),
        V::Date(_) | V::Text(_) => None,
    }
}

fn overflow<T>() -> Result<T, Fail> {
    Err(currency::Wrong::TooLarge.into())
}

/// The Currency result of `a op b`, when the operation gives one (see [`currency::binary`]).
fn currency_arith(op: &str, a: &V, b: &V) -> Result<Option<V>, Fail> {
    if !a.is_amount() && !b.is_amount() {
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
    // (Currency * date is a Currency, Currency / date a decimal number:
    // <https://learn.microsoft.com/power-bi/connect-data/desktop-data-types>, implicit conversions)
    let side = |v: &V| match v {
        V::Date(x) if c == '*' => Some(currency::Side::Real(*x)),
        v => side_of(v),
    };
    let (Some(x), Some(y)) = (side(a), side(b)) else {
        return Ok(None);
    };
    Ok(currency::binary(c, x, y).transpose()?.map(V::amount))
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
fn whole_operands(a: &V, b: &V, mut is: impl FnMut(bool) -> Option<bool>) -> bool {
    let sure = matches!(a, V::Whole(_)) || matches!(b, V::Whole(_));
    let mut side = |v: &V, left: bool| match v {
        V::Num(_) => is(left).unwrap_or(sure),
        _ => true,
    };
    side(a, true) && side(b, false)
}

/// `a` and `b` as whole numbers (blank: 0), when a double may not hold one of them and the other is
/// whole too; `is`: see [`whole_operands`].
pub(super) fn whole_pair(a: &V, b: &V, is: impl FnMut(bool) -> Option<bool>) -> Option<(i64, i64)> {
    if !matches!(a, V::Whole(_)) && !matches!(b, V::Whole(_)) {
        return None;
    }
    let of = |v: &V| if v.is_blank() { Some(0) } else { v.as_whole() };
    let both = (of(a)?, of(b)?);
    whole_operands(a, b, is).then_some(both)
}

/// Whether `e` says that a calculated column is an error in one of its rows: not that it depends on itself, nor that its
/// time or its memory is over.
fn no_key(e: &Fail) -> bool {
    matches!(e, Fail::Miss(Miss::Unavailable(r))
        if r.starts_with("calculated column '") && r.contains("]: row ")
            && !r.contains("depends on itself") && !timed_out(r) && !r.ends_with(WORK_CAP))
}

/// The name under which stands, before the table variable `name`, what a filter argument reads of it.
fn in_a_filter(name: &str) -> String {
    format!("{} in a filter\u{0}", name.to_lowercase())
}

/// Whether `a op b` adds a Currency and a decimal number or a date, which gives a double, where the value (a
/// blank, or no fraction) would pass for a whole number, which gives a Currency
/// (docs/formats/dax-functions.md, "Currency arithmetic"). `of`: see [`arith`].
fn currency_with_decimal(op: &str, a: &V, b: &V, mut of: impl FnMut(bool) -> Option<Kind>) -> bool {
    let left = match (op, a, b) {
        ("+" | "-", V::Num(_) | V::Whole(_) | V::Blank, V::Cur(_) | V::Large(_)) => true,
        ("+" | "-", V::Cur(_) | V::Large(_), V::Num(_) | V::Whole(_) | V::Blank) => false,
        _ => return false,
    };
    matches!(of(left), Some(Kind::Real | Kind::Date))
}

/// `a op b`; `of(left)` tells the type of a side by its expression (`None`: not known, and its
/// value decides).
pub(super) fn arith(op: &str, a: &V, b: &V, mut of: impl FnMut(bool) -> Option<Kind>) -> Result<V, Fail> {
    // a blank Currency beside a number is the Currency 0
    let zero = V::Cur(0);
    let number = |v: &V| matches!(v, V::Num(_) | V::Whole(_) | V::Bool(_));
    let (a, b) = match op {
        "+" | "-" if a.is_blank() && number(b) && of(true) == Some(Kind::Currency) => (&zero, b),
        "+" | "-" if number(a) && b.is_blank() && of(false) == Some(Kind::Currency) => (a, &zero),
        _ => (a, b),
    };
    // a blank date plus or minus a number is a date, as those of the other rows: 0 is 1899-12-30
    let moves = |v: &V| number(v) || v.is_amount();
    if matches!(op, "+" | "-") && a.is_blank() && moves(b) && of(true) == Some(Kind::Date) {
        return double_arith(op, &V::Date(0.0), b);
    }
    if op == "+" && moves(a) && b.is_blank() && of(false) == Some(Kind::Date) {
        return double_arith(op, a, &V::Date(0.0));
    }
    if !currency_with_decimal(op, a, b, &mut of)
        && let Some(v) = currency_arith(op, a, b)?
    {
        return Ok(v);
    }
    // a whole number past 64 bits, held as a double, is past a Currency too
    let past = |v: &V| matches!(v, V::Num(x) if x.fract() == 0.0 && Kind::of_value(*x) != Kind::Int);
    if matches!((op, a, b), ("+" | "-", V::Cur(_) | V::Large(_), v) | ("+" | "-", v, V::Cur(_) | V::Large(_)) if past(v))
        && of(!a.is_amount()) == Some(Kind::Int)
    {
        return overflow();
    }
    let v = double_arith(op, a, b)?;
    let near = |v: &V| match v {
        V::Whole(_) => true,
        V::Num(x) => whole::is_past(*x),
        _ => false,
    };
    if (near(&v) || matches!(a, V::Whole(_)) || matches!(b, V::Whole(_)))
        && let Some(n) = whole_arith(op, a, b)
        && whole_operands(a, b, |left| of(left).map(|k| k == Kind::Int))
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
        "&" => {
            let (a, b) = (text_of(a), text_of(b));
            if a.len().saturating_add(b.len()) > text::MAX_TEXT {
                return dax_error(format!("a text value longer than {} bytes", text::MAX_TEXT));
            }
            Ok(V::Text(a + &b))
        }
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
pub(super) fn divide(a: &V, b: &V) -> Result<Option<V>, Fail> {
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
        (_, V::Cur(_) | V::Large(_)) => Ok(V::amount_of(v.units().and_then(i128::checked_neg))?),
        (_, V::Whole(n)) => Ok(V::whole_result(-i128::from(*n))),
        (Some(x), _) => Ok(V::Num(-x)),
    }
}

/// The lesser (`least`) or the greater of an amount and a whole number, or a blank, as units: their wider type is an amount
/// (docs/formats/dax-functions.md, "Currency arithmetic"). `None`: neither is an amount, or one is a decimal number, by its
/// value or by its expression (`of`: see [`arith`]).
fn amount_and_whole(least: bool, a: &V, b: &V, of: &mut impl FnMut(bool) -> Option<Kind>) -> Option<V> {
    if !a.is_amount() && !b.is_amount() {
        // (a blank of an amount beside a number is the amount 0)
        let left = match (a, b) {
            (V::Blank, V::Num(_) | V::Whole(_) | V::Bool(_)) => true,
            (V::Num(_) | V::Whole(_) | V::Bool(_), V::Blank) => false,
            _ => return None,
        };
        if of(left) != Some(Kind::Currency) {
            return None;
        }
    }
    let mut units = |v: &V, left: bool| match v {
        V::Cur(_) | V::Large(_) => v.units(),
        V::Blank | V::Num(_) | V::Whole(_) | V::Bool(_) => {
            let kind = of(left);
            if matches!(kind, Some(Kind::Real | Kind::Date)) {
                return None;
            }
            let n = match v {
                V::Blank => 0,
                V::Bool(x) => i128::from(*x),
                V::Num(x) if kind.is_none() && Kind::of_value(*x) != Kind::Int => return None,
                v => i128::from(v.as_whole()?),
            };
            n.checked_mul(10_000)
        }
        V::Date(_) | V::Text(_) => None,
    };
    let (x, y) = (units(a, true)?, units(b, false)?);
    Some(V::amount(if least { x.min(y) } else { x.max(y) }))
}

/// `MIN(a, b)` (`least`) or `MAX(a, b)`; `of(left)` tells the type of a side by its expression, as for [`arith`].
fn least_or_greatest(least: bool, a: &V, b: &V, mut of: impl FnMut(bool) -> Option<Kind>) -> Result<V, Fail> {
    if a.is_blank() && b.is_blank() {
        return Ok(V::Blank);
    }
    if let (V::Cur(x), V::Cur(y)) = (a, b) {
        return Ok(V::Cur(if least { *x.min(y) } else { *x.max(y) }));
    }
    if let Some(amount) = amount_and_whole(least, a, b, &mut of) {
        return Ok(amount);
    }
    let (x, y) = (num(a)?.unwrap_or(0.0), num(b)?.unwrap_or(0.0));
    let r = if least { x.min(y) } else { x.max(y) };
    // two dates, or one and a blank: a date
    let date = |v: &V| matches!(v, V::Date(_) | V::Blank);
    if date(a) && date(b) {
        return Ok(V::Date(r));
    }
    // (an `IF` of a decimal and a whole number gives decimal numbers, whichever it takes)
    if let Some((x, y)) = whole_pair(a, b, |left| of(left).map(|k| k == Kind::Int)) {
        return Ok(V::whole(if least { x.min(y) } else { x.max(y) }));
    }
    Ok(V::Num(r))
}

/// `ABS(v)`, `INT(v)` or `SIGN(v)`, as `up` says; ABS and INT of Currency stay Currency.
fn abs_int_sign(up: &str, v: &V) -> Result<V, Fail> {
    match v {
        V::Cur(_) | V::Large(_) if up != "SIGN" => {
            let r = v.units().and_then(|n| match up {
                "ABS" => n.checked_abs(),
                _ => n.checked_sub(n.rem_euclid(10_000)),
            });
            Ok(V::amount_of(r)?)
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

/// The function `up` of numbers a visual calculation shares with the evaluator, of `a` and, when it
/// takes two arguments, `b`; `of`: their types by their expressions ([`arith`]).
pub(super) fn of_numbers(up: &str, a: &V, b: &V, of: impl Fn(bool) -> Option<Kind>) -> Result<V, Fail> {
    match up {
        "ABS" | "INT" | "SIGN" => abs_int_sign(up, a),
        "SQRT" => text::sqrt(a),
        "EXP" => math::exp(a),
        "LN" => math::log(up, a, std::f64::consts::E),
        "ROUND" => round(a, b),
        "POWER" => text::power(a, b),
        "MOD" => text::modulo(a, b, whole_pair(a, b, |left| of(left).map(|k| k == Kind::Int))),
        "MIN" | "MAX" => least_or_greatest(up == "MIN", a, b, of),
        _ => unsupported(format!("{up}() is not evaluated by the preview")),
    }
}

/// The day a date falls on; `None`: a blank.
fn day_of(v: &V) -> Result<Option<i64>, Fail> {
    Ok(date_of(v)?.map(|x| x.floor() as i64))
}

/// The serial number of a date; `None`: a blank.
fn date_of(v: &V) -> Result<Option<f64>, Fail> {
    match num(v)? {
        None => Ok(None),
        Some(x) if x.is_finite() && x.abs() < 3_000_000.0 => Ok(Some(x)),
        Some(_) => dax_error("date out of range"),
    }
}

/// `YEAR(v)`, `MONTH(v)`, `DAY(v)` or `QUARTER(v)`, as `up` says.
fn date_part(up: &str, v: &V) -> Result<V, Fail> {
    let Some(x) = day_of(v)? else {
        return Ok(V::Blank);
    };
    let (y, m, d) = ymd(x);
    Ok(V::Num(match up {
        "YEAR" => y,
        "MONTH" => m,
        "DAY" => d,
        _ => (m - 1) / 3 + 1,
    } as f64))
}

/// A number of intervals.
fn shift_of(v: &V) -> Result<i64, Fail> {
    let x = num(v)?.unwrap_or(0.0);
    if !x.is_finite() || x.abs() > MAX_SHIFT as f64 {
        return unsupported("an interval count out of range");
    }
    Ok(x.trunc() as i64)
}

/// `EDATE(v, months)` or `EOMONTH(v, months)`, as `up` says.
fn shift_month(up: &str, v: &V, months: &V) -> Result<V, Fail> {
    let Some(x) = day_of(v)? else {
        return Ok(V::Blank);
    };
    // (rounded, as both pages say; there is no date past the year 9999, nor before 0)
    let k = num(months)?.unwrap_or(0.0).round();
    let months = month_index(x) as f64 + k;
    if !(0.0..120_000.0).contains(&months) {
        return dax_error(format!("{up}(): the date is out of range"));
    }
    Ok(V::Date(if up == "EOMONTH" {
        month_end(months as i64)
    } else {
        shift_clip(x, k as i64)
    } as f64))
}

/// The intervals of `DATEDIFF`.
const INTERVALS: [&str; 8] = [
    "SECOND", "MINUTE", "HOUR", "DAY", "WEEK", "MONTH", "QUARTER", "YEAR",
];

/// `DATEDIFF(start, end, unit)`: interval boundaries crossed from `start` to `end` (negative when
/// `end` is earlier); blank when either date is blank.
fn date_diff(unit: &str, start: &V, end: &V) -> Result<V, Fail> {
    let (Some(a), Some(b)) = (date_of(start)?, date_of(end)?) else {
        return Ok(V::Blank);
    };
    let (da, db) = (a.floor() as i64, b.floor() as i64);
    // weeks start on Sunday; day 1 (1899-12-31) is a Sunday
    let week = |d: i64| (d - 1).div_euclid(7);
    // a double holds today's dates to a microsecond: the milliseconds first, then the second, the
    // minute or the hour they are in
    let within = |x: f64, ms: i64| ((x * 86_400_000.0).round() as i64).div_euclid(ms);
    let n = match unit {
        "SECOND" => within(b, 1_000) - within(a, 1_000),
        "MINUTE" => within(b, 60_000) - within(a, 60_000),
        "HOUR" => within(b, 3_600_000) - within(a, 3_600_000),
        "DAY" => db - da,
        "WEEK" => week(db) - week(da),
        "MONTH" => month_index(db) - month_index(da),
        "QUARTER" => quarter_index(db) - quarter_index(da),
        "YEAR" => ymd(db).0 - ymd(da).0,
        other => return unsupported(format!("DATEDIFF() interval {other}")),
    };
    Ok(V::Num(n as f64))
}

/// `ROUND(v, digits)`.
fn round(v: &V, digits: &V) -> Result<V, Fail> {
    let x = num(v)?;
    let d = num(digits)?.unwrap_or(0.0);
    let Some(x) = x else {
        return Ok(V::Blank);
    };
    to_places(v, x, d, whole::Round::Half)
}

/// `v`, the number `x`, to `digits` decimals (to a power of ten when negative).
pub(super) fn to_places(v: &V, x: f64, digits: f64, how: whole::Round) -> Result<V, Fail> {
    // (a double has no digit past 10^-324 nor before 10^308)
    let d = digits.clamp(-400.0, 400.0).trunc() as i32;
    match v {
        // Currency stays Currency: its ten thousandths to a multiple of a power of ten
        V::Cur(n) => {
            let r = whole::round_wide(i128::from(*n), d.saturating_sub(4), how);
            Ok(V::amount_of(Some(r))?)
        }
        V::Large(n) => Ok(V::amount_of(Some(whole::round_wide(
            **n,
            d.saturating_sub(4),
            how,
        )))?),
        V::Whole(n) => Ok(V::whole_result(whole::round(*n, d, how))),
        _ => Ok(V::Num(double_to_places(x, d, how))),
    }
}

/// `x` to a whole number, half away from zero by the 15 digits that a decimal number is written with: 1.005 times 100 is
/// under 100.5 as a double, and is taken for 100.5 (Desktop 2.161.851.0: `ROUND(1.005, 2)` is 1.01).
fn half_away(x: f64) -> f64 {
    let near = x.round();
    // (15 digits tell apart numbers that differ by five of their last one at least)
    let short = 0.5 - (x - x.trunc()).abs();
    if short <= 0.0 || short > x.abs() * 5.0e-15 {
        return near;
    }
    match format!("{x:.14e}").parse::<f64>() {
        Ok(written) => written.round(),
        Err(_) => near,
    }
}

/// `x` to `d` decimals. The power of ten is a whole number, which a double holds, on whichever side: 700
/// times 0.01 is above 7. A number that has no more decimals than asked for stays as it is: 0.07 times
/// 100 is above 7 too, and rounding it up gave 0.08.
fn double_to_places(x: f64, d: i32, how: whole::Round) -> f64 {
    let unit = 10f64.powi(d.saturating_abs());
    let to = |x: f64| if d >= 0 { x * unit } else { x / unit };
    let back = |n: f64| if d >= 0 { n / unit } else { n * unit };
    let scaled = to(x);
    if !scaled.is_finite() || d >= 0 && scaled.abs() >= whole::FROM as f64 {
        // no more decimals than asked for
        return x;
    }
    if !unit.is_finite() {
        // more digits before the point than it has
        return 0.0;
    }
    let near = back(match how {
        whole::Round::Half => half_away(scaled),
        _ => scaled.round(),
    });
    if near == x || how == whole::Round::Half {
        return near;
    }
    let n = if how == whole::Round::Up {
        scaled.abs().ceil().copysign(scaled)
    } else {
        scaled.trunc()
    };
    back(n)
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
    /// Where it has no one type, that which the branches of what makes it have together, noted by the plan by blocks.
    by_branches: Option<DataType>,
}

impl TCol {
    fn of(c: ColId) -> TCol {
        TCol {
            lin: Some(c),
            name: None,
            ty: None,
            qualified: false,
            origin: None,
            by_branches: None,
        }
    }

    fn named(name: impl Into<String>, ty: Option<DataType>) -> TCol {
        TCol {
            lin: None,
            name: Some(name.into()),
            ty,
            qualified: false,
            origin: None,
            by_branches: None,
        }
    }
}

type Cols = Arc<Vec<TCol>>;

/// Most masks of [`Engine::rows_of_tuples`] held.
const HELD_TUPLES: usize = 8;

/// Columns and the combinations of their codes, with the rows that hold one.
type TupleRows = ((Vec<ColId>, Vec<Vec<u32>>), Arc<Vec<bool>>);

/// Combinations of grouping codes, `width` codes each, stored flat: 4 bytes per code instead of
/// a vector per combination (a grouping by customer at 10 M customers held 10 M vectors).
#[derive(Debug, Default)]
pub(super) struct Combos {
    width: usize,
    len: usize,
    codes: ListCodes,
    /// Their bytes, reserved against the query's memory cap (`preview_eval_mem.rs`).
    charge: mem::Charge,
    /// The group of each in the scans numbered so, when they were listed from their groups
    /// ([`Engine::held_combos`]).
    numbers: Option<storage::Numbers>,
}

impl Combos {
    fn new(width: usize) -> Combos {
        Combos::with_capacity(width, 0)
    }

    /// `len` combinations of `width` codes held elsewhere too, and the group of each.
    fn shared(width: usize, len: usize, codes: &Arc<Vec<u32>>, numbers: storage::Numbers) -> Combos {
        Combos {
            width,
            len,
            codes: ListCodes::Kept(Arc::clone(codes)),
            charge: Default::default(),
            numbers: Some(numbers),
        }
    }

    /// The same combinations, for who holds them beside; their groups with them.
    fn again(&self) -> Combos {
        Combos {
            width: self.width,
            len: self.len,
            codes: self.codes.clone(),
            charge: Default::default(),
            numbers: self.numbers.clone(),
        }
    }

    fn with_capacity(width: usize, n: usize) -> Combos {
        Combos {
            width,
            len: 0,
            codes: ListCodes::Own(Vec::with_capacity(width.saturating_mul(n))),
            charge: mem::Charge::default(),
            numbers: None,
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

    /// The combinations `0..n`, `f` writing the codes of each: on the pool when they are many.
    fn filled(width: usize, n: usize, f: impl Fn(usize, &mut [u32]) + Sync) -> Combos {
        // (and the blank row's, for which the list would double)
        let mut codes = vec![0; width.saturating_mul(n.saturating_add(1))];
        codes.truncate(width.saturating_mul(n));
        bicraft_scan::pool::fill_rows(&mut codes, width, f);
        Combos {
            len: n,
            codes: ListCodes::Own(codes),
            ..Combos::new(width)
        }
    }

    /// `n` combinations from the `from`-th on, or those there are.
    fn part(&self, from: usize, n: usize) -> Combos {
        let len = n.min(self.len.saturating_sub(from));
        let at = from.saturating_mul(self.width);
        let codes = self
            .codes
            .get(at..at.saturating_add(len.saturating_mul(self.width)));
        Combos {
            len,
            codes: ListCodes::Own(codes.unwrap_or(&[]).to_vec()),
            ..Combos::new(self.width)
        }
    }

    /// Appends one combination (missing codes are 0, extra ones ignored).
    fn push(&mut self, c: &[u32]) {
        let codes = self.codes.own();
        for i in 0..self.width {
            codes.push(c.get(i).copied().unwrap_or(0));
        }
        self.len = self.len.saturating_add(1);
    }

    /// Appends the combination of one code (a grouping of one column).
    fn push_one(&mut self, code: u32) {
        if self.width == 1 {
            self.codes.own().push(code);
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
        self.codes.len().saturating_mul(4)
    }
}

/// The codes of a list of combinations: its own, or those of the list the session keeps, which
/// millions of combinations are not worth copying for.
#[derive(Debug, Clone)]
pub(super) enum ListCodes {
    Own(Vec<u32>),
    Kept(Arc<Vec<u32>>),
}

impl ListCodes {
    /// The codes, to add some.
    fn own(&mut self) -> &mut Vec<u32> {
        if let ListCodes::Kept(kept) = self {
            *self = ListCodes::Own(kept.to_vec());
        }
        match self {
            ListCodes::Own(codes) => codes,
            // (replaced above)
            ListCodes::Kept(kept) => Arc::make_mut(kept),
        }
    }

    /// The codes, held by this list and by whoever keeps what is returned.
    fn share(&mut self) -> Arc<Vec<u32>> {
        let kept = match self {
            ListCodes::Own(codes) => Arc::new(std::mem::take(codes)),
            ListCodes::Kept(kept) => return Arc::clone(kept),
        };
        *self = ListCodes::Kept(Arc::clone(&kept));
        kept
    }
}

impl std::ops::Deref for ListCodes {
    type Target = [u32];

    fn deref(&self) -> &[u32] {
        match self {
            ListCodes::Own(codes) => codes,
            ListCodes::Kept(kept) => kept,
        }
    }
}

impl Default for ListCodes {
    fn default() -> ListCodes {
        ListCodes::Own(Vec::new())
    }
}

/// Columns added to the rows of a model table (`ADDCOLUMNS`).
#[derive(Debug)]
struct Ext {
    cols: Cols,
    vals: Tuples,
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
    /// [`Bind::C`], a decimal number by its expression, whose value alone would pass for a whole
    /// one (see [`currency_with_decimal`]).
    D(V),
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
        Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => false,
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

/// Said where the list of the combinations of a grouping does not fit.
pub(super) const NO_ROOM: &str = "no room for";

/// How every refusal of a query for want of memory begins.
pub(super) const MORE_MEMORY: &str = "the query needs more memory than";

#[derive(Debug, Clone)]
enum FKind {
    /// Allowed codes of the single column `cols[0]`.
    Codes(Arc<Vec<bool>>),
    /// The same, of a column of many numbers: those between two (`preview_eval_limits.rs`).
    Limits(Arc<limits::Limits>),
    /// The one allowed code of the single column `cols[0]` (a grouping cell, a context
    /// transition, `T[c] = value`): what the storage engine groups by.
    Code(u32),
    /// Allowed rows of the table (one more slot: the virtual blank row).
    Rows(Arc<Vec<bool>>),
    /// The rows equal on `cols` to this one, a context transition's (as many as the table's rows: the
    /// virtual blank row alone); see `preview_eval_onerow.rs`.
    Row(u32),
    /// The rows whose values on `cols`, of the tables `table` leads to, are one of several combinations
    /// (`preview_eval_together.rs`).
    Together(Arc<together::Together>),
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
    /// The row of `to` each row reached, or [`NONE`]: what `hops` tell, read when others are followed.
    rows: std::sync::OnceLock<Vec<u32>>,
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
    /// Calculation groups already applied in this evaluation (`preview_eval_calc.rs`).
    applied: calc::Spent,
    memo: RefCell<HashMap<TabId, Option<Arc<Vec<bool>>>>>,
    /// The columns of iterated rows this context cannot hold as filters ([`Engine::shadow_of`]):
    /// `ALLSELECTED` cannot restore it whole.
    untold: Vec<ColId>,
    /// What `ALLSELECTED` goes back to: these filters without those of the groups shown and of the rows iterated around, these
    /// rows in their place; what a `CALCULATE` around has set or taken away is so there too (docs/formats/dax-functions.md,
    /// "What `ALLSELECTED` goes back to"). `None`: [`Engine::outer`], or these filters where no visual is around.
    back: Option<Rc<FCtx>>,
    /// Of [`Engine::outer`]: a visual asks. Without one, and without an iterator, every filter was written, and stays.
    visual: bool,
}

impl FCtx {
    fn child(&self) -> FCtx {
        FCtx {
            filters: self.filters.clone(),
            rels: self.rels.clone(),
            applied: self.applied.clone(),
            memo: RefCell::new(HashMap::new()),
            untold: self.untold.clone(),
            back: self.back.clone(),
            visual: self.visual,
        }
    }

    /// The same filters, from which `ALLSELECTED` goes back to `back`.
    fn going_back_to(&self, back: FCtx) -> FCtx {
        FCtx {
            memo: self.memo.clone(),
            back: Some(Rc::new(back)),
            ..self.child()
        }
    }

    /// The filters on table `t` alone, none reaching it through a relationship.
    fn on_table(&self, t: TabId) -> FCtx {
        FCtx {
            filters: self.filters.iter().filter(|f| f.table == t).cloned().collect(),
            rels: Vec::new(),
            applied: self.applied.clone(),
            memo: RefCell::new(HashMap::new()),
            untold: Vec::new(),
            back: None,
            visual: false,
        }
    }
}

/// Which filters narrow the rows of a table that the candidates of a grouping come from
/// ([`Engine::combos`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Narrowed {
    /// Every filter that reaches it.
    All,
    /// Those on its own columns.
    Own,
    /// Those on its own columns when it is joined one-to-one to another table, else all.
    OwnWithPartner,
}

impl Narrowed {
    /// Those of the candidates of a visual, `valued` when its query has a value.
    fn of(valued: bool) -> Narrowed {
        match valued {
            true => Narrowed::OwnWithPartner,
            false => Narrowed::All,
        }
    }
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
        if self.depth >= MAX_LEVELS {
            return unsupported("the expression nests too deeply");
        }
        Ok(Scope {
            depth: self.depth.saturating_add(1),
            ..*self
        })
    }
}

/// What one `CALCULATE` filter argument does.
#[derive(Clone)]
enum ArgEff {
    RemoveAll,
    Remove(HashSet<ColId>),
    /// `ALLSELECTED`: the filters on the columns (all when `None`) go back to these.
    Back(Option<HashSet<ColId>>, Vec<Filter>),
    /// Every filter that reaches the table (`ALLCROSSFILTERED`).
    Reaching(TabId),
    /// Those `LOOKUPVALUE` takes away before it reads the table.
    LookedUp(TabId),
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
    /// The name of the key the roles hide that its relationships read here ([`hide_columns`]): `name` is then empty,
    /// so that no expression leads to it, and a row of its table has no such value.
    hidden_key: Option<String>,
    data: Option<Arc<ColData>>,
    index: Option<Arc<CodeIndex>>,
    nums: Option<Arc<Vec<Option<f64>>>>,
    ranks: Option<Arc<Vec<u32>>>,
    /// Sorted (day, value) of the non-blank values.
    dates: Option<Arc<Vec<(i64, f64)>>>,
    /// Their codes, when the column holds dates alone, each once.
    date_codes: Option<Arc<Vec<u32>>>,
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
    /// Limited by the sources of its tables, whatever its cardinality says ([`crate::storage_mode::is_limited`]).
    limited: bool,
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
    /// How many times it is being evaluated, one inside the other.
    active: Cell<u32>,
    /// What its expression reads besides the filter context, once looked for (`preview_eval_shared.rs`).
    told: Cell<Option<shared::Told>>,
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
    measure_ix: Arc<MeasurePlaces>,
    rels: Vec<Rel>,
    /// Blank rows are told from the distinct keys of DirectQuery tables, not from their rows
    /// ([`Engine::keys_unmatched`]).
    by_keys: bool,
    /// Tables taken to have a blank row while the members of a grouping are listed, without asking their sources
    /// ([`Engine::blank_not_told`]): who lists them asks where such a member shows a value.
    blank_assumed: Vec<TabId>,
    /// Those of a visual's cells that were listed so, until their values tell.
    blank_untold: Vec<TabId>,
    /// The visual's conditions over columns of several tables, and these columns ([`Engine::combos_shown`]).
    over_tables: Arc<Vec<(Vec<ColId>, Cond)>>,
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
    /// The variables of the scope that hold a decimal number ([`Bind::D`]), for the same.
    type_decimals: Vec<String>,
    /// An `IF` or a `SWITCH` one of whose results is a decimal number is one, for the same.
    type_branches: bool,
    /// The model has a Currency column.
    has_currency: bool,
    /// What a program over the rows of a table chooses between is given one type (`tables::given_type`), as the plan by blocks,
    /// which asks for it, gives it.
    one_type: bool,
    /// How many of them the query defines, the first ones: a measure sees no other.
    type_defined: usize,
    /// The types of the measures' values told so far, by name and `type_branches` ([`Engine::measure_type`]).
    measure_types: HashMap<(String, bool), Option<DataType>>,
    /// The definitions of the scalar variables, by a name of their own (`preview_eval_vartypes.rs`).
    definitions: HashMap<String, Rc<Expr>>,
    /// The types told of them where types are looked for now, by name and how deep each is read: in
    /// one scope, one way ([`Engine::scoped`], [`Engine::typing`]).
    var_types: HashMap<(String, usize), Option<DataType>>,
    /// The parts of an expression that may still be read for the type looked for now; `None`: none is.
    type_steps: Option<u32>,
    /// The parts of the large definitions kept ([`Engine::keep_definition`]).
    large_kept: usize,
    /// The calculation items the measures are under where types are looked for now
    /// (`preview_eval_calc.rs`).
    under_items: calc::TypeItems,
    /// The rows that the filters across a bridge show, by the table and what they are made of (`preview_eval_together.rs`).
    across_masks: Vec<(u64, Arc<Vec<bool>>)>,
    /// The visual's outer filters (report, page, visual filters and slicers): what
    /// `ALLSELECTED` restores.
    outer: FCtx,
    /// Ambiguous `a/b` fiscal year ends read as day/month.
    day_first: bool,
    work: u64,
    start: Instant,
    /// When it began, what it waited to be loaded included.
    began: Instant,
    /// What the evaluation makes a server grow by.
    watch: bicraft_mem::Watch,
    /// Caps (the preview's by default; `dax.evaluate` sets its own).
    max_time: Duration,
    max_work: u64,
    max_candidates: usize,
    /// Combinations from which a crossing is looked for in the rows whatever that costs, when fewer than are listed.
    many_crossed: Option<usize>,
    /// Tables whose members are listed as another context than that of the values leaves them ([`Engine::combos`]).
    members_of: Option<(Vec<TabId>, Rc<FCtx>)>,
    /// The combinations of the table being listed are the visual's own: past [`Engine::max_candidates`] it is refused.
    list_is_all: bool,
    /// Data types of columns that are not in the model (query `COLUMN` definitions).
    col_types: HashMap<ColId, DataType>,
    /// Iterators and `SUMMARIZECOLUMNS` set the filters `ALLSELECTED` restores (their shadow
    /// filter context): asked where some measure reads them, since each iteration then makes them.
    shadow: bool,
    /// The groups of the grouping about to be evaluated, when they are known (`preview_eval_fewrows.rs`).
    led: Option<storage::fewrows::Led>,
    /// The model's calculation groups.
    groups: Vec<calc::CalcGroup>,
    /// The measures calculation items (or format strings) are evaluated for, innermost last.
    selected: Vec<Rc<MeasureDef>>,
    /// The filters each of them is read under: the other items left to apply to it.
    selected_in: Vec<FCtx>,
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
    /// The measure asked for that the plan by blocks is evaluating, whatever others it reads: named when the time runs out.
    in_measure: Option<Rc<str>>,
    /// The query being evaluated may turn a relationship ([`rels::turns`]).
    query_turns: bool,
    /// Columns whose filters change slowest between the evaluations of this engine (an export's
    /// leading grouping columns, `preview_eval_first.rs`): a grouped aggregation that must move a
    /// filter back to its base moves theirs first, so its cached scan serves the next groups too.
    slow: Vec<ColId>,
    /// The next grouped scan is read one group at a time, none added to another.
    each_alone: bool,
    /// Every measure of the visual being evaluated reads its column under the same filters
    /// (`preview_eval_refold.rs`): a scan by the columns these are on would serve no other.
    one_filter: bool,
    /// The query has one value ([`Engine::one_cell`]): a filter on a column is read with the rows, not
    /// made a grouping of a scan that no other cell reads ([`Engine::filters_alone`]).
    alone: bool,
    /// The columns that the list asked for shows and reads nowhere else (`preview_eval_shownrows.rs`).
    listed: BTreeSet<ColId>,
    /// What orders that list first, a column of the same table.
    listed_by: Option<ColId>,
    /// Those it read so, and how many times (`preview_eval_batch_asread.rs`).
    served: Vec<(ColId, usize)>,
    /// The keys of relationships with tables that the question does not name.
    unled: HashSet<ColId>,
    /// The different filters met on the rows of each small table, and on each column of many codes
    /// (content hashes, at most [`storage::ROW_FILTERS`]): once they are more, a grouped scan by the
    /// table's key or the column serves them all ([`Engine::many_filters`]).
    row_filters: HashMap<(TabId, Option<ColId>), Vec<u64>>,
    /// The rows that hold the last combinations of values filtered by, with their columns
    /// ([`Engine::rows_of_tuples`]), at most [`HELD_TUPLES`].
    tuple_rows: Vec<TupleRows>,
    /// The columns `LOOKUPVALUE` searched, compared as stored (`true`) or by `==`.
    searched: HashMap<(ColId, bool), lookup::Searched>,
    /// What each value of a column finds by `LOOKUPVALUE` ([`Engine::looked_up_all`]).
    looked: HashMap<lookup::Looked, Option<Arc<Vec<u32>>>>,
    /// An export evaluates groups of one table's columns one after another (`preview_eval_first.rs`):
    /// the distinct values of a column in a group's context are read from one scan grouped by
    /// the group's column ([`Engine::values_by_group`]).
    group_values: bool,
    /// The next `SUMMARIZECOLUMNS` is read for its first rows alone: the column that orders them,
    /// whether it is descending, how many ([`Engine::first_rows_of`]).
    first_rows: Option<(ColId, bool, usize)>,
    /// A table is being listed for each of several cells: their distinct values are read from one
    /// scan (`preview_eval_storage.rs`).
    cells_listed: bool,
    /// The codes of grouping columns an export asks for, each column once (`preview_eval_first.rs`):
    /// a grouped scan or grouped distinct values by such a column keep those codes' groups only
    /// ([`storage::Wanted`]).
    wanted: Vec<storage::Wanted>,
    /// The parts of the running `FILTER` conditions that read no row, innermost last
    /// (`preview_eval_once.rs`).
    once: Vec<once::Parts>,
    /// The relations of window functions in order, the last asked last (`preview_eval_arranged.rs`).
    arranged: Vec<window::arranged::Kept>,
    /// The members with a row of a fact, by condition (`preview_eval_absent.rs`).
    with_rows: storage::cells::absent::Met,
    /// The filters over fact tables met (`preview_eval_factrows.rs`).
    facts: factrows::Facts,
    /// What the rows turned into filters share (`preview_eval_onerow.rs`).
    one_row: onerow::Kept,
    /// The filters made of rows that lead to others one to one (`preview_eval_said.rs`).
    said: said::Said,
    /// The parents of the identifiers `PATH` met, by its two columns (`preview_eval_outer.rs`).
    paths: HashMap<(ColId, ColId), Rc<outer::Parents>>,
    /// The rows of an answer that are shown (`max_rows`), where the others need not be held.
    most_rows: Option<usize>,
    /// Where the random numbers of this evaluation are ([`Engine::random`]); 0: none drawn yet.
    drawn: u64,
    /// The values of the measures read by those being evaluated, by filter context
    /// (`preview_eval_shared.rs`), innermost last.
    shared: Vec<shared::Shared>,
    /// The values of the measures read deep below others, by what their filter context holds.
    met: HashMap<shared::Met, (Rc<MeasureDef>, V)>,
    /// How many times the evaluation went on in another part of the stack, and the bytes of these (`preview_eval_stack.rs`).
    stack_levels: usize,
    stack_bytes: usize,
    /// What the calculation items read besides the filter context, once looked into.
    items_told: Option<shared::Told>,
    /// The number of this evaluation, from 1 on: no other has it.
    question: u64,
    /// The last periods whose distinct values or median were found (`preview_eval_running.rs`).
    running: Vec<storage::running::Running>,
    /// Who asked the old evaluator (`preview_eval_entered.rs`).
    entered: entered::Entered,
}

/// An evaluation this long gives back to the system what it freed: giving it back, and asking for as much
/// again, takes some hundredths of that.
const LONG: std::time::Duration = std::time::Duration::from_millis(250);

impl Drop for Engine<'_, '_> {
    /// Hands the storage engine's caches back to the session (for the next query).
    fn drop(&mut self) {
        self.ctx.st.activity.end();
        if let Some(tr) = self.ctx.st.trace.as_mut() {
            tr.evaluated(self.work);
        }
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
            // the first query opened the model, whose weight says where it is counted
            let m = &self.ctx.st.memory;
            if s.res.is_bound() && !s.res.is_in(m.pool()) {
                s.res = m.pool().empty(m.kept_class());
            }
            s.sync_res();
            self.ctx.st.storage = Some(s);
        }
        if let Some(Ok(store)) = &self.ctx.st.store {
            store.forget_blocks();
            store.forget_joins();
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
        if self.began.elapsed() >= LONG || bicraft_mem::is_pressed() {
            bicraft_mem::give_back_everywhere();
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
        Expr::Column { table, name, .. } => match table {
            Some(t) => crate::edit::dax_column(t, name),
            None => crate::edit::dax_measure(name),
        },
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
        "TOTALWTD" => "DATESWTD",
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

/// Whether `RANKX`'s ties (its last argument) leave no place out.
fn dense_ties(args: &[Option<Expr>]) -> Result<bool, Fail> {
    match arg(args, 4).and_then(keyword).as_deref() {
        None | Some("SKIP") => Ok(false),
        Some("DENSE") => Ok(true),
        Some(other) => unsupported(format!("RANKX ties `{other}`")),
    }
}

/// The rank of `x` among `vals` (see `rankx`).
fn ranked_by_value(vals: &[V], x: whole::Place, asc: bool, dense: bool) -> Result<V, Fail> {
    let mut better: Vec<whole::Place> = Vec::new();
    let mut nans = 0usize;
    for w in vals {
        let y = place_of(w)?;
        nans = nans.saturating_add(usize::from(y.0.is_nan()));
        if (asc && y < x) || (!asc && y > x) {
            better.push(y);
        }
    }
    if dense {
        better.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
        better.dedup();
    }
    let more = if asc || dense || better.is_empty() {
        0
    } else {
        nans
    };
    Ok(V::Num(better.len().saturating_add(more) as f64 + 1.0))
}

/// The place of `x` among the values `RANKX` ranks among ([`Engine::rank_values`]).
fn rank_among(ranked: &storage::Ranked, x: whole::Place, asc: bool, dense: bool) -> V {
    V::Num(ranked.better(x, asc, dense) as f64 + 1.0)
}

/// The place of a value among numbers (blank: 0), as `RANKX` ranks it.
fn place_of(v: &V) -> Result<whole::Place, Fail> {
    Ok(match v {
        V::Whole(n) => whole::place(*n),
        V::Cur(n) => currency::place(*n),
        V::Large(n) => currency::wide_place(**n),
        _ => whole::place_f64(num(v)?.unwrap_or(0.0)),
    })
}

/// Functions without an argument whose value is the session's or its reader's, one for a whole question.
fn of_session(up: &str) -> bool {
    matches!(
        up,
        "TODAY"
            | "NOW"
            | "UTCTODAY"
            | "UTCNOW"
            | "USERCULTURE"
            | "USERPRINCIPALNAME"
            | "USERNAME"
            | "CUSTOMDATA"
    )
}

/// `RANDBETWEEN` for the number `random` drawn between 0 and 1.
fn random_between(low: f64, high: f64, random: f64) -> Result<V, Fail> {
    if low.fract() != 0.0 || high.fract() != 0.0 || whole::is_past(low) || whole::is_past(high) {
        return unsupported("RANDBETWEEN() between numbers that are not whole");
    }
    if low > high {
        return dax_error("RANDBETWEEN(): the smallest number is above the largest");
    }
    Ok(V::Num((low + (random * (high - low + 1.0)).floor()).min(high)))
}

fn keyword(e: &Expr) -> Option<String> {
    match e {
        Expr::Name { name, .. } => Some(name.to_ascii_uppercase()),
        _ => None,
    }
}

/// Whether the rows come in descending order as `e`, after a key, says: `DESC`, `FALSE`, `FALSE()` and 0, or
/// `ASC`, `TRUE`, `TRUE()` and another number (<https://learn.microsoft.com/dax/topn-function-dax>; a call is read as
/// the word is by Power BI Desktop 2.161.851.0, 2026-12-29). `None`: it is one more key.
fn descends(e: &Expr) -> Option<bool> {
    match e {
        Expr::Bool { value, .. } => Some(!*value),
        Expr::Number { text, .. } => Some(text.trim().parse::<f64>().is_ok_and(|n| n == 0.0)),
        Expr::Call { name, args, .. } if args.iter().all(Option::is_none) => {
            if name.eq_ignore_ascii_case("TRUE") {
                Some(false)
            } else {
                name.eq_ignore_ascii_case("FALSE").then_some(true)
            }
        }
        _ => match keyword(e)?.as_str() {
            "ASC" => Some(false),
            "DESC" => Some(true),
            _ => None,
        },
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
                        vals: e.vals.row(i).unwrap_or_default(),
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
                    vals: e.vals.subset(picked),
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

/// Takes the columns `hidden` (lower-cased table and name) out of their tables, for which they do not exist
/// then (Microsoft Learn, "Object-level security (OLS) with Power BI"). Their names still lead to them, and reading
/// them says why not. "Relationships that reference a secured column work" (Microsoft Learn, "Object-level security",
/// Restrictions): one by a hidden key reads it through a column of its own, which no name leads to.
fn hide_columns(
    hidden: &[&(String, String)],
    tabs: &mut [TabInfo],
    cols: &mut Vec<ColInfo>,
    rels: &mut [Rel],
) {
    for (table, name) in hidden {
        let Some(t) = tabs.iter_mut().find(|t| t.lower == *table) else {
            continue;
        };
        let named = |c: &ColId| cols.get(*c).is_some_and(|i| i.name.to_lowercase() == *name);
        let Some(at) = t.cols.iter().position(named) else {
            continue;
        };
        let c = t.cols.remove(at);
        if !rels.iter().any(|r| r.from == c || r.to == c) {
            continue;
        }
        let Some(info) = cols.get(c).cloned() else {
            continue;
        };
        let key = cols.len();
        cols.push(ColInfo {
            name: String::new(),
            hidden_key: Some(info.name),
            ..info
        });
        t.cols.insert(at, key);
        for end in rels.iter_mut().flat_map(|r| [&mut r.from, &mut r.to]) {
            if *end == c {
                *end = key;
            }
        }
    }
}

/// A number no evaluation had.
fn next_question() -> u64 {
    static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    LAST.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        .saturating_add(1)
}

impl<'c, 'a> Engine<'c, 'a> {
    /// The evaluator of a visual's values: `ALLSELECTED` inside an iterator restores its rows' filters
    /// over the visual's, as in the query Power BI sends for it.
    fn of_visual(ctx: &'c mut Ctx<'a>) -> Self {
        let mut eng = Engine::new(ctx);
        eng.shadow = eng.measure_facts().allselected;
        eng.outer.visual = true;
        eng
    }

    fn new(ctx: &'c mut Ctx<'a>) -> Self {
        let model: &'a SemanticModel = ctx.model;
        let reg = Registry::of_ctx(ctx);
        CONVERT_LOCALE.with(|c| c.set(reg.locale));
        let mut tabs = reg.tabs.clone();
        let mut cols = reg.cols.clone();
        let mut rels = reg.rels.clone();
        // under View as, the blank rows the roles leave (`preview_eval_rls.rs`) and the columns they hide
        if let Some(sec) = ctx.st.security.as_ref() {
            hide_columns(&sec.unseen_columns(), &mut tabs, &mut cols, &mut rels);
            // (a hidden table lists none; its name still says why it is not read)
            for t in tabs.iter_mut().filter(|t| sec.hides_table(&t.lower)) {
                t.cols.clear();
            }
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
            cols,
            tab_ix: Arc::clone(&reg.tab_ix),
            measure_ix: Arc::clone(&reg.measure_ix),
            col_ix: Arc::clone(&reg.col_ix),
            rels,
            by_keys: false,
            blank_assumed: Vec::new(),
            blank_untold: Vec::new(),
            over_tables: Arc::default(),
            measures: HashMap::new(),
            refs: HashMap::default(),
            group_cols: Vec::new(),
            rolled: Vec::new(),
            type_scope: Vec::new(),
            type_tables: Vec::new(),
            type_decimals: Vec::new(),
            type_branches: false,
            one_type: false,
            has_currency: model
                .tables
                .iter()
                .any(|t| t.columns.iter().any(|c| c.data_type == DataType::Decimal)),
            type_defined: 0,
            measure_types: HashMap::new(),
            definitions: HashMap::new(),
            type_steps: None,
            large_kept: 0,
            var_types: HashMap::new(),
            under_items: calc::TypeItems::default(),
            across_masks: Vec::new(),
            outer: FCtx::default(),
            day_first: reg.day_first,
            work: 0,
            start: Instant::now(),
            began: Instant::now(),
            watch: bicraft_mem::Watch::start(bicraft_mem::Class::Query),
            max_time: max_time(),
            max_work: visual_work(),
            max_candidates: max_candidates(),
            many_crossed: None,
            members_of: None,
            list_is_all: false,
            col_types: HashMap::new(),
            shadow: false,
            led: None,
            // calculation items hold parsed expressions, not shared across threads: per query
            // (a pass over the tables without calculation groups)
            groups: calc::load(model, |t, c| {
                reg.col_ix.get(&(t.to_lowercase(), c.to_lowercase())).copied()
            }),
            selected: Vec::new(),
            selected_in: Vec::new(),
            store: None,
            agg_floor: usize::MAX,
            rels_synced: false,
            mem: mem::QueryMem::default(),
            in_model_measure: 0,
            show_hidden_blank: false,
            in_measure: None,
            query_turns: false,
            slow: Vec::new(),
            each_alone: false,
            one_filter: false,
            alone: false,
            listed: BTreeSet::new(),
            listed_by: None,
            served: Vec::new(),
            unled: HashSet::new(),
            row_filters: HashMap::new(),
            tuple_rows: Vec::new(),
            searched: HashMap::new(),
            looked: HashMap::new(),
            group_values: false,
            first_rows: None,
            cells_listed: false,
            wanted: Vec::new(),
            once: Vec::new(),
            arranged: Vec::new(),
            with_rows: Vec::new(),
            facts: factrows::Facts::default(),
            one_row: onerow::Kept::default(),
            said: said::Said::default(),
            paths: HashMap::new(),
            most_rows: None,
            drawn: 0,
            shared: Vec::new(),
            met: HashMap::new(),
            stack_levels: 0,
            stack_bytes: 0,
            items_told: None,
            question: next_question(),
            running: Vec::new(),
            entered: entered::Entered::default(),
        }
        .with_store()
    }
}

/// Where the measures of each (lower-cased) name are, in model order: (table, measure in it).
type MeasurePlaces = HashMap<String, Vec<(usize, usize)>>;

/// What an evaluation reads of the model's shape (tables, columns, relationships, culture), without data: built once per model and kept by the session for its own model
/// (by model hash: any edit builds it again), instead of once per query, which costs
/// O(model columns) (`docs/dev/storage-engine.md`, "Per-query costs").
pub(super) struct Registry {
    /// The hash of the model it was built from (0: not the session's model).
    model: u64,
    tabs: Vec<TabInfo>,
    cols: Vec<ColInfo>,
    tab_ix: Arc<HashMap<String, TabId>>,
    col_ix: Arc<HashMap<(String, String), ColId>>,
    measure_ix: Arc<MeasurePlaces>,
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
        let mut measure_ix = MeasurePlaces::new();
        for t in &model.tables {
            let ti = tabs.len();
            for (mi, m) in t.measures.iter().enumerate() {
                measure_ix
                    .entry(m.name.to_lowercase())
                    .or_default()
                    .push((ti, mi));
            }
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
                    hidden_key: None,
                    data: None,
                    index: None,
                    nums: None,
                    ranks: None,
                    dates: None,
                    date_codes: None,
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
            let (from_one, to_one) = (
                is(r.from_cardinality.as_deref(), "one"),
                !is(r.to_cardinality.as_deref(), "many"),
            );
            // (a limited one has no side known to be one: no table is expanded by it, and no blank row made)
            let limited = to_one && crate::storage_mode::is_limited(model, r);
            rels.push(Rel {
                from,
                to,
                from_t,
                to_t,
                active: r.is_active,
                dir: if is(r.cross_filtering_behavior.as_deref(), "bothDirections") || limited && from_one {
                    Dir::Both
                } else {
                    Dir::Single
                },
                from_one: from_one && !limited,
                to_one: to_one && !limited,
                limited,
                maps: [None, None],
            });
        }
        // (a culture BIcraft has no data for is taken as day first, as most are)
        let day_first = model
            .culture
            .as_deref()
            .is_some_and(|c| Locale::find(c).is_none_or(Locale::day_first));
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
            measure_ix: Arc::new(measure_ix),
            rels,
            day_first,
            locale,
        }
    }
}

impl<'c, 'a> Engine<'c, 'a> {
    /// Whether `up`, a function of dates, refuses days of column `c` that leave some out ([`breaks_off`]): those that move each
    /// day do where the table of the dates is on the one side of a relationship in use that filters both ways, and only
    /// there (Desktop 2.161.851.0, 2026-12-29, G986). Elsewhere each day is moved by itself.
    fn takes_no_hole(&self, up: &str, c: ColId) -> bool {
        let Some(t) = self.cols.get(c).map(|i| i.table) else {
            return false;
        };
        moves_each_day(up)
            && self.rels.iter().any(|r| {
                let on_one_side = (r.from_t == t && r.from_one) || (r.to_t == t && r.to_one);
                r.active && matches!(r.dir, Dir::Both) && on_one_side
            })
    }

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
        #[cfg(test)]
        if let Some(words) = stopped_here() {
            return unsupported(words);
        }
        if self.start.elapsed() > self.max_time {
            return unsupported(TIME_CAP);
        }
        if self.ctx.s.is_cancelled() {
            return unsupported(crate::CANCELLED);
        }
        self.watch
            .check()
            // (what the others hold is on its way back)
            .or_else(|e| if self.mem.waits() { Ok(()) } else { Err(e) })
            // (or came back between the two looks)
            .or_else(|e| match bicraft_mem::is_first() {
                true => self.watch.room(0).map_err(|_| e),
                false => Err(e),
            })
            .or_else(|e| dax_error(format!("the query's texts and tables are {e}")))
    }

    /// [`Engine::tick`] for `n` rows read by one pass over a table's columns, by blocks: each costs a
    /// fraction of a row the evaluator visits ([`SCANNED_PER_VISIT`]).
    fn tick_scan(&mut self, n: usize) -> Result<(), Fail> {
        self.tick(n.div_ceil(SCANNED_PER_VISIT))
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

    /// The columns whose values a row of `t` holds (all but the row number, and the keys the roles hide).
    fn value_cols(&self, t: TabId) -> Vec<ColId> {
        self.table_cols(t)
            .into_iter()
            .filter(|c| {
                self.cols
                    .get(*c)
                    .is_some_and(|i| !i.row_number && i.hidden_key.is_none())
            })
            .collect()
    }

    /// The table `t` when an import read it and some of its columns may not be ready.
    fn waiting(&mut self, t: TabId) -> Option<&super::store::LiteralTable> {
        // (the rows an import read are the table's from the first question on)
        let name = &self.tabs.get(t)?.name;
        let fetched = &self.ctx.s.read_rows.fetched;
        let held = |name| {
            super::store::model_table(self.ctx.model, name).is_some_and(|t| fetched.has(self.ctx.model, t))
        };
        if self.ctx.s.read_rows.hold_more_than(0, name) || (!fetched.is_empty() && held(name)) {
            self.rows(t).ok()?;
        }
        let (_, table) = self.ctx.st.literal.get(&self.tabs.get(t)?.lower)?;
        let table = table.as_ref().ok()?;
        (!table.waiting.is_empty()).then_some(table)
    }

    /// The column a count of the rows of `t` is asked of, any of them giving the same count: one
    /// already read, else the smallest of those its relationships are by, which a count by groups or under
    /// filters reads too, else the smallest: counting rows does not read a large column nothing else
    /// needs (G776). Once chosen it stays, for the kept counts to be found again.
    fn counted_col(&mut self, t: TabId) -> Option<ColId> {
        if let Some(c) = self.store.as_ref().and_then(|s| s.counted.get(&t)) {
            return Some(*c);
        }
        let mut cols = self.value_cols(t);
        let mut first = cols.first().copied()?;
        let table = self.tabs.get(t)?.name.clone();
        let read = |c: &ColId| self.cols.get(*c).is_some_and(|i| i.data.is_some());
        let c = match cols.iter().copied().find(read) {
            Some(c) => c,
            None => {
                // (nor a calculated one: it may be to compute, and be what asks how many rows there are, or read it)
                let model = super::store::model_table(self.ctx.model, &table);
                let calculated: HashSet<String> = model
                    .iter()
                    .flat_map(|t| &t.columns)
                    .filter(|c| c.expression.is_some())
                    .map(|c| c.name.to_lowercase())
                    .collect();
                if !calculated.is_empty() {
                    cols.retain(|c| {
                        (self.cols.get(*c)).is_some_and(|i| !calculated.contains(&i.name.to_lowercase()))
                    });
                    first = cols.first().copied().unwrap_or(first);
                }
                let stored = self.ctx.stored(&table).ok().flatten();
                let waiting: HashMap<String, (bool, usize)> =
                    self.waiting(t).map_or_else(HashMap::new, |w| {
                        let cost = |c: &super::store::WaitingColumn| (c.ready().is_none(), c.bytes());
                        w.waiting
                            .iter()
                            .map(|(name, c)| (name.clone(), cost(c)))
                            .collect()
                    });
                let key = |c: ColId| self.rels.iter().any(|r| r.active && r.from == c);
                let costs = cols.iter().filter_map(|id| {
                    let name = &self.cols.get(*id)?.name;
                    // (one a role hides is not read, not even to count)
                    let hidden = self.ctx.st.security.as_ref();
                    if hidden.is_some_and(|s| s.check_column(&table, name).is_err()) {
                        return None;
                    }
                    if let Some((unread, bytes)) = waiting.get(&name.to_lowercase()) {
                        return Some(((*unread, !key(*id), *bytes), *id));
                    }
                    let bytes = stored.as_ref()?.column_stored_bytes(&table, name)?;
                    let read = self.ctx.st.has_read(&table, name);
                    Some(((!read, !key(*id), bytes), *id))
                });
                // (the first of equal ones)
                costs.min_by_key(|(cost, _)| *cost).map_or(first, |(_, c)| c)
            }
        };
        if let Some(store) = self.store.as_mut() {
            store.counted.insert(t, c);
        }
        Some(c)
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
                        return Some(V::of_code(&d.values, code));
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

    /// The value `[name]` reads in the innermost row context that has a column of that name: one added
    /// ([`Engine::ext_value`]), or a model column in the rows of a table of the expression, whose other name
    /// (`SELECTCOLUMNS(T, "h", T[g])`) says nothing of the rows that hold `T[g]` further in. A measure of that
    /// name goes before a model column.
    fn named_value(&mut self, name: &str, rc: &[RowB]) -> Option<V> {
        let added = self.ext_value(name, rc);
        if added.is_some() || self.measure_def(None, name).is_some() {
            return added;
        }
        for b in rc.iter().rev() {
            match b {
                RowB::Row { table, .. } => {
                    let cols = self.tabs.get(*table).into_iter().flat_map(|t| &t.cols);
                    let mut named = cols.filter_map(|c| self.cols.get(*c));
                    if named.any(|i| i.name.eq_ignore_ascii_case(name)) {
                        return None;
                    }
                }
                RowB::Tuple { cols, vals } => {
                    let mut named = cols.iter();
                    if let Some(i) = named.position(|c| self.tcol_name(c).eq_ignore_ascii_case(name)) {
                        return Some(vals.get(i).cloned().unwrap_or(V::Blank));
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

    /// Err when the roles hide the column `c` that a name leads to, as for one that does not exist.
    fn shown_to_roles(&self, c: ColId) -> Result<(), Fail> {
        let (Some(sec), Some(info)) = (self.ctx.st.security.as_ref(), self.cols.get(c)) else {
            return Ok(());
        };
        let table = self.tabs.get(info.table).map_or("", |t| &t.name);
        sec.check_column(table, &info.name).map_err(Fail::Miss)
    }

    fn col(&mut self, c: ColId) -> Result<Arc<ColData>, Fail> {
        let Some(info) = self.cols.get(c) else {
            return internal();
        };
        if let Some(d) = &info.data {
            return Ok(Arc::clone(d));
        }
        let (t, name, key) = (info.table, info.name.clone(), info.hidden_key.clone());
        let tname = self.tabs.get(t).map(|t| t.name.clone()).unwrap_or_default();
        if key.is_none() {
            self.shown_to_roles(c)?;
        }
        // a calculation group's rows are its items (never the stored ones)
        let d = match (self.group_col_data(c), key) {
            (Some(d), _) => Arc::new(d?),
            (None, Some(key)) => self.loading(|e| e.ctx.key_column(&tname, &key))?,
            (None, None) => self.loading(|e| e.ctx.column(&tname, &name))?,
        };
        if d.rows() != self.rows(t)? {
            return dax_error(format!("columns of '{tname}' have different lengths"));
        }
        // (a budget would soon take back what takes much of it)
        let cap = self.ctx.st.memory.query_cap();
        if let Some(bytes) = d.values.read_again()
            && cap.is_none_or(|b| bytes <= b / 4)
            && self.keep_soft(&|| "the texts of a column".into(), bytes)
        {
            d.values.keep_read_again();
        }
        if let Some(info) = self.cols.get_mut(c) {
            info.data = Some(Arc::clone(&d));
        }
        Ok(d)
    }

    /// [`Engine::col`] for a query that needs the column's values: those its file has are read now,
    /// their bytes reserved first (counted with the column after the query).
    fn col_values(&mut self, c: ColId) -> Result<Arc<ColData>, Fail> {
        let d = self.col(c)?;
        self.read_values(c, &d)?;
        Ok(d)
    }

    /// Reads the values of `d`, the data of column `c`, when they are not ([`Engine::col_values`]).
    fn read_values(&mut self, c: ColId, d: &ColData) -> Result<(), Fail> {
        let bytes = d.values.unread();
        if bytes == 0 {
            return Ok(());
        }
        let name = self.col_name(c);
        self.keep_charge(&|| format!("the values of the column {name}"), bytes)?;
        self.loading(|_| d.values.read()).map_err(Fail::Miss)
    }

    fn index(&mut self, c: ColId) -> Result<Arc<CodeIndex>, Fail> {
        if let Some(i) = self.cols.get(c).and_then(|i| i.index.clone()) {
            return Ok(i);
        }
        let d = self.col_values(c)?;
        let dv = d.derived.get();
        let mut making = None;
        if dv.index.get().is_none() {
            // part of the column once built (lot 5: reserved first, counted with it after the query)
            let n = d.values.len();
            let what = || "a column's value index".to_string();
            self.keep_charge(&what, CodeIndex::bytes_for(n))?;
            making = Some(self.charge_bytes(
                &what,
                CodeIndex::making_bytes(n).saturating_sub(CodeIndex::bytes_for(n)),
            )?);
            self.tick(n)?;
        }
        // texts keyed as the column stores them (en-US: ASCII case only), so every stored value
        // has its own key: a value looked up (`TREATAS`, a table of values as a filter) finds the
        // stored value it is, as Desktop 2.161.732.0 matched `TREATAS({"ΩMEGA"}, …)` to `Ωmega`
        // only (docs/formats/export-data.md)
        let keys = self.text_keys();
        let index = || Arc::new(CodeIndex::new(&d.values, |v| Key::related(v, &keys)));
        let m = Arc::clone(dv.index.once(index));
        drop(making);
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
            self.read_values(c, &d)?;
            self.keep_charge(&|| "a column's numbers".into(), d.values.len().saturating_mul(16))?;
        }
        let n = Arc::clone(dv.nums.once(|| Arc::new(d.values.each(as_num))));
        if let Some(info) = self.cols.get_mut(c) {
            info.nums = Some(Arc::clone(&n));
        }
        Ok(n)
    }

    /// The rank of each code of column `c`, as `MIN` and `MAX` read them ([`Self::end_table`]).
    fn ranks(&mut self, c: ColId) -> Result<Arc<Vec<u32>>, Fail> {
        if let Some(r) = self.cols.get(c).and_then(|i| i.ranks.clone()) {
            return Ok(r);
        }
        let d = self.col(c)?;
        if d.derived.get().ranks.get().is_none() {
            self.read_values(c, &d)?;
            // the ranks, the codes by rank and the sort's order
            self.keep_charge(
                &|| "a column's sort ranks".into(),
                d.values.len().saturating_mul(16),
            )?;
        }
        let rank = Arc::new(self.end_table(&d).0.clone());
        if let Some(info) = self.cols.get_mut(c) {
            info.ranks = Some(Arc::clone(&rank));
        }
        Ok(rank)
    }

    /// Sorted (day, value) of every non-blank value of a date column: a day with several times of
    /// day has them all.
    fn all_dates(&mut self, c: ColId) -> Result<Arc<Vec<(i64, f64)>>, Fail> {
        if let Some(d) = self.cols.get(c).and_then(|i| i.dates.clone()) {
            return Ok(d);
        }
        let d = self.col_values(c)?;
        // (whether every value is a date: a code then tells one, else its value is made here)
        let mut dates = true;
        let mut out: Vec<(i64, f64, u32)> = Vec::new();
        for (code, v) in (0u32..).zip(d.values.cells()).skip(1) {
            let Some(x) = as_num(&v).filter(|x| x.is_finite() && x.abs() < 3_000_000.0) else {
                continue;
            };
            dates &= matches!(V::of_code(&d.values, code), V::Date(_));
            out.push((x.floor() as i64, x, code));
        }
        out.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then(a.1.partial_cmp(&b.1).unwrap_or(Ordering::Equal))
        });
        let all = out.len();
        out.dedup_by(|a, b| (a.0, a.1) == (b.0, b.1));
        let codes = (dates && all == out.len()).then(|| Arc::new(out.iter().map(|x| x.2).collect()));
        let out: Arc<Vec<(i64, f64)>> = Arc::new(out.into_iter().map(|(day, x, _)| (day, x)).collect());
        if let Some(info) = self.cols.get_mut(c) {
            info.dates = Some(Arc::clone(&out));
            info.date_codes = codes;
        }
        Ok(out)
    }

    /// Looks for several texts among the values of `c` at once, for [`Engine::code_of`].
    fn look_for<'t>(&mut self, c: ColId, texts: impl Iterator<Item = &'t String>) -> Result<(), Fail> {
        // (one more than are looked for so: enough to say they are many)
        let texts: Vec<&str> = texts
            .take(super::store::MOST_SOUGHT.saturating_add(1))
            .map(String::as_str)
            .collect();
        if texts.len() > 1 && texts.len() <= super::store::MOST_SOUGHT {
            let d = self.col_values(c)?;
            if d.derived.get().index.get().is_none() {
                d.look_for(&texts, &self.text_keys());
            }
        }
        Ok(())
    }

    /// Code of a value in a column (`Some(0)`: blank; `None`: not in the column).
    fn code_of(&mut self, c: ColId, v: &V) -> Result<Option<u32>, Fail> {
        let keys = self.text_keys();
        let Some(k) = v.stored_key(&keys) else {
            return Ok(Some(0));
        };
        let d = self.col_values(c)?;
        if let V::Text(text) = v
            && d.derived.get().index.get().is_none()
            && let Some(code) = d.code_of_text(text, &keys)
        {
            return Ok(code);
        }
        let index = self.index(c)?;
        Ok(index.code(&d.values, &k, |v| Key::related(v, &keys)))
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

    /// The binding of a scalar variable: [`Bind::C`] or [`Bind::D`] when its expression reads data.
    fn scalar_bind(&mut self, e: &Expr, s: &Scope) -> Result<Bind, Fail> {
        let v = self.scalar(e, s)?;
        Ok(if reads_data(e, s.env, 0) {
            let unclear = match &v {
                V::Num(x) => x.fract() == 0.0,
                V::Blank => true,
                _ => false,
            };
            if unclear && self.has_currency && self.kind_in(e, (s.rc, Some(s.fc)), s.env) == Some(Kind::Real)
            {
                Bind::D(v)
            } else {
                Bind::C(v)
            }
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

    /// Whether every table is imported: nothing is asked of a source.
    fn all_imported(&self) -> bool {
        self.tabs.iter().all(|t| t.imported || t.query)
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
        let m = self.rel_map_of(&src, &dst)?;
        let m = (m.map, m.unmatched);
        if let Some(s) = self.rels.get_mut(r).and_then(|rel| rel.maps.get_mut(slot)) {
            *s = Some(m.clone());
        }
        Ok(m)
    }

    /// Whether View as hides `t`'s blank row ([`TabInfo::hidden_blank`]).
    fn hides_blank(&self, t: TabId) -> bool {
        self.tabs.get(t).is_some_and(|i| i.hidden_blank)
    }

    /// Whether View as keeps some rows of `t` and no blank row: the facts that match none of them, if there
    /// are any, group under nothing. It asks, never reads what another question has left known.
    fn loses_blank(&mut self, t: TabId) -> Result<bool, Fail> {
        let (Some(info), Some(sec)) = (self.tabs.get(t), self.ctx.st.security.as_ref()) else {
            return Ok(false);
        };
        let whole = matches!(sec.rows_of(&info.lower), Ok(None));
        Ok(!whole && !info.hidden_blank && !self.has_blank_row(t)?)
    }

    /// Whether `t` has a virtual blank row: some relationship where it is the one side, active or
    /// not, has keys on the other side that it does not hold, or a blank row on the other side (its
    /// key is blank: a snowflake's blank row reaches the next table, Power BI Desktop 2.161.851.0,
    /// `tests/dax_related_active`). An inactive one counts because the expanded tables hold it too: a
    /// slicer of a date table offers a blank when some ship dates are blank
    /// (<https://learn.microsoft.com/power-bi/guidance/relationships-active-inactive>). Both sides of
    /// a one-to-one relationship have one when either has (Desktop 2.160).
    fn has_blank_row(&mut self, t: TabId) -> Result<bool, Fail> {
        if self.show_hidden_blank && self.hides_blank(t) {
            return Ok(true);
        }
        if let Some(b) = self.tabs.get(t).and_then(|i| i.blank_row) {
            return Ok(b);
        }
        if self.blank_assumed.contains(&t) {
            return Ok(true);
        }
        // `t`, then the tables whose blank row gives it one
        let mut from = vec![t];
        let mut any = false;
        let mut i = 0;
        while let Some(x) = from.get(i).copied() {
            i = i.saturating_add(1);
            match self.tabs.get(x).and_then(|i| i.blank_row) {
                Some(true) => any = true,
                Some(false) => continue,
                None => any = self.unmatched_keys(x)?,
            }
            if any {
                break;
            }
            for r in &self.rels {
                let next = if r.to_t == x && r.to_one {
                    r.from_t
                } else if r.from_t == x && r.from_one {
                    r.to_t
                } else {
                    continue;
                };
                if !from.contains(&next) {
                    from.push(next);
                }
            }
        }
        if let Some(info) = self.tabs.get_mut(t) {
            info.blank_row = Some(any);
        }
        Ok(any)
    }

    /// Whether the blank row of `t`, which the filters let pass, is one: no table that is the one side of nothing has any.
    /// One that several roles hide still takes the facts without a match, and leads them on.
    fn may_show_blank_row(&mut self, t: TabId) -> Result<bool, Fail> {
        let one = |r: &Rel| r.to_t == t && r.to_one || r.from_t == t && r.from_one;
        if !self.rels.iter().any(one) {
            return Ok(false);
        }
        Ok(self.hides_blank(t) || self.has_blank_row(t)?)
    }

    /// Whether knowing that `t` has a blank row takes keys of a DirectQuery table that is not read yet.
    fn blank_not_told(&self, t: TabId) -> bool {
        let known = |t: TabId| self.tabs.get(t).is_none_or(|t| t.blank_row.is_some());
        let left = |t: TabId| {
            let of = self.tabs.get(t);
            of.is_some_and(|t| !t.imported && !t.query && t.rows.is_none())
        };
        !known(t)
            && self
                .rels
                .iter()
                .any(|r| r.to_t == t && r.to_one && left(r.from_t))
    }

    /// Whether some relationship where `t` is the one side has keys on the other side that it does
    /// not hold, or blank ones. The active ones are read first.
    fn unmatched_keys(&mut self, t: TabId) -> Result<bool, Fail> {
        for active in [true, false] {
            for r in 0..self.rels.len() {
                let Some(rel) = self.rels.get(r).filter(|rel| rel.active == active) else {
                    continue;
                };
                let (own, other, from) = if rel.to_t == t && rel.to_one {
                    (rel.to, rel.from, true)
                } else if rel.from_t == t && rel.from_one {
                    (rel.from, rel.to, false)
                } else {
                    continue;
                };
                let told = match self.keys_unmatched(other, own, active) {
                    Ok(None) => self.has_orphans(r, from),
                    told => told.map(|b| b == Some(true)),
                };
                let unmatched = match told {
                    // (a calculated key that is an error has no value to leave without a match: a question that does not
                    // follow the relationship is not refused for it)
                    Err(e) if !active && no_key(&e) => false,
                    told => told?,
                };
                if unmatched {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Whether a key of column `many` is blank or none of the keys of column `one`, from the distinct
    /// keys their sources tell where [`Engine::by_keys`] asks for them; `None`: the rows tell. Those of
    /// an inactive relationship (not `active`) are asked for too, unless the rows of its many side are here
    /// already: most queries read nothing else of them.
    fn keys_unmatched(&mut self, many: ColId, one: ColId, active: bool) -> Result<Option<bool>, Fail> {
        let live = |eng: &Self, c: ColId| {
            let t = eng.cols.get(c).and_then(|c| eng.tabs.get(c.table));
            t.is_some_and(|t| !t.imported && !t.query)
        };
        let held = |eng: &Self, c: ColId| {
            let t = eng.cols.get(c).and_then(|c| eng.tabs.get(c.table));
            t.is_some_and(|t| eng.ctx.st.literal.contains_key(&t.lower))
        };
        let ask = self.by_keys || !active && !held(self, many);
        if !ask || !(live(self, many) || live(self, one)) {
            return Ok(None);
        }
        let keys = self
            .distinct_keys(many)
            .and_then(|m| Ok((m, self.distinct_keys(one)?)));
        let (many, one) = match keys {
            Err(Fail::Unsupported(_)) if !self.by_keys => return Ok(None),
            keys => keys?,
        };
        Ok(Some(super::dq::unmatched(self.model, &many, &one)))
    }

    /// The distinct values of column `c`, a blank among them: those its source groups for a DirectQuery
    /// table, else those of its rows.
    fn distinct_keys(&mut self, c: ColId) -> Result<Arc<Vec<CellValue>>, Fail> {
        let known = self.cols.get(c).and_then(|c| Some((self.tabs.get(c.table)?, c)));
        let Some((t, col)) = known else {
            return internal();
        };
        if !t.imported {
            let keys = super::dq::distinct_keys(self.ctx.s, self.model, &t.name, &col.name);
            return match keys {
                Some(k) => Ok(k),
                None => unsupported(format!(
                    "the source does not tell the keys '{}'[{}] holds",
                    t.name, col.name
                )),
            };
        }
        let d = self.col(c)?;
        let blank = self.blank_code_kept(&d)?;
        let from = usize::from(!blank);
        Ok(Arc::new(match d.values.in_place() {
            true => {
                let values = d.values.cells().skip(from);
                values.map(std::borrow::Cow::into_owned).collect()
            }
            false => d.values.iter().skip(from).cloned().collect(),
        }))
    }

    fn unique_col(&mut self, t: TabId) -> Result<Option<ColId>, Fail> {
        if let Some(u) = self.tabs.get(t).and_then(|i| i.unique_col) {
            return Ok(u);
        }
        self.rows(t)?;
        let mut found = None;
        // the columns relationships find its rows by first: the others may be long to read
        let mut cols = self.table_cols(t);
        let keys: Vec<ColId> = (self.rels.iter())
            .filter(|r| r.to_t == t && r.to_one)
            .map(|r| r.to)
            .collect();
        cols.sort_by_key(|c| !keys.contains(c));
        for c in cols {
            // (nor is one asked for that a DirectQuery table was read without: what needs every column asks for it)
            if !self.left_at_source(c) && self.row_each(c).unwrap_or(false) {
                found = Some(c);
                break;
            }
        }
        if let Some(info) = self.tabs.get_mut(t) {
            info.unique_col = Some(found);
        }
        Ok(found)
    }

    /// Whether `c` is of a DirectQuery table read without it (`preview_dq.rs`): asking for it reads the table again.
    fn left_at_source(&self, c: ColId) -> bool {
        let Some(info) = self.cols.get(c) else {
            return false;
        };
        let Some(t) = self.tabs.get(info.table) else {
            return false;
        };
        let Some(read) = self.ctx.st.dq_columns.get(&t.lower) else {
            return false;
        };
        let is = |n: &String| n.eq_ignore_ascii_case(&info.name);
        // (a calculated one is not read there)
        !read.iter().any(is)
            && super::store::model_table(self.ctx.model, &t.name)
                .is_some_and(|t| t.columns.iter().any(|c| c.expression.is_none() && is(&c.name)))
    }

    /// Whether each row of its table has a value of `c` that no other row has.
    fn row_each(&mut self, c: ColId) -> Result<bool, Fail> {
        let n = self.rows(self.col_table(c)?)?;
        let d = self.col(c)?;
        // (whether some row is blank is kept by the session: a scan of the rows otherwise)
        Ok(d.values.len() == n.saturating_add(1)
            && !self.blank_code_kept(&d).unwrap_or_else(|_| d.codes.contains(&0)))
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
            let mut own = self.mask_from(fc, t, None, &mut visited, 0)?;
            if let Some(m) = self.across_mask(fc, t)? {
                and_into(&mut own, m.to_vec());
            }
            own.map(Arc::new)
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
        // (the rows of a table that nothing filters are not asked for: its data may not be there)
        let mut acc: Option<Vec<bool>> = None;
        for f in fc.filters.iter().filter(|f| f.table == t) {
            // (made of the rows of a table on the way here, whose own filter says as much)
            if self.is_said(fc, f, |x| x != t && visited.get(x) == Some(&true)) {
                continue;
            }
            let n = self.rows(t)?;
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
            let n = self.rows(t)?;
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
        self.tick_scan(tcd.codes.len())?;
        let mut m = bicraft_scan::mapped(tcd.codes.col_kept(), |c| {
            t_ok.get(c as usize).copied().unwrap_or(false)
        });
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
        let (other_one, t_one, other) = if other_is_from {
            (rel.from_one, rel.to_one, rel.from_t)
        } else {
            (rel.to_one, rel.from_one, rel.to_t)
        };
        let ocd = self.col(oc)?;
        self.tick_scan(ocd.codes.len())?;
        // (a value per row, numbered as the rows come: what the rows say is what the codes do)
        let by_row = ocd.one_each() && !t_one;
        let mut o_ok = vec![false; if by_row { 0 } else { ocd.values.len() }];
        if by_row {
            // (`sub` is read below)
        } else if ocd.one_each() {
            for (ok, kept) in o_ok.iter_mut().skip(1).zip(sub) {
                *ok = *kept;
            }
        } else if let Some(met) = storage::codes_met(&ocd, sub) {
            o_ok = met;
        } else {
            for (row, code) in ocd.codes.iter().enumerate() {
                if sub.get(row).copied().unwrap_or(false)
                    && let Some(s) = o_ok.get_mut(*code as usize)
                {
                    *s = true;
                }
            }
        }
        let mut o_blank = sub.get(ocd.codes.len()).copied().unwrap_or(false);
        if o_blank && t_one && !other_one {
            // (a filter that keeps blanks lets that row pass, whether the table has one or not)
            o_blank = self.may_show_blank_row(other)?;
        }
        // t codes → o codes
        let t2o = self.rel_map(r, !other_is_from)?;
        let t_ok = bicraft_scan::pool::table(t2o.len(), |code| match t2o.get(code) {
            None | Some(&NONE) => other_one && o_blank,
            Some(oc) if by_row => (*oc as usize)
                .checked_sub(1)
                .and_then(|row| sub.get(row).copied())
                .unwrap_or(false),
            Some(oc) => o_ok.get(*oc as usize).copied().unwrap_or(false),
        });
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
            FKind::Codes(_) | FKind::Limits(_) => {
                let Some(c) = f.cols.first().copied() else {
                    return internal();
                };
                let allowed = match &f.kind {
                    FKind::Codes(allowed) => allowed,
                    FKind::Limits(l) => l.codes(),
                    _ => return internal(),
                };
                let d = self.col(c)?;
                self.tick_scan(n)?;
                let mut m = bicraft_scan::mapped_and(d.codes.col(), 1, |code| {
                    allowed.get(code as usize).copied().unwrap_or(false)
                });
                m.resize(n, false);
                m.push(allowed.first().copied().unwrap_or(false));
                Ok(m)
            }
            FKind::Code(x) => {
                let Some(c) = f.cols.first().copied() else {
                    return internal();
                };
                let d = self.col(c)?;
                self.tick_scan(n)?;
                let mut m = bicraft_scan::mapped_and(d.codes.col(), 1, |code| code == *x);
                m.resize(n, false);
                m.push(*x == 0);
                Ok(m)
            }
            FKind::Rows(m) => {
                let mut m = m.as_ref().clone();
                m.resize(n.saturating_add(1), false);
                Ok(m)
            }
            FKind::Row(r) => self.row_mask(f, *r, n),
            FKind::Together(k) => self.together_mask(fc, f.table, k, n),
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
        Ok(V::of_code(&self.col_values(c)?.values, code))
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
                if let ([_], Some(at)) = (lineage.as_slice(), at.first())
                    && let Some(codes) = self.codes_there(rows, *at, first)?
                {
                    return Ok(vec![self.codes_filter(first, &codes)?]);
                }
                if let Some(filters) = self.coded_filters(fc, tab, &lineage)? {
                    return Ok(filters);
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
                        return match self.crossed_filters(&lineage, rows)? {
                            Some(filters) => Ok(filters),
                            None => self.together_filters(fc, &lineage, rows),
                        };
                    }
                }
                if lineage.len() == 1 {
                    // (a few values looked for in a column that nobody numbered yet)
                    if let Some(f) = self.among_as_read(first, rows.iter().filter_map(|r| r.first()))? {
                        return Ok(vec![f]);
                    }
                    let mut codes = Vec::with_capacity(rows.len());
                    let texts = rows.iter().filter_map(|r| match r.first() {
                        Some(V::Text(text)) => Some(text),
                        _ => None,
                    });
                    self.look_for(first, texts)?;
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
                let m = self.rows_of_tuples(t, &lineage, set)?;
                Ok(vec![Filter {
                    table: t,
                    cols: Arc::new(lineage),
                    kind: FKind::Rows(m),
                }])
            }
        }
    }

    /// Which rows of `t` (the last one its blank row) hold one of the combinations `kept` of the
    /// codes of `cols`: read once for the cells that filter by the same ones.
    fn rows_of_tuples(
        &mut self,
        t: TabId,
        cols: &[ColId],
        kept: HashSet<Vec<u32>>,
    ) -> Result<Arc<Vec<bool>>, Fail> {
        let blank = kept.contains(&vec![0; cols.len()]);
        let mut held: Vec<Vec<u32>> = kept.iter().cloned().collect();
        held.sort_unstable();
        let key = (cols.to_vec(), held);
        if let Some((_, m)) = self.tuple_rows.iter().find(|(k, _)| *k == key) {
            return Ok(Arc::clone(m));
        }
        let datas = cols.iter().map(|c| self.col(*c)).collect::<Result<Vec<_>, _>>()?;
        let n = self.rows(t)?;
        self.tick(n.saturating_mul(cols.len()))?;
        // a table of every combination, when it is no larger than the rows
        let all = datas
            .iter()
            .try_fold(1usize, |a, d| a.checked_mul(d.values.len().max(1)));
        let read = match all {
            Some(c) if c <= n.max(1 << 16) => storage::blocks::rows_of_combos(n, &datas, &key.1),
            _ if self.store.is_some() => self.combo_set(cols, &kept)?.and_then(|ids| {
                let read: Vec<_> = datas
                    .iter()
                    .map(|d| comboset::Read::Code(Arc::clone(d), None))
                    .collect();
                ids.rows(n, &read)
            }),
            _ => None,
        };
        let mut m = match read {
            Some(m) => m,
            None => {
                let mut row_key = Vec::with_capacity(datas.len());
                let mut m: Vec<bool> = (0..n)
                    .map(|row| {
                        row_key.clear();
                        row_key.extend(datas.iter().map(|d| d.codes.get(row).unwrap_or(0)));
                        kept.contains(&row_key)
                    })
                    .collect();
                m.push(false);
                m
            }
        };
        if let Some(last) = m.last_mut() {
            *last = blank;
        }
        let m = Arc::new(m);
        self.hold_mask(&m, &move || format!("a filter on the {n} rows of a table"))?;
        if self.tuple_rows.len() >= HELD_TUPLES {
            self.tuple_rows.remove(0);
        }
        self.tuple_rows.push((key, Arc::clone(&m)));
        Ok(m)
    }

    /// The filters of `rows` over the columns `lineage` of several tables when they are every
    /// combination of the rows of each table (`CROSSJOIN`): one filter table for each. `None`:
    /// some combinations are missing.
    fn crossed_filters(&mut self, lineage: &[ColId], rows: &[Vec<V>]) -> Result<Option<Vec<Filter>>, Fail> {
        let mut parts: Vec<(TabId, Vec<usize>)> = Vec::new();
        for (i, c) in lineage.iter().enumerate() {
            let t = self.col_table(*c)?;
            match parts.iter_mut().find(|(p, _)| *p == t) {
                Some((_, at)) => at.push(i),
                None => parts.push((t, vec![i])),
            }
        }
        self.tick(rows.len().saturating_mul(lineage.len()))?;
        let mut whole: HashSet<Vec<u32>> = HashSet::with_capacity(rows.len());
        let mut own: Vec<HashSet<Vec<u32>>> = vec![HashSet::new(); parts.len()];
        let mut kept: Vec<Vec<Vec<V>>> = vec![Vec::new(); parts.len()];
        for r in rows {
            let mut key = Vec::with_capacity(lineage.len());
            for (c, v) in lineage.iter().zip(r) {
                // a value its column does not hold: the row filters as none
                let Some(code) = self.code_of(*c, v)? else {
                    break;
                };
                key.push(code);
            }
            if key.len() < lineage.len() || whole.contains(&key) {
                continue;
            }
            for (((_, at), seen), kept) in parts.iter().zip(&mut own).zip(&mut kept) {
                let part: Vec<u32> = at.iter().filter_map(|i| key.get(*i).copied()).collect();
                if seen.insert(part) {
                    kept.push(at.iter().filter_map(|i| r.get(*i).cloned()).collect());
                }
            }
            whole.insert(key);
        }
        let crossed = own.iter().fold(1usize, |n, s| n.saturating_mul(s.len()));
        if crossed != whole.len() {
            return Ok(None);
        }
        let mut out = Vec::new();
        for ((_, at), kept) in parts.iter().zip(kept) {
            let cols: Vec<TCol> = at
                .iter()
                .filter_map(|i| lineage.get(*i))
                .map(|c| TCol::of(*c))
                .collect();
            out.extend(self.tab_filters(&FCtx::default(), &Tab::tuples(cols, kept))?);
        }
        Ok(Some(out))
    }

    /// What `ALLSELECTED` goes back to in `fc` ([`FCtx::back`]), by the relationships in use there.
    fn back_of(&self, fc: &FCtx) -> FCtx {
        let back = match &fc.back {
            Some(b) => b,
            None if self.outer.visual => &self.outer,
            None => fc,
        };
        FCtx {
            rels: fc.rels.clone(),
            back: None,
            visual: false,
            ..back.child()
        }
    }

    /// Makes ready what `ALLSELECTED` goes back to where `e`, written `text`, or a measure of the model may ask for it: the
    /// expression of a calculated table or column.
    fn ready_to_go_back(&mut self, text: &str, e: &Expr) {
        self.shadow = window::goes_back(text, || vec![e.clone()]) || self.measure_facts().allselected;
    }

    /// Whether no filter of `fc` is of a group or of a row iterated: `ALLSELECTED` takes none away.
    fn all_written(&self, fc: &FCtx) -> bool {
        fc.back.is_none() && !self.outer.visual
    }

    /// What `ALLSELECTED` goes back to in the rows of `t` iterated in `fc`: what it goes back to there, and these rows. Rows
    /// over several tables a filter cannot hold are only told ([`FCtx::untold`]): most
    /// expressions restore nothing.
    fn shadow_of(&mut self, fc: &FCtx, t: &Tab) -> Result<FCtx, Fail> {
        let mut sc = self.back_of(fc);
        match (self.tab_filters(fc, t), t) {
            (Ok(filters), _) => sc.filters.extend(filters),
            (Err(Fail::Unsupported(_)), Tab::Tuples { cols, .. }) => {
                sc.untold.extend(cols.iter().filter_map(|c| c.lin));
            }
            (Err(e), _) => return Err(e),
        }
        Ok(sc)
    }

    /// Refuses `ALLSELECTED` on `cols` (`None`: on everything) when the rows around it could not
    /// be held as filters on them.
    fn check_told(back: &FCtx, cols: Option<&HashSet<ColId>>) -> Result<(), Fail> {
        let untold = &back.untold;
        if cols.map_or(!untold.is_empty(), |set| untold.iter().any(|c| set.contains(c))) {
            return unsupported("ALLSELECTED() inside rows whose columns come from several tables");
        }
        Ok(())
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
            let mut dm = self.propagate(r, true, &sub, n)?;
            // (a row without a partner leads to the blank row of the other table, as any row without a match does, and from
            // there to the blank rows further on: Desktop 2.161.851.0, G893. A filter on a column of its own does not.)
            if self.rels.get(r).is_some_and(|r| r.from_one && r.to_one)
                && dm.get(n) == Some(&false)
                && self
                    .leads(from, vec![r])?
                    .iter()
                    .zip(&sub)
                    .any(|(to, kept)| *kept && *to == NONE)
                && let Some(blank) = dm.last_mut()
            {
                *blank = true;
            }
            masks.insert(d, dm.clone());
            out.push(Filter {
                table: d,
                cols: Arc::new(self.table_cols(d)),
                kind: FKind::Rows(Arc::new(dm)),
            });
        }
        let pair = |r: usize| self.rels.get(r).is_some_and(|r| r.from_one && r.to_one);
        if path.iter().any(|(_, how)| how.is_some_and(|(r, _)| pair(r))) {
            self.note_led(fc, &out);
        }
        let cols = Arc::new(self.table_cols(t));
        out.extend(self.replaceable_links(&path)?.into_iter().map(|l| Filter {
            table: t,
            cols: Arc::clone(&cols),
            kind: FKind::Link(l),
        }));
        Ok(out)
    }

    /// What each row of a table reached through a relationship of its `path` another could replace,
    /// for when another one is active (`USERELATIONSHIP`): the engine keeps the expanded table's
    /// rows as they were made (Power BI Desktop 2.161.851.0, `tests/dax_related_active`).
    fn replaceable_links(
        &mut self,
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
            out.push(Arc::new(Link {
                to: d,
                hops,
                rows: Default::default(),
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
        // (the public page: an error where row-level security is defined for the table it leads to, whichever relationship it
        // names; Desktop 2.161.851.0 too. A figure would come from days, or customers, that the role hides.)
        if let Some(sec) = &self.ctx.st.security {
            for (r, _) in &used {
                let to = self.rels.get(*r).and_then(|r| self.tabs.get(r.to_t));
                if let Some(info) = to
                    && sec.rows_of(&info.lower)?.is_some()
                {
                    return dax_error(
                        "USERELATIONSHIP cannot be used under a role that limits the rows of the table it leads to",
                    );
                }
            }
        }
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
        let made = match l.rows.get() {
            Some(made) => made,
            None => {
                let made = self.rows_via(&l.hops, n)?;
                l.rows.once(|| made)
            }
        };
        let mut m: Vec<bool> = (0..n)
            .map(|i| cur.get(i).copied().unwrap_or(NONE) == made.get(i).copied().unwrap_or(NONE))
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
            FKind::Together(k) => return self.together_left(f, k, removed),
            FKind::Row(r) => return Ok(self.shorter_row(f, *r, |c| removed.contains(c))),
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
        // (the last, the blank row, is blank in every column: the first code of each)
        let set: HashSet<Vec<u32>> = (0..=n)
            .looking()
            .filter(|r| m.get(*r).copied().unwrap_or(false))
            .map(&key)
            .collect();
        let nm: Arc<Vec<bool>> = Arc::new((0..=n).looking().map(|r| set.contains(&key(r))).collect());
        self.note_shorter(&m, &nm);
        Ok(Some(Filter {
            table: f.table,
            cols: Arc::new(keep),
            kind: FKind::Rows(nm),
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
                    if let Some(filters) = self.one_row_filters(fc, *table, *row)? {
                        return Ok(filters);
                    }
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
                        for (r, c) in d.codes.iter().enumerate().looking() {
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
                        for (r, s) in m.iter_mut().enumerate().take(n).looking() {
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
        // (from here on some filters were not written)
        if self.shadow && self.all_written(fc) {
            out.back = Some(Rc::new(self.back_of(fc)));
        }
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
        // (dates imported beside facts queried live are the calendar all the same: the relationship is limited, not the column)
        self.rels
            .iter()
            .any(|r| (r.to == c && (r.to_one || r.limited)) || (r.from == c && r.from_one))
    }

    // --- measures and column references ------------------------------------------------------

    fn measure_def(&mut self, table: Option<&str>, name: &str) -> Option<Rc<MeasureDef>> {
        let lower = name.to_lowercase();
        let key = format!("{}\u{0}{lower}", table.map(str::to_lowercase).unwrap_or_default());
        if let Some(m) = self.measures.get(&key) {
            return m.clone();
        }
        let named = self.measure_ix.get(&lower).map_or(&[][..], Vec::as_slice);
        let found = table
            .and_then(|t| self.table_id(t))
            .and_then(|ti| named.iter().find(|(at, _)| *at == ti))
            .or_else(|| named.first())
            .and_then(|(ti, mi)| {
                let t = self.model.tables.get(*ti)?;
                let m = t.measures.get(*mi)?;
                Some((
                    t.name.clone(),
                    m.name.clone(),
                    m.expression.clone(),
                    (m.format_string.clone(), calc::measure_format_expr(self.model, m)),
                ))
            });
        let unmarked = crate::dax_rename::without_models_mark;
        let def = found
            .filter(|(home, _, _, _)| table.is_none_or(|t| t.to_lowercase() == home.to_lowercase()))
            .map(|(home, name, text, (format, format_expr))| {
                let (expr, diags) =
                    bicraft_dax::parse_expression(&crate::udf::expand_calls(self.model, &text));
                let errors = diags.iter().any(|d| d.severity == bicraft_dax::Severity::Error);
                let at_home = |mut e: Expr| {
                    bicraft_dax::name_home_table(&mut e, &home);
                    e
                };
                // the session's own model has it, unchanged: not a query's `DEFINE MEASURE`
                let in_model = self.ctx.s.model.as_ref().is_some_and(|m| {
                    std::ptr::eq(m, self.model)
                        || m.table(&home).is_some_and(|t| {
                            t.measures.iter().any(|m| {
                                m.name.eq_ignore_ascii_case(&unmarked(&name))
                                    && m.expression == unmarked(&text)
                            })
                        })
                });
                Rc::new(MeasureDef {
                    name,
                    in_model,
                    expr: expr.filter(|_| !errors).map(|e| self.with_variables(at_home(e))),
                    format,
                    format_expr: format_expr.map(at_home),
                    active: Cell::new(0),
                    told: Cell::new(None),
                })
            });
        self.measures.insert(key, def.clone());
        def
    }

    #[track_caller]
    fn eval_measure(&mut self, def: &Rc<MeasureDef>, s: &Scope) -> Result<V, Fail> {
        let door = self.enter();
        let r = self.eval_measure_inside(def, s);
        self.leave(door);
        r
    }

    fn eval_measure_inside(&mut self, def: &Rc<MeasureDef>, s: &Scope) -> Result<V, Fail> {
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
    fn measure_body(&mut self, def: &Rc<MeasureDef>, fc: &FCtx, s: &Scope) -> Result<V, Fail> {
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
        self.measure_once(def, fc, s.mdepth, |eng| eng.measure_value(def, expr, &inner))
    }

    fn measure_value(&mut self, def: &Rc<MeasureDef>, expr: &Expr, inner: &Scope) -> Result<V, Fail> {
        #[cfg(test)]
        shared::RUN.with(|n| n.set(n.get() + 1));
        if def.in_model {
            self.in_model_measure = self.in_model_measure.saturating_add(1);
        }
        let nested = def.active.get();
        if nested == 1
            && let Some(cycle) = self.measure_cycle(def)
        {
            return unsupported(format!("circular dependency: {cycle}"));
        }
        def.active.set(nested.saturating_add(1));
        let v = self.roomy(|eng| eng.scalar_of(expr, inner));
        def.active.set(nested);
        if def.in_model {
            self.in_model_measure = self.in_model_measure.saturating_sub(1);
        }
        v.map_err(|e| match e {
            // a budget runs out in whichever measure is read last: the one the visual or query
            // asked for spent it
            Fail::Unsupported(r) if timed_out(&r) || r.ends_with(WORK_CAP) => {
                let cap = if timed_out(&r) { TIME_CAP } else { WORK_CAP };
                Fail::Unsupported(format!("measure [{}]: {cap}", def.name))
            }
            Fail::Unsupported(r) if !r.starts_with("measure [") => {
                Fail::Unsupported(format!("measure [{}]: {r}", def.name))
            }
            Fail::Dax(e) => Fail::Dax(e.within(super::Culprit::Measure, &def.name)),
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
                            let named =
                                |c: &ColId| self.cols.get(*c).is_some_and(|i| i.name.to_lowercase() == lower);
                            // (one the roles hide is found too, for its reading to say so)
                            let hidden = || self.col_id(&self.tabs.get(*table)?.name, name);
                            if let Some(c) = self.table_cols(*table).into_iter().find(named).or_else(hidden) {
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
                    return Ok(V::of_code(&d.values, code));
                }
                RowB::Tuple { cols, vals } => {
                    if let Some(i) = lineage_at(cols, c) {
                        return Ok(vals.get(i).cloned().unwrap_or(V::Blank));
                    }
                }
                RowB::Row { .. } => {}
            }
        }
        Err(self.without_a_row(c))
    }

    /// The error of the column `c` read where no row is around.
    fn without_a_row(&self, c: ColId) -> Fail {
        Fail::dax(format!(
            "a single value for column {} cannot be determined (no row context)",
            self.col_name(c)
        ))
    }

    // --- scalar expressions -------------------------------------------------------------------

    #[track_caller]
    fn scalar(&mut self, e: &Expr, s: &Scope) -> Result<V, Fail> {
        let door = self.enter();
        let r = self.scalar_inside(e, s);
        self.leave(door);
        r
    }

    fn scalar_inside(&mut self, e: &Expr, s: &Scope) -> Result<V, Fail> {
        match e {
            // (they hold no expression; the one of a measure looks at the stack itself)
            Expr::Number { .. }
            | Expr::Str { .. }
            | Expr::Bool { .. }
            | Expr::Name { .. }
            | Expr::Column { .. } => self.scalar_of(e, s),
            _ => self.roomy(|eng| eng.scalar_of(e, s)),
        }
    }

    fn scalar_of(&mut self, e: &Expr, s: &Scope) -> Result<V, Fail> {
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
            Expr::Date { serial, .. } => Ok(V::Date(*serial)),
            Expr::Bool { value, .. } => Ok(V::Bool(*value)),
            Expr::Name { name, .. } => {
                let lower = name.to_lowercase();
                match s.env.iter().rev().find(|(n, _)| *n == lower) {
                    Some((_, Bind::S(v) | Bind::C(v) | Bind::D(v))) => Ok(v.clone()),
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
                    && let Some(v) = self.named_value(name, s.rc)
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
            Expr::Chain { ops, operands, span } => self.chain(ops, operands, *span, &s),
            Expr::Var { bindings, body, .. } => {
                let mut env = s.env.clone();
                for b in bindings {
                    let filled = self.listed_in_a_filter(&b.name, &b.value, &Scope { env: &env, ..s });
                    env.extend(filled);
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
                Ok(V::Bool(holds(op, compare_vals(self.lang, &a, &b)?)))
            }
            _ => {
                let a = self.scalar(lhs, s)?;
                let b = self.scalar(rhs, s)?;
                arith(op, &a, &b, |left| {
                    self.kind_in(if left { lhs } else { rhs }, (s.rc, Some(s.fc)), s.env)
                })
            }
        }
    }

    /// An [`Expr::Chain`], from left to right: each operator as [`Engine::binary`] evaluates it,
    /// with the value of the ones before it on its left.
    fn chain(
        &mut self,
        ops: &[&'static str],
        operands: &[Expr],
        span: bicraft_dax::Span,
        s: &Scope,
    ) -> Result<V, Fail> {
        let (Some(op), [first, second, rest @ ..]) = (ops.first(), operands) else {
            return unsupported("a chain without an operator");
        };
        let mut v = self.binary(op, first, second, s)?;
        // the type of what stands before an operator, told as far as it was asked for
        let mut types = tables::ChainType::default();
        for (i, (op, rhs)) in ops.iter().skip(1).zip(rest).enumerate() {
            // a comparison's value is a boolean
            if let V::Bool(value) = v
                && matches!(*op, "IN" | "=" | "==" | "<>" | "<" | "<=" | ">" | ">=")
            {
                v = self.binary(op, &Expr::Bool { value, span }, rhs, s)?;
                continue;
            }
            let b = self.scalar(rhs, s)?;
            v = arith(op, &v, &b, |left| {
                if left {
                    self.kind_of_chain(
                        (ops, operands),
                        i.saturating_add(2),
                        &mut types,
                        (s.rc, Some(s.fc)),
                        s.env,
                    )
                } else {
                    self.kind_in(rhs, (s.rc, Some(s.fc)), s.env)
                }
            })?;
        }
        Ok(v)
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
                    .looking()
                    .map(|(i, r)| {
                        let mut vals: Vec<V> = datas
                            .iter()
                            .map(|d| {
                                let code = d.codes.get(*r as usize).unwrap_or(0);
                                V::of_code(&d.values, code)
                            })
                            .collect();
                        if let Some(e) = ext {
                            vals.extend(e.vals.row(i).unwrap_or_default());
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

    /// Counts `width` values for each row of `t` against the query's cap while they are read.
    fn charge_values(&mut self, t: &Tab, width: usize) -> Result<mem::Charge, Fail> {
        let name = match t {
            Tab::Rows { table, .. } if self.mem.on() => {
                self.tabs.get(*table).map(|t| t.name.clone()).unwrap_or_default()
            }
            _ => String::new(),
        };
        let n = t.len();
        let what = move || format!("the {n} rows of '{name}' as values");
        self.charge_bytes(&what, n.saturating_mul(mem::row_bytes(width)))
    }

    /// The values of one column of `t`, by its position among [`Engine::tab_cols`], without those
    /// of the others (a table of hundreds of columns grouped by one).
    fn tab_column(&mut self, t: &Tab, pos: usize) -> Result<Vec<V>, Fail> {
        self.tick(t.len())?;
        Ok(match t {
            // (held by column: no row is made)
            Tab::Tuples { rows, .. } => rows.vals(pos).to_vec(),
            Tab::Rows { table, rows, ext } => {
                let own = self.value_cols(*table);
                match (own.get(pos).copied(), ext) {
                    (Some(c), _) => self.column_of_rows(c, rows)?,
                    (None, Some(e)) => {
                        let p = pos.saturating_sub(own.len());
                        e.vals.vals(p).to_vec()
                    }
                    (None, None) => vec![V::Blank; rows.len()],
                }
            }
        })
    }

    /// The position of the column of the values `t` that `e` alone is.
    fn column_at(&mut self, t: &Tab, e: &Expr) -> Option<usize> {
        let (
            Tab::Tuples {
                cols, levels: None, ..
            },
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            },
        ) = (t, e)
        else {
            return None;
        };
        if self.store.is_none() || self.measure_def(table.as_deref(), name).is_some() {
            return None;
        }
        let of = match table {
            Some(t) => Some(self.col_id(t, name)?),
            None => None,
        };
        let is = |c: &TCol| match of {
            Some(of) => c.lin == Some(of),
            None => self.tcol_name(c).eq_ignore_ascii_case(name),
        };
        let mut found = cols.iter().enumerate().filter(|(_, c)| is(c)).map(|(i, _)| i);
        found.next().filter(|_| found.next().is_none())
    }

    /// The values of the column `c` in the rows `rows` of its table.
    fn column_of_rows(&mut self, c: ColId, rows: &[u32]) -> Result<Vec<V>, Fail> {
        let d = self.col(c)?;
        // (numbers on a line over their data ids need no code)
        if rows.len() < d.codes.len()
            && let Some(value) = d.by_id()
        {
            return Ok(rows.iter().map(|r| V::of_cell(&value(*r as usize))).collect());
        }
        if rows.len() < d.values.len() {
            // (only theirs, of a column that may hold millions)
            let codes = rows
                .iter()
                .map(|r| d.codes.get(*r as usize).unwrap_or(0) as usize);
            d.values.ready_for(codes);
            let value = |r: &u32| V::of_code(&d.values, d.codes.get(*r as usize).unwrap_or(0));
            return Ok(rows.iter().map(value).collect());
        }
        let value = |r: &u32| {
            let code = d.codes.get(*r as usize).unwrap_or(0);
            match d.values.in_place() {
                true => V::of_code(&d.values, code),
                false => d.values.get(code as usize).map_or(V::Blank, V::of_cell),
            }
        };
        Ok(rows.iter().map(value).collect())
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
            // (EVALUATEANDLOG gives what it is given)
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("EVALUATEANDLOG") => {
                arg(args, 0).is_some_and(|a| self.is_table_expr(a, env))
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
                // (a measure's and a calculated column's name their table, `name_home_table`)
                if args.iter().all(Option::is_none) {
                    return unsupported(
                        "COUNTROWS() without a table, outside a measure or a calculated column",
                    );
                }
                // the rows of a table just imported are counted: no column of it has to be ready
                if s.fc.filters.is_empty()
                    && let Some(Expr::Name { name, .. }) = arg(args, 0)
                    && !s.env.iter().any(|(n, _)| n.eq_ignore_ascii_case(name))
                    && let Some(t) = self.table_id(name)
                    && self.waiting(t).is_some()
                {
                    let rows = self.rows(t)?;
                    return Ok(if rows == 0 { V::Blank } else { V::Num(rows as f64) });
                }
                if self.store.is_some()
                    && let Some(Expr::Name { name, .. }) = arg(args, 0)
                    && !s.env.iter().any(|(n, _)| n.eq_ignore_ascii_case(name))
                    && let Some(t) = self.table_id(name)
                    && let Some(c) = self.counted_col(t)
                    && self.col(c).is_ok()
                {
                    return self.aggregate(Agg::CountRows, c, s.fc);
                }
                if let Some((env, args)) = self.listed_args(&up, args, s) {
                    return self.call(e, name, &args, &Scope { env: &env, ..*s });
                }
                if let Some(v) = self.count_values(need(args, 0, &up)?, s)? {
                    return Ok(v);
                }
                if let Some(of) = arg(args, 0)
                    && let Some((of, _)) = self.behind_columns(of, None, s)
                {
                    return self.call(e, name, &[Some(of)], s);
                }
                if let Some(v) = self.count_grouping(need(args, 0, &up)?, s)? {
                    return Ok(v);
                }
                if let Some((t, fc)) = self.kept_context(need(args, 0, &up)?, s)?
                    && let Some(c) = self.counted_col(t)
                {
                    return self.aggregate(Agg::CountRows, c, &fc);
                }
                if let Some(v) = self.per_context("COUNTROWS", args, s)? {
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
                if let Some((env, args)) = self.listed_args(&up, args, s) {
                    return self.call(e, name, &args, &Scope { env: &env, ..*s });
                }
                let (src, body) = (need(args, 0, &up)?, need(args, 1, &up)?);
                if let Some((src, Some(body))) = self.behind_columns(src, Some(body), s) {
                    return self.call(e, name, &[Some(src), Some(body)], s);
                }
                let f = up.as_str();
                if let Some(v) = self.iterate_table(f, src, body, s)? {
                    return Ok(v);
                }
                if let Some(v) = self.per_context(f, args, s)? {
                    return Ok(v);
                }
                let t = self.table(src, s)?;
                let bound = self.bind_outer(&t, body, s);
                let (s, body) = match &bound {
                    Some((env, body)) => (&Scope { env, ..*s }, body),
                    None => (s, body),
                };
                let t = self.level_view_of(t, &[body])?;
                if let Some(v) = self.iterate_by_codes(f, &t, src, body, s)? {
                    return Ok(v);
                }
                let vals = self.each(&t, body, s)?;
                self.iterate_agg(f, vals, (src, body), s.env)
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
            // outside SUMMARIZECOLUMNS (which reads it), IGNORE is its argument; EVALUATEANDLOG is its
            // own everywhere: the trace event it also makes in the engine is of no use here
            "IGNORE" | "EVALUATEANDLOG" => self.scalar(need(args, 0, &up)?, s),
            "RAND" => Ok(V::Num(self.random())),
            "RANDBETWEEN" => {
                let low = num(&self.scalar(need(args, 0, &up)?, s)?)?.unwrap_or(0.0);
                let high = num(&self.scalar(need(args, 1, &up)?, s)?)?.unwrap_or(0.0);
                random_between(low, high, self.random())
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
                Err(self.not_a_subtotal(c))
            }
            "ISEMPTY" => Ok(V::Bool(self.table(need(args, 0, &up)?, s)?.len() == 0)),
            "SELECTEDMEASURE"
            | "SELECTEDMEASURENAME"
            | "ISSELECTEDMEASURE"
            | "SELECTEDMEASUREFORMATSTRING" => self.selected_measure(&up, args, s),
            "RELATED" => self.related(need(args, 0, &up)?, s),
            "NAMEOF" => self.nameof(args, s),
            _ if values::handles(&up, n) => values::function(self, &up, args, s),
            _ if window::handles_scalar(&up) => self.window_scalar(&up, args, s),
            _ if outer::handles(&up) => self.outer_function(&up, args, s),
            "XNPV" | "XIRR" => self.cash_flows(&up, args, s),
            _ if described::handles_text(&up) => self.table_as_text(&up, args, s),
            _ if more::handles(&up) => self.more_function(&up, args, s),
            _ if is_table_function(&up) => {
                let t = self.table(e, s)?;
                self.tab_scalar(&t)
            }
            _ => unsupported(format!("{up}() is not evaluated by the preview")),
        }
    }

    /// A function of [`of_session`].
    fn session_value(&mut self, up: &str) -> Result<V, Fail> {
        let limits = &self.ctx.limits;
        if matches!(up, "TODAY" | "NOW" | "UTCTODAY" | "UTCNOW") {
            self.ctx.note_clock(matches!(up, "NOW" | "UTCNOW"));
        }
        match up {
            // The session's clock: `as_of`, else the system clock. Desktop's TODAY()/NOW() are
            // the machine's local time, UTCTODAY()/UTCNOW() UTC (Desktop 2.159); the offset
            // between them is the caller's `utc_offset_minutes` (0 by default).
            "TODAY" => Ok(V::Date(limits.now.floor())),
            "NOW" => Ok(V::Date(limits.now)),
            "UTCTODAY" => Ok(V::Date((limits.now - limits.utc_offset).floor())),
            "UTCNOW" => Ok(V::Date(limits.now - limits.utc_offset)),
            "USERCULTURE" => self.user_culture(),
            // the text a server gives its reader; blank when the connection gives none (Microsoft
            // Learn, "CUSTOMDATA")
            "CUSTOMDATA" => Ok(match self.ctx.st.who().1 {
                Some(d) => V::Text(d),
                None => V::Blank,
            }),
            // View as's "Other user" (empty without one); outside View as there is no user
            _ => match self.ctx.st.who().0 {
                Some(u) => Ok(V::Text(u)),
                None => unsupported(format!(
                    "{up}() has no signed-in user here: use View as with Other user"
                )),
            },
        }
    }

    /// A random number above 0 and below 1, another one at each call (`RAND`): SplitMix64, from the
    /// time of the evaluation and how many came before it.
    fn random(&mut self) -> f64 {
        static SEEDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        const STEP: u64 = 0x9E37_79B9_7F4A_7C15;
        if self.drawn == 0 {
            let n = SEEDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.drawn = self.ctx.limits.now.to_bits() ^ n.wrapping_mul(STEP);
        }
        self.drawn = self.drawn.wrapping_add(STEP);
        let mut x = self.drawn;
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((x ^ (x >> 31)) >> 12) as f64 / (1u64 << 52) as f64 + f64::EPSILON / 2.0
    }

    /// The values `a` and `b` of the first two arguments of a function as whole numbers (blank: 0),
    /// when a double may not hold one of them and the other is whole too.
    fn whole_args(&mut self, a: &V, b: &V, args: &[Option<Expr>], s: &Scope) -> Option<(i64, i64)> {
        // (an `IF` of a decimal and a whole number gives decimal numbers, whichever it takes)
        whole_pair(a, b, |left| {
            let e = arg(args, usize::from(!left))?;
            let kind = self.kind_in(e, (s.rc, Some(s.fc)), s.env)?;
            Some(kind == Kind::Int)
        })
    }

    fn day_arg(&mut self, e: &Expr, s: &Scope) -> Result<Option<i64>, Fail> {
        day_of(&self.scalar(e, s)?)
    }

    /// `DATEDIFF(start, end, interval)` ([`date_diff`]).
    fn int_arg(&mut self, e: &Expr, s: &Scope) -> Result<i64, Fail> {
        shift_of(&self.scalar(e, s)?)
    }

    /// Evaluates `body` for each row of `t` (row context added).
    #[track_caller]
    fn each(&mut self, t: &Tab, body: &Expr, s: &Scope) -> Result<Vec<V>, Fail> {
        let door = self.enter();
        let r = self.each_inside(t, body, s);
        self.leave(door);
        r
    }

    fn each_inside(&mut self, t: &Tab, body: &Expr, s: &Scope) -> Result<Vec<V>, Fail> {
        if let Some(v) = self.each_direct(t, body, s)? {
            return Ok(v);
        }
        // a column of the rows
        if let Tab::Rows {
            table,
            rows,
            ext: None,
        } = t
            && self.store.is_some()
            && let Some(c) = self.own_column(body, *table)
        {
            self.tick(rows.len())?;
            return self.column_of_rows(c, rows);
        }
        if let Some(at) = self.column_at(t, body) {
            return self.tab_column(t, at);
        }
        if let Some(v) = self.each_by_codes(t, body, s)? {
            return Ok(v);
        }
        self.each_row(t, body, s)
    }

    /// `body` in each row of `t`, by the evaluator. The filters `ALLSELECTED` would restore there (the
    /// rows iterated, spread over the tables they reach) are made only for a body that may read them:
    /// a measure with `ALLSELECTED` anywhere in the model does not slow the others.
    #[track_caller]
    fn each_scalar(&mut self, t: &Tab, body: &Expr, s: &Scope) -> Result<Vec<V>, Fail> {
        let door = self.enter();
        let r = self.each_scalar_inside(t, body, s);
        self.leave(door);
        r
    }

    fn each_scalar_inside(&mut self, t: &Tab, body: &Expr, s: &Scope) -> Result<Vec<V>, Fail> {
        let shadow = self.shadow;
        // (a variable not evaluated yet, a calculation item: not looked into)
        let hidden = !self.groups.is_empty() || s.env.iter().any(|(_, b)| matches!(b, Bind::L(_)));
        self.shadow = shadow && (hidden || self.reads_shown(body, 0, &mut HashSet::new()));
        let v = self.each_with(t, s, |eng, inner| eng.scalar(body, inner));
        self.shadow = shadow;
        v
    }

    /// Whether `e` may read the rows shown around it, by itself or by a measure: `ALLSELECTED`, and the
    /// window functions, whose relation is `ALLSELECTED` by default.
    fn reads_shown(&mut self, e: &Expr, depth: usize, seen: &mut HashSet<String>) -> bool {
        if depth > MAX_EXPR_DEPTH {
            return true;
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Call { name, .. }
                if [
                    "ALLSELECTED",
                    "INDEX",
                    "OFFSET",
                    "WINDOW",
                    "RANK",
                    "ROWNUMBER",
                    "DETAILROWS",
                ]
                .iter()
                .any(|f| name.eq_ignore_ascii_case(f)) =>
            {
                true
            }
            Expr::Column { table, name, .. } => match self.measure_def(table.as_deref(), name) {
                Some(def) if seen.insert(def.name.to_lowercase()) => match &def.expr {
                    Some(body) => self.reads_shown(body, d, seen),
                    None => true,
                },
                _ => false,
            },
            _ => once::inside(e).into_iter().any(|x| self.reads_shown(x, d, seen)),
        }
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
        self.trace_one_by_one(t.len());
        // (what `ALLSELECTED` goes back to: the iterated rows in the place of the row)
        let own = if self.shadow {
            #[cfg(test)]
            SHADOWS.with(|c| c.set(c.get().saturating_add(1)));
            // rows without model lineage (GENERATESERIES, CALENDAR…) filter nothing
            let lineage = match t {
                Tab::Rows { .. } => true,
                Tab::Tuples { cols, .. } => cols.iter().any(|c| c.lin.is_some()),
            };
            match lineage {
                true => Some(s.fc.going_back_to(self.shadow_of(s.fc, t)?)),
                false => None,
            }
        } else {
            None
        };
        let fc = own.as_ref().unwrap_or(s.fc);
        let parts = self.parts_under(s.fc, fc);
        let mut failed = None;
        for i in 0..t.len() {
            let pushed = push_row(t, i, &mut rc);
            let inner = Scope { rc: &rc, fc, ..*s };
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
        if parts {
            self.parts_under(fc, s.fc);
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
        let keys = joined_order(args);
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
        let descending: Vec<bool> = keys.iter().map(|(_, desc)| *desc).collect();
        self.joined(&rows, &descending, &delim)
    }

    /// The values of `rows` in the order of their keys, each descending or not, `delim` between them.
    fn joined(&self, rows: &[(V, Vec<V>)], keys: &[bool], delim: &str) -> Result<V, Fail> {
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
                    for (j, desc) in keys.iter().enumerate() {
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
                        // (a blank ties with a zero, and comes before it: G942)
                        let o = o.then_with(|| y.is_blank().cmp(&x.is_blank()));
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
                out.push_str(delim);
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

    /// `RANKX`: one more than the values before that of the row. NaN is before none and none before it, but from the
    /// greatest down it is counted before a number that another one precedes (Power BI Desktop 2.161.851.0, 2026-12-29:
    /// NaN, 2, 1 and 0.5 are 1, 1, 3 and 4; the other direction and `DENSE` were not asked).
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
        let dense = dense_ties(args)?;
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
        ranked_by_value(&vals, x, asc, dense)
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
        // (as in `CALCULATE`: the rows around became filters, which a measure does not turn a second time)
        let inner = Scope {
            fc: &fc,
            rc: &[],
            ..*s
        };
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
                    Ok(V::of_code(&d.values, code))
                }
                None => Ok(V::Blank),
            };
        }
        Err(self.unrelated(c))
    }

    /// The error of `ISSUBTOTAL(c)` elsewhere than in a row of the groups of a `SUMMARIZE` by `c`.
    fn not_a_subtotal(&self, c: ColId) -> Fail {
        Fail::dax(format!(
            "ISSUBTOTAL() can only be used in an expression of SUMMARIZE(), on one of its group-by columns ({})",
            self.col_name(c)
        ))
    }

    /// The error of `RELATED(c)` where no row leads to the table of `c`.
    fn unrelated(&self, c: ColId) -> Fail {
        let limited = self.col_table(c).is_ok_and(|t| {
            let of = |r: &Rel| r.limited && (r.to_t == t || r.from_t == t);
            self.rels.iter().any(of)
        });
        Fail::dax(format!(
            "RELATED({}) needs a row context of a related table{}",
            self.col_name(c),
            if limited {
                ": the relationship is limited, its tables being of two sources (or one Import and the other DirectQuery); \
                 LOOKUPVALUE reads the value, or the Dual storage mode makes it regular"
            } else {
                ""
            }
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
        self.trace_one_by_one(d.codes.len());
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
                    .map_or(V::Blank, |code| V::of_code(&d.values, code))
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
                best.and_then(|(_, code)| u32::try_from(code).ok())
                    .map_or(V::Blank, |code| V::of_code(&d.values, code))
            }
            Agg::Sum
            | Agg::Avg
            | Agg::StdDev
            | Agg::Var
            | Agg::StdDevP
            | Agg::VarP
            | Agg::Median
            | Agg::Percentile(_) => {
                let nums = self.spread_nums(agg, c, d)?;
                spread(agg, d, nums.as_deref().map(Vec::as_slice), held_codes(counts))?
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
        if d.kinds().0 && !matches!(agg, Agg::Percentile(_)) {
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
    #[track_caller]
    fn calc_ctx_with(&mut self, filters: &[&Expr], tabs: Vec<Tab>, s: &Scope) -> Result<FCtx, Fail> {
        let door = self.enter();
        let r = self.calc_ctx_with_inside(filters, tabs, s);
        self.leave(door);
        r
    }

    fn calc_ctx_with_inside(&mut self, filters: &[&Expr], tabs: Vec<Tab>, s: &Scope) -> Result<FCtx, Fail> {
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
        // (what is set and taken away here is so in what `ALLSELECTED` goes back to)
        let back = match self.shadow && !(self.all_written(s.fc) && s.rc.is_empty()) {
            true => {
                let written = effects.iter().filter(|e| !matches!(e, ArgEff::Back(..)));
                let written: Vec<ArgEff> = written.cloned().collect();
                let back = self.back_of(s.fc);
                Some(match written.is_empty() {
                    true => back,
                    false => self.with_effects(written, back)?,
                })
            }
            false => None,
        };
        let fc = if s.rc.is_empty() {
            s.fc.child()
        } else {
            self.transitioned(s.fc, s.rc)?
        };
        let mut fc = self.with_effects(effects, fc)?;
        if let Some(back) = back {
            fc.back = Some(Rc::new(back));
        }
        Ok(fc)
    }

    fn filter_arg(&mut self, e: &Expr, s: &Scope, keep: bool, out: &mut Vec<ArgEff>) -> Result<(), Fail> {
        if let Expr::Call { name, args, .. } = e
            && name.eq_ignore_ascii_case("KEEPFILTERS")
        {
            return self.filter_arg(need(args, 0, "KEEPFILTERS")?, s, true, out);
        }
        if self.modifier(e, (s.fc, s.rc), out)? {
            return Ok(());
        }
        // a calendar-based time intelligence function (`preview_eval_calendar.rs`)
        if self.calendar_filter(e, s, keep, out)? {
            return Ok(());
        }
        // a filter over one column's values, or a fact table's rows: straight from its codes when
        // it compiles
        let compiled = self.ready_filters(e, s)?;
        let filters = match compiled {
            Some(f) => f,
            None => {
                let tab = if self.is_table_expr(e, s.env) {
                    self.table(e, s)?
                } else {
                    self.predicate_table(e, s)?
                };
                match self
                    .rels_of_rows(e, s, 0)
                    .filter(|_| matches!(tab, Tab::Rows { .. }))
                {
                    Some(rels) => {
                        let there = FCtx { rels, ..s.fc.child() };
                        self.tab_filters(&there, &tab)?
                    }
                    None => self.tab_filters(s.fc, &tab)?,
                }
            }
        };
        out.push(self.set_effect(filters, keep));
        Ok(())
    }

    /// Whether a filter argument is being evaluated where roles hide a blank member of a table.
    fn hidden_are_there(&self) -> bool {
        self.show_hidden_blank && self.tabs.iter().any(|t| t.hidden_blank)
    }

    /// The table `e` of the variable `name` as a filter argument reads it, to stand before the variable: with the blank members that roles hide, as the same table
    /// written there has them (Desktop 2.160, `CALCULATE([Total], VALUES(Region[Region]))` of `tests/dax_rls`; G934). `None`: no
    /// table, or as elsewhere.
    pub(super) fn listed_in_a_filter(&mut self, name: &str, e: &Expr, s: &Scope) -> Option<(String, Bind)> {
        if self.show_hidden_blank
            || !self.tabs.iter().any(|t| t.hidden_blank)
            || !self.is_table_expr(e, s.env)
        {
            return None;
        }
        self.show_hidden_blank = true;
        let made = self.table(e, s);
        self.show_hidden_blank = false;
        // (its error is told where it is evaluated for itself)
        made.ok().map(|t| (in_a_filter(name), Bind::T(t)))
    }

    /// What [`Engine::listed_in_a_filter`] gave for the variable `name`, in a filter argument.
    fn held_for_a_filter(&self, name: &str, env: &Env) -> Option<Tab> {
        if !self.hidden_are_there() {
            return None;
        }
        let lower = name.to_lowercase();
        let at = env.iter().rposition(|(n, _)| *n == lower)?;
        match env.get(at.checked_sub(1)?) {
            Some((n, Bind::T(t))) if *n == in_a_filter(name) => Some(t.clone()),
            _ => None,
        }
    }

    /// The filters of a query variable not evaluated yet, Desktop's `VAR __DS0FilterTable = FILTER(…)`, made without its rows
    /// in the context it is defined in; `None`: `e` is none, or needs them.
    fn waiting_filters(&mut self, e: &Expr, s: &Scope) -> Result<Option<Vec<Filter>>, Fail> {
        Ok(match e {
            Expr::Name { name, .. } if self.held_for_a_filter(name, s.env).is_some() => None,
            Expr::Name { name, .. } => match s.env.iter().rev().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
                Some((_, Bind::L(l))) if l.fact.is_some() => l.fact_filters(),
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
                    self.show_hidden_blank = true;
                    let r = self.compiled_filters(&l.expr, &scope);
                    self.restore_dynamic(saved);
                    r?
                }
                _ => None,
            },
            _ => None,
        })
    }

    /// The filters of the filter argument `e` made without its rows, a variable's in the context it is defined in; `None`: from its
    /// table.
    pub(super) fn ready_filters(&mut self, e: &Expr, s: &Scope) -> Result<Option<Vec<Filter>>, Fail> {
        match self.waiting_filters(e, s)? {
            Some(f) => Ok(Some(f)),
            None if self.rels_of_rows(e, s, 0).is_some() => Ok(None),
            None => self.compiled_filters(e, s),
        }
    }

    /// The relationships turned on or off where the variable whose rows `e` keeps is defined, when they are not those in use here:
    /// its rows are a filter by them (Power BI Desktop 2.161.851.0, G942).
    fn rels_of_rows(&self, e: &Expr, s: &Scope, depth: usize) -> Option<Vec<RelOverride>> {
        let d = depth.checked_add(1).filter(|d| *d <= MAX_EXPR_DEPTH)?;
        match e {
            Expr::Name { name, .. } => {
                let lower = name.to_lowercase();
                let rels = match s.env.iter().rev().find(|(n, _)| *n == lower)? {
                    (_, Bind::L(l)) => l.rels.clone(),
                    (_, Bind::T(Tab::Rows { .. })) if *name != storage::rowlist::HELD => Vec::new(),
                    _ => return None,
                };
                (rels != s.fc.rels).then_some(rels)
            }
            Expr::Call { name, args, .. }
                if name.eq_ignore_ascii_case("FILTER") || name.eq_ignore_ascii_case("KEEPFILTERS") =>
            {
                self.rels_of_rows(arg(args, 0)?, s, d)
            }
            _ => None,
        }
    }

    /// The filters of the filter argument `e` made without its rows; `None`: from its table.
    fn compiled_filters(&mut self, e: &Expr, s: &Scope) -> Result<Option<Vec<Filter>>, Fail> {
        match self.filter_codes_arg(e, s)? {
            Some(f) => Ok(Some(vec![f])),
            None => self.fact_filters(e, s),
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
                ) || storage::pure_function(&up, args.len());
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
        let t = self.col_table(first)?;
        for c in cols {
            if self.col_table(*c)? != t {
                return dax_error("ALL() takes columns of one table");
            }
        }
        if let Some(t) = self.all_tuples_storage(cols)? {
            return Ok(t);
        }
        let blank = self.has_blank_row(t)?;
        let datas = cols.iter().map(|c| self.col(*c)).collect::<Result<Vec<_>, _>>()?;
        let n = self.rows(t)?;
        self.tick(n.saturating_mul(cols.len()))?;
        let mut seen: HashSet<Vec<u32>, BuildHasherDefault<Mix>> = HashSet::default();
        let mut keys: Vec<Vec<u32>> = Vec::new();
        let mut key: Vec<u32> = Vec::with_capacity(cols.len());
        for row in 0..n {
            key.clear();
            key.extend(datas.iter().map(|d| d.codes.get(row).unwrap_or(0)));
            if !seen.contains(&key) {
                seen.insert(key.clone());
                keys.push(key.clone());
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
                    .map(|(d, code)| V::of_code(&d.values, *code))
                    .collect()
            })
            .collect();
        Ok(Tab::tuples(cols.iter().map(|c| TCol::of(*c)).collect(), rows))
    }

    /// Whether a blank in all of `cols` (columns of one table) comes from the blank row of the
    /// unmatched rows of another table alone: `ALLNOBLANKROW` leaves out that row, not the table's own
    /// blanks (<https://learn.microsoft.com/dax/allnoblankrow-function-dax>).
    fn blank_is_unmatched(&mut self, cols: &[ColId]) -> Result<bool, Fail> {
        let Some(first) = cols.first() else {
            return Ok(false);
        };
        let t = self.col_table(*first)?;
        if !self.has_blank_row(t)? {
            return Ok(false);
        }
        let n = self.rows(t)?;
        self.tick(n)?;
        let datas = cols.iter().map(|c| self.col(*c)).collect::<Result<Vec<_>, _>>()?;
        // (a column's first value is its blank)
        let blank = |row: usize| datas.iter().all(|d| d.codes.get(row).unwrap_or(0) == 0);
        Ok(!(0..n).any(blank))
    }

    /// The rows of `t` where `pred` is true.
    #[track_caller]
    fn filter_tab(&mut self, t: &Tab, pred: &Expr, s: &Scope) -> Result<Tab, Fail> {
        let door = self.enter();
        let r = self.filter_tab_inside(t, pred, s);
        self.leave(door);
        r
    }

    fn filter_tab_inside(&mut self, t: &Tab, pred: &Expr, s: &Scope) -> Result<Tab, Fail> {
        if let Some((env, body)) = self.bind_outer(t, pred, s) {
            return self.filter_tab(t, &body, &Scope { env: &env, ..*s });
        }
        if let Some(pred) = self.row_vars(pred, t)? {
            return self.filter_tab(t, &pred, s);
        }
        let rows = once::Rows::of(t);
        if let Some((env, body)) = self.free_vars(pred, s, &rows) {
            return self.filter_tab(t, body, &Scope { env: &env, ..*s });
        }
        if let Tab::Rows { table, .. } = t
            && let Some((env, pred)) = self.split_vars(pred, s, *table)
        {
            return self.filter_tab(t, &pred, &Scope { env: &env, ..*s });
        }
        // (`x IN list` as comparisons)
        if self.store.is_some() && matches!(t, Tab::Rows { ext: None, .. }) && inlist::has_list(pred, 0) {
            let (mut told, mut env) = (pred.clone(), s.env.clone());
            if self.lists_in(&mut told, s, &mut env, 0) {
                return self.filter_tab(t, &told, &Scope { env: &env, ..*s });
            }
        }
        self.with_parts(pred, s, &rows, |eng| eng.rows_kept(t, pred, s))
    }

    fn rows_kept(&mut self, t: &Tab, pred: &Expr, s: &Scope) -> Result<Tab, Fail> {
        if let Some(t) = self.filter_by_codes(t, pred, s)? {
            return Ok(t);
        }
        if let Some(t) = self.filter_by_blocks(t, pred, s)? {
            return Ok(t);
        }
        if let Some(t) = self.filter_values(t, pred, s)? {
            return Ok(t);
        }
        if let Some(picked) = self.held_true(t, pred, s)? {
            return Ok(subset(t, &picked));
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
    #[track_caller]
    fn table(&mut self, e: &Expr, s: &Scope) -> Result<Tab, Fail> {
        let door = self.enter();
        let r = self.table_inside(e, s);
        self.leave(door);
        r
    }

    fn table_inside(&mut self, e: &Expr, s: &Scope) -> Result<Tab, Fail> {
        let t = self.roomy(|eng| eng.table_of(e, s))?;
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
                if let Some(t) = self.held_for_a_filter(name, s.env) {
                    return Ok(t);
                }
                if let Some((_, b)) = s.env.iter().rev().find(|(n, _)| *n == lower) {
                    return match b {
                        Bind::T(t) => Ok(t.clone()),
                        Bind::L(l) => {
                            let l = Rc::clone(l);
                            if self.hidden_are_there() && l.fact.is_none() && l.rels.is_empty() {
                                return self.lazy_in_a_filter(&l);
                            }
                            self.force_lazy(&l)
                        }
                        Bind::S(_) | Bind::C(_) | Bind::D(_) => {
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
                for r in rows {
                    out.push(match r {
                        Expr::Tuple { items, .. } => items
                            .iter()
                            .map(|i| self.scalar(i, &s))
                            .collect::<Result<_, _>>()?,
                        other => vec![self.scalar(other, &s)?],
                    });
                }
                self.constructed(rows, out)
            }
            Expr::Var { bindings, body, .. } => {
                let mut env = s.env.clone();
                for b in bindings {
                    let filled = self.listed_in_a_filter(&b.name, &b.value, &Scope { env: &env, ..s });
                    env.extend(filled);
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
            Expr::Call { name, args, .. } => {
                if name.eq_ignore_ascii_case("FILTER")
                    && let Some(t) = self.listed_filtered(e, &s)?
                {
                    return Ok(t);
                }
                self.table_call(name, args, &s)
            }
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
                if let Some(kept) = self.rows_with_rows(&t, need(args, 0, &up)?, pred, s)? {
                    return Ok(kept);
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
            // filters to remove, not a table (docs/dev/dax-oracle.md, "runtime-misplaced-filter-modifier")
            "REMOVEFILTERS" | "ALLCROSSFILTERED" => {
                dax_error(format!("{up}() can only be used as a filter argument"))
            }
            "ALL" | "ALLNOBLANKROW" | "ALLSELECTED" => {
                let of = match need(args, 0, &up)? {
                    Expr::Name { name, .. } => match self.table_id(name) {
                        Some(t) => context::Every::Rows(t),
                        None => return unsupported(format!("{up}() of `{name}`")),
                    },
                    _ => {
                        let mut cols = Vec::new();
                        for a in args.iter().flatten() {
                            cols.push(self.col_arg(a, s.rc, &up)?);
                        }
                        context::Every::Values(cols)
                    }
                };
                self.every(&up, &of, s.fc)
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
            "KEEPFILTERS" | "EVALUATEANDLOG" => self.table(need(args, 0, &up)?, s),
            "TABLEOF" => {
                let t = self.table_of_ref(need(args, 0, &up)?, s)?;
                let rows = self.visible_rows(s.fc, t)?;
                Ok(Tab::rows_of(t, rows))
            }
            "DETAILROWS" => self.detail_rows(need(args, 0, &up)?, s),
            "LINEST" | "LINESTX" => self.linest(&up, args, s),
            "COLUMNSTATISTICS" => self.column_statistics(!s.fc.filters.is_empty()),
            // which points are kept is not described; none, when none is asked for, is
            "SAMPLECARTESIANPOINTSBYCOVER" => {
                let size = num(&self.scalar(need(args, 0, &up)?, s)?)?.unwrap_or(0.0);
                let t = self.table(need(args, 1, &up)?, s)?;
                if size <= 0.0 {
                    Ok(subset(&t, &[]))
                } else {
                    unsupported(format!(
                        "{up}(): the reference does not say which points it keeps"
                    ))
                }
            }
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

    /// `DETAILROWS([Measure])`: the table of the measure's detail rows expression, its table's when it
    /// has none, else the rows of its table
    /// (<https://learn.microsoft.com/dax/detailrows-function-dax>, read 2026-12-23).
    fn detail_rows(&mut self, e: &Expr, s: &Scope) -> Result<Tab, Fail> {
        let body = match self.detail_expression(e)? {
            Ok(body) => body,
            Err(t) => {
                let rows = self.visible_rows(s.fc, t)?;
                return Ok(Tab::rows_of(t, rows));
            }
        };
        // (evaluated where the call stands, as the measure is: its row contexts filter)
        let fc = self.transitioned(s.fc, s.rc)?;
        let env = Env::new();
        let inner = Scope {
            fc: &fc,
            rc: &[],
            env: &env,
            depth: s.depth,
            mdepth: s.mdepth.saturating_add(1),
        };
        if inner.mdepth > MAX_MEASURE_DEPTH {
            return unsupported("measure references nest too deeply");
        }
        self.table(&body, &inner)
    }

    /// The expression of the detail rows of the measure `e`, or the table whose rows they are when none is written.
    fn detail_expression(&mut self, e: &Expr) -> Result<Result<Expr, TabId>, Fail> {
        let Expr::Column { table, name, .. } = e else {
            return unsupported("DETAILROWS() of something other than a measure");
        };
        let model = self.model;
        let found = model.tables.iter().find_map(|t| {
            let own = table.as_ref().is_none_or(|x| t.name.eq_ignore_ascii_case(x));
            let m = t
                .measures
                .iter()
                .filter(|_| own)
                .find(|m| m.name.eq_ignore_ascii_case(name))?;
            Some((t, m))
        });
        let Some((t, m)) = found else {
            return dax_error(format!("DETAILROWS(): [{name}] is not a measure of the model"));
        };
        let given = [
            m.extra.get("detailRowsDefinition"),
            t.extra.get("defaultDetailRowsDefinition"),
        ];
        let text = given
            .into_iter()
            .flatten()
            .filter_map(|d| d.get("expression"))
            .map(info::expression_text);
        let Some(text) = text.into_iter().find(|x| !x.trim().is_empty()) else {
            let Some(t) = self.table_id(&t.name) else {
                return internal();
            };
            return Ok(Err(t));
        };
        let (Some(mut body), diags) = bicraft_dax::parse_expression(&crate::udf::expand_calls(model, &text))
        else {
            return dax_error(format!("the detail rows expression of [{name}] does not parse"));
        };
        if diags.iter().any(|d| d.severity == bicraft_dax::Severity::Error) {
            return dax_error(format!("the detail rows expression of [{name}] does not parse"));
        }
        bicraft_dax::name_home_table(&mut body, &t.name);
        Ok(Ok(body))
    }

    /// The table `TABLEOF` names: a column's, a measure's or a calendar's.
    fn table_of_ref(&mut self, e: &Expr, s: &Scope) -> Result<TabId, Fail> {
        if let Expr::Column { table, name, .. } = e {
            let model = self.model;
            let home = model.tables.iter().find(|t| {
                table.as_ref().is_none_or(|x| t.name.eq_ignore_ascii_case(x))
                    && t.measures.iter().any(|m| m.name.eq_ignore_ascii_case(name))
            });
            if let Some(t) = home.and_then(|t| self.table_id(&t.name)) {
                return Ok(t);
            }
            let c = self.resolve_col(e, table.as_deref(), name, s.rc)?;
            return self.col_table(c);
        }
        match self.calendar_of(e) {
            Some(c) => Ok(c.table),
            None => unsupported("TABLEOF() of something other than a column, a measure or a calendar"),
        }
    }

    // --- time intelligence ------------------------------------------------------------------

    /// The date column and the sorted values of a `dates` argument, with their times of day.
    fn date_values_arg(&mut self, e: &Expr, s: &Scope, f: &str) -> Result<(ColId, Vec<f64>), Fail> {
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
        let mut dates: Vec<f64> = vals
            .iter()
            .filter_map(|v| num(v).ok().flatten())
            .filter(|x| x.is_finite() && x.abs() < 3_000_000.0)
            .collect();
        dates.sort_unstable_by(f64::total_cmp);
        Ok((c, dates))
    }

    /// The date column and the sorted days of a `dates` argument.
    fn dates_arg(&mut self, e: &Expr, s: &Scope, f: &str) -> Result<(ColId, Vec<i64>), Fail> {
        let (c, dates) = self.date_values_arg(e, s, f)?;
        let mut days: Vec<i64> = dates.into_iter().map(|x| x.floor() as i64).collect();
        days.dedup();
        Ok((c, days))
    }

    /// The dates of column `c` within the union of `ranges`.
    fn dates_in(&mut self, c: ColId, ranges: &[(i64, i64)]) -> Result<Tab, Fail> {
        let all = self.all_dates(c)?;
        let mut picked: Vec<usize> = Vec::new();
        for (lo, hi) in ranges {
            if lo > hi {
                continue;
            }
            let start = all.partition_point(|(d, _)| d < lo);
            let end = all.partition_point(|(d, _)| d <= hi);
            picked.extend(start..end);
        }
        // (the dates are sorted: so are their places)
        picked.sort_unstable();
        picked.dedup();
        self.tick(picked.len())?;
        let codes = self.cols.get(c).and_then(|i| i.date_codes.clone());
        if let Some(codes) = codes.filter(|_| self.store.is_some()) {
            let codes = picked.iter().filter_map(|i| codes.get(*i).copied()).collect();
            return self.codes_tab(&[c], vec![Arc::new(codes)]);
        }
        let dates = picked.iter().filter_map(|i| all.get(*i));
        Ok(Tab::tuples(
            vec![TCol::of(c)],
            dates.map(|(_, x)| vec![V::Date(*x)]).collect(),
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
        let v = self.scalar(e, s)?;
        self.year_end_of(v)
    }

    /// The last day of the year that `v` tells.
    fn year_end_of(&self, v: V) -> Result<(i64, i64), Fail> {
        let text = match v {
            V::Text(t) => t,
            V::Date(x) => {
                let (_, m, d) = ymd(x.floor() as i64);
                return Ok((m, d));
            }
            V::Blank => return Ok((12, 31)),
            _ => return unsupported("a year-end date that is not text"),
        };
        match math::year_end_text(&text, convert_locale(), self.day_first) {
            Some(md) => Ok(md),
            None => unsupported(format!("year-end date `{text}`")),
        }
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
            _ if moves_dates(up) => {
                let (c, d) = self.dates_arg(need(args, 0, f)?, s, f)?;
                let shift = match up {
                    "DATEADD" | "PARALLELPERIOD" => {
                        let k = self.int_arg(need(args, 1, f)?, s)?;
                        (k, self.interval(arg(args, 2), f)?)
                    }
                    _ => (0, Interval::Day),
                };
                if d.is_empty() {
                    return Ok(Tab::empty_of(c));
                }
                if up == "PARALLELPERIOD" && shift.1 == Interval::Day {
                    return unsupported("PARALLELPERIOD() by day");
                }
                if self.takes_no_hole(up, c) && breaks_off(d.iter().copied(), &self.all_dates(c)?) {
                    return Err(broken_off(up));
                }
                let year_end = match up {
                    "DATESYTD" | "PREVIOUSYEAR" | "NEXTYEAR" => self.year_end(arg(args, 1), s)?,
                    _ => (12, 31),
                };
                self.dates_in(c, &moved_dates(up, &d, shift, year_end))
            }
            "DATESINPERIOD" => {
                let c = self.col_arg(need(args, 0, f)?, s.rc, f)?;
                let Some(start) = self.day_arg(need(args, 1, f)?, s)? else {
                    return Ok(Tab::empty_of(c));
                };
                let k = self.int_arg(need(args, 2, f)?, s)?;
                let iv = self.interval(arg(args, 3), f)?;
                match period_from(start, k, iv) {
                    Some(range) => self.dates_in(c, &[range]),
                    None => Ok(Tab::empty_of(c)),
                }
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
                // (one value of the column, the earliest or latest in context: a day may have several)
                let (c, d) = self.date_values_arg(need(args, 0, f)?, s, f)?;
                let pick = if up == "FIRSTDATE" { d.first() } else { d.last() };
                Ok(Tab::tuples(
                    vec![TCol::of(c)],
                    pick.map(|x| vec![V::Date(*x)]).into_iter().collect(),
                ))
            }
            "STARTOFMONTH" | "STARTOFQUARTER" | "STARTOFYEAR" | "ENDOFMONTH" | "ENDOFQUARTER"
            | "ENDOFYEAR" => {
                let (c, d) = self.dates_arg(need(args, 0, f)?, s, f)?;
                let start = up.starts_with("START");
                let pivot = if start { d.first() } else { d.last() };
                let Some(&x) = pivot else {
                    return Ok(Tab::empty_of(c));
                };
                let ye = match up.ends_with("YEAR") {
                    true => self.year_end(arg(args, 1), s)?,
                    false => (12, 31),
                };
                let (lo, hi) = period_around(up, x, ye);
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

/// Whether `up` gives the dates of a period found from the dates of its first argument
/// ([`moved_dates`]).
fn moves_dates(up: &str) -> bool {
    moves_by_ends(up) || moves_each_day(up)
}

/// The same, where each of these dates is moved. They are to follow each other ([`breaks_off`]).
fn moves_each_day(up: &str) -> bool {
    matches!(up, "SAMEPERIODLASTYEAR" | "DATEADD")
}

/// Whether the days `days` (ascending) leave out some that the column has among them, whose dates are `all`. An error in a
/// function that moves each day, over some calendars ([`Engine::takes_no_hole`]). A day that the column does not have, a
/// Sunday in a table of working days, leaves nothing out.
fn breaks_off(days: impl Iterator<Item = i64>, all: &[(i64, f64)]) -> bool {
    breaks_off_among(days, |lo, hi| {
        let next = all.partition_point(|(d, _)| *d <= lo);
        all.get(next).is_some_and(|(d, _)| *d < hi)
    })
}

/// [`breaks_off`], where `between` tells whether the column has a day after the first and before the second.
fn breaks_off_among(days: impl Iterator<Item = i64>, between: impl Fn(i64, i64) -> bool) -> bool {
    let mut last: Option<i64> = None;
    for d in days {
        if let Some(l) = last.replace(d)
            && d > l.saturating_add(1)
            && between(l, d)
        {
            return true;
        }
    }
    false
}

fn broken_off(up: &str) -> Fail {
    Fail::dax(format!(
        "{up}() needs dates that follow each other: those here leave out some that the column has among them. \
         Filter one run of days (the year beside the month), or take away the totals that cover several"
    ))
}

/// The same, where only the first and the last of these dates matter.
fn moves_by_ends(up: &str) -> bool {
    matches!(
        up,
        "DATESYTD"
            | "DATESQTD"
            | "DATESMTD"
            | "PARALLELPERIOD"
            | "PREVIOUSDAY"
            | "PREVIOUSMONTH"
            | "PREVIOUSQUARTER"
            | "PREVIOUSYEAR"
            | "NEXTDAY"
            | "NEXTMONTH"
            | "NEXTQUARTER"
            | "NEXTYEAR"
    )
}

/// The ranges of days the function `up` gives for the days `d` (ascending), its shift and the end of
/// its fiscal year.
fn moved_dates(up: &str, d: &[i64], (k, iv): (i64, Interval), ye: (i64, i64)) -> Vec<(i64, i64)> {
    let (Some(&lo), Some(&hi)) = (d.first(), d.last()) else {
        return Vec::new();
    };
    let months = |m: i64| (month_start(m), month_end(m));
    let quarter = |q: i64| (month_start(q * 3), month_end(q * 3 + 2));
    vec![match up {
        "SAMEPERIODLASTYEAR" => return shift_blocks(d, -1, Interval::Year),
        "DATEADD" => return shift_blocks(d, k, iv),
        "DATESYTD" => (fiscal_year(hi, ye).0, hi),
        "DATESQTD" => (month_start(quarter_index(hi) * 3), hi),
        "DATESMTD" => (month_start(month_index(hi)), hi),
        "PARALLELPERIOD" => match iv {
            Interval::Month => (month_start(month_index(lo) + k), month_end(month_index(hi) + k)),
            Interval::Quarter => (quarter(quarter_index(lo) + k).0, quarter(quarter_index(hi) + k).1),
            Interval::Year => (serial(ymd(lo).0 + k, 1, 1), serial(ymd(hi).0 + k, 12, 31)),
            Interval::Day => return Vec::new(),
        },
        "PREVIOUSDAY" => (lo - 1, lo - 1),
        "NEXTDAY" => (hi + 1, hi + 1),
        "PREVIOUSMONTH" => months(month_index(lo) - 1),
        "NEXTMONTH" => months(month_index(hi) + 1),
        "PREVIOUSQUARTER" => quarter(quarter_index(lo) - 1),
        "NEXTQUARTER" => quarter(quarter_index(hi) + 1),
        "PREVIOUSYEAR" => {
            let end = fiscal_year(lo, ye).0 - 1;
            (fiscal_year(end, ye).0, end)
        }
        "NEXTYEAR" => {
            let start = fiscal_year(hi, ye).1 + 1;
            (start, fiscal_year(start, ye).1)
        }
        _ => return Vec::new(),
    }]
}

/// The days of `DATESINPERIOD` from `start`; `None`: none.
fn period_from(start: i64, k: i64, iv: Interval) -> Option<(i64, i64)> {
    Some(match (iv, k.cmp(&0)) {
        (_, Ordering::Equal) => return None,
        (Interval::Day, Ordering::Less) => (start + k + 1, start),
        (Interval::Day, Ordering::Greater) => (start, start + k - 1),
        (iv, Ordering::Less) => (shift_eom(start, k * iv.months()) + 1, start),
        (iv, Ordering::Greater) => (start, shift_eom(start, k * iv.months()) - 1),
    })
}

/// The month, quarter or year (`up` ends with its name) that holds the day `x`.
fn period_around(up: &str, x: i64, ye: (i64, i64)) -> (i64, i64) {
    if up.ends_with("MONTH") {
        (month_start(month_index(x)), month_end(month_index(x)))
    } else if up.ends_with("QUARTER") {
        let q = quarter_index(x);
        (month_start(q * 3), month_end(q * 3 + 2))
    } else {
        fiscal_year(x, ye)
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
    fn iterate_agg(
        &mut self,
        f: &str,
        vals: Vec<V>,
        (src, body): (&Expr, &Expr),
        env: &Env,
    ) -> Result<V, Fail> {
        let lang = self.lang;
        let vals = self.as_currency(f, vals, |v| v, (src, body), env);
        iterate_typed(lang, f, vals, || self.iterated_whole(src, body, env))
    }

    /// The values of `body` over `src`, the whole numbers among them as Currency when the expression is one by its
    /// type: `COALESCE(T[c], 2)`, `T[c]` a Currency, is 2 in a row without an amount, and is added up as such. The
    /// least and the greatest of them are amounts too (Power BI Desktop 2.161.851.0, 2026-12-29).
    fn as_currency<T>(
        &mut self,
        f: &str,
        mut vals: Vec<T>,
        of: impl Fn(&mut T) -> &mut V,
        (src, body): (&Expr, &Expr),
        env: &Env,
    ) -> Vec<T> {
        if !self.has_currency || !matches!(f, "SUMX" | "AVERAGEX" | "MINX" | "MAXX") {
            return vals;
        }
        let (mut amounts, mut wholes) = (false, false);
        for v in &mut vals {
            match of(v) {
                V::Blank => {}
                V::Cur(_) | V::Large(_) => amounts = true,
                V::Whole(_) => wholes = true,
                V::Num(x) if whole::of_f64(*x).is_some() => wholes = true,
                _ => return vals,
            }
        }
        if wholes && (amounts || may_stand_in(body, MAX_EXPR_DEPTH)) && self.iterated_amount(src, body, env) {
            for v in &mut vals {
                let v = of(v);
                if let Some(n) = v.as_whole() {
                    *v = V::amount(whole::units_of(n));
                }
            }
        }
        vals
    }

    /// `SUMX` or `AVERAGEX` of the values of `body` over `src`, each counted for some rows, when
    /// they are whole numbers; `None`: decimal ones.
    fn whole_iterated<'v>(
        &mut self,
        f: &str,
        vals: impl Iterator<Item = (&'v V, u64)> + Clone,
        (src, body): (&Expr, &Expr),
        env: &Env,
    ) -> Option<V> {
        whole_iterated(f, vals, || self.iterated_whole(src, body, env))
    }
}

/// The place among `cols` of the model column `c`: that which has its own name before one renamed.
fn lineage_at(cols: &[TCol], c: ColId) -> Option<usize> {
    let is = |x: &TCol| x.lin == Some(c);
    let own = cols
        .iter()
        .position(|x| is(x) && (x.name.is_none() || x.qualified));
    own.or_else(|| cols.iter().position(is))
}

/// Whether `e` may give a value of another number type than its own: one that stands in for a blank or an error, or is one of
/// several branches, there or in what a name of it holds.
fn may_stand_in(e: &Expr, depth: usize) -> bool {
    let Some(d) = depth.checked_sub(1) else {
        return true;
    };
    let any = |all: &[Expr]| all.iter().any(|x| may_stand_in(x, d));
    match e {
        Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => false,
        Expr::Name { .. } => true,
        // (`T[c]` is a column but for a measure written so)
        Expr::Column { table, .. } => table.is_none(),
        Expr::Unary { operand, .. } => may_stand_in(operand, d),
        Expr::Binary { lhs, rhs, .. } => may_stand_in(lhs, d) || may_stand_in(rhs, d),
        Expr::Chain { operands, .. } => any(operands),
        Expr::Tuple { items, .. } | Expr::TableCtor { rows: items, .. } => any(items),
        // (what a variable holds may, where its name is read)
        Expr::Var { body, .. } => may_stand_in(body, d),
        // (filters change which rows are read, not what the value is made of)
        Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("CALCULATE") => args
            .first()
            .and_then(Option::as_ref)
            .is_none_or(|x| may_stand_in(x, d)),
        Expr::Call { name, args, .. } => {
            // (a branch may be of another type than the others)
            [
                "COALESCE",
                "SELECTEDVALUE",
                "IF",
                "IF.EAGER",
                "IFERROR",
                "SWITCH",
                "DIVIDE",
            ]
            .iter()
            .any(|f| name.eq_ignore_ascii_case(f))
                || args.iter().flatten().any(|x| may_stand_in(x, d))
        }
    }
}

/// The least and the greatest of some numbers, NaN the greatest of them all ([`end_order`]).
#[derive(Debug, Clone, Copy)]
struct Bounds(f64, f64);

impl Bounds {
    /// (the least of NaN and a number is the number, so that NaN is there until one is met)
    const NONE: Bounds = Bounds(f64::NAN, f64::NEG_INFINITY);

    fn add(&mut self, x: f64) {
        self.0 = self.0.min(x);
        self.1 = most_of(self.1, x);
    }

    /// Those of both.
    fn merge(&mut self, other: &Bounds) {
        self.0 = self.0.min(other.0);
        self.1 = most_of(self.1, other.1);
    }
}

/// The greater of two numbers, NaN before any other.
#[inline]
fn most_of(a: f64, b: f64) -> f64 {
    if b > a || b.is_nan() { b } else { a }
}

/// The average of `n` numbers whose sum is `sum`, of `AVERAGEX` as of `AVERAGE`. The sum is rounded, so that the average of
/// equal numbers may differ from them by the last bit, as Desktop's does (2.161.851.0; docs/formats/dax-functions.md,
/// "Averages of decimal numbers").
fn mean(sum: f64, n: u64) -> f64 {
    sum / n as f64
}

/// The expressions `CONCATENATEX` orders its rows by, each descending or not: an order keyword follows
/// its key, else the next argument is another key.
fn joined_order(args: &[Option<Expr>]) -> Vec<(&Expr, bool)> {
    let mut keys = Vec::new();
    let mut i = 3usize;
    while let Some(k) = arg(args, i) {
        let desc = arg(args, i.saturating_add(1)).and_then(descends);
        i = i.saturating_add(if desc.is_some() { 2 } else { 1 });
        keys.push((k, desc.unwrap_or(false)));
    }
    keys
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

/// The sum, in units, of Currency amounts beside whole numbers (`IF(c, amount, 0)`), each counted for
/// some rows; `None`: no amount among them, or something else. As doubles their sum depended on the
/// order they were added in.
fn units_among<'v>(vals: impl Iterator<Item = (&'v V, u64)> + Clone) -> Option<i128> {
    if !vals.clone().any(|(v, _)| v.is_amount()) {
        return None;
    }
    let mut sum = 0i128;
    for (v, rows) in vals {
        let units = match v {
            V::Blank => continue,
            V::Cur(n) => i128::from(*n),
            V::Large(n) => **n,
            V::Num(x) => whole::units_of(whole::of_f64(*x)?),
            V::Whole(n) => whole::units_of(*n),
            _ => return None,
        };
        sum = sum.saturating_add(units.saturating_mul(i128::from(rows)));
    }
    Some(sum)
}

/// The engine refuses true and false values there (Desktop 2.160).
fn refuse_logicals<'v>(f: &str, mut vals: impl Iterator<Item = &'v V>) -> Result<(), Fail> {
    if matches!(f, "SUMX" | "AVERAGEX" | "COUNTX" | "MINX" | "MAXX") && vals.any(|v| matches!(v, V::Bool(_)))
    {
        return dax_error(format!(
            "{f}() cannot work with values of type Boolean: count with IF(<condition>, 1, 0)"
        ));
    }
    Ok(())
}

fn iterate_agg(lang: TextOrder, f: &str, vals: Vec<V>) -> Result<V, Fail> {
    let present: Vec<V> = vals.into_iter().looking().filter(|v| !v.is_blank()).collect();
    refuse_logicals(f, present.iter())?;
    match f {
        "COUNTX" | "COUNTAX" => Ok(if present.is_empty() {
            V::Blank
        } else {
            V::Num(present.len() as f64)
        }),
        "MINX" | "MAXX" => {
            let mut best: Option<V> = None;
            for v in present.into_iter().looking() {
                let better = match &best {
                    None => true,
                    Some(b) => {
                        let o = end_order(lang, &v, b)?;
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
        _ if !present.is_empty() && present.iter().all(V::is_amount) => {
            let total = currency::total(present.iter().filter_map(V::units).map(|n| (n, 1)));
            let count = i128::try_from(present.len()).unwrap_or(i128::MAX);
            Ok(V::amount_of(if f == "AVERAGEX" {
                total.and_then(|total| currency::div_wide(total, count))
            } else {
                total
            })?)
        }
        _ => {
            let mut sum = bicraft_scan::RealSum::NEW;
            let mut n = 0u64;
            let fixed = units_among(present.iter().map(|v| (v, 1)));
            for v in present.iter().looking() {
                if let Some(x) = num(v)? {
                    sum.add(x);
                    n = n.saturating_add(1);
                }
            }
            let sum = fixed.map_or_else(|| sum.value(), whole::units_sum);
            Ok(match (n, f) {
                (0, _) => V::Blank,
                (_, "AVERAGEX") => V::Num(mean(sum, n)),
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

/// The sum of numbers, each counted for some rows, without an error but its last rounding: the same in any
/// order (`docs/dev/storage-engine.md`, "Sums of doubles").
fn real_sum(items: impl Iterator<Item = (f64, u64)>) -> f64 {
    let mut sum = bicraft_scan::RealSum::NEW;
    items.for_each(|(x, n)| sum.add_times(x, n));
    sum.value()
}

/// A sum, average, median, standard deviation or variance of a column from the codes met,
/// ascending, and the rows of each: over `nums`, its values by code, or over Currency without them.
fn spread(
    agg: Agg,
    d: &ColData,
    nums: Option<&[Option<f64>]>,
    held: impl Iterator<Item = (u32, u64)> + Clone,
) -> Result<V, Fail> {
    let Some(nums) = nums else {
        return currency_aggregate(agg, &d.values, held);
    };
    if let Agg::Percentile(nth) = agg {
        let of = |(code, n): (u32, u64)| Some((nums.get(code as usize).copied().flatten()?, n));
        return nth.of(held.filter_map(of).collect());
    }
    let items = || {
        let of = |(code, n): (u32, u64)| Some((nums.get(code as usize).copied().flatten()?, n));
        held.clone().filter_map(of)
    };
    if agg.is_deviation() {
        let var = bicraft_scan::variance_of(items(), agg.of_a_sample());
        return Ok(more::deviated(agg.is_root(), var));
    }
    // (one pass, and no list of the values: they are as many as the column's)
    let (mut count, mut sum) = (0u64, bicraft_scan::RealSum::NEW);
    items().for_each(|(x, n)| {
        count = count.saturating_add(n);
        sum.add_times(x, n);
    });
    if count == 0 {
        return Ok(V::Blank);
    }
    let total = sum.value();
    if matches!(agg, Agg::Sum | Agg::Avg | Agg::Median)
        && d.kinds().2
        && whole::is_past(items().map(|(x, n)| x.abs() * n as f64).sum())
    {
        let whole = held
            .filter_map(|(code, n)| match d.values.cell(code as usize).as_ref() {
                CellValue::Int(x) => Some((*x, n)),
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
            let mut items: Vec<(f64, u64)> = items().collect();
            let (a, b) = percentiles::two_from(&mut items, count.saturating_sub(1) / 2).unwrap_or((0.0, 0.0));
            V::Num(if count % 2 == 1 { a } else { (a + b) / 2.0 })
        }
        // (a deviation is told above, a percentile before it)
        _ => V::Blank,
    })
}

/// What the numbers of some [`bicraft_scan::Moments`] are: whole multiples of 2^`unit`, of a ten-thousandth where they are
/// amounts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Scale {
    unit: i32,
    amounts: bool,
}

/// A standard deviation or a variance from the `moments` of the values. That of a sample of one is not a number (zero by
/// zero), as Desktop's is (2.161.851.0), and an error for the deviation of an amount, which is one too: no Currency holds it.
fn deviation(agg: Agg, moments: &bicraft_scan::Moments, scale: Scale) -> Result<V, Fail> {
    if moments.count() == 0 {
        return Ok(V::Blank);
    }
    let var = moments.variance_in(scale.unit, agg.of_a_sample());
    if !scale.amounts {
        return Ok(more::deviated(agg.is_root(), Some(var)));
    }
    let var = currency::of_squares(var);
    match agg {
        Agg::StdDev if moments.count() == 1 => Err(currency::Wrong::ByZero.into()),
        Agg::StdDev | Agg::StdDevP => Ok(V::amount_of(currency::wide_from_f64(var.sqrt()))?),
        _ => Ok(V::Num(var)),
    }
}

/// The codes met and the visible rows of each, from the rows per code.
fn held_codes(counts: &[u64]) -> impl Iterator<Item = (u32, u64)> + Clone + '_ {
    (0u32..)
        .zip(counts)
        .filter(|(_, n)| **n > 0)
        .map(|(code, n)| (code, *n))
}

/// `SUM`, `AVERAGE`, `MEDIAN`, `STDEV.S` of a Currency column (`held`: the codes met
/// and the visible rows of each): Currency results, exact sums, rounded half away from zero to 4 decimals as the engine
/// does. `VAR.S` is a double.
fn currency_aggregate(
    agg: Agg,
    values: &super::store::Values,
    held: impl Iterator<Item = (u32, u64)>,
) -> Result<V, Fail> {
    let mut items: Vec<(i64, u64)> = Vec::new();
    for (code, n) in held {
        match values.cell(code as usize).as_ref() {
            CellValue::Decimal(x) => items.push((*x, n)),
            CellValue::Null => {}
            other => match as_num(other).and_then(currency::from_f64) {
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
        Agg::Sum => Some(total),
        Agg::Avg => currency::div_wide(total, count_i),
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
                Some(i128::from(nth(count / 2)))
            } else {
                currency::div_wide(i128::from(nth(count / 2 - 1)) + i128::from(nth(count / 2)), 2)
            }
        }
        _ => {
            let mut moments = bicraft_scan::Moments::default();
            items
                .iter()
                .for_each(|(x, n)| moments.add_times(i128::from(*x), *n));
            let units = Scale {
                unit: 0,
                amounts: true,
            };
            return deviation(agg, &moments, units);
        }
    };
    Ok(V::amount_of(r)?)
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

/// How the texts of a filter's operand match the filter's: as its column stores texts (an imported
/// column against a constant, [`same_value`]), or by `=` for `None` (a measure's value).
pub(super) type Texts = Option<bicraft_vertipaq::system::TextStorage>;

/// [`Texts`] by the form of the condition.
#[derive(Clone, Copy, Default)]
pub(super) struct Matched {
    /// Those a list holds. A filter's are members of the column (groups a visual has, items picked): two that the column
    /// keeps apart are two in the list, whichever way its table is read.
    pub(super) listed: Texts,
    /// The one a comparison has.
    pub(super) compared: Texts,
}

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
        texts: &dyn Fn(&Operand) -> Matched,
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
                let texts = exprs
                    .iter()
                    .map(|o| texts(o).listed)
                    .reduce(Option::and)
                    .flatten();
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
                    texts: texts(left).compared,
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
                let Ok(Some(o)) = compare_vals(*lang, v, right) else {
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

/// How the texts of a column of table `t` match a constant ([`Texts`]): by `=` where the table is DirectQuery.
pub(super) fn column_texts(model: &SemanticModel, t: &str) -> Texts {
    let direct = model
        .tables
        .iter()
        .find(|x| x.name.eq_ignore_ascii_case(t))
        .is_some_and(|x| crate::storage_mode::is_direct_query(model, x));
    (!direct).then(|| crate::datasrc::relationship_keys(model))
}

#[cfg(test)]
thread_local! {
    /// The lists of combinations made row by row on this thread ([`Engine::combos_table`]).
    pub(super) static LISTED_ROW_BY_ROW: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A row value as a condition operand.
pub(super) fn out_v(o: &Out) -> V {
    match o {
        Out::Blank | Out::Wrong(_) => V::Blank,
        Out::Num(x) => V::Num(*x),
        Out::Cell(c) => V::of_cell(c),
        Out::Large(n) => V::Large(n.clone()),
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
    ///
    /// With `behind`, the tables whose rows every value needs ([`Engine::rows_behind`]), only the
    /// combinations some row of theirs holds are listed when the crossing would be larger. With
    /// [`Engine::members_of`], the members of its tables are those another context leaves: the rows alone tell
    /// which of them `fc` keeps.
    fn combos(
        &mut self,
        fc: &FCtx,
        groups: &[ColId],
        narrowed: Narrowed,
        behind: Option<&[TabId]>,
    ) -> Result<Combos, Fail> {
        if let Some(b) = behind
            && let Some(led) = self.led_combos(fc, groups, b)?
        {
            return Ok(led);
        }
        let key = match behind {
            // (what these filters leave of the members of some tables is not in the key)
            Some(_) if self.members_of.is_some() => None,
            Some(b) => {
                let of = held::Of::Crossing(b.to_vec(), narrowed, self.show_hidden_blank);
                Some(self.list_key(of, fc, groups)?)
            }
            None => None,
        };
        if let Some(key) = &key
            && let Some(kept) = self.listed(key)?
        {
            return Ok(kept);
        }
        let mut by_table: Vec<(TabId, Vec<usize>)> = Vec::new();
        for (gi, c) in groups.iter().enumerate() {
            let t = self.col_table(*c)?;
            match by_table.iter_mut().find(|(x, _)| *x == t) {
                Some((_, v)) => v.push(gi),
                None => by_table.push((t, vec![gi])),
            }
        }
        let mut lists: Vec<(Vec<usize>, Combos)> = Vec::with_capacity(by_table.len());
        if behind.is_none() && self.surely_crossed(fc, groups, &by_table)? > self.max_candidates {
            return unsupported(format!("more than {} {CANDIDATES_CAP}", self.max_candidates));
        }
        let mut total = 1usize;
        for (t, gis) in &by_table {
            let cols: Vec<ColId> = gis.iter().filter_map(|g| groups.get(*g).copied()).collect();
            let whole = self.members_of.as_ref().filter(|(of, _)| of.contains(t));
            let whole = whole.map(|(_, fc)| Rc::clone(fc));
            let fc = whole.as_deref().unwrap_or(fc);
            let own = self.narrowed_to(fc, *t, narrowed);
            let fc = own.as_ref().unwrap_or(fc);
            // (as many as its rows hold: no other table narrows them after)
            self.list_is_all = self.many_crossed.is_some()
                && own.is_none()
                && behind.as_ref().is_none_or(|b| b.iter().all(|x| x == t));
            let tuples = match self.store.is_some() {
                true => self.combos_storage(fc, *t, &cols),
                false => Ok(None),
            };
            self.list_is_all = false;
            let tuples = tuples?;
            let tuples = match tuples {
                Some(t) => t,
                None => {
                    // past this many tuples the candidates are refused below: no need for the rest
                    let cap = match total {
                        0 => usize::MAX,
                        c => self.max_candidates / c,
                    };
                    self.combos_table(fc, *t, &cols, cap)?
                }
            };
            if tuples.len() > self.max_candidates {
                // (each is held by a row of the table, or is its blank row's)
                self.mem.many = tuples.len();
            }
            total = total.saturating_mul(tuples.len());
            if total > self.max_candidates && behind.is_none() {
                return unsupported(format!("more than {} {CANDIDATES_CAP}", self.max_candidates));
            }
            lists.push((gis.clone(), tuples));
        }
        let left_out = self.mem.left_out;
        if let Some(behind) = behind
            && let Some(mut held) = self.held_combos(fc, groups, &lists, behind)?
        {
            if let Some(key) = key {
                // (looked up in kept scans: a short one is made again at little cost)
                self.keep_listed(key, &mut held, 0)?;
            }
            return Ok(held);
        }
        if total > self.max_candidates {
            // (those the rows have are few enough: it is their list that did not fit)
            if self.mem.left_out > left_out {
                return Err(Fail::Miss(Miss::Error(format!(
                    "the query needs more memory than it may hold: {NO_ROOM} the combinations of {} grouping \
                     columns that the rows have, of {total} there may be (dax.memory query_budget, the memory \
                     budget or the memory limit)",
                    groups.len()
                ))));
            }
            return unsupported(format!("more than {} {CANDIDATES_CAP}", self.max_candidates));
        }
        // one table holding every grouping column, in order: its tuples are the candidates
        if let [(gis, _)] = lists.as_slice()
            && gis.iter().enumerate().all(|(i, g)| i == *g)
            && let Some((_, tuples)) = lists.pop()
        {
            return Ok(tuples);
        }
        // the crossing, the last table's combinations first
        let (width, n) = (groups.len(), total);
        let charge = self.charge_bytes(
            &|| format!("the {n} combinations of {width} grouping columns"),
            Combos::bytes_for(width, n),
        )?;
        let of: Vec<_> = lists
            .iter()
            .map(|(at, l)| (at, l.len(), l.width, &l.codes))
            .collect();
        let candidates = Combos::filled(width, n, |row, codes| {
            let mut left = row;
            for (at, len, width, list) in of.iter().rev() {
                let i = left % (*len).max(1);
                left /= (*len).max(1);
                let from = i.saturating_mul(*width);
                let tuple = list.get(from..from.saturating_add(*width)).unwrap_or(&[]);
                for (at, code) in at.iter().zip(tuple) {
                    if let Some(slot) = codes.get_mut(*at) {
                        *slot = *code;
                    }
                }
            }
        })
        .charged(charge);
        Ok(candidates)
    }

    /// What the rows of `t` that candidates come from are read under in place of `fc`: the filters on its own columns,
    /// where `narrowed` leaves the others out; `None`: `fc`.
    fn narrowed_to(&self, fc: &FCtx, t: TabId, narrowed: Narrowed) -> Option<FCtx> {
        let partner = |r: &Rel| r.active && r.from_one && r.to_one && (r.from_t == t || r.to_t == t);
        let own = match narrowed {
            Narrowed::All => false,
            Narrowed::Own => true,
            Narrowed::OwnWithPartner => self.rels.iter().any(partner),
        };
        own.then(|| self.on_its_own(fc, t))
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
        #[cfg(test)]
        LISTED_ROW_BY_ROW.with(|n| n.set(n.get().saturating_add(1)));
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

    /// The filters `ALLSELECTED` goes back to in `fc` on `cols` (all of them for `None`), projected on those columns.
    fn outer_on(&mut self, fc: &FCtx, cols: Option<&HashSet<ColId>>) -> Result<Vec<Filter>, Fail> {
        let back = self.back_of(fc);
        self.kept_on(back, cols)
    }

    /// The filters of `back`, to which `ALLSELECTED` goes back, on `cols` (all of them for `None`), projected on those columns.
    fn kept_on(&mut self, back: FCtx, cols: Option<&HashSet<ColId>>) -> Result<Vec<Filter>, Fail> {
        Self::check_told(&back, cols)?;
        let outer: Vec<Filter> = back.filters;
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
        let Some(cc) = self.compiled(c, &ops) else {
            return internal();
        };
        for x in &cols {
            if self.col_table(*x)? != t {
                return match c {
                    Cond::In { exprs, rows } if exprs.len() == cols.len() => {
                        self.listed_filters(&cols, rows).map(Ok)
                    }
                    _ => self.cross_filters(&cc, &cols),
                };
            }
        }
        if cols.len() == 1 {
            let d = self.col(first)?;
            self.tick(d.values.len())?;
            let allowed: Vec<bool> = d
                .values
                .cells()
                .map(|x| cc.holds(std::slice::from_ref(&V::of_cell(&x))))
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
                            .map_or(V::Blank, |code| V::of_code(&d.values, code))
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

    /// The condition `c` on columns, `ops` of it in the order of the values it is given.
    fn compiled(&self, c: &Cond, ops: &[&Operand]) -> Option<CCond> {
        let model = self.model;
        let texts = |o: &Operand| match o {
            Operand::Col { table, .. } => Matched {
                listed: Some(crate::datasrc::relationship_keys(model)),
                compared: column_texts(model, table),
            },
            _ => Matched::default(),
        };
        CCond::compile(c, &|o| ops.iter().position(|x| *x == o), &texts, self.lang)
    }

    /// A condition over columns of several tables (a data-point selection's whole tuples,
    /// docs/dev/view-snapshot.md "Interactions"): applied on each table whose active many-to-one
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
                (*rw != NONE)
                    .then(|| d.codes.get(*rw as usize))
                    .flatten()
                    .map_or(V::Blank, |code| V::of_code(&d.values, code))
            })
            .collect())
    }

    /// The row reached from each of the `n` rows of a table through the relationships `hops`
    /// (many-to-one, in order): [`NONE`] where some step finds no row.
    fn rows_via(&mut self, hops: &[usize], n: usize) -> Result<Vec<u32>, Fail> {
        let mut cur: Option<Vec<u32>> = None;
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
            let to = |code: u32| {
                let t = map.get(code as usize).copied().filter(|m| *m != NONE);
                t.and_then(|t| first.get(t as usize).copied()).unwrap_or(NONE)
            };
            cur = Some(match cur {
                None => bicraft_scan::mapped(fd.codes.col(), to),
                Some(cur) => bicraft_scan::pool::table(n, |i| {
                    let row = cur.get(i).copied().unwrap_or(NONE);
                    fd.codes.get(row as usize).map_or(NONE, to)
                }),
            });
        }
        let mut cur = cur.unwrap_or_else(|| (0..n).map(|r| u32::try_from(r).unwrap_or(NONE)).collect());
        cur.resize(n, NONE);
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

    /// A measure or an aggregation, as the plan by blocks takes it; `None`: neither, or not there.
    fn operand_item(&mut self, o: &Operand) -> Option<batch::callers::Item> {
        match o {
            Operand::Measure { table, name } => {
                let def = self.measure_def(Some(table), name);
                def.or_else(|| self.measure_def(None, name))
                    .map(batch::callers::Item::Measure)
            }
            Operand::Agg {
                table,
                column,
                function,
            } => Some(batch::callers::Item::Agg(
                agg_of_pbir(function)?,
                self.col_id(table, column)?,
            )),
            Operand::Col { .. } => None,
        }
    }

    /// What a top N filter ranks the values `combos` of `c` by, computed for all of them at once
    /// ([`Engine::cell_form`]); `None` when it cannot be.
    fn scores(&mut self, t: &TopN, fc: &FCtx, c: ColId, combos: &Combos) -> Result<Option<Vec<V>>, Fail> {
        let def;
        let item = match &t.by {
            Operand::Measure { table, name } => {
                match self
                    .measure_def(Some(table), name)
                    .or_else(|| self.measure_def(None, name))
                {
                    Some(d) => {
                        def = d;
                        CellItem::Measure(&def)
                    }
                    None => return Ok(None),
                }
            }
            Operand::Agg {
                table,
                column,
                function,
            } => match (agg_of_pbir(function), self.col_id(table, column)) {
                (Some(agg), Some(of)) => CellItem::Agg(agg, of),
                _ => return Ok(None),
            },
            Operand::Col { .. } => return Ok(None),
        };
        let env = Env::new();
        let scope = Scope {
            fc,
            rc: &[],
            env: &env,
            depth: 0,
            mdepth: 0,
        };
        if combos.len() > max_column_candidates() || !self.cells_apply(&scope, &[c], combos) {
            return Ok(None);
        }
        let mut sums = Vec::new();
        self.cell_sums(item, &env, &mut sums, 0);
        self.prefetch_sums(&sums, fc, &[c])?;
        let values = self.cell_form(item, &scope, fc, &[c], combos)?;
        Ok(values.map(|(values, _)| values))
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
        let mut combos = Combos::new(1);
        combos.codes = ListCodes::Own(self.values_codes(fc, c, true)?);
        combos.len = combos.codes.len();
        let n = combos.len;
        let _scores = self.charge_bytes(
            &|| format!("the {n} values a top N filter ranks"),
            n.saturating_mul(size_of::<V>().saturating_add(8)),
        )?;
        let planned = match self.operand_item(&t.by).filter(|_| n > 0) {
            Some(item) => self.cells_by_plan(&[item], fc, &[c], &combos).transpose()?,
            None => None,
        };
        let planned = planned.and_then(|made| made.into_iter().next());
        let planned = planned.map(|v| v.into_iter().map(|v| v.map_err(|e| Fail::clone(&e))).collect());
        let values = match planned.transpose()? {
            Some(values) => Some(values),
            None => self.scores(t, fc, c, &combos)?,
        };
        let values = match values {
            Some(values) => values,
            None if n > max_candidates() => {
                return Ok(Err(format!(
                    "a top N filter over more than {} values",
                    if n > max_column_candidates() {
                        most_rows()
                    } else {
                        MAX_CANDIDATES
                    }
                )));
            }
            None => {
                let mut values = Vec::with_capacity(n);
                for code in combos.codes.iter() {
                    let mut sub = fc.child();
                    sub.filters.push(self.codes_filter(c, &[*code])?);
                    match self.operand_value(&t.by, &sub)? {
                        Ok(v) => values.push(v),
                        Err(e) => return Ok(Err(e)),
                    }
                }
                values
            }
        };
        let codes = combos.codes.iter().copied();
        let mut scored: Vec<(u32, V)> = codes.zip(values).filter(|(_, v)| !v.is_blank()).collect();
        let lang = self.lang;
        // the best first
        let cmp = |a: &V, b: &V| {
            let o = tables::sort_cmp(lang, a, b);
            if t.desc { o.reverse() } else { o }
        };
        self.tick(scored.len())?;
        match t.n.checked_sub(1) {
            None => scored.clear(),
            Some(last) if last < scored.len() => {
                let (_, (_, nth), _) = scored.select_nth_unstable_by(last, |a, b| cmp(&a.1, &b.1));
                let nth = nth.clone();
                scored.retain(|(_, v)| cmp(v, &nth) != Ordering::Greater);
            }
            Some(_) => {}
        }
        let keep: Vec<u32> = scored.iter().map(|(code, _)| *code).collect();
        Ok(Ok(self.codes_filter(c, &keep)?))
    }

    /// The filter context of a visual's outer filters (column conditions, then top N filters
    /// evaluated in them). One that cannot be applied refuses the question: without it the values are others
    /// (G1109).
    fn outer_ctx(&mut self, items: &[Item]) -> Result<FCtx, Fail> {
        let mut fc = FCtx::default();
        self.keep_over_tables(items)?;
        for it in items {
            if let Item::Cond(c) = it {
                match self.cond_filter(c)? {
                    Ok(f) => fc.filters.extend(f),
                    Err(e) => return unsupported(e),
                }
            }
        }
        // (the values the first N are told by are those of a visual: `ALLSELECTED` goes back to its other filters)
        self.shown_under(&fc);
        let mut tops = Vec::new();
        for it in items {
            if let Item::TopN(t) = it {
                match self.top_n(t, &fc)? {
                    Ok(f) => tops.push(f),
                    Err(e) => return unsupported(e),
                }
            }
        }
        // scoring the top N memoized visible rows without them: the context changes here
        if !tops.is_empty() {
            fc.memo.get_mut().clear();
        }
        fc.filters.extend(tops);
        self.shown_under(&fc);
        Ok(fc)
    }

    /// The groups shown from here on are under the filters `fc`, which `ALLSELECTED` goes back to.
    fn shown_under(&mut self, fc: &FCtx) {
        self.outer = FCtx {
            visual: true,
            ..fc.child()
        };
    }
}

/// Visible rows of tables (by lower-cased name) under a visual's outer filters; `None`: nothing
/// filters the table.
pub(super) type Masks = HashMap<String, Option<Arc<Vec<bool>>>>;

/// The visible rows of `tables` under the outer filters `items`, for the fast path.
pub(super) fn masks(ctx: &mut Ctx<'_>, items: &[Item], tables: &[String]) -> Result<Masks, Fail> {
    let mut eng = Engine::new(ctx);
    let fc = eng.outer_ctx(items)?;
    let mut out = Masks::new();
    for t in tables {
        let Some(ti) = eng.table_id(t) else {
            continue;
        };
        out.insert(t.to_lowercase(), eng.mask(&fc, ti)?);
    }
    Ok(out)
}

/// Whether the outer filters `items` leave the blank member of `table`, that of the related rows which match
/// none of its rows (`preview_slicer_items.rs`).
pub(super) fn blank_member_passes(ctx: &mut Ctx<'_>, items: &[Item], table: &str) -> Result<bool, Fail> {
    if items.is_empty() {
        return Ok(true);
    }
    let mut eng = Engine::new(ctx);
    let fc = eng.outer_ctx(items)?;
    let Some(t) = eng.table_id(table) else {
        return Ok(false);
    };
    let rows = eng.rows(t)?;
    let mask = eng.mask(&fc, t)?;
    Ok(visible(mask.as_ref(), rows))
}

/// Whether a row of `table` that the outer filters `items` leave is blank in every one of `columns`.
pub(super) fn has_own_blank(
    ctx: &mut Ctx<'_>,
    items: &[Item],
    table: &str,
    columns: &[&str],
) -> Result<bool, Fail> {
    let mut eng = Engine::new(ctx);
    let Some(t) = eng.table_id(table) else {
        return Ok(false);
    };
    let mut data = Vec::new();
    for c in columns {
        let Some(c) = eng.col_id(table, c) else {
            return Ok(false);
        };
        let d = eng.col(c)?;
        if d.codes.known_blank() == Some(false) {
            return Ok(false);
        }
        data.push(d);
    }
    let fc = eng.outer_ctx(items)?;
    let rows = eng.visible_rows(&fc, t)?;
    Ok(rows
        .iter()
        .any(|r| data.iter().all(|d| d.codes.get(*r as usize) == Some(0))))
}

/// The one of `tables` that leads to all of them by many-to-one relationships.
pub(super) fn leading_table<'t>(ctx: &mut Ctx<'_>, tables: &[&'t str]) -> Option<&'t str> {
    let eng = Engine::new(ctx);
    let ids: Vec<TabId> = tables.iter().filter_map(|t| eng.table_id(t)).collect();
    if ids.len() != tables.len() {
        return None;
    }
    let leads = |t: &TabId| {
        let reached = eng.expanded(*t);
        ids.iter().all(|x| reached.iter().any(|(r, _)| r == x))
    };
    ids.iter().position(leads).and_then(|i| tables.get(i).copied())
}

/// Whether some related row matches no row of `table`. The rows of DirectQuery tables are not read for
/// this: their sources tell the distinct keys ([`Engine::by_keys`]).
pub(super) fn has_blank_member(ctx: &mut Ctx<'_>, table: &str) -> Result<bool, Fail> {
    let mut eng = Engine::new(ctx);
    eng.by_keys = true;
    match eng.table_id(table) {
        Some(t) => eng.has_blank_row(t),
        None => Ok(false),
    }
}

// ---------------------------------------------------------------------------------------------
// visuals
// ---------------------------------------------------------------------------------------------

/// Whether questions are evaluated by blocks (`preview_eval_batch.rs`).
pub(super) fn by_blocks() -> bool {
    batch::on()
}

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

/// Whether every value of the visual is one aggregation whose result is the same whatever the order
/// its rows are added in: a count, a minimum, a maximum, or a sum of whole numbers or Currency (a
/// sum of real numbers differs in its last digits, and an average or an expression may).
pub(super) fn exact_values(ctx: &mut Ctx<'_>, v: &Visual, q: &Query<'_>) -> Result<bool, Fail> {
    let mut eng = Engine::new(ctx);
    let (fields, ..) = visual_fields(&mut eng, v, q)?;
    for f in &fields {
        let (agg, c) = match f {
            Field::Group(_) => continue,
            Field::Agg(agg, c) => (*agg, *c),
            Field::Measure(def) => {
                let Some(Expr::Call { name, args, .. }) = &def.expr else {
                    return Ok(false);
                };
                match (
                    agg_function(&name.to_ascii_uppercase(), args.len()),
                    args.as_slice(),
                ) {
                    (Some(agg), [Some(c @ Expr::Column { .. })]) => (agg, eng.col_arg(c, &[], name)?),
                    (None, [Some(Expr::Name { .. })]) if name.eq_ignore_ascii_case("COUNTROWS") => continue,
                    _ => return Ok(false),
                }
            }
        };
        let exact = match agg {
            Agg::CountRows
            | Agg::Count
            | Agg::CountBlank
            | Agg::Distinct
            | Agg::DistinctNoBlank
            | Agg::Min
            | Agg::Max => true,
            Agg::Sum => {
                let d = eng.col(c)?;
                let (_, currency, whole) = d.kinds();
                currency || whole
            }
            Agg::Avg
            | Agg::Median
            | Agg::Percentile(_)
            | Agg::StdDev
            | Agg::Var
            | Agg::StdDevP
            | Agg::VarP => false,
        };
        if !exact {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Evaluates a visual like `SUMMARIZECOLUMNS(group columns, outer filters, values…)`, plus the
/// query's hidden fields. `wide`: up to [`MAX_COLUMN_CANDIDATES`] combinations, their values
/// computed over all of them at once ([`column_rows`]) or, when they are more than may be evaluated one by one,
/// refused as past the cap.
pub(super) fn evaluate(ctx: &mut Ctx<'_>, v: &Visual, q: &Query<'_>, wide: bool) -> Result<Grid, Fail> {
    evaluate_among(ctx, v, q, wide.then(max_column_candidates))
}

/// [`evaluate`] over `most` combinations, their values computed over all of them at once; `None`: over the few that may
/// be evaluated one by one.
fn evaluate_among(ctx: &mut Ctx<'_>, v: &Visual, q: &Query<'_>, most: Option<usize>) -> Result<Grid, Fail> {
    for assumes in [true, false] {
        if let Some(grid) = evaluate_assuming(ctx, v, q, most, assumes)? {
            return Ok(grid);
        }
    }
    internal()
}

/// [`evaluate_among`]; `None`: a blank member was taken to be there (`assumes`) that may not be, and shows a value.
fn evaluate_assuming(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    q: &Query<'_>,
    most: Option<usize>,
    assumes: bool,
) -> Result<Option<Grid>, Fail> {
    let wide = most.is_some();
    let mut eng = Engine::of_visual(ctx);
    if eng.ctx.limits.top_rows && batch::on() {
        // (an export has its own time, from the listing of its combinations on: 10 million take some 5 s on one thread)
        let most = first::deadline(eng.ctx.limits.budget).saturating_add(visual_time());
        eng.max_time = eng.max_time.max(most);
    }
    let (fields, columns_json, group_names) = visual_fields(&mut eng, v, q)?;
    let mut named = String::new();
    let mut read = eng.group_cols.clone();
    for f in &fields {
        match f {
            Field::Measure(def) => named.push_str(&bicraft_daxlang::bracket(&def.name)),
            Field::Agg(_, c) => read.push(*c),
            Field::Group(_) => {}
        }
    }
    eng.ready_together(&named, &read, &std::collections::BTreeSet::new());
    let shown = v.fields.len();
    let base = eng.outer_ctx(q.filters)?;

    // candidate rows: existing combinations per table among the rows the outer filters leave,
    // crossed between tables
    let groups = eng.group_cols.clone();
    let cap = eng.max_candidates;
    if let Some(most) = most {
        eng.max_candidates = most;
        eng.many_crossed = Some(cap);
    }
    // (without a value, no candidate is dropped after)
    let valued = fields.iter().take(shown).any(|f| !matches!(f, Field::Group(_)));
    // (a measure condition is a value of the query though the visual does not show it)
    let narrowed = Narrowed::of(valued || q.conditions);
    let shown_values = fields.iter().take(shown).filter_map(Field::item);
    let behind = match valued {
        true => eng.rows_behind(shown_values, &Env::new(), &base, &groups),
        false => None,
    };
    let named = |i: usize, e: Fail| super::in_field(v, q, i, e);
    // (by blocks: a blank member shows where a value does, and a DirectQuery source is asked whether there is one only then)
    let mut untold: Vec<TabId> = Vec::new();
    if assumes && valued && batch::on() {
        for g in &groups {
            let t = eng.col_table(*g)?;
            if !untold.contains(&t) && eng.blank_not_told(t) && !eng.hides_blank(t) {
                untold.push(t);
            }
        }
    }
    eng.blank_assumed.clone_from(&untold);
    let candidates = eng.listing(valued, |eng| {
        eng.combos_shown(&base, &groups, narrowed, behind.as_deref())
    });
    eng.blank_assumed.clear();
    let assumed = !untold.is_empty();
    eng.blank_untold = untold;
    if assumed && candidates.is_err() {
        return Ok(None);
    }
    let candidates = candidates?;
    if groups.is_empty() {
        let measures = fields.iter().filter_map(|f| match f {
            Field::Measure(def) => def.expr.as_ref(),
            _ => None,
        });
        eng.alone = eng.one_cell(measures);
    }
    let values = fields.iter().filter_map(Field::item);
    // (by blocks, dates are read for all the cells at once)
    if !batch::on() {
        eng.read_dates_first(values, &base, &groups, &candidates)?;
    }
    let is_group: Vec<bool> = fields.iter().map(|f| matches!(f, Field::Group(_))).collect();
    let order = (v, is_group.as_slice(), group_names.as_slice());
    let mut total = super::Total::All;
    // (an export writes the first rows alone, of many times as many)
    let first = match valued && q.extra.is_empty() && !q.conditions {
        true => {
            let cells = (&base, groups.as_slice(), &candidates);
            chosen::first_of(&mut eng, &fields, cells, (order, &named))
        }
        false => Ok(None),
    };
    if !eng.blank_untold.is_empty() && !matches!(first, Ok(None)) {
        return Ok(None);
    }
    if let Some(chosen::First { rows, total, mixed }) = first? {
        let mut columns_json = columns_json;
        for f in mixed {
            if let Some(c) = columns_json.get_mut(f).and_then(Value::as_object_mut) {
                c.insert(super::MIXED.into(), Value::Bool(true));
            }
        }
        return Ok(Some(Grid {
            columns: columns_json,
            is_group,
            groups: group_names,
            rows,
            total,
            reduced: None,
        }));
    }
    let made = column_rows(
        &mut eng,
        &fields,
        shown,
        &base,
        &groups,
        &candidates,
        (order, &named),
    );
    if !eng.blank_untold.is_empty() {
        return Ok(None);
    }
    // (what stops the values of so many at once may not stop those of the first ones: the caller sees that they are many)
    let many = wide && candidates.len() > cap;
    let made = match made {
        Err(Fail::Unsupported(r)) if many && r != crate::CANCELLED => unsupported(format!(
            "more than {cap} {CANDIDATES_CAP}; all of them at once: {r}"
        )),
        made => made,
    };
    let table = match made? {
        Some((rows, all)) => {
            total = all;
            rows
        }
        None if many => return unsupported(format!("more than {cap} {CANDIDATES_CAP}")),
        None => {
            let mut rows: Vec<Vec<Out>> = Vec::new();
            for cand in candidates.iter() {
                rows.extend(candidate_row(
                    &mut eng, &fields, shown, &base, &groups, cand, false, &named,
                )?);
            }
            rows
        }
    };
    Ok(Some(Grid {
        columns: columns_json,
        is_group,
        groups: group_names,
        rows: table,
        total,
        reduced: None,
    }))
}

/// The row of candidate `cand` (a code per grouping column of `groups`): each of
/// `fields` evaluated in the outer context `base` narrowed to the candidate's codes; `None` when
/// every visible value is blank (the visual drops that row). `held`: some row of the grouping
/// columns' one table holds the candidate under `base` (an export's group,
/// `preview_eval_first.rs`), so their distinct values in its context are its codes. `named`: the
/// error of a field, by its place ([`super::in_field`]).
#[allow(clippy::too_many_arguments)]
fn candidate_row(
    eng: &mut Engine<'_, '_>,
    fields: &[Field],
    shown: usize,
    base: &FCtx,
    groups: &[ColId],
    cand: &[u32],
    held: bool,
    named: &dyn Fn(usize, Fail) -> Fail,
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
    row_of(eng, fields, shown, groups, cand, |eng, i, f| {
        let value = match f {
            Field::Group(_) => internal(),
            Field::Measure(def) => eng.eval_measure(def, &scope),
            Field::Agg(agg, c) => eng.aggregate(*agg, *c, &fc),
        };
        value.map_err(|e| named(i, e))
    })
}

#[cfg(test)]
thread_local! {
    /// The cells of which a row was made on this thread.
    pub(in crate::preview) static ROWS_MADE: Cell<usize> = const { Cell::new(0) };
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
    #[cfg(test)]
    ROWS_MADE.with(|n| n.set(n.get().saturating_add(1)));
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
    (order, named): (Ordered<'_>, Named<'_>),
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
    if let Some(counted) = planned_rows(eng, (fields, shown), base, groups, candidates, (order, named))? {
        return Ok(Some(counted));
    }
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
    // (those whose scans hold the others' come first; an error is told in its turn)
    let mut made: Vec<Option<(Vec<V>, mem::Charge)>> = Vec::new();
    made.resize_with(items.len(), || None);
    for i in eng.items_first(&items) {
        if let (Some(Some(item)), Some(slot)) = (items.get(i), made.get_mut(i))
            && let Ok(column) = eng.cell_form(*item, &scope, base, groups, candidates)
        {
            *slot = column;
        }
    }
    for (item, made) in items.into_iter().zip(made) {
        columns.push(match item {
            _ if made.is_some() => made,
            None => None,
            Some(item) => match eng.cell_form(item, &scope, base, groups, candidates)? {
                Some(c) => Some(c),
                None => return Ok(None),
            },
        });
    }
    if eng.ctx.st.as_columns.wants(candidates.len()) {
        let values = |c: &Option<Charged>| {
            let (values, _) = c.as_ref()?;
            Some(super::columns::column(values.iter().map(|x| x.clone().out())))
        };
        let cells = columns.iter().map(values).collect();
        if let Some((made, n)) = kept_as_columns(eng, (fields, shown), groups, candidates, cells, order)? {
            eng.ctx.st.as_columns = AsColumns::Made(made);
            return Ok(Some((Vec::new(), super::Total::Counted(n))));
        }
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

/// The rows of `candidates`, in their order, as [`column_rows`] gives them, their values computed by the plan by blocks; `None`: it is off, or
/// leaves one of them.
fn planned_rows(
    eng: &mut Engine<'_, '_>,
    (fields, shown): (&[Field], usize),
    base: &FCtx,
    groups: &[ColId],
    candidates: &Combos,
    (order, named): (Ordered<'_>, Named<'_>),
) -> Result<Option<Counted>, Fail> {
    let untold = std::mem::take(&mut eng.blank_untold);
    let made = planned_columns(eng, fields, base, groups, candidates);
    if !untold.is_empty() {
        let sure = match &made {
            Some(Ok(made)) => {
                let values = || {
                    (0..fields.len().min(shown)).filter(|f| fields.get(*f).and_then(Field::item).is_some())
                };
                let shows = |i: usize| values().any(|f| made.at(f, i).map_or(true, |v| !v.is_blank()));
                !doubted(eng, &shows, &untold, groups, candidates)?
            }
            _ => false,
        };
        if !sure {
            eng.blank_untold = untold;
            return Ok(Some((Vec::new(), super::Total::All)));
        }
    }
    let Some(made) = made else {
        return Ok(None);
    };
    let made = made?;
    if eng.ctx.st.as_columns.wants(candidates.len()) {
        made.told(fields, named)?;
        let cells = (0..fields.len()).map(|f| made.cells(f)).collect();
        if let Some((made, n)) = kept_as_columns(eng, (fields, shown), groups, candidates, cells, order)? {
            eng.ctx.st.as_columns = AsColumns::Made(made);
            return Ok(Some((Vec::new(), super::Total::Counted(n))));
        }
    }
    let mut rows = Vec::new();
    for (i, cand) in candidates.iter().enumerate() {
        if i % 4096 == 0 {
            eng.tick(0)?;
        }
        let row = row_of(eng, fields, shown, groups, cand, |_, f, _| {
            made.at(f, i).map_err(|e| named(f, e))
        })?;
        rows.extend(row);
    }
    Ok(Some((rows, super::Total::All)))
}

/// Whether a member of `candidates` that is the blank one of a table of `untold`, taken to be there, shows a value and is not.
/// `shows`: whether the member of a place shows one.
fn doubted(
    eng: &mut Engine<'_, '_>,
    shows: &dyn Fn(usize) -> bool,
    untold: &[TabId],
    groups: &[ColId],
    candidates: &Combos,
) -> Result<bool, Fail> {
    for t in untold {
        let mut own = Vec::with_capacity(groups.len());
        for g in groups {
            own.push(eng.col_table(*g)? == *t);
        }
        let blank = |cand: &[u32]| cand.iter().zip(&own).all(|(code, own)| !own || *code == 0);
        let some = (candidates.iter().enumerate()).any(|(i, cand)| blank(cand) && shows(i));
        if some && !eng.has_blank_row(*t)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Values, and the memory counted for them.
type Charged = (Vec<V>, mem::Charge);

/// The values of a visual's fields in cells, and which column of them each field has; past them all, one that is not
/// a value or was not asked for.
struct Planned {
    values: batch::callers::InCells,
    places: Vec<usize>,
}

impl Planned {
    /// Whether each row shows a value; `None`: all do.
    fn shown(&self) -> Option<Vec<bool>> {
        self.values.shown()
    }

    /// The error of the first row that has one, and of its first field that does.
    fn told(&self, fields: &[Field], named: Named<'_>) -> Result<(), Fail> {
        let first = (0..fields.len())
            .filter_map(|f| Some((self.values.first_error(*self.places.get(f)?)?, f)))
            .min();
        if let Some((i, f)) = first {
            self.at(f, i).map_err(|e| named(f, e))?;
        }
        Ok(())
    }

    /// The values of the field `f`, as rows held as columns have them; `None`: it is not one.
    fn cells(&self, f: usize) -> Option<Cells> {
        self.values.cells(*self.places.get(f)?)
    }

    /// Whether the field `f` has a value that is neither a text nor a blank.
    fn has_others(&self, f: usize) -> bool {
        self.places.get(f).is_some_and(|k| self.values.has_others(*k))
    }

    /// The value of the field `f` in the cell `i`.
    fn at(&self, f: usize, i: usize) -> Result<V, Fail> {
        match self.places.get(f).and_then(|k| self.values.at(*k, i)) {
            Some(v) => v,
            None => internal(),
        }
    }
}

impl Planned {
    /// The values of those of `fields` that `wanted` names, in the cells `cells`; `None`: the plan by blocks is off, leaves one of
    /// them, or there is none. `levels`: with those of the levels of the visual that are to be asked after them.
    fn of(
        eng: &mut Engine<'_, '_>,
        fields: &[Field],
        wanted: &dyn Fn(usize) -> bool,
        (base, groups, cells): (&FCtx, &[ColId], &Combos),
        levels: bool,
    ) -> Option<Result<Planned, Fail>> {
        let mut items = Vec::new();
        let mut places = Vec::with_capacity(fields.len());
        for (i, f) in fields.iter().enumerate() {
            let item = match f {
                Field::Measure(def) if wanted(i) => Some(batch::callers::Item::Measure(Rc::clone(def))),
                Field::Agg(agg, c) if wanted(i) => Some(batch::callers::Item::Agg(*agg, *c)),
                _ => None,
            };
            places.push(item.as_ref().map_or(usize::MAX, |_| items.len()));
            items.extend(item);
        }
        if items.is_empty() {
            return None;
        }
        let n = cells.len();
        let bytes = n.saturating_mul(items.len()).saturating_mul(VALUE_BYTES);
        if batch::on()
            && let Err(e) = eng.charge_bytes(&|| format!("the values of a visual in {n} cells"), bytes)
        {
            return Some(Err(e));
        }
        if let Some(values) = eng.level_made(&items, base, groups, cells) {
            return Some(Ok(Planned { values, places }));
        }
        let with_levels = match levels {
            true => eng.with_levels((fields, &items), base, groups, cells),
            false => None,
        };
        let made = match with_levels {
            Some(made) => made,
            None => eng.held_by_plan(&items, base, groups, cells)?,
        };
        Some(made.map(|values| Planned { values, places }))
    }
}

/// The values of `fields` in the cells `cells`, by the plan by blocks; `None`: it is off, leaves one of them, or there is none.
fn planned_columns(
    eng: &mut Engine<'_, '_>,
    fields: &[Field],
    base: &FCtx,
    groups: &[ColId],
    cells: &Combos,
) -> Option<Result<Planned, Fail>> {
    Planned::of(eng, fields, &|_| true, (base, groups, cells), true)
}

/// The error of a field, by its place ([`super::in_field`]).
type Named<'f> = &'f dyn Fn(usize, Fail) -> Fail;

/// A visual's rows, and how many it has.
type Counted = (Vec<Vec<Out>>, super::Total);

/// The rows of [`column_rows`] kept as columns, and how many there are; `None` for an order they
/// do not make.
fn kept_as_columns(
    eng: &mut Engine<'_, '_>,
    (fields, shown): (&[Field], usize),
    groups: &[ColId],
    candidates: &Combos,
    columns: Vec<Option<Cells>>,
    order: Ordered<'_>,
) -> Result<Option<(ColumnRows, usize)>, Fail> {
    let cap = eng.ctx.st.as_columns.most(eng.ctx.limits);
    let mut cells = Vec::with_capacity(fields.len());
    for (f, column) in fields.iter().zip(columns) {
        cells.push(match (f, column) {
            (Field::Group(g), _) => match groups.get(*g) {
                Some(c) => Cells::Group(*g, eng.col(*c)?),
                None => return internal(),
            },
            (_, Some(values)) => values,
            _ => return internal(),
        });
    }
    let Some(by) = sort_by(eng.ctx, order, &cells) else {
        return Ok(None);
    };
    eng.tick(candidates.len())?;
    Ok(ColumnRows::sorted(
        (cells, shown),
        candidates.codes.to_vec(),
        candidates.width,
        &by,
        cap,
        |c: &CellValue| V::of_cell(c).out(),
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

/// The type of the values of each of `fields`, those of a visual filtered by `filters`; `None`: not known.
pub(super) fn field_types(ctx: &mut Ctx<'_>, fields: &[FieldRef], filters: &[Item]) -> Vec<Option<DataType>> {
    let mut eng = Engine::new(ctx);
    // what the calculation items of a model that has some do to a measure
    let grouped = (!eng.groups.is_empty()).then(|| {
        let by: Vec<ColId> = fields
            .iter()
            .filter_map(|f| match f {
                FieldRef::Column { table, column } => eng.col_id(table, column),
                _ => None,
            })
            .collect();
        let conds: Vec<Item> = filters
            .iter()
            .filter(|i| matches!(i, Item::Cond(_)))
            .cloned()
            .collect();
        (eng.outer_ctx(&conds).unwrap_or_default(), by)
    });
    let of = |eng: &mut Engine<'_, '_>, table: &str, column: &str| {
        let c = eng.col_id(table, column)?;
        eng.col_type(c)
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
                    Some(DataType::Int64)
                }
                Agg::Avg | Agg::Median | Agg::StdDevP => of(&mut eng, table, column)
                    .filter(|t| *t == DataType::Decimal)
                    .or(Some(DataType::Double)),
                _ => Some(DataType::Double),
            },
            FieldRef::Measure { table, measure } => {
                let def = eng
                    .measure_def(Some(table), measure)
                    .or_else(|| eng.measure_def(None, measure))?;
                if let Some((fc, by)) = &grouped {
                    return eng.shown_type(&def, fc, by);
                }
                let e = def.expr.as_ref()?;
                // (as arithmetic on its value does: `DIVIDE` of a Currency value gives one)
                eng.typing(&Env::new(), true, (&[], None), |eng| eng.static_type(e, 0))
                    .or_else(|| eng.static_type(e, 0))
            }
            FieldRef::Other { .. } => None,
        })
        .collect()
}

/// [`values_in`] by the plan by blocks; `None`: it is off, or leaves one of them.
fn planned_values(
    eng: &mut Engine<'_, '_>,
    fields: &[FieldRef],
    base: &FCtx,
) -> Option<Result<Vec<Out>, Fail>> {
    let mut items = Vec::new();
    for field in fields {
        items.push(match field {
            FieldRef::Column { .. } => continue,
            FieldRef::Measure { table, measure } => {
                let def = eng.measure_def(Some(table), measure);
                batch::callers::Item::Measure(def.or_else(|| eng.measure_def(None, measure))?)
            }
            FieldRef::Aggregation {
                table,
                column,
                function,
            } => batch::callers::Item::Agg(agg_of_pbir(function)?, eng.col_id(table, column)?),
            FieldRef::Other { .. } => return None,
        });
    }
    let mut one = Combos::new(0);
    one.push(&[]);
    let made = match eng.level_made(&items, base, &[], &one) {
        Some(made) => made,
        None => match eng.held_by_plan(&items, base, &[], &one)? {
            Ok(made) => made,
            Err(e) => return Some(Err(e)),
        },
    };
    let mut places = 0usize..;
    let value = |field: &FieldRef| match field {
        FieldRef::Column { .. } => Ok(Out::Blank),
        _ => match places.next().and_then(|k| made.at(k, 0)) {
            Some(Ok(v)) => Ok(v.out()),
            Some(Err(e)) => Err(e.of_field(field, None)),
            None => internal(),
        },
    };
    Some(fields.iter().map(value).collect())
}

/// Each of `fields` evaluated in the visual's outer filter context (`filters`) without
/// grouping (a column is blank): the grand totals, and the values a whole-visual conditional
/// format (a title, a background) reads.
pub(super) fn values_in(ctx: &mut Ctx<'_>, fields: &[FieldRef], filters: &[Item]) -> Result<Vec<Out>, Fail> {
    let mut eng = Engine::of_visual(ctx);
    let base = eng.outer_ctx(filters)?;
    if let Some(out) = planned_values(&mut eng, fields, &base) {
        return out;
    }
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
                eng.eval_measure(&def, &scope)
                    .map_err(|e| e.of_field(field, None))?
                    .out()
            }
            FieldRef::Aggregation {
                table,
                column,
                function,
            } => {
                let (Some(agg), Some(c)) = (agg_of_pbir(function), eng.col_id(table, column)) else {
                    return unsupported(format!("aggregation `{function}` of '{table}'[{column}]"));
                };
                eng.aggregate(agg, c, &base)
                    .map_err(|e| e.of_field(field, None))?
                    .out()
            }
            FieldRef::Other { .. } => return unsupported("a hierarchy or expression field"),
        };
        out.push(cell);
    }
    Ok(out)
}

#[cfg(test)]
thread_local! {
    static SHADOWS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Iterations of this thread that made the filters `ALLSELECTED` restores.
#[cfg(test)]
fn shadows_made() -> usize {
    SHADOWS.with(std::cell::Cell::get)
}

#[path = "preview_eval_first.rs"]
pub(super) mod first;

#[path = "preview_eval_adds.rs"]
pub(super) mod adds;

#[path = "preview_eval_chosen.rs"]
mod chosen;

#[path = "preview_eval_formats.rs"]
pub(super) mod formats;

#[path = "preview_eval_calculated.rs"]
pub(super) mod calculated;

#[path = "preview_eval_struct.rs"]
pub(crate) mod structural;

#[path = "preview_eval_rls.rs"]
pub(super) mod rls;

#[path = "preview_eval_rows.rs"]
pub(super) mod rows_calc;

#[path = "preview_eval_tables.rs"]
mod tables;

#[path = "preview_eval_places.rs"]
mod places;

#[path = "preview_eval_levels.rs"]
mod levels;

#[path = "preview_eval_stack.rs"]
pub(super) mod stack;

#[path = "preview_eval_info.rs"]
mod info;

#[path = "preview_eval_metadata.rs"]
mod metadata;

#[path = "preview_eval_mem.rs"]
mod mem;
#[path = "preview_eval_subtotals.rs"]
mod subtotals;
#[path = "preview_eval_topn.rs"]
mod topn;

#[path = "preview_eval_leading.rs"]
pub(super) mod leading;

#[path = "dax_answer.rs"]
pub(crate) mod answer;
#[path = "dax_query.rs"]
pub(crate) mod query;

#[path = "preview_eval_batch.rs"]
pub(crate) mod batch;
#[path = "preview_eval_context.rs"]
mod context;
#[path = "preview_eval_entered.rs"]
pub(super) mod entered;
#[path = "preview_eval_level_values.rs"]
pub(super) mod level_values;
#[path = "preview_eval_values.rs"]
mod values;

#[path = "preview_eval_query_tables.rs"]
mod query_tables;

#[path = "preview_eval_vartypes.rs"]
mod vartypes;

#[path = "preview_eval_nameof.rs"]
mod nameof;

#[path = "preview_eval_text.rs"]
mod text;

#[path = "preview_eval_textof.rs"]
mod textof;

#[path = "preview_eval_pieces.rs"]
mod pieces;

#[path = "preview_eval_math.rs"]
mod math;

#[path = "preview_eval_finance.rs"]
mod finance;

#[path = "preview_eval_bonds.rs"]
mod bonds;

#[path = "preview_eval_stats.rs"]
mod stats;

#[path = "preview_eval_linest.rs"]
mod linest;

#[path = "preview_eval_outer.rs"]
mod outer;

#[path = "preview_eval_described.rs"]
mod described;

#[path = "preview_eval_calc.rs"]
mod calc;
pub(super) use calc::{item_column, item_rows};
pub(super) use tables::chosen_as;

#[path = "preview_eval_lookup.rs"]
mod lookup;

#[path = "preview_eval_more.rs"]
mod more;

#[path = "preview_eval_percentiles.rs"]
mod percentiles;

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

#[path = "preview_eval_keyside.rs"]
mod keyside;

#[path = "preview_eval_once.rs"]
mod once;

#[path = "preview_eval_shared.rs"]
mod shared;

#[path = "preview_eval_cross.rs"]
mod cross;

#[path = "preview_eval_comboset.rs"]
mod comboset;
#[path = "preview_eval_factrows.rs"]
mod factrows;
#[path = "preview_eval_held.rs"]
mod held;
#[path = "preview_eval_inlist.rs"]
mod inlist;
#[path = "preview_eval_limits.rs"]
mod limits;
#[path = "preview_eval_onecell.rs"]
mod onecell;
#[path = "preview_eval_onerow.rs"]
mod onerow;
#[path = "preview_eval_said.rs"]
mod said;
#[path = "preview_eval_together.rs"]
mod together;

#[path = "preview_eval_rowmeasure.rs"]
mod rowmeasure;

#[path = "preview_eval_groupcodes.rs"]
mod groupcodes;

#[path = "preview_eval_ranks.rs"]
mod ranks;

#[path = "preview_eval_tuples.rs"]
mod tuples;

#[path = "preview_eval_ofone.rs"]
mod ofone;

#[path = "preview_eval_readied.rs"]
mod readied;

#[path = "preview_eval_facts.rs"]
mod facts;
#[cfg(test)]
pub(super) use batch::set_by_blocks;
pub(super) use facts::facts_of_counts;

#[path = "preview_eval_made.rs"]
mod made;

#[path = "preview_eval_currentgroup.rs"]
mod currentgroup;

#[path = "preview_eval_sets.rs"]
mod sets;

#[path = "preview_eval_manyrows.rs"]
mod manyrows;

#[path = "preview_eval_rel_texts.rs"]
mod rel_texts;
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
#[path = "preview_eval_little_memory_tests.rs"]
mod little_memory_tests;
#[cfg(test)]
#[path = "preview_eval_made_tests.rs"]
mod made_tests;
#[cfg(test)]
#[path = "preview_eval_percell_tests.rs"]
mod percell_tests;
#[cfg(test)]
#[path = "preview_eval_rowlist_tests.rs"]
mod rowlist_tests;
#[cfg(test)]
#[path = "preview_eval_same_tests.rs"]
mod same_tests;

#[cfg(test)]
#[path = "preview_eval_odd_calendars_tests.rs"]
mod odd_calendars_tests;

#[cfg(test)]
#[path = "preview_eval_whole_tests.rs"]
mod whole_tests;

#[cfg(test)]
#[path = "preview_eval_merged_tests.rs"]
mod merged_tests;

#[cfg(test)]
#[path = "preview_eval_desktop_tests.rs"]
mod desktop_tests;

#[cfg(test)]
#[path = "preview_eval_wrong_tests.rs"]
mod wrong_tests;

#[cfg(test)]
#[path = "preview_eval_fan_tests.rs"]
mod fan_tests;

#[cfg(test)]
#[path = "preview_eval_unseen_tests.rs"]
mod unseen_tests;

#[cfg(test)]
#[path = "preview_eval_far_keys_tests.rs"]
mod far_keys_tests;

#[cfg(test)]
#[path = "preview_eval_key_kinds_tests.rs"]
mod key_kinds_tests;

#[cfg(test)]
#[path = "preview_eval_rls_large_tests.rs"]
mod rls_large_tests;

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
#[path = "preview_eval_fast_edges_tests.rs"]
mod fast_edges_tests;

#[cfg(test)]
#[path = "preview_eval_itershared_tests.rs"]
mod itershared_tests;

#[cfg(test)]
#[path = "preview_eval_aggs_tests.rs"]
mod aggs_tests;

#[cfg(test)]
#[path = "preview_eval_mem_tests.rs"]
mod mem_tests;
#[cfg(test)]
#[path = "preview_eval_topn_narrow_tests.rs"]
mod topn_narrow_tests;
#[cfg(test)]
#[path = "preview_eval_topn_tests.rs"]
mod topn_tests;

#[cfg(test)]
#[path = "preview_eval_first_tests.rs"]
mod first_tests;

#[cfg(test)]
#[path = "preview_eval_leading_tests.rs"]
mod leading_tests;

#[cfg(test)]
#[path = "preview_eval_spread_tests.rs"]
mod spread_tests;

#[cfg(test)]
#[path = "preview_eval_percentiles_tests.rs"]
mod percentiles_tests;

#[cfg(test)]
#[path = "preview_eval_blocks_tests.rs"]
mod blocks_tests;

#[cfg(test)]
#[path = "preview_eval_combined_tests.rs"]
mod combined_tests;

#[cfg(test)]
#[path = "preview_eval_products_tests.rs"]
mod products_tests;

#[cfg(test)]
#[path = "preview_eval_vectors_tests.rs"]
mod vectors_tests;

#[cfg(test)]
#[path = "preview_eval_iterx_tests.rs"]
mod iterx_tests;

#[cfg(test)]
#[path = "preview_eval_once_tests.rs"]
mod once_tests;

#[cfg(test)]
#[path = "preview_eval_rowaxes_tests.rs"]
mod rowaxes_tests;

#[cfg(test)]
#[path = "preview_eval_cells_tests.rs"]
mod cells_tests;

#[cfg(test)]
#[path = "preview_eval_periods_tests.rs"]
mod periods_tests;

#[cfg(test)]
#[path = "preview_eval_one_scan_tests.rs"]
mod one_scan_tests;

#[cfg(test)]
#[path = "preview_eval_upto_tests.rs"]
mod upto_tests;

#[cfg(test)]
#[path = "preview_eval_refold_tests.rs"]
mod refold_tests;

#[cfg(test)]
#[path = "preview_eval_catalog_tests.rs"]
mod catalog_tests;

#[cfg(test)]
#[path = "preview_eval_edges_tests.rs"]
mod edges_tests;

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
#[path = "preview_eval_errors_tests.rs"]
mod errors_tests;

#[cfg(test)]
#[path = "preview_eval_past_currency_tests.rs"]
mod past_currency_tests;

#[cfg(test)]
#[path = "preview_eval_rowkeys_tests.rs"]
mod rowkeys_tests;

#[cfg(test)]
#[path = "preview_eval_texteq_tests.rs"]
mod texteq_tests;

#[cfg(test)]
#[path = "preview_eval_arranged_tests.rs"]
mod arranged_tests;

#[cfg(test)]
#[path = "preview_eval_ranks_tests.rs"]
mod ranks_tests;

#[cfg(test)]
#[path = "preview_eval_customers_tests.rs"]
mod customers_tests;
