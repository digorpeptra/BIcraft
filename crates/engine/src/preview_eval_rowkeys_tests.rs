//! Filters on the rows of a small table read as codes of its key ([`super::Engine::row_codes`]):
//! running totals over `ALL('Date')` share one grouped scan, and random filters over a snowflake
//! (facts without a row, rows without a parent, blank and repeated keys, both directions, an
//! inactive relationship) answer as the reference evaluator does, cold and warm.

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::super::store::ColData;
use super::once_tests::{Rng, check, env};
use crate::Session;

/// `F` (facts) → `A` (rows of a small table) → `B` (their parents); `F[BKey]` → `B` is inactive.
/// `odd`: 1, a blank among `A`'s keys; 2, a repeated one (the relationship is then many-to-many);
/// 3, filters go both ways between `F` and `A`.
fn snowflake(r: &mut Rng, rows: u64, odd: u64) -> Session {
    let mut s = Session::new();
    let mut steps: Vec<(&str, Value)> = vec![("model.new", json!({"name": "Keys"}))];
    let tables: [(&str, &[(&str, &str)]); 3] = [
        (
            "F",
            &[
                ("AKey", "int64"),
                ("BKey", "int64"),
                ("Qty", "int64"),
                ("Amt", "decimal"),
                ("Kind", "string"),
            ],
        ),
        (
            "A",
            &[
                ("Key", "int64"),
                ("BKey", "int64"),
                ("Day", "int64"),
                ("Cat", "string"),
            ],
        ),
        ("B", &[("Key", "int64"), ("Region", "string")]),
    ];
    for (t, cols) in tables {
        steps.push((
            "table.add",
            json!({"name": t, "partition": {"source_type": "m", "expression": "#table({}, {})"}}),
        ));
        for (c, ty) in cols {
            steps.push(("column.add", json!({"table": t, "name": c, "data_type": ty})));
        }
    }
    let mut to_a = json!({"from": "F[AKey]", "to": "A[Key]"});
    if odd == 2 {
        to_a["to_cardinality"] = json!("many");
    }
    if odd == 3 {
        to_a["cross_filter"] = json!("both");
    }
    steps.push(("relationship.add", to_a));
    steps.push(("relationship.add", json!({"from": "A[BKey]", "to": "B[Key]"})));
    steps.push((
        "relationship.add",
        json!({"from": "F[BKey]", "to": "B[Key]", "active": false}),
    ));
    for (id, p) in steps {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    }
    let parents = 9u64;
    let some = |r: &mut Rng, n: u64| match r.below(14) {
        0 => CellValue::Null,
        1 => CellValue::Int(5_000),
        _ => CellValue::Int(r.below(n) as i64),
    };
    let text = |r: &mut Rng, xs: &[&str]| match r.below(9) {
        0 => CellValue::Null,
        _ => CellValue::Text(r.pick(xs).to_string()),
    };
    let mut f: [Vec<CellValue>; 5] = Default::default();
    let facts = 300 + r.below(900);
    for _ in 0..facts {
        // (keys from the last rows only now and then: some rows have no fact)
        f[0].push(some(r, rows - rows / 8));
        f[1].push(some(r, parents));
        f[2].push(some(r, 9));
        f[3].push(CellValue::Decimal(r.below(400) as i64 * 2_500 - 300_000));
        f[4].push(text(r, &["x", "y", "z"]));
    }
    let mut a: [Vec<CellValue>; 4] = Default::default();
    for k in 0..rows {
        // the keys in no order
        let key = (k * 7 + 3) % rows;
        a[0].push(match (odd, k) {
            (1, 5) => CellValue::Null,
            (2, 5) => a[0][4].clone(),
            _ => CellValue::Int(key as i64),
        });
        a[1].push(some(r, parents));
        a[2].push(CellValue::Int((key / 2) as i64));
        a[3].push(text(r, &["p", "q", "r", "s"]));
    }
    let b = [
        (0..parents).map(|k| CellValue::Int(k as i64)).collect(),
        (0..parents).map(|_| text(r, &["N", "S"])).collect::<Vec<_>>(),
    ];
    let put = |t: usize, n: u64, cols: Vec<Vec<CellValue>>| {
        let (name, names) = tables[t];
        let cols = names
            .iter()
            .zip(cols)
            .map(|((c, _), v)| (c.to_string(), ColData::from_stored(v).unwrap()))
            .collect();
        super::super::inject_table(&s, name, n as usize, cols);
    };
    put(0, facts, f.into());
    put(1, rows, a.into());
    put(2, parents, b.into());
    s
}

/// The model of a seed, whose last digit says what is odd in it.
pub(super) fn seeded(seed: u64) -> Session {
    snowflake(&mut Rng(seed), 30, seed % 10)
}

fn condition(r: &mut Rng, t: &str) -> String {
    let one = |r: &mut Rng| match (t, r.below(6)) {
        ("A", 0) => "A[Key] >= MIN(A[Key]) - 3".to_string(),
        ("A", 1) => format!("A[Cat] <> \"{}\"", r.pick(&["p", "q"])),
        ("A", 2) => "A[Day] = MAX(A[Day]) || A[Cat] = \"r\"".to_string(),
        ("A", 3) => "A[Key] <= MAX(F[AKey])".to_string(),
        ("A", _) => format!("A[Day] {} MAX(A[Day])", r.pick(&["<=", "<", ">", "<>"])),
        (_, 0) => "B[Region] = MAX(B[Region])".to_string(),
        (_, 1) => "ISBLANK(B[Key]) || B[Key] > MIN(A[BKey])".to_string(),
        _ => format!("B[Key] {} MAX(B[Key])", r.pick(&["<=", "<", ">"])),
    };
    let first = one(r);
    match r.below(4) {
        0 => format!("({first}) && ({})", one(r)),
        1 => format!("({first}) || ({})", one(r)),
        _ => first,
    }
}

fn filter(r: &mut Rng) -> String {
    let t = r.pick(&["A", "A", "A", "B"]);
    let cond = condition(r, t);
    let src = r.pick(&["ALL({})", "ALL({})", "ALLSELECTED({})", "{}", "ALLNOBLANKROW({})"]);
    let f = format!("FILTER({}, {cond})", src.replace("{}", t));
    match r.below(6) {
        0 => format!("KEEPFILTERS({f})"),
        _ => f,
    }
}

#[test]
fn filters_on_a_small_tables_rows_match_the_reference() {
    let mut r = Rng(env("BICRAFT_FUZZ_SEED", 0x235));
    let cases = env("BICRAFT_FUZZ_CASES", 260);
    let mut s = Session::new();
    let mut answered = 0u64;
    for i in 0..cases {
        if i % 20 == 0 {
            let rows = 24 + r.below(60);
            s = snowflake(&mut r, rows, (i / 20) % 5);
        }
        let value = r.pick(&[
            "SUM(F[Qty])",
            "SUM(F[Amt])",
            "COUNTROWS(F)",
            "DISTINCTCOUNT(F[Qty])",
            "MIN(F[Amt])",
            "MAX(F[Kind])",
            "AVERAGE(F[Amt])",
            "MEDIAN(F[Qty])",
            "SUMX(F, F[Amt] - F[Qty] * F[Amt])",
            "SUMX(F, F[Qty] * RELATED(A[Day]))",
            "COUNTROWS(A)",
            "COUNTROWS(VALUES(F[Kind]))",
        ]);
        let more = match r.below(8) {
            0 => ", USERELATIONSHIP(F[BKey], B[Key])".to_string(),
            1 => format!(", {}", filter(&mut r)),
            2 => ", F[Kind] = \"x\"".to_string(),
            3 => ", A[Cat] IN {\"p\", \"r\"}".to_string(),
            4 => ", REMOVEFILTERS(B)".to_string(),
            _ => String::new(),
        };
        let m = format!("CALCULATE({value}, {}{more})", filter(&mut r));
        let by = r.pick(&[
            "A[Key]",
            "A[Key]",
            "A[Day]",
            "B[Key]",
            "F[Kind], A[Day]",
            "A[Cat], B[Region]",
        ]);
        let q = match r.below(4) {
            0 => format!("DEFINE MEASURE F[M] = {m} EVALUATE ADDCOLUMNS(ALL(A[Key]), \"m\", [M])"),
            1 => format!(
                "DEFINE MEASURE F[M] = {m} EVALUATE SUMMARIZECOLUMNS({by}, TREATAS({{\"p\", \"q\"}}, A[Cat]), \"m\", [M])"
            ),
            _ => format!(
                "DEFINE MEASURE F[M] = {m} EVALUATE SUMMARIZECOLUMNS({by}, \"m\", [M], \"n\", [M] + 0)"
            ),
        };
        answered += u64::from(check(&mut s, &q).is_ok());
    }
    assert!(answered * 10 > cases * 9, "{answered} of {cases}");
}

/// Rows of `F` the storage engine reads for `q`, and the facts it holds.
fn scanned(s: &mut Session, q: &str) -> u64 {
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let p = json!({"query": q, "detail": true});
    let out = super::query::without_time_budget(|| s.execute("dax.evaluate", &p)).unwrap();
    out["detail"]["rows_scanned"].as_u64().unwrap()
}

/// A running total reads the facts a few times, not once per cell; a filter that is the same in
/// every cell and a distinct count of many values read them as they did, without a group per row
/// of the small table.
#[test]
fn a_running_total_over_a_whole_table_shares_its_scans() {
    let _evaluator = crate::preview::by_evaluator();
    let mut r = Rng(0x236);
    let mut s = snowflake(&mut r, 400, 0);
    let one = scanned(&mut s, "EVALUATE ROW(\"n\", SUM(F[Qty]))");
    for (src, of) in [
        ("ALL(A)", "SUM(F[Qty])"),
        ("ALLSELECTED(A)", "SUM(F[Qty])"),
        ("ALL(A)", "DISTINCTCOUNT(F[Amt])"),
        ("ALL(A)", "MEDIAN(F[Amt])"),
    ] {
        let m = format!("CALCULATE({of}, FILTER({src}, A[Day] <= MAX(A[Day])))");
        let q = format!("EVALUATE SUMMARIZECOLUMNS(A[Day], \"m\", {m})");
        let n = scanned(&mut s, &q);
        assert!(n < one * 40, "{n} rows read for 200 cells, {one} for one: {q}");
        check(&mut s, &q).unwrap();
    }
    for q in [
        "EVALUATE SUMMARIZECOLUMNS(F[Kind], \"m\", CALCULATE(SUM(F[Qty]), FILTER(ALL(A), A[Day] < 90)))",
        // (the rows of each value, for each row of the small table, cost more to fold than the facts to
        // scan: nothing is kept of them from one cell to the next, as it is for a distinct count)
        "EVALUATE SUMMARIZECOLUMNS(A[Day], \"m\", CALCULATE(STDEV.P(F[Amt]), FILTER(ALL(A), A[Day] <= MAX(A[Day]))))",
    ] {
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let p = json!({"query": q, "detail": true});
        let out = super::query::without_time_budget(|| s.execute("dax.evaluate", &p)).unwrap();
        let requests = out["detail"]["requests"].as_array().unwrap();
        let by_key = |x: &Value| x["group_by"].as_array().unwrap().contains(&json!("'A'[Key]"));
        assert!(!requests.iter().any(by_key), "{q}: {requests:?}");
    }
}
