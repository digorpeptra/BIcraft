//! The answers G866 told wrong, each by its smallest question.

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::same_tests::{Few, all_answers, run, session};
use crate::Session;

/// The value of `dax` in `s`, the same whichever way it is answered.
fn value(s: &mut Session, dax: &str) -> Value {
    let q = match dax.starts_with("DEFINE") {
        true => dax.to_string(),
        false => format!("EVALUATE ROW(\"x\", {dax})"),
    };
    let told = all_answers(s, &q).into_iter().map(|(way, a)| {
        let a = a.unwrap_or_else(|e| panic!("{way} {q}: {e}"));
        (way, a["results"][0]["rows"][0]["[x]"].clone())
    });
    let told: Vec<(String, Value)> = told.collect();
    for (way, v) in &told {
        assert_eq!(*v, told[0].1, "{way} {q}");
    }
    told[0].1.clone()
}

/// A blank date plus a number is a date, as those of the other rows: it was that number.
#[test]
fn a_blank_date_plus_a_number_is_a_date() {
    let mut d = Few::new();
    for (qty, date) in [(1, Some(45_000.0)), (2, None)] {
        let date = date.map_or(CellValue::Null, CellValue::DateTime);
        let amount = CellValue::Decimal(7_500);
        d.row(
            "Sales",
            &[("Qty", CellValue::Int(qty)), ("Ship", date), ("Amount", amount)],
        );
    }
    let mut s = session(&d.0);
    let last = "CALCULATE(MAX(Sales[Ship]), Sales[Qty] = 2)";
    for (dax, want) in [
        (format!("{last} + 1"), json!("1899-12-31T00:00:00")),
        (format!("2 + {last}"), json!("1900-01-01T00:00:00")),
        (format!("{last} - 1"), json!("1899-12-29T00:00:00")),
        (
            format!("VAR d = {last} RETURN d + 1"),
            json!("1899-12-31T00:00:00"),
        ),
        (
            "MINX(Sales, Sales[Ship] + 1)".into(),
            json!("1899-12-31T00:00:00"),
        ),
        (
            "MAXX(Sales, Sales[Ship] + 1)".into(),
            json!("2023-03-16T00:00:00"),
        ),
        // an amount moves it too; taken from an amount it leaves a decimal number, not a Currency
        (format!("CURRENCY(1.5) + {last}"), json!("1899-12-31T12:00:00")),
        (
            format!("ROUND((SUM(Sales[Amount]) - {last}) / 7, 9)"),
            json!(0.214285714),
        ),
        // (no date without a number, and an interval is a number)
        (format!("ISBLANK({last} + BLANK())"), json!(true)),
        (format!("3 - {last}"), json!(3.0)),
    ] {
        assert_eq!(value(&mut s, &dax), want, "{dax}");
    }
}

/// `SEARCH` and `CONTAINSSTRING` find a half-width voiced kana, two characters, as its full-width one, at
/// its place in the text as written; `FIND` does not.
#[test]
fn a_half_width_voiced_kana_is_found_as_its_full_width_one() {
    let mut s = session(&Few::new().0);
    for (dax, want) in [
        ("SEARCH(\"ガ\", \"xｶﾞy\", 1, -1)", json!(2)),
        ("SEARCH(\"ｶﾞ\", \"xガy\", 1, -1)", json!(2)),
        ("SEARCH(\"パy\", \"ｶﾞﾊﾟy\", 1, -1)", json!(3)),
        ("SEARCH(\"ヴ\", \"ｳﾞ\", 1, -1)", json!(1)),
        ("SEARCH(\"y\", \"ｶﾞｶﾞy\", 1, -1)", json!(5)),
        ("SEARCH(\"ガ*y\", \"xｶﾞｶﾞy\", 3, -1)", json!(4)),
        ("SEARCH(\"カ\", \"ｶﾞ\", 1, -1)", json!(-1)),
        ("CONTAINSSTRING(\"xｶﾞy\", \"が\")", json!(true)),
        ("FIND(\"ガ\", \"xｶﾞy\", 1, -1)", json!(-1)),
    ] {
        assert_eq!(value(&mut s, dax), want, "{dax}");
    }
}

/// `ALLSELECTED` inside an iterator restores the iterator's rows and the visual's filters, in a visual as in a
/// DAX query: it restored the visual's filters alone there.
#[test]
fn allselected_inside_an_iterator_is_the_same_in_a_visual() {
    let mut d = Few::new();
    for (id, name) in [(1, "a"), (2, "b"), (3, "c")] {
        let name = CellValue::Text(name.into());
        d.row("Prod", &[("Id", CellValue::Int(id)), ("Name", name)]);
        d.row(
            "Sales",
            &[("Prod", CellValue::Int(id)), ("Qty", CellValue::Int(id * 10))],
        );
    }
    let mut s = session(&d.0);
    let dax = "SUMX(VALUES(Prod[Name]), CALCULATE([Units], ALLSELECTED(Prod[Name])))";
    let p = json!({"table": "Sales", "name": "Each", "expression": dax});
    run(&mut s, "measure.add", p);
    let q =
        "EVALUATE SUMMARIZECOLUMNS(Prod[Name], TREATAS({1, 2}, Prod[Id]), \"x\", [Each]) ORDER BY Prod[Name]";
    let asked = run(&mut s, "dax.evaluate", json!({"query": q}));
    let asked: Vec<Value> = asked["results"][0]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| json!([r["Prod[Name]"], r["[x]"]]))
        .collect();
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
               "fields": [{"role": "Values", "field": "Prod[Name]"}, {"role": "Values", "field": "[Each]"}]}),
    )["visual"]
        .clone();
    let p = json!({"page": "Main", "visual": v, "field": "Prod[Id]", "op": "<=", "value": 2});
    run(&mut s, "visual.filter", p);
    super::same_tests::inject(&s, &d.0);
    let r = run(&mut s, "visual.rows", json!({"page": "Main", "visual": v}));
    assert_eq!(r["data"]["rows"], json!(asked), "{asked:?}");
}

/// The table a function of the model reads is the model's, whatever variable of the query has its name: the
/// variable was read in its place.
#[test]
fn a_querys_variable_is_not_the_table_a_function_reads() {
    let mut d = Few::new();
    for _ in 0..5 {
        d.row("Sales", &[("Qty", CellValue::Int(3))]);
    }
    let mut s = session(&d.0);
    let f = json!({"name": "HowMany", "expression": "() => COUNTROWS(Sales)"});
    run(&mut s, "function.add", f);
    for (dax, want) in [
        ("DEFINE VAR Sales = {1, 2} EVALUATE ROW(\"x\", HowMany())", 5),
        (
            "DEFINE VAR Sales = {1, 2} EVALUATE ROW(\"x\", HowMany() * 10 + COUNTROWS(Sales))",
            52,
        ),
        (
            "DEFINE VAR Sales = {1, 2} VAR Two = COUNTROWS(Sales) EVALUATE ROW(\"x\", HowMany() * 10 + Two)",
            52,
        ),
        (
            "DEFINE VAR Sales = {1, 2} EVALUATE ROW(\"x\", VAR Sales = {7} RETURN HowMany() * 10 + COUNTROWS(Sales))",
            51,
        ),
    ] {
        assert_eq!(value(&mut s, dax), json!(want), "{dax}");
    }
}

/// `BLANK()` beside a decimal number leaves it one: without a fraction it passed for a whole number, so an
/// amount taken from it was a Currency and lost its digits past the fourth.
#[test]
fn a_blank_written_out_leaves_a_decimal_number_decimal() {
    let mut d = Few::new();
    for (amount, weight) in [(15_000, 3.0), (27_776, 4.0)] {
        let (amount, weight) = (CellValue::Decimal(amount), CellValue::Real(weight));
        d.row(
            "Sales",
            &[("Qty", CellValue::Int(1)), ("Amount", amount), ("Weight", weight)],
        );
    }
    let mut s = session(&d.0);
    let want = value(&mut s, "ROUND((7.0 - 4.2776) / 7, 9)");
    for dax in [
        "SUM(Sales[Weight]) - BLANK() / 2 - SUM(Sales[Amount])",
        "SUM(Sales[Weight]) + BLANK() - SUM(Sales[Amount])",
        "BLANK() + SUM(Sales[Weight]) - SUM(Sales[Amount])",
    ] {
        let got = value(&mut s, &format!("ROUND(({dax}) / 7, 9)"));
        assert_eq!(got, want, "{dax}");
    }
}
