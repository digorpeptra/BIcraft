use bicraft_model::{Column, DataType, Measure, SemanticModel, Table};

use crate::ast::Expr;
use crate::{Context, Severity, validate};

fn model() -> SemanticModel {
    let col = |n: &str, t| Column {
        name: n.into(),
        data_type: t,
        ..Default::default()
    };
    SemanticModel {
        name: "Test".into(),
        tables: vec![
            Table {
                name: "Sales".into(),
                columns: vec![
                    col("Amount", DataType::Double),
                    col("Date", DataType::DateTime),
                    col("ProductKey", DataType::Int64),
                ],
                measures: vec![Measure {
                    name: "Total Sales".into(),
                    expression: "SUM(Sales[Amount])".into(),
                    ..Default::default()
                }],
                ..Default::default()
            },
            Table {
                name: "Product Catalog".into(),
                columns: vec![
                    col("ProductKey", DataType::Int64),
                    col("Category", DataType::String),
                ],
                ..Default::default()
            },
        ],
        ..Default::default()
    }
}

fn codes(text: &str) -> Vec<&'static str> {
    let m = model();
    let v = validate(
        text,
        &Context {
            model: Some(&m),
            table: Some("Sales"),
        },
    );
    v.diagnostics.iter().map(|d| d.code).collect()
}

fn ok(text: &str) {
    let m = model();
    let v = validate(
        text,
        &Context {
            model: Some(&m),
            table: Some("Sales"),
        },
    );
    assert!(v.valid, "{text}: {:#?}", v.diagnostics);
    assert!(v.diagnostics.iter().all(|d| d.severity != Severity::Error));
}

#[test]
fn accepts_common_measures() {
    ok("SUM(Sales[Amount])");
    ok("CALCULATE([Total Sales], 'Product Catalog'[Category] = \"Bikes\")");
    ok("DIVIDE([Total Sales], CALCULATE([Total Sales], ALL('Product Catalog')), 0)");
    ok("VAR x = [Total Sales] VAR y = x * 2 RETURN IF(x > 0, y, BLANK())");
    ok("SUMX(FILTER(Sales, Sales[Amount] > 100 && NOT ISBLANK(Sales[Date])), Sales[Amount] * 1.2e0)");
    ok("TOTALYTD([Total Sales], Sales[Date])");
    ok("CALCULATE([Total Sales], DATEADD(Sales[Date], -1, YEAR))");
    ok("RANKX(ALL('Product Catalog'), [Total Sales], , DESC, Dense)");
    ok("'Product Catalog'[Category] IN { \"Bikes\", \"Helmets\" }");
    ok("SUMX(ADDCOLUMNS(Sales, \"Double\", Sales[Amount] * 2), [Double])");
    ok("COUNTROWS({ (1, \"a\"), (2, \"b\") })");
    ok("TRUE && FALSE || NOT(TRUE)");
    ok("\"He said \"\"hi\"\"\" & \"!\"");
    ok("-- comment\n/* block */ 1 + 2 // trailing");
}

#[test]
fn reports_syntax_errors_with_positions() {
    let v = validate("SUM(Sales[Amount]", &Context::default());
    assert!(!v.valid);
    let d = &v.diagnostics[0];
    assert_eq!(d.code, "syntax");
    assert_eq!((d.line, d.column), (1, 18));

    let v = validate("1 +\n  * 2", &Context::default());
    assert_eq!((v.diagnostics[0].line, v.diagnostics[0].column), (2, 3));

    assert_eq!(codes(""), ["empty-expression"]);
    assert_eq!(codes("VAR x = 1"), ["syntax"]);
    assert_eq!(codes("\"open"), ["unterminated-string"]);
    assert_eq!(codes("Sales[Amount"), ["unterminated-bracket"]);
    assert_eq!(codes("1 2"), ["unexpected-token"]);
    assert_eq!(codes("1 # 2"), ["unexpected-character"]);
}

#[test]
fn reports_unknown_references() {
    assert_eq!(codes("SUM(Sales[Amnt])"), ["unknown-column"]);
    assert_eq!(codes("SUM(Sale[Amount])"), ["unknown-table"]);
    assert_eq!(codes("[Nope] + 1"), ["unknown-reference"]);
    assert_eq!(codes("COUNTROWS(Nope)"), ["unknown-table"]);
    // A variable is only visible after its definition.
    assert_eq!(codes("VAR a = b VAR b = 1 RETURN a"), ["unknown-table"]);
}

#[test]
fn an_unknown_name_is_told_with_the_closest_one() {
    let m = model();
    let said = |text: &str| -> String {
        let context = Context {
            model: Some(&m),
            table: Some("Sales"),
        };
        let v = validate(text, &context);
        v.diagnostics
            .first()
            .map(|d| d.message.clone())
            .unwrap_or_default()
    };
    for (text, name) in [
        ("SUM(Sales[Amnt])", "Amount"),
        ("SUM(Sale[Amount])", "Sales"),
        ("COUNTROWS(Slaes)", "Sales"),
        ("[Totl Sales] + 1", "Total Sales"),
        ("SUMM(Sales[Amount])", "SUM"),
    ] {
        let e = said(text);
        assert!(e.ends_with(&format!("did you mean `{name}`?")), "{text}: {e}");
    }
    assert!(!said("[Something else altogether] + 1").contains("did you mean"));
}

#[test]
fn calendar_names_are_references() {
    let mut m = model();
    if let Some(t) = m.tables.first_mut() {
        t.extra.insert(
            "calendars".into(),
            serde_json::json!([{"name": "Fiscal Weeks", "calendarColumnGroups": [
                {"timeUnit": "date", "primaryColumn": "Date"}]}]),
        );
    }
    let codes_of = |text: &str| -> Vec<&'static str> {
        let v = validate(
            text,
            &Context {
                model: Some(&m),
                table: Some("Sales"),
            },
        );
        v.diagnostics.iter().map(|d| d.code).collect()
    };
    assert!(codes_of("CLOSINGBALANCEWEEK([Total Sales], 'Fiscal Weeks')").is_empty());
    assert_eq!(
        codes_of("CLOSINGBALANCEWEEK([Total Sales], 'Other Weeks')"),
        ["unknown-table"]
    );
}

#[test]
fn checks_arity_and_flags_unknown_functions() {
    assert_eq!(codes("DIVIDE(1)"), ["wrong-argument-count"]);
    assert_eq!(codes("IF(TRUE(), 1, 2, 3)"), ["wrong-argument-count"]);
    let m = model();
    let v = validate(
        "MYSTERY(1)",
        &Context {
            model: Some(&m),
            table: None,
        },
    );
    assert!(!v.valid, "against a model, unknown functions are errors");
    assert_eq!(v.diagnostics[0].code, "unknown-function");
    assert_eq!(v.diagnostics[0].severity, Severity::Error);
    // Without a model it stays a warning.
    let v = validate("MYSTERY(1)", &Context::default());
    assert!(v.valid, "{:?}", v.diagnostics);
    assert_eq!(v.diagnostics[0].severity, Severity::Warning);
    // A user-defined function of the model is no unknown function.
    let mut m = model();
    m.extra.insert(
        "functions".into(),
        serde_json::json!([{ "name": "Mystery", "expression": "(x) => x" }]),
    );
    let v = validate(
        "MYSTERY(1)",
        &Context {
            model: Some(&m),
            table: None,
        },
    );
    assert!(v.valid, "{:?}", v.diagnostics);
    assert!(v.diagnostics.is_empty(), "{:?}", v.diagnostics);
}

#[test]
fn without_a_model_only_syntax_and_arity_are_checked() {
    for text in [
        "SUM(Whatever[Anything])",
        "CALCULATE([Total], Whatever[Anything] = \"x\")",
        "CALCULATE([Total], Whatever[Day].[Year] = 2026, KEEPFILTERS(Whatever[A] > 1))",
    ] {
        let v = validate(text, &Context::default());
        assert!(v.valid, "{text}: {:?}", v.diagnostics);
        assert!(v.diagnostics.is_empty());
    }
}

/// Many problems in one text are placed as one problem is.
#[test]
fn every_problem_has_its_line_and_column() {
    let m = model();
    let text: String = (0..40)
        .map(|i| format!("{}\"é\" & [Nope {i}] &\n", " ".repeat(i % 5)))
        .collect::<String>()
        + "1";
    let v = validate(
        &text,
        &Context {
            model: Some(&m),
            table: None,
        },
    );
    assert_eq!(v.diagnostics.len(), 40);
    for (i, d) in v.diagnostics.iter().enumerate() {
        assert_eq!((d.line, d.column), (i + 1, i % 5 + 7), "{d:?}");
    }
}

/// Chains nested in each other's first operand: few levels of parentheses, a tree of thousands.
#[test]
fn nested_chains_do_not_overflow_the_stack() {
    for levels in [20usize, 60, 120] {
        let mut text = String::from("1");
        for i in 0..levels {
            text = format!("({text}{})", "+1".repeat(126 - (levels - i)));
        }
        assert_eq!(codes(&text), ["too-deep"], "{levels} levels");
        // chains long enough to be flat nodes still count, one per level of parentheses
        let mut text = String::from("1");
        for _ in 0..levels {
            text = format!("({text}{})", "+1".repeat(200));
        }
        let deep = levels > crate::MAX_DEPTH;
        assert_eq!(codes(&text).is_empty(), !deep, "{levels} levels of flat chains");
    }
    // within the limit: accepted
    let fine = format!("(({})*2)+1", vec!["1"; 200].join("+"));
    assert!(codes(&fine).is_empty());
}

/// A text or a condition of many pieces is no nesting: long texts (an SVG, an HTML card) are
/// built of hundreds of them.
#[test]
fn long_chains_of_associative_operators_are_accepted() {
    for (op, piece) in [("&", "\"x\""), ("&&", "TRUE"), ("||", "1 = 2")] {
        for n in [100, 129, 1000, 20_000] {
            let text = vec![piece; n].join(op);
            assert!(codes(&text).is_empty(), "{n} pieces joined by {op}");
        }
    }
    // the pieces keep their order, and each its place in the text
    let text = (0..1000)
        .map(|i| format!("\"{i}\""))
        .collect::<Vec<_>>()
        .join(" & ");
    let expr = crate::parse_expression(&text).0.unwrap();
    let (mut pieces, mut stack) = (Vec::new(), vec![&expr]);
    while let Some(e) = stack.pop() {
        match e {
            Expr::Binary { lhs, rhs, .. } => {
                stack.push(rhs);
                stack.push(lhs);
            }
            e => pieces.push(&text[e.span().start..e.span().end]),
        }
    }
    assert_eq!(pieces.join(" & "), text);
    assert_eq!(expr.span().end, text.len());
}

/// A sum or a product of thousands of operands is no nesting either; it keeps its order, since
/// regrouping would change its rounding.
#[test]
fn long_sums_and_products_are_accepted() {
    for op in ["+", " - ", "*", "/"] {
        for n in [100, 129, 250, 5_000, 100_000] {
            let text = vec!["1"; n].join(op);
            assert!(codes(&text).is_empty(), "{n} operands joined by {op}");
        }
    }
    let text = (0..1000)
        .map(|i| format!("{i} * 2"))
        .collect::<Vec<_>>()
        .join(" + ");
    let Some(Expr::Chain { operands, ops, span }) = crate::parse_expression(&text).0 else {
        panic!("not one node");
    };
    let pieces: Vec<&str> = operands
        .iter()
        .map(|e| &text[e.span().start..e.span().end])
        .collect();
    assert_eq!(pieces.join(" + "), text);
    assert_eq!((ops.len() + 1, span.end), (operands.len(), text.len()));
}

/// What a check finds in an operand does not depend on how many operands follow it.
#[test]
fn long_sums_are_checked_like_short_ones() {
    let m = model();
    let ctx = Context {
        model: Some(&m),
        table: None,
    };
    for bad in ["[Nope]", "\"x\"", "Sales[Nope]", "NOPE(1)", "SUMM"] {
        let found = |n: usize| -> Vec<(&'static str, usize)> {
            let text = format!("1 + {bad}{}", " + 1".repeat(n));
            validate(&text, &ctx)
                .diagnostics
                .iter()
                .map(|d| (d.code, d.span.start))
                .collect()
        };
        assert!(!found(3).is_empty(), "{bad}");
        assert_eq!(found(3), found(5_000), "{bad}");
    }
}

/// G317: a chain of any length of the other operators is accepted too, and nothing that reads its
/// tree goes as deep as it is long (100,000 operands on a test's stack).
#[test]
fn long_chains_of_ordered_operators_are_accepted() {
    for (op, piece) in [
        ("+", "1"),
        ("-", "1"),
        ("*", "1"),
        ("/", "1"),
        ("^", "1"),
        ("=", "TRUE"),
    ] {
        for n in [100, 129, 1000, 100_000] {
            let text = vec![piece; n].join(op);
            assert!(codes(&text).is_empty(), "{n} pieces joined by {op}");
        }
    }
    let long = format!("SUMX(Sales, {})", vec!["Sales[Amount] - 1"; 2000].join(" * 2 + "));
    assert!(codes(&long).is_empty());
}

/// G317: a long chain gets the diagnostics and the type of a short one with the same operands,
/// wherever they stand.
#[test]
fn a_long_chain_is_checked_as_a_short_one() {
    let read = |text: &str| {
        let v = validate(
            text,
            &Context {
                model: Some(&model()),
                table: None,
            },
        );
        let found: Vec<_> = v
            .diagnostics
            .iter()
            .map(|d| (d.code, d.severity, d.message.clone()))
            .collect();
        (found, v.result_type)
    };
    // `bad` first, or last after `n` good pieces
    for (op, good, bad) in [
        ("+", "1", "\"x\""),
        ("+", "1", "[Nope]"),
        ("*", "1.5", "UPPER(\"a\")"),
        ("-", "1", "{1, 2}"),
        ("/", "2", "{(1, 2)}"),
        ("+", "1", "DATE(2024, 1, 1)"),
        ("=", "TRUE", "\"x\""),
        (" IN ", "{TRUE}", "{(1, 2)}"),
        (" IN ", "{TRUE}", "{\"x\"}"),
    ] {
        let first = |n: usize| read(&format!("{bad}{op}{}", vec![good; n].join(op)));
        let last = |n: usize| read(&format!("{}{op}{bad}", vec![good; n].join(op)));
        for (short, long) in [(first(3), first(300)), (last(3), last(300))] {
            assert_eq!(short, long, "{bad} {op} {good}");
        }
    }
}

#[test]
fn hostile_input_does_not_overflow_the_stack() {
    let deep = format!("{}1{}", "(".repeat(100_000), ")".repeat(100_000));
    assert_eq!(codes(&deep), ["too-deep"]);
    // chains nested in the operands of chains too long to nest
    let mut text = "1".to_string();
    for _ in 0..300 {
        text = format!("({text}{})", "+1".repeat(130));
    }
    assert_eq!(codes(&text), ["too-deep"]);
    // `- ` with a space: `--` would start a comment.
    let negations = format!("{}1", "- ".repeat(100_000));
    assert_eq!(codes(&negations), ["too-deep"]);
    let nots = format!("{}TRUE", "NOT ".repeat(100_000));
    assert_eq!(codes(&nots), ["too-deep"]);
}

#[test]
fn line_and_column_count_characters_not_bytes() {
    let v = validate(
        "\"é\" & [Nope]",
        &Context {
            model: Some(&model()),
            table: None,
        },
    );
    let d = &v.diagnostics[0];
    assert_eq!(d.code, "unknown-reference");
    assert_eq!(d.column, 7);
}

/// The formula bar's signature help: optional params in brackets, the repeating unit then `, …`.
#[test]
fn signatures_read_as_a_reader_writes_them() {
    let text = |n: &str| crate::signature_text(crate::signature(n).unwrap());
    assert_eq!(
        text("DIVIDE"),
        "DIVIDE(numerator, denominator[, alternate_result])"
    );
    assert_eq!(text("SUMX"), "SUMX(table, expression)");
    assert_eq!(text("CALCULATE"), "CALCULATE(expression[, filter], …)");
    assert_eq!(text("SWITCH"), "SWITCH(expression, value, result, …[, else])");
    let all = crate::all_functions();
    assert!(all.len() > 300, "{} functions", all.len());
    assert!(all.windows(2).all(|w| w[0].name < w[1].name), "sorted by name");
}

/// `dt"…"` in the forms of the reference's syntax page; another text, a day the calendar does not have
/// and one past the last DAX has are errors of the literal alone.
#[test]
fn date_literals_are_dates() {
    use crate::types::{ScalarType, ValueType};
    let serial = |text: &str| match crate::parse_expression(text) {
        (Some(Expr::Date { serial, .. }), d) if d.is_empty() => Some(serial),
        _ => None,
    };
    for (text, want) in [
        ("dt\"1899-12-30\"", 0.0),
        ("dt\"1899-12-31T12:00:00\"", 1.5),
        ("dt\"1899-12-31 12:00:00\"", 1.5),
        ("DT\"1900-1-9T06:00:00\"", 10.25),
        ("dt\"1899-12-29T06:00:00\"", -0.75),
        // (Power BI Desktop 2.161.851.0, 2027-01-01: an hour of one digit, a fraction of a second)
        ("dt\"1899-12-31T6:00:00\"", 1.25),
        ("dt\"1899-12-30T00:00:13.5\"", 13.5 / 86_400.0),
    ] {
        assert_eq!(serial(text), Some(want), "{text}");
    }
    let day = |t: &str| serial(&format!("dt\"{t}\"")).unwrap();
    assert_eq!(day("2024-03-01") - day("2024-02-28"), 2.0);
    for bad in [
        "2023-02-29",
        "2024-13-01",
        "2024-00-01",
        "24-02-01",
        "0099-12-31",
        "9999-12-31T00:00:01",
        "2024-02-29T24:00:00",
        "2024-02-29T10:60:00",
        "2024-02-29T10:30",
        "2024-02-29T10:30:00Z",
        "2024-02-29T10:30:00.",
        "2024-02-29T10:30.5",
        "2024-02-29T10:30:00.1234",
        "2024-02-29T",
        "2024-+2-01",
        "2024/02/29",
        "20240229",
        "",
        "é",
    ] {
        assert_eq!(codes(&format!("dt\"{bad}\"")), ["invalid-date-literal"], "{bad}");
    }
    assert_eq!(codes("dt\"2024-02-29"), ["unterminated-string"]);
    ok("CALCULATE([Total Sales], Sales[Date] >= dt\"2024-02-29T10:30:00\")");
    ok("VAR dt = 1 RETURN dt + 1");
    assert_eq!(
        codes("CALCULATE([Total Sales], dt\"2024-02-29\")"),
        ["filter-without-column"]
    );
    let v = validate("dt\"2024-02-29\"", &Context::default());
    assert_eq!(v.result_type, Some(ValueType::Scalar(ScalarType::DateTime)));
    let q = "EVALUATE ROW(\"d\", 1) ORDER BY [d] START AT dt\"2024-02-29\"";
    assert!(crate::parse_query(q).1.is_empty());
    // the formatter keeps it as written
    let f = |t: &str| crate::format_dax(t, &crate::FormatOptions::default()).unwrap();
    assert_eq!(
        f("Sales[Date]>=dt\"2024-02-29 10:30:00\""),
        "Sales[Date] >= dt\"2024-02-29 10:30:00\""
    );
}

/// A semicolon between arguments, as written where decimals take a comma: the message says what
/// DAX takes instead.
#[test]
fn a_semicolon_is_answered_with_the_comma() {
    let v = validate("SUMX(T; T[a])", &Context::default());
    let said = &v.diagnostics[0].message;
    assert!(said.contains("separates arguments with a comma"), "{said}");
}
