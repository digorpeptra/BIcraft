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

#[test]
fn hostile_input_does_not_overflow_the_stack() {
    let deep = format!("{}1{}", "(".repeat(100_000), ")".repeat(100_000));
    assert_eq!(codes(&deep), ["too-deep"]);
    // comparisons have no flat form
    let long_chain = vec!["1"; 100_000].join("=");
    assert_eq!(codes(&long_chain), ["too-deep"]);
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
