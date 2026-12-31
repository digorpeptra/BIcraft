//! What the other comparisons of the plan by blocks draw apart, drawn together (`docs/dev/engine.md`, "Random
//! comparisons"): variables that hold
//! tables, rows as filters, inactive and many-to-many relationships, calculation groups, roles, blanks, amounts beside decimal
//! numbers and texts of several cases, one in another to any depth, over models that have all of them.
//!
//! `BICRAFT_FUZZ_CASES`, `BICRAFT_FUZZ_SEED` and `BICRAFT_FUZZ_FAILURES` are those of `preview_eval_batch_tests.rs`.

use super::super::same_tests::{Draw, filter, literal, number, row_test, text_literal, whole_of_them};
use super::refused_tests::window;
use super::tests::compared;

/// A table as it is written.
#[derive(Clone)]
struct Of {
    text: String,
    /// The columns of the model it has.
    cols: Vec<&'static str>,
    /// Its column of numbers, made in the query.
    made: Option<&'static str>,
}

/// The variables around: tables, and numbers.
#[derive(Clone, Default)]
struct Around {
    tables: Vec<Of>,
    numbers: Vec<String>,
}

impl Around {
    fn next(&self) -> usize {
        self.tables.len() + self.numbers.len()
    }
}

/// Columns of few values, so that a grouping by two stays small.
fn few(r: &mut Draw) -> &'static str {
    match r.group() {
        "Cal[Date]" | "Sales[Ship]" | "Prod[Id]" | "Sales[Prod]" => "Prod[Cat]",
        "Prod[Price]" => "Cal[Month]",
        c => c,
    }
}

fn is_text(c: &str) -> bool {
    ["Name]", "Tag]", "Squad]", "[Cat]", "[Key]"]
        .iter()
        .any(|t| c.ends_with(t))
}

/// A condition in a row that has the column `c`.
fn on_a_value(r: &mut Draw, c: &str) -> String {
    let op = *r.pick(&["=", "<>", "<", "<=", ">", ">=", "=="]);
    match (is_text(c), c) {
        (true, _) if r.chance(25) => format!("{c} IN {{{}, {}, BLANK()}}", text_literal(r), text_literal(r)),
        (true, _) => format!("{c} {op} {}", text_literal(r)),
        (_, "Sales[Paid]") => r
            .pick::<&str>(&["Sales[Paid]", "NOT(Sales[Paid])", "Sales[Paid] = FALSE()"])
            .to_string(),
        _ if r.chance(20) => format!("ISBLANK({c})"),
        _ => format!("{c} {op} {}", literal(r)),
    }
}

fn table(r: &mut Draw, depth: u32, vars: &Around) -> Of {
    if !vars.tables.is_empty() && r.chance(35) {
        let i = r.below(vars.tables.len() as u64) as usize;
        return vars.tables[i].clone();
    }
    let c = few(r);
    let column = |text: String| Of {
        text,
        cols: vec![c],
        made: None,
    };
    if depth == 0 || r.chance(15) {
        return match r.below(8) {
            0..=2 => column(format!("VALUES({c})")),
            3 => column(format!("DISTINCT({c})")),
            4 => column(format!("ALL({c})")),
            5 => column(format!("ALLSELECTED({c})")),
            6 if is_text(c) => {
                let (a, b) = (text_literal(r), text_literal(r));
                column(format!("TREATAS({{{a}, {b}}}, {c})"))
            }
            6 => column(format!("ALLNOBLANKROW({c})")),
            _ => Of {
                text: "Sales".into(),
                cols: vec!["Sales[Qty]", "Sales[Tag]", "Sales[Paid]"],
                made: None,
            },
        };
    }
    let d = depth - 1;
    match r.below(17) {
        0 | 1 => {
            let t = table(r, d, vars);
            let test = match t.made {
                Some(m) if r.chance(60) => format!("{m} > {}", literal(r)),
                _ if t.cols.is_empty() || r.chance(40) => {
                    format!("{} > {}", scalar(r, d.min(1), vars), literal(r))
                }
                _ => {
                    let c = *r.pick(&t.cols);
                    on_a_value(r, c)
                }
            };
            Of {
                text: format!("FILTER({}, {test})", t.text),
                ..t
            }
        }
        2 | 3 => {
            let t = table(r, d, vars);
            if t.made.is_some() {
                return t;
            }
            let x = scalar(r, d, vars);
            Of {
                text: format!("ADDCOLUMNS({}, \"@x\", {x})", t.text),
                made: Some("[@x]"),
                ..t
            }
        }
        4 => {
            let t = table(r, d, vars);
            let by = t.cols.iter().map(|c| format!(", {c}, ASC")).collect::<String>();
            let x = scalar(r, d.min(1), vars);
            let way = *r.pick(&["ASC", "DESC"]);
            Of {
                text: format!("TOPN({}, {}, {x}, {way}{by})", 1 + r.below(5), t.text),
                ..t
            }
        }
        5 | 6 => {
            let mut cols = vec![c];
            let b = few(r);
            if b != c && r.chance(40) {
                cols.push(b);
            }
            let mut text = format!("SUMMARIZECOLUMNS({}", cols.join(", "));
            if r.chance(50) {
                let t = table(r, d, vars);
                // (a table of numbers alone filters nothing)
                if !t.cols.is_empty() {
                    text += &format!(", {}", t.text);
                }
            }
            text += &format!(", \"@x\", {})", scalar(r, d, vars));
            Of {
                text,
                cols,
                made: Some("[@x]"),
            }
        }
        7 | 8 => {
            let t = table(r, d, vars);
            let f = argument(r, d, vars);
            Of {
                text: format!("CALCULATETABLE({}, {f})", t.text),
                ..t
            }
        }
        9 => {
            let set = *r.pick(&["UNION", "INTERSECT", "EXCEPT"]);
            let (a, b) = (
                r.pick::<&str>(&["VALUES", "ALL"]).to_string(),
                r.pick::<&str>(&["VALUES", "ALLSELECTED"]).to_string(),
            );
            let on = on_a_value(r, c);
            column(format!("{set}({a}({c}), FILTER({b}({c}), {on}))"))
        }
        10 => {
            let b = few(r);
            if b == c {
                return column(format!("VALUES({c})"));
            }
            Of {
                text: format!("CROSSJOIN(VALUES({c}), VALUES({b}))"),
                cols: vec![c, b],
                made: None,
            }
        }
        11 | 12 => {
            let cols = match r.below(4) {
                0 => vec!["Prod[Cat]", "Cal[Month]"],
                1 => vec!["Sales[Tag]", "Prod[Name]"],
                2 => vec!["Cat[Name]", "Sales[Paid]"],
                _ => vec!["Cal[Year]", "Sales[Qty]"],
            };
            Of {
                text: format!("SUMMARIZE(Sales, {})", cols.join(", ")),
                cols,
                made: None,
            }
        }
        13 => Of {
            text: window(r),
            cols: Vec::new(),
            made: None,
        },
        14 | 15 => Of {
            text: format!(
                "FILTER({}, {})",
                r.pick(&["Sales", "Sales", "ALL(Sales)"]),
                row_test(r, d.min(2)).text()
            ),
            cols: vec!["Sales[Qty]", "Sales[Tag]", "Sales[Paid]"],
            made: None,
        },
        _ => {
            let t = *r.pick(&[
                "Prod",
                "VALUES(Prod)",
                "FILTER(Prod, Prod[Price] > 0)",
                "Info",
                "Cat",
                "Stock",
                "ALL(Prod)",
            ]);
            let cols = if t.contains("Prod") {
                vec!["Prod[Cat]", "Prod[Name]"]
            } else {
                Vec::new()
            };
            Of {
                text: t.into(),
                cols,
                made: None,
            }
        }
    }
}

/// An argument of `CALCULATE`.
fn argument(r: &mut Draw, depth: u32, vars: &Around) -> String {
    match r.below(12) {
        // each member beside a value that its row changes, or that the rows around give
        10 | 11 => {
            let c = *r.pick(&[
                "Cal[Date]",
                "Cal[Month]",
                "Prod[Name]",
                "Sales[Qty]",
                "Sales[Tag]",
                "Prod[Price]",
            ]);
            let of = r.pick(&["ALL", "ALL", "VALUES", "ALLSELECTED"]).to_string();
            let x = match r.below(6) {
                0 => format!("MAX({c})"),
                1 => format!("CALCULATE(MIN({c}))"),
                2 => format!(
                    "CALCULATE(MAX({c}), {})",
                    argument(r, depth.saturating_sub(1).min(1), vars)
                ),
                3 => match c {
                    "Cal[Date]" => r
                        .pick::<&str>(&[
                            "LASTDATE(Cal[Date])",
                            "FIRSTDATE(Cal[Date])",
                            "EDATE(MAX(Cal[Date]), -1)",
                        ])
                        .to_string(),
                    _ => format!("MAXX(VALUES({c}), {c})"),
                },
                _ if is_text(c) => format!("MIN({c})"),
                _ => scalar(r, depth.min(1), vars),
            };
            let op = *r.pick(&["<=", "<", "=", ">=", "<>"]);
            let and = match r.chance(25) {
                true => format!(" {} {}", r.pick(&["||", "&&"]), on_a_value(r, c)),
                false => String::new(),
            };
            format!("FILTER({of}({c}), {c} {op} {x}{and})")
        }
        0..=3 => filter(r, depth.min(1)).text(),
        4 | 5 => {
            let t = table(r, depth, vars).text;
            match r.chance(35) {
                true => format!("KEEPFILTERS({t})"),
                false => t,
            }
        }
        6 => {
            let c = few(r);
            on_a_value(r, c)
        }
        7 if !vars.numbers.is_empty() => {
            let v = r.pick(&vars.numbers).clone();
            let c = *r.pick(&[
                "Sales[Qty]",
                "Cal[Month]",
                "Prod[Price]",
                "Sales[Weight]",
                "Sales[Amount]",
            ]);
            format!("{c} {} {v}", r.pick(&["<", ">=", "=", "<>"]))
        }
        8 => "USERELATIONSHIP(Sales[Ship], Cal[Date])".into(),
        _ => {
            let c = few(r);
            format!(
                "{}({c})",
                r.pick(&["ALL", "REMOVEFILTERS", "ALLSELECTED", "VALUES"])
            )
        }
    }
}

/// A value made in a row of the facts by functions of numbers and dates, those that have no kernel of their own among them.
fn of_a_row(r: &mut Draw, depth: u32) -> String {
    if depth == 0 || r.chance(30) {
        return r
            .pick::<&str>(&[
                "Sales[Qty]",
                "Sales[Amount]",
                "Sales[Weight]",
                "RELATED(Prod[Price])",
                "RELATED(Cal[Month])",
                "1.5",
                "3",
                "BLANK()",
            ])
            .to_string();
    }
    let x = of_a_row(r, depth - 1);
    match r.below(9) {
        0..=2 => {
            let f = *r.pick(&[
                "CURRENCY", "INT", "ABS", "SIGN", "TRUNC", "EVEN", "ODD", "SQRT", "EXP",
            ]);
            format!("{f}({x})")
        }
        3 => {
            let f = *r.pick(&[
                "ROUND", "ROUNDUP", "MROUND", "CEILING", "FLOOR", "QUOTIENT", "MOD", "POWER",
            ]);
            format!("{f}({x}, {})", r.pick(&["1", "2", "3"]))
        }
        4 => {
            let f = *r.pick(&["YEAR", "WEEKNUM", "DAY", "QUARTER"]);
            format!(
                "{f}(EOMONTH(Sales[Date], {}))",
                r.pick(&["0", "-1", "Sales[Qty]"])
            )
        }
        5 => format!("IF({x} > {}, {}, {x})", literal(r), of_a_row(r, depth - 1)),
        6 => format!("IFERROR({x}, {})", of_a_row(r, depth - 1)),
        _ => format!(
            "({x} {} {})",
            r.pick(&["+", "-", "*", "*"]),
            of_a_row(r, depth - 1)
        ),
    }
}

/// `body` after the variable `name`, or alone where it does not read it: the general evaluator without the storage engine tells
/// the error of a variable that nothing reads, the engine evaluates none (<https://www.sqlbi.com/articles/variables-in-dax/>).
fn defined(name: &str, value: &str, body: String) -> String {
    match body.contains(name) {
        true => format!("(VAR {name} = {value} RETURN {body})"),
        false => body,
    }
}

/// A table with the subtotals of a `ROLLUP`, its columns of the model, and the one made in it.
fn leveled(r: &mut Draw, depth: u32) -> Of {
    if depth == 0 || r.chance(25) {
        let mut cols = r
            .pick(&[
                vec!["Sales[Tag]", "Sales[Paid]"],
                vec!["Sales[Paid]", "Sales[Qty]"],
                vec!["Prod[Cat]", "Sales[Paid]"],
                vec!["Cal[Year]", "Prod[Cat]", "Sales[Paid]"],
                vec!["Sales[Tag]"],
            ])
            .clone();
        let plain = cols.len() > 1 && r.chance(30);
        let (first, rolled) = match plain {
            true => (format!("{}, ", cols[0]), cols[1..].join(", ")),
            false => (String::new(), cols.join(", ")),
        };
        let rolled = match r.chance(20) {
            true => format!("ROLLUP(ROLLUPGROUP({rolled}))"),
            false => format!("ROLLUP({rolled})"),
        };
        let of = match r.chance(30) {
            true => format!("FILTER(Sales, {})", row_test(r, 1).text()),
            false => "Sales".into(),
        };
        let c = *r.pick(&cols);
        let x = match r.below(6) {
            0 => format!("ISSUBTOTAL({c}) + 0"),
            1 => format!("IF(ISBLANK({c}), 1, 2)"),
            2 => format!("LEN({c} & \"a\")"),
            3 => "SUM(Sales[Qty])".into(),
            4 => "COUNTROWS(Sales)".into(),
            _ => "3".into(),
        };
        let made = r.chance(70);
        let x = if made {
            format!(", \"@x\", {x}")
        } else {
            String::new()
        };
        if r.chance(10) {
            cols.reverse();
        }
        return Of {
            text: format!("SUMMARIZE({of}, {first}{rolled}{x})"),
            cols,
            made: made.then_some("[@x]"),
        };
    }
    let t = leveled(r, depth - 1);
    let c = *r.pick(&t.cols);
    let text = match r.below(10) {
        0 | 1 => format!("CALCULATETABLE({}, {})", t.text, filter(r, 1).text()),
        2 => format!("UNION({}, {})", t.text, t.text),
        // (a name of its own for each: the general evaluator does not know the columns of a `GENERATE` of no row, G888)
        3 => format!(
            "CROSSJOIN({}, SELECTCOLUMNS({{1, 2, 2}}, \"@c{depth}\", [Value]))",
            t.text
        ),
        4 => format!(
            "CROSSJOIN(SELECTCOLUMNS(VALUES(Cat[Key]), \"@k{depth}\", Cat[Key]), {})",
            t.text
        ),
        5 => format!("GENERATE({}, ROW(\"@q{depth}\", {c}))", t.text),
        6 => format!(
            "{}({}, FILTER(SELECTCOLUMNS({{1, 2, 3}}, \"@g{depth}\", [Value]), [@g{depth}] > LEN({c} & \"\")))",
            r.pick(&["GENERATE", "GENERATEALL"]),
            t.text
        ),
        7 => format!("FILTER({}, {})", t.text, on_a_value(r, c)),
        8 => format!("ADDCOLUMNS({}, \"@y{depth}\", {c})", t.text),
        _ => {
            let by: Vec<String> = t.cols.iter().map(|c| format!("{c}, ASC")).collect();
            format!("TOPN({}, {}, {})", 1 + r.below(6), t.text, by.join(", "))
        }
    };
    Of { text, ..t }
}

/// What a reader makes of a table with subtotals: it sees of its rows the columns that are read alone.
fn of_levels(r: &mut Draw) -> String {
    let t = leveled(r, 2);
    let c = *r.pick(&t.cols);
    match r.below(7) {
        0 | 1 => format!("COUNTROWS({})", t.text),
        2 => format!("SUMX({}, 1)", t.text),
        3 => format!("COUNTX({}, {c})", t.text),
        4 => format!("COUNTROWS(DISTINCT({}))", t.text),
        5 => format!("SUMX({}, LEN({c} & \"b\"))", t.text),
        _ => format!("SUMX({}, {})", t.text, t.made.unwrap_or("2")),
    }
}

fn scalar(r: &mut Draw, depth: u32, vars: &Around) -> String {
    if !vars.numbers.is_empty() && r.chance(12) {
        return r.pick(&vars.numbers).clone();
    }
    if depth == 0 {
        return number(r, 0).text();
    }
    let d = depth - 1;
    match r.below(24) {
        22 | 23 => of_levels(r),
        20 | 21 => {
            let f = *r.pick(&["SUMX", "SUMX", "AVERAGEX", "MAXX", "COUNTX"]);
            let rows = match r.chance(40) {
                true => format!("FILTER(Sales, {})", row_test(r, 1).text()),
                false => "Sales".into(),
            };
            format!("{f}({rows}, {})", of_a_row(r, 3))
        }
        0..=2 => number(r, depth.min(2)).text(),
        3..=5 => {
            let x = scalar(r, d, vars);
            let mut of = argument(r, d, vars);
            if r.chance(35) {
                of += &format!(", {}", argument(r, d, vars));
            }
            format!("CALCULATE({x}, {of})")
        }
        6..=8 => {
            let f = *r.pick(&["SUMX", "SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX"]);
            let t = table(r, d, vars);
            let x = match t.made {
                Some(m) if r.chance(60) => m.to_string(),
                _ => scalar(r, d, vars),
            };
            format!("{f}({}, {x})", t.text)
        }
        9 => format!("COUNTROWS({})", table(r, d, vars).text),
        10..=12 => {
            let name = format!("v{}", vars.next());
            let t = table(r, d, vars);
            let mut inner = vars.clone();
            inner.tables.push(Of {
                text: name.clone(),
                ..t.clone()
            });
            let body = scalar(r, depth, &inner);
            defined(&name, &t.text, body)
        }
        13 | 14 => {
            let name = format!("v{}", vars.next());
            let x = scalar(r, d, vars);
            let mut inner = vars.clone();
            inner.numbers.push(name.clone());
            let body = scalar(r, depth, &inner);
            defined(&name, &x, body)
        }
        15 => {
            let (a, b, c) = (scalar(r, d, vars), scalar(r, d, vars), scalar(r, d.min(1), vars));
            format!("IF({a} > {}, {b}, {c})", literal(r))
        }
        16 => {
            let (a, b) = (scalar(r, d, vars), scalar(r, d, vars));
            let op = *r.pick(&["+", "-", "*"]);
            match r.chance(40) {
                true => format!("DIVIDE({a}, {b})"),
                false => format!("({a} {op} {b})"),
            }
        }
        17 => {
            let c = few(r);
            let x = scalar(r, d.min(1), vars);
            format!(
                "RANKX(ALL({c}), {x}, , {}, {})",
                r.pick(&["ASC", "DESC"]),
                r.pick(&["SKIP", "DENSE"])
            )
        }
        18 => {
            let c = few(r);
            format!("LEN(CONCATENATEX(VALUES({c}), {c} & \"\", \",\", {c}))")
        }
        _ => {
            let c = few(r);
            let x = scalar(r, d, vars);
            format!(
                "IF({}({c}), {x})",
                r.pick(&["HASONEVALUE", "ISINSCOPE", "ISFILTERED"])
            )
        }
    }
}

/// A measure of any kind.
pub(super) fn measure(r: &mut Draw) -> String {
    let depth = 1 + r.below(2) as u32;
    scalar(r, depth, &Around::default())
}

pub(super) fn together(r: &mut Draw) -> String {
    let mut vars = Around::default();
    let mut define = String::new();
    if r.chance(30) {
        let t = table(r, 2, &vars);
        define = format!("DEFINE VAR q0 = {} ", t.text);
        vars.tables.push(Of {
            text: "q0".into(),
            ..t
        });
    }
    let n = 1 + r.below(2);
    let items: Vec<String> = (0..n)
        .map(|i| {
            let depth = 1 + r.below(3) as u32;
            format!("\"a{i}\", {}", scalar(r, depth, &vars))
        })
        .collect();
    let items = items.join(", ");
    let (a, b) = (few(r), few(r));
    let by = match a == b || r.chance(50) {
        true => a.to_string(),
        false => format!("{a}, {b}"),
    };
    let body = match r.below(8) {
        0 => format!("ROW({items})"),
        1 => format!("ADDCOLUMNS(VALUES({a}), {items})"),
        2 => format!(
            "CALCULATETABLE(ADDCOLUMNS(VALUES({a}), {items}), {})",
            argument(r, 1, &vars)
        ),
        3 => format!("SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL({a}, \"sub\"), {items})"),
        4 | 5 => {
            let t = table(r, 1, &vars);
            match t.cols.is_empty() {
                true => format!("SUMMARIZECOLUMNS({by}, {items})"),
                false => format!("SUMMARIZECOLUMNS({by}, {}, {items})", t.text),
            }
        }
        _ => format!("SUMMARIZECOLUMNS({by}, {items})"),
    };
    if !body.contains("q0") {
        define.clear();
    }
    format!("{define}EVALUATE {body}")
}

#[test]
fn everything_together_answers_as_the_general_evaluator() {
    compared(whole_of_them, &[("together", together)]);
}
