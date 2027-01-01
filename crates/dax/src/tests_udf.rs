//! The model's user-defined functions: signatures, definitions, call sites, inline expansion.

use bicraft_model::{Column, DataType, Measure, SemanticModel, Table};
use serde_json::json;

use crate::udf::{call_cycle, compose, inline_calls, param, parse_function, validate_function};
use crate::udf_names::{call_spans, parameter_spans, rename_parameter};
use crate::{Context, Severity, validate};

fn model() -> SemanticModel {
    let col = |n: &str, t| Column {
        name: n.into(),
        data_type: t,
        ..Default::default()
    };
    let mut m = SemanticModel {
        name: "Test".into(),
        tables: vec![Table {
            name: "Sales".into(),
            columns: vec![col("Amount", DataType::Double), col("Qty", DataType::Int64)],
            measures: vec![Measure {
                name: "Total".into(),
                expression: "SUM(Sales[Amount])".into(),
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    };
    m.extra.insert(
        "functions".into(),
        json!([
            {"name": "AddTax", "expression": "(amount : NUMERIC, taxRate : NUMERIC = 0.1) => amount * (1 + taxRate)"},
            {"name": "RowsOf", "expression": "(t : TABLE EXPR) => COUNTROWS(t)"},
            {"name": "SumOf", "expression": "(c : COLUMNREF) => SUM(c)"},
            {"name": "Twice", "expression": "(m : MEASUREREF) => m * 2"},
            {"name": "Local.Nested", "expression": "(x) => AddTax(x) + 1"},
            {"name": "CountAll", "expression": "(t : TABLEREF) => COUNTROWS(ALL(t))"},
            {"name": "OnCal", "expression": "(k : CALENDARREF) => NAMEOF(k)"},
            {"name": "Named", "expression": "(r : ANYREF) => NAMEOF(r)"},
        ]),
    );
    if let Some(t) = m.tables.first_mut() {
        t.extra.insert("calendars".into(), json!([{"name": "Fiscal"}]));
    }
    m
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
    v.diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.code)
        .collect()
}

#[test]
fn parses_a_signature_with_the_effective_types_and_modes() {
    let s =
        parse_function("( amount : NUMERIC, t : TABLE EXPR, c : COLUMNREF, x, y = 2 ) => amount").unwrap();
    type Row<'a> = (&'a str, &'a str, Option<&'a str>, &'a str, Option<&'a str>);
    let p: Vec<Row<'_>> = s
        .params
        .iter()
        .map(|p| {
            (
                p.name.as_str(),
                p.kind.as_str(),
                p.subtype.as_deref(),
                p.mode.as_str(),
                p.default.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        p,
        [
            ("amount", "SCALAR", Some("NUMERIC"), "VAL", None),
            ("t", "TABLE", None, "EXPR", None),
            ("c", "COLUMNREF", None, "EXPR", None),
            ("x", "ANYVAL", None, "VAL", None),
            ("y", "ANYVAL", None, "VAL", Some("2")),
        ]
    );
    assert_eq!(s.body, "amount");
    assert_eq!(s.min_args(), 4);
    assert!(parse_function("amount * 2").is_err());
    assert!(parse_function("(x) =>").is_err());
}

#[test]
fn composes_a_signature_from_parts() {
    let p = vec![
        param("amount", Some("scalar"), Some("numeric"), Some("val"), None).unwrap(),
        param("rate", None, None, None, Some("0.1")).unwrap(),
    ];
    assert_eq!(
        compose(&p, " amount * (1 + rate) "),
        "(amount : SCALAR NUMERIC VAL, rate = 0.1) => amount * (1 + rate)"
    );
    assert!(param("x", Some("number"), None, None, None).is_err());
}

#[test]
fn validates_a_definition_against_the_model_with_positions_on_the_expression() {
    let m = model();
    assert!(validate_function("F", "(x : NUMERIC) => x + [Total]", Some(&m)).valid);
    let v = validate_function("F", "(x) => x + [Nope]", Some(&m));
    assert!(!v.valid);
    let d = v
        .diagnostics
        .iter()
        .find(|d| d.code == "unknown-reference")
        .unwrap();
    assert_eq!((d.line, d.column), (1, 12));
    // a built-in name, a bad hint, a self call
    assert!(!validate_function("SUM", "() => 1", Some(&m)).valid);
    assert!(!validate_function("F", "(x : NUMBER) => x", Some(&m)).valid);
    assert!(!validate_function("F", "(x) => F(x)", Some(&m)).valid);
}

#[test]
fn finds_cycles_through_other_model_functions() {
    let mut m = model();
    m.extra.insert(
        "functions".into(),
        json!([{"name": "A", "expression": "(x) => B(x)"}, {"name": "B", "expression": "(x) => x"}]),
    );
    assert_eq!(
        call_cycle(&m, "B", "(x) => A(x)"),
        Some(vec!["B".into(), "A".into(), "B".into()])
    );
    assert_eq!(call_cycle(&m, "B", "(x) => x + 1"), None);
}

#[test]
fn checks_call_sites_arity_and_argument_kinds() {
    assert!(codes("AddTax([Total])").is_empty());
    assert!(codes("AddTax([Total], 0.2)").is_empty());
    assert!(codes("Local.Nested(1)").is_empty());
    assert_eq!(codes("AddTax()"), ["wrong-argument-count"]);
    assert_eq!(codes("AddTax(1, 2, 3)"), ["wrong-argument-count"]);
    assert_eq!(codes("AddTax(Sales)"), ["argument-type"]);
    assert_eq!(codes("RowsOf(1)"), ["argument-type"]);
    assert!(codes("RowsOf(FILTER(Sales, Sales[Qty] > 1))").is_empty());
    assert!(codes("SumOf(Sales[Amount])").is_empty());
    assert_eq!(codes("SumOf([Total])"), ["argument-type"]);
    assert!(codes("Twice([Total])").is_empty());
    assert_eq!(codes("Twice(Sales[Amount])"), ["argument-type"]);
    // a variable may hold anything: not checked
    assert!(codes("VAR t = Sales RETURN RowsOf(t)").is_empty());
}

/// G97: a reference parameter takes a reference of its kind written as such, never an
/// expression, whatever the expression returns.
#[test]
fn reference_parameters_take_only_references_of_their_kind() {
    for (call, ok) in [
        // ColumnRef: a column, not a measure, a table, a calendar or an expression
        ("SumOf(Sales[Amount])", true),
        ("SumOf([Qty])", true),
        ("SumOf(Sales[Amount] * 2)", false),
        ("SumOf(IF(TRUE(), Sales[Amount]))", false),
        ("SumOf(SELECTEDVALUE(Sales[Amount]))", false),
        ("SumOf(AddTax(1))", false),
        ("SumOf(Sales)", false),
        ("SumOf(Fiscal)", false),
        // MeasureRef: a measure only
        ("Twice([Total])", true),
        ("Twice(Sales[Total])", true),
        ("Twice(CALCULATE([Total]))", false),
        ("Twice(1)", false),
        ("Twice(Sales)", false),
        // TableRef: a table name, not a table expression
        ("CountAll(Sales)", true),
        ("CountAll('Sales')", true),
        ("CountAll(FILTER(Sales, Sales[Qty] > 1))", false),
        ("CountAll(CALCULATETABLE(Sales))", false),
        ("CountAll({1})", false),
        ("CountAll(Sales[Amount])", false),
        // CalendarRef: a calendar of the model
        ("OnCal(Fiscal)", true),
        ("OnCal(Sales)", false),
        ("OnCal(Sales[Amount])", false),
        // AnyRef: any of the four, never an expression
        ("Named(Sales[Amount])", true),
        ("Named([Total])", true),
        ("Named(Sales)", true),
        ("Named(Fiscal)", true),
        ("Named(IF(TRUE(), Sales[Amount]))", false),
        ("Named(FILTER(Sales, TRUE()))", false),
        ("Named(\"x\")", false),
        // a variable holds a value; whether AnyRef takes one is not settled
        ("VAR c = 1 RETURN SumOf(c)", false),
        ("VAR t = Sales RETURN CountAll(t)", false),
        ("VAR c = 1 RETURN Named(c)", true),
    ] {
        let got = codes(call);
        if ok {
            assert!(got.is_empty(), "{call}: {got:?}");
        } else {
            assert_eq!(got, ["argument-type"], "{call}");
        }
    }
}

#[test]
fn a_refused_reference_says_what_the_parameter_takes_and_what_it_got() {
    let m = model();
    let v = validate(
        "SumOf(IF(TRUE(), Sales[Amount]))",
        &Context {
            model: Some(&m),
            table: Some("Sales"),
        },
    );
    let d = v.diagnostics.first().unwrap();
    assert!(d.message.contains("`c`"), "{}", d.message);
    assert!(d.message.contains("column reference"), "{}", d.message);
    assert!(d.message.contains("expression"), "{}", d.message);
}

#[test]
fn reference_parameters_are_parsed_as_expr_and_refuse_val() {
    let s = parse_function(
        "(a : AnyRef, k : CalendarRef, c : columnref, m : MEASUREREF EXPR, t : TableRef) => 1",
    )
    .unwrap();
    let kinds: Vec<(&str, &str)> = s
        .params
        .iter()
        .map(|p| (p.kind.as_str(), p.mode.as_str()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("ANYREF", "EXPR"),
            ("CALENDARREF", "EXPR"),
            ("COLUMNREF", "EXPR"),
            ("MEASUREREF", "EXPR"),
            ("TABLEREF", "EXPR"),
        ]
    );
    let m = model();
    assert!(validate_function("F", "(c : COLUMNREF) => CALCULATE(SUM(c), ALL(c))", Some(&m)).valid);
    for bad in [
        "(c : COLUMNREF VAL) => 1",
        "(c : COLUMNREF INT64) => 1",
        "(c : COLUMNREFS) => 1",
    ] {
        assert!(!validate_function("F", bad, Some(&m)).valid, "{bad}");
    }
}

/// (code, is an error, the text it is on) of each diagnostic of a query against [`model`].
fn query_diags(query: &str) -> Vec<(&'static str, bool, String)> {
    let m = model();
    let v = crate::validate_query(
        query,
        &Context {
            model: Some(&m),
            table: None,
        },
    );
    v.diagnostics
        .iter()
        .map(|d| {
            (
                d.code,
                d.severity == Severity::Error,
                query[d.span.start..d.span.end].to_string(),
            )
        })
        .collect()
}

/// G97: the arguments of a query's own `DEFINE FUNCTION` are checked as the model functions' are,
/// each problem on its argument, and the query's function hides the model's.
#[test]
fn a_querys_own_functions_check_their_arguments() {
    let q = |call: &str| {
        format!(
            "DEFINE FUNCTION F = (c : COLUMNREF, n : NUMERIC = 1) => SUM(c) * n\n\
             FUNCTION SumOf = (n : NUMERIC) => n\nEVALUATE {{{call}}}"
        )
    };
    assert_eq!(query_diags(&q("F(Sales[Amount], 2) + SumOf(1)")), []);
    assert_eq!(
        query_diags(&q("F([Total] + 1)")),
        [("argument-type", true, "[Total] + 1".to_string())]
    );
    assert_eq!(
        query_diags(&q("F(Sales[Amount], Sales)")),
        [("argument-type", true, "Sales".to_string())]
    );
    assert_eq!(query_diags(&q("F()")).len(), 1);
}

/// G97: inside a body, a parameter passed on to a reference parameter must be one itself, of the
/// same kind.
#[test]
fn a_parameter_passed_on_keeps_its_kind() {
    let m = model();
    let check = |def: &str| -> Vec<(&'static str, String)> {
        validate_function("Outer", def, Some(&m))
            .diagnostics
            .iter()
            .map(|d| (d.code, def[d.span.start..d.span.end].to_string()))
            .collect()
    };
    for ok in [
        "(x : COLUMNREF) => SumOf(x)",
        "(x : ANYREF) => SumOf(x)",
        "(x : EXPR) => SumOf(x)",
        "(x : COLUMNREF) => Named(x)",
        "(x) => AddTax(x)",
    ] {
        assert_eq!(check(ok), [], "{ok}");
    }
    for bad in [
        "(x : MEASUREREF) => SumOf(x)",
        "(x) => SumOf(x)",
        "(x : NUMERIC) => Named(x)",
    ] {
        assert!(
            check(bad).contains(&("argument-type", "x".to_string())),
            "{bad}: {:?}",
            check(bad)
        );
    }
}

/// G97: Learn: an `expr` argument is checked where the body names the parameter, a default only
/// when it is used, and a default cannot refer to an optional parameter.
#[test]
fn unused_lazy_arguments_and_defaults_are_checked_as_documented() {
    let q = |def: &str, call: &str| format!("DEFINE FUNCTION F = {def}\nEVALUATE {{{call}}}");
    // never used by the body: said, not refused
    let unused = query_diags(&q("(c : COLUMNREF) => 1", "F([Total])"));
    assert_eq!(unused, [("argument-type", false, "[Total]".to_string())]);
    // a wrong default matters to the calls that leave the argument out only
    let def = "(n, c : COLUMNREF = [Total]) => SUM(c) * n";
    assert_eq!(query_diags(&q(def, "F(1, Sales[Amount])")), []);
    assert_eq!(
        query_diags(&q(def, "F(1)")),
        [("argument-type", true, "F(1)".to_string())]
    );
    // a reference parameter left empty has nothing to refer to
    assert_eq!(
        query_diags(&q("(c : COLUMNREF, n) => SUM(c) * n", "F(, 1)")),
        [("argument-type", true, "F(, 1)".to_string())]
    );
    assert!(query_diags(&q("(a = 1, b = a) => a + b", "F()")).contains(&(
        "default-uses-parameter",
        true,
        "a".to_string()
    )));
}

#[test]
fn inlines_calls_val_as_variables_expr_as_text() {
    let m = model();
    assert_eq!(inline_calls("SUM(Sales[Amount])", &m).unwrap(), None);
    let out = inline_calls("AddTax([Total])", &m).unwrap().unwrap();
    assert_eq!(
        out,
        "(VAR __udf1_0 = ([Total])\nVAR __udf1_1 = (0.1)\nRETURN (__udf1_0 * (1 + __udf1_1)))"
    );
    let out = inline_calls("SumOf(Sales[Amount]) + Twice([Total])", &m)
        .unwrap()
        .unwrap();
    assert_eq!(out, "(SUM(Sales[Amount])) + ([Total] * 2)");
    // a function calling a function: expanded until none is left, and it validates
    let out = inline_calls("Local.Nested(2)", &m).unwrap().unwrap();
    assert!(!out.to_ascii_lowercase().contains("addtax"), "{out}");
    let v = validate(
        &out,
        &Context {
            model: Some(&m),
            table: Some("Sales"),
        },
    );
    assert!(v.valid, "{out}: {:?}", v.diagnostics);
    // mismatched calls and recursion are errors, not panics
    assert!(inline_calls("AddTax(1, 2, 3)", &m).is_err());
    let mut r = model();
    r.extra.insert(
        "functions".into(),
        json!([{"name": "Loop", "expression": "(x) => Loop(x)"}]),
    );
    assert!(inline_calls("Loop(1)", &r).is_err());
}

/// G97: a parameter's references are its declaration and its uses, not a variable that hides it,
/// a string, a column or a table of its name; its rename follows them all.
#[test]
fn a_parameter_is_found_and_renamed_where_it_stands() {
    let m = model();
    let def =
        "(t : TABLEREF, n = 1) => /* t */ COUNTROWS(T) + SUMX(t, t[t] * n) + (VAR t = 2 RETURN t) & \"t\"";
    let at: Vec<&str> = parameter_spans(def, "t", Some(&m))
        .unwrap()
        .iter()
        .map(|s| &def[s.start..s.end])
        .collect();
    assert_eq!(at, ["t", "T", "t", "t"]);
    let (out, uses) = rename_parameter(def, "T", "tbl", Some(&m)).unwrap();
    assert_eq!(uses, 3);
    assert_eq!(
        out,
        "(tbl : TABLEREF, n = 1) => /* t */ COUNTROWS(tbl) + SUMX(tbl, tbl[t] * n) + (VAR t = 2 RETURN t) & \"t\""
    );
    // a name that already means something, or cannot be one
    let def = "(a, b) => VAR v = a RETURN v * COUNTROWS(Sales) + b";
    for bad in ["b", "B", "v", "Sales", "var", "x y", "1x", "a.b", ""] {
        assert!(rename_parameter(def, "a", bad, Some(&m)).is_err(), "{bad}");
    }
    assert!(rename_parameter(def, "c", "d", Some(&m)).is_err());
    assert!(rename_parameter("(a => ", "a", "d", Some(&m)).is_err());
    // the letter case alone
    assert!(
        rename_parameter(def, "a", "A", Some(&m))
            .unwrap()
            .0
            .starts_with("(A, b) => VAR v = A ")
    );
}

#[test]
fn calls_are_found_by_name_outside_strings_and_comments() {
    let text = "AddTax(1) + addtax (2) /* AddTax(3) */ & \"AddTax(4)\" + AddTax";
    let at: Vec<usize> = call_spans(text, "ADDTAX").iter().map(|s| s.start).collect();
    assert_eq!(at, [0, 12]);
}

/// G97: a variable that has a parameter's name keeps its own value, from its definition to the
/// end of its block, wherever the block stands; before and after it the name is the parameter.
#[test]
fn a_variable_hides_a_parameter_in_the_expansion() {
    let mut m = model();
    m.extra.insert(
        "functions".into(),
        json!([
            {"name": "Hid", "expression": "(t) => VAR t = 2 RETURN t"},
            {"name": "Own", "expression": "(t) => VAR t = t + 1 RETURN t"},
            {"name": "PerRow", "expression": "(t) => SUMX(Sales, VAR t = Sales[Qty] RETURN t) + t"},
            {"name": "Lazy", "expression": "(t : SCALAR EXPR) => (VAR T = 2 RETURN 't') + t"},
            {"name": "Deep", "expression": "(t) => VAR a = t RETURN VAR t = a RETURN Hid(t)"},
            {"name": "Tab", "expression": "(Sales : TABLE EXPR) => SUM(Sales[Qty]) + COUNTROWS(Sales)"},
        ]),
    );
    let out = |text: &str| inline_calls(text, &m).unwrap().unwrap();
    assert_eq!(out("Hid(7)"), "(VAR __udf1_0 = (7)\nRETURN (VAR t = 2 RETURN t))");
    assert_eq!(
        out("Own(7)"),
        "(VAR __udf1_0 = (7)\nRETURN (VAR t = __udf1_0 + 1 RETURN t))"
    );
    assert_eq!(
        out("PerRow(7)"),
        "(VAR __udf1_0 = (7)\nRETURN (SUMX(Sales, VAR t = Sales[Qty] RETURN t) + __udf1_0))"
    );
    assert_eq!(out("Lazy(7)"), "((VAR T = 2 RETURN 't') + (7))");
    assert_eq!(
        out("Deep(7)"),
        "(VAR __udf1_0 = (7)\nRETURN (VAR a = __udf1_0 RETURN VAR t = a RETURN (VAR __udf2_0 = (t)\nRETURN (VAR t = 2 RETURN t))))"
    );
    // a table of that name wins over the parameter in `Sales[Qty]`, as the binder reads it
    assert_eq!(out("Tab({1})"), "(SUM(Sales[Qty]) + COUNTROWS(({1})))");
}

/// G97: the text of a lazy argument means what it means at the call, whatever variables the body
/// defines; and the body's names mean the model's objects, whatever variables the caller has.
#[test]
fn an_expansion_captures_no_name() {
    let mut m = model();
    m.extra.insert(
        "functions".into(),
        json!([
            {"name": "Plus", "expression": "(x : SCALAR EXPR) => VAR t = 2 RETURN t * 10 + x"},
            {"name": "Both", "expression": "(x : SCALAR EXPR) => VAR t = 2 VAR u = 3 RETURN Plus(x) + t + u"},
            {"name": "Rows", "expression": "() => COUNTROWS(Sales)"},
            {"name": "Via", "expression": "(x) => Rows() + x"},
            {"name": "Dflt", "expression": "(b = a + 1, a) => a * b"},
        ]),
    );
    let out = |text: &str| inline_calls(text, &m).unwrap().unwrap();
    assert_eq!(
        out("VAR t = 5 RETURN Plus(t)"),
        "VAR t = 5 RETURN (VAR __udf1_v0 = 2 RETURN __udf1_v0 * 10 + t)"
    );
    assert_eq!(
        out("VAR t = 5 RETURN Both(t)"),
        "VAR t = 5 RETURN (VAR __udf1_v0 = 2 VAR u = 3 RETURN (VAR __udf2_v0 = 2 RETURN __udf2_v0 * 10 + t) + __udf1_v0 + u)"
    );
    // the caller's variable `Sales` is not the table the function counts
    assert_eq!(
        out("VAR Sales = 1 RETURN Rows() + 'Sales'"),
        "VAR __udfv0_Sales = 1 RETURN (COUNTROWS(Sales)) + __udfv0_Sales"
    );
    assert_eq!(
        out("VAR Sales = 1 RETURN Via(Sales)"),
        "VAR __udfv1_Sales = 1 RETURN (VAR __udf1_0 = (__udfv1_Sales)\nRETURN ((COUNTROWS(Sales)) + __udf1_0))"
    );
    // a default reads a parameter without a default, given before or after it
    assert_eq!(
        out("Dflt(, 3)"),
        "(VAR __udf1_1 = (3)\nVAR __udf1_0 = (__udf1_1 + 1)\nRETURN (__udf1_1 * __udf1_0))"
    );
}

/// G97: a variable that hides a parameter is checked as the variable it is.
#[test]
fn a_variable_that_hides_a_parameter_is_checked_as_a_variable() {
    let m = model();
    let v = |def: &str| validate_function("F", def, Some(&m));
    assert!(v("(c : COLUMNREF) => SUM(c)").valid);
    assert!(!v("(c : COLUMNREF) => VAR c = 1 RETURN SUM(c)").valid);
    // an argument of a parameter the body never reads is only warned about
    let mut h = model();
    h.extra.insert(
        "functions".into(),
        json!([{"name": "Unread", "expression": "(c : COLUMNREF) => VAR c = 1 RETURN c"}]),
    );
    let v = validate(
        "Unread([Total])",
        &Context {
            model: Some(&h),
            table: None,
        },
    );
    assert!(v.valid, "{:?}", v.diagnostics);
    assert!(v.diagnostics.iter().any(|d| d.code == "argument-type"));
}

/// Two functions that both call the two below them have as many paths as doubled at each level: each is read once.
#[test]
fn a_cycle_is_looked_for_in_each_function_once() {
    let mut m = model();
    let mut all = vec![
        json!({"name": "A0", "expression": "(x) => x"}),
        json!({"name": "B0", "expression": "(x) => x"}),
    ];
    for i in 1..60 {
        let below = i - 1;
        for n in ["A", "B"] {
            all.push(
                json!({"name": format!("{n}{i}"), "expression": format!("(x) => A{below}(x) + B{below}(x)")}),
            );
        }
    }
    m.extra.insert("functions".into(), json!(all));
    assert_eq!(call_cycle(&m, "Top", "(x) => A59(x) + B59(x)"), None);
    // a cycle as long as they are is found
    let cycle = call_cycle(&m, "A0", "(x) => A59(x)").unwrap();
    assert_eq!(
        (cycle.len(), cycle.first(), cycle.last()),
        (61, Some(&"A0".into()), Some(&"A0".into()))
    );
}
