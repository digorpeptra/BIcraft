//! `model.analyze`'s rules that read the session's data: keys that repeat, relationships that match
//! nothing, and values DAX compares a column with that the column does not hold.
//!
//! The Problems pane runs them after each edit while it is open, so they are bounded: a column of
//! more than [`MAX_ROWS`] rows is not read, nor any once [`BUDGET`] is spent, and the rule then says
//! which it left (`partial`).
//!
//! Role: validate measure relationship

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use bicraft_dax::ModelIndex;
use bicraft_dax::ast::Expr;
use bicraft_locale::calendar;
use bicraft_model::{DataType, SemanticModel};
use bicraft_vertipaq::CellValue;
use serde_json::{Map, json};

use crate::Session;
use crate::edit::{dax_column, dax_measure};
use crate::model_lint::{At, Lint, NO_MATCH, ONE_SIDE, VALUE_NOT_IN_DATA};
use crate::preview::Key;
use crate::relationship_review::cards;
use crate::relationship_set::check_unique;

/// Longest column read.
const MAX_ROWS: usize = 1_000_000;
/// Time spent reading columns.
const BUDGET: Duration = Duration::from_millis(1500);
/// Deepest expression read.
const MAX_DEPTH: usize = 64;
/// Most columns named as not read.
const MAX_NAMED: usize = 5;

/// The columns read so far, and those left.
struct Columns<'s> {
    s: &'s Session,
    until: Instant,
    /// The texts of a column by what a comparison takes of them ([`folded`]); `None`: no data.
    texts: HashMap<(String, String), Option<HashMap<String, String>>>,
    /// The numbers, or the dates, of a column ([`exact`]); `None`: no data.
    numbers: HashMap<(String, String), Option<HashSet<u64>>>,
    unread: Vec<String>,
}

impl Columns<'_> {
    fn read<R>(&mut self, table: &str, column: &str, f: impl FnOnce(&[CellValue]) -> R) -> Option<R> {
        let why = if crate::preview::read_from_source(self.s, table) {
            "DirectQuery: its rows are at its source".to_string()
        } else if Instant::now() > self.until {
            "no time left".to_string()
        } else {
            match crate::preview::check_column(self.s, table, column, MAX_ROWS, f) {
                Ok(r) => return r,
                Err(e) => e,
            }
        };
        self.unread.push(format!("{} ({why})", dax_column(table, column)));
        None
    }

    fn texts(&mut self, table: &str, column: &str) -> Option<&HashMap<String, String>> {
        let key = (table.to_lowercase(), column.to_lowercase());
        if !self.texts.contains_key(&key) {
            let found = self.read(table, column, |values| {
                values
                    .iter()
                    .filter_map(|v| match v {
                        CellValue::Text(t) => Some((folded(t), t.to_string())),
                        _ => None,
                    })
                    .collect::<HashMap<String, String>>()
            });
            self.texts.insert(key.clone(), found.filter(|t| !t.is_empty()));
        }
        self.texts.get(&key)?.as_ref()
    }

    fn numbers(&mut self, table: &str, column: &str) -> Option<&HashSet<u64>> {
        let key = (table.to_lowercase(), column.to_lowercase());
        if !self.numbers.contains_key(&key) {
            let found = self.read(table, column, |values| {
                let number = |v: &CellValue| match v {
                    CellValue::Int(n) => Some(*n as f64),
                    CellValue::Real(x) | CellValue::DateTime(x) => Some(*x),
                    CellValue::Decimal(n) => Some(*n as f64 / 10_000.0),
                    CellValue::Null | CellValue::Text(_) | CellValue::Bool(_) => None,
                };
                values
                    .iter()
                    .filter_map(number)
                    .map(exact)
                    .collect::<HashSet<u64>>()
            });
            self.numbers.insert(key.clone(), found.filter(|n| !n.is_empty()));
        }
        self.numbers.get(&key)?.as_ref()
    }

    /// Says in `out` which columns `rule` did not read.
    fn say(&mut self, rule: &'static str, out: &mut Lint) {
        if self.unread.is_empty() {
            return;
        }
        let more = self.unread.len().saturating_sub(MAX_NAMED);
        self.unread.truncate(MAX_NAMED);
        let mut why = format!("some columns were not read: {}", self.unread.join("; "));
        if more > 0 {
            why.push_str(&format!("; and {more} more"));
        }
        out.partial.push((rule, why));
        self.unread.clear();
    }
}

/// A text as DAX compares it: neither case nor trailing spaces count.
fn folded(t: &str) -> String {
    t.trim_end().to_lowercase()
}

/// A number as equality takes it: both zeros are one.
fn exact(x: f64) -> u64 {
    (x + 0.0).to_bits()
}

/// The number or the date that `e` writes, and the words to say it.
fn constant(e: &Expr, dax: &str) -> Option<(f64, bool, String)> {
    let said = || {
        let s = e.span();
        dax.get(s.start..s.end).map(|t| t.trim().to_string())
    };
    match e {
        Expr::Number { text, .. } => Some((text.parse().ok()?, false, said()?)),
        Expr::Unary { op, operand, .. } if op == "-" => match &**operand {
            Expr::Number { text, .. } => Some((-text.parse::<f64>().ok()?, false, said()?)),
            _ => None,
        },
        Expr::Date { serial, .. } => Some((*serial, true, said()?)),
        Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("DATE") => {
            let part = |i: usize| match args.get(i)?.as_ref()? {
                Expr::Number { text, .. } => text.parse::<i64>().ok(),
                _ => None,
            };
            // (a year of two digits, a month past 12: DATE counts on, which is not done here)
            let y = part(0).filter(|y| *y >= 1900)?;
            Some((
                calendar::serial_of_valid(y, part(1)?, part(2)?)? as f64,
                true,
                said()?,
            ))
        }
        _ => None,
    }
}

pub(crate) fn findings(s: &Session, m: &SemanticModel, out: &mut Lint) {
    let mut columns = Columns {
        s,
        until: Instant::now().checked_add(BUDGET).unwrap_or_else(Instant::now),
        texts: HashMap::new(),
        numbers: HashMap::new(),
        unread: Vec::new(),
    };
    keys(m, &mut columns, out);
    columns.say(ONE_SIDE, out);
    values(m, &mut columns, out);
    columns.say(VALUE_NOT_IN_DATA, out);
}

/// The values of the one side of each relationship, and whether the other side has any of them.
fn keys(m: &SemanticModel, columns: &mut Columns<'_>, out: &mut Lint) {
    let texts = crate::datasrc::member_keys(Some(m));
    for r in &m.relationships {
        let (fc, tc) = cards(r);
        let (from, to) = (
            dax_column(&r.from_table, &r.from_column),
            dax_column(&r.to_table, &r.to_column),
        );
        let at = |message: String| At {
            object_type: "Relationship",
            object: r.name.clone(),
            table: Some(r.from_table.clone()),
            location: Map::from_iter([
                ("relationship".to_string(), json!(r.name)),
                ("from".to_string(), json!(from)),
                ("to".to_string(), json!(to)),
            ]),
            message,
            suggestion: None,
            fix: None,
        };
        let mut sound = true;
        for (card, table, column, label) in [
            (&fc, &r.from_table, &r.from_column, &from),
            (&tc, &r.to_table, &r.to_column, &to),
        ] {
            if card != "one" {
                continue;
            }
            if let Some(Err(why)) = columns.read(table, column, |v| check_unique(v, &texts)) {
                sound = false;
                out.push(
                    ONE_SIDE,
                    at(format!(
                        "{label} is the one side of a relationship, but {why}: a refresh in Power BI fails; \
                         relate a column with one row for each value"
                    )),
                );
            }
        }
        if !sound {
            continue;
        }
        let known: Option<HashSet<_>> = columns.read(&r.to_table, &r.to_column, |v| {
            v.iter().filter_map(|x| Key::related(x, &texts)).collect()
        });
        let Some(known) = known.filter(|k: &HashSet<_>| !k.is_empty()) else {
            continue;
        };
        // (values, one of them found on the other side)
        let seen = columns.read(&r.from_table, &r.from_column, |v| {
            let mut any = false;
            for k in v.iter().filter_map(|x| Key::related(x, &texts)) {
                if known.contains(&k) {
                    return (true, true);
                }
                any = true;
            }
            (any, false)
        });
        if seen == Some((true, false)) {
            out.push(
                NO_MATCH,
                at(format!(
                    "{from} and {to} are related but have no value in common: every row of one goes to the \
                     blank row of the other; the relationship is on the wrong column"
                )),
            );
        }
    }
}

/// What one expression compares a column with.
#[derive(Default)]
struct Compared {
    texts: Vec<String>,
    /// Numbers, or dates (`true`), with the words that write them.
    numbers: Vec<(f64, bool, String)>,
}

/// The texts, numbers and dates DAX compares a column with that the column does not hold. A number or a
/// date is said only when the column holds none of those it is compared with in the expression: a list of
/// years often goes past those loaded. Zero is not: comparing with it is how DAX guards a division.
fn values(m: &SemanticModel, columns: &mut Columns<'_>, out: &mut Lint) {
    let names = ModelIndex::new(m);
    for o in crate::commands::dax_objects(m) {
        if !o.expression.contains(['"', '=', '{']) {
            continue;
        }
        let (Some(e), _) = bicraft_dax::parse_expression(o.expression) else {
            continue;
        };
        // (table, column) as the model spells them: what it is compared with, in order
        let mut compared: BTreeMap<(String, String), Compared> = BTreeMap::new();
        walk(&e, MAX_DEPTH, &mut |left, right| {
            let Some((t, c, ty)) = column_of(&names, left, o.table, o.label) else {
                return;
            };
            if let Expr::Str { value, .. } = right {
                if ty == DataType::String && !value.trim().is_empty() {
                    compared.entry((t, c)).or_default().texts.push(value.clone());
                }
                return;
            }
            let numeric = matches!(ty, DataType::Int64 | DataType::Double | DataType::Decimal);
            // (the greatest or the least of a column compared with a number asks how far it goes)
            let whole = !matches!(left, Expr::Call { name, .. } if ["MAX", "MIN"].iter().any(|f| f.eq_ignore_ascii_case(name)));
            if let Some((x, date, said)) = constant(right, o.expression)
                && whole
                && x != 0.0
                && (if date { ty == DataType::DateTime } else { numeric })
            {
                compared.entry((t, c)).or_default().numbers.push((x, date, said));
            }
        });
        for ((t, c), with) in compared {
            let missing = missing_text(columns, &t, &c, &with.texts)
                .or_else(|| missing_number(columns, &t, &c, &with.numbers));
            let Some((first, hint, near)) = missing else {
                continue;
            };
            let what = if o.label == "measure" {
                dax_measure(o.name)
            } else {
                format!("{} {}", o.label, dax_column(o.table, o.name))
            };
            let message = format!(
                "{what} compares {} with {first}, which is none of its values: nothing is kept{hint}",
                dax_column(&t, &c)
            );
            let mut location = Map::from_iter([("table".to_string(), json!(o.table))]);
            if o.label == "measure" {
                location.insert("measure".into(), json!(o.name));
            }
            out.push(
                VALUE_NOT_IN_DATA,
                At {
                    object_type: "Expression",
                    object: what,
                    table: Some(o.table.to_string()),
                    location,
                    message,
                    suggestion: near,
                    fix: None,
                },
            );
        }
    }
}

/// The first of `texts` that `t[c]` does not hold, as a message says it, what to add to the message and
/// the closest value.
fn missing_text(
    columns: &mut Columns<'_>,
    t: &str,
    c: &str,
    texts: &[String],
) -> Option<(String, String, Option<String>)> {
    if texts.is_empty() {
        return None;
    }
    let there = columns.texts(t, c)?;
    let first = texts.iter().find(|x| !there.contains_key(&folded(x)))?;
    let near = crate::report_lint::near(first, there.values().map(String::as_str)).map(str::to_string);
    let hint = near.as_ref().map(|n| format!("; did you mean \"{n}\"?"));
    Some((format!("\"{first}\""), hint.unwrap_or_default(), near))
}

/// [`missing_text`] for the numbers or the dates compared with `t[c]`, when it holds none of them.
fn missing_number(
    columns: &mut Columns<'_>,
    t: &str,
    c: &str,
    numbers: &[(f64, bool, String)],
) -> Option<(String, String, Option<String>)> {
    let (first, date, said) = numbers.first()?;
    let there = columns.numbers(t, c)?;
    if numbers.iter().any(|(x, ..)| there.contains(&exact(*x))) {
        return None;
    }
    // a day compared with moments of it
    let moments = *date && there.iter().any(|x| f64::from_bits(*x).floor() == *first);
    let hint = match moments {
        true => "; its values on that day have a time: compare from that day to the next",
        false => "",
    };
    Some((said.clone(), hint.to_string(), None))
}

/// The column of the model `e` is, or gives the value of, and its type.
fn column_of(
    names: &ModelIndex<'_>,
    e: &Expr,
    home: &str,
    label: &str,
) -> Option<(String, String, DataType)> {
    let e = match e {
        Expr::Call { name, args, .. }
            if ["SELECTEDVALUE", "MAX", "MIN", "RELATED", "VALUES"]
                .iter()
                .any(|f| f.eq_ignore_ascii_case(name)) =>
        {
            args.first()?.as_ref()?
        }
        e => e,
    };
    let Expr::Column {
        table,
        name,
        variation: None,
        ..
    } = e
    else {
        return None;
    };
    let table = match table {
        Some(t) => t.as_str(),
        // elsewhere `[X]` may be a measure
        None if matches!(label, "calculated column" | "row filter") => home,
        None => return None,
    };
    let (t, c) = names.column(table, name)?;
    Some((t.name.clone(), c.name.clone(), c.data_type))
}

/// `f` on both sides of each equality of `e`, and on the left side of an `IN` with each value of its
/// list, down to `depth`.
fn walk(e: &Expr, depth: usize, f: &mut dyn FnMut(&Expr, &Expr)) {
    let Some(left) = depth.checked_sub(1) else {
        return;
    };
    match e {
        Expr::Call { args, .. } => args.iter().flatten().for_each(|x| walk(x, left, f)),
        Expr::Unary { operand, .. } => walk(operand, left, f),
        Expr::Binary { op, lhs, rhs, .. } => {
            match (op.as_str(), &**rhs) {
                ("=" | "==", _) => {
                    f(lhs, rhs);
                    f(rhs, lhs);
                }
                ("IN", Expr::TableCtor { rows, .. }) => rows.iter().for_each(|x| f(lhs, x)),
                _ => {}
            }
            walk(lhs, left, f);
            walk(rhs, left, f);
        }
        Expr::Chain { operands: items, .. }
        | Expr::TableCtor { rows: items, .. }
        | Expr::Tuple { items, .. } => items.iter().for_each(|x| walk(x, left, f)),
        Expr::Var { bindings, body, .. } => {
            bindings.iter().for_each(|b| walk(&b.value, left, f));
            walk(body, left, f);
        }
        Expr::Number { .. }
        | Expr::Str { .. }
        | Expr::Date { .. }
        | Expr::Bool { .. }
        | Expr::Name { .. }
        | Expr::Column { .. } => {}
    }
}
