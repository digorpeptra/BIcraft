//! The value of a DirectQuery iterator's row, sent to the source (G141, BIcraft's own design):
//! `SUMX(t, e)` or `SUMX(FILTER(t, c), e)` (`AVERAGEX`, `MINX`, `MAXX`, `COUNTX` too) whose `e`
//! and `c` are made of columns of `t`, `RELATED` columns of tables `t` reaches many-to-one,
//! number constants, `+`, `-`, `*`, divisions (`DIVIDE`, `/` by a constant), `IF`, `SWITCH`,
//! comparisons, `IN` lists, `&&`, `||` and `NOT`, written as the M body of the
//! `Table.TransformRows` the grouped query aggregates (`preview_dq_agg.rs`).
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
//! a value by a blank or 0 into an infinity (which no source gives the same on every platform)
//! are counted by a guard (below).
//!
//! The values keep DAX's types: whole numbers with doubles, or with Currency (exact sums, and
//! products by whole numbers); a quotient is a double. Currency arithmetic follows the
//! evaluator's (`preview_currency.rs`): a Currency divided by, or multiplied by, a whole number
//! or a double is a Currency, the double of its ten-thousandths divided or multiplied, rounded
//! half away from zero (`Currency.From(Number.RoundAwayFromZero(Double.From(a * 10000) / b) /
//! 10000)`); a number divided by a Currency, two Currency values divided or multiplied are
//! doubles, each Currency as the double of its ten-thousandths over 10 000 (`Double.From(a *
//! 10000) / 10000`). A Currency added to a double, and `IF` / `SWITCH` / `DIVIDE` alternates
//! that mix a Currency with another kind, keep the rows: the evaluator's type of those depends
//! on the values (a double holding a whole number adds to a Currency exactly) and on the branch
//! each row takes (an average of Currency values only is a Currency rounded to 4 places). A
//! Currency rounding within another one, a constant that is not whole in a condition, text and
//! anything else keep the rows too.
//!
//! The guards ([`Bound::guards`]) are the M of row expressions, each 1 for a row whose value the
//! source would not compute as DAX does and null otherwise (one each, so each stays within the
//! source's cap of parts): a division by a blank or 0 of a
//! value that is not blank, a Currency whose ten-thousandths reach 2^53 (above 900 719 925 474;
//! their double would not be exact), a product or quotient to round whose ten-thousandths reach
//! 2^52. Each test holds under the conditions that lead to it (a `FILTER`'s, an `IF`'s branch, a
//! `SWITCH`'s arm, a `DIVIDE`'s alternate), so `IF(b <> 0, a / b)` has no row to count. The
//! grouped query counts them by group, and a visual with any takes the rows.

use bicraft_dax::ast::Expr;
use bicraft_model::{Column, DataType, SemanticModel, Table};

use super::{data_column, m_text, model_table};

/// Most nodes of a row expression, the cap the source's fold applies too.
const MAX_NODES: usize = bicraft_data::connect::MAX_ROW_NODES;

/// Most constants of an `IN` list.
const MAX_LISTED: usize = 1000;

/// The largest Currency whose ten-thousandths a guard lets the source turn into a double: below
/// 2^53 ten-thousandths, so the double is exact.
const UNITS_MAX: i64 = 900_719_925_474;

/// The largest double of ten-thousandths a guard lets the source round (2^52): its rounding is a
/// whole number the double holds exactly, far within the Currency's range.
const ROUNDED_MAX: i64 = 4_503_599_627_370_496;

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
    /// with doubles. A Currency beside whole numbers keeps the rows: each row keeps its branch's
    /// type in DAX, and `AVERAGEX` of Currency and whole values is a double, of Currency values
    /// only a Currency rounded to 4 places, so the source's Currency column would not give it.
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
    /// The M conditions that hold where the expression being bound is evaluated.
    path: Vec<String>,
    /// The M tests of the rows the source would not compute as DAX does, each with its path.
    guards: Vec<String>,
    /// The Currency roundings bound so far (one is never within another).
    rounds: usize,
}

/// The value `value` of the fact `fact`'s rows, kept by `filter` (a `FILTER` condition), as the
/// M of a `Table.TransformRows` body; `None` when it is not a row expression the source computes
/// as DAX does. `related` names the grouped query's column of a `RELATED` column.
pub(super) fn bind<'m>(
    model: &'m SemanticModel,
    fact: &'m Table,
    value: &Expr,
    filter: Option<&Expr>,
    related: &mut dyn FnMut(&'m Table, &'m Column) -> Option<String>,
) -> Option<Bound<'m>> {
    let mut b = Binder {
        model,
        fact,
        reads: Vec::new(),
        nodes: 0,
        in_cond: false,
        related,
        path: Vec::new(),
        guards: Vec::new(),
        rounds: 0,
    };
    let (m, kind) = b.value(value)?;
    let mut guards = std::mem::take(&mut b.guards);
    let m = match filter {
        Some(f) => {
            let c = b.cond(f)?;
            // the value's tests hold on the rows the filter keeps; its own on every row
            for g in &mut guards {
                *g = format!("({c}) and ({g})");
            }
            guards.append(&mut b.guards);
            format!("if {c} then {m} else null")
        }
        None => m,
    };
    let guards = guards
        .iter()
        .map(|g| format!("if {g} then 1 else null"))
        .collect();
    Some(Bound {
        m,
        kind,
        reads: b.reads,
        guards,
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
    let shown = format!("{x}");
    (shown.len() <= 40).then_some((shown, Kind::Double, false))
}

/// `e` when it is a number constant (`2`, `-0.5`).
fn constant(e: &Expr) -> Option<f64> {
    match e {
        Expr::Number { text, .. } => text.trim().parse().ok(),
        Expr::Unary { op, operand, .. } if op == "-" => constant(operand).map(|x| -x),
        Expr::Unary { op, operand, .. } if op == "+" => constant(operand),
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
        Some(format!("Currency.From(Number.RoundAwayFromZero({q}) / 10000)"))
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
        let over = |b: &str| match constant(divisor) {
            Some(n) if n != 0.0 => format!("({b})"),
            _ => format!("(if ({b}) = 0 then null else ({b}))"),
        };
        match (ka, kb) {
            (Kind::Currency, Kind::Whole | Kind::Double) => {
                // a whole divisor other than 0, or a constant of at least 1, keeps the quotient
                // within the dividend's ten-thousandths
                let small = kb == Kind::Whole || constant(divisor).is_some_and(|x| x.abs() >= 1.0);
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

    fn value(&mut self, e: &Expr) -> Option<(String, Kind)> {
        self.tick()?;
        match e {
            Expr::Number { text, .. } => {
                let (m, kind, whole) = number(text)?;
                (whole || !self.in_cond).then_some((m, kind))
            }
            Expr::Unary { op, operand, .. } if op == "-" => {
                let (m, k) = self.value(operand)?;
                Some((format!("-({m})"), k))
            }
            Expr::Unary { op, operand, .. } if op == "+" => self.value(operand),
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
                        let small = constant(other).is_some_and(|x| x.abs() <= 1.0);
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
            // DAX divides a value by a blank or 0 into an infinity, which no source gives: those
            // rows are counted by the guard
            Expr::Binary { op, lhs, rhs, .. } if op == "/" => {
                if constant(rhs) == Some(0.0) {
                    return None;
                }
                let rounds = self.rounds;
                let (a, ka) = self.value(lhs)?;
                let (b, kb) = self.value(rhs)?;
                if constant(rhs).is_none() {
                    self.guard(format!("(({a}) <> null) and ((({b}) ?? 0) = 0)"));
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
                        let (o, ko) = self.under(zero.clone(), |b| b.value(other))?;
                        Some((
                            format!("if {zero} then ({o}) else ({quotient})"),
                            Kind::either(kind, ko)?,
                        ))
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
                let (a, ka) = self.under(c.clone(), |x| x.value(a))?;
                match b {
                    None => Some((format!("if {c} then ({a}) else null"), ka)),
                    Some(b) => {
                        let (b, kb) = self.under(format!("not ({c})"), |x| x.value(b))?;
                        Some((format!("if {c} then ({a}) else ({b})"), Kind::either(ka, kb)?))
                    }
                }
            }
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("SWITCH") => self.switch(args),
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
    fn switch(&mut self, args: &[Option<Expr>]) -> Option<(String, Kind)> {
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
        let mut kind: Option<Kind> = None;
        let mut join = |k: Kind| -> Option<()> {
            kind = Some(match kind {
                None => k,
                Some(j) => Kind::either(j, k)?,
            });
            Some(())
        };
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
                let (v, k) = self.under(c.clone(), |b| b.value(value))?;
                Some((c, v, k))
            });
            let Some((c, v, k)) = arm else {
                self.path.truncate(depth);
                return None;
            };
            self.path.push(format!("not ({c})"));
            if join(k).is_none() {
                self.path.truncate(depth);
                return None;
            }
            arms.push((c, v));
        }
        let last = match other {
            [other] => self.value(other).map(|(o, k)| (format!("({o})"), Some(k))),
            _ => Some(("null".to_string(), None)),
        };
        self.path.truncate(depth);
        let (mut m, k) = last?;
        if let Some(k) = k {
            join(k)?;
        }
        for (c, v) in arms.into_iter().rev() {
            m = format!("if {c} then ({v}) else {m}");
        }
        Some((m, kind?))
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

    /// One side of a comparison: a whole-number constant as it is, anything else `(x ?? 0)`
    /// (DAX compares a blank as 0).
    fn operand(&mut self, e: &Expr) -> Option<String> {
        if let Some(n) = whole_constant(e) {
            self.tick()?;
            return Some(format!("({n})"));
        }
        let (m, _) = self.value(e)?;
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
        bind(&model, fact, &v, f.as_ref(), &mut rel).map(|b| (b.m, b.kind, b.guards))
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
            // an infinity for 0, branches of a double and a Currency
            ("DIVIDE(Sales[Qty], Sales[Price], Sales[Amount])", None),
            ("Sales[Qty] / 0", None),
            ("Sales[Qty] / -0.0", None),
            ("DIVIDE(Sales[Qty])", None),
            // a Currency with a double, a condition that is not a comparison, text
            ("IF(Sales[Qty] > 0, Sales[Amount], Sales[Price])", None),
            ("IF(Sales[Qty] > 0, Sales[Amount], 0)", None),
            ("SWITCH(Sales[Qty], 1, Sales[Amount], 2, 1)", None),
            ("DIVIDE(Sales[Qty], Sales[Price], Sales[Fee])", None),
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
            (
                "SWITCH(TRUE(), Sales[Qty] > 1, Sales[Amount], Sales[Price])",
                None,
            ),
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
