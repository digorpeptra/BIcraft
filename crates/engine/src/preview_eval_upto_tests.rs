//! Measures that asked the store once for each cell and now read it once for them all: conditions up to a value
//! of the cell ([`super::storage::cells::periods::upto`], G804), ranks among kept members and the members ahead
//! ([`super::storage::cells::ahead`], G805), blanks counted beside the rows. The random comparisons are in
//! `preview_eval_same_tests.rs`; here each shape has to take its path, and to ask for little.

use serde_json::{Value, json};

use super::periods_tests::shop_of;
use super::same_tests::agree;
use super::set_storage_engine;
use crate::Session;
use crate::tempdir::TempDir;

/// The answer to `q`, that of the general evaluator, and what it asked of the store.
fn asked(s: &mut Session, q: &str) -> Vec<Value> {
    set_storage_engine(false);
    let want = s.execute("dax.evaluate", &json!({"query": q, "max_rows": 10_000}));
    set_storage_engine(true);
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let got = s.execute("dax.evaluate", &json!({"query": q, "max_rows": 10_000}));
    assert!(want.is_ok(), "{q}: {want:?}");
    assert!(agree(&want, &got, true, 1.0), "{q}\n{want:?}\n{got:?}");
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let detail = s.execute(
        "dax.evaluate",
        &json!({"query": q, "max_rows": 10_000, "detail": true}),
    );
    let detail = detail.unwrap();
    detail["detail"]["requests"].as_array().unwrap().clone()
}

/// The scans of the sales among `requests`.
fn scans(requests: &[Value]) -> usize {
    let read = |r: &&Value| r["table"] == "Sale" && r["rows_scanned"].as_u64().unwrap_or(0) > 0;
    requests.iter().filter(read).count()
}

/// The sum of each month is added up from the scan by day that its running total needs.
#[test]
fn a_running_total_and_its_months_share_a_scan() {
    let dir = TempDir::new("engine-upto-share");
    let mut s = shop_of(&dir, 6000);
    for (define, total) in [
        ("", "SUM(Sale[Units]) / 1000"),
        // (under a filter of the measure's own, the same in every cell)
        (
            "DEFINE MEASURE Sale[Kept] = CALCULATE(SUM(Sale[Units]) / 1000, Sale[Kind] = 1) ",
            "[Kept]",
        ),
    ] {
        let q = format!(
            "{define}EVALUATE SUMMARIZECOLUMNS(Cal[Period], \"plain\", {total}, \"v\", VAR last = MAX(Cal[Day]) \
             RETURN CALCULATE({total}, FILTER(ALL(Cal), Cal[Day] <= last))) ORDER BY Cal[Period]"
        );
        let requests = asked(&mut s, &q);
        assert_eq!(scans(&requests), 1, "{q}: {requests:#?}");
    }
    // by day in one year, beside days before it
    let q = "EVALUATE SUMMARIZECOLUMNS(Cal[Day], TREATAS({2021}, Cal[Year]), \"plain\", SUM(Sale[Units]), \"v\", \
             CALCULATE(SUM(Sale[Units]), DATESINPERIOD(Cal[Day], MAX(Cal[Day]), -30, DAY))) ORDER BY Cal[Day]";
    let requests = asked(&mut s, q);
    assert_eq!(scans(&requests), 1, "{q}: {requests:#?}");
}

#[test]
fn rows_and_blanks_are_counted_by_one_scan() {
    let dir = TempDir::new("engine-blanks");
    let mut s = shop_of(&dir, 6000);
    for blanks in ["COUNTBLANK(Sale[Units])", "COUNT(Sale[Units])"] {
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS(Sale[Kind], \"n\", COUNTROWS(Sale), \"b\", {blanks}) ORDER BY Sale[Kind]"
        );
        let requests = asked(&mut s, &q);
        assert_eq!(scans(&requests), 1, "{q}: {requests:#?}");
    }
}
