//! What a visual shows of one aggregation, over several days and under several conditions, is read once by the plan by blocks
//! (`preview_eval_batch_shared.rs`): the scans of the sales counted for each shape, and drawn questions of these shapes beside the
//! general evaluator.
//! Role: check query (test)

use serde_json::{Value, json};

use super::super::once_tests::Rng;
use super::super::periods_tests::shop_of;
use super::super::same_tests::agree;
use super::super::set_storage_engine;
use crate::Session;
use crate::tempdir::TempDir;

/// The answer of `q`, that of the general evaluator, and the requests that read rows of the sales.
fn scans(s: &mut Session, q: &str) -> Vec<Value> {
    let p = json!({"query": q, "max_rows": 10_000});
    set_storage_engine(false);
    let want = s.execute("dax.evaluate", &p);
    set_storage_engine(true);
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let got = s.execute("dax.evaluate", &p);
    assert!(want.is_ok(), "{q}: {want:?}");
    assert!(agree(&want, &got, true, 1.0), "{q}\n{want:?}\n{got:?}");
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let detail = s.execute(
        "dax.evaluate",
        &json!({"query": q, "max_rows": 10_000, "detail": true}),
    );
    let detail = detail.unwrap();
    let requests = detail["detail"]["requests"].as_array().unwrap();
    let read = |r: &&Value| r["table"] == "Sale" && r["rows_scanned"].as_u64().unwrap_or(0) > 0;
    requests.iter().filter(read).cloned().collect()
}

const RUN: &str = "FILTER(ALL(Cal), Cal[Day] <= last)";

/// The shapes of G1058: the evaluator that leaves read the sales as often as told here.
#[test]
fn values_beside_their_periods_and_conditions_are_read_once() {
    let dir = TempDir::new("engine-shared");
    let mut s = shop_of(&dir, 12_000);
    let of = |kind: u32| format!("CALCULATE(SUM(Sale[Units]), Sale[Kind] = {kind})");
    let gap = format!("({} - {})", of(1), of(2));
    let running = |x: &str| format!("VAR last = MAX(Cal[Day]) RETURN CALCULATE({x}, {RUN})");
    for (by, slicer, shown) in [
        // (rows of the calendar, which no one of its columns tells)
        (
            "Cal[Period]",
            "",
            vec![
                "SUM(Sale[Units])".into(),
                "VAR last = MAX(Cal[Day]) RETURN CALCULATE(SUM(Sale[Units]), \
                 FILTER(ALL(Cal), Cal[Day] <= last && Cal[Year] > 2000))"
                    .into(),
            ],
        ),
        (
            "Cal[Period]",
            "",
            vec![
                "SUM(Sale[Units]) / 1000".into(),
                running("SUM(Sale[Units]) / 1000"),
            ],
        ),
        (
            "Cal[Period]",
            "",
            vec!["SUM(Sale[Price])".into(), running("SUM(Sale[Price])")],
        ),
        (
            "Cal[Period]",
            "",
            vec![
                of(1),
                format!("CALCULATE({}, SAMEPERIODLASTYEAR(Cal[Day]))", of(1)),
            ],
        ),
        (
            "Cal[Period]",
            "",
            vec![
                gap.clone(),
                format!("{gap} - CALCULATE({gap}, DATEADD(Cal[Day], -1, MONTH))"),
            ],
        ),
        (
            "Cal[Day]",
            "TREATAS({202103}, Cal[Period]), ",
            vec![
                "SUM(Sale[Units])".into(),
                "TOTALYTD(SUM(Sale[Units]), Cal[Day])".into(),
            ],
        ),
        (
            "Cal[Period]",
            "TREATAS({2021}, Cal[Year]), ",
            vec![
                "SUM(Sale[Units])".into(),
                "CALCULATE(SUM(Sale[Units]), SAMEPERIODLASTYEAR(Cal[Day]))".into(),
            ],
        ),
        ("Cal[Year]", "", vec![of(1), of(2)]),
        ("Cal[Year]", "TREATAS({2021}, Cal[Year]), ", vec![of(1), of(2)]),
        (
            "Cal[Year]",
            "",
            vec![format!("DIVIDE({}, SUM(Sale[Units]))", of(1))],
        ),
    ] {
        let shown: Vec<String> = shown
            .iter()
            .enumerate()
            .map(|(i, x)| format!("\"v{i}\", {x}"))
            .collect();
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS({by}, {slicer}{}) ORDER BY {by}",
            shown.join(", ")
        );
        let made = scans(&mut s, &q);
        assert_eq!(made.len(), 1, "{q}\n{:#?}", made.get(..2));
    }
}

/// A sum of a column without a blank counts the rows it adds.
#[test]
fn rows_beside_a_sum_are_counted_by_the_plan_with_it() {
    let dir = TempDir::new("engine-shared-rows");
    let mut s = shop_of(&dir, 12_000);
    // (a file's columns, which say that they have no blank)
    let path = dir.path().join("shop.pbix");
    s.execute("file.save_as", &json!({"path": path})).unwrap();
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": path})).unwrap();
    let q = "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"n\", COUNTROWS(Sale), \"v\", SUM(Sale[Units])) ORDER BY Cal[Year]";
    assert_eq!(scans(&mut s, q).len(), 1, "{q}");
}

/// Sums, extremes and counts under drawn conditions and periods, side by side under drawn slicers, asked one question after
/// the other without forgetting what was read: a scan made for one must not answer more than it read.
#[test]
fn drawn_periods_and_conditions_agree_with_the_general_evaluator() {
    let var = |name: &str, or: u64| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(or)
    };
    let dir = TempDir::new("engine-shared-drawn");
    let mut s = shop_of(&dir, 12_000);
    let mut r = Rng(var("BICRAFT_FUZZ_SEED", 0x1082_0001));
    for _ in 0..var("BICRAFT_FUZZ_CASES", 80) {
        let by = r.pick(&[
            "Cal[Day]",
            "Cal[Period]",
            "Cal[Month]",
            "Cal[Year]",
            "Sale[Kind]",
            "Cal[Period], Sale[Kind]",
        ]);
        let mut slicers = String::new();
        for slicer in [
            r.pick(&[
                "",
                "",
                "TREATAS({2021}, Cal[Year]), ",
                "TREATAS({202102, 202107}, Cal[Period]), ",
                "TREATAS({202101}, Cal[Period]), ",
            ]),
            r.pick(&[
                "",
                "",
                "",
                "TREATAS({1, 2}, Sale[Kind]), ",
                "TREATAS({0}, Sale[Kind]), ",
            ]),
        ] {
            slicers.push_str(slicer);
        }
        let mut shown = Vec::new();
        for i in 0..2 + r.below(3) {
            let mut x = r
                .pick(&[
                    "SUM(Sale[Units])",
                    "SUM(Sale[Units])",
                    "SUM(Sale[Price])",
                    "COUNTROWS(Sale)",
                    "MAX(Sale[Price])",
                    "AVERAGE(Sale[Units])",
                ])
                .to_string();
            for _ in 0..r.below(3) {
                x = match r.below(9) {
                    0 => format!("CALCULATE({x}, Sale[Kind] = 1)"),
                    1 => format!("CALCULATE({x}, Sale[Kind] IN {{0, 2}})"),
                    2 => format!("CALCULATE({x}, KEEPFILTERS(Sale[Kind] = 2))"),
                    3 => format!("CALCULATE({x}, Sale[Units] > 2)"),
                    4 => format!("CALCULATE({x}, SAMEPERIODLASTYEAR(Cal[Day]))"),
                    5 => format!("TOTALYTD({x}, Cal[Day])"),
                    6 => format!("CALCULATE({x}, DATESINPERIOD(Cal[Day], MAX(Cal[Day]), -20, DAY))"),
                    7 => format!("(VAR last = MAX(Cal[Day]) RETURN CALCULATE({x}, {RUN}))"),
                    _ => format!("CALCULATE({x}, Cal[Year] = 2020)"),
                };
            }
            shown.push(format!("\"v{i}\", {x}"));
        }
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS({by}, {slicers}{}) ORDER BY {by}",
            shown.join(", ")
        );
        let p = json!({"query": q, "max_rows": 10_000});
        set_storage_engine(false);
        let want = s.execute("dax.evaluate", &p);
        set_storage_engine(true);
        let got = s.execute("dax.evaluate", &p);
        assert!(agree(&want, &got, true, 1.0), "{q}\n{want:?}\n{got:?}");
    }
}
