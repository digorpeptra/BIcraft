//! The value of a DirectQuery iterator's row, sent to the source (G141, BIcraft's own design):
//! `SUMX(t, e)` or `SUMX(FILTER(t, c), e)` (`AVERAGEX`, `MINX`, `MAXX`, `COUNTX` too) whose `e`
//! and `c` are made of columns of `t`, `RELATED` columns of tables `t` reaches many-to-one (in one
//! or two relationships),
//! number constants, `+`, `-`, `*`, divisions (`DIVIDE`, `/` by a constant), `IF`, `SWITCH`,
//! comparisons, `IN` lists, `&&`, `||` and `NOT`, written as the M body of the
//! `Table.TransformRows` the grouped query aggregates (`preview_dq_agg.rs`). A comparison of a
//! text column of `t`, or of a `RELATED` text column, with a text constant (`=`, `==`, `<>`, `<`,
//! `<=`, `>`, `>=`, `IN`) is the list of the source's values of the column that the evaluator's
//! own comparison keeps ([`Binder::texts_kept`]), only where the source compares that column
//! exactly; a `RELATED` one is listed on the dimension's joined column. Two such text columns
//! compared with each other are a comparison of their ranks, each built from those lists
//! ([`Binder::texts_compared`]). A column of dates without a time, of `t` or a `RELATED` one, is compared
//! with a date (`dt"…"`, `DATE(…)` of constants), or looked for in a list of them ([`Binder::date_cond`]).
//!
//! Role: convert dax-expression m-expression (direct-query)
//!
//! The M keeps DAX's blanks (docs/formats/model-objects.md "DirectQuery evaluation"): `a + b`
//! and `a - b` are blank only when both sides are and count a blank as 0, so they are
//! `List.Sum({a, -(b)})`; `a * b` is blank when either side is, as M's `*`; a comparison counts a
//! blank as 0, so each side that is not a constant is `(x ?? 0)`; `IN` matches a blank with
//! nothing; `FILTER`'s condition is `if c then e else null`, `IF(c, a)` too, and `IF(c, a, b)`
//! `if c then a else b` (a blank condition is false: the conditions are never null); `SWITCH`
//! is a chain of them, `SWITCH(x, n, v, …)` testing `x IN {n}` (DAX's `SWITCH` matches a blank
//! with nothing). `DIVIDE(x, y)` is blank for a blank or 0 `y` (`x / (if y = 0 then null else
//! y)`; with an alternate result `a`, `if (y ?? 0) = 0 then a else …`). `/` by a constant other
//! than 0 is `x / n`; by anything else it is written as `DIVIDE`, and the rows where DAX divides
//! a value by a blank or 0 into an infinity or NaN (which no source gives the same on every
//! platform: SQL Server and MySQL have neither) are counted. Where that quotient is the row's
//! value (the iterator's value, an `IF` / `SWITCH` branch or a `DIVIDE` alternate of it, maybe
//! negated), the dividend is not a Currency (DAX refuses to divide one by 0) and the divisor a
//! whole number whose 0 is +0 (columns and constants added and subtracted, never negated), they
//! are counted by sign ([`Bound::resolved`]: +∞, -∞, NaN for 0 / 0) and the aggregate is
//! computed from the counts; elsewhere by a guard (below).
//!
//! The values keep DAX's types: whole numbers with doubles, or with Currency (exact sums, and
//! products by whole numbers); a quotient is a double. Currency arithmetic follows the
//! evaluator's (`preview_currency.rs`): a Currency divided by, or multiplied by, a whole number
//! or a double is a Currency, the double of its ten-thousandths divided or multiplied, rounded
//! half away from zero (`Currency.From(Number.RoundAwayFromZero(Double.From(a * 10000) / b) /
//! 10000)`); a number divided by a Currency, two Currency values divided or multiplied are
//! doubles, each Currency as the double of its ten-thousandths over 10 000 (`Double.From(a *
//! 10000) / 10000`). A Currency and a double added are a double, the Currency's nearest one. An `IF` or a
//! `SWITCH` has one type, told by all its branches (docs/formats/dax-functions.md, "One type for an
//! expression"): a Currency where they are Currency and whole numbers, a double where one of them is; each
//! branch is written so. So is a `DIVIDE` of a Currency with a whole alternate; one that mixes a Currency
//! with a double keeps each row's own type, and is, where it is the row's value, bound twice: as every
//! row's double (the Currency rows as the double of their ten-thousandths over 10 000) and as the Currency
//! rows' value alone (the others blank, [`Bound::cur`]); the evaluator's iterator is a Currency over a
//! group whose values are all Currency and a double of every value otherwise, so the grouped query's
//! counts of both say which aggregate is DAX's. Such a mix within a part of the value (`DIVIDE(…) + 1`), a
//! number written with decimals that is whole (`1.0`) as a branch beside a Currency, a Currency rounding
//! within another one, a constant that is not whole in a condition, other text and anything else keep the
//! rows.
//!
//! The guards ([`Bound::guards`]) are the M of row expressions, each 1 for a row whose value the
//! source would not compute as DAX does and null otherwise (one each, so each stays within the
//! source's cap of parts): a division by a blank or 0 of a
//! value that is not blank, a Currency whose ten-thousandths reach 2^53 (above 900 719 925 474;
//! their double would not be exact), a product or quotient to round whose ten-thousandths reach
//! 2^52. Each test holds under the conditions that lead to it (a `FILTER`'s, an `IF`'s branch, a
//! `SWITCH`'s arm, a `DIVIDE`'s alternate), so `IF(b <> 0, a / b)` has no row to count. The
//! grouped query counts them by group, and a visual with any takes the rows.

use bicraft_model::NameCase;
use std::collections::HashMap;
use std::sync::Arc;

use bicraft_dax::ast::Expr;
use bicraft_locale::collation::TextOrder;
use bicraft_model::{Column, DataType, SemanticModel, Table};
use bicraft_vertipaq::system::{EquivalenceKey, TextStorage};

use super::super::super::general::{V, compares};
use super::super::runs;
use super::{data_column, m_text, model_table};

/// Most nodes of a row expression, the cap the source's fold applies too.
const MAX_NODES: usize = bicraft_data::connect::MAX_ROW_NODES;

/// Most values its lists hold in all, the cap the source's fold applies too.
const MAX_LISTED: usize = bicraft_data::connect::MAX_ROW_CONSTANTS;

/// The largest Currency whose ten-thousandths a guard lets the source turn into a double: below
/// 2^53 ten-thousandths, so the double is exact.
const UNITS_MAX: i64 = 900_719_925_474;

/// The largest whole number Currency holds.
const CURRENCY_MAX: i64 = i64::MAX / 10_000;

/// The M condition that the Currency `m` is past what Currency holds.
fn past_currency(m: &str) -> String {
    format!("((({m}) ?? 0) > {CURRENCY_MAX}) or ((({m}) ?? 0) < -{CURRENCY_MAX})")
}

/// The largest double of ten-thousandths a guard lets the source round (2^52): its rounding is a
/// whole number the double holds exactly, far within the Currency's range.
const ROUNDED_MAX: i64 = 4_503_599_627_370_496;

/// How the M of a Currency rounding ([`Binder::round`]) starts.
const ROUNDED: &str = "Currency.From(Number.RoundAwayFromZero(";

/// The numbers a value computes with, as DAX types them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Whole,
    Double,
    Currency,
}

impl Kind {
    fn of(t: DataType) -> Option<Kind> {
        match t {
            DataType::Int64 => Some(Kind::Whole),
            DataType::Double => Some(Kind::Double),
            DataType::Decimal => Some(Kind::Currency),
            _ => None,
        }
    }

    /// The column type of an aggregate of values of this kind.
    pub(super) fn data_type(self) -> DataType {
        match self {
            Kind::Whole => DataType::Int64,
            Kind::Double => DataType::Double,
            Kind::Currency => DataType::Decimal,
        }
    }

    /// `a + b` as they are; a Currency with a double is a double, once it is written as one.
    fn plus(a: Kind, b: Kind) -> Option<Kind> {
        match (a, b) {
            (Kind::Whole, k) | (k, Kind::Whole) => Some(k),
            (Kind::Double, Kind::Double) => Some(Kind::Double),
            (Kind::Currency, Kind::Currency) => Some(Kind::Currency),
            _ => None,
        }
    }

    /// `a * b`: a Currency by a double is rounded to 4 places, two Currency values give a double.
    fn times(a: Kind, b: Kind) -> Option<Kind> {
        match (a, b) {
            (Kind::Whole, k) | (k, Kind::Whole) => Some(k),
            (Kind::Double, Kind::Double) => Some(Kind::Double),
            _ => None,
        }
    }

    /// The values of `IF` / `SWITCH` branches of kinds `a` and `b` as they are: one kind, or whole numbers
    /// with doubles. A Currency beside another kind is written as the kind of both ([`Binder::join`]).
    fn either(a: Kind, b: Kind) -> Option<Kind> {
        match (a, b) {
            _ if a == b => Some(a),
            (Kind::Whole, Kind::Double) | (Kind::Double, Kind::Whole) => Some(Kind::Double),
            _ => None,
        }
    }
}

/// A row expression bound to the model.
pub(super) struct Bound<'m> {
    /// The M body of `each …` over the grouped query's columns.
    pub m: String,
    pub kind: Kind,
    /// The fact's columns it reads.
    pub reads: Vec<&'m Column>,
    /// The M bodies of `each …` that are 1 for a row the source would not compute as DAX does (a
    /// division by a blank or 0, a Currency out of the range the source computes exactly) and
    /// null otherwise, one per test.
    pub guards: Vec<String>,
    /// The divisions by a blank or 0 the source counts instead ([`Resolved`]), one per division.
    pub resolved: Vec<Resolved>,
    /// For a value whose rows mix a Currency with the double of a `DIVIDE` or of its alternate (`m` then holds every
    /// row's double): the M of the Currency rows' value, null on the others' rows. A group whose
    /// values are all Currency (as many values of `cur` as of `m`) gets the Currency aggregate
    /// of `cur`, any other the double one of `m`, as the evaluator's iterators.
    pub cur: Option<String>,
}

/// An `IF` / `SWITCH` branch or a `DIVIDE`'s alternate or quotient: its M, kind, and the
/// conditions that hold where it is bound (for the guards of its conversion to a double).
struct Branch {
    m: String,
    kind: Kind,
    path: Vec<String>,
    /// Whether it is a whole number by its value alone ([`type_is_open`]).
    open: bool,
}

/// `if c then a else b`, a branch `None` blank: `None` when both are.
fn choice(c: &str, a: Option<&str>, b: Option<&str>) -> Option<String> {
    Some(match (a, b) {
        (Some(a), Some(b)) => format!("if {c} then ({a}) else ({b})"),
        (Some(a), None) => format!("if {c} then ({a}) else null"),
        (None, Some(b)) => format!("if not ({c}) then ({b}) else null"),
        (None, None) => return None,
    })
}

/// The M bodies of `each …` that are 1 for a row whose value is DAX's +∞, -∞ or NaN (a value
/// divided by a blank or 0 where that quotient is the row's value) and null otherwise: from the
/// counts by group, the aggregate is DAX's (`preview_dq_agg.rs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Resolved {
    pub pos: String,
    pub neg: String,
    pub nan: String,
}

/// What a row expression asks of the grouped query and of the source.
pub(super) struct Asked<'a, 'm> {
    /// The grouped query's column holding `RELATED(table[column])`, `None` when that table is
    /// not joined.
    pub related: &'a mut dyn FnMut(&'m Table, &'m Column) -> Option<String>,
    /// The distinct values of a text column of the fact, or of a table it reaches with
    /// `RELATED`, as its source holds them, `None` when the source does not compare them exactly
    /// (`preview_dq.rs`, `texts`).
    pub texts: &'a mut dyn FnMut(&'m Table, &'m Column) -> Option<Arc<Vec<String>>>,
    /// Whether the source holds a column as dates without a time.
    pub dates: &'a dyn Fn(&'m Table, &'m Column) -> bool,
    /// Whether the source holds a column of whole numbers of the model as another type of number, which it tells
    /// to be whole ([`bicraft_data::connect::Source::whole_decimals`]).
    pub wide: &'a dyn Fn(&'m Table, &'m Column) -> bool,
    /// Whether the source orders the texts it compares exactly
    /// ([`bicraft_data::connect::Source::folds_text_order`]).
    pub ordered: bool,
}

struct Binder<'b, 'a, 'm> {
    model: &'m SemanticModel,
    fact: &'m Table,
    asked: &'b mut Asked<'a, 'm>,
    reads: Vec<&'m Column>,
    nodes: usize,
    /// How many values the lists written so far hold.
    listed: usize,
    /// In a condition: constants must be whole numbers.
    in_cond: bool,
    /// The M conditions that hold where the expression being bound is evaluated.
    path: Vec<String>,
    /// The M tests of the rows the source would not compute as DAX does, each with its path.
    guards: Vec<String>,
    /// The Currency roundings bound so far (one is never within another).
    rounds: usize,
    /// Whether the expression being bound is the row's value (not a part of it), and negated:
    /// `Some(false)` for the iterator's value, an `IF` / `SWITCH` branch or a `DIVIDE` alternate
    /// of it, `Some(true)` under a `-`.
    tail: Option<bool>,
    /// The tests of the divisions whose infinities are counted ([`Resolved`]), with their path.
    resolved: Vec<[String; 3]>,
    /// The second binding of a mixed value: the Currency rows' value, the other branches blank
    /// ([`Binder::join`]).
    currency: bool,
    /// Whether rows of a Currency and of a double were bound as doubles.
    mixed: bool,
}

/// What one binding of a row expression gives (see [`bind`]).
struct Pass<'m> {
    m: String,
    kind: Kind,
    reads: Vec<&'m Column>,
    guards: Vec<String>,
    resolved: Vec<[String; 3]>,
    mixed: bool,
}

/// `value` (kept by `filter`) bound once: as every row's value, or with `currency` as the
/// Currency rows' value of a mixed one.
fn pass<'m>(
    model: &'m SemanticModel,
    fact: &'m Table,
    value: &Expr,
    filter: Option<&Expr>,
    asked: &mut Asked<'_, 'm>,
    currency: bool,
) -> Option<Pass<'m>> {
    let mut b = Binder {
        model,
        fact,
        reads: Vec::new(),
        nodes: 0,
        listed: 0,
        in_cond: false,
        asked,
        path: Vec::new(),
        guards: Vec::new(),
        rounds: 0,
        tail: None,
        resolved: Vec::new(),
        currency,
        mixed: false,
    };
    let (m, kind) = b.value_at(value, Some(false))?;
    let mut guards = std::mem::take(&mut b.guards);
    let mut resolved = std::mem::take(&mut b.resolved);
    let m = match filter {
        Some(f) => {
            let c = b.cond(f)?;
            // the value's tests hold on the rows the filter keeps; its own on every row
            for g in guards.iter_mut().chain(resolved.iter_mut().flatten()) {
                *g = format!("({c}) and ({g})");
            }
            guards.append(&mut b.guards);
            format!("if {c} then {m} else null")
        }
        None => m,
    };
    Some(Pass {
        m,
        kind,
        reads: b.reads,
        guards,
        resolved,
        mixed: b.mixed,
    })
}

fn is_divide(e: &Expr) -> bool {
    matches!(e, Expr::Call { name, .. } if name.eq_ignore_ascii_case("DIVIDE"))
}

/// How many `DIVIDE` with an alternate result `e` holds.
fn alternates(e: &Expr, depth: usize) -> usize {
    let d = depth.saturating_add(1);
    if d > MAX_NODES {
        return usize::MAX;
    }
    let all =
        |es: &mut dyn Iterator<Item = &Expr>| es.fold(0usize, |n, x| n.saturating_add(alternates(x, d)));
    match e {
        Expr::Unary { operand, .. } => alternates(operand, d),
        Expr::Binary { lhs, rhs, .. } => all(&mut [&**lhs, &**rhs].into_iter()),
        Expr::Chain { operands, .. } => all(&mut operands.iter()),
        Expr::Call { args, .. } => {
            let own = usize::from(is_divide(e) && args.len() > 2);
            own.saturating_add(all(&mut args.iter().flatten()))
        }
        _ => 0,
    }
}

/// Whether an argument of the function `e` is an `IF` or a `SWITCH`.
fn chooses_within(e: &Expr) -> bool {
    let choice = |x: &Expr| matches!(x, Expr::Call { name, .. } if ["IF", "IF.EAGER", "SWITCH"].iter().any(|f| name.eq_ignore_ascii_case(f)));
    matches!(e, Expr::Call { args, .. } if args.iter().flatten().any(choice))
}

/// Whether what `e` holds leaves open here if a mix of a Currency and whole numbers is a Currency by its type: a `DIVIDE`, a
/// number written with decimals, which is whole by its value.
fn type_is_open(e: &Expr, depth: usize) -> bool {
    let d = depth.saturating_add(1);
    if d > MAX_NODES {
        return true;
    }
    match e {
        Expr::Number { text, .. } => text.contains(['.', 'e', 'E']),
        Expr::Unary { operand, .. } => type_is_open(operand, d),
        Expr::Binary { lhs, rhs, .. } => type_is_open(lhs, d) || type_is_open(rhs, d),
        Expr::Chain { operands, .. } => operands.iter().any(|x| type_is_open(x, d)),
        Expr::Call { args, .. } => is_divide(e) || args.iter().flatten().any(|x| type_is_open(x, d)),
        _ => false,
    }
}

/// The value `value` of the fact `fact`'s rows, kept by `filter` (a `FILTER` condition), as the
/// M of a `Table.TransformRows` body; `None` when it is not a row expression the source computes
/// as DAX does.
pub(super) fn bind<'m>(
    model: &'m SemanticModel,
    fact: &'m Table,
    value: &Expr,
    filter: Option<&Expr>,
    asked: &mut Asked<'_, 'm>,
) -> Option<Bound<'m>> {
    let first = pass(model, fact, value, filter, &mut *asked, false)?;
    // a mixed value: its Currency rows' value too (its guards are among the first binding's,
    // which converts the Currency branches to doubles)
    let cur = if first.mixed {
        // (a `DIVIDE` that chooses within, or is a part of another choice: its type is left to the rows)
        if !is_divide(value) || alternates(value, 0) > 1 || chooses_within(value) {
            return None;
        }
        let second = pass(model, fact, value, filter, asked, true)?;
        (second.kind == Kind::Currency).then_some(Some(second.m))?
    } else {
        None
    };
    let counted = |g: &String| format!("if {g} then 1 else null");
    let guards = first.guards.iter().map(counted).collect();
    let resolved = first
        .resolved
        .iter()
        .map(|[pos, neg, nan]| Resolved {
            pos: counted(pos),
            neg: counted(neg),
            nan: counted(nan),
        })
        .collect();
    Some(Bound {
        m: first.m,
        kind: first.kind,
        reads: first.reads,
        guards,
        resolved,
        cur,
    })
}

/// A number literal: a whole number below 2^53, or another finite number.
fn number(text: &str) -> Option<(String, Kind, bool)> {
    let x: f64 = text.trim().parse().ok()?;
    if !x.is_finite() {
        return None;
    }
    if x.fract() == 0.0 && x.abs() < 9.0e15 {
        return Some((format!("{}", x as i64), Kind::Whole, true));
    }
    // a whole number the evaluator holds as such (G286), of which a double loses the last digits
    if text.trim().parse::<i64>().is_ok() {
        return None;
    }
    let shown = format!("{x}");
    (shown.len() <= 40).then_some((shown, Kind::Double, false))
}

/// The rank of each class `reps` of two text columns for an order (`sides`: which column holds
/// each class): the number of classes below it by the evaluator's `<`, consecutive ranks held by
/// one column alone merged into the lowest (they compare alike with every rank of the other
/// column). `None` when the evaluator cannot order two of them.
fn ordered_ranks(lang: TextOrder, reps: &[V], sides: &[[bool; 2]]) -> Option<Vec<usize>> {
    let mut rank = Vec::with_capacity(reps.len());
    for x in reps {
        let mut below = 0usize;
        for y in reps {
            if compares(lang, "<", y, x)? {
                below += 1;
            }
        }
        rank.push(below);
    }
    let mut levels = rank.clone();
    levels.sort_unstable();
    levels.dedup();
    let mut merged: HashMap<usize, usize> = HashMap::new();
    // the column holding the current run of levels alone, and the run's first level
    let mut run: Option<(usize, usize)> = None;
    for level in levels {
        let mut on = [false, false];
        for (r, s) in rank.iter().zip(sides) {
            if *r == level {
                on[0] |= s[0];
                on[1] |= s[1];
            }
        }
        let alone = match on {
            [true, false] => Some(0),
            [false, true] => Some(1),
            _ => None,
        };
        run = match (alone, run) {
            (Some(s), Some((t, first))) if s == t => {
                merged.insert(level, first);
                Some((t, first))
            }
            (Some(s), _) => Some((s, level)),
            (None, _) => None,
        };
    }
    for r in &mut rank {
        if let Some(first) = merged.get(r) {
            *r = *first;
        }
    }
    Some(rank)
}

/// The M of a text column's rank (`field`: the column's M, `of`: its values, each with its rank, `blank`: a
/// blank's rank), and how many values it lists: those of the blank's rank are left out.
fn ranked(field: &str, of: &[(&str, usize)], blank: usize) -> (String, usize) {
    let listed: Vec<String> = of
        .iter()
        .filter(|(_, rank)| *rank != blank)
        .map(|(v, rank)| format!("#{} = {rank}", m_text(v)))
        .collect();
    if listed.is_empty() {
        return (blank.to_string(), 0);
    }
    let m = format!(
        "Record.FieldOrDefault([{}], {field} ?? \"\", {blank})",
        listed.join(", ")
    );
    (m, listed.len())
}

/// `e` when it is a text constant.
fn text_constant(e: &Expr) -> Option<String> {
    match e {
        Expr::Str { value, .. } => Some(value.clone()),
        _ => None,
    }
}

/// The day `e` names (days since 1899-12-30) when it is a date constant without a time: `dt"2024-02-29"`, or
/// `DATE(2024, 2, 29)` of a day that is.
fn date_constant(e: &Expr) -> Option<i64> {
    match e {
        Expr::Date { serial, .. } => {
            let day = bicraft_locale::calendar::civil_from_serial(*serial as i64);
            let day = bicraft_locale::calendar::serial_of_valid(day.0, day.1, day.2)?;
            (day as f64 == *serial).then_some(day)
        }
        Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("DATE") => {
            let [Some(y), Some(m), Some(d)] = args.as_slice() else {
                return None;
            };
            // (`DATE` reads a year before 1900 as so many after it)
            let y = whole_constant(y).filter(|y| (1900..=9999).contains(y))?;
            bicraft_locale::calendar::serial_of_valid(y, whole_constant(m)?, whole_constant(d)?)
        }
        _ => None,
    }
}

/// `op` with its sides exchanged.
fn mirrored(op: &str) -> &str {
    match op {
        "<" => ">",
        "<=" => ">=",
        ">" => "<",
        ">=" => "<=",
        op => op,
    }
}

/// `SWITCH(TRUE(), …)`'s first argument.
fn is_true(e: &Expr) -> bool {
    match e {
        Expr::Bool { value, .. } => *value,
        Expr::Call { name, args, .. } => {
            name.eq_ignore_ascii_case("TRUE") && args.iter().all(Option::is_none)
        }
        _ => false,
    }
}

/// Whether the evaluator's value of the whole-number expression `e` is +0 whenever it is 0 (a
/// blank divisor counts as +0 too): columns, `RELATED` columns and constants, added and
/// subtracted, never negated (`-x` of a 0 is -0, which divides a value into the opposite
/// infinity).
fn plus_zero(e: &Expr) -> bool {
    match e {
        Expr::Column { .. } | Expr::Number { .. } => true,
        Expr::Call { name, .. } => name.eq_ignore_ascii_case("RELATED"),
        Expr::Binary { op, lhs, rhs, .. } if op == "+" || op == "-" => plus_zero(lhs) && plus_zero(rhs),
        Expr::Unary { op, .. } if op == "-" => whole_constant(e).is_some_and(|n| n != 0),
        _ => false,
    }
}

/// The M condition on the text field `f` (`[#"c"]`) that is true for each of `values` (the
/// distinct values the source holds) whose `kept` flag is set and false for the others, and
/// `blank` for a null, with its nodes and the values it lists (at most `room` and `lists`): the shortest of the
/// forms of [`Binder::texts_kept`].
fn text_set(
    f: &str,
    values: &[String],
    kept: &[bool],
    blank: bool,
    (room, lists): (usize, usize),
    ordered: bool,
) -> Option<(String, usize, usize)> {
    let side = |want: bool| -> Vec<String> {
        values
            .iter()
            .zip(kept)
            .filter(|(_, k)| **k == want)
            .map(|(v, _)| m_text(v))
            .collect()
    };
    let (yes, no) = (side(true), side(false));
    let mut forms: Vec<(usize, usize, String)> = Vec::new();
    let form = |forms: &mut Vec<(usize, usize, String)>, nodes: usize, listed: usize, m: String| {
        if nodes <= room && listed <= lists {
            forms.push((nodes, listed, m));
        }
    };
    // a list of the values where the condition holds, or of those where it does not
    let list = |of: &[String]| format!("List.Contains({{{}}}, {f})", of.join(", "));
    if !blank {
        if !yes.is_empty() {
            form(&mut forms, 2, yes.len(), list(&yes));
        }
        if no.is_empty() {
            form(&mut forms, 2, 0, format!("{f} <> null"));
        } else {
            let m = format!("{f} <> null and not {}", list(&no));
            form(&mut forms, 6, no.len(), m);
        }
    } else {
        if !no.is_empty() {
            form(&mut forms, 3, no.len(), format!("not ({})", list(&no)));
        }
        if yes.is_empty() {
            form(&mut forms, 3, 0, format!("not ({f} <> null)"));
        } else {
            let m = format!("{} or not ({f} <> null)", list(&yes));
            form(&mut forms, 6, yes.len(), m);
        }
    }
    // when no list is short: the runs of either side, behind `f <> null`
    if ordered && forms.iter().all(|(_, listed, _)| *listed > MAX_NODES) {
        let negated: Vec<bool> = kept.iter().map(|k| !k).collect();
        let most = room / 2;
        for (mask, of_kept) in [(kept, true), (negated.as_slice(), false)] {
            let Some(parts) = runs::runs(values, mask, most) else {
                continue;
            };
            let (e, n) = runs::m_of(f, &parts);
            let (extra, m) = match (blank, of_kept) {
                (false, true) => (3, format!("{f} <> null and {e}")),
                (false, false) => (4, format!("{f} <> null and not {e}")),
                (true, true) => (5, format!("not ({f} <> null and not {e})")),
                (true, false) => (4, format!("not ({f} <> null and {e})")),
            };
            form(&mut forms, n.saturating_add(extra), 0, m);
        }
    }
    let shortest = |(nodes, listed, _): &(usize, usize, String)| nodes.saturating_add(*listed);
    let best = forms.into_iter().min_by_key(shortest);
    best.map(|(nodes, listed, m)| (m, nodes, listed))
}

/// Whether two texts of `a` and `b` (the distinct values of two columns) are equal for DAX (`lang`, as `storage` holds
/// them) exactly where the source finds them equal: no value is spelt in two ways, nor held otherwise than it
/// is sent.
fn alike_only_when_same(a: &[String], b: &[String], lang: TextOrder, storage: &TextStorage) -> Option<bool> {
    let mut all: Vec<&str> = a.iter().chain(b).map(String::as_str).collect();
    all.sort_unstable();
    all.dedup();
    if all.iter().any(|v| storage.stored(v) != *v) {
        return Some(false);
    }
    // (in the order of the language, equal ones are side by side)
    let mut of: Vec<V> = all.iter().map(|v| V::Text((*v).to_string())).collect();
    let mut failed = false;
    of.sort_by(|x, y| {
        let mut less = |a: &V, b: &V| {
            compares(lang, "<", a, b).unwrap_or_else(|| {
                failed = true;
                false
            })
        };
        match (less(x, y), less(y, x)) {
            (true, _) => std::cmp::Ordering::Less,
            (_, true) => std::cmp::Ordering::Greater,
            _ => std::cmp::Ordering::Equal,
        }
    });
    if failed {
        return None;
    }
    for pair in of.windows(2) {
        if let [x, y] = pair
            && compares(lang, "=", x, y)?
        {
            return Some(false);
        }
    }
    Some(true)
}

/// `e` when it is a whole-number constant (`2`, `-2`).
fn whole_constant(e: &Expr) -> Option<i64> {
    match e {
        Expr::Number { text, .. } => match number(text)? {
            (t, Kind::Whole, true) => t.parse().ok(),
            _ => None,
        },
        Expr::Unary { op, operand, .. } if op == "-" => whole_constant(operand)?.checked_neg(),
        _ => None,
    }
}

/// Whether `e` is a value the model stores, not one computed from them.
fn is_stored(e: &Expr) -> bool {
    match e {
        Expr::Column { .. } => true,
        Expr::Call { name, .. } => name.eq_ignore_ascii_case("RELATED"),
        _ => false,
    }
}

/// The guard ([`Bound::guards`]) of the iterated value `value`, bound as `b`, for a count of it: a Currency
/// past its range is not in what it gives, as it is in a total.
pub(super) fn uncounted(value: &Expr, b: &Bound<'_>) -> Option<String> {
    (b.kind == Kind::Currency && !is_stored(value))
        .then(|| format!("if {} then 1 else null", past_currency(&b.m)))
}

impl<'m> Binder<'_, '_, 'm> {
    fn tick(&mut self) -> Option<()> {
        self.nodes += 1;
        (self.nodes <= MAX_NODES).then_some(())
    }

    /// The M of the number in column `c` of `t`, which the grouped query names `field`.
    fn number_of(&self, t: &'m Table, c: &'m Column, field: &str) -> String {
        let field = format!("[#{}]", m_text(field));
        match c.data_type == DataType::Int64 && (self.asked.wide)(t, c) {
            true => format!("Int64.From({field})"),
            false => field,
        }
    }

    /// Counts `n` more values of a list.
    fn list(&mut self, n: usize) -> Option<()> {
        self.listed = self.listed.checked_add(n)?;
        (self.listed <= MAX_LISTED).then_some(())
    }

    /// `f` bound where the M condition `c` holds too.
    fn under<T>(&mut self, c: String, f: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        self.path.push(c);
        let out = f(self);
        self.path.pop();
        out
    }

    /// Counts the rows where the M condition `g` holds on the current path.
    fn guard(&mut self, g: String) {
        let mut parts: Vec<String> = self.path.iter().map(|p| format!("({p})")).collect();
        parts.push(format!("({g})"));
        self.guards.push(parts.join(" and "));
    }

    /// Counts the rows where `zero` (a value `a` divided by a blank or 0) holds on the current
    /// path, by the sign of `a`: the row's value is DAX's +∞ for a positive `a`, -∞ for a negative
    /// one (the other way round when `negated`), NaN for 0 (0 / 0).
    fn infinity(&mut self, zero: &str, a: &str, negated: bool) {
        let mut parts: Vec<String> = self.path.iter().map(|p| format!("({p})")).collect();
        parts.push(format!("({zero})"));
        let at = parts.join(" and ");
        let sign = |op: &str| format!("{at} and (((({a}) ?? 0) {op} (0)))");
        let (pos, neg) = if negated {
            (sign("<"), sign(">"))
        } else {
            (sign(">"), sign("<"))
        };
        self.resolved.push([pos, neg, sign("=")]);
    }

    /// The M of the Currency `m`'s ten-thousandths as a double, its rows out of the exact range
    /// guarded.
    fn units(&mut self, m: &str) -> String {
        self.guard(format!(
            "((({m}) ?? 0) > {UNITS_MAX}) or ((({m}) ?? 0) < -{UNITS_MAX})"
        ));
        format!("Double.From(({m}) * 10000)")
    }

    /// The M of the Currency `m` as a double.
    fn double(&mut self, m: &str) -> String {
        format!("{} / 10000", self.units(m))
    }

    /// `e` bound as a branch (`tail`, see [`Binder::tail`]) where the current path holds.
    fn branch(&mut self, e: &Expr, tail: Option<bool>) -> Option<Branch> {
        let (m, kind) = self.value_at(e, tail)?;
        Some(Branch {
            m,
            kind,
            path: self.path.clone(),
            open: kind == Kind::Whole && type_is_open(e, 0),
        })
    }

    /// The Currency `m`, bound under the current path, as a double.
    fn as_double(&mut self, m: &str) -> String {
        if m.starts_with(ROUNDED) {
            // a rounding is within the exact range already: its product or quotient is guarded below 2^52
            // ten-thousandths, or within its operand's guarded range
            format!("Double.From(({m}) * 10000) / 10000")
        } else {
            self.double(m)
        }
    }

    /// The branches' M (`None`: blank) and their kind. `one`: they have one type, told by all of them (an `IF`'s, a
    /// `SWITCH`'s; a `DIVIDE`'s where the quotient is a Currency and the alternate a whole number): a Currency where
    /// they are Currency and whole numbers (each exact, one past its range guarded), a double where one is a double.
    /// Otherwise each row keeps the type of its own: where it is the row's value (un-negated: the evaluator's `-` of a
    /// Currency 0 is +0), all are bound as doubles and the binding is marked mixed; in the Currency binding the
    /// doubles are blank.
    fn join(
        &mut self,
        branches: &[Branch],
        one: bool,
        tail: Option<bool>,
    ) -> Option<(Vec<Option<String>>, Kind)> {
        let (first, rest) = branches.split_first()?;
        let joined = rest.iter().try_fold(first.kind, |k, b| Kind::either(k, b.kind));
        if let Some(kind) = joined {
            return Some((branches.iter().map(|b| Some(b.m.clone())).collect(), kind));
        }
        let double = branches.iter().any(|b| b.kind == Kind::Double);
        if one && !double {
            if branches.iter().any(|b| b.open) {
                return None;
            }
            for b in branches.iter().filter(|b| b.kind == Kind::Whole) {
                if b.m.parse::<i64>().is_ok_and(|n| n.abs() < CURRENCY_MAX) {
                    continue;
                }
                let at = std::mem::replace(&mut self.path, b.path.clone());
                self.guard(past_currency(&b.m));
                self.path = at;
            }
            let ms = branches.iter().map(|b| Some(b.m.clone())).collect();
            return Some((ms, Kind::Currency));
        }
        if !one {
            if tail != Some(false) {
                return None;
            }
            if self.currency {
                let ms = branches
                    .iter()
                    .map(|b| (b.kind == Kind::Currency).then(|| b.m.clone()))
                    .collect();
                return Some((ms, Kind::Currency));
            }
            self.mixed = true;
        }
        let mut ms = Vec::with_capacity(branches.len());
        for b in branches {
            ms.push(Some(if b.kind == Kind::Currency {
                let at = std::mem::replace(&mut self.path, b.path.clone());
                let m = self.as_double(&b.m);
                self.path = at;
                m
            } else {
                b.m.clone()
            }));
        }
        Some((ms, Kind::Double))
    }

    /// The Currency of the double `q` of ten-thousandths, rounded half away from zero; its rows
    /// past [`ROUNDED_MAX`] guarded unless `small` (`q`'s magnitude is at most its Currency's
    /// ten-thousandths). `None` when a rounding was bound since `rounds` (one within another).
    fn round(&mut self, q: &str, small: bool, rounds: usize) -> Option<String> {
        if self.rounds != rounds {
            return None;
        }
        self.rounds += 1;
        if !small {
            self.guard(format!(
                "((({q}) ?? 0) > {ROUNDED_MAX}) or ((({q}) ?? 0) < -{ROUNDED_MAX})"
            ));
        }
        Some(format!("{ROUNDED}{q}) / 10000)"))
    }

    /// `a / b` (`DIVIDE`'s quotient, or `/`'s once its guard is set), null for a blank or 0 `b`
    /// (`b` itself when `divisor` is a constant, never 0): a double, or a Currency rounded when
    /// `a` is one and `b` is not. `rounds`: the roundings bound before `a` and `b`.
    fn quotient(
        &mut self,
        (a, ka): (&str, Kind),
        (b, kb): (&str, Kind),
        divisor: &Expr,
        rounds: usize,
    ) -> Option<(String, Kind)> {
        let over = |b: &str| match divisor.constant_number() {
            Some(n) if n != 0.0 => format!("({b})"),
            _ => format!("(if ({b}) = 0 then null else ({b}))"),
        };
        match (ka, kb) {
            (Kind::Currency, Kind::Whole | Kind::Double) => {
                // a whole divisor other than 0, or a constant of at least 1, keeps the quotient
                // within the dividend's ten-thousandths
                let small = kb == Kind::Whole || divisor.constant_number().is_some_and(|x| x.abs() >= 1.0);
                let q = format!("{} / {}", self.units(a), over(b));
                self.round(&q, small, rounds).map(|m| (m, Kind::Currency))
            }
            (_, Kind::Currency) => {
                let a = if ka == Kind::Currency {
                    self.double(a)
                } else {
                    a.to_string()
                };
                let b = self.double(b);
                Some((format!("({a}) / {}", over(&b)), Kind::Double))
            }
            _ => Some((format!("({a}) / {}", over(b)), Kind::Double)),
        }
    }

    /// `e` bound as the row's value (`tail`, see [`Binder::tail`]) or as a part of it.
    fn value_at(&mut self, e: &Expr, tail: Option<bool>) -> Option<(String, Kind)> {
        let was = std::mem::replace(&mut self.tail, tail);
        let out = self.value(e);
        self.tail = was;
        out
    }

    /// `e` bound; its operands are parts of the row's value unless bound with [`Binder::value_at`].
    fn value(&mut self, e: &Expr) -> Option<(String, Kind)> {
        let tail = self.tail.take();
        let out = self.value_in(e, tail);
        self.tail = tail;
        out
    }

    fn value_in(&mut self, e: &Expr, tail: Option<bool>) -> Option<(String, Kind)> {
        self.tick()?;
        match e {
            Expr::Number { text, .. } => {
                let (m, kind, whole) = number(text)?;
                (whole || !self.in_cond).then_some((m, kind))
            }
            Expr::Unary { op, operand, .. } if op == "-" => {
                let (m, k) = self.value_at(operand, tail.map(|n| !n))?;
                Some((format!("-({m})"), k))
            }
            Expr::Unary { op, operand, .. } if op == "+" => self.value_at(operand, tail),
            Expr::Binary { op, lhs, rhs, .. } if op == "*" => {
                let rounds = self.rounds;
                let (a, ka) = self.value(lhs)?;
                let (b, kb) = self.value(rhs)?;
                if let Some(k) = Kind::times(ka, kb) {
                    return Some((format!("({a}) * ({b})"), k));
                }
                match (ka, kb) {
                    // a Currency by a double: its ten-thousandths times the double, rounded
                    (Kind::Currency, Kind::Double) | (Kind::Double, Kind::Currency) => {
                        let ((c, _), (d, other)) = if ka == Kind::Currency {
                            ((a, lhs), (b, rhs))
                        } else {
                            ((b, rhs), (a, lhs))
                        };
                        let q = format!("{} * ({d})", self.units(&c));
                        let small = other.constant_number().is_some_and(|x| x.abs() <= 1.0);
                        self.round(&q, small, rounds).map(|m| (m, Kind::Currency))
                    }
                    // two Currency values: a double
                    (Kind::Currency, Kind::Currency) => Some((
                        format!("({}) * ({})", self.double(&a), self.double(&b)),
                        Kind::Double,
                    )),
                    _ => None,
                }
            }
            Expr::Binary { op, .. } if op == "+" || op == "-" => {
                let mut terms = Vec::new();
                self.terms(e, false, &mut terms)?;
                let mut kind = Kind::Whole;
                let mut list: Vec<String> = Vec::with_capacity(terms.len());
                for (m, k) in terms {
                    if let Some(both) = Kind::plus(kind, k) {
                        kind = both;
                        list.push(m);
                        continue;
                    }
                    // a Currency and a double: a double, of the Currency's nearest one; a `DIVIDE` with an
                    // alternate does not tell which of the two it is
                    if alternates(e, 0) > 0 {
                        return None;
                    }
                    self.tick()?;
                    if kind == Kind::Currency {
                        let so_far = match list.as_slice() {
                            [one] => one.clone(),
                            all => format!("List.Sum({{{}}})", all.join(", ")),
                        };
                        list = vec![self.as_double(&so_far), m];
                    } else {
                        let m = self.as_double(&m);
                        list.push(m);
                    }
                    kind = Kind::Double;
                }
                Some((format!("List.Sum({{{}}})", list.join(", ")), kind))
            }
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => {
                match table {
                    Some(t) if !t.eq_ignore_ascii_case(&self.fact.name) => return None,
                    // `[a]` names a measure before a column
                    None if self
                        .model
                        .tables
                        .iter()
                        .flat_map(|t| t.measures.iter())
                        .any(|m| m.name.same_name(name)) =>
                    {
                        return None;
                    }
                    _ => {}
                }
                let c = data_column(self.fact, name)?;
                let kind = Kind::of(c.data_type)?;
                if !self.reads.iter().any(|x| std::ptr::eq(*x, c)) {
                    self.reads.push(c);
                }
                let source = c.source_column.as_deref().unwrap_or(&c.name);
                Some((self.number_of(self.fact, c, source), kind))
            }
            // DAX divides a value by a blank or 0 into an infinity (NaN for 0), which no source
            // gives the same: where the quotient is the row's value, the rows are counted by sign
            // and the aggregate is computed from the counts; elsewhere (a part of a value, a
            // Currency dividend, which DAX refuses to divide by 0, a divisor that may be -0), they
            // are counted by the guard
            Expr::Binary { op, lhs, rhs, .. } if op == "/" => {
                if rhs.constant_number() == Some(0.0) {
                    return None;
                }
                let rounds = self.rounds;
                let (a, ka) = self.value(lhs)?;
                let (b, kb) = self.value(rhs)?;
                if rhs.constant_number().is_none() {
                    let zero = format!("(({a}) <> null) and ((({b}) ?? 0) = 0)");
                    match tail {
                        Some(negated) if ka != Kind::Currency && kb == Kind::Whole && plus_zero(rhs) => {
                            self.infinity(&zero, &a, negated);
                        }
                        _ => self.guard(zero),
                    }
                }
                self.quotient((&a, ka), (&b, kb), rhs, rounds)
            }
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("DIVIDE") => {
                let (x, y, other) = match args.as_slice() {
                    [Some(x), Some(y)] => (x, y, None),
                    [Some(x), Some(y), Some(other)] => (x, y, Some(other)),
                    _ => return None,
                };
                let rounds = self.rounds;
                let divisor = y;
                let (x, kx) = self.value(x)?;
                let (y, ky) = self.value(y)?;
                // blank for a blank or 0 divisor: `NULLIF(y, 0)`
                let (quotient, kind) = self.quotient((&x, kx), (&y, ky), divisor, rounds)?;
                match other {
                    None => Some((quotient, kind)),
                    Some(other) => {
                        let zero = format!("(({y}) ?? 0) = 0");
                        let o = self.under(zero.clone(), |b| b.branch(other, tail))?;
                        let q = Branch {
                            m: quotient,
                            kind,
                            path: self.path.clone(),
                            open: false,
                        };
                        let one = kind == Kind::Currency && o.kind == Kind::Whole;
                        let (ms, kind) = self.join(&[o, q], one, tail)?;
                        let [o, q] = ms.as_slice() else {
                            return None;
                        };
                        Some((choice(&zero, o.as_deref(), q.as_deref())?, kind))
                    }
                }
            }
            Expr::Call { name, args, .. }
                if name.eq_ignore_ascii_case("IF") || name.eq_ignore_ascii_case("IF.EAGER") =>
            {
                let (c, a, b) = match args.as_slice() {
                    [Some(c), Some(a)] => (c, a, None),
                    [Some(c), Some(a), Some(b)] => (c, a, Some(b)),
                    _ => return None,
                };
                let c = self.cond(c)?;
                let a = self.under(c.clone(), |x| x.branch(a, tail))?;
                match b {
                    None => Some((format!("if {c} then ({}) else null", a.m), a.kind)),
                    Some(b) => {
                        let b = self.under(format!("not ({c})"), |x| x.branch(b, tail))?;
                        let (ms, kind) = self.join(&[a, b], true, tail)?;
                        let [a, b] = ms.as_slice() else {
                            return None;
                        };
                        Some((choice(&c, a.as_deref(), b.as_deref())?, kind))
                    }
                }
            }
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("SWITCH") => self.switch(args, tail),
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("RELATED") => {
                let [
                    Some(Expr::Column {
                        table: Some(t),
                        name,
                        variation: None,
                        ..
                    }),
                ] = args.as_slice()
                else {
                    return None;
                };
                let d = model_table(self.model, t)?;
                if std::ptr::eq(d, self.fact) {
                    return None;
                }
                let c = data_column(d, name)?;
                let kind = Kind::of(c.data_type)?;
                let alias = (self.asked.related)(d, c)?;
                Some((self.number_of(d, c, &alias), kind))
            }
            _ => None,
        }
    }

    /// The terms of a chain of `+` and `-` (`a - (b + c)` is `a`, `-b`, `-c`): blank only when
    /// every term is, a blank term counting as 0.
    fn terms(&mut self, e: &Expr, negated: bool, out: &mut Vec<(String, Kind)>) -> Option<()> {
        match e {
            Expr::Binary { op, lhs, rhs, .. } if op == "+" || op == "-" => {
                self.tick()?;
                self.terms(lhs, negated, out)?;
                self.terms(rhs, negated != (op == "-"), out)
            }
            Expr::Chain { operands, ops, .. } if ops.iter().all(|op| matches!(*op, "+" | "-")) => {
                let signs = std::iter::once(false).chain(ops.iter().map(|op| *op == "-"));
                for (x, minus) in operands.iter().zip(signs) {
                    self.tick()?;
                    self.terms(x, negated != minus, out)?;
                }
                Some(())
            }
            _ => {
                let (m, k) = self.value(e)?;
                out.push((if negated { format!("-({m})") } else { m }, k));
                Some(())
            }
        }
    }

    /// `SWITCH(TRUE(), c1, v1, …, [else])` or `SWITCH(x, n1, v1, …, [else])` (whole numbers
    /// `n`, each arm `x IN {n}`: a blank `x` matches no arm): `if … then v1 else if … else
    /// else`, `null` without an else.
    fn switch(&mut self, args: &[Option<Expr>], tail: Option<bool>) -> Option<(String, Kind)> {
        let args: Vec<&Expr> = args.iter().map(Option::as_ref).collect::<Option<_>>()?;
        let (head, rest) = args.split_first()?;
        if rest.len() < 2 {
            return None;
        }
        let subject = if is_true(head) {
            None
        } else {
            let was = std::mem::replace(&mut self.in_cond, true);
            let x = self.value(head);
            self.in_cond = was;
            Some(x?.0)
        };
        let mut arms = Vec::new();
        let mut branches = Vec::new();
        let (pairs, other) = rest.as_chunks::<2>();
        // each arm is reached when the arms before it do not match
        let depth = self.path.len();
        for [test, value] in pairs {
            let c = match &subject {
                None => self.cond(test),
                Some(x) => self
                    .tick()
                    .and_then(|()| Some(format!("List.Contains({{{}}}, {x})", whole_constant(test)?))),
            };
            let arm = c.and_then(|c| {
                let b = self.under(c.clone(), |b| b.branch(value, tail))?;
                Some((c, b))
            });
            let Some((c, b)) = arm else {
                self.path.truncate(depth);
                return None;
            };
            self.path.push(format!("not ({c})"));
            arms.push(c);
            branches.push(b);
        }
        let last = match other {
            [other] => self.branch(other, tail).map(Some),
            _ => Some(None),
        };
        self.path.truncate(depth);
        let last = last?;
        let has_else = last.is_some();
        branches.extend(last);
        let (ms, kind) = self.join(&branches, true, tail)?;
        let (values, last) = if has_else {
            let (last, values) = ms.split_last()?;
            (values, last.as_ref().map(|o| format!("({o})")))
        } else {
            (ms.as_slice(), None)
        };
        // `None`: blank (no else, or a branch blank in the Currency binding)
        let mut m = last;
        for (c, v) in arms.iter().zip(values).rev() {
            m = match (v, m) {
                (Some(v), Some(m)) => Some(format!("if {c} then ({v}) else {m}")),
                (Some(v), None) => Some(format!("if {c} then ({v}) else null")),
                (None, Some(m)) => Some(format!("if not ({c}) then ({m}) else null")),
                (None, None) => None,
            };
        }
        Some((m?, kind))
    }

    /// The condition `e` (a `FILTER`'s, an `IF`'s), whose constants must be whole numbers.
    fn cond(&mut self, e: &Expr) -> Option<String> {
        let was = std::mem::replace(&mut self.in_cond, true);
        let c = self.cond_in(e);
        self.in_cond = was;
        c
    }

    fn cond_in(&mut self, e: &Expr) -> Option<String> {
        self.tick()?;
        match e {
            Expr::Binary { op, lhs, rhs, .. } if op == "&&" || op == "||" => {
                let word = if op == "&&" { "and" } else { "or" };
                Some(format!("({}) {word} ({})", self.cond(lhs)?, self.cond(rhs)?))
            }
            Expr::Call { name, args, .. }
                if name.eq_ignore_ascii_case("AND") || name.eq_ignore_ascii_case("OR") =>
            {
                let [Some(a), Some(b)] = args.as_slice() else {
                    return None;
                };
                let word = if name.eq_ignore_ascii_case("AND") {
                    "and"
                } else {
                    "or"
                };
                Some(format!("({}) {word} ({})", self.cond(a)?, self.cond(b)?))
            }
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("NOT") => {
                let [Some(a)] = args.as_slice() else {
                    return None;
                };
                Some(format!("not ({})", self.cond(a)?))
            }
            Expr::Unary { op, operand, .. } if op.eq_ignore_ascii_case("NOT") => {
                Some(format!("not ({})", self.cond(operand)?))
            }
            // a column of dates of the fact, or a `RELATED` one, compared with a date
            Expr::Binary { op, lhs, rhs, .. }
                if matches!(op.as_str(), "=" | "==" | "<>" | "<" | "<=" | ">" | ">=")
                    && (self.date_column(lhs).is_some() || self.date_column(rhs).is_some()) =>
            {
                match self.date_column(lhs) {
                    Some(c) => self.date_cond(c, op, &[date_constant(rhs)?]),
                    None => {
                        let c = self.date_column(rhs)?;
                        self.date_cond(c, mirrored(op), &[date_constant(lhs)?])
                    }
                }
            }
            // a text column of the fact, or a `RELATED` one, compared with a text constant
            Expr::Binary { op, lhs, rhs, .. }
                if matches!(op.as_str(), "=" | "==" | "<>" | "<" | "<=" | ">" | ">=")
                    && (self.text_column(lhs).is_some() || self.text_column(rhs).is_some()) =>
            {
                let (c, constant, left) = match (self.text_column(lhs), self.text_column(rhs)) {
                    (Some(c), None) => (c, text_constant(rhs)?, true),
                    (None, Some(c)) => (c, text_constant(lhs)?, false),
                    (Some(a), Some(b)) => return self.texts_compared(a, op, b),
                    (None, None) => return None,
                };
                let k = V::Text(constant);
                let lang = self.text_order();
                self.texts_kept(c, &|v| {
                    if left {
                        compares(lang, op, v, &k)
                    } else {
                        compares(lang, op, &k, v)
                    }
                })
            }
            Expr::Binary { op, lhs, rhs, .. }
                if matches!(op.as_str(), "=" | "<>" | "<" | "<=" | ">" | ">=") =>
            {
                let a = self.operand(lhs)?;
                let b = self.operand(rhs)?;
                Some(format!("{a} {op} {b}"))
            }
            Expr::Binary { op, lhs, rhs, .. } if op.eq_ignore_ascii_case("IN") => {
                let Expr::TableCtor { rows, .. } = &**rhs else {
                    return None;
                };
                if rows.is_empty() || rows.len() > MAX_LISTED {
                    return None;
                }
                // a text column (the fact's or a `RELATED` one) in a list of texts: DAX's `IN`
                // compares strictly
                if let Some(c) = self.text_column(lhs) {
                    let listed: Vec<V> = rows
                        .iter()
                        .map(|r| text_constant(r).map(V::Text))
                        .collect::<Option<_>>()?;
                    let lang = self.text_order();
                    return self.texts_kept(c, &|v| {
                        let mut kept = false;
                        for x in &listed {
                            kept |= compares(lang, "==", v, x)?;
                        }
                        Some(kept)
                    });
                }
                if let Some(c) = self.date_column(lhs) {
                    let days: Vec<i64> = rows.iter().map(date_constant).collect::<Option<_>>()?;
                    return self.date_cond(c, "==", &days);
                }
                let values: Vec<String> = rows
                    .iter()
                    .map(|r| whole_constant(r).map(|n| n.to_string()))
                    .collect::<Option<_>>()?;
                self.list(values.len())?;
                let (x, _) = self.value(lhs)?;
                Some(format!("List.Contains({{{}}}, {x})", values.join(", ")))
            }
            _ => None,
        }
    }

    /// The column `c` of dates compared by `op` with one of `days` (more than one: `==`, of a list), as M
    /// says it: a blank is 1899-12-30 for every comparison but `==`, where M's null compares with nothing.
    fn date_cond(&mut self, (t, c): (&'m Table, &'m Column), op: &str, days: &[i64]) -> Option<String> {
        let own = std::ptr::eq(t, self.fact);
        let field = if own {
            c.source_column.clone().unwrap_or_else(|| c.name.clone())
        } else {
            (self.asked.related)(t, c)?
        };
        let lang = self.text_order();
        let mut blank = false;
        for d in days {
            blank |= compares(lang, op, &V::Blank, &V::Date(*d as f64))?;
        }
        let f = format!("[#{}]", m_text(&field));
        // a blank that passes: the rows of the contrary, left out
        let op = match (op, blank) {
            ("=" | "==", false) | ("<>", true) => "=",
            ("<>", false) | ("=" | "==", true) => "<>",
            (op, false) => op,
            ("<", true) => ">=",
            ("<=", true) => ">",
            (">", true) => "<=",
            _ => "<",
        };
        let each: Vec<String> = days
            .iter()
            .map(|day| {
                let (y, m, d) = bicraft_locale::calendar::civil_from_serial(*day);
                (1..=9999)
                    .contains(&y)
                    .then(|| format!("{f} {op} #date({y}, {m}, {d})"))
            })
            .collect::<Option<_>>()?;
        // (each comparison, the test of the null, what joins them and the `not`)
        self.nodes = self
            .nodes
            .checked_add(each.len().checked_mul(2)?.checked_add(5)?)?;
        if self.nodes > MAX_NODES {
            return None;
        }
        if own && !self.reads.iter().any(|x| std::ptr::eq(*x, c)) {
            self.reads.push(c);
        }
        let any = each.join(" or ");
        Some(match blank {
            true => format!("not ({f} <> null and ({any}))"),
            false => format!("({f} <> null and ({any}))"),
        })
    }

    /// `e` when it is a column the source holds as dates, of the fact or `RELATED`: the column and its table.
    fn date_column(&self, e: &Expr) -> Option<(&'m Table, &'m Column)> {
        self.column_of(e, DataType::DateTime)
            .filter(|(t, c)| (self.asked.dates)(t, c))
    }

    /// `e` when it is a text column of the fact, or `RELATED` of one of another table.
    fn text_column(&self, e: &Expr) -> Option<(&'m Table, &'m Column)> {
        self.column_of(e, DataType::String)
    }

    /// `e` when it is a column of the type `ty` of the fact (`t[c]`, or `[c]` naming no measure) or
    /// `RELATED(d[c])` of one of another table: the column and its table.
    fn column_of(&self, e: &Expr, ty: DataType) -> Option<(&'m Table, &'m Column)> {
        if let Expr::Call { name, args, .. } = e
            && name.eq_ignore_ascii_case("RELATED")
        {
            let [
                Some(Expr::Column {
                    table: Some(t),
                    name,
                    variation: None,
                    ..
                }),
            ] = args.as_slice()
            else {
                return None;
            };
            let d = model_table(self.model, t)?;
            if std::ptr::eq(d, self.fact) {
                return None;
            }
            return data_column(d, name).filter(|c| c.data_type == ty).map(|c| (d, c));
        }
        let Expr::Column {
            table,
            name,
            variation: None,
            ..
        } = e
        else {
            return None;
        };
        match table {
            Some(t) if !t.eq_ignore_ascii_case(&self.fact.name) => return None,
            None if self
                .model
                .tables
                .iter()
                .flat_map(|t| t.measures.iter())
                .any(|m| m.name.same_name(name)) =>
            {
                return None;
            }
            _ => {}
        }
        data_column(self.fact, name)
            .filter(|c| c.data_type == ty)
            .map(|c| (self.fact, c))
    }

    /// The condition `holds` (the evaluator's answer for one value of the text column `c`) as
    /// `List.Contains` of the values the source holds where it is true, or `not List.Contains`
    /// of those where it is false when it holds for a blank (SQL's `IN` never matches a NULL):
    /// the rule of the filters' text conditions (`preview_dq.rs`, `text_condition`), exact here.
    /// The source compares the column exactly (or up to trailing spaces, which the model drops
    /// too), so each value listed picks the rows holding it. Each value is taken as the model
    /// stores it (trailing spaces and control characters removed, then the first of the values
    /// it stores as one), so a group of values the model stores as one must agree, and a value
    /// stored empty must give a blank's answer; otherwise `None`. The other side is listed where it is
    /// shorter (`[c] <> null and not List.Contains` of the values where it is false, or `List.Contains … or not
    /// ([c] <> null)`), and when neither is short, where the source orders them, either side as its runs in the source's order ([`runs::runs`]: ranges
    /// `[c] >= "first" and [c] <= "last"` the source compares under its binary collation, behind
    /// `[c] <> null`), whichever is the shortest; `None` when none fits. A column of a table
    /// `RELATED` reads (`t` not the fact) is listed on its joined column (`related`) with the
    /// values its own source holds: a fact row without a dimension row reads a NULL there, as DAX
    /// reads a blank.
    fn texts_kept(
        &mut self,
        (t, c): (&'m Table, &'m Column),
        holds: &dyn Fn(&V) -> Option<bool>,
    ) -> Option<String> {
        let (field, values) = self.text_field((t, c))?;
        let culture = self.model.culture.as_deref().unwrap_or("en-US");
        let storage = TextStorage::for_culture(culture, true);
        let blank = holds(&V::Blank)?;
        let mut classes: HashMap<EquivalenceKey, bool> = HashMap::new();
        for v in values.iter() {
            let stored = storage.stored(v);
            let kept = holds(&V::Text(stored.to_string()))?;
            if stored.is_empty() && kept != blank {
                return None;
            }
            if *classes.entry(storage.equivalence_key(v)).or_insert(kept) != kept {
                return None;
            }
        }
        let kept: Vec<bool> = values
            .iter()
            .map(|v| classes.get(&storage.equivalence_key(v)) == Some(&true))
            .collect();
        let room = (
            MAX_NODES.checked_sub(self.nodes)?,
            MAX_LISTED.checked_sub(self.listed)?,
        );
        let (m, nodes, listed) = text_set(
            &format!("[#{}]", m_text(&field)),
            &values,
            &kept,
            blank,
            room,
            self.asked.ordered,
        )?;
        self.nodes = self.nodes.checked_add(nodes)?;
        self.list(listed)?;
        Some(m)
    }

    /// The order of texts in the model's language.
    fn text_order(&self) -> TextOrder {
        TextOrder::for_culture(self.model.culture.as_deref())
    }

    /// The text column `c` (of the fact, or of a table `RELATED` reads) as the grouped query
    /// names it (the fact's source column, or `related`'s joined column), and the distinct values
    /// its source holds (`texts`); `None` when the source does not compare them exactly. A column
    /// of the fact is among the columns read.
    fn text_field(&mut self, (t, c): (&'m Table, &'m Column)) -> Option<(String, Arc<Vec<String>>)> {
        let own = std::ptr::eq(t, self.fact);
        let field = if own {
            c.source_column.clone().unwrap_or_else(|| c.name.clone())
        } else {
            (self.asked.related)(t, c)?
        };
        let values = (self.asked.texts)(t, c)?;
        if own && !self.reads.iter().any(|x| std::ptr::eq(*x, c)) {
            self.reads.push(c);
        }
        Some((field, values))
    }

    /// Two text columns compared with each other (`a op b`, `op` one of `=`, `==`, `<>`, `<`,
    /// `<=`, `>`, `>=`; each the fact's or a `RELATED` one) as a comparison of two whole numbers,
    /// each column's rank ([`ranked`]). The source's distinct values of both columns
    /// ([`Binder::text_field`]), taken as the model stores them, fall in classes by the
    /// evaluator's own equality (`compares`), the blank in a class of its own or with the values
    /// it equals. A class's rank is, for an order, the number of classes below it by the
    /// evaluator's `<`, consecutive classes of one column alone sharing the lowest of their ranks;
    /// for `=`, `==` and `<>`, the class's number, one rank going to all the classes of one column
    /// that the other lacks. The ranks are kept only when comparing them gives the evaluator's
    /// answer for every pair of values of the two columns, the blank on each side included, so the
    /// source answers as DAX whatever the case of the values. As in [`Binder::texts_kept`], a group
    /// of values the model stores as one must fall in one class and a value stored empty in the
    /// blank's. Past [`MAX_LISTED`] values in all, `=`, `==` and `<>` are the source's own comparison of the two
    /// columns, where no value is spelt in two ways ([`alike_only_when_same`]). `None` when either column's values cannot be read
    /// or compared, and for more values otherwise.
    fn texts_compared(
        &mut self,
        a: (&'m Table, &'m Column),
        op: &str,
        b: (&'m Table, &'m Column),
    ) -> Option<String> {
        let (field_a, values_a) = self.text_field(a)?;
        let (field_b, values_b) = self.text_field(b)?;
        let culture = self.model.culture.as_deref().unwrap_or("en-US");
        let storage = TextStorage::for_culture(culture, true);
        let lang = self.text_order();
        if values_a.len().checked_add(values_b.len())? > MAX_LISTED.checked_sub(self.listed)? {
            let not = match op {
                "=" | "==" => "",
                "<>" => "not ",
                _ => return None,
            };
            // (a blank is no empty text for `==`, and the source is asked as if it were)
            let empty = |v: &String| storage.stored(v).is_empty();
            if op == "==" && values_a.iter().chain(values_b.iter()).any(empty) {
                return None;
            }
            if !alike_only_when_same(&values_a, &values_b, lang, &storage)? {
                return None;
            }
            self.nodes = self.nodes.checked_add(3)?;
            let text = |f: &String| format!("([#{}] ?? \"\")", m_text(f));
            return Some(format!("{not}({} = {})", text(&field_a), text(&field_b)));
        }
        let equal = if op == "==" { "==" } else { "=" };
        // each class's representative (the blank's first) and the columns holding it
        let mut reps = vec![V::Blank];
        let mut sides = vec![[true, true]];
        // each column's values: the source's text, the value as stored, its class
        let mut members: [Vec<(&str, V, usize)>; 2] = [Vec::new(), Vec::new()];
        for (side, values) in [&values_a, &values_b].into_iter().enumerate() {
            let mut stored_as: HashMap<EquivalenceKey, usize> = HashMap::new();
            for v in values.iter() {
                let stored = storage.stored(v);
                let x = V::Text(stored.to_string());
                let mut class = None;
                for (i, r) in reps.iter().enumerate() {
                    if compares(lang, equal, &x, r)? {
                        class = Some(i);
                        break;
                    }
                }
                let class = match class {
                    Some(i) => i,
                    None => {
                        reps.push(x.clone());
                        sides.push([false, false]);
                        reps.len() - 1
                    }
                };
                if (stored.is_empty() && class != 0)
                    || *stored_as.entry(storage.equivalence_key(v)).or_insert(class) != class
                {
                    return None;
                }
                *sides.get_mut(class)?.get_mut(side)? = true;
                members.get_mut(side)?.push((v.as_str(), x, class));
            }
        }
        let rank = if matches!(op, "=" | "==" | "<>") {
            let n = reps.len();
            let mut rank = Vec::with_capacity(n);
            for (i, s) in sides.iter().enumerate() {
                rank.push(match s {
                    [true, false] => n,
                    [false, true] => n.checked_add(1)?,
                    _ => i,
                });
            }
            rank
        } else {
            ordered_ranks(lang, &reps, &sides)?
        };
        let blank = *rank.first()?;
        let holds = |x: usize, y: usize| match op {
            "=" | "==" => x == y,
            "<>" => x != y,
            "<" => x < y,
            "<=" => x <= y,
            ">" => x > y,
            _ => x >= y,
        };
        let [left, right] = &members;
        let none = V::Blank;
        for (x, i) in left.iter().map(|(_, x, i)| (x, *i)).chain([(&none, 0)]) {
            for (y, j) in right.iter().map(|(_, y, j)| (y, *j)).chain([(&none, 0)]) {
                if compares(lang, op, x, y)? != holds(*rank.get(i)?, *rank.get(j)?) {
                    return None;
                }
            }
        }
        let mut sql = Vec::with_capacity(2);
        for (values, field) in [(left, &field_a), (right, &field_b)] {
            let of: Vec<(&str, usize)> = values
                .iter()
                .map(|(v, _, class)| rank.get(*class).map(|rank| (*v, *rank)))
                .collect::<Option<_>>()?;
            let (m, listed) = ranked(&format!("[#{}]", m_text(field)), &of, blank);
            self.tick()?;
            self.list(listed)?;
            sql.push(m);
        }
        let [x, y] = sql.as_slice() else {
            return None;
        };
        let op = if op == "==" { "=" } else { op };
        Some(format!("({x}) {op} ({y})"))
    }

    /// One side of a comparison: a whole-number constant as it is, anything else `(x ?? 0)`
    /// (DAX compares a blank as 0).
    fn operand(&mut self, e: &Expr) -> Option<String> {
        if let Some(n) = whole_constant(e) {
            self.tick()?;
            return Some(format!("({n})"));
        }
        let (m, kind) = self.value(e)?;
        if kind == Kind::Currency && !is_stored(e) {
            self.guard(past_currency(&m));
        }
        Some(format!("(({m}) ?? 0)"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bicraft_model::Measure;

    fn model() -> SemanticModel {
        let col = |n: &str, t: DataType| Column {
            name: n.into(),
            data_type: t,
            source_column: Some(n.to_uppercase()),
            ..Column::default()
        };
        SemanticModel {
            tables: vec![
                Table {
                    name: "Sales".into(),
                    columns: vec![
                        col("Qty", DataType::Int64),
                        col("Price", DataType::Double),
                        col("Wide", DataType::Int64),
                        col("Amount", DataType::Decimal),
                        col("Fee", DataType::Decimal),
                        col("Name", DataType::String),
                        col("Day", DataType::DateTime),
                    ],
                    measures: vec![Measure {
                        name: "Total".into(),
                        expression: "1".into(),
                        ..Measure::default()
                    }],
                    ..Table::default()
                },
                Table {
                    name: "Product".into(),
                    columns: vec![
                        col("List", DataType::Decimal),
                        col("Label", DataType::String),
                        col("Since", DataType::DateTime),
                    ],
                    ..Table::default()
                },
            ],
            ..SemanticModel::default()
        }
    }

    fn asked<'a, 'm>(
        related: &'a mut dyn FnMut(&'m Table, &'m Column) -> Option<String>,
        texts: &'a mut dyn FnMut(&'m Table, &'m Column) -> Option<Arc<Vec<String>>>,
    ) -> Asked<'a, 'm> {
        Asked {
            related,
            texts,
            dates: &|_, _| true,
            wide: &|_, c| c.name == "Wide",
            ordered: true,
        }
    }

    /// The M, kind and guards of `value` (optionally under `filter`) over Sales, RELATED columns
    /// named `rel_<column>`.
    fn bound(value: &str, filter: Option<&str>) -> Option<(String, Kind, Vec<String>)> {
        let model = model();
        let fact = model.tables.first().unwrap();
        let (Some(v), _) = bicraft_dax::parse_expression(value) else {
            panic!("{value}");
        };
        let f = filter.map(|f| bicraft_dax::parse_expression(f).0.unwrap());
        let mut rel = |_: &Table, c: &Column| Some(format!("rel_{}", c.name));
        bind(
            &model,
            fact,
            &v,
            f.as_ref(),
            &mut asked(&mut rel, &mut |_, _| None),
        )
        .map(|b| (b.m, b.kind, b.guards))
    }

    /// The M of every row's double and of the Currency rows' value of `value` (optionally under
    /// `filter`), whose rows mix a Currency with another kind.
    fn mixed(value: &str, filter: Option<&str>) -> Option<(String, String)> {
        let model = model();
        let fact = model.tables.first().unwrap();
        let v = bicraft_dax::parse_expression(value).0.unwrap();
        let f = filter.map(|f| bicraft_dax::parse_expression(f).0.unwrap());
        let mut rel = |_: &Table, c: &Column| Some(format!("rel_{}", c.name));
        let b = bind(
            &model,
            fact,
            &v,
            f.as_ref(),
            &mut asked(&mut rel, &mut |_, _| None),
        )?;
        assert_eq!(b.kind, Kind::Double, "{value}");
        Some((b.m, b.cur?))
    }

    /// The Currency rows' value of `value`, when its rows keep the types of their own.
    fn mixed_as(value: &str) -> Option<String> {
        let model = model();
        let fact = model.tables.first().unwrap();
        let v = bicraft_dax::parse_expression(value).0.unwrap();
        let mut rel = |_: &Table, c: &Column| Some(format!("rel_{}", c.name));
        bind(&model, fact, &v, None, &mut asked(&mut rel, &mut |_, _| None))?.cur
    }

    /// The guards of `value` (optionally under `filter`).
    fn guards(value: &str, filter: Option<&str>) -> Vec<String> {
        bound(value, filter).map(|b| b.2).unwrap_or_default()
    }

    /// The M and kind of `value` (optionally under `filter`).
    fn m(value: &str, filter: Option<&str>) -> Option<(String, Kind)> {
        bound(value, filter).map(|(m, k, _)| (m, k))
    }

    #[test]
    fn row_values_keep_dax_blanks_and_types() {
        assert_eq!(
            m("Sales[Qty] * Sales[Price]", None),
            Some(("([#\"QTY\"]) * ([#\"PRICE\"])".into(), Kind::Double))
        );
        assert_eq!(
            m("Sales[Qty] - (Sales[Price] + 2)", None),
            Some((
                "List.Sum({[#\"QTY\"], -([#\"PRICE\"]), -(2)})".into(),
                Kind::Double
            ))
        );
        assert_eq!(
            m("Sales[Qty] * RELATED(Product[List])", None),
            Some(("([#\"QTY\"]) * ([#\"rel_List\"])".into(), Kind::Currency))
        );
        // whole numbers the source holds as decimals
        assert_eq!(
            m("Sales[Wide] * Sales[Price]", None),
            Some(("(Int64.From([#\"WIDE\"])) * ([#\"PRICE\"])".into(), Kind::Double))
        );
        assert_eq!(
            m("Sales[Amount] + Sales[Fee]", None).map(|x| x.1),
            Some(Kind::Currency)
        );
        assert_eq!(
            m(
                "Sales[Amount]",
                Some("Sales[Qty] > 2 && Sales[Price] <> -1 && Sales[Qty] IN {1, 2}")
            )
            .map(|x| x.0),
            Some(
                "if (((([#\"QTY\"]) ?? 0) > (2)) and ((([#\"PRICE\"]) ?? 0) <> (-1))) and \
                 (List.Contains({1, 2}, [#\"QTY\"])) then [#\"AMOUNT\"] else null"
                    .into()
            )
        );
        // `||`, `NOT`, `IF`, `SWITCH` and divisions that never divide by 0
        assert_eq!(
            m(
                "Sales[Qty]",
                Some("NOT(Sales[Qty] = 1) || OR(Sales[Qty] IN {2}, NOT Sales[Price] < 0)")
            )
            .map(|x| x.0),
            Some(
                concat!(
                    r#"if (not ((([#"QTY"]) ?? 0) = (1))) or ((List.Contains({2}, [#"QTY"])) or "#,
                    r#"(not ((([#"PRICE"]) ?? 0) < (0)))) then [#"QTY"] else null"#
                )
                .into()
            )
        );
        assert_eq!(
            m("IF(Sales[Qty] > 0, Sales[Amount], -Sales[Fee])", None),
            Some((
                r#"if (([#"QTY"]) ?? 0) > (0) then ([#"AMOUNT"]) else (-([#"FEE"]))"#.into(),
                Kind::Currency
            ))
        );
        assert_eq!(
            m("IF(Sales[Qty] > 0, Sales[Price])", None).map(|x| x.1),
            Some(Kind::Double)
        );
        assert_eq!(
            m("SWITCH(Sales[Qty], 1, Sales[Price], 2, 5)", None),
            Some((
                concat!(
                    r#"if List.Contains({1}, [#"QTY"]) then ([#"PRICE"]) else "#,
                    r#"if List.Contains({2}, [#"QTY"]) then (5) else null"#
                )
                .into(),
                Kind::Double
            ))
        );
        assert_eq!(
            m("SWITCH(TRUE(), Sales[Qty] > 1, 1, -1)", None).map(|x| x.0),
            Some(r#"if (([#"QTY"]) ?? 0) > (1) then (1) else (-(1))"#.into())
        );
        assert_eq!(
            m("DIVIDE(Sales[Price], Sales[Qty] - 4, 0) + Sales[Qty] / -2", None),
            Some((
                concat!(
                    r#"List.Sum({if ((List.Sum({[#"QTY"], -(4)})) ?? 0) = 0 then (0) else "#,
                    r#"(([#"PRICE"]) / (if (List.Sum({[#"QTY"], -(4)})) = 0 then null else "#,
                    r#"(List.Sum({[#"QTY"], -(4)})))), ([#"QTY"]) / (-(2))})"#
                )
                .into(),
                Kind::Double
            ))
        );
        let folded = [
            // an infinity for 0
            ("Sales[Qty] / 0", None),
            ("Sales[Qty] / -0.0", None),
            ("DIVIDE(Sales[Qty])", None),
            // a quotient and an alternate of two types within a part of the value, or negated; a whole number
            // that is a decimal one by its type; a condition that is not a comparison, text
            ("DIVIDE(Sales[Qty], Sales[Price], Sales[Amount]) + 1", None),
            ("-DIVIDE(Sales[Qty], Sales[Price], Sales[Amount])", None),
            ("Sales[Amount] + DIVIDE(Sales[Qty], Sales[Price], 0)", None),
            ("IF(Sales[Qty] > 0, Sales[Amount], 1.0)", None),
            ("IF(Sales[Qty], 1, 0)", None),
            // the bench's `dq.pg.rows` measure, which must read the rows
            ("IF(NOT ISBLANK(Sales[Qty]), Sales[Amount])", None),
            ("IF(Sales[Name] = \"a\", 1, 0)", None),
            ("IF(Sales[Qty] > 1.5, 1, 0)", None),
            ("SWITCH(Sales[Qty], 1.5, 1)", None),
            ("SWITCH(Sales[Qty], BLANK(), 1)", None),
            ("SWITCH(Sales[Name], \"a\", 1)", None),
            ("SWITCH(Sales[Qty], 1)", None),
            ("SWITCH(TRUE(), Sales[Qty], 1)", None),
            ("Sales[Qty]", Some("NOT(Sales[Name] = \"a\")")),
            ("Sales[Qty]", Some("Sales[Qty] > 1 || Sales[Price] > 0.5")),
            // a rounding within another
            ("Sales[Amount] / 2 * Sales[Price]", None),
            ("(Sales[Amount] * 1.5) / Sales[Qty]", None),
            ("Sales[Name]", None),
            ("[Total] * Sales[Qty]", None),
            ("Product[List] * Sales[Qty]", None),
            ("RELATED(Sales[Qty])", None),
            ("ABS(Sales[Qty])", None),
            ("Sales[Qty]", Some("Sales[Price] > 1.5")),
            ("Sales[Qty]", Some("Sales[Name] = \"a\"")),
            ("Sales[Qty]", Some("Sales[Qty] IN {1, BLANK()}")),
        ]
        .into_iter()
        .filter(|(v, f)| m(v, *f).is_some())
        .collect::<Vec<_>>();
        assert!(folded.is_empty(), "{folded:?}");
        // a chain longer than the cap
        let long = vec!["Sales[Qty]"; MAX_NODES + 1].join(" + ");
        assert_eq!(m(&long, None), None);
    }

    #[test]
    fn branches_mixing_a_currency_are_bound_as_doubles_and_as_the_currency_rows() {
        let amount = r#"Double.From(([#"AMOUNT"]) * 10000) / 10000"#;
        let qty = r#"(([#"QTY"]) ?? 0) > (0)"#;
        // a Currency and whole numbers: a Currency, wherever the choice is
        assert_eq!(
            bound("IF(Sales[Qty] > 0, Sales[Amount], Sales[Qty])", None),
            Some((
                format!(r#"if {qty} then ([#"AMOUNT"]) else ([#"QTY"])"#),
                Kind::Currency,
                vec![format!(
                    r#"if (not ({qty})) and (((([#"QTY"]) ?? 0) > 922337203685477) or ((([#"QTY"]) ?? 0) < -922337203685477)) then 1 else null"#
                )]
            ))
        );
        for (value, kind) in [
            ("IF(Sales[Qty] > 0, Sales[Amount], 0) + 1", Kind::Currency),
            (
                "Sales[Qty] * IF(Sales[Qty] > 0, Sales[Amount], 0)",
                Kind::Currency,
            ),
            ("-IF(Sales[Qty] > 0, Sales[Amount], 0)", Kind::Currency),
            ("DIVIDE(IF(Sales[Qty] > 0, Sales[Amount], 0), 2)", Kind::Currency),
            ("DIVIDE(Sales[Amount], Sales[Qty], 0) + 1", Kind::Currency),
            (
                "SWITCH(Sales[Qty], 1, Sales[Amount], 2, 1, Sales[Fee])",
                Kind::Currency,
            ),
            (
                "IF(Sales[Qty] > 0, Sales[Amount], Sales[Price]) + 1",
                Kind::Double,
            ),
            ("-IF(Sales[Qty] > 0, Sales[Price], Sales[Amount])", Kind::Double),
        ] {
            assert_eq!(m(value, None).map(|x| x.1), Some(kind), "{value}");
            assert_eq!(mixed_as(value), None, "{value}");
        }
        // a Currency and a double added: a double, the amounts before it added as amounts
        assert_eq!(
            m("Sales[Price] + Sales[Amount]", None),
            Some((format!(r#"List.Sum({{[#"PRICE"], {amount}}})"#), Kind::Double))
        );
        assert_eq!(
            m("Sales[Amount] - Sales[Fee] + Sales[Price]", None),
            Some((
                concat!(
                    r#"List.Sum({Double.From((List.Sum({[#"AMOUNT"], -([#"FEE"])})) * 10000) / 10000, "#,
                    r#"[#"PRICE"]})"#
                )
                .into(),
                Kind::Double
            ))
        );
        // beside a decimal number an amount is one, in every group (G656)
        assert_eq!(
            m("IF(Sales[Qty] > 0, Sales[Amount], Sales[Price])", None),
            Some((
                format!(r#"if {qty} then ({amount}) else ([#"PRICE"])"#),
                Kind::Double
            ))
        );
        assert_eq!(
            mixed("IF(Sales[Qty] > 0, Sales[Amount], Sales[Price])", None),
            None
        );
        // the alternate of a division keeps its own type: in a choice, the rows tell
        assert_eq!(
            m(
                "IF(Sales[Qty] > 0, DIVIDE(Sales[Qty], Sales[Price], Sales[Amount]), Sales[Price])",
                None
            ),
            None
        );
        // the Currency's range is guarded where its branch is taken
        assert_eq!(
            guards("IF(Sales[Qty] > 0, Sales[Price], Sales[Amount])", None),
            vec![format!(
                r#"if (not ({qty})) and (((([#"AMOUNT"]) ?? 0) > 900719925474) or ((([#"AMOUNT"]) ?? 0) < -900719925474)) then 1 else null"#
            )]
        );
        assert_eq!(
            mixed("DIVIDE(Sales[Qty], Sales[Price], Sales[Amount])", None).map(|x| x.1),
            Some(r#"if (([#"PRICE"]) ?? 0) = 0 then ([#"AMOUNT"]) else null"#.into())
        );
        // one kind, or whole numbers with doubles: no Currency binding
        let model = model();
        let fact = model.tables.first().unwrap();
        let mut rel = |_: &Table, c: &Column| Some(format!("rel_{}", c.name));
        for v in [
            "IF(Sales[Qty] > 0, Sales[Amount], Sales[Fee])",
            "IF(Sales[Qty] > 0, 1, Sales[Price])",
        ] {
            let e = bicraft_dax::parse_expression(v).0.unwrap();
            assert_eq!(
                bind(&model, fact, &e, None, &mut asked(&mut rel, &mut |_, _| None)).map(|b| b.cur),
                Some(None),
                "{v}"
            );
        }
    }

    /// A date is compared as a filter would compare it, a blank being 1899-12-30.
    #[test]
    fn dates_are_compared_as_dax_compares_them() {
        let cond = |c: &str| m("Sales[Qty]", Some(c)).map(|x| x.0);
        let kept = |c: &str| Some(format!(r#"if {c} then [#"QTY"] else null"#));
        let day = r#"[#"DAY"]"#;
        for (c, want) in [
            (
                "Sales[Day] >= dt\"2024-02-29\"",
                format!("({day} <> null and ({day} >= #date(2024, 2, 29)))"),
            ),
            (
                "DATE(2024, 2, 29) > Sales[Day]",
                format!("not ({day} <> null and ({day} >= #date(2024, 2, 29)))"),
            ),
            (
                "Sales[Day] <> DATE(2024, 2, 29)",
                format!("not ({day} <> null and ({day} = #date(2024, 2, 29)))"),
            ),
            (
                "Sales[Day] == dt\"2024-02-29\"",
                format!("({day} <> null and ({day} = #date(2024, 2, 29)))"),
            ),
            (
                "RELATED(Product[Since]) IN {DATE(2024, 1, 1), DATE(2024, 1, 2)}",
                r#"([#"rel_Since"] <> null and ([#"rel_Since"] = #date(2024, 1, 1) or [#"rel_Since"] = #date(2024, 1, 2)))"#
                    .to_string(),
            ),
        ] {
            assert_eq!(cond(c), kept(&want), "{c}");
        }
        for c in [
            // a time, a day that is none, a number, two columns
            "Sales[Day] >= dt\"2024-02-29T06:00:00\"",
            "Sales[Day] >= DATE(2024, 2, 30)",
            "Sales[Day] >= 45000",
            "Sales[Day] >= RELATED(Product[Since])",
        ] {
            assert_eq!(cond(c), None, "{c}");
        }
    }

    /// Two columns of many texts are compared by the source, where no text is spelt in two ways.
    #[test]
    fn columns_of_many_texts_are_compared_by_the_source() {
        let bound = |c: &str, more: &[&str]| {
            let model = model();
            let fact = model.tables.first().unwrap();
            let v = bicraft_dax::parse_expression("Sales[Qty]").0.unwrap();
            let f = bicraft_dax::parse_expression(c).0.unwrap();
            let mut rel = |_: &Table, c: &Column| Some(format!("rel_{}", c.name));
            let mut texts = |t: &Table, _: &Column| {
                let from = if t.name == "Sales" { 0 } else { 400 };
                let of = (from..from + 700).map(|i| format!("city {i}"));
                Some(Arc::new(
                    of.chain(more.iter().map(|x| x.to_string())).collect::<Vec<_>>(),
                ))
            };
            bind(&model, fact, &v, Some(&f), &mut asked(&mut rel, &mut texts)).map(|b| b.m)
        };
        let same = r#"([#"NAME"] ?? "") = ([#"rel_Label"] ?? "")"#;
        assert_eq!(
            bound("Sales[Name] = RELATED(Product[Label])", &[]),
            Some(format!(r#"if ({same}) then [#"QTY"] else null"#))
        );
        assert_eq!(
            bound("Sales[Name] <> RELATED(Product[Label])", &[]),
            Some(format!(r#"if not ({same}) then [#"QTY"] else null"#))
        );
        // an order, a text in two cases, one with a space the model drops
        assert_eq!(bound("Sales[Name] < RELATED(Product[Label])", &[]), None);
        assert_eq!(bound("Sales[Name] = RELATED(Product[Label])", &["City 3"]), None);
        assert_eq!(bound("Sales[Name] = RELATED(Product[Label])", &["Lyon "]), None);
        // a blank is no empty text for `==`
        assert_eq!(bound("Sales[Name] == RELATED(Product[Label])", &[""]), None);
        assert!(bound("Sales[Name] == RELATED(Product[Label])", &[]).is_some());
        assert!(bound("Sales[Name] = RELATED(Product[Label])", &[""]).is_some());
    }

    #[test]
    fn divisions_by_columns_and_currency_arithmetic_carry_their_guards() {
        // a value divided by a blank or 0 is counted, under the conditions that lead to it
        assert_eq!(
            bound("Sales[Qty] / Sales[Price]", None),
            Some((
                r#"([#"QTY"]) / (if ([#"PRICE"]) = 0 then null else ([#"PRICE"]))"#.into(),
                Kind::Double,
                vec![r#"if ((([#"QTY"]) <> null) and ((([#"PRICE"]) ?? 0) = 0)) then 1 else null"#.into()]
            ))
        );
        assert_eq!(
            guards("IF(Sales[Price] <> 0, Sales[Qty] / Sales[Price], 1)", None),
            vec![concat!(
                r#"if ((([#"PRICE"]) ?? 0) <> (0)) and ((([#"QTY"]) <> null) and "#,
                r#"((([#"PRICE"]) ?? 0) = 0)) then 1 else null"#
            )]
        );
        // the value's under the filter, the filter's own on every row
        assert_eq!(
            guards("Sales[Qty] / Sales[Price]", Some("Sales[Qty] / Sales[Qty] > 1")),
            vec![
                concat!(
                    r#"if (((([#"QTY"]) / (if ([#"QTY"]) = 0 then null else ([#"QTY"]))) ?? 0) > "#,
                    r#"(1)) and (((([#"QTY"]) <> null) and ((([#"PRICE"]) ?? 0) = 0))) then 1 else null"#
                ),
                r#"if ((([#"QTY"]) <> null) and ((([#"QTY"]) ?? 0) = 0)) then 1 else null"#,
            ]
        );
        // `SWITCH`'s later arms and else hold where the earlier ones do not match
        let arms = guards(
            "SWITCH(TRUE(), Sales[Price] = 0, 0, Sales[Qty] / Sales[Price])",
            None,
        );
        assert_eq!(arms.len(), 1, "{arms:?}");
        assert!(
            arms[0].starts_with(r#"if (not ((([#"PRICE"]) ?? 0) = (0))) and ("#),
            "{arms:?}"
        );
        // DIVIDE needs no guard; constants other than 0 neither
        assert_eq!(
            guards("DIVIDE(Sales[Qty], Sales[Price])", None),
            Vec::<String>::new()
        );
        assert_eq!(guards("Sales[Price] / -4", None), Vec::<String>::new());
        // a Currency quotient: its ten-thousandths divided, rounded half away from zero, its
        // dividend's range guarded (a whole divisor keeps the quotient within it)
        let (half, kind, half_guards) = bound("Sales[Amount] / Sales[Qty]", None).unwrap();
        assert_eq!(kind, Kind::Currency);
        assert_eq!(
            half,
            concat!(
                r#"Currency.From(Number.RoundAwayFromZero(Double.From(([#"AMOUNT"]) * 10000) / "#,
                r#"(if ([#"QTY"]) = 0 then null else ([#"QTY"]))) / 10000)"#
            )
        );
        let all = half_guards.join(" | ");
        assert!(all.contains(r#"((([#"AMOUNT"]) ?? 0) > 900719925474)"#), "{all}");
        assert!(!all.contains("4503599627370496"), "{all}");
        // by a double: the rounded value's range guarded too, unless a constant keeps it small
        let (_, kind, _) = bound("Sales[Amount] * Sales[Price]", None).unwrap();
        assert_eq!(kind, Kind::Currency);
        let rounded = |e: &str| guards(e, None).join(" | ").contains("> 4503599627370496)");
        assert!(rounded("Sales[Amount] * Sales[Price]"));
        assert!(!rounded("Sales[Amount] * 0.5"));
        assert!(rounded("Sales[Amount] / 0.5"));
        assert!(!rounded("Sales[Amount] / -4"));
        // a number by a Currency, two Currency values: doubles of the ten-thousandths over 10 000
        let (fee, kind, _) = bound("Sales[Qty] / Sales[Fee]", None).unwrap();
        assert_eq!(kind, Kind::Double);
        assert!(
            fee.starts_with(r#"([#"QTY"]) / (if (Double.From(([#"FEE"]) * 10000) / 10000) = 0"#),
            "{fee}"
        );
        assert_eq!(
            bound("Sales[Amount] * Sales[Fee]", None).map(|b| b.1),
            Some(Kind::Double)
        );
    }
}
