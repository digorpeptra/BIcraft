//! Sums that one scan of the facts holds are not read by two (`docs/dev/storage-engine.md`, "One scan for what a visual
//! shows together", G824): each shape beside the general evaluator, and the scans it made counted.
//! Role: check query (test)

use serde_json::{Value, json};

use super::periods_tests::shop_of;
use super::same_tests::agree;
use super::set_storage_engine;
use crate::Session;
use crate::tempdir::TempDir;

const SALES: usize = 6_000;

/// The answer of `query`, checked, and the requests on the sales that read rows: the function, the columns grouped by.
fn scans(s: &mut Session, query: &str) -> Vec<(String, Vec<String>)> {
    set_storage_engine(false);
    let want = s.execute("dax.evaluate", &json!({"query": query}));
    set_storage_engine(true);
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let got = s.execute("dax.evaluate", &json!({"query": query}));
    assert!(want.is_ok(), "{query}: {want:?}");
    assert!(agree(&want, &got, true, 1.0), "{query}\n{want:?}\n{got:?}");
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let detail = s
        .execute("dax.evaluate", &json!({"query": query, "detail": true}))
        .unwrap();
    let requests = detail["detail"]["requests"].as_array().unwrap().clone();
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    requests
        .iter()
        .filter(|r| r["table"] == "Sale" && r["kind"] == "aggregate" && r["cache"] == "miss")
        .map(|r| {
            (
                text(&r["function"]),
                r["group_by"].as_array().unwrap().iter().map(text).collect(),
            )
        })
        .collect()
}

fn count(scans: &[(String, Vec<String>)], function: &str) -> usize {
    scans.iter().filter(|(f, _)| f == function).count()
}

#[test]
fn a_period_and_its_plain_sum_are_one_scan() {
    let dir = TempDir::new("engine-one-scan");
    let mut s = shop_of(&dir, SALES);
    let filtered = "CALCULATE(SUM(Sale[Units]), Sale[Kind] = 1)";
    for q in [
        // a filter of the measure's own
        format!(
            "EVALUATE SUMMARIZECOLUMNS(Cal[Period], \"now\", {filtered}, \"before\", \
             CALCULATE({filtered}, SAMEPERIODLASTYEAR(Cal[Day]))) ORDER BY Cal[Period]"
        ),
        // a slicer of two months of twenty-four, which spares no row of sales in no order
        "EVALUATE SUMMARIZECOLUMNS(Cal[Day], TREATAS({202104, 202105}, Cal[Period]), \"now\", SUM(Sale[Units]), \
         \"before\", CALCULATE(SUM(Sale[Units]), DATESINPERIOD(Cal[Day], MAX(Cal[Day]), -40, DAY))) ORDER BY Cal[Day]"
            .to_string(),
    ] {
        let made = scans(&mut s, &q);
        assert_eq!(count(&made, "SUM"), 1, "{q}: {made:?}");
    }
}

/// In January the days of the year so far are among the slicer's, which are read alone; with last year's beside them, one scan of
/// the days that some of them sees gives all three.
#[test]
fn the_days_up_to_the_cells_are_read_under_the_slicer() {
    let dir = TempDir::new("engine-one-scan");
    let mut s = shop_of(&dir, SALES);
    let q = |before: &str| {
        format!(
            "DEFINE MEASURE Sale[Units sold] = SUM(Sale[Units]) \
             MEASURE Sale[So far] = CALCULATE([Units sold], DATESYTD(Cal[Day])) \
             MEASURE Sale[Before] = CALCULATE([So far], SAMEPERIODLASTYEAR(Cal[Day])) \
             EVALUATE SUMMARIZECOLUMNS(Cal[Day], TREATAS({{202101}}, Cal[Period]), \"now\", [Units sold], \
             \"so far\", [So far]{before}) ORDER BY Cal[Day]"
        )
    };
    let filters = |s: &mut Session, q: &str| {
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let detail = s
            .execute("dax.evaluate", &json!({"query": q, "detail": true}))
            .unwrap();
        let requests = detail["detail"]["requests"].as_array().unwrap().clone();
        let sums = requests
            .iter()
            .filter(|r| r["function"] == "SUM" && r["cache"] == "miss");
        sums.map(|r| r["filters"].as_array().unwrap().len())
            .collect::<Vec<_>>()
    };
    let (alone, beside) = (q(""), q(", \"before\", [Before]"));
    assert_eq!(count(&scans(&mut s, &alone), "SUM"), 1);
    assert_eq!(filters(&mut s, &alone), [1], "under the slicer");
    assert_eq!(count(&scans(&mut s, &beside), "SUM"), 1);
    assert_eq!(filters(&mut s, &beside), [1], "the days of the three");
}

#[test]
fn a_scan_under_a_filter_is_not_made_again_by_its_column() {
    let dir = TempDir::new("engine-one-scan");
    let mut s = shop_of(&dir, SALES);
    let q = "DEFINE MEASURE Sale[Gap] = CALCULATE(SUM(Sale[Units]), Sale[Kind] = 1) - CALCULATE(SUM(Sale[Units]), Sale[Kind] = 2) \
             MEASURE Sale[Change] = [Gap] - CALCULATE([Gap], DATEADD(Cal[Day], -1, MONTH)) \
             EVALUATE SUMMARIZECOLUMNS(Cal[Period], \"gap\", [Gap], \"change\", [Change]) ORDER BY Cal[Period]";
    let made = scans(&mut s, q);
    // (each kind has its scan by day, and there is none by kind)
    let days = made
        .iter()
        .filter(|(_, by)| by.as_slice() == ["'Cal'[Day]"])
        .count();
    assert_eq!((made.len(), days), (2, 2), "{made:?}");
}

#[test]
fn one_filter_alone_is_no_grouping() {
    let dir = TempDir::new("engine-one-scan");
    let mut s = shop_of(&dir, SALES);
    let sum = |kind: u8| format!("CALCULATE(SUM(Sale[Units]), Sale[Kind] = {kind})");
    let by_kind = |made: &[(String, Vec<String>)]| {
        made.iter()
            .filter(|(_, g)| g.iter().any(|c| c.contains("Kind")))
            .count()
    };
    let alone = format!(
        "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", {}) ORDER BY Cal[Year]",
        sum(1)
    );
    let made = scans(&mut s, &alone);
    assert_eq!((made.len(), by_kind(&made)), (1, 0), "{made:?}");
    // two of them are read from one scan by the column
    let two = format!(
        "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", {}, \"b\", {}) ORDER BY Cal[Year]",
        sum(1),
        sum(2)
    );
    let made = scans(&mut s, &two);
    assert_eq!((made.len(), by_kind(&made)), (1, 1), "{made:?}");
}

#[test]
fn a_sum_beside_its_average_by_member_is_added_up_from_it() {
    let dir = TempDir::new("engine-one-scan");
    let mut s = shop_of(&dir, SALES);
    let sum = "CALCULATE(SUM(Sale[Units]) / 10, Sale[Kind] = 1)";
    let each = format!("AVERAGEX(VALUES(Sale[Day]), {sum})");
    for (a, b) in [(sum, each.as_str()), (each.as_str(), sum)] {
        let q =
            format!("EVALUATE SUMMARIZECOLUMNS(Cal[Period], \"a\", {a}, \"b\", {b}) ORDER BY Cal[Period]");
        let made = scans(&mut s, &q);
        assert_eq!(count(&made, "SUM"), 1, "{q}: {made:?}");
    }
    // an error of a measure over members is the one told in its turn
    let fails = "EVALUATE SUMMARIZECOLUMNS(Cal[Period], \"a\", SUM(Sale[Units]) + \"x\", \"b\", \
                 AVERAGEX(VALUES(Sale[Day]), SUM(Sale[Units]) + \"y\"))";
    set_storage_engine(false);
    let want = s
        .execute("dax.evaluate", &json!({"query": fails}))
        .unwrap_err()
        .to_string();
    set_storage_engine(true);
    let got = s
        .execute("dax.evaluate", &json!({"query": fails}))
        .unwrap_err()
        .to_string();
    assert_eq!(want, got);
}

/// A sum of a column without a blank counts the rows it adds, wherever the count stands.
#[test]
fn rows_beside_a_sum_are_counted_by_it() {
    let dir = TempDir::new("engine-one-scan");
    // (a file's columns, which say that they have no blank)
    let mut s = shop_of(&dir, SALES);
    let path = dir.path().join("shop.pbix");
    s.execute("file.save_as", &json!({"path": path})).unwrap();
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": path})).unwrap();
    for q in [
        "EVALUATE SUMMARIZECOLUMNS(Sale[Kind], \"n\", COUNTROWS(Sale), \"v\", SUM(Sale[Units])) ORDER BY Sale[Kind]",
        "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"n\", COUNTROWS(Sale), \"v\", AVERAGE(Sale[Price]) * 2) ORDER BY Cal[Year]",
        "EVALUATE TOPN(2, SUMMARIZECOLUMNS(Sale[Kind], \"n\", COUNTROWS(Sale), \"v\", SUM(Sale[Units])), Sale[Kind], ASC) \
         ORDER BY Sale[Kind]",
        // (counted by a rank among the members that have enough rows)
        "EVALUATE SUMMARIZECOLUMNS(Cal[Month], \"v\", AVERAGE(Sale[Units]), \"r\", IF(COUNTROWS(Sale) > 20, \
         RANKX(FILTER(ALLSELECTED(Cal[Month]), CALCULATE(COUNTROWS(Sale)) > 20), CALCULATE(AVERAGE(Sale[Units]))))) \
         ORDER BY Cal[Month]",
    ] {
        let made = scans(&mut s, q);
        assert_eq!((made.len(), count(&made, "COUNTROWS")), (1, 0), "{q}: {made:?}");
    }
}

/// Two columns of one dimension make no more groups than its key has values: the rows a filter keeps are not
/// put in the order of their combinations first.
#[test]
fn columns_of_one_dimension_are_one_key_under_a_filter() {
    let dir = TempDir::new("engine-one-scan");
    let mut s = shop_of(&dir, SALES);
    let q = "EVALUATE SUMMARIZECOLUMNS(Cal[Day], Cal[Period], TREATAS({1}, Sale[Kind]), \"v\", SUM(Sale[Units])) ORDER BY Cal[Day]";
    let made = scans(&mut s, q);
    assert_eq!(made.len(), 1, "{made:?}");
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let detail = s
        .execute("dax.evaluate", &json!({"query": q, "detail": true}))
        .unwrap();
    let requests = detail["detail"]["requests"].as_array().unwrap();
    let read = requests
        .iter()
        .filter(|r| r["table"] == "Sale")
        .filter_map(|r| r["rows_scanned"].as_u64());
    let rows = s
        .execute(
            "dax.evaluate",
            &json!({"query": "EVALUATE ROW(\"n\", COUNTROWS(Sale))"}),
        )
        .unwrap();
    let rows = rows["results"][0]["rows"][0]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap()
        .as_u64()
        .unwrap();
    assert_eq!(read.sum::<u64>(), rows, "the sales are read once");
}
