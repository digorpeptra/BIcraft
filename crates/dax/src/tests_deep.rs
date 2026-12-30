//! The deepest expressions that are read, by all that reads them, on a small stack: what calls itself for each level ends the
//! program there. Those deeper are refused in words.

use bicraft_model::{Column, DataType, Measure, SemanticModel, Table};

use crate::rename::{Renamer, Site};
use crate::*;

fn model(measure: &str) -> SemanticModel {
    let column = |name: &str| Column {
        name: name.into(),
        data_type: DataType::Double,
        ..Default::default()
    };
    let measures = [("M", "SUM(T[k])"), ("Deep", measure)].map(|(name, e)| Measure {
        name: name.into(),
        expression: e.into(),
        ..Default::default()
    });
    SemanticModel {
        name: "m".into(),
        tables: vec![Table {
            name: "T".into(),
            columns: vec![column("k"), column("g")],
            measures: measures.into(),
            ..Default::default()
        }],
        ..Default::default()
    }
}

/// Everything that reads the text of an expression; whether it is one.
fn read(text: &str) -> bool {
    let (tree, _) = parse_expression(text);
    let m = model(text);
    for kind in [
        ExprKind::Measure,
        ExprKind::CalculatedColumn,
        ExprKind::CalculatedTable,
    ] {
        let ctx = Context {
            model: Some(&m),
            table: Some("T"),
        };
        let _ = validate_as(text, &ctx, kind);
    }
    let _ = parse_query(&format!("DEFINE VAR x = {text} EVALUATE ROW(\"a\", {text})"));
    let _ = format::format(text, &format::FormatOptions::default());
    let measure = deps::ObjectRef::Measure {
        table: "T".into(),
        name: "M".into(),
    };
    let renamer = Renamer::new(&m);
    let _ = renamer.rewrite(text, Site::default(), &measure, "N");
    let _ = renamer.references(text, Site::default());
    let _ = deps::dependencies(&m);
    let _ = visual_calc::check(text, &["M"], "own");
    let _ = udf::parse_function(&format!("(x) => {text}"));
    let _ = udf::validate_function("F", &format!("(x) => {text}"), Some(&m));
    let _ = udf::inline_calls(text, &m);
    let _ = udf_names::call_spans(text, "F");
    let _ = tree.clone() == tree;
    let _ = format!("{tree:?}");
    let _ = serde_json::to_string(&tree);
    tree.is_some()
}

#[test]
fn the_deepest_expressions_are_read_on_a_small_stack() {
    let deepest = || {
        for (open, core, close) in [
            ("(", "[M]", ")"),
            ("(1 + 1 + 1 + ", "[M]", ")"),
            ("(", "[M]", " + 1 + 1)"),
            ("- ", "[M]", ""),
            ("NOT ", "TRUE()", ""),
            ("IF([M] > 1, ", "[M]", ", 2)"),
            ("SUMX(FILTER(T, T[k] > 1), ", "T[k]", ")"),
            ("COUNTROWS(FILTER(T, ", "TRUE()", " > 1))"),
            ("CALCULATE(", "[M]", ", T[k] = 1)"),
            ("CALCULATE(SUM(T[k]), T[k] = ", "1", ")"),
            ("VAR a = 1 RETURN ", "a", ""),
            ("VAR a = (", "1", ") RETURN a"),
            ("ADDCOLUMNS(", "T", ", \"x\", 1)"),
            ("{(", "1", ", 2)}"),
            ("SWITCH(TRUE(), T[k] IN {1, 2}, ", "1", ")"),
        ] {
            let mut deepest = 0;
            for n in (1..=140).rev() {
                if read(&format!("{}{core}{}", open.repeat(n), close.repeat(n))) {
                    deepest = n;
                    break;
                }
            }
            assert!(deepest > 20, "{open}: {deepest}");
        }
        for (first, next) in [("1", " + 1"), ("\"a\"", " & \"a\""), ("TRUE()", " && [M] > 1")] {
            assert!(read(&format!("{first}{}", next.repeat(20_000))));
        }
    };
    let thread = std::thread::Builder::new().stack_size(512 << 10);
    thread.spawn(deepest).unwrap().join().unwrap();
}

#[test]
fn measures_deep_in_deep_measures_are_checked_on_a_small_stack() {
    let checked = || {
        for (open, close) in [
            ("(", ")"),
            ("SUMX(T, ", ")"),
            ("VAR a = (", ") RETURN a"),
            ("IF(TRUE(), 1, ", ")"),
        ] {
            let mut m = model("1");
            for i in 0..300 {
                let below = if i == 0 {
                    "M".to_string()
                } else {
                    format!("L{}", i - 1)
                };
                let levels = if i % 2 == 0 { 60 } else { 10 };
                let expression = format!("{}[{below}]{}", open.repeat(levels), close.repeat(levels));
                m.tables[0].measures.push(Measure {
                    name: format!("L{i}"),
                    expression,
                    ..Default::default()
                });
            }
            let ctx = Context {
                model: Some(&m),
                table: Some("T"),
            };
            for i in [0, 1, 5, 40, 299] {
                assert!(validate_as(&format!("[L{i}] + 1"), &ctx, ExprKind::Measure).valid);
            }
            assert!(deps::cycles_of(&deps::dependencies(&m)).is_empty());
        }
    };
    let thread = std::thread::Builder::new().stack_size(512 << 10);
    thread.spawn(checked).unwrap().join().unwrap();
}
