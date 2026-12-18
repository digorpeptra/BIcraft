//! `visual.rows` (#35): a table's rows past the snapshot's, a window at a time, with the whole
//! result's row count and totals; hostile offsets and sizes are refused.

use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// Big(N) of `n` rows, 1 to `n`; on page `Main` a table `t` of N and Sum(Big[N]).
fn session(n: usize) -> Session {
    let mut s = Session::new();
    let big = format!(r#"Table.FromColumns({{List.Numbers(1, {n})}}, {{"N"}})"#);
    for (id, p) in [
        ("model.new", json!({"name": "Rows"})),
        (
            "table.add",
            json!({"name": "Big", "partition": {"source_type": "m", "expression": big}}),
        ),
        (
            "column.add",
            json!({"table": "Big", "name": "N", "data_type": "int64"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
    ] {
        run(&mut s, id, p);
    }
    let r = run(
        &mut s,
        "visual.add",
        json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
               "fields": [{"role": "Values", "field": "Big[N]"}, {"role": "Values", "field": "Sum(Big[N])"}]}),
    );
    let made = r["visual"].as_str().unwrap_or_default().to_string();
    if let Some(v) = s
        .report
        .as_mut()
        .and_then(|r| r.pages.iter_mut().find(|p| p.display_name == "Main"))
        .and_then(|p| p.visuals.iter_mut().find(|v| v.name == made))
    {
        v.name = "t".into();
    }
    s
}

/// Visual `t`'s data in the snapshot.
fn snapshot_data(s: &Session) -> Value {
    let snap = s.snapshot();
    snap["report"]["pages"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|p| p["visuals"].as_array().cloned().unwrap_or_default())
        .find(|v| v["name"] == "t")
        .map(|v| v["data"].clone())
        .unwrap_or_default()
}

fn window(s: &mut Session, offset: usize) -> Value {
    let w = run(
        s,
        "visual.rows",
        json!({"page": "Main", "visual": "t", "offset": offset}),
    );
    assert_eq!(w["data"]["status"], "ok", "{w}");
    assert_eq!(w["data"]["offset"], offset, "{w}");
    w["data"].clone()
}

/// The N of each row.
fn ns(d: &Value) -> Vec<i64> {
    d["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r.get(0).and_then(Value::as_f64).map(|x| x as i64))
        .collect()
}

#[test]
fn windows_read_a_tables_rows_past_the_snapshots() {
    let mut s = session(5000);
    let snap = snapshot_data(&s);
    assert_eq!(snap["status"], "ok", "{snap}");
    assert_eq!(snap["total_rows"], 5000);
    let first = ns(&snap);
    assert_eq!(first.len(), 1000);
    // the first window is the snapshot's rows, in the same order
    assert_eq!(ns(&window(&mut s, 0)), first);
    // the windows together hold every row once, in the visual's order, each with the whole
    // result's row count and total
    let mut all: Vec<i64> = Vec::new();
    for offset in (0..5000).step_by(1000) {
        let d = window(&mut s, offset);
        assert_eq!(d["total_rows"], 5000, "{offset}");
        assert_eq!(d["totals"], snap["totals"], "{offset}");
        assert_eq!(d["truncated"], offset + 1000 < 5000, "{offset}");
        all.extend(ns(&d));
    }
    assert_eq!(all.len(), 5000);
    let mut sorted = all.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted, (1..=5000).collect::<Vec<i64>>());
    // a window from any row continues the order: its first row follows the row before it
    let d = window(&mut s, 4990);
    assert_eq!(ns(&d), all.get(4990..).unwrap_or_default());
    // past the last row: no rows, the same count
    let d = window(&mut s, 7000);
    assert!(ns(&d).is_empty(), "{d}");
    assert_eq!(d["total_rows"], 5000);
}

#[test]
fn hostile_offsets_and_sizes_are_refused() {
    let mut s = session(50);
    for bad in [
        json!({"page": "Main", "visual": "t", "offset": -1}),
        json!({"page": "Main", "visual": "t", "offset": 1.5}),
        json!({"page": "Main", "visual": "t", "offset": "10"}),
        json!({"page": "Main", "visual": "t", "offset": 2_000_000_001u64}),
        json!({"page": "Main", "visual": "t", "offset": u64::MAX}),
        json!({"page": "Main", "visual": "t", "offset": 1e300}),
        json!({"page": "Main", "visual": "t", "limit": 0}),
        json!({"page": "Main", "visual": "t", "limit": 1001}),
        json!({"page": "Main", "visual": "t", "limit": null, "rows": 5}),
        json!({"page": "Main", "visual": "nope"}),
        json!({"page": "Nope", "visual": "t"}),
        json!({"page": 99, "visual": "t"}),
        json!({"visual": "t"}),
        json!([]),
    ] {
        assert!(s.execute("visual.rows", &bad).is_err(), "{bad}");
    }
    // the largest offset taken is no error
    let w = run(
        &mut s,
        "visual.rows",
        json!({"page": "Main", "visual": "t", "offset": 2_000_000_000u64, "limit": 1}),
    );
    assert!(ns(&w["data"]).is_empty(), "{w}");
    // without a report
    let mut empty = Session::new();
    assert!(
        empty
            .execute("visual.rows", &json!({"page": 0, "visual": "t"}))
            .is_err()
    );
}
