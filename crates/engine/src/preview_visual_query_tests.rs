//! Every visual against the query that says the same: groups, filters and measures crossed with each other, the
//! rows and the figures of both compared (G1328). A visual that disagrees with its own question is wrong whatever is right.
//! Role: check visual query

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::grid_tests::{add, run};
use super::said_tests::{asked, fields};
use crate::Session;

#[path = "preview_visual_query_clicks_tests.rs"]
mod clicks;
#[path = "preview_visual_query_kinds_tests.rs"]
mod kinds;
#[path = "preview_visual_query_live_tests.rs"]
mod live;
#[path = "preview_visual_query_long_tests.rs"]
mod long;
#[path = "preview_visual_query_models_tests.rs"]
mod models;
#[path = "preview_visual_query_one_tests.rs"]
mod one;

/// Columns a visual groups by.
const GROUPS: [&[&str]; 7] = [
    &["Cal[Month]"],
    &["Land[Land]"],
    &["Sales[Kind]"],
    &["Cal[Month]", "Land[Land]"],
    &["Land[Zone]", "Land[Land]"],
    &["Land[Land]", "Sales[Kind]"],
    &["Cal[Month]", "Land[Zone]", "Sales[Kind]"],
];

/// Measures that read the groups shown, those selected, all of them, other dates, or nothing.
const MEASURES: [(&str, &str); 17] = [
    ("Total", "SUM(Sales[Amount])"),
    ("Average", "AVERAGE(Sales[Amount])"),
    ("Kinds", "DISTINCTCOUNT(Sales[Kind])"),
    ("One", "1"),
    ("Plus", "[Total] + 0"),
    ("Share", "DIVIDE([Total], CALCULATE([Total], ALLSELECTED()))"),
    ("Selected", "CALCULATE([Total], ALLSELECTED())"),
    ("Every", "CALCULATE([Total], ALL(Sales))"),
    (
        "Of lands",
        "DIVIDE([Total], CALCULATE([Total], REMOVEFILTERS(Land)))",
    ),
    (
        "Running",
        "CALCULATE([Total], FILTER(ALLSELECTED(Cal), Cal[Day] <= MAX(Cal[Day])))",
    ),
    (
        "Until",
        "CALCULATE([Total], FILTER(ALL(Cal), Cal[Day] <= MAX(Cal[Day])))",
    ),
    ("Year", "TOTALYTD([Total], Cal[Day])"),
    ("Before", "CALCULATE([Total], DATEADD(Cal[Day], -1, MONTH))"),
    ("Rank", "RANKX(ALLSELECTED(Land[Land]), [Total])"),
    ("Twice", "SUMX(VALUES(Land[Land]), [Total] * 2)"),
    ("Zone", "SELECTEDVALUE(Land[Zone], \"many\")"),
    ("Words", "IF(ISBLANK([Total]), \"none\", \"some\")"),
];

/// Measures that read what is selected of one table, which a filter on pairs of columns of two leaves whole (G1487).
const SELECTED: [(&str, &str); 3] = [
    (
        "Of dates",
        "DIVIDE([Total], CALCULATE([Total], ALLSELECTED(Cal)))",
    ),
    ("Chosen lands", "CALCULATE([Total], ALLSELECTED(Land))"),
    ("Chosen months", "COUNTROWS(ALLSELECTED(Cal[Month]))"),
];

/// A number that the nightly run sets (`BICRAFT_FUZZ_CASES`: how many times the cases of the quick check;
/// `BICRAFT_FUZZ_SEED`: the rows, and which cases).
fn asked_for(name: &str) -> Option<usize> {
    bicraft_env::var(name).ok()?.parse().ok()
}

/// Whether the case of the number `of` is compared: one of `step` in the quick check, more and others in the nightly run.
fn is_drawn(of: usize, step: usize) -> bool {
    let times = asked_for("BICRAFT_FUZZ_CASES").unwrap_or(1).max(1);
    (of + asked_for("BICRAFT_FUZZ_SEED").unwrap_or(0)).is_multiple_of((step / times).max(1))
}

/// What the rows are drawn from.
fn seed() -> u32 {
    asked_for("BICRAFT_FUZZ_SEED").map_or(7, |x| x as u32)
}

/// Three months of sales in five lands, one without a sale, some months without one in a land.
fn sold() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Crossed"}));
    run(&mut s, "report.new", json!({"pages": ["Main"]}));
    let (mut cal, mut sales) = (
        String::from("Day,Month\n"),
        String::from("Day,Land,Kind,Amount\n"),
    );
    for m in 1..=3 {
        for d in ["01", "10", "20"] {
            cal += &format!("2024-0{m}-{d},2024-0{m}\n");
        }
    }
    let mut seed = seed();
    let mut next = |n: u32| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (seed >> 16) % n
    };
    for _ in 0..30 {
        let (m, d) = (next(3) + 1, ["01", "10", "20"][next(3) as usize]);
        let (land, kind) = (
            ["DE", "ES", "FR", "IT"][next(4) as usize],
            ["A", "B", "C"][next(3) as usize],
        );
        sales += &format!("2024-0{m}-{d},{land},{kind},{}\n", next(30) + 1);
    }
    let lands = "Land,Zone\nDE,North\nES,South\nFR,South\nIT,South\nNO,North\n";
    for (name, csv) in [("Cal", cal.as_str()), ("Land", lands), ("Sales", sales.as_str())] {
        run(&mut s, "table.import", json!({"name": name, "csv": csv}));
    }
    for (from, to) in [("Sales[Day]", "Cal[Day]"), ("Sales[Land]", "Land[Land]")] {
        run(&mut s, "relationship.add", json!({"from": from, "to": to}));
    }
    for (name, expression) in MEASURES.iter().chain(&SELECTED) {
        let m = json!({"table": "Sales", "name": name, "expression": expression});
        run(&mut s, "measure.add", m);
    }
    s
}

/// The filters of a visual that groups by `by` and shows `measure`: what the visual is given, and the same as a query writes it.
fn filters(by: &[&str], measure: &str) -> Vec<(&'static str, Vec<Value>, Vec<String>)> {
    let by = by.join(", ");
    let above = json!({"field": "[Total]", "op": ">", "value": 30});
    let south = json!({"field": "Land[Zone]", "in": ["South"]});
    let in_south = "TREATAS({\"South\"}, Land[Zone])".to_string();
    let kept = |of: String| format!("FILTER(KEEPFILTERS({of}), [t] > 30)");
    // (a group where the visual shows nothing is not one of those kept: G1181)
    let asked = format!("SUMMARIZECOLUMNS({by}, \"v\", {measure}, \"t\", IGNORE([Total]))");
    let asked_there = format!("CALCULATETABLE({asked}, {in_south})");
    vec![
        ("none", vec![], vec![]),
        ("column", vec![south.clone()], vec![in_south.clone()]),
        ("measure", vec![above.clone()], vec![kept(asked)]),
        ("both", vec![south, above], vec![in_south, kept(asked_there)]),
        (
            "top",
            vec![json!({"field": "Land[Land]", "top": 2, "by": "[Total]"})],
            vec!["TOPN(2, VALUES(Land[Land]), [Total])".into()],
        ),
        (
            "fact",
            vec![json!({"field": "Sales[Kind]", "in": ["A", "B"]})],
            vec!["TREATAS({\"A\", \"B\"}, Sales[Kind])".into()],
        ),
    ]
}

/// Rows in one order, 13 and 13.0 the same figure, a date and its midnight the same day.
fn told<'a>(rows: impl Iterator<Item = Vec<&'a Value>>) -> Vec<String> {
    // (a date is written with its midnight or without)
    let cell = |v: &Value| match v.as_f64() {
        Some(x) => format!("{x:.6}"),
        None => v.to_string().replace("T00:00:00", ""),
    };
    let mut out: Vec<String> = rows
        .map(|r| r.into_iter().map(cell).collect::<Vec<_>>().join(" | "))
        .collect();
    out.sort();
    out
}

#[test]
fn every_visual_has_the_rows_and_the_figures_of_its_query() {
    let mut s = sold();
    let mut wrong = BTreeMap::new();
    for by in GROUPS {
        let (rows, category) = (vec!["Rows"; by.len()], ["Category", "Series"]);
        let mut shapes = vec![
            ("tableEx", vec!["Values"; by.len()], "Values"),
            ("pivotTable", rows, "Values"),
        ];
        if by.len() <= 2 {
            shapes.push(("lineChart", category[..by.len()].to_vec(), "Y"));
            shapes.push(("clusteredColumnChart", category[..by.len()].to_vec(), "Y"));
        }
        for (name, _) in MEASURES.iter().chain(&SELECTED) {
            let measure = format!("[{name}]");
            for (of, given, written) in filters(by, &measure) {
                let mut q = by.iter().map(|c| c.to_string()).collect::<Vec<_>>();
                q.extend(written.iter().cloned());
                q.push(format!("\"v\", {measure}"));
                let q = format!("EVALUATE SUMMARIZECOLUMNS({})", q.join(", "));
                let r = run(&mut s, "dax.evaluate", json!({"query": q}));
                let answer = r["results"][0]["rows"]
                    .as_array()
                    .unwrap_or_else(|| panic!("{r}"));
                let want = told(answer.iter().map(|r| r.as_object().unwrap().values().collect()));
                for (kind, roles, value) in &shapes {
                    let mut f: Vec<(&str, &str)> = roles.iter().copied().zip(by.iter().copied()).collect();
                    f.push((value, &measure));
                    let v = add(&mut s, "Main", kind, fields(&f));
                    for filter in &given {
                        let mut filter = filter.clone();
                        filter["page"] = json!("Main");
                        filter["visual"] = json!(v);
                        run(&mut s, "visual.filter", filter);
                    }
                    // (and as a long table is read, its first rows in order)
                    for first in [None, Some(true)] {
                        super::set_first_rows(first);
                        let d = asked(&s, &v);
                        super::set_first_rows(None);
                        let none = Vec::new();
                        let shown = d["rows"].as_array().unwrap_or(&none);
                        let got = told(shown.iter().map(|r| r.as_array().unwrap().iter().collect()));
                        if got != want {
                            let case = format!("{kind} by {by:?}, filter {of}, {name}, {first:?}");
                            wrong.insert(case, (got, want.clone()));
                        }
                    }
                    run(&mut s, "visual.remove", json!({"page": "Main", "visual": v}));
                }
            }
        }
    }
    let n = wrong.len();
    let some: Vec<_> = wrong.into_iter().take(12).collect();
    assert!(n == 0, "{n} visuals differ from their query: {some:#?}");
}
