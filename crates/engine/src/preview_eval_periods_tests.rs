//! Measures over the days of other periods ([`super::storage::cells::periods`], G760) on a calendar whose days
//! follow each other, against the general evaluator: the random comparisons
//! (`measures_over_other_days_answer_as_the_general_evaluator`) draw few days, far apart.

use serde_json::{Value, json};

use super::same_tests::agree;
use super::set_storage_engine;
use super::storage::cells::periods::period_hits;
use crate::Session;
use crate::tempdir::TempDir;

/// Two years of days, a leap one first, and sales of three kinds on some of them.
fn shop(dir: &TempDir) -> Session {
    let column = |name: &str, ty: &str| {
        json!({"type": "calculatedTableColumn", "name": name, "dataType": ty, "isNameInferred": true,
               "isDataTypeInferred": true, "sourceColumn": format!("[{name}]")})
    };
    let table = |name: &str, columns: Vec<Value>, dax: &str| {
        json!({"name": name, "columns": columns,
               "partitions": [{"name": name, "source": {"type": "calculated", "expression": dax}}]})
    };
    let days = "SELECTCOLUMNS(CALENDAR(DATE(2020, 1, 1), DATE(2021, 12, 31)), \"Day\", [Date], \"Year\", YEAR([Date]), \
                \"Month\", MONTH([Date]), \"Period\", YEAR([Date]) * 100 + MONTH([Date]))";
    // (no sale in March 2021, nor on one day of four)
    let sales = "SELECTCOLUMNS(FILTER(GENERATESERIES(1, 1500), VAR d = MOD([Value] * 37, 731) \
                 RETURN MOD(d, 4) > 0 && NOT (d >= 425 && d < 456)), \
                 \"Day\", DATE(2020, 1, 1) + MOD([Value] * 37, 731), \"Kind\", MOD([Value] * 5, 3), \
                 \"Price\", MOD([Value] * 31, 53) / 7, \"Units\", MOD([Value], 9) - 2)";
    let bim = json!({"name": "Shop", "compatibilityLevel": 1600, "model": {"culture": "en-US",
        "tables": [
            {"name": "Cal", "dataCategory": "Time",
             "columns": [{"type": "calculatedTableColumn", "name": "Day", "dataType": "dateTime", "isKey": true, "isNameInferred": true,
                          "isDataTypeInferred": true, "sourceColumn": "[Day]"},
                         column("Year", "int64"), column("Month", "int64"), column("Period", "int64")],
             "partitions": [{"name": "Cal", "source": {"type": "calculated", "expression": days}}]},
            table("Sale", vec![column("Day", "dateTime"), column("Kind", "int64"), column("Price", "double"),
                column("Units", "int64")], sales)],
        "relationships": [
            {"name": "d", "fromTable": "Sale", "fromColumn": "Day", "toTable": "Cal", "toColumn": "Day"}]}});
    let path = dir.path().join("shop.bim");
    std::fs::write(&path, bim.to_string()).unwrap();
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": path})).unwrap();
    s
}

#[test]
fn windows_that_slide_over_a_whole_calendar_are_the_evaluators() {
    let dir = TempDir::new("engine-periods");
    let mut s = shop(&dir);
    for by in ["Cal[Day]", "Cal[Month]", "Cal[Period], Sale[Kind]"] {
        // sums of doubles and deviations keep the rows of each value, whole numbers a running total
        for of in ["SUM(Sale[Price])", "STDEV.P(Sale[Units])", "SUM(Sale[Units])"] {
            for period in [
                "DATESINPERIOD(Cal[Day], MAX(Cal[Day]), -7, DAY)",
                "DATESINPERIOD(Cal[Day], MAX(Cal[Day]), -45, DAY)",
                "DATESBETWEEN(Cal[Day], MIN(Cal[Day]) - 3, MAX(Cal[Day]) + 3)",
                "DATESYTD(Cal[Day], \"6/30\")",
                "DATEADD(Cal[Day], 1, MONTH)",
                "SAMEPERIODLASTYEAR(DATESMTD(Cal[Day]))",
                // (a month of two years: two runs of days)
                "LASTNONBLANK(Cal[Day], CALCULATE(COUNTROWS(Sale)))",
                "FIRSTNONBLANK(Cal[Day], CALCULATE(COUNTROWS(Sale)))",
            ] {
                let q = format!(
                    "EVALUATE SUMMARIZECOLUMNS({by}, \"v\", CALCULATE({of}, {period})) ORDER BY {by}"
                );
                set_storage_engine(false);
                let want = s.execute("dax.evaluate", &json!({"query": q, "max_rows": 10_000}));
                set_storage_engine(true);
                s.execute("dax.clear_cache", &json!({})).unwrap();
                let before = period_hits();
                let got = s.execute("dax.evaluate", &json!({"query": q, "max_rows": 10_000}));
                assert!(period_hits() > before, "{q}: not in one pass");
                assert!(want.is_ok(), "{q}: {want:?}");
                assert!(agree(&want, &got, true, 1.0), "{q}\n{want:?}\n{got:?}");
            }
        }
    }
}

/// The first rows of a visual asked for again are read back, and no other number of rows is mistaken for them.
#[test]
fn the_first_rows_asked_for_again_are_kept() {
    let dir = TempDir::new("engine-periods");
    let mut s = shop(&dir);
    let first = |n: u64, way: &str| {
        format!(
            "EVALUATE TOPN({n}, SUMMARIZECOLUMNS(Cal[Day], Sale[Kind], \"v\", TOTALYTD(SUM(Sale[Units]), Cal[Day])), \
             Cal[Day], {way}, Sale[Kind], ASC) ORDER BY Cal[Day], Sale[Kind]"
        )
    };
    for (n, way) in [(5, "ASC"), (9, "ASC"), (5, "DESC")] {
        let q = first(n, way);
        set_storage_engine(false);
        let want = s.execute("dax.evaluate", &json!({"query": q}));
        set_storage_engine(true);
        let made = period_hits();
        let got = s.execute("dax.evaluate", &json!({"query": q}));
        let once = period_hits();
        let again = s.execute("dax.evaluate", &json!({"query": q}));
        assert!(once > made && period_hits() == once, "{q}: computed again");
        assert!(
            agree(&want, &got, true, 1.0) && agree(&want, &again, true, 1.0),
            "{q}\n{want:?}\n{again:?}"
        );
    }
}
