//! Why a measure is slow and what to write instead: the forms of DAX that go through a table row by
//! row where a column or an aggregation would do, each with the text found and the text to put in its
//! place (`perf.measures`, and the events of the Performance analyzer, `perf.rs`).
//!
//! Only what gives the same figure is written for the reader; where it may not, the advice says so. A measure asked for each row of a
//! table has no single right rewriting, so the advice names what to choose. The forms come from Microsoft
//! Learn's DAX guidance ("Avoid using FILTER as a filter argument") and its reference of the functions:
//!
//! | `kind` | Found | Instead |
//! |---|---|---|
//! | `table_filtered` | `CALCULATE(x, FILTER(T, T[c] > 1))` | `KEEPFILTERS(T[c] > 1)` |
//! | `rows_filtered` | `SUMX(FILTER(T, T[c] > 1), T[a])`, `COUNTROWS(FILTER(T, …))` | `CALCULATE(SUM(T[a]), KEEPFILTERS(T[c] > 1))` |
//! | `column_iterated` | `SUMX(T, T[a])` | `SUM(T[a])` |
//! | `measure_by_row` | `SUMX(T, [M])`, T on the many side | the values the measure depends on |
//!
//! Role: describe dax-expression measure

use bicraft_dax::Span;
use bicraft_dax::ast::Expr;
use bicraft_model::NameCase;
use bicraft_model::SemanticModel;
use bicraft_report::{FieldRef, Visual};
use serde_json::{Value, json};

use crate::edit::{dax_column, dax_measure, dax_table};

/// Deepest expression read; deeper ones are left out.
const MAX_DEPTH: usize = 64;
/// Most pieces of advice for one measure.
const MAX_ADVICE: usize = 5;
/// Measures read to advise on one: itself and those it asks for.
const MAX_MEASURES: usize = 50;
/// Longest text quoted, in characters.
const MAX_QUOTED: usize = 300;

/// The aggregations of one column and the iterators that do the same work row by row.
const AGGREGATES: &[(&str, &str)] = &[
    ("SUMX", "SUM"),
    ("AVERAGEX", "AVERAGE"),
    ("MINX", "MIN"),
    ("MAXX", "MAX"),
];

/// Functions that evaluate their other arguments for each row of their first one.
const ITERATORS: &[&str] = &[
    "ADDCOLUMNS",
    "AVERAGEX",
    "CONCATENATEX",
    "COUNTAX",
    "COUNTX",
    "FILTER",
    "MAXX",
    "MEDIANX",
    "MINX",
    "PRODUCTX",
    "RANKX",
    "SELECTCOLUMNS",
    "STDEVX.P",
    "STDEVX.S",
    "SUMX",
    "TOPN",
    "VARX.P",
    "VARX.S",
];

/// Functions of plain values that a condition on columns may hold as a filter of `CALCULATE`.
const SCALARS: &[&str] = &[
    "ABS", "AND", "BLANK", "DATE", "DAY", "FALSE", "INT", "ISBLANK", "LEFT", "LEN", "LOWER", "MONTH", "NOT",
    "NOW", "OR", "RIGHT", "ROUND", "TODAY", "TRUE", "UPPER", "WEEKDAY", "YEAR",
];

/// One thing to change in a measure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Advice {
    /// The measure whose formula holds it.
    pub measure: String,
    pub kind: &'static str,
    /// The text of the formula.
    pub found: String,
    /// What to write in its place, when one text does.
    pub instead: Option<String>,
    pub message: String,
}

impl Advice {
    pub(crate) fn to_json(&self) -> Value {
        let mut v = json!({
            "measure": self.measure,
            "kind": self.kind,
            "found": self.found,
            "message": self.message,
        });
        if let (Some(t), Some(o)) = (&self.instead, v.as_object_mut()) {
            o.insert("instead".into(), json!(t));
        }
        v
    }
}

/// What the formula of one measure is read with.
struct Reader<'a> {
    m: &'a SemanticModel,
    measure: &'a str,
    dax: &'a str,
    /// The names of the variables of the formula, which hide the tables of the same name.
    vars: Vec<String>,
    out: Vec<Advice>,
}

/// The advice for the measures that visual `v` shows, as JSON, each thing once.
pub(crate) fn of_visual(m: Option<&SemanticModel>, v: &Visual) -> Vec<Value> {
    let Some(m) = m else { return Vec::new() };
    let mut out: Vec<Advice> = Vec::new();
    for b in &v.fields {
        if let FieldRef::Measure { measure, .. } = &b.field {
            for a in of(m, measure) {
                if out.len() < MAX_ADVICE && !out.contains(&a) {
                    out.push(a);
                }
            }
        }
    }
    out.iter().map(Advice::to_json).collect()
}

/// The advice for `measure` and the measures it asks for, each thing once.
pub(crate) fn of(m: &SemanticModel, measure: &str) -> Vec<Advice> {
    let mut asked: Vec<&str> = vec![measure];
    let mut out: Vec<Advice> = Vec::new();
    let mut i = 0usize;
    while let Some(name) = asked.get(i).copied() {
        i = i.saturating_add(1);
        let Some((_, x)) = m.measure(name) else { continue };
        let (Some(e), _) = bicraft_dax::parse_expression(&x.expression) else {
            continue;
        };
        let mut r = Reader {
            m,
            measure: &x.name,
            dax: &x.expression,
            vars: Vec::new(),
            out: Vec::new(),
        };
        names_of_vars(&e, MAX_DEPTH, &mut r.vars);
        r.read(&e, MAX_DEPTH, false);
        out.append(&mut r.out);
        if out.len() >= MAX_ADVICE {
            break;
        }
        each(&e, MAX_DEPTH, &mut |x| {
            if let Expr::Column { name, .. } = x
                && let Some((_, next)) = m.measure(name)
                && asked.len() < MAX_MEASURES
                && !asked.iter().any(|a| a.eq_ignore_ascii_case(&next.name))
            {
                asked.push(&next.name);
            }
        });
    }
    out.truncate(MAX_ADVICE);
    out
}

/// The expressions directly inside `e`.
fn inside(e: &Expr) -> Vec<&Expr> {
    match e {
        Expr::Call { args, .. } => args.iter().flatten().collect(),
        Expr::Unary { operand, .. } => vec![operand],
        Expr::Binary { lhs, rhs, .. } => vec![lhs, rhs],
        Expr::Chain { operands: items, .. }
        | Expr::TableCtor { rows: items, .. }
        | Expr::Tuple { items, .. } => items.iter().collect(),
        Expr::Var { bindings, body, .. } => bindings
            .iter()
            .map(|b| &b.value)
            .chain(std::iter::once(&**body))
            .collect(),
        Expr::Number { .. }
        | Expr::Str { .. }
        | Expr::Date { .. }
        | Expr::Bool { .. }
        | Expr::Name { .. }
        | Expr::Column { .. } => Vec::new(),
    }
}

/// `f` on `e` and what it holds, down to `depth`.
fn each<'e>(e: &'e Expr, depth: usize, f: &mut dyn FnMut(&'e Expr)) {
    let Some(left) = depth.checked_sub(1) else {
        return;
    };
    f(e);
    for x in inside(e) {
        each(x, left, f);
    }
}

fn names_of_vars(e: &Expr, depth: usize, out: &mut Vec<String>) {
    each(e, depth, &mut |x| {
        if let Expr::Var { bindings, .. } = x {
            out.extend(bindings.iter().map(|b| b.name.clone()));
        }
    });
}

/// The name and the arguments of a call that leaves none out.
fn call(e: &Expr) -> Option<(&str, Vec<&Expr>)> {
    match e {
        Expr::Call { name, args, .. } => {
            let given: Vec<&Expr> = args.iter().flatten().collect();
            (given.len() == args.len()).then_some((name.as_str(), given))
        }
        _ => None,
    }
}

fn is(name: &str, one_of: &[&str]) -> bool {
    one_of.iter().any(|n| n.eq_ignore_ascii_case(name))
}

impl<'a> Reader<'a> {
    fn text(&self, s: Span) -> Option<&'a str> {
        self.dax.get(s.start..s.end).map(str::trim)
    }

    /// The model's table that `e` names whole.
    fn table(&self, e: &Expr) -> Option<&'a str> {
        match e {
            Expr::Name { name, .. } if !self.vars.iter().any(|v| v.eq_ignore_ascii_case(name)) => {
                self.m.table(name).map(|t| t.name.as_str())
            }
            _ => None,
        }
    }

    /// The column of `table` that `e` is.
    fn column(&self, e: &Expr, table: &str) -> Option<&'a str> {
        match e {
            Expr::Column {
                table: Some(t),
                name,
                variation: None,
                ..
            } if t.eq_ignore_ascii_case(table) => {
                let t = self.m.table(table)?;
                let c = t.columns.iter().find(|c| c.name.same_name(name))?;
                Some(&c.name)
            }
            _ => None,
        }
    }

    /// Whether `e` reads only columns of `table`, constants and plain functions, a column at least:
    /// what it gives does not depend on the filters, so it may move into or out of them.
    fn plain(&self, e: &Expr, table: &str) -> bool {
        let (mut ok, mut columns) = (true, false);
        let mut left = 0usize;
        each(e, MAX_DEPTH, &mut |x| {
            left = left.saturating_add(1);
            match x {
                Expr::Column { .. } => match self.column(x, table) {
                    Some(_) => columns = true,
                    None => ok = false,
                },
                Expr::Call { name, .. } => ok &= is(name, SCALARS),
                // a variable may hold what was computed with the row; a table is no value
                Expr::Name { .. } | Expr::Var { .. } => ok = false,
                _ => {}
            }
        });
        ok && columns && !deeper(e, MAX_DEPTH)
    }

    /// `FILTER(T, condition on T's columns)`: the table and the condition's text.
    fn filtered(&self, e: &Expr) -> Option<(&'a str, &'a str)> {
        let (name, args) = call(e)?;
        let [t, cond] = args.as_slice() else { return None };
        if !name.eq_ignore_ascii_case("FILTER") {
            return None;
        }
        let t = self.table(t)?;
        self.plain(cond, t).then_some(())?;
        // the rows that match none of a table's are counted under its blank member: FILTER does not go through
        // it, and a condition true for a blank would keep it
        let one_side = self.m.relationships.iter().any(|r| {
            let many = |c: &Option<String>| c.as_deref().is_some_and(|c| c.eq_ignore_ascii_case("many"));
            let one = |c: &Option<String>| c.as_deref().is_some_and(|c| c.eq_ignore_ascii_case("one"));
            (r.to_table.eq_ignore_ascii_case(t) && !many(&r.to_cardinality))
                || (r.from_table.eq_ignore_ascii_case(t) && one(&r.from_cardinality))
        });
        (!one_side || never_for_a_blank(cond, MAX_DEPTH)).then_some(())?;
        Some((t, self.text(cond.span())?))
    }

    /// Whether `args`, those of CALCULATE, give the same figure with a condition on columns of `t` as with its
    /// rows. The rows also filter the tables on the one side of `t`'s relationships, as they stand in the
    /// filters around: nothing may read those, lift a filter, or put another in its place.
    fn same_for(&self, t: &str, args: &[&Expr]) -> bool {
        let mut beside: Vec<&str> = vec![t];
        let mut i = 0usize;
        while let Some(of) = beside.get(i).copied() {
            i = i.saturating_add(1);
            for r in &self.m.relationships {
                let ends = [(&r.from_table, &r.to_table), (&r.to_table, &r.from_table)];
                let crosses =
                    |c: &Option<String>| c.as_deref().is_some_and(|c| !c.eq_ignore_ascii_case("many"));
                let back = crosses(&r.from_cardinality);
                for (from, to) in ends.into_iter().take(if back { 2 } else { 1 }) {
                    if from.eq_ignore_ascii_case(of) && !beside.iter().any(|b| b.eq_ignore_ascii_case(to)) {
                        beside.push(to);
                    }
                }
            }
        }
        let related = beside.get(1..).unwrap_or_default();
        let Some((value, filters)) = args.split_first() else {
            return false;
        };
        let keeps = |f: &&Expr| {
            self.filtered(f).is_some()
                || call(f).is_some_and(|(n, a)| {
                    n.eq_ignore_ascii_case("KEEPFILTERS")
                        && a.iter().all(|a| !self.reads(a, related, MAX_MEASURES))
                })
        };
        filters.iter().all(keeps) && !self.reads(value, related, MAX_MEASURES)
    }

    /// Whether `e` reads one of `tables`, itself or through the measures it asks for, or changes the filters in
    /// a way that is not followed here.
    fn reads(&self, e: &Expr, tables: &[&str], left: usize) -> bool {
        let Some(left) = left.checked_sub(1) else {
            return true;
        };
        let of = |t: &str| tables.iter().any(|x| x.eq_ignore_ascii_case(t));
        let mut found = deeper(e, MAX_DEPTH);
        each(e, MAX_DEPTH, &mut |x| match x {
            _ if found => {}
            Expr::Name { name, .. } => found = of(name),
            Expr::Column { table, name, .. } => {
                found = match (table, self.m.measure(name)) {
                    (Some(t), _) if of(t) => true,
                    (_, Some((_, x))) => match bicraft_dax::parse_expression(&x.expression) {
                        (Some(e), _) => self.reads(&e, tables, left),
                        (None, _) => true,
                    },
                    _ => false,
                };
            }
            Expr::Call { name, .. } => {
                found = name.to_ascii_uppercase().starts_with("ALL")
                    || is(
                        name,
                        &[
                            "REMOVEFILTERS",
                            "USERELATIONSHIP",
                            "CROSSFILTER",
                            "TREATAS",
                            "RELATED",
                            "CALCULATE",
                            "CALCULATETABLE",
                        ],
                    );
            }
            _ => {}
        });
        found
    }

    fn add(&mut self, kind: &'static str, at: Span, instead: Option<String>, message: String) {
        let Some(found) = self.text(at) else { return };
        let found = match found.char_indices().nth(MAX_QUOTED) {
            Some((i, _)) => format!("{}…", found.get(..i).unwrap_or_default()),
            None => found.to_string(),
        };
        let a = Advice {
            measure: self.measure.to_string(),
            kind,
            found,
            instead,
            message,
        };
        if self.out.len() < MAX_ADVICE && !self.out.contains(&a) {
            self.out.push(a);
        }
    }

    /// Reads `e`; `by_row` when it is evaluated for each row of a table.
    fn read(&mut self, e: &Expr, depth: usize, by_row: bool) {
        let Some(left) = depth.checked_sub(1) else {
            return;
        };
        let Some((name, args)) = call(e) else {
            for x in inside(e) {
                self.read(x, left, by_row);
            }
            return;
        };
        if is(name, &["CALCULATE", "CALCULATETABLE"]) {
            for (i, x) in args.iter().enumerate() {
                match self.filtered(x).filter(|_| i > 0) {
                    Some((t, cond)) => {
                        let same = self.same_for(t, &args);
                        let name = name.to_ascii_uppercase();
                        let message = if same {
                            format!(
                                "FILTER reads the whole table {t} row by row and filters by all its columns: a \
                                 condition given to {name} reads only the columns it names"
                            )
                        } else {
                            format!(
                                "FILTER reads the whole table {t} row by row and filters by all its columns: a \
                                 condition given to {name} reads only the columns it names; here the figure can \
                                 change, as the whole table also keeps the filters of the tables it is related \
                                 to: try it and compare"
                            )
                        };
                        let instead = same.then(|| format!("KEEPFILTERS({cond})"));
                        self.add("table_filtered", x.span(), instead, message);
                    }
                    // the filters are made in the outer context, the value without its rows
                    None => self.read(x, left, by_row && i > 0),
                }
            }
            return;
        }
        // moved into CALCULATE, the rows around would become filters: only outside an iteration
        if !by_row && self.rows_filtered(name, &args, e.span()) {
            return;
        }
        if self.column_iterated(name, &args, e.span()) {
            return;
        }
        if is(name, ITERATORS) {
            // (the number of rows comes first in TOPN)
            let over = usize::from(name.eq_ignore_ascii_case("TOPN"));
            self.measure_by_row(&args, over, e.span());
            for (i, x) in args.iter().enumerate() {
                self.read(x, left, by_row || i > over);
            }
            return;
        }
        for x in args {
            self.read(x, left, by_row);
        }
    }

    /// `SUMX(FILTER(T, …), …)` and `COUNTROWS(FILTER(T, …))`.
    fn rows_filtered(&mut self, name: &str, args: &[&Expr], at: Span) -> bool {
        let Some((t, cond)) = args.first().and_then(|f| self.filtered(f)) else {
            return false;
        };
        let quoted = dax_table(t);
        let value = match args {
            [_] if name.eq_ignore_ascii_case("COUNTROWS") => format!("COUNTROWS({quoted})"),
            [_, x] if is(name, &["SUMX", "AVERAGEX", "MINX", "MAXX"]) && self.plain(x, t) => {
                match (self.column(x, t), aggregate(name)) {
                    (Some(c), Some(a)) => format!("{a}({})", dax_column(t, c)),
                    _ => {
                        let Some(x) = self.text(x.span()) else {
                            return false;
                        };
                        format!("{}({quoted}, {x})", name.to_ascii_uppercase())
                    }
                }
            }
            _ => return false,
        };
        self.add(
            "rows_filtered",
            at,
            Some(format!("CALCULATE({value}, KEEPFILTERS({cond}))")),
            format!(
                "FILTER makes a copy of the rows of {t} that {} then goes through: a condition given to CALCULATE \
                 reads only the columns it names",
                name.to_ascii_uppercase()
            ),
        );
        true
    }

    /// `SUMX(T, T[c])`.
    fn column_iterated(&mut self, name: &str, args: &[&Expr], at: Span) -> bool {
        let [over, x] = args else { return false };
        let (Some(a), Some(t)) = (aggregate(name), self.table(over)) else {
            return false;
        };
        let Some(c) = self.column(x, t) else { return false };
        let instead = format!("{a}({})", dax_column(t, c));
        let message = format!(
            "{} goes through {t} row by row for one column: {a} reads the column alone",
            name.to_ascii_uppercase()
        );
        self.add("column_iterated", at, Some(instead), message);
        true
    }

    /// A measure, or CALCULATE, asked for each row of a table on the many side of a relationship.
    fn measure_by_row(&mut self, args: &[&Expr], over: usize, at: Span) {
        let Some(t) = args
            .get(over)
            .and_then(|x| self.table(x).or_else(|| self.filtered(x).map(|f| f.0)))
        else {
            return;
        };
        let many = self.m.relationships.iter().any(|r| {
            let one = r.from_cardinality.as_deref();
            r.from_table.eq_ignore_ascii_case(t) && !one.is_some_and(|c| c.eq_ignore_ascii_case("one"))
        });
        if !many {
            return;
        }
        let mut asked: Option<String> = None;
        for x in args.iter().skip(over.saturating_add(1)) {
            each(x, MAX_DEPTH, &mut |x| {
                let found = match x {
                    Expr::Column { name, .. } => self.m.measure(name).map(|(_, m)| dax_measure(&m.name)),
                    Expr::Call { name, .. } if name.eq_ignore_ascii_case("CALCULATE") => {
                        Some("CALCULATE".into())
                    }
                    _ => None,
                };
                if asked.is_none() {
                    asked = found;
                }
            });
        }
        if let Some(asked) = asked {
            self.add(
                "measure_by_row",
                at,
                None,
                format!(
                    "{asked} is computed again for each row of {t}, with all its columns as filters: go through \
                     the values it depends on instead, as VALUES of a column or SUMMARIZE of a few"
                ),
            );
        }
    }
}

/// Whether a condition is false when its columns are blank, as its form tells: a column equal to a value that is
/// not blank's (a text with a letter, a number but zero, a date) or over a positive number, such conditions joined.
fn never_for_a_blank(e: &Expr, depth: usize) -> bool {
    let Some(left) = depth.checked_sub(1) else {
        return false;
    };
    let value = |x: &Expr| match x {
        Expr::Str { value, .. } => !value.is_empty(),
        Expr::Number { text, .. } => text.parse::<f64>().is_ok_and(|n| n > 0.0),
        Expr::Date { serial, .. } => *serial > 0.0,
        _ => false,
    };
    match e {
        Expr::Binary { op, lhs, rhs, .. } => match op.as_str() {
            "&&" => never_for_a_blank(lhs, left) || never_for_a_blank(rhs, left),
            "||" => never_for_a_blank(lhs, left) && never_for_a_blank(rhs, left),
            "=" | "==" | ">" | ">=" => matches!(**lhs, Expr::Column { .. }) && value(rhs),
            "IN" => match &**rhs {
                Expr::TableCtor { rows, .. } => {
                    matches!(**lhs, Expr::Column { .. }) && rows.iter().all(value)
                }
                _ => false,
            },
            _ => false,
        },
        _ => false,
    }
}

fn aggregate(iterator: &str) -> Option<&'static str> {
    AGGREGATES
        .iter()
        .find(|(i, _)| i.eq_ignore_ascii_case(iterator))
        .map(|(_, a)| *a)
}

/// Whether `e` goes deeper than `depth`, where nothing of it is read.
fn deeper(e: &Expr, depth: usize) -> bool {
    match depth.checked_sub(1) {
        None => true,
        Some(left) => inside(e).into_iter().any(|x| deeper(x, left)),
    }
}

#[cfg(test)]
#[path = "measure_advice_tests.rs"]
mod tests;
