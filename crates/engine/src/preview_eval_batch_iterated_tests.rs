//! Sums made row by row in cells that see several days (last year, a year to date, a running total), in the plan by blocks
//! (`preview_eval_batch_lists_iterated.rs`): one reading of the rows for each, and drawn questions beside the general evaluator.
//! Role: check query (test)

use serde_json::json;

use super::super::once_tests::Rng;
use super::super::periods_tests::shop_of;
use super::super::same_tests::agree;
use super::super::set_storage_engine;
use super::super::storage::batch_lists::iterated::{COUNTED, LISTED};
use crate::Session;
use crate::tempdir::TempDir;

const PERIODS: [&str; 6] = [
    "CALCULATE({x}, SAMEPERIODLASTYEAR(Cal[Day]))",
    "TOTALYTD({x}, Cal[Day])",
    "CALCULATE({x}, DATESINPERIOD(Cal[Day], MAX(Cal[Day]), -45, DAY))",
    "CALCULATE({x}, FILTER(ALLSELECTED(Cal), Cal[Day] <= MAX(Cal[Day])))",
    "(VAR last = MAX(Cal[Day]) RETURN CALCULATE({x}, FILTER(ALL(Cal), Cal[Day] <= last)))",
    "DIVIDE({x}, CALCULATE({x}, DATEADD(Cal[Day], -1, MONTH)))",
];

const OF: [&str; 13] = [
    "AVERAGEX(Sale, Sale[Units] + Sale[Kind])",
    "SUMX(Sale, Sale[Units] * 1.1)",
    "SUMX(Sale, Sale[Price] * Sale[Units])",
    "SUMX(Sale, Sale[Units] * RELATED(Cal[Month]))",
    "AVERAGEX(Sale, Sale[Price] - Sale[Units])",
    "SUMX(Sale, IF(Sale[Units] > 2, Sale[Price], Sale[Units]))",
    "SUMX(Sale, IF(Sale[Units] > 2, Sale[Price]))",
    "SUMX(Sale, DIVIDE(Sale[Price], Sale[Units]))",
    "COUNTX(Sale, DIVIDE(Sale[Price], Sale[Units]))",
    "MINX(Sale, Sale[Price] * Sale[Units])",
    "MAXX(Sale, Sale[Price] * Sale[Units])",
    "SUMX(FILTER(Sale, Sale[Price] * Sale[Units] > 9), Sale[Price] * Sale[Units])",
    "SUMX(Sale, IFERROR(VALUE(RIGHT(Sale[Units] & \"\", 1)), 0) * Sale[Price])",
];

/// The answer of `q`, held to that of the general evaluator.
fn asked(s: &mut Session, q: &str) {
    let p = json!({"query": q, "max_rows": 10_000});
    set_storage_engine(false);
    let want = s.execute("dax.evaluate", &p);
    set_storage_engine(true);
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let got = s.execute("dax.evaluate", &p);
    assert!(want.is_ok(), "{q}: {want:?}");
    assert!(agree(&want, &got, true, 1.0), "{q}\n{want:?}\n{got:?}");
}

/// Every form over every period is made by the store's scan, and not from lists of rows.
#[test]
fn sums_by_row_over_other_days_are_one_scan() {
    let dir = TempDir::new("engine-iterated");
    let mut s = shop_of(&dir, 12_000);
    for by in ["Cal[Year]", "Cal[Period], Sale[Kind]"] {
        // (the last, whose function of texts no scan of numbers makes, is asked list by list)
        for x in OF.iter().take(12) {
            for period in PERIODS {
                let before = LISTED.with(std::cell::Cell::get);
                let v = period.replace("{x}", x);
                asked(
                    &mut s,
                    &format!("EVALUATE SUMMARIZECOLUMNS({by}, \"v\", {v}) ORDER BY {by}"),
                );
                assert!(LISTED.with(std::cell::Cell::get) > before, "{by}: {v}");
            }
        }
    }
}

/// Products of columns of few values are made from how often these come together, not from the rows; others from the rows.
#[test]
fn products_of_few_values_over_other_days_are_counted_first() {
    let dir = TempDir::new("engine-iterated");
    let mut s = shop_of(&dir, 12_000);
    for (counted, x) in [
        (true, "SUMX(Sale, Sale[Units] * RELATED(Cal[Month]))"),
        (true, "AVERAGEX(Sale, Sale[Units] + Sale[Kind])"),
        (false, "SUMX(Sale, IF(Sale[Units] > 2, Sale[Price], Sale[Units]))"),
    ] {
        for period in PERIODS {
            let before = COUNTED.with(std::cell::Cell::get);
            let v = period.replace("{x}", x);
            asked(
                &mut s,
                &format!("EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"v\", {v}) ORDER BY Cal[Year]"),
            );
            assert_eq!(COUNTED.with(std::cell::Cell::get) > before, counted, "{v}");
        }
    }
}

/// Drawn: the same forms, periods one in another, groups, slicers and a value beside that has no period.
#[test]
fn drawn_sums_by_row_over_other_days_are_the_evaluators() {
    let dir = TempDir::new("engine-iterated");
    let mut s = shop_of(&dir, 12_000);
    let var = |name: &str, or: u64| {
        let v = bicraft_env::var(name).ok().and_then(|v| v.parse().ok());
        v.unwrap_or(or)
    };
    let mut r = Rng(var("BICRAFT_FUZZ_SEED", 0x1178_0001));
    let before = LISTED.with(std::cell::Cell::get);
    let cases = var("BICRAFT_FUZZ_CASES", 80);
    for _ in 0..cases {
        let by = r.pick(&[
            "Cal[Day]",
            "Cal[Period]",
            "Cal[Month]",
            "Cal[Year]",
            "Sale[Kind]",
            "Cal[Year], Sale[Kind]",
            "Cal[Period], Sale[Kind]",
        ]);
        let days = r.pick(&[
            "",
            "",
            "TREATAS({2021}, Cal[Year]), ",
            "TREATAS({202102, 202107}, Cal[Period]), ",
        ]);
        let kinds = r.pick(&["", "", "TREATAS({1, 2}, Sale[Kind]), "]);
        let mut shown = Vec::new();
        for i in 0..1 + r.below(3) {
            let mut x = r.pick(&OF).to_string();
            for _ in 0..r.below(3) {
                x = match r.below(8) {
                    0 => format!("CALCULATE({x}, Sale[Kind] IN {{0, 2}})"),
                    1 => format!("CALCULATE({x}, KEEPFILTERS(Sale[Units] > 2))"),
                    _ => r.pick(&PERIODS).replace("{x}", &x),
                };
            }
            shown.push(format!("\"v{i}\", {x}"));
        }
        asked(
            &mut s,
            &format!(
                "EVALUATE SUMMARIZECOLUMNS({by}, {days}{kinds}{}) ORDER BY {by}",
                shown.join(", ")
            ),
        );
    }
    let made = LISTED.with(std::cell::Cell::get) - before;
    println!("made of one scan: {made}");
    assert!(cases < 80 || made > 40, "{made}");
}
