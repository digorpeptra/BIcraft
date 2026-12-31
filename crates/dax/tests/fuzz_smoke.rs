//! Fuzz smoke test (M7.3): mutated DAX expressions and queries must give diagnostics, never a
//! panic, a hang or unbounded recursion. Mirrors the `dax_expression` and `dax_query` cargo-fuzz
//! targets (docs/dev/checks.md, "The smoke tests"). Seeds are the oracle corpus (tests/oracle/corpus.json).

use bicraft_dax::{
    Context, ExprKind, FormatOptions, format_dax, parse_expression, parse_query, validate, validate_as,
    validate_query,
};
use bicraft_model::{Column, DataType, Measure, Relationship, SemanticModel, Table};

/// A model shaped like tests/oracle/model.bim (enough for references to bind).
fn model() -> SemanticModel {
    let table = |name: &str, cols: &[(&str, DataType)], measures: &[(&str, &str)]| Table {
        name: name.into(),
        columns: cols
            .iter()
            .map(|(n, t)| Column {
                name: (*n).into(),
                data_type: *t,
                source_column: Some((*n).into()),
                ..Default::default()
            })
            .collect(),
        measures: measures
            .iter()
            .map(|(n, e)| Measure {
                name: (*n).into(),
                expression: (*e).into(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    use DataType::*;
    let rel = |from: &str, fc: &str, to: &str, tc: &str| Relationship {
        name: format!("{from}_{to}"),
        from_table: from.into(),
        from_column: fc.into(),
        to_table: to.into(),
        to_column: tc.into(),
        ..Default::default()
    };
    SemanticModel {
        name: "Fuzz".into(),
        compatibility_level: Some(1567),
        tables: vec![
            table(
                "Customer",
                &[
                    ("CustomerKey", Int64),
                    ("Name", String),
                    ("City", String),
                    ("IsActive", Boolean),
                ],
                &[("Customer Count", "COUNTROWS(Customer)")],
            ),
            table(
                "Product",
                &[
                    ("ProductKey", Int64),
                    ("Product", String),
                    ("Category", String),
                    ("ListPrice", Decimal),
                ],
                &[],
            ),
            table(
                "Date",
                &[("Date", DateTime), ("Year", Int64), ("Month Name", String)],
                &[],
            ),
            table(
                "Sales",
                &[
                    ("SalesKey", Int64),
                    ("OrderDate", DateTime),
                    ("CustomerKey", Int64),
                    ("ProductKey", Int64),
                    ("Quantity", Int64),
                    ("UnitPrice", Decimal),
                    ("Discount", Double),
                    ("Channel", String),
                ],
                &[
                    ("Total Sales", "SUMX(Sales, Sales[Quantity] * Sales[UnitPrice])"),
                    ("Total Quantity", "SUM(Sales[Quantity])"),
                ],
            ),
        ],
        relationships: vec![
            rel("Sales", "CustomerKey", "Customer", "CustomerKey"),
            rel("Sales", "ProductKey", "Product", "ProductKey"),
            rel("Sales", "OrderDate", "Date", "Date"),
        ],
        ..Default::default()
    }
}

/// `(role, expression)` pairs read from the corpus with a minimal JSON string reader (the dax
/// crate has no JSON dependency).
fn corpus() -> Vec<(String, String)> {
    fn string_after(line: &str, key: &str) -> Option<String> {
        let start = line.find(key)? + key.len();
        let mut out = String::new();
        let mut chars = line[start..].chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => return Some(out),
                '\\' => match chars.next()? {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    'u' => {
                        let hex: std::string::String = chars.by_ref().take(4).collect();
                        out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?).unwrap_or('?'));
                    }
                    other => out.push(other),
                },
                c => out.push(c),
            }
        }
        None
    }
    let text = include_str!("oracle/corpus.json");
    text.lines()
        .filter_map(|l| {
            Some((
                string_after(l, "\"role\": \"")?,
                string_after(l, "\"expression\": \"")?,
            ))
        })
        .collect()
}

const DAX_DICT: &[&[u8]] = &[
    b"(",
    b")",
    b"[",
    b"]",
    b"'",
    b"\"",
    b",",
    b";",
    b"{",
    b"}",
    b"VAR x = ",
    b" RETURN ",
    b"CALCULATE(",
    b"FILTER(",
    b"SUMX(",
    b"Sales[Quantity]",
    b"'Date'[Year]",
    b"[Total Sales]",
    b"EVALUATE ",
    b"DEFINE ",
    b"MEASURE Sales[m] = ",
    b" ORDER BY ",
    b"--",
    b"/*",
    b"*/",
    b"&&",
    b"||",
    b" IN ",
    b"1E+308",
    b"\"\"",
    b"<>",
    b"NOT ",
    b"TABLE ",
    b"COLUMN ",
    b"FUNCTION f = (a) => ",
    b"((((((((",
    b"))))))))",
    b"@",
];

const KINDS: [ExprKind; 5] = [
    ExprKind::Expression,
    ExprKind::Measure,
    ExprKind::CalculatedColumn,
    ExprKind::CalculatedTable,
    ExprKind::RowFilter,
];

/// `format_dax` never panics, and never finds its own result changed or not idempotent (it then
/// says `internal error`).
fn formats(text: &str) {
    for opts in [
        FormatOptions::default(),
        FormatOptions {
            max_width: 20,
            indent: 2,
            ..FormatOptions::default()
        },
        FormatOptions {
            style: bicraft_dax::format::Style::Formula,
            ..FormatOptions::default()
        },
        FormatOptions {
            max_width: 20,
            indent: 2,
            style: bicraft_dax::format::Style::Formula,
        },
    ] {
        if let Err(e) = format_dax(text, &opts) {
            assert!(!e.starts_with("internal error"), "{e}: {text:?}");
        }
    }
}

#[test]
fn dax_expression() {
    let seeds: Vec<Vec<u8>> = corpus()
        .into_iter()
        .filter(|(role, _)| role != "query")
        .map(|(_, e)| e.into_bytes())
        .collect();
    let model = model();
    smoke::run("dax_expression", &seeds, DAX_DICT, 40000, |data| {
        let text = String::from_utf8_lossy(data);
        let _ = parse_expression(&text);
        let _ = validate(&text, &Context::default());
        formats(&text);
        let ctx = Context {
            model: Some(&model),
            table: Some("Sales"),
        };
        let _ = validate_as(&text, &ctx, KINDS[data.len() % KINDS.len()]);
    });
}

#[test]
fn dax_query() {
    let seeds: Vec<Vec<u8>> = corpus()
        .into_iter()
        .filter(|(role, _)| role == "query")
        .map(|(_, e)| e.into_bytes())
        .collect();
    let model = model();
    smoke::run("dax_query", &seeds, DAX_DICT, 30000, |data| {
        let text = String::from_utf8_lossy(data);
        let _ = parse_query(&text);
        let _ = validate_query(&text, &Context::default());
        formats(&text);
        let ctx = Context {
            model: Some(&model),
            table: None,
        };
        let _ = validate_query(&text, &ctx);
    });
}

/// Long expressions whose check took a time growing with the square of their size (minutes for
/// the first): each stays within the budget of the mutated inputs.
#[test]
fn long_expressions() {
    let many = |n: usize, f: &dyn Fn(usize) -> String| -> String { (0..n).map(f).collect() };
    let inputs = [
        (
            "SWITCH",
            format!(
                "SWITCH([Customer Count], {}0)",
                many(40_000, &|i| format!("{i}, \"a\", "))
            ),
        ),
        (
            "variables",
            format!(
                "{} RETURN v0",
                many(80_000, &|i| format!("VAR v{i} = v{} ", i / 2))
            ),
        ),
        (
            "diagnostics on one line",
            format!("COALESCE({}1)", many(80_000, &|_| "Nope[x], ".into())),
        ),
        (
            "columns of a row",
            format!(
                "COUNTROWS(ROW({}\"z\", 1))",
                many(80_000, &|i| format!("\"k{i}\", 1, "))
            ),
        ),
    ];
    let model = model();
    for (name, text) in inputs {
        let ctx = Context {
            model: Some(&model),
            ..Context::default()
        };
        for kind in [ExprKind::Measure, ExprKind::CalculatedTable] {
            let what = format!("{name}: {} bytes", text.len());
            smoke::in_time(&what, || validate_as(&text, &ctx, kind));
        }
    }
}

/// Queries of thousands of definitions, each reading the one before: the names are looked for at once.
#[test]
fn long_queries() {
    let many = |n: usize, f: &dyn Fn(usize) -> String| -> String { (0..n).map(f).collect() };
    let model = model();
    let ctx = Context {
        model: Some(&model),
        ..Context::default()
    };
    let inputs = [
        (
            "measures",
            format!(
                "DEFINE {} EVALUATE ROW(\"a\", [m0])",
                many(12_000, &|i| format!("MEASURE Customer[m{i}] = [m{}] + 1 ", i + 1))
            ),
        ),
        (
            "functions",
            format!(
                "DEFINE {} EVALUATE {{f0(1)}}",
                many(6_000, &|i| format!("FUNCTION f{i} = (x) => f{}(x) + 1 ", i + 1))
            ),
        ),
        (
            "variables",
            format!(
                "DEFINE {} EVALUATE {{v0}}",
                many(12_000, &|i| format!("VAR v{i} = v{} + 1 ", i + 1))
            ),
        ),
        (
            "columns",
            format!(
                "EVALUATE SELECTCOLUMNS(Customer, {}\"z\", 1) ORDER BY [c1]",
                many(20_000, &|i| format!("\"c{i}\", Customer[Name] & {i}, "))
            ),
        ),
    ];
    for (name, text) in inputs {
        let what = format!("{name}: {} bytes", text.len());
        smoke::in_time(&what, || validate_query(&text, &ctx));
    }
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
