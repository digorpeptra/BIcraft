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
//! ([`Binder::texts_compared`]).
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
//! 10000) / 10000`). `IF` / `SWITCH` branches and `DIVIDE` alternates that mix a Currency with
//! another kind, where they are the row's value, are bound twice: as every row's double (the
//! Currency branches as the double of their ten-thousandths over 10 000) and as the Currency
//! rows' value alone (the other branches blank, [`Bound::cur`]); the evaluator's iterator is a
//! Currency over a group whose values are all Currency and a double of every value otherwise, so
//! the grouped query's counts of both say which aggregate is DAX's. A mix within a part of the
//! value (`IF(…) + 1`), a Currency added to a double (the evaluator types it by the double's
//! values: one holding a whole number adds to a Currency exactly), a Currency rounding within
//! another one, a constant that is not whole in a condition, other text and anything else keep
//! the rows.
//!
//! The guards ([`Bound::guards`]) are the M of row expressions, each 1 for a row whose value the
//! source would not compute as DAX does and null otherwise (one each, so each stays within the
//! source's cap of parts): a division by a blank or 0 of a
//! value that is not blank, a Currency whose ten-thousandths reach 2^53 (above 900 719 925 474;
//! their double would not be exact), a product or quotient to round whose ten-thousandths reach
//! 2^52. Each test holds under the conditions that lead to it (a `FILTER`'s, an `IF`'s branch, a
//! `SWITCH`'s arm, a `DIVIDE`'s alternate), so `IF(b <> 0, a / b)` has no row to count. The
//! grouped query counts them by group, and a visual with any takes the rows.

use std::collections::{BTreeMap, HashMap};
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

/// Most constants of an `IN` list.
const MAX_LISTED: usize = 1000;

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

    /// `a + b`: a Currency with a double is a double in DAX, not exact at the source.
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

    /// The values of `IF` / `SWITCH` branches of kinds `a` and `b`: one kind, or whole numbers
    /// with doubles. A Currency beside another kind is none: `AVERAGEX` of Currency and
    /// double values is a double, of Currency values only a
    /// Currency rounded to 4 places, so no one column of the source gives it ([`Binder::join`]).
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
    /// For a value whose rows mix a Currency with whole numbers, or with the double of a `DIVIDE` (`m` then holds every
    /// row's double): the M of the Currency rows' value, null on the others' rows. A group whose
    /// values are all Currency (as many values of `cur` as of `m`) gets the Currency aggregate
    /// of `cur`, any other the double one of `m`, as the evaluator's iterators.
    pub cur: Option<String>,
    /// With `cur`: the other rows' values are whole numbers, so that the expression is a Currency by its type and so is the
    /// aggregate of every group (`is_amount` in `preview_eval_tables.rs`).
    pub amounts: bool,
}

/// An `IF` / `SWITCH` branch or a `DIVIDE`'s alternate or quotient: its M, kind, and the
/// conditions that hold where it is bound (for the guards of its conversion to a double).
struct Branch {
    m: String,
    kind: Kind,
    path: Vec<String>,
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

struct Binder<'a, 'm> {
    model: &'m SemanticModel,
    fact: &'m Table,
    reads: Vec<&'m Column>,
    nodes: usize,
    /// In a condition: constants must be whole numbers.
    in_cond: bool,
    /// The grouped query's column holding `RELATED(table[column])`, `None` when that table is
    /// not joined.
    related: &'a mut dyn FnMut(&'m Table, &'m Column) -> Option<String>,
    /// The distinct values of a text column of the fact, or of a table it reaches with
    /// `RELATED`, as its source holds them, `None` when the source does not compare them exactly
    /// (`preview_dq.rs`, `texts`).
    texts: &'a mut dyn FnMut(&'m Table, &'m Column) -> Option<Arc<Vec<String>>>,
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
    /// Whether branches mixing a Currency with another kind were bound as doubles.
    mixed: bool,
    /// In the second binding, whether a branch mixed with a Currency is a double.
    real: bool,
}

/// What one binding of a row expression gives (see [`bind`]).
struct Pass<'m> {
    m: String,
    kind: Kind,
    reads: Vec<&'m Column>,
    guards: Vec<String>,
    resolved: Vec<[String; 3]>,
    mixed: bool,
    real: bool,
}

/// `value` (kept by `filter`) bound once: as every row's value, or with `currency` as the
/// Currency rows' value of a mixed one.
fn pass<'m>(
    model: &'m SemanticModel,
    fact: &'m Table,
    value: &Expr,
    filter: Option<&Expr>,
    related: &mut dyn FnMut(&'m Table, &'m Column) -> Option<String>,
    texts: &mut dyn FnMut(&'m Table, &'m Column) -> Option<Arc<Vec<String>>>,
    currency: bool,
) -> Option<Pass<'m>> {
    let mut b = Binder {
        model,
        fact,
        reads: Vec::new(),
        nodes: 0,
        in_cond: false,
        related,
        texts,
        path: Vec::new(),
        guards: Vec::new(),
        rounds: 0,
        tail: None,
        resolved: Vec::new(),
        currency,
        mixed: false,
        real: false,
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
        real: b.real,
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
/// as DAX does. `related` names the grouped query's column of a `RELATED` column; `texts` gives
/// the source's distinct values of a text column of the fact or of a table `RELATED` reads (for
/// its conditions).
pub(super) fn bind<'m>(
    model: &'m SemanticModel,
    fact: &'m Table,
    value: &Expr,
    filter: Option<&Expr>,
    related: &mut dyn FnMut(&'m Table, &'m Column) -> Option<String>,
    texts: &mut dyn FnMut(&'m Table, &'m Column) -> Option<Arc<Vec<String>>>,
) -> Option<Bound<'m>> {
    let first = pass(model, fact, value, filter, &mut *related, &mut *texts, false)?;
    // a mixed value: its Currency rows' value too (its guards are among the first binding's,
    // which converts the Currency branches to doubles)
    let (cur, amounts) = if first.mixed {
        let second = pass(model, fact, value, filter, related, texts, true)?;
        if second.kind != Kind::Currency {
            return None;
        }
        // (the alternate of a `DIVIDE` that is no whole number keeps its own type beside the quotient's: each group's rows tell the
        // aggregate's; in another choice, or with one in it, that is left to the rows)
        let alternate = is_divide(value);
        if alternates(value, 0) > usize::from(alternate) || (alternate && chooses_within(value)) {
            return None;
        }
        // (a whole number in place of a quotient that is an amount is one)
        let whole = !second.real;
        let open = match value {
            Expr::Call { args, .. } if alternate => args.iter().flatten().any(|x| type_is_open(x, 0)),
            _ => type_is_open(value, 0),
        };
        if whole && open {
            return None;
        }
        match alternate || whole {
            true => (Some(second.m), whole),
            // (an amount beside a decimal number is one, in every group: `given_type` in `preview_eval_tables.rs`)
            false => (None, false),
        }
    } else {
        (None, false)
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
        amounts,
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

/// The M of a text column's rank (`field`: the column's M, `groups`: its values' M by rank,
/// `blank`: a blank's rank) and its count of nodes: `if List.Contains({…}, field) then r else …`
/// ending with the blank's rank, the values of that rank left out; or, when that is smaller,
/// `if field <> null then <the same chain over every rank, the one of most values its else>
/// else blank`.
fn ranked(field: &str, mut groups: BTreeMap<usize, Vec<String>>, blank: usize) -> (String, usize) {
    let chain = |groups: &[(&usize, &Vec<String>)], last: usize| {
        let mut m = last.to_string();
        let mut nodes = 1usize;
        for (r, values) in groups.iter().rev() {
            m = format!(
                "if List.Contains({{{}}}, {field}) then {r} else ({m})",
                values.join(", ")
            );
            nodes = nodes.saturating_add(4).saturating_add(values.len());
        }
        (m, nodes)
    };
    let all: Vec<(&usize, &Vec<String>)> = groups.iter().collect();
    let tested = all.iter().max_by_key(|(_, v)| v.len()).map(|(most, _)| {
        let others: Vec<(&usize, &Vec<String>)> = all.iter().copied().filter(|(r, _)| r != most).collect();
        let (m, nodes) = chain(&others, **most);
        (
            format!("if {field} <> null then ({m}) else {blank}"),
            nodes.saturating_add(4),
        )
    });
    groups.remove(&blank);
    let listed: Vec<(&usize, &Vec<String>)> = groups.iter().collect();
    let plain = chain(&listed, blank);
    match tested {
        Some(t) if t.1 < plain.1 => t,
        _ => plain,
    }
}

/// `e` when it is a text constant.
fn text_constant(e: &Expr) -> Option<String> {
    match e {
        Expr::Str { value, .. } => Some(value.clone()),
        _ => None,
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
/// `blank` for a null, with its nodes (at most `room`): the fewest nodes of the forms of
/// [`Binder::texts_kept`]. Lists are counted as before runs existed (a list's values and one,
/// one more with `not`), runs by their row condition's nodes.
fn text_set(f: &str, values: &[String], kept: &[bool], blank: bool, room: usize) -> Option<(String, usize)> {
    let side = |want: bool| -> Vec<String> {
        values
            .iter()
            .zip(kept)
            .filter(|(_, k)| **k == want)
            .map(|(v, _)| m_text(v))
            .collect()
    };
    let (yes, no) = (side(true), side(false));
    let mut forms: Vec<(usize, String)> = Vec::new();
    let form = |forms: &mut Vec<(usize, String)>, nodes: usize, m: String| {
        if nodes <= room {
            forms.push((nodes, m));
        }
    };
    // a list of the values where the condition holds, or of those where it does not
    if !blank {
        if !yes.is_empty() && yes.len() <= MAX_LISTED {
            form(
                &mut forms,
                yes.len() + 1,
                format!("List.Contains({{{}}}, {f})", yes.join(", ")),
            );
        }
        if no.is_empty() {
            form(&mut forms, 2, format!("{f} <> null"));
        } else if no.len() <= MAX_LISTED {
            form(
                &mut forms,
                no.len() + 6,
                format!("{f} <> null and not List.Contains({{{}}}, {f})", no.join(", ")),
            );
        }
    } else {
        if !no.is_empty() && no.len() <= MAX_LISTED {
            form(
                &mut forms,
                no.len() + 2,
                format!("not (List.Contains({{{}}}, {f}))", no.join(", ")),
            );
        }
        if yes.is_empty() {
            form(&mut forms, 3, format!("not ({f} <> null)"));
        } else if yes.len() <= MAX_LISTED {
            form(
                &mut forms,
                yes.len() + 6,
                format!("List.Contains({{{}}}, {f}) or not ({f} <> null)", yes.join(", ")),
            );
        }
    }
    // when no list fits: the runs of either side, behind `f <> null`
    if forms.is_empty() {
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
            form(&mut forms, n.saturating_add(extra), m);
        }
    }
    forms.into_iter().min_by_key(|(n, _)| *n).map(|(n, m)| (m, n))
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

impl<'m> Binder<'_, 'm> {
    fn tick(&mut self) -> Option<()> {
        self.nodes += 1;
        (self.nodes <= MAX_NODES).then_some(())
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
        })
    }

    /// The branches' M (`None`: blank) and their kind: one kind, or whole numbers with doubles
    /// ([`Kind::either`]). Branches that mix a Currency with another kind, where they are the
    /// row's value (un-negated: the evaluator's `-` of a Currency 0 is +0), are bound as doubles,
    /// the Currency ones as the double of their ten-thousandths over 10 000 (their range guarded
    /// where they are bound, unless a rounding's guards bound it), and the binding is marked
    /// mixed; in the Currency binding the other
    /// kinds' branches are blank.
    fn join(&mut self, branches: &[Branch], tail: Option<bool>) -> Option<(Vec<Option<String>>, Kind)> {
        let (first, rest) = branches.split_first()?;
        let joined = rest.iter().try_fold(first.kind, |k, b| Kind::either(k, b.kind));
        if let Some(kind) = joined {
            return Some((branches.iter().map(|b| Some(b.m.clone())).collect(), kind));
        }
        if tail != Some(false) {
            return None;
        }
        if self.currency {
            self.real |= branches.iter().any(|b| b.kind == Kind::Double);
            let ms = branches
                .iter()
                .map(|b| (b.kind == Kind::Currency).then(|| b.m.clone()))
                .collect();
            return Some((ms, Kind::Currency));
        }
        self.mixed = true;
        let mut ms = Vec::new();
        for b in branches {
            ms.push(Some(if b.m.starts_with(ROUNDED) {
                // a rounding is within the exact range already: its product or quotient is
                // guarded below 2^52 ten-thousandths, or within its operand's guarded range
                format!("Double.From(({}) * 10000) / 10000", b.m)
            } else if b.kind == Kind::Currency {
                let at = std::mem::replace(&mut self.path, b.path.clone());
                let m = self.double(&b.m);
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
                for (_, k) in &terms {
                    kind = Kind::plus(kind, *k)?;
                }
                let list: Vec<&str> = terms.iter().map(|(m, _)| m.as_str()).collect();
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
                        .any(|m| m.name.eq_ignore_ascii_case(name)) =>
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
                Some((format!("[#{}]", m_text(source)), kind))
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
                        };
                        let (ms, kind) = self.join(&[o, q], tail)?;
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
                        let (ms, kind) = self.join(&[a, b], tail)?;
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
                let alias = (self.related)(d, c)?;
                Some((format!("[#{}]", m_text(&alias)), kind))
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
        let (ms, kind) = self.join(&branches, tail)?;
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
                let values: Vec<String> = rows
                    .iter()
                    .map(|r| whole_constant(r).map(|n| n.to_string()))
                    .collect::<Option<_>>()?;
                let (x, _) = self.value(lhs)?;
                Some(format!("List.Contains({{{}}}, {x})", values.join(", ")))
            }
            _ => None,
        }
    }

    /// `e` when it is a text column of the fact (`t[c]`, or `[c]` naming no measure) or
    /// `RELATED(d[c])` of a text column of another table: the column and its table.
    fn text_column(&self, e: &Expr) -> Option<(&'m Table, &'m Column)> {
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
            return data_column(d, name)
                .filter(|c| c.data_type == DataType::String)
                .map(|c| (d, c));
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
                .any(|m| m.name.eq_ignore_ascii_case(name)) =>
            {
                return None;
            }
            _ => {}
        }
        data_column(self.fact, name)
            .filter(|c| c.data_type == DataType::String)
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
    /// stored empty must give a blank's answer; otherwise `None`. When that list does not fit the
    /// row expression's nodes, the other side is listed (`[c] <> null and not List.Contains` of
    /// the values where it is false, or `List.Contains … or not ([c] <> null)`), and when
    /// neither fits, either side as its runs in the source's order ([`runs::runs`]: ranges
    /// `[c] >= "first" and [c] <= "last"` the source compares under its binary collation, behind
    /// `[c] <> null`), whichever has the fewest nodes; `None` when none fits. A column of a table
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
        let room = MAX_NODES.checked_sub(self.nodes)?;
        let (m, nodes) = text_set(&format!("[#{}]", m_text(&field)), &values, &kept, blank, room)?;
        self.nodes = self.nodes.checked_add(nodes)?;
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
            (self.related)(t, c)?
        };
        let values = (self.texts)(t, c)?;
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
    /// blank's. `None` when either column's values cannot be read or compared, or past the cap of
    /// nodes.
    fn texts_compared(
        &mut self,
        a: (&'m Table, &'m Column),
        op: &str,
        b: (&'m Table, &'m Column),
    ) -> Option<String> {
        let (field_a, values_a) = self.text_field(a)?;
        let (field_b, values_b) = self.text_field(b)?;
        // each value listed takes a node at least
        if values_a.len().checked_add(values_b.len())? > MAX_NODES {
            return None;
        }
        let culture = self.model.culture.as_deref().unwrap_or("en-US");
        let storage = TextStorage::for_culture(culture, true);
        let lang = self.text_order();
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
            let mut groups: BTreeMap<usize, Vec<String>> = BTreeMap::new();
            for (v, _, class) in values {
                groups.entry(*rank.get(*class)?).or_default().push(m_text(v));
            }
            let (m, nodes) = ranked(&format!("[#{}]", m_text(field)), groups, blank);
            self.nodes = self.nodes.checked_add(nodes)?;
            sql.push(m);
        }
        if self.nodes > MAX_NODES {
            return None;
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
                        col("Amount", DataType::Decimal),
                        col("Fee", DataType::Decimal),
                        col("Name", DataType::String),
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
                    columns: vec![col("List", DataType::Decimal)],
                    ..Table::default()
                },
            ],
            ..SemanticModel::default()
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
        bind(&model, fact, &v, f.as_ref(), &mut rel, &mut |_, _| None).map(|b| (b.m, b.kind, b.guards))
    }

    /// The M of every row's double and of the Currency rows' value of `value` (optionally under
    /// `filter`), whose rows mix a Currency with another kind.
    fn mixed(value: &str, filter: Option<&str>) -> Option<(String, String)> {
        let model = model();
        let fact = model.tables.first().unwrap();
        let v = bicraft_dax::parse_expression(value).0.unwrap();
        let f = filter.map(|f| bicraft_dax::parse_expression(f).0.unwrap());
        let mut rel = |_: &Table, c: &Column| Some(format!("rel_{}", c.name));
        let b = bind(&model, fact, &v, f.as_ref(), &mut rel, &mut |_, _| None)?;
        assert_eq!(b.kind, Kind::Double, "{value}");
        Some((b.m, b.cur?))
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
            // branches mixing a Currency with another kind within a part of the value, or
            // negated; a condition that is not a comparison, text
            ("IF(Sales[Qty] > 0, Sales[Amount], Sales[Price]) + 1", None),
            ("Sales[Qty] * IF(Sales[Qty] > 0, Sales[Amount], 0)", None),
            ("-IF(Sales[Qty] > 0, Sales[Amount], 0)", None),
            ("DIVIDE(IF(Sales[Qty] > 0, Sales[Amount], 0), 2)", None),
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
            // a Currency with a double (typed by the double's values), a rounding within another
            ("Sales[Amount] + Sales[Price]", None),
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
        assert_eq!(
            mixed("IF(Sales[Qty] > 0, Sales[Amount], Sales[Qty])", None),
            Some((
                format!(r#"if {qty} then ({amount}) else ([#"QTY"])"#),
                format!(r#"if {qty} then ([#"AMOUNT"]) else null"#),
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
            mixed("IF(Sales[Qty] > 0, Sales[Qty], Sales[Amount])", None).map(|x| x.1),
            Some(format!(r#"if not ({qty}) then ([#"AMOUNT"]) else null"#))
        );
        assert_eq!(
            mixed("SWITCH(Sales[Qty], 1, Sales[Amount], 2, 1, Sales[Fee])", None).map(|x| x.1),
            Some(
                concat!(
                    r#"if List.Contains({1}, [#"QTY"]) then ([#"AMOUNT"]) else "#,
                    r#"if not (List.Contains({2}, [#"QTY"])) then (([#"FEE"])) else null"#
                )
                .into()
            )
        );
        assert_eq!(
            mixed("DIVIDE(Sales[Qty], Sales[Price], Sales[Amount])", None).map(|x| x.1),
            Some(r#"if (([#"PRICE"]) ?? 0) = 0 then ([#"AMOUNT"]) else null"#.into())
        );
        // a Currency quotient beside a whole alternate, nested and filtered
        assert_eq!(
            mixed("DIVIDE(Sales[Amount], Sales[Qty], 0)", None).map(|x| x.1),
            Some(
                concat!(
                    r#"if not ((([#"QTY"]) ?? 0) = 0) then (Currency.From(Number.RoundAwayFromZero("#,
                    r#"Double.From(([#"AMOUNT"]) * 10000) / (if ([#"QTY"]) = 0 then null else "#,
                    r#"([#"QTY"]))) / 10000)) else null"#
                )
                .into()
            )
        );
        assert_eq!(
            mixed(
                "IF(Sales[Qty] > 0, IF(Sales[Qty] > 5, Sales[Amount], Sales[Qty]), Sales[Fee] * 2)",
                Some("Sales[Qty] <> 1")
            )
            .map(|x| x.1),
            Some(
                concat!(
                    r#"if (([#"QTY"]) ?? 0) <> (1) then if (([#"QTY"]) ?? 0) > (0) then "#,
                    r#"(if (([#"QTY"]) ?? 0) > (5) then ([#"AMOUNT"]) else null) else "#,
                    r#"(([#"FEE"]) * (2)) else null"#
                )
                .into()
            )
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
                bind(&model, fact, &e, None, &mut rel, &mut |_, _| None).map(|b| b.cur),
                Some(None),
                "{v}"
            );
        }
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
