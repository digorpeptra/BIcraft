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
    shop_with(dir, true)
}

/// [`shop`], its calendar marked as the date table or related by its dates alone.
fn shop_with(dir: &TempDir, marked: bool) -> Session {
    let column = |name: &str, ty: &str| {
        json!({"type": "calculatedTableColumn", "name": name, "dataType": ty, "isNameInferred": true,
               "isDataTypeInferred": true, "sourceColumn": format!("[{name}]")})
    };
    let table = |name: &str, columns: Vec<Value>, dax: &str| {
        json!({"name": name, "columns": columns,
               "partitions": [{"name": name, "source": {"type": "calculated", "expression": dax}}]})
    };
    let days = "SELECTCOLUMNS(CALENDAR(DATE(2020, 1, 1), DATE(2021, 12, 31)), \"Day\", [Date], \"Year\", YEAR([Date]), \
                \"Month\", MONTH([Date]), \"Period\", YEAR([Date]) * 100 + MONTH([Date]), \"Quarter\", QUARTER([Date]), \
                \"Week\", WEEKDAY([Date]))";
    // (no sale in March 2021, nor on one day of four)
    let sales = "SELECTCOLUMNS(FILTER(GENERATESERIES(1, 1500), VAR d = MOD([Value] * 37, 731) \
                 RETURN MOD(d, 4) > 0 && NOT (d >= 425 && d < 456)), \
                 \"Day\", DATE(2020, 1, 1) + MOD([Value] * 37, 731), \"Kind\", MOD([Value] * 5, 3), \
                 \"Price\", MOD([Value] * 31, 53) / 7, \"Units\", MOD([Value], 9) - 2)";
    let mut bim = json!({"name": "Shop", "compatibilityLevel": 1600, "model": {"culture": "en-US",
        "tables": [
            {"name": "Cal", "dataCategory": "Time",
             "columns": [{"type": "calculatedTableColumn", "name": "Day", "dataType": "dateTime", "isKey": true, "isNameInferred": true,
                          "isDataTypeInferred": true, "sourceColumn": "[Day]"},
                         column("Year", "int64"), column("Month", "int64"), column("Period", "int64"),
                         column("Quarter", "int64"), column("Week", "int64")],
             "partitions": [{"name": "Cal", "source": {"type": "calculated", "expression": days}}]},
            table("Sale", vec![column("Day", "dateTime"), column("Kind", "int64"), column("Price", "double"),
                column("Units", "int64")], sales)],
        "relationships": [
            {"name": "d", "fromTable": "Sale", "fromColumn": "Day", "toTable": "Cal", "toColumn": "Day"}]}});
    if !marked {
        let cal = bim["model"]["tables"][0].as_object_mut().unwrap();
        cal.remove("dataCategory");
        cal["columns"][0].as_object_mut().unwrap().remove("isKey");
    }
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

/// The answers of the general evaluator and of the engine to `q`, each computed anew.
fn both_ways(s: &mut Session, q: &str) -> [Result<Value, String>; 2] {
    [false, true].map(|fast| {
        set_storage_engine(fast);
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let v = s.execute("dax.evaluate", &json!({"query": q, "max_rows": 10_000}));
        set_storage_engine(true);
        v.map_err(|e| e.to_string())
    })
}

/// The first half of the year to date, read a year before, is blank from July on: no day of a first half is left
/// there (G822: 0.15.0 showed last year's running total).
#[test]
fn the_first_half_to_date_of_last_year_is_blank_from_july() {
    for marked in [true, false] {
        let dir = TempDir::new("engine-periods-half");
        let mut s = shop_with(&dir, marked);
        for (name, dax) in [
            ("YTD", "TOTALYTD(SUM(Sale[Units]), Cal[Day])"),
            ("H1", "CALCULATE([YTD], Cal[Month] <= 6)"),
            ("H1 LY", "CALCULATE([H1], SAMEPERIODLASTYEAR(Cal[Day]))"),
        ] {
            let p = json!({"table": "Sale", "name": name, "expression": dax});
            s.execute("measure.add", &p).unwrap();
        }
        // (the year to date keeps the rows of every month)
        let q = "EVALUATE SUMMARIZECOLUMNS(Cal[Month], TREATAS({2021}, Cal[Year]), \"ytd\", [YTD], \"v\", [H1 LY]) \
                 ORDER BY Cal[Month]";
        let last = "EVALUATE SUMMARIZECOLUMNS(Cal[Month], TREATAS({2020}, Cal[Year]), \"v\", [YTD]) ORDER BY Cal[Month]";
        let [want, got] = both_ways(&mut s, q);
        assert!(
            agree(&want, &got, true, 0.0),
            "marked {marked}\n{want:?}\n{got:?}"
        );
        let [_, year] = both_ways(&mut s, last);
        let of = |v: &Value| -> Vec<Value> {
            let rows = v["results"][0]["rows"].as_array().unwrap();
            rows.iter().map(|r| r["[v]"].clone()).collect()
        };
        let (got, year) = (of(&got.unwrap()), of(&year.unwrap()));
        assert_eq!((got.len(), year.len()), (12, 12));
        assert_eq!(got[..6], year[..6], "marked {marked}");
        assert!(got[..6].iter().all(Value::is_number), "marked {marked}: {got:?}");
        assert!(got[6..].iter().all(Value::is_null), "marked {marked}: {got:?}");
    }
}

/// The days a function of dates reads are those that every filter leaves: a condition on another column of the
/// calendar, set beside the days of another period or within it, is not forgotten by the function within (G822).
#[test]
fn a_period_reads_the_days_that_a_condition_leaves() {
    let units = "SUM(Sale[Units])";
    let of = |dates: &str| format!("CALCULATE({units}, {dates})");
    let inner = [
        of("DATESYTD(Cal[Day])"),
        of("DATESQTD(Cal[Day])"),
        of("DATESMTD(Cal[Day])"),
        of("DATEADD(Cal[Day], -1, QUARTER)"),
        of("PARALLELPERIOD(Cal[Day], -1, MONTH)"),
        of("PREVIOUSYEAR(Cal[Day])"),
        of("DATESBETWEEN(Cal[Day], MIN(Cal[Day]) - 3, MAX(Cal[Day]))"),
        of("DATESINPERIOD(Cal[Day], MAX(Cal[Day]), -40, DAY)"),
        of("LASTNONBLANK(Cal[Day], CALCULATE(COUNTROWS(Sale)))"),
        format!("CLOSINGBALANCEMONTH({units}, Cal[Day])"),
    ];
    let conditions = [
        "Cal[Month] <= 6",
        "Cal[Year] = 2020",
        "Cal[Quarter] = 2",
        "Cal[Week] < 4",
        "KEEPFILTERS(Cal[Month] <> 5)",
    ];
    let mut wrong = Vec::new();
    for marked in [true, false] {
        let dir = TempDir::new("engine-periods-beside");
        let mut s = shop_with(&dir, marked);
        for (i, body) in inner.iter().enumerate() {
            for (k, condition) in conditions.iter().enumerate() {
                let year = "SAMEPERIODLASTYEAR(Cal[Day])";
                let measures = [
                    format!("CALCULATE(CALCULATE({body}, {condition}), {year})"),
                    format!("CALCULATE({body}, {year}, {condition})"),
                    format!("TOTALYTD({body}, Cal[Day], {condition})"),
                    // the condition is taken away again
                    format!("CALCULATE(CALCULATE({body}, ALL(Cal[Month], Cal[Year])), {year}, {condition})"),
                ];
                let several: Vec<String> = (0..)
                    .zip(&measures)
                    .map(|(n, m)| format!("\"v{n}\", {m}"))
                    .collect();
                let alone = &several[(i + k) % several.len()];
                for by in ["Cal[Period]", "Cal[Month], Sale[Kind]"] {
                    for values in [&several.join(", "), alone] {
                        let total = format!("ROLLUPADDISSUBTOTAL(ROLLUPGROUP({by}), \"all\")");
                        for (by, order) in [(by, by.to_string()), (total.as_str(), format!("[all], {by}"))] {
                            let q = format!("EVALUATE SUMMARIZECOLUMNS({by}, {values}) ORDER BY {order}");
                            let [want, got] = both_ways(&mut s, &q);
                            assert!(want.is_ok(), "{q}: {want:?}");
                            if !agree(&want, &got, true, 0.0) {
                                wrong.push(format!("marked {marked}: {q}"));
                            }
                        }
                    }
                }
            }
        }
    }
    let first = wrong.iter().min_by_key(|q| q.len());
    assert!(
        wrong.is_empty(),
        "{} differ, the shortest: {first:?}",
        wrong.len()
    );
}
