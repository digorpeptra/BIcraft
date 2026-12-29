//! Measures over the days of other periods ([`super::storage::cells::periods`], G760) on a calendar whose days
//! follow each other, against the general evaluator: the random comparisons
//! (`measures_over_other_days_answer_as_the_general_evaluator`) draw few days, far apart.

use serde_json::{Value, json};

use super::same_tests::agree;
use super::set_storage_engine;
use super::storage::cells::periods::{one_periods, period_hits};
use crate::Session;
use crate::tempdir::TempDir;

/// Two years of days, a leap one first, and sales of three kinds on some of them.
fn shop(dir: &TempDir) -> Session {
    shop_of(dir, 1500)
}

/// [`shop`] with the sales drawn from so many numbers.
pub(super) fn shop_of(dir: &TempDir, numbers: usize) -> Session {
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
    let sales = "SELECTCOLUMNS(FILTER(GENERATESERIES(1, NUMBERS), VAR d = MOD([Value] * 37, 731) \
                 RETURN MOD(d, 4) > 0 && NOT (d >= 425 && d < 456)), \
                 \"Day\", DATE(2020, 1, 1) + MOD([Value] * 37, 731), \"Kind\", MOD([Value] * 5, 3), \
                 \"Price\", MOD([Value] * 31, 53) / 7, \"Units\", MOD([Value], 9) - 2)"
        .replace("NUMBERS", &numbers.to_string());
    let bim = json!({"name": "Shop", "compatibilityLevel": 1600, "model": {"culture": "en-US",
        "tables": [
            {"name": "Cal", "dataCategory": "Time",
             "columns": [{"type": "calculatedTableColumn", "name": "Day", "dataType": "dateTime", "isKey": true, "isNameInferred": true,
                          "isDataTypeInferred": true, "sourceColumn": "[Day]"},
                         column("Year", "int64"), column("Month", "int64"), column("Period", "int64")],
             "partitions": [{"name": "Cal", "source": {"type": "calculated", "expression": days}}]},
            table("Sale", vec![column("Day", "dateTime"), column("Kind", "int64"), column("Price", "double"),
                column("Units", "int64")], &sales)],
        "relationships": [
            {"name": "d", "fromTable": "Sale", "fromColumn": "Day", "toTable": "Cal", "toColumn": "Day"}]}});
    let path = dir.path().join("shop.bim");
    std::fs::write(&path, bim.to_string()).unwrap();
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": path})).unwrap();
    s
}

fn refused_for_holes(a: &Result<serde_json::Value, String>) -> bool {
    a.as_ref()
        .is_err_and(|e| e.contains("needs dates that follow each other"))
}

#[test]
fn windows_that_slide_over_a_whole_calendar_are_the_evaluators() {
    let _evaluator = crate::preview::by_evaluator();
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
                // (the days of a month of two years do not follow each other: refused, as Desktop does, G571)
                if by == "Cal[Month]" && period.starts_with("DATEADD") {
                    assert!(
                        refused_for_holes(&want) && refused_for_holes(&got),
                        "{q}\n{want:?}\n{got:?}"
                    );
                    continue;
                }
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
    let _evaluator = crate::preview::by_evaluator();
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

/// Every cell of a visual without a date sees the same days, those a slicer moved by a year gives: they are one
/// filter, not a scan by day and by kind.
#[test]
fn the_same_days_in_every_cell_are_a_filter() {
    let _evaluator = crate::preview::by_evaluator();
    let dir = TempDir::new("engine-periods");
    let mut s = shop(&dir);
    for slicer in [
        "TREATAS({2021}, Cal[Year])",
        "TREATAS({2, 3}, Cal[Month])",
        "TREATAS({202103}, Cal[Period])",
    ] {
        for of in [
            "SUM(Sale[Price])",
            "COUNTROWS(Sale)",
            "DISTINCTCOUNT(Sale[Units])",
            "MAX(Sale[Units])",
        ] {
            for period in [
                "SAMEPERIODLASTYEAR(Cal[Day])",
                "DATESYTD(Cal[Day])",
                "DATESINPERIOD(Cal[Day], MAX(Cal[Day]), -45, DAY)",
            ] {
                let q = format!(
                    "EVALUATE SUMMARIZECOLUMNS(Sale[Kind], {slicer}, \"now\", {of}, \"v\", CALCULATE({of}, {period})) \
                     ORDER BY Sale[Kind]"
                );
                set_storage_engine(false);
                let want = s.execute("dax.evaluate", &json!({"query": q}));
                set_storage_engine(true);
                s.execute("dax.clear_cache", &json!({})).unwrap();
                let before = one_periods();
                let got = s.execute("dax.evaluate", &json!({"query": q}));
                // (February and March of two years do not follow each other)
                if slicer.contains("Cal[Month]") && period.starts_with("SAMEPERIOD") {
                    assert!(
                        refused_for_holes(&want) && refused_for_holes(&got),
                        "{q}\n{want:?}\n{got:?}"
                    );
                    continue;
                }
                // (last year's days of 2020 are none)
                assert!(one_periods() > before, "{q}: a scan by day");
                assert!(want.is_ok(), "{q}: {want:?}");
                assert!(agree(&want, &got, true, 1.0), "{q}\n{want:?}\n{got:?}");
            }
        }
    }
}

/// The days a function of dates reads are those that every filter leaves: a condition on the month beside the days
/// of a year before is not forgotten by the year to date within (G822).
#[test]
fn a_year_to_date_reads_the_days_a_condition_beside_leaves() {
    let dir = TempDir::new("engine-periods-beside");
    let mut s = shop(&dir);
    let to_date = "TOTALYTD(SUM(Sale[Units]), Cal[Day])";
    let last_year = "SAMEPERIODLASTYEAR(Cal[Day])";
    let mut wrong = Vec::new();
    for by in ["Cal[Period]", "Cal[Day]", "Cal[Year], Sale[Kind]"] {
        for value in [
            // the first half of the year to date, last year
            format!("CALCULATE(CALCULATE({to_date}, Cal[Month] <= 6), {last_year})"),
            format!("CALCULATE({to_date}, {last_year}, Cal[Month] <= 6)"),
            format!("TOTALYTD({to_date}, Cal[Day], Cal[Month] <= 6)"),
            format!("CALCULATE(CALCULATE({to_date}, KEEPFILTERS(Cal[Month] <> 5)), {last_year})"),
            // the bounds of a window and of a running total
            format!(
                "CALCULATE(CALCULATE(SUM(Sale[Units]), DATESINPERIOD(Cal[Day], MAX(Cal[Day]), -40, DAY)), \
                 {last_year}, Cal[Month] <= 6)"
            ),
            format!(
                "CALCULATE(CALCULATE(SUM(Sale[Units]), FILTER(ALL(Cal[Day]), Cal[Day] <= MAX(Cal[Day]))), \
                 {last_year}, Cal[Month] <= 6)"
            ),
            // the condition with that of a running total, then the year to date over what both leave
            format!("CALCULATE({to_date}, FILTER(ALL(Cal[Day]), Cal[Day] = MAX(Cal[Day])), Cal[Month] <= 6)"),
            format!(
                "CALCULATE(CALCULATE({to_date}, FILTER(ALL(Cal[Day]), Cal[Day] = MAX(Cal[Day])), \
                 Cal[Month] <= 6), PREVIOUSMONTH(Cal[Day]))"
            ),
            // the condition is taken away again
            format!("CALCULATE(CALCULATE({to_date}, ALL(Cal[Month])), {last_year}, Cal[Month] <= 6)"),
        ] {
            let q = format!("EVALUATE SUMMARIZECOLUMNS({by}, \"v\", {value}) ORDER BY {by}");
            let mut of = |fast: bool| {
                set_storage_engine(fast);
                s.execute("dax.clear_cache", &json!({})).unwrap();
                let v = s.execute("dax.evaluate", &json!({"query": q, "max_rows": 10_000}));
                set_storage_engine(true);
                v
            };
            let (want, got) = (of(false), of(true));
            assert!(want.is_ok(), "{q}: {want:?}");
            if !agree(&want, &got, true, 1.0) {
                wrong.push(q);
            }
        }
    }
    assert!(wrong.is_empty(), "{} differ: {wrong:#?}", wrong.len());
    // no day of a second half is left, asked by month or for one month alone
    let half = format!("CALCULATE(CALCULATE({to_date}, Cal[Month] <= 6), {last_year})");
    for (q, rows) in [
        (
            format!("EVALUATE SUMMARIZECOLUMNS(Cal[Month], TREATAS({{2021}}, Cal[Year]), \"v\", {half})"),
            6,
        ),
        (
            format!("EVALUATE FILTER(ROW(\"v\", CALCULATE({half}, Cal[Period] = 202108)), [v] <> BLANK())"),
            0,
        ),
    ] {
        let v = s.execute("dax.evaluate", &json!({"query": q, "max_rows": 10_000}));
        let v = v.unwrap();
        assert_eq!(
            v["results"][0]["rows"].as_array().map(Vec::len),
            Some(rows),
            "{q}: {v}"
        );
    }
}
