//! A chart whose wider group cannot be computed draws nothing in its place, and says so; a chart asks one question
//! more at most for it, none when its rows add up to it (G1170).

use serde_json::{Value, json};

use super::super::general::batch::refuse_after;
use super::super::grid_tests::{add, run};
use super::super::said_tests::{asked, fields, named, refusals};
use crate::Session;

/// A combo beside a legend, a waterfall with a breakdown and a donut, of the value `m`.
fn charts(s: &mut Session, m: &str) -> Vec<String> {
    let axis = ("Category", "Product[Category]");
    let mut out = Vec::new();
    for (ty, of) in [
        (
            "lineStackedColumnComboChart",
            vec![axis, ("Series", "Sales[Region]"), ("Y", "[Units]"), ("Y2", m)],
        ),
        (
            "waterfallChart",
            vec![axis, ("Breakdown", "Sales[Region]"), ("Y", m)],
        ),
        ("donutChart", vec![axis, ("Y", m)]),
    ] {
        out.push(add(s, "Main", ty, fields(&of)));
    }
    out
}

/// The questions that the data of `v` asks.
fn questions(s: &Session, v: &str) -> u64 {
    refuse_after(Some((1000, refusals()[0].clone())));
    let d = asked(s, v);
    assert_eq!(d["status"], "ok", "{d}");
    1000 - refuse_after(None).expect("fewer than a thousand questions")
}

#[test]
fn a_chart_asks_one_question_more_only_where_its_rows_do_not_add_up() {
    let mut s = named(400);
    let (sums, counts) = (charts(&mut s, "Sum(Sales[Qty])"), charts(&mut s, "[Products]"));
    for (sum, count) in sums.iter().zip(&counts) {
        let (a, b) = (asked(&s, sum), asked(&s, count));
        assert!(a["subtotals"].is_null(), "{a}");
        assert_eq!(b["subtotals"][0]["columns"], 0, "{b}");
        assert_eq!(questions(&s, count), questions(&s, sum) + 1);
    }
    // a combo without a legend, and a waterfall without a breakdown, ask nothing more
    let plain = [
        fields(&[
            ("Category", "Product[Category]"),
            ("Y", "[Units]"),
            ("Y2", "[Products]"),
        ]),
        fields(&[("Category", "Product[Category]"), ("Y", "[Products]")]),
    ];
    for (ty, f) in ["lineStackedColumnComboChart", "waterfallChart"]
        .into_iter()
        .zip(plain)
    {
        let v = add(&mut s, "Main", ty, f);
        assert!(asked(&s, &v)["subtotals"].is_null(), "{ty}");
    }
}

#[test]
fn a_wider_value_that_is_not_computed_is_not_the_sum_of_the_rows() {
    let mut s = named(400);
    let mut missing = 0;
    for v in charts(&mut s, "[Products]") {
        let whole = asked(&s, &v);
        let asked_in_all = questions(&s, &v);
        for why in refusals() {
            for n in 0..asked_in_all {
                refuse_after(Some((n, why.clone())));
                let got = asked(&s, &v);
                refuse_after(None);
                if got["status"] != "ok" || got == whole {
                    continue;
                }
                let columns = got["columns"].as_array().unwrap();
                let marked = columns.iter().any(|c| c["total_missing"].is_array());
                assert!(got["subtotals"].is_null() && marked, "{got}");
                assert_eq!(got["cut_short"][0]["what"], "totals", "{got}");
                missing += 1;
            }
        }
    }
    assert!(missing >= 3, "{missing}");
}

/// The value of a visual calculation on the line is that of the axis alone, and a percentage of the total too.
#[test]
fn a_calculation_and_a_share_on_the_line_are_those_of_the_axis_alone() {
    let mut s = named(400);
    let of = [
        ("Category", "Product[Category]"),
        ("Series", "Sales[Region]"),
        ("Y", "[Units]"),
        ("Y2", "[Units]"),
    ];
    let shared = add(&mut s, "Main", "lineStackedColumnComboChart", fields(&of));
    let p =
        json!({"page": "Main", "visual": shared, "role": "Y2", "index": 0, "as": "percent_of_grand_total"});
    run(&mut s, "visual.show_value_as", p);
    let d = asked(&s, &shared);
    let rows = d["subtotals"][0]["data"]
        .as_array()
        .unwrap_or_else(|| panic!("{d}"));
    let sum: f64 = rows.iter().filter_map(|r| r[3].as_f64()).sum();
    assert!(rows.len() > 1 && (sum - 1.0).abs() < 1e-9, "{sum} {d}");
    let v = add(&mut s, "Main", "lineStackedColumnComboChart", fields(&of));
    let p = json!({"page": "Main", "visual": v, "name": "Twice", "expression": "[Units] * 2", "role": "Y2"});
    run(&mut s, "visual.calculation.add", p);
    let d = asked(&s, &v);
    let rows = d["subtotals"][0]["data"]
        .as_array()
        .unwrap_or_else(|| panic!("{d}"));
    let twice = |r: &Value| r[4].as_f64() == r[2].as_f64().map(|x| x * 2.0) && r[2].is_number();
    assert!(!rows.is_empty() && rows.iter().all(twice), "{d}");
}
