//! What the plan by blocks says it takes, beside what it does (G1089, G1136, G1154): the keys and the pairs of a join, the order of
//! rows put one after the other, the cells kept for the next question.
//!
//! Role: test memory (batch)

use bicraft_mem::Pool;
use serde_json::json;

use super::tests::by_blocks;
use crate::Session;

/// A session whose table `T` has `rows` different whole numbers and as many texts.
fn session(rows: usize) -> Session {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Told"})).unwrap();
    let table = format!(
        "SELECTCOLUMNS(GENERATESERIES(1, {rows}), \"n\", [Value] * 7, \"t\", \"text \" & [Value], \"q\", MOD([Value], 5), \"g\", INT([Value] / 3))"
    );
    let made = json!({"source_type": "calculated", "expression": table});
    s.execute("table.add", &json!({"name": "T", "partition": made}))
        .unwrap();
    s
}

/// The most that `q` reserved, and the number it answers.
fn reserved(s: &mut Session, q: &str) -> (usize, f64) {
    let p: &'static Pool = Box::leak(Box::new(Pool::new()));
    p.set_limit(Some(usize::MAX >> 1));
    s.execute("dax.clear_cache", &json!({})).unwrap();
    s.preview.lock().memory.pool = Some(p);
    let (got, why) = by_blocks(s, q);
    assert_eq!(why, None, "{q}");
    let got = got.unwrap_or_else(|e| panic!("{q}: {e}"));
    let rows = &got["results"][0]["rows"];
    let x = rows[0]["[x]"].as_f64();
    let took = s.execute("dax.memory", &json!({})).unwrap()["query"]["last_peak_bytes"].clone();
    let took = usize::try_from(took.as_u64().unwrap()).unwrap();
    (took, x.unwrap_or_else(|| panic!("{q}: {rows}")))
}

/// A table joined with itself on a column of many values reserves the keys it numbers and the pairs it makes, not its rows alone:
/// 335 MB were taken for 36 reserved, and a program under a small limit was ended.
#[test]
fn a_table_joined_with_itself_says_what_it_takes() {
    const ROWS: usize = 60_000;
    let mut s = session(ROWS);
    for c in ["n", "t"] {
        let one = "EVALUATE VAR p = VALUES(T[#]) RETURN ROW(\"x\", SUMX(ADDCOLUMNS(p, \"r\", 1), [r]))";
        let joined = "EVALUATE VAR p = VALUES(T[#]) RETURN ROW(\"x\", SUMX(ADDCOLUMNS(p, \"r\", \
                      COUNTX(FILTER(p, T[#] = EARLIER(T[#])), T[#])), [r]))";
        let (alone, _) = reserved(&mut s, &one.replace('#', c));
        let (peak, rows) = reserved(&mut s, &joined.replace('#', c));
        assert_eq!(rows, ROWS as f64, "{c}");
        let keys = super::cols::grouped_bytes(ROWS, false);
        assert!(
            peak > alone + keys,
            "{c}: {peak} reserved, {alone} without the join, {keys} for its keys"
        );
    }
}

/// Thousands of tables one in another are answered, and let go of, in the stack there is.
#[test]
fn thousands_of_unions_one_in_another_are_answered() {
    let mut s = session(3);
    let chain = |step: &str| {
        let vars: String = (1..=2_000)
            .map(|i| format!(" VAR v{i} = {}", step.replace('#', &format!("v{}", i - 1))))
            .collect();
        format!("EVALUATE ROW(\"x\", VAR v0 = VALUES(T[n]){vars} RETURN COUNTROWS(v2000))")
    };
    let (_, rows) = reserved(&mut s, &chain("UNION(#, {1})"));
    assert_eq!(rows, 2_003.0);
    let (_, rows) = reserved(&mut s, &chain("UNION(TOPN(3, #, [n], ASC), {1})"));
    assert!(rows >= 4.0, "{rows}");
}

/// The cells of an expression kept for the next question are reserved by the one that made them, until it ends.
#[test]
fn the_cells_kept_are_counted_with_the_question() {
    let mut s = session(50_000);
    let mut some = 0;
    for (by, x) in [
        ("q", "AVERAGEX(T, IF(T[q] > 1, T[n] * 2, T[q]))"),
        ("q", "SUMX(T, IF(T[q] > 1, T[q] * T[n], 0))"),
        ("q", "SUMX(T, T[q] * T[n])"),
        ("g", "SUMX(T, IF(T[q] > 1, T[q] * T[n], 0))"),
    ] {
        super::run::expressions::TOLD.with(|t| t.set((0, 0)));
        let q = format!("EVALUATE TOPN(1, SUMMARIZECOLUMNS(T[{by}], \"x\", {x}), [x], DESC)");
        reserved(&mut s, &q);
        let (kept, told) = super::run::expressions::TOLD.with(std::cell::Cell::get);
        assert!(told >= kept, "{x}: {told} reserved for {kept} kept");
        some += usize::from(kept > 0);
    }
    assert!(some > 0, "no question kept its cells");
}

/// The time a query is given runs while it is checked: thousands of measures, one of them wrong, are refused for the time and not
/// for the one that was never looked at.
#[test]
fn a_query_is_given_no_more_time_to_be_checked() {
    let mut s = session(3);
    let measures: String = (0..4_000)
        .map(|i| format!(" MEASURE T[m{i}] = SUM(T[n]) + {i}"))
        .collect();
    let q = format!("DEFINE{measures} MEASURE T[last] = NOPE() EVALUATE ROW(\"x\", [m1])");
    let mut asked = |ms: u64| {
        let p = json!({"query": q, "timeout_ms": ms});
        s.execute("dax.evaluate", &p).unwrap_err()
    };
    assert!(asked(600_000).contains("NOPE"));
    let e = asked(1);
    assert!(e.starts_with(super::super::query::OVER_BUDGET), "{e}");
}
