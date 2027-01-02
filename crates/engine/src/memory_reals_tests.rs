//! The numbers of a column of doubles of many values, made by row once questions come back to add them up (G1002): the
//! first does not make them, the answers are the same, and they are the first thing let go of when memory is short.

use serde_json::{Value, json};

use super::general::storage::ENDS_BY_ROW;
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
    let mut s = Session::new();
    build_in(&mut s);
    run(&mut s, "file.save_as", json!({ "path": path }));
}

/// The table, imported in `s` and in no file.
fn build_in(s: &mut Session) {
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
    run(s, "model.new", json!({"name": "Reals"}));
    run(s, "table.import", json!({"name": "Sales", "m": m}));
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
    let mut s = Session::new();
    run(&mut s, "file.open", json!({ "path": path }));
    let ask = |s: &mut Session, c: &str| -> Vec<f64> {
        // (nothing is answered by what the question before found)
        run(s, "dax.clear_cache", json!({}));
        let q =
            format!("EVALUATE SUMMARIZECOLUMNS(Sales[Shop], \"x\", SUM(Sales[{c}])) ORDER BY Sales[Shop]");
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
            assert_eq!(ask(&mut s, c), want, "{c}, question {question}");
            let bytes = if question < from { 0 } else { bytes };
            assert_eq!(held(&s, &own), bytes, "{c}, question {question}");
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
    assert_eq!(ask(&mut s, "Amount"), by_shop(|x| x as f64 / 100.0), "let go of");
}

/// Those of an imported table that no file holds are counted with what the session keeps, and given back when they go
/// (G1054).
#[test]
fn numbers_by_row_of_an_imported_table_are_told_with_the_memory() {
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::default());
    pool.set_limit(Some(1 << 30));
    let mut s = Session::new();
    s.preview.lock().memory.pool = Some(pool);
    build_in(&mut s);
    let mut at = Vec::new();
    for _ in 0..5 {
        run(&mut s, "dax.clear_cache", json!({}));
        let q = "EVALUATE SUMMARIZECOLUMNS(Sales[Shop], \"x\", SUM(Sales[Weight]))";
        run(&mut s, "dax.evaluate", json!({ "query": q }));
        let held = run(&mut s, "dax.memory", json!({}))["limit"]["session_reserved_bytes"].clone();
        at.push(held.as_u64().unwrap());
    }
    let by_row: usize = {
        let st = s.preview.lock();
        st.ready_literals().map(|c| c.derived.rows_bytes()).sum()
    };
    assert_eq!(by_row, 8 * ROWS, "made by row");
    assert!(at[4] >= at[1] + by_row as u64, "{at:?}");
    let freed = s.preview.lock().evict_kept(1);
    assert!(freed >= by_row, "{freed} freed of {by_row}");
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

/// The bytes a row of the numbers that the sums of the column `c` read, once they are one a row.
fn summed(s: &Session, c: &str) -> usize {
    let st = s.preview.lock();
    let of = |((t, own), d): (&(String, String), &Result<_, _>)| match d {
        Ok(d) if t == "sales" && own == c => {
            let d: &std::sync::Arc<super::store::ColData> = d;
            let made = d.derived.get().reals.get().cloned().flatten()?;
            made.in_rows().then(|| made.bytes() / ROWS)
        }
        _ => None,
    };
    st.columns.iter().find_map(of).unwrap_or(0)
}

/// Decimal numbers nearly all different are one a row from the first question on: hundredths in four bytes, thirds in eight. Sums,
/// expressions, conditions, least and greatest values and limits by group read both as the general evaluator does.
#[test]
fn hundredths_nearly_all_different_take_four_bytes_a_row() {
    let dir = TempDir::new("reals-four-bytes");
    let path = dir.join("reals.pbix");
    let rows: Vec<String> = (0..ROWS)
        .map(|i| {
            let x = ((i * 7_919) % ROWS) as i64 * 37 - 400_000;
            let none = i % 97 == 5;
            let of = |by: i64| match none {
                true => "null".to_string(),
                false => format!("{x} / {by}"),
            };
            format!("{{{i}, {}, {}, {}}}", i % 7, of(100), of(3))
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
    let asked = |c: &str| {
        let by_shop =
            |v: &str| format!("EVALUATE SUMMARIZECOLUMNS(Sales[Shop], \"v\", {v}) ORDER BY Sales[Shop]");
        [
            by_shop(&format!("SUM(Sales[{c}])")),
            by_shop(&format!("SUMX(Sales, IF(Sales[{c}] > 100, Sales[{c}] * 2, 1))")),
            by_shop(&format!(
                "COUNTROWS(FILTER(Sales, Sales[{c}] * 3 > Sales[Row] && Sales[{c}] <= 9000))"
            )),
            by_shop(&format!(
                "SUMX(FILTER(Sales, Sales[Row] >= 69000), Sales[{c}] + Sales[Row])"
            )),
            by_shop(&format!("CALCULATE(COUNTROWS(Sales), Sales[{c}] >= 0)")),
            by_shop(&format!("MAX(Sales[{c}]) - MIN(Sales[{c}])")),
            by_shop(&format!("CALCULATE(MIN(Sales[{c}]), Sales[Row] > 60000)")),
            by_shop(&format!(
                "VAR a = AVERAGE(Sales[{c}]) RETURN COUNTROWS(FILTER(Sales, Sales[{c}] > a))"
            )),
        ]
    };
    for (c, bytes) in [("Amount", 4), ("Weight", 8)] {
        let ask = |s: &mut Session, q: String| {
            run(s, "dax.clear_cache", json!({}));
            run(s, "dax.evaluate", json!({ "query": q }))["results"][0]["rows"].clone()
        };
        let mut s = Session::new();
        run(&mut s, "file.open", json!({ "path": path }));
        ENDS_BY_ROW.with(|k| k.set(0));
        let told = asked(c).map(|q| ask(&mut s, q));
        assert_eq!(summed(&s, &c.to_lowercase()), bytes, "{c}");
        assert!(ENDS_BY_ROW.with(std::cell::Cell::get) > 0, "{c}");
        // (the first question of a session is answered without them)
        let alone = asked(c).map(|q| {
            let mut s = Session::new();
            run(&mut s, "file.open", json!({ "path": path }));
            ask(&mut s, q)
        });
        assert_eq!(told, alone, "{c}");
        assert!(
            told.iter()
                .all(|rows| rows.as_array().is_some_and(|r| r.len() == 7))
        );
    }
}

/// The numbers by row of an imported table, which no file holds, count with what the session keeps from one question to the next, and
/// are given back when room is asked for.
#[test]
fn numbers_by_row_are_given_back_and_counted_no_more() {
    let mut s = Session::new();
    build_in(&mut s);
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    pool.set_limit(Some(1 << 30));
    s.preview.lock().memory.pool = Some(pool);
    let mut told = Vec::new();
    for _ in 0..5 {
        run(&mut s, "dax.clear_cache", json!({}));
        let q = "EVALUATE SUMMARIZECOLUMNS(Sales[Shop], \"x\", SUM(Sales[Weight]))";
        run(&mut s, "dax.evaluate", json!({ "query": q }));
        let mut st = s.preview.lock();
        let st = &mut *st;
        st.sync_kept();
        told.push((st.imported_rows_bytes(), st.kept_res.bytes()));
    }
    let ((none, before), (made, after)) = (told[0], told[4]);
    assert_eq!((none, made), (0, ROWS * 8), "{told:?}");
    assert!(after >= before + made, "{told:?}");
    let mut st = s.preview.lock();
    let st = &mut *st;
    assert!(st.evict_kept(1) >= made);
    assert_eq!(st.imported_rows_bytes(), 0);
    assert!(st.kept_res.bytes() <= after - made);
}

/// The least and the greatest of whole numbers past 2^53 are told to the unit, though an expression made the column's numbers by row
/// before, where two that follow each other are one.
#[test]
fn whole_numbers_that_a_double_does_not_hold_keep_their_ends() {
    const LARGE: i64 = 1 << 53;
    // (the first shop has the least number after its neighbour, and the greatest before its own)
    let id = |i: usize| match i {
        0 => LARGE + 1,
        7 => LARGE,
        14 => 2 * LARGE - 2_000_002,
        21 => 2 * LARGE - 2_000_001,
        i => LARGE + 10 + (i * 7_919 % ROWS) as i64 * 1_000_003,
    };
    let rows: Vec<String> = (0..ROWS).map(|i| format!("{{{}, {}}}", i % 7, id(i))).collect();
    let m = format!(
        "let Source = #table(type table [Shop = Int64.Type, Id = Int64.Type], {{{}}}) in Source",
        rows.join(", ")
    );
    let dir = TempDir::new("reals-whole-ends");
    let path = dir.join("ids.pbix");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Ids"}));
    run(&mut s, "table.import", json!({"name": "Sales", "m": m}));
    run(&mut s, "file.save_as", json!({ "path": path }));
    let mut s = Session::new();
    run(&mut s, "file.open", json!({ "path": path }));
    let mut ask = |q: &str| run(&mut s, "dax.evaluate", json!({ "query": q }))["results"][0]["rows"].clone();
    ask("EVALUATE SUMMARIZECOLUMNS(Sales[Shop], \"x\", SUMX(Sales, IF(Sales[Id] > 5, Sales[Id] / 3, 1.5)))");
    let q = "EVALUATE SUMMARIZECOLUMNS(Sales[Shop], \"a\", MIN(Sales[Id]) - 9007199254740992, \
             \"b\", MAX(Sales[Id]) - 9007199254740992) ORDER BY Sales[Shop]";
    let told = ask(q);
    let (least, most) = (&told[0]["[a]"], &told[0]["[b]"]);
    let want = (&json!(0), &json!(LARGE - 2_000_001));
    assert_eq!((least, most), want, "{told}");
    // (the expression did make them, and they do not tell the two apart)
    assert!(summed(&s, "id") > 0);
}
