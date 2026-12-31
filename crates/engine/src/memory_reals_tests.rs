//! The numbers of a column of doubles of many values, made by row once questions come back to add them up (G1002): the
//! first does not make them, the answers are the same, and they are the first thing let go of when memory is short.

use serde_json::{Value, json};

use super::memory_budget_tests::run;
use crate::Session;
use crate::tempdir::TempDir;

const ROWS: usize = 70_000;
const VALUES: usize = 40_000;

/// The hundredths of row `i`, and those of it that are not whole in `Weight`: thirds.
fn hundredths(i: usize) -> i64 {
    ((i * 7_919) % VALUES) as i64 * 37 - 4_000
}

fn build(path: &std::path::Path) {
    let rows: Vec<String> = (0..ROWS)
        .map(|i| {
            let x = hundredths(i);
            format!("{{{i}, {}, {x} / 100, {x} / 3}}", i % 7)
        })
        .collect();
    let m = format!(
        "let Source = #table(type table [Row = Int64.Type, Shop = Int64.Type, Amount = Double.Type, Weight = Double.Type], {{{}}}) in Source",
        rows.join(", ")
    );
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Reals"}));
    run(&mut s, "table.import", json!({"name": "Sales", "m": m}));
    run(&mut s, "file.save_as", json!({ "path": path }));
}

/// The bytes a row of the numbers held by row of the column `c`.
fn held(s: &Session, c: &str) -> usize {
    let st = s.preview.lock();
    let of = |((t, own), d): (&(String, String), &Result<_, _>)| match d {
        Ok(d) if t == "sales" && own == c => {
            let d: &std::sync::Arc<super::store::ColData> = d;
            Some(d.derived.rows_bytes() / ROWS)
        }
        _ => None,
    };
    st.columns.iter().find_map(of).unwrap_or(0)
}

/// The sums by shop of `values`, as the nearest double to what they add up to exactly.
fn by_shop(value: impl Fn(i64) -> f64) -> Vec<f64> {
    let mut sums = vec![bicraft_scan::RealSum::NEW; 7];
    for i in 0..ROWS {
        sums[i % 7].add(value(hundredths(i)));
    }
    sums.iter().map(bicraft_scan::RealSum::value).collect()
}

#[test]
fn numbers_by_row_are_made_for_the_question_that_comes_back_and_let_go_of_first() {
    let dir = TempDir::new("reals-by-row");
    let path = dir.join("reals.pbix");
    build(&path);
    for plan in [true, false] {
        let _evaluator = (!plan).then(super::by_evaluator);
        let mut s = Session::new();
        run(&mut s, "file.open", json!({ "path": path }));
        let ask = |s: &mut Session, c: &str| -> Vec<f64> {
            // (nothing is answered by what the question before found)
            run(s, "dax.clear_cache", json!({}));
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS(Sales[Shop], \"x\", SUM(Sales[{c}])) ORDER BY Sales[Shop]"
            );
            let made = run(s, "dax.evaluate", json!({ "query": q }));
            let rows = made["results"][0]["rows"].as_array().unwrap().clone();
            rows.iter().map(|r: &Value| r["[x]"].as_f64().unwrap()).collect()
        };
        // (thirds take twice the room and longer to make: they wait for more questions)
        for (c, bytes, from, want) in [
            ("Amount", 4, 2, by_shop(|x| x as f64 / 100.0)),
            ("Weight", 8, 4, by_shop(|x| x as f64 / 3.0)),
        ] {
            let own = c.to_lowercase();
            for question in 1..=5 {
                assert_eq!(ask(&mut s, c), want, "{c}, question {question}, plan {plan}");
                let bytes = if question < from { 0 } else { bytes };
                assert_eq!(held(&s, &own), bytes, "{c}, question {question}, plan {plan}");
            }
        }
        {
            let mut st = s.preview.lock();
            let st = &mut *st;
            st.memory.evicted_log.clear();
            let all = st.memory.column_bytes(&st.columns, true);
            st.enforce_to(usize::MAX, Some(all - 1));
            let log = &st.memory.evicted_log;
            assert!(
                !log.is_empty() && log.iter().all(|l| l.starts_with("rows ")),
                "{log:?}"
            );
        }
        assert_eq!(
            ask(&mut s, "Amount"),
            by_shop(|x| x as f64 / 100.0),
            "let go of, plan {plan}"
        );
    }
}

/// Numbers that the questions before made by row, in four bytes and in eight, are those that a reading of every group adds up, and
/// those whose squares are.
#[test]
fn numbers_by_row_are_those_every_group_is_made_of() {
    let dir = TempDir::new("reals-by-group");
    let path = dir.join("reals.pbix");
    build(&path);
    let mut s = Session::new();
    run(&mut s, "file.open", json!({ "path": path }));
    let ask = |s: &mut Session, value: &str| -> Value {
        run(s, "dax.clear_cache", json!({}));
        let made = run(
            s,
            "dax.evaluate",
            json!({ "query": format!("EVALUATE ROW(\"x\", {value})") }),
        );
        made["results"][0]["rows"][0]["[x]"].clone()
    };
    for (c, bytes) in [("Amount", 4), ("Weight", 8)] {
        let every = |f: &str| {
            format!(
                "MAXX(SUMMARIZECOLUMNS(Sales[Shop], Sales[Row], \"v\", {f}(Sales[{c}])), [v] * 1000 + Sales[Row])"
            )
        };
        let asked = [
            every("SUM"),
            every("MIN"),
            format!("VAR.P(Sales[{c}])"),
            format!("SUMX(VALUES(Sales[Shop]), CALCULATE(STDEV.S(Sales[{c}])))"),
        ];
        let first: Vec<Value> = asked.iter().map(|q| ask(&mut s, q)).collect();
        for _ in 0..4 {
            ask(
                &mut s,
                &format!("SUMX(VALUES(Sales[Shop]), CALCULATE(SUM(Sales[{c}])))"),
            );
        }
        assert_eq!(held(&s, &c.to_lowercase()), bytes, "{c}");
        for (q, want) in asked.iter().zip(&first) {
            assert!(want.is_number(), "{q}: {want}");
            assert_eq!(&ask(&mut s, q), want, "{q}");
        }
    }
}
