//! The plan by blocks under hostile questions, on models as hostile (docs/fuzzing.md, "Hostile questions"): each is an
//! answer or an error in words, within its limit. A panic is a fault whichever thread it is on and whoever caught it: a hook
//! writes them all down, since a loop whose task panicked may only say that it gave nothing.
//!
//! `BICRAFT_HOSTILE_CASES` and `BICRAFT_HOSTILE_SEED` ask more or others; `BICRAFT_HOSTILE_ONLY` one family;
//! `BICRAFT_HOSTILE_SAID=1` counts the errors by their words; `BICRAFT_HOSTILE_QUERY` is the one question asked, of the model of the
//! deep and wide ones; `BICRAFT_HOSTILE_TRACE` is a file that holds the question being asked, for one that ends the program; `BICRAFT_HOSTILE_LIMIT` is a limit of memory, in bytes.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant};

use bicraft_dax::ast::{Define, Expr};
use bicraft_env::seams::{self, Draw as Cuts};
use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::super::catalog_tests::{calls, session as catalogue};
use super::super::same_tests::{
    Data, Draw, each_column, inject, of_rows, query, random, session, several, var, wider,
};
use super::super::stack::parts_of;
use super::super::storage_fuzz::Rng;
use super::loose_tests::LOOSE;
use super::refused_tests::REFUSED;
use super::seams_tests::OTHERS;
use super::tests::{EVERY, Family};
use super::{LAST, ON};
use crate::Session;

/// How long a question may take, and how much later than that it may end on a busy machine, not optimised.
const LIMIT_MS: u64 = 2_000;
const LATE: Duration = Duration::from_millis(LIMIT_MS + 3_000);

/// The panics since the hook was put, but for those of the tests themselves.
static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Writes down every panic of the process from now on.
pub(super) fn watch() {
    static PUT: Once = Once::new();
    PUT.call_once(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let place = info.location().map(ToString::to_string).unwrap_or_default();
            let what = info.payload();
            let text = what.downcast_ref::<&str>().map(|t| (*t).to_string());
            let text = text.or_else(|| what.downcast_ref::<String>().cloned());
            let text = text.unwrap_or_default();
            // (other tests of the process panic on purpose)
            if !place.contains("tests.rs") && !text.contains("on purpose") {
                let mut all = SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                all.push(format!("{place}: {text}"));
            }
            before(info);
        }));
    });
}

/// The panics met since the last time.
pub(super) fn met() -> Vec<String> {
    std::mem::take(&mut *SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

/// `q` asked of the plan, with a limit of time.
pub(super) fn ask(s: &mut Session, q: &str) -> Result<Value, String> {
    ON.with(|o| o.set(true));
    super::super::limits::LOW.with(|l| l.set(true));
    LAST.with(|l| *l.borrow_mut() = None);
    if let Some(to) = std::env::var_os("BICRAFT_HOSTILE_TRACE") {
        std::fs::write(to, q).unwrap();
    }
    let p = json!({"query": q, "max_rows": 2_000, "timeout_ms": LIMIT_MS});
    let a = s.execute("dax.evaluate", &p);
    super::super::limits::LOW.with(|l| l.set(false));
    ON.with(|o| o.set(false));
    a
}

// ---------------------------------------------------------------------------------------------
// models
// ---------------------------------------------------------------------------------------------

/// The ways the data of a model are spoiled.
const SPOILED: &[&str] = &[
    "as drawn",
    "no rows",
    "one row",
    "all blank",
    "keys twice",
    "extreme",
    "many",
    "odd texts",
    "each its way",
];

fn extreme(r: &mut Rng, ty: &str) -> CellValue {
    match ty {
        "int64" => CellValue::Int(*r.pick(&[i64::MIN, i64::MAX, i64::MIN + 1, -1, 0, 1, 1 << 53])),
        "decimal" => CellValue::Decimal(*r.pick(&[i64::MIN, i64::MAX, i64::MIN + 1, -1, 0, 10_000])),
        "double" => CellValue::Real(*r.pick(&[
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
            f64::MAX,
            f64::MIN,
            f64::MIN_POSITIVE,
            5e-324,
            -0.0,
            0.0,
            1.0,
        ])),
        "dateTime" => CellValue::DateTime(*r.pick(&[
            -657_434.0,
            2_958_465.999_99,
            0.0,
            -0.5,
            1e18,
            -1e18,
            60.0,
            44_200.0,
            44_201.0,
        ])),
        "boolean" => CellValue::Bool(r.chance(50)),
        _ => CellValue::Text((*r.pick(ODD_TEXTS)).to_string()),
    }
}

const ODD_TEXTS: &[&str] = &[
    "",
    " ",
    "\0",
    "\u{202e}abc",
    "'",
    "\"",
    "[",
    "]]",
    "\r\n",
    "🦀",
    "e\u{301}",
    "İ",
    "ß",
    "ﬃ",
    "1e999",
    "-0",
    "NaN",
    "9223372036854775808",
    "\u{feff}",
    "%s{0}",
    "2021-02-30",
    "=1+1",
    "~*?",
];

/// The model of `r`, spoiled in one of the ways of [`SPOILED`].
pub(super) fn hostile(r: &mut Rng) -> (&'static str, Data) {
    let how = *r.pick::<&str>(SPOILED);
    let mut d = match how {
        "many" => of_rows(r, 10_000),
        _ => match r.below(3) {
            0 => random(r),
            1 => wider(r),
            _ => {
                let held = r.chance(30);
                several(r, held)
            }
        },
    };
    let mut only = r.below(1 << 30);
    each_column(&mut d, |table, name, ty, values| {
        only = only.wrapping_mul(31).wrapping_add(table.len() as u64);
        let how = match how {
            "each its way" => *r.pick(&["as drawn", "all blank", "extreme", "odd texts"]),
            how => how,
        };
        let facts = matches!(table, "Sales" | "Stock");
        match how {
            "no rows" if facts || only.is_multiple_of(2) => values.clear(),
            "one row" => values.truncate(1),
            "all blank" => values.fill(CellValue::Null),
            "keys twice" if !facts => values.extend(values.clone()),
            "extreme" => {
                for v in values.iter_mut() {
                    if r.chance(40) {
                        *v = extreme(r, ty);
                    }
                }
            }
            "odd texts" if ty == "string" => {
                for v in values.iter_mut() {
                    *v = extreme(r, ty);
                }
            }
            // (a member of its own for each row)
            "many" if table == "Sales" && matches!(name, "Tag" | "Qty") => {
                for (i, v) in values.iter_mut().enumerate() {
                    *v = match name {
                        "Tag" => CellValue::Text(format!("m{i}")),
                        _ => CellValue::Int(i as i64 * 7 - 9_000),
                    };
                }
            }
            _ => {}
        }
    });
    (how, d)
}

/// What a model may be given on top: cycles between measures, items that read themselves, relationships in rings.
fn trap(s: &mut Session, r: &mut Rng) {
    let measure = |name: &str, dax: &str| {
        (
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": dax}),
        )
    };
    let mut steps = vec![
        measure("Ring A", "1"),
        measure("Ring B", "CALCULATE([Ring A], ALL(Prod))"),
        (
            "measure.set",
            json!({"name": "Ring A", "expression": "[Ring B] + 1", "force": true}),
        ),
        measure("Self", "IF(TRUE(), 1, [Self])"),
        measure("Broken", "SUM(Sales[Gone"),
        measure("Table", "Sales"),
        measure(" ", "1"),
        measure("a]b", "SUM(Sales[Qty]) & \"\""),
        measure("Failing", "ERROR(\"told\")"),
        ("calculation_group.add", json!({"name": "Turn"})),
        (
            "calculation_item.add",
            json!({"group": "Turn", "name": "Again", "expression":
                   "CALCULATE(SELECTEDMEASURE(), Turn[Name] = \"Again\")"}),
        ),
        (
            "calculation_item.add",
            json!({"group": "Turn", "name": "Ring", "expression": "[Ring A]",
                   "format_string_expression": "FORMAT([Ring B], SELECTEDMEASUREFORMATSTRING())"}),
        ),
        (
            "measure.set",
            json!({"name": "Units", "format_string_expression": "REPT(\"0\", [Units])"}),
        ),
    ];
    for (from, to) in [
        ("Cat[Rank]", "Info[Grade]"),
        ("Plans[Month]", "Cat[Rank]"),
        ("Team[Size]", "Prod[Id]"),
    ] {
        let both = r.pick(&["both", "single"]);
        steps.push((
            "relationship.add",
            json!({"from": from, "to": to, "from_cardinality": "many", "to_cardinality": r.pick(&["many", "one"]),
                   "cross_filter": both, "active": r.chance(60)}),
        ));
    }
    for (id, p) in steps {
        // (what the model does not take is not there: that is an answer too)
        let _ = s.execute(id, &p);
    }
}

// ---------------------------------------------------------------------------------------------
// questions
// ---------------------------------------------------------------------------------------------

/// What an expression gives, as far as its place in the text tells.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Kind {
    Table,
    Column,
    Constant,
    Scalar,
    /// A column that must be one: what a table is grouped by.
    Group,
}

fn kind(e: &Expr) -> Kind {
    match e {
        Expr::Call { name, .. } => match bicraft_dax::signature(&name.to_uppercase()) {
            Some(f) if format!("{:?}", f.returns).contains("Table") => Kind::Table,
            _ => Kind::Scalar,
        },
        Expr::Name { .. } | Expr::TableCtor { .. } => Kind::Table,
        Expr::Column { table: Some(_), .. } => Kind::Column,
        Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => Kind::Constant,
        _ => Kind::Scalar,
    }
}

/// Every expression of `e`, with its place in the text.
fn walk(e: &Expr, out: &mut Vec<(Kind, usize, usize)>) {
    out.push((kind(e), e.span().start, e.span().end));
    let mut below: Vec<&Expr> = Vec::new();
    match e {
        Expr::Call { name, args, .. } => {
            let grouped = matches!(name.as_str(), "SUMMARIZECOLUMNS" | "SUMMARIZE" | "GROUPBY");
            let names = grouped
                || matches!(
                    name.as_str(),
                    "ROW" | "ADDCOLUMNS" | "SELECTCOLUMNS" | "SUBSTITUTEWITHINDEX"
                );
            for a in args.iter().flatten() {
                match a {
                    // (the names of new columns stay: any other text there only makes the question invalid)
                    Expr::Str { .. } if names => {}
                    Expr::Column { .. } if grouped => out.push((Kind::Group, a.span().start, a.span().end)),
                    _ => below.push(a),
                }
            }
        }
        Expr::Unary { operand, .. } => below.push(operand),
        Expr::Binary { lhs, rhs, .. } => below.extend([&**lhs, &**rhs]),
        Expr::Chain { operands, .. } => below.extend(operands),
        Expr::Var { bindings, body, .. } => {
            below.extend(bindings.iter().map(|b| &b.value));
            below.push(body);
        }
        Expr::TableCtor { rows, .. } => below.extend(rows),
        Expr::Tuple { items, .. } => below.extend(items),
        _ => {}
    }
    below.into_iter().for_each(|b| walk(b, out));
}

/// Every expression of the query `q`; none where it cannot be read.
pub(super) fn parts(q: &str) -> Vec<(Kind, usize, usize)> {
    let mut out = Vec::new();
    let (Some(query), _) = bicraft_dax::parse_query(q) else {
        return out;
    };
    for d in &query.defines {
        match d {
            Define::Measure { expr, .. }
            | Define::Column { expr, .. }
            | Define::Var { expr, .. }
            | Define::Table { expr, .. } => walk(expr, &mut out),
            Define::Function { body, .. } => walk(body, &mut out),
        }
    }
    for s in &query.statements {
        walk(&s.expr, &mut out);
        s.order_by.iter().for_each(|k| walk(&k.expr, &mut out));
    }
    out.retain(|(_, a, b)| q.get(*a..*b).is_some());
    out
}

/// Constants a formula seldom gets.
const CONSTANTS: &[&str] = &[
    "0",
    "-1",
    "1",
    "2",
    "0.5",
    "-0.5",
    "9223372036854775807",
    "-9223372036854775808",
    "9007199254740993",
    "4294967296",
    "2147483648",
    "-2147483649",
    "65536",
    "1E308",
    "-1E308",
    "1E-308",
    "1E15",
    "10000000",
    "BLANK()",
    "\"\"",
    "\"a\"",
    "\"-1\"",
    "\"1E999\"",
    "TRUE()",
    "(1/0)",
    "(-1/0)",
    "(0/0)",
    "DATE(9999, 12, 31)",
    "DATE(1, 1, 1)",
    "dt\"1899-12-30\"",
    "CURRENCY(922337203685477)",
    "INT(9223372036854775807)",
    "REPT(\"x\", 5000)",
    "UNICHAR(0)",
    "ERROR(\"no\")",
    "\"\u{202e}🦀\"",
    "SQRT(-1)",
    "DATE(-5, 40, 400)",
    "PI()",
];
const SCALARS: &[&str] = &[
    "[Units]",
    "[Ring A]",
    "[Self]",
    "[Failing]",
    "[Running]",
    "[YTD]",
    "[Place]",
    "[Before]",
    "[ ]",
    "[a]]b]",
    "[Broken]",
    "COUNTROWS(Sales)",
    "SELECTEDVALUE(Sales[Tag])",
    "MAX(Sales[Weight])",
    "SUM(Sales[Qty])",
    "SUM(Sales[Amount])",
    "PRODUCTX(Sales, Sales[Qty])",
    "EARLIER(Sales[Qty])",
    "SELECTEDMEASURE()",
    "MEDIAN(Sales[Weight])",
    "CONCATENATEX(Sales, Sales[Tag], \",\")",
    "RANKX(ALL(Sales), [Units])",
    "CALCULATE([Units], ALLSELECTED())",
    "ISINSCOPE(Prod[Name])",
    "RELATED(Prod[Name])",
    "LOOKUPVALUE(Prod[Name], Prod[Id], 1)",
    "VAR x = [Units] RETURN x",
    "PERCENTILEX.INC(Sales, Sales[Weight], 0.5)",
    "STDEVX.P(Sales, Sales[Weight])",
    "RAND()",
    "CALCULATE([Units], DATEADD(Cal[Date], -1000000, YEAR))",
    "CALCULATE([Units], PARALLELPERIOD(Cal[Date], 100000, MONTH))",
];
const TABLES: &[&str] = &[
    "Sales",
    "Prod",
    "Cal",
    "Stock",
    "Sales[Tag]",
    "FILTER(ALL(Sales), FALSE())",
    "{BLANK()}",
    "{1/0, 0/0}",
    "{(1, \"a\"), (2, BLANK())}",
    "ROW(\"\", 1)",
    "ROW(\"a\", 1, \"b\", \"x\")",
    "GENERATESERIES(1, 0)",
    "GENERATESERIES(1, 10000)",
    "GENERATESERIES(0, 1, 1E-9)",
    "GENERATESERIES(9223372036854775800, 9223372036854775807)",
    "CROSSJOIN(VALUES(Sales[Tag]), ALL(Prod))",
    "UNION(VALUES(Sales[Tag]), VALUES(Prod[Id]))",
    "ADDCOLUMNS(Sales, \"\", 1)",
    "SELECTCOLUMNS(Sales, \"x\", Sales[Weight])",
    "ALL()",
    "ALLSELECTED()",
    "VALUES(Sales)",
    "DISTINCT(Sales[Weight])",
    "TOPN(9223372036854775807, Sales)",
    "TOPN(-1, Sales, Sales[Weight])",
    "DATESYTD(Cal[Date])",
    "CALENDAR(1, 0)",
    "CALENDARAUTO()",
    "SUMMARIZE(Sales, Prod[Name], \"a\", [Units])",
    "NATURALINNERJOIN(Sales, Prod)",
    "RELATEDTABLE(Stock)",
    "CURRENTGROUP()",
    "TREATAS({(1, 2)}, Sales[Qty], Sales[Tag])",
    "SAMPLE(3, Sales, Sales[Tag])",
    "WINDOW(-9223372036854775807, REL, 9223372036854775807, REL, ALL(Sales[Tag]))",
    "OFFSET(-9223372036854775808, ALL(Sales[Tag]))",
    "INDEX(0, ALL(Sales[Tag]))",
    "INTERSECT(Sales, Sales)",
    "EXCEPT(ALL(Prod), Prod)",
];
const COLUMNS: &[&str] = &[
    "Sales[Tag]",
    "Sales[Qty]",
    "Sales[Weight]",
    "Sales[Amount]",
    "Sales[Date]",
    "Sales[Paid]",
    "Prod[Id]",
    "Prod[Name]",
    "Cat[Key]",
    "Cal[Date]",
    "Cal[Year]",
    "Info[Grade]",
    "Stock[Level]",
    "Team[Tag]",
    "Plans[Month]",
    "Turn[Name]",
    "Sales[Gone]",
    "Prod[Size]",
];

fn atoms(k: Kind) -> &'static [&'static str] {
    match k {
        Kind::Table => TABLES,
        Kind::Column | Kind::Group => COLUMNS,
        Kind::Constant => CONSTANTS,
        Kind::Scalar => SCALARS,
    }
}

/// `q` with some of its expressions replaced, by those of `others` or by [`atoms`], mostly of their own kind.
pub(super) fn spliced(r: &mut Rng, q: &str, others: &[String]) -> String {
    let mut q = q.to_string();
    for _ in 0..1 + r.below(4) {
        let all = parts(&q);
        let Some(&(of, from, to)) = all.get(r.below(all.len() as u64) as usize) else {
            break;
        };
        let of = match r.below(10) {
            _ if of == Kind::Group => of,
            0 => *r.pick(&[Kind::Table, Kind::Column, Kind::Constant, Kind::Scalar]),
            1 | 2 if of == Kind::Column => Kind::Constant,
            1 | 2 if of == Kind::Scalar => *r.pick(&[Kind::Constant, Kind::Column]),
            _ => of,
        };
        let mut new = (*r.pick::<&str>(atoms(of))).to_string();
        if of != Kind::Constant && r.chance(60) && !others.is_empty() {
            let other = r.pick::<String>(others);
            let same: Vec<_> = parts(other).into_iter().filter(|p| p.0 == of).collect();
            if !same.is_empty() {
                let (_, a, b) = same[r.below(same.len() as u64) as usize];
                new = other[a..b].to_string();
            }
        }
        if q.len() + new.len() < 20_000 {
            q.replace_range(from..to, &new);
        }
    }
    q
}

/// `q` with pieces of its text lost, doubled, or put elsewhere.
fn broken(r: &mut Rng, q: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    for c in q.chars() {
        match words.last_mut() {
            Some(w) if c.is_alphanumeric() && w.chars().all(char::is_alphanumeric) => w.push(c),
            _ => words.push(c.to_string()),
        }
    }
    for _ in 0..1 + r.below(3) {
        let at = r.below(words.len().max(1) as u64) as usize;
        let to = r.below(words.len().max(1) as u64) as usize;
        let Some(w) = words.get(at).cloned() else { break };
        match r.below(5) {
            0 => drop(words.remove(at)),
            1 => words.insert(to, w),
            2 => words.swap(at, to),
            3 => {
                words[at] = (*r.pick(&[
                    "(", ")", "[", "]", "'", "\"", ",", "{", "}", "@p", "\0", "VAR", "RETURN", "🦀", "//",
                    "/*",
                ]))
                .into()
            }
            _ => words.truncate(at.max(1)),
        }
    }
    words.concat()
}

/// A question as deep or as wide as `n`.
pub(super) fn sized(shape: u64, n: usize) -> (&'static str, String) {
    let nest = |a: &str, x: &str, b: &str| format!("{}{x}{}", a.repeat(n), b.repeat(n));
    let list = |f: &dyn Fn(usize) -> String| (0..n).map(f).collect::<Vec<_>>().join(", ");
    let row = |x: String| format!("EVALUATE ROW(\"a\", {x})");
    let cells = |x: &str| format!("EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"a\", {x})");
    match shape {
        0 => ("parentheses", row(nest("(", "1", ")"))),
        1 => ("IF", cells(&nest("IF([Units] > 1, ", "[Units]", ", 0)"))),
        2 => (
            "CALCULATE",
            cells(&nest("CALCULATE(", "[Units]", ", Sales[Qty] > 1)")),
        ),
        3 => ("SUMX", cells(&nest("SUMX(VALUES(Sales[Paid]), ", "[Units]", ")"))),
        4 => (
            "FILTER",
            format!("EVALUATE {}", nest("FILTER(", "Sales", ", Sales[Qty] > 1)")),
        ),
        5 => ("VAR", row(nest("VAR x = 1 RETURN x + ", "1", ""))),
        6 => ("NOT", row(nest("NOT(", "TRUE()", ")"))),
        7 => ("minus", row(nest("- ", "1", ""))),
        8 => ("sum", row(vec!["[Units]"; n.max(1)].join(" + "))),
        9 => (
            "and",
            cells(&format!("IF({}, 1)", vec!["[Units] > 1"; n.max(1)].join(" && "))),
        ),
        10 => ("joined texts", row(vec!["\"a\""; n.max(1)].join(" & "))),
        11 => {
            let of: String = (1..n)
                .map(|i| format!("MEASURE Sales[m{i}] = [m{}] + 1 ", i - 1))
                .collect();
            (
                "measures",
                format!(
                    "DEFINE MEASURE Sales[m0] = [Units] {of}EVALUATE ROW(\"a\", [m{}])",
                    n.max(1) - 1
                ),
            )
        }
        12 => {
            let of: String = (1..n).map(|i| format!("VAR v{i} = v{} + 1 ", i - 1)).collect();
            (
                "variables",
                format!("DEFINE VAR v0 = 1 {of}EVALUATE {{v{}}}", n.max(1) - 1),
            )
        }
        13 => {
            let of: String = (1..n)
                .map(|i| format!("VAR t{i} = FILTER(t{}, [Units] > {i}) ", i - 1))
                .collect();
            (
                "tables of variables",
                format!(
                    "DEFINE VAR t0 = VALUES(Sales[Tag]) {of}EVALUATE t{}",
                    n.max(1) - 1
                ),
            )
        }
        14 => (
            "values of a grouping",
            format!(
                "EVALUATE SUMMARIZECOLUMNS(Prod[Name], {})",
                list(&|i| format!("\"c{i}\", [Units] + {i}"))
            ),
        ),
        15 => (
            "columns",
            format!(
                "EVALUATE SELECTCOLUMNS(Sales, {})",
                list(&|i| format!("\"c{i}\", Sales[Qty] + {i}"))
            ),
        ),
        16 => (
            "rows written",
            format!("EVALUATE {{{}}}", list(&|i| i.to_string())),
        ),
        17 => (
            "a wide row written",
            format!("EVALUATE {{({})}}", list(&|i| i.to_string())),
        ),
        18 => (
            "IN",
            format!(
                "EVALUATE FILTER(Sales, Sales[Qty] IN {{{}}})",
                list(&|i| i.to_string())
            ),
        ),
        19 => (
            "SWITCH",
            cells(&format!("SWITCH([Units], {}, 0)", list(&|i| format!("{i}, {i}")))),
        ),
        20 => (
            "COALESCE",
            cells(&format!("COALESCE({}, 0)", list(&|_| "BLANK()".into()))),
        ),
        21 => (
            "filters",
            row(format!(
                "CALCULATE([Units], {})",
                list(&|i| format!("KEEPFILTERS(Sales[Qty] <> {i})"))
            )),
        ),
        22 => ("statements", "EVALUATE {1} ".repeat(n)),
        23 => (
            "keys of an order",
            format!(
                "EVALUATE Sales ORDER BY {}",
                list(&|i| format!("Sales[Qty] + {i}"))
            ),
        ),
        24 => (
            "UNION",
            format!(
                "EVALUATE UNION({}, VALUES(Sales[Tag]))",
                list(&|_| "VALUES(Sales[Tag])".into())
            ),
        ),
        25 => (
            "UNION nested",
            format!(
                "EVALUATE {}",
                nest("UNION(VALUES(Sales[Paid]), ", "VALUES(Sales[Paid])", ")")
            ),
        ),
        26 => (
            "CROSSJOIN",
            format!(
                "EVALUATE CROSSJOIN({})",
                list(&|i| format!("SELECTCOLUMNS(Sales, \"c{i}\", Sales[Tag])"))
            ),
        ),
        27 => (
            "rows for each row",
            row(nest("COUNTROWS(GENERATE(Sales, ROW(\"x\", ", "1", ")))")),
        ),
        28 => ("ADDCOLUMNS nested", {
            let (a, b) = (
                "ADDCOLUMNS(".repeat(n),
                (0..n).map(|i| format!(", \"c{i}\", 1)")).collect::<String>(),
            );
            format!("EVALUATE {a}VALUES(Sales[Tag]){b}")
        }),
        29 => ("a long text", row(format!("LEN(\"{}\")", "é".repeat(n * 100)))),
        30 => (
            "a long name",
            format!(
                "DEFINE MEASURE Sales[{0}] = 1 EVALUATE ROW(\"{0}\", [{0}])",
                "n".repeat(n * 10)
            ),
        ),
        31 => (
            "numbers of rows",
            row(format!(
                "COUNTROWS(GENERATESERIES(1, {}))",
                (n as u64).saturating_pow(3)
            )),
        ),
        32 => (
            "a rank in a rank",
            cells(&nest("RANKX(ALL(Prod[Name]), ", "[Units]", ")")),
        ),
        33 => (
            "members kept",
            format!(
                "EVALUATE {}",
                nest("FILTER(VALUES(Prod[Name]), NOT(ISEMPTY(", "Sales", ")))")
            ),
        ),
        34 => ("functions", {
            let of: String = (1..n)
                .map(|i| format!("FUNCTION f{i} = (x) => f{}(x) + 1 ", i - 1))
                .collect();
            format!(
                "DEFINE FUNCTION f0 = (x) => x {of}EVALUATE {{f{}(1)}}",
                n.max(1) - 1
            )
        }),
        _ => ("texts doubled", {
            let of: String = (1..n)
                .map(|i| format!("VAR v{i} = v{0} & v{0} ", i - 1))
                .collect();
            format!("DEFINE VAR v0 = \"ab\" {of}EVALUATE {{LEN(v{})}}", n.max(1) - 1)
        }),
    }
}
pub(super) const SHAPES: u64 = 36;

/// A call of the catalogue, its arguments replaced, in a place an expression stands.
fn called(r: &mut Rng, all: &[(&'static str, &'static str)]) -> String {
    let (name, call) = *r.pick(all);
    let q = match call {
        _ if name.starts_with("INFO.") => return format!("EVALUATE TOPN(1, {name}())"),
        c if c.starts_with('@') => {
            return format!("{}{} EVALUATE 'V'", super::super::catalog_tests::SHAPE, &c[1..]);
        }
        c if c.starts_with("EVALUATE ") => c.to_string(),
        c => match r.below(4) {
            0 => format!("EVALUATE ROW(\"x\", {c})"),
            1 => format!("EVALUATE ADDCOLUMNS(Emp, \"x\", {c})"),
            2 => format!(
                "DEFINE MEASURE Stock[p] = {c} EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"q\", [Q], \"x\", [p])"
            ),
            _ => format!("EVALUATE ROW(\"x\", CALCULATE([Q], FILTER(ALL(Cal[Year]), NOT(ISBLANK({c})))))"),
        },
    };
    let mut q = q;
    for _ in 0..1 + r.below(4) {
        let constants: Vec<_> = parts(&q)
            .into_iter()
            .filter(|p| matches!(p.0, Kind::Constant | Kind::Scalar | Kind::Column))
            .collect();
        if constants.is_empty() {
            break;
        }
        let (_, a, b) = constants[r.below(constants.len() as u64) as usize];
        let odd: &[&str] = &[
            "Emp[Pay]",
            "Emp[Name]",
            "Emp[Boss]",
            "[Q]",
            "Cal[Year]",
            "Flow[On]",
            "Flow[Paid]",
        ];
        let new = if r.chance(75) {
            *r.pick::<&str>(CONSTANTS)
        } else {
            *r.pick::<&str>(odd)
        };
        q.replace_range(a..b, new);
    }
    q
}

// ---------------------------------------------------------------------------------------------
// the count
// ---------------------------------------------------------------------------------------------

/// What the plan refuses in words of its own: the pairs of rows past its limit, a function of dates over what is no date.
const TOLD: &[&str] = &[
    "million",
    "rows made by the query itself",
    "a function of dates over a column that holds more than dates",
];

/// What became of the questions of a family.
#[derive(Default, Debug)]
pub(super) struct Tally {
    asked: usize,
    answered: usize,
    invalid: usize,
    errors: usize,
    out_of_time: usize,
    no_memory: usize,
    slowest: Duration,
}

pub(super) struct Asked {
    by: BTreeMap<String, Tally>,
    said: BTreeMap<String, (usize, String)>,
    pub(super) faults: Vec<String>,
}

impl Asked {
    pub(super) fn new() -> Asked {
        watch();
        met();
        Asked {
            by: BTreeMap::new(),
            said: BTreeMap::new(),
            faults: Vec::new(),
        }
    }

    /// Asks `q`, and writes down what is a fault: a panic, an answer long after its limit, a form the plan has no way for.
    pub(super) fn ask(&mut self, s: &mut Session, family: &str, from: &str, q: &str) {
        let start = Instant::now();
        let a = ask(s, q);
        let took = start.elapsed();
        let refused = LAST.with(|l| l.borrow().clone());
        let t = self.by.entry(family.to_string()).or_default();
        t.asked += 1;
        t.slowest = t.slowest.max(took);
        let mut fault = Vec::new();
        match &a {
            Ok(_) => t.answered += 1,
            Err(e) if e.starts_with("the query is not valid") => t.invalid += 1,
            Err(e) if e.contains("the query needs more than its budget") => t.out_of_time += 1,
            Err(e) if e.contains("memory") => t.no_memory += 1,
            Err(e) => {
                t.errors += 1;
                if e.contains("internal") {
                    fault.push(e.clone());
                }
            }
        }
        if let (Err(e), Some(why)) = (&a, refused)
            && !e.starts_with("the query is not valid")
            && !TOLD.iter().any(|t| why.contains(t))
        {
            fault.push(format!("no way for it: {why}"));
        }
        if let Err(e) = &a
            && var("BICRAFT_HOSTILE_SAID", 0) == 1
        {
            let words: String = e.chars().filter(|c| !c.is_ascii_digit()).take(70).collect();
            self.said.entry(words).or_insert((0, format!("{q}\n    {e}"))).0 += 1;
        }
        fault.extend(met());
        if took > LATE {
            fault.push(format!("took {took:?}"));
        }
        if !fault.is_empty() {
            let panicked = fault.iter().any(|f| f.contains(".rs:"));
            let least = if panicked { shrunk(s, q) } else { q.to_string() };
            let told: String = least.chars().take(1_500).collect();
            let fault = format!("{family}, {from}: {}\n  {told}", fault.join(" | "));
            if var("BICRAFT_HOSTILE_SAID", 0) == 1 {
                println!("FAULT {fault}");
            }
            self.faults.push(fault);
        }
    }

    /// How many had no room.
    pub(super) fn unfit(&self) -> usize {
        self.by.values().map(|t| t.no_memory).sum()
    }

    pub(super) fn told(&self) {
        for (family, t) in &self.by {
            println!("{family}: {t:?}");
        }
        for (words, (n, first)) in &self.said {
            println!("{n} × {words}\n    {first:.900}");
        }
    }
}

/// The smallest question found that panics still: parts of `q` made simpler, the largest first.
fn shrunk(s: &mut Session, q: &str) -> String {
    let mut q = q.to_string();
    let mut tries = 0;
    'smaller: loop {
        let mut all = parts(&q);
        all.sort_by_key(|(_, a, b)| std::cmp::Reverse(b - a));
        for (k, a, b) in &all {
            let simple: &[&str] = match k {
                Kind::Table => &["Sales", "{1}", "VALUES(Sales[Tag])"],
                Kind::Column | Kind::Group => &["Sales[Qty]"],
                Kind::Constant => &["1"],
                Kind::Scalar => &["1", "[Units]", "Sales[Qty]"],
            };
            let inside = all.iter().filter(|(_, c, d)| a <= c && d <= b && d - c < b - a);
            let inside = inside.map(|(_, c, d)| q[*c..*d].to_string());
            for new in simple.iter().map(|t| (*t).to_string()).chain(inside) {
                tries += 1;
                if tries > 600 {
                    return q;
                }
                let mut one = q.clone();
                one.replace_range(*a..*b, &new);
                if one.len() < q.len() {
                    let _ = ask(s, &one);
                    if !met().is_empty() {
                        q = one;
                        continue 'smaller;
                    }
                }
            }
        }
        return q;
    }
}

/// Whether `family` is asked.
fn wanted(family: &str) -> bool {
    std::env::var("BICRAFT_HOSTILE_ONLY").map_or(true, |o| o == family)
}

fn limited(s: &mut Session) {
    limited_to(s, var("BICRAFT_HOSTILE_LIMIT", 0));
}

/// Gives `s` a limit of memory of its own, when `limit` is one.
fn limited_to(s: &mut Session, limit: u64) {
    if limit > 0 {
        let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
        pool.set_limit(usize::try_from(limit).ok());
        s.preview.lock().memory.pool = Some(pool);
    }
}

/// Gives the threads of the scans back when dropped.
struct Real;
impl Drop for Real {
    fn drop(&mut self) {
        bicraft_scan::set_threads(None);
    }
}

/// Questions put together from pieces of others, on every hostile model.
#[test]
fn a_question_made_of_any_pieces_is_answered_or_told_why_not() {
    const PER_MODEL: u64 = 30;
    let cases = var("BICRAFT_HOSTILE_CASES", 600);
    let start = var("BICRAFT_HOSTILE_SEED", 0x1088_0001);
    let mut all = Asked::new();
    for m in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_mul(1_000).wrapping_add(m);
        let mut r = Rng(seed);
        let (how, d) = hostile(&mut r);
        let mut s = session(&d);
        limited(&mut s);
        trap(&mut s, &mut r);
        // (the edits took the data away)
        inject(&s, &d);
        let mut draw = Draw::of(Rng(seed ^ 0xD4A3), &d);
        let families: Vec<&Family> = [EVERY, OTHERS, LOOSE, REFUSED].into_iter().flatten().collect();
        let drawn: Vec<String> = (0..14)
            .map(
                |_| match families.get(draw.below(families.len() as u64 + 4) as usize) {
                    Some((_, f)) => match f(&mut draw) {
                        q if q.starts_with("EVALUATE") || q.starts_with("DEFINE") => q,
                        t => format!("EVALUATE {t}"),
                    },
                    None => query(&mut draw).text(),
                },
            )
            .collect();
        // (most of the time the loops are cut anywhere, on any number of threads, as large tables would have them)
        let cuts = r.chance(60).then(|| Arc::new(Cuts::of(seed)));
        let _real = Real;
        bicraft_scan::set_threads(Some(*r.pick(&[1, 2, 3, 8])));
        seams::with(cuts, || {
            for i in 0..PER_MODEL {
                let q = r.pick::<String>(&drawn).clone();
                let (family, q) = match r.below(10) {
                    0 => ("drawn", q),
                    1 => ("broken", broken(&mut r, &q)),
                    _ => ("spliced", spliced(&mut r, &q, &drawn)),
                };
                if wanted(family) {
                    all.ask(
                        &mut s,
                        &format!("{family}, {how}"),
                        &format!("seed {seed}, {i}"),
                        &q,
                    );
                }
            }
        });
    }
    all.told();
    assert!(
        all.faults.is_empty(),
        "{} faults:\n{}",
        all.faults.len(),
        all.faults.join("\n")
    );
}

/// Every function given arguments of any type and size, in each place.
#[test]
fn a_function_given_anything_is_answered_or_told_why_not() {
    let cases = var("BICRAFT_HOSTILE_CASES", 400);
    let start = var("BICRAFT_HOSTILE_SEED", 0x1088_0002);
    let of: Vec<_> = calls().into_iter().collect();
    let mut s = catalogue();
    limited(&mut s);
    let mut all = Asked::new();
    for i in 0..cases {
        let q = called(&mut Rng(start.wrapping_add(i)), &of);
        all.ask(&mut s, "called", &format!("seed {}", start.wrapping_add(i)), &q);
    }
    all.told();
    assert!(
        all.faults.is_empty(),
        "{} faults:\n{}",
        all.faults.len(),
        all.faults.join("\n")
    );
}

/// Questions as deep and as wide as nobody writes them.
#[test]
fn a_question_of_any_depth_or_width_is_answered_or_told_why_not() {
    let mut all = Asked::new();
    let sizes: &[usize] = match var("BICRAFT_HOSTILE_CASES", 0) {
        0 => &[2, 40, 400],
        1..100 => &[1, 2, 7, 40, 130, 400, 1_000],
        _ => &[3_000, 10_000, 30_000],
    };
    let mut s = session(&of_rows(&mut Rng(0x1088_0003), 200));
    limited(&mut s);
    if let Ok(q) = std::env::var("BICRAFT_HOSTILE_QUERY") {
        all.ask(&mut s, "given", "", &q);
        all.told();
        assert!(all.faults.is_empty(), "{}", all.faults.join("\n"));
        return;
    }
    for shape in 0..SHAPES {
        for n in sizes {
            let (name, q) = sized(shape, *n);
            all.ask(&mut s, &format!("{name}, {n}"), "", &q);
        }
    }
    all.told();
    assert!(
        all.faults.is_empty(),
        "{} faults:\n{}",
        all.faults.len(),
        all.faults.join("\n")
    );
}

/// Values of several types in one order, some of them blank: a blank is equal to a zero, to an empty text and to a false, which
/// are not equal to one another. The order is one whatever the rows, and keeps what each type's own order says.
#[test]
fn a_blank_among_values_of_several_types_leaves_one_order() {
    use super::super::order_vals;
    use super::V;
    use super::cols::{BlankAt, Column, Data, places};
    let lang = super::super::TextOrder::default();
    for seed in 0..60 {
        let mut r = Rng(seed);
        let value = |r: &mut Rng| match r.below(6) {
            0 | 1 => V::Blank,
            2 => V::Text((*r.pick(&["", "a", "b", "z"])).to_string()),
            3 => V::Num(r.below(7) as f64 - 3.0),
            4 => V::Bool(r.chance(50)),
            _ => V::Whole(r.below(5) as i64 - 2),
        };
        let all: Vec<V> = (0..150).map(|_| value(&mut r)).collect();
        let at = places(
            &Column::of(Data::Vals(Arc::new(all.clone()))),
            all.len(),
            lang,
            BlankAt::Same,
        );
        for (i, a) in all.iter().enumerate() {
            for (j, b) in all.iter().enumerate() {
                if let Ok(o) = order_vals(lang, a, b) {
                    assert_eq!(at[i].cmp(&at[j]), o, "seed {seed}: {a:?} and {b:?}");
                }
            }
        }
    }
}

/// A model whose calculation item is applied within itself, and a question of it.
fn item_within_itself(d: &Data) -> (Session, &'static str) {
    let body = "SUMX(VALUES(Sales[Paid]), SUMX(VALUES(Prod[Name]), CALCULATE(SELECTEDMEASURE(), Turn[Name] = \"Again\")))";
    let mut s = session(d);
    let item = json!({"group": "Turn", "name": "Again", "expression": body});
    s.execute("calculation_group.add", &json!({"name": "Turn"}))
        .unwrap();
    s.execute("calculation_item.add", &item).unwrap();
    inject(&s, d);
    let q = "EVALUATE SUMMARIZECOLUMNS(Prod[Name], Turn[Name], \"a\", [Units], \"b\", [Rate])";
    (s, q)
}

/// A model of `limit` bytes whose measures read each other in a ring, and a question of it.
fn ring(d: &Data, limit: u64) -> (Session, &'static str) {
    let mut s = session(d);
    limited_to(&mut s, limit);
    trap(&mut s, &mut Rng(1));
    inject(&s, d);
    let q = "EVALUATE SUMMARIZECOLUMNS(Sales[Tag], Turn[Name], \"a0\", [Units], \"a1\", RANKX(ALLSELECTED(Cal[Year]), \
             CALCULATE(SUM(Prod[Price])), , ASC, ROW(\"\", 1)))";
    (s, q)
}

/// Calculation items applied within themselves, and measures that read each other in a ring: an error in words. The calls that
/// went back over the rows of each level overflowed the stack, which ends the program.
#[test]
fn an_item_within_itself_ends_in_words() {
    let mut all = Asked::new();
    let d = of_rows(&mut Rng(0x1088_0004), 60);
    // (with a limit, the parts that a deep evaluation takes of the stack are refused: it goes to the end of the first one)
    for (name, (mut s, q)) in [("item", item_within_itself(&d)), ("ring", ring(&d, 300_000))] {
        let start = Instant::now();
        let ((), parts, unwinding) = parts_of(|| all.ask(&mut s, name, "", q));
        println!(
            "{name}: {parts} parts, {unwinding} while it unwound, {:?}",
            start.elapsed()
        );
        assert_eq!(unwinding, 0, "{name}: parts taken while it unwound");
        // (tens of thousands before G1196)
        assert!(parts < 100, "{name}: {parts} parts taken");
    }
    all.told();
    assert!(all.faults.is_empty(), "{}", all.faults.join("\n"));
}

/// The same questions stopped at any moment, under any limit of memory: what they made is let go of where they are, no part of
/// the stack taken for it. On Windows each part is a fiber, made and deleted in the middle of the unwinding (G1195).
///
/// `BICRAFT_HOSTILE_CASES` moments are drawn, from `BICRAFT_HOSTILE_SEED`.
#[test]
fn a_question_stopped_at_any_moment_lets_go_where_it_is() {
    let mut r = Rng(var("BICRAFT_HOSTILE_SEED", 0x1195));
    let d = of_rows(&mut Rng(0x1088_0004), 60);
    let (mut stopped, mut taken, mut wrong) = (0, 0, Vec::new());
    for i in 0..var("BICRAFT_HOSTILE_CASES", 10) {
        let limit = *r.pick(&[0, 300_000, 3_000_000, 60_000_000]);
        let (mut s, q) = match i % 2 {
            0 => item_within_itself(&d),
            _ => ring(&d, limit),
        };
        if i % 2 == 0 {
            limited_to(&mut s, limit);
        }
        // (as many short moments as long ones: 1 to 2,000 ms)
        let most = 1u64 << (1 + r.below(11));
        let ms = 1 + r.below(most.min(2_000));
        let (got, parts, unwinding) = parts_of(|| {
            super::STOP_ON.with(|s| s.set(Some(Instant::now() + Duration::from_millis(ms))));
            let got = ask(&mut s, q);
            super::STOP_ON.with(|s| s.set(None));
            got
        });
        println!(
            "{i}: {ms} ms, {limit} bytes: {parts} parts, {unwinding} while it unwound, {:.90}",
            format!("{got:?}")
        );
        stopped += usize::from(got.is_err_and(|e| e.contains("more than its budget")));
        taken += parts;
        if unwinding > 0 {
            wrong.push(format!("{i}: {unwinding} parts taken while it unwound"));
        }
    }
    println!("{stopped} stopped, {taken} parts");
    assert!(stopped > 0, "none was stopped");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
