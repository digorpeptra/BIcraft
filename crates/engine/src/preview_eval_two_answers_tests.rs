//! Questions that had one answer by one way and another by the next: the general evaluator, the engine as it is and the plan
//! by blocks give one.

use serde_json::{Value, json};

use super::super::same_tests::{Answer, plain, reference, session, several, view_as_reader};
use super::super::storage_fuzz::Rng;
use super::super::storage_tests::evaluate;
use super::coverage_tests::model as coverage;
use super::tests::by_blocks;
use crate::Session;

/// The answers of the general evaluator, of the engine as it is and of the plan.
fn three_ways(s: &mut Session, q: &str) -> [Answer; 3] {
    [reference(s, q), evaluate(s, q, true), by_blocks(s, q).0]
}

/// The model of these commands.
fn made(steps: &[(&str, Value)]) -> Session {
    let mut s = Session::new();
    for (id, p) in steps {
        s.execute(id, p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    }
    s
}

/// `name` with the columns `cols`, whose rows are M values.
fn table(name: &str, cols: &[(&str, &str)], rows: &[&str]) -> Vec<(&'static str, Value)> {
    let names: Vec<String> = cols.iter().map(|(c, _)| format!("\"{c}\"")).collect();
    let rows: Vec<String> = rows.iter().map(|r| format!("{{{r}}}")).collect();
    let m = format!("#table({{{}}}, {{{}}})", names.join(", "), rows.join(", "));
    let mut steps = vec![(
        "table.add",
        json!({"name": name, "partition": {"source_type": "m", "expression": m}}),
    )];
    steps.extend(
        cols.iter()
            .map(|(c, ty)| ("column.add", json!({"table": name, "name": c, "data_type": ty}))),
    );
    steps
}

/// What `EVALUATE ROW("a", x)` gives by each way, which are to give one.
fn one_value(s: &mut Session, x: &str) -> Value {
    let q = format!("EVALUATE ROW(\"a\", {x})");
    let [a, b, c] = three_ways(s, &q).map(|a| a.unwrap()["results"][0]["rows"][0]["[a]"].clone());
    assert_eq!(a, b, "the engine as it is, {x}");
    assert_eq!(a, c, "the plan by blocks, {x}");
    a
}

/// The wider type of an amount and a whole number is an amount: it has four decimals, whichever of the two a row takes.
#[test]
fn the_lesser_and_the_greater_of_an_amount_and_a_whole_number_are_amounts() {
    let mut steps = vec![("model.new", json!({"name": "Amounts"}))];
    let cols = [("g", "string"), ("c", "decimal"), ("n", "int64"), ("x", "double")];
    let rows = [
        "\"a\", 1, 3, 0.5",
        "\"a\", 1, 0, 0.5",
        "\"a\", -4, 0, 0.5",
        "\"b\", null, 1, 0.5",
    ];
    steps.extend(table("T", &cols, &rows));
    let mut s = made(&steps);
    for (x, want) in [
        ("CALCULATE(AVERAGEX(T, MAX(T[c], 0)), T[g] = \"a\")", 0.6667),
        ("CALCULATE(AVERAGEX(T, MAX(0, T[c])), T[g] = \"a\")", 0.6667),
        ("CALCULATE(AVERAGEX(T, MAX(T[c], T[n])), T[g] = \"a\")", 1.3333),
        ("CALCULATE(AVERAGEX(T, MIN(T[c], 1)), T[g] = \"a\")", -0.6667),
        (
            "CALCULATE(AVERAGEX(T, VAR m = MAX(T[c], 0) RETURN m), T[g] = \"a\")",
            0.6667,
        ),
        ("MAXX(T, MAX(T[c], 0) / 7)", 0.1429),
        ("MAX(SUM(T[c]), 1) / 7", 0.1429),
        // (a blank amount is one too)
        ("CALCULATE(MAX(SUM(T[c]), 1), T[g] = \"b\") / 7", 0.1429),
    ] {
        assert_eq!(one_value(&mut s, x), json!(want), "{x}");
    }
    // a decimal number beside an amount makes a decimal number
    for x in [
        "CALCULATE(AVERAGEX(T, MAX(T[c], 0.0)), T[g] = \"a\")",
        "CALCULATE(AVERAGEX(T, MAX(T[c], T[x] - 0.5)), T[g] = \"a\")",
    ] {
        let v = one_value(&mut s, x).as_f64().unwrap();
        assert!((v - 2.0 / 3.0).abs() < 1e-12, "{x}: {v}");
    }
}

/// The rows of a table that filter it are in it, whether they lead to a row of a table related one to one or not.
#[test]
fn a_table_that_filters_itself_keeps_every_row_it_has() {
    let mut steps = vec![("model.new", json!({"name": "Pairs"}))];
    steps.extend(table(
        "Prod",
        &[("Id", "int64"), ("Cat", "string")],
        &["1, \"a\"", "2, \"b\"", "3, null"],
    ));
    steps.extend(table(
        "Info",
        &[("Id", "int64"), ("Grade", "int64")],
        &["1, 1", "2, 1", "7, 5", "8, 6"],
    ));
    steps.push((
        "relationship.add",
        json!({"from": "Info[Id]", "to": "Prod[Id]", "from_cardinality": "one", "to_cardinality": "one"}),
    ));
    let mut s = made(&steps);
    for (x, want) in [
        ("CALCULATE(COUNTROWS(Info), Info)", 4),
        ("CALCULATE(SUM(Info[Grade]), FILTER(Info, TRUE()))", 13),
        ("CALCULATE(COUNTROWS(Info), FILTER(Info, Info[Grade] > 1))", 2),
        (
            "CALCULATE(CALCULATE(COUNTROWS(Info), KEEPFILTERS(Info)), Info)",
            4,
        ),
        ("CALCULATE(CALCULATE(COUNTROWS(Info), ALL(Info[Grade])), Info)", 4),
        (
            "SUMX(CALCULATETABLE(SUMMARIZECOLUMNS(Info[Grade], \"n\", COUNTROWS(Info)), Info), [n])",
            4,
        ),
        ("CALCULATE(CALCULATE(COUNTROWS(Info), VALUES(Info[Id])), Info)", 4),
        // the row of grade 1 without its identifier is still that of the first product
        (
            "CALCULATE(CALCULATE(COUNTROWS(Info), ALL(Info[Id])), FILTER(Info, Info[Id] = 1))",
            1,
        ),
        // each row turned into filters
        ("SUMX(Info, CALCULATE(SUM(Info[Grade])))", 13),
        // what filters the other table still filters this one, and the products are those the rows lead to
        ("CALCULATE(COUNTROWS(Info), Info, Prod)", 2),
        ("CALCULATE(COUNTROWS(Info), Info, Prod[Cat] = \"b\")", 1),
        ("CALCULATE(COUNTROWS(Prod), Info)", 2),
    ] {
        assert_eq!(one_value(&mut s, x), json!(want), "{x}");
    }
}

/// Under roles that hide the blank member of a table while facts of its stay, a table given as a filter keeps these facts, as
/// Desktop does of one written there (`rls_several_roles_keep_a_blank_row_only_for_a_blank_key`), held in a variable or not.
#[test]
fn a_table_filters_alike_in_a_variable_and_written_there() {
    let mut steps = vec![("model.new", json!({"name": "Hidden"}))];
    steps.extend(table(
        "Prod",
        &[("Id", "int64"), ("Name", "string")],
        &["1, \"x\"", "2, \"y\""],
    ));
    steps.extend(table(
        "Sales",
        &[("Prod", "int64"), ("Qty", "int64")],
        &["1, 10", "2, 200", "9, 3000"],
    ));
    steps.push((
        "relationship.add",
        json!({"from": "Sales[Prod]", "to": "Prod[Id]", "cross_filter": "both", "security_filtering": "both"}),
    ));
    for (role, least) in [("First", 100), ("Second", 1000)] {
        steps.push(("role.add", json!({"name": role})));
        steps.push((
            "role.set_filter",
            json!({"role": role, "table": "Sales", "filter_expression": format!("Sales[Qty] > {least}")}),
        ));
    }
    steps.push((
        "view.interact",
        json!({"action": "view_as", "roles": ["First", "Second"]}),
    ));
    let mut s = made(&steps);
    assert_eq!(
        one_value(
            &mut s,
            "COUNTROWS(FILTER(VALUES(Prod[Name]), ISBLANK(Prod[Name])))"
        ),
        Value::Null
    );
    let grouped = |t: &str| format!("SUMX(SUMMARIZECOLUMNS(Prod[Name], {t}, \"@x\", SUM(Sales[Qty])), [@x])");
    for (t, want) in [
        ("VALUES(Prod[Name])", 3200),
        ("FILTER(VALUES(Prod[Name]), TRUE())", 3200),
        ("FILTER(ALL(Prod[Name]), ISBLANK(Prod[Name]))", 3000),
        ("FILTER(VALUES(Prod[Name]), Prod[Name] = \"y\")", 200),
    ] {
        for x in [
            format!("CALCULATE(SUM(Sales[Qty]), {t})"),
            format!("VAR t = {t} RETURN CALCULATE(SUM(Sales[Qty]), t)"),
            format!("CALCULATE(SUM(Sales[Qty]), KEEPFILTERS({t}))"),
            grouped(t),
            format!("VAR t = {t} RETURN {}", grouped("t")),
        ] {
            assert_eq!(one_value(&mut s, &x), json!(want), "{x}");
        }
    }
    // a variable of the query, and what a variable lists elsewhere
    let q = "DEFINE VAR t = VALUES(Prod[Name]) EVALUATE ROW(\"a\", CALCULATE(SUM(Sales[Qty]), t), \"b\", COUNTROWS(FILTER(t, ISBLANK(Prod[Name]))))";
    for a in three_ways(&mut s, q) {
        assert_eq!(
            a.unwrap()["results"][0]["rows"],
            json!([{"[a]": 3200, "[b]": null}])
        );
    }
    let blank = "CALCULATE(SUM(Sales[Qty]), ISBLANK(Prod[Name]))";
    assert_eq!(one_value(&mut s, blank), json!(3000));
}

#[test]
#[ignore = "asks the questions of the file BICRAFT_ASK"]
fn ask() {
    let text = std::fs::read_to_string(std::env::var("BICRAFT_ASK").unwrap()).unwrap();
    let mut s = Session::new();
    for line in text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
    {
        if let Some(m) = line.strip_prefix("seed ") {
            let w: Vec<&str> = m.split(' ').collect();
            let mut r = Rng(w[1].parse().unwrap());
            let d = match w[0] {
                "plain" => plain(&mut r),
                "coverage" => coverage(&mut r),
                "held" => several(&mut r, true),
                _ => several(&mut r, false),
            };
            s = session(&d);
            view_as_reader(&mut s, &d);
            println!("==== {line}");
        } else if let Some(m) = line.strip_prefix("model ") {
            let steps: Vec<(String, Value)> = serde_json::from_str(m).unwrap();
            let steps: Vec<(&str, Value)> = steps.iter().map(|(i, p)| (i.as_str(), p.clone())).collect();
            s = made(&steps);
            println!("==== model");
        } else if let Some(m) = line.strip_prefix("run ") {
            let (id, p) = m.split_once(' ').unwrap();
            println!(
                "  {id}: {:?}",
                s.execute(id, &serde_json::from_str(p).unwrap()).map(|v| v
                    .to_string()
                    .chars()
                    .take(300)
                    .collect::<String>())
            );
        } else {
            println!("\nQ {line}");
            let why = by_blocks(&mut s, line).1;
            for (n, a) in ["general", "as it is", "by blocks"]
                .iter()
                .zip(three_ways(&mut s, line))
            {
                let a = match a {
                    Ok(v) => v["results"][0]["rows"].to_string(),
                    Err(e) => format!("ERROR {e}"),
                };
                println!("  {n:9} {}", a.chars().take(900).collect::<String>());
            }
            if let Some(why) = why {
                println!("  left: {why}");
            }
        }
    }
}
