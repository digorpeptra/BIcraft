//! Measures that asked the store once for each cell and now read it once for them all: conditions up to a value
//! of the cell ([`super::storage::cells::periods::upto`], G804), ranks among kept members and the members ahead
//! ([`super::storage::cells::ahead`], G805), blanks counted beside the rows. The random comparisons are in
//! `preview_eval_same_tests.rs`; here each shape has to take its path, and to ask for little.

use serde_json::{Value, json};

use super::periods_tests::shop_of;
use super::same_tests::agree;
use super::set_storage_engine;
use super::storage::cells::ahead::ahead_hits;
use super::storage::cells::periods::upto::upto_hits;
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

#[test]
fn a_condition_up_to_a_value_of_the_cell_is_one_scan() {
    let _evaluator = crate::preview::by_evaluator();
    let dir = TempDir::new("engine-upto");
    let mut s = shop_of(&dir, 6000);
    let last = "VAR last = MAX(Cal[Day]) RETURN ";
    for of in [
        "SUM(Sale[Units])",
        "SUM(Sale[Price])",
        "SUM(Sale[Units]) / 1000",
        "MAX(Sale[Price])",
    ] {
        for (vars, filter) in [
            (last, "FILTER(ALL(Cal), Cal[Day] <= last)"),
            (last, "FILTER(ALL(Cal[Day]), last > Cal[Day])"),
            (last, "FILTER(ALLSELECTED(Cal), Cal[Day] <= last)"),
            (
                last,
                "FILTER(ALL(Cal), Cal[Day] <= last && Cal[Day] > EDATE(last, -3))",
            ),
            (
                "",
                "FILTER(ALL(Cal), Cal[Year] = MAX(Cal[Year]) && Cal[Day] <= MAX(Cal[Day]))",
            ),
            (
                "VAR y = MAX(Cal[Year]) VAR m = MAX(Cal[Month]) RETURN ",
                "FILTER(ALL(Cal), Cal[Year] = y - 1 && Cal[Month] = m)",
            ),
            (
                "VAR p = MAX(Cal[Period]) RETURN ",
                "FILTER(ALL(Cal), Cal[Period] <= p)",
            ),
            // (the last day with a sale of the month, a variable of a variable)
            (
                "VAR sold = MAX(Sale[Day]) VAR last = sold - 1 RETURN ",
                "FILTER(ALL(Cal), Cal[Day] <= last)",
            ),
        ] {
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS(Cal[Period], \"plain\", {of}, \"v\", {vars}CALCULATE({of}, {filter})) \
                 ORDER BY Cal[Period]"
            );
            let before = upto_hits();
            let requests = asked(&mut s, &q);
            assert!(upto_hits() > before, "{q}: cell by cell");
            // (24 months: one request for each cell would be more)
            assert!(requests.len() < 20, "{q}: {} requests", requests.len());
        }
    }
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
fn ranks_among_kept_members_and_those_ahead_read_the_members_once() {
    let _evaluator = crate::preview::by_evaluator();
    let dir = TempDir::new("engine-ahead");
    let mut s = shop_of(&dir, 6000);
    let high = "CALCULATE(AVERAGE(Sale[Price]), Sale[Units] > 0)";
    let q = format!(
        "EVALUATE SUMMARIZECOLUMNS(Cal[Period], \"r\", RANKX(FILTER(ALL(Cal[Period]), NOT ISBLANK({high})), {high}, , DESC, SKIP)) \
         ORDER BY Cal[Period]"
    );
    let requests = asked(&mut s, &q);
    assert!(requests.len() < 20, "{q}: {} requests", requests.len());
    for of in ["CALCULATE(SUM(Sale[Units]))", "CALCULATE(SUM(Sale[Price]))"] {
        for ahead in [
            format!("COUNTROWS(FILTER(ALL(Cal[Period]), {of} > me)) + 1"),
            format!("SUMX(FILTER(ALL(Cal[Period]), {of} >= me), {of})"),
            format!("SUMX(FILTER(ALL(Cal[Period]), me > {of} && {high} > 3), {high})"),
        ] {
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS(Cal[Period], \"v\", VAR me = {of} RETURN {ahead}) ORDER BY Cal[Period]"
            );
            let before = ahead_hits();
            asked(&mut s, &q);
            assert!(ahead_hits() > before, "{q}: every member beside every cell");
        }
    }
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

/// A running total read in the period before: one measure over another's days.
#[test]
fn a_running_total_of_the_month_before_is_one_scan() {
    let _evaluator = crate::preview::by_evaluator();
    let dir = TempDir::new("engine-upto-before");
    let mut s = shop_of(&dir, 6000);
    for (filter, bound) in [
        ("FILTER(ALL(Cal), Cal[Day] <= last)", "MAX(Cal[Day])"),
        ("Cal[Day] < last", "MIN(Cal[Day])"),
        (
            "FILTER(ALL(Cal), Cal[Day] <= last && Cal[Day] > last - 60)",
            "MAX(Cal[Day]) - 1",
        ),
    ] {
        let q = format!(
            "DEFINE MEASURE Sale[Run] = VAR last = {bound} RETURN CALCULATE(SUM(Sale[Units]), {filter}) \
             EVALUATE SUMMARIZECOLUMNS(Cal[Period], \"v\", [Run] - CALCULATE([Run], PREVIOUSMONTH(Cal[Day]))) \
             ORDER BY Cal[Period]"
        );
        let requests = asked(&mut s, &q);
        assert!(requests.len() < 20, "{q}: {} requests", requests.len());
    }
}
