//! The groups past those that a pie, a donut, a funnel, a treemap or a ribbon chart is given are one part more, its value asked
//! of the engine (`preview_rest.rs`).

use serde_json::{Value, json};

use super::grid_tests::{add, run};
use super::said_tests::{asked, fields};
use crate::Session;

/// 1,500 customers of two lines each, bought by one of 40 sellers, in three years.
fn bought() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Bought"}));
    let rows = "SELECTCOLUMNS(GENERATESERIES(0, 2999), \"Customer\", \"C\" & FORMAT(MOD([Value], 1500), \"0000\"), \
                \"Seller\", \"S\" & MOD([Value] * 7, 40), \"Year\", 2023 + MOD([Value], 3), \"Kind\", IF(MOD([Value], 2) = 0, \"a\", \"b\"), \
                \"Amount\", 1 + MOD([Value] * 31, 97))";
    let made = json!({"source_type": "calculated", "expression": rows});
    run(&mut s, "table.add", json!({"name": "T", "partition": made}));
    for (name, e) in [
        ("Total", "SUM(T[Amount])"),
        ("Sellers", "DISTINCTCOUNT(T[Seller])"),
        ("Mean", "AVERAGE(T[Amount])"),
    ] {
        let of = json!({"table": "T", "name": name, "expression": e});
        run(&mut s, "measure.add", of);
    }
    run(&mut s, "report.new", json!({}));
    let first = s.report.as_ref().unwrap().pages[0].name.clone();
    run(
        &mut s,
        "page.rename",
        json!({"page": first, "display_name": "Main"}),
    );
    s
}

/// What DAX gives for `value` over every group but those of `d`'s rows, `Customer` at the place `at`.
fn but(s: &mut Session, d: &Value, at: usize, value: &str, more: &str) -> f64 {
    let given: Vec<String> = d["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r[at].to_string())
        .collect();
    let query = format!(
        "EVALUATE ROW(\"x\", CALCULATE({value}, NOT T[Customer] IN {{{}}}{more}))",
        given.join(", ")
    );
    let r = run(s, "dax.evaluate", json!({"query": query}));
    let row = r["results"][0]["rows"][0].as_object().unwrap();
    row.values().next().unwrap().as_f64().unwrap()
}

fn close(a: &Value, b: f64) -> bool {
    a.as_f64()
        .is_some_and(|a| (a - b).abs() < 1e-9 * b.abs().max(1.0))
}

#[test]
fn the_groups_past_those_given_are_one_part_of_the_whole() {
    let mut s = bought();
    for kind in ["pieChart", "donutChart", "funnel", "treemap", "waterfallChart"] {
        let (role, value) = match kind {
            "treemap" => ("Group", "Values"),
            _ => ("Category", "Y"),
        };
        for (name, adds) in [("[Total]", true), ("[Sellers]", false), ("[Mean]", false)] {
            let v = add(
                &mut s,
                "Main",
                kind,
                fields(&[(role, "T[Customer]"), (value, name)]),
            );
            let d = asked(&s, &v);
            let rest = &d["rest"];
            let given = d["rows"].as_array().unwrap().len() as u64;
            assert!(d["truncated"] == true && given < 1500, "{kind} {name}: {d}");
            assert_eq!(rest["rows"].as_u64(), Some(1500 - given), "{kind} {name}: {rest}");
            assert_eq!(rest["adds"][1], adds, "{kind} {name}");
            let want = but(&mut s, &d, 0, name, "");
            assert!(close(&rest["data"][0][1], want), "{kind} {name} {want}: {rest}");
        }
    }
    // all there: nothing is left
    let v = add(
        &mut s,
        "Main",
        "pieChart",
        fields(&[("Category", "T[Seller]"), ("Y", "[Total]")]),
    );
    assert!(asked(&s, &v)["rest"].is_null());
    // a chart whose rows are read as one scrolls has none
    let v = add(
        &mut s,
        "Main",
        "clusteredColumnChart",
        fields(&[("Category", "T[Customer]"), ("Y", "[Total]")]),
    );
    assert!(asked(&s, &v)["rest"].is_null());
}

/// A ribbon chart has whole categories, and one more with the others of each series.
#[test]
fn a_ribbon_chart_has_the_others_of_each_series() {
    let mut s = bought();
    let of = [
        ("Category", "T[Customer]"),
        ("Series", "T[Year]"),
        ("Y", "[Sellers]"),
    ];
    let v = add(&mut s, "Main", "ribbonChart", fields(&of));
    let d = asked(&s, &v);
    let rest = &d["rest"];
    let rows = d["rows"].as_array().unwrap();
    // (each customer has one year or two: the last one given has all of its own)
    let last = rows.last().unwrap()[0].as_str().unwrap();
    let years = run(
        &mut s,
        "dax.evaluate",
        json!({"query": format!("EVALUATE ROW(\"n\", CALCULATE(DISTINCTCOUNT(T[Year]), T[Customer] = \"{last}\"))")}),
    );
    let years = years["results"][0]["rows"][0]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap()
        .as_u64();
    let given = rows.iter().filter(|r| r[0] == last).count() as u64;
    assert_eq!(Some(given), years, "{last}");
    assert_eq!(rest["data"].as_array().unwrap().len(), 3, "{rest}");
    for r in rest["data"].as_array().unwrap() {
        let want = but(&mut s, &d, 0, "[Sellers]", &format!(", T[Year] = {}", r[1]));
        assert!(r[0].is_null() && close(&r[2], want), "{want}: {r}");
    }
}

/// A matrix without rows is given a row for each of its columns, as many as it draws.
#[test]
fn a_matrix_of_columns_alone_has_all_it_draws() {
    let mut s = bought();
    let v = add(
        &mut s,
        "Main",
        "pivotTable",
        fields(&[("Columns", "T[Customer]"), ("Values", "[Total]")]),
    );
    let d = asked(&s, &v);
    assert_eq!(d["rows"].as_array().unwrap().len(), 1500, "{}", d["truncated"]);
    assert_eq!(d["truncated"], false);
}
