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

pub(crate) fn findings(s: &Session, m: &SemanticModel, out: &mut Lint) {
    let mut columns = Columns {
        s,
        until: Instant::now().checked_add(BUDGET).unwrap_or_else(Instant::now),
        texts: HashMap::new(),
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

/// The texts DAX compares a column with that the column does not hold.
fn values(m: &SemanticModel, columns: &mut Columns<'_>, out: &mut Lint) {
    let names = ModelIndex::new(m);
    for o in crate::commands::dax_objects(m) {
        if !o.expression.contains('"') {
            continue;
        }
        let (Some(e), _) = bicraft_dax::parse_expression(o.expression) else {
            continue;
        };
        // (table, column) as the model spells them: the texts compared with, in order
        let mut compared: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
        walk(&e, MAX_DEPTH, &mut |left, right| {
            let Some((t, c)) = column_of(&names, left, o.table, o.label) else {
                return;
            };
            let Expr::Str { value, .. } = right else { return };
            if !value.trim().is_empty() {
                compared.entry((t, c)).or_default().push(value.clone());
            }
        });
        for ((t, c), texts) in compared {
            let Some(there) = columns.texts(&t, &c) else {
                continue;
            };
            let missing: Vec<&String> = texts.iter().filter(|x| !there.contains_key(&folded(x))).collect();
            let Some(first) = missing.first() else { continue };
            let near = crate::report_lint::near(first, there.values().map(String::as_str));
            let what = if o.label == "measure" {
                dax_measure(o.name)
            } else {
                format!("{} {}", o.label, dax_column(o.table, o.name))
            };
            let mut message = format!(
                "{what} compares {} with \"{first}\", which is none of its values: nothing is kept",
                dax_column(&t, &c)
            );
            if let Some(n) = near {
                message.push_str(&format!("; did you mean \"{n}\"?"));
            }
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
                    suggestion: near.map(str::to_string),
                    fix: None,
                },
            );
        }
    }
}

/// The text column of the model `e` is, or gives the value of.
fn column_of(names: &ModelIndex<'_>, e: &Expr, home: &str, label: &str) -> Option<(String, String)> {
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
    (c.data_type == DataType::String).then(|| (t.name.clone(), c.name.clone()))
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
