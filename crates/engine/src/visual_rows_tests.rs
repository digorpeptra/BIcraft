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
    snapshot_data_of(s, "t")
}

/// Visual `name`'s data in the snapshot.
fn snapshot_data_of(s: &Session, name: &str) -> Value {
    let snap = s.snapshot();
    snap["report"]["pages"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|p| p["visuals"].as_array().cloned().unwrap_or_default())
        .find(|v| v["name"] == name)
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

/// `as_table`: the rows of any visual as a table lists them, one per row of its result past those
/// the snapshot gives, without its subtotals, totals and highlights (Show as a table).
#[test]
fn any_visuals_rows_are_read_as_a_table_lists_them() {
    let mut s = session(2500);
    for (ty, group, value) in [
        ("clusteredColumnChart", "Category", "Y"),
        ("pieChart", "Category", "Y"),
        ("pivotTable", "Rows", "Values"),
        ("tableEx", "Values", "Values"),
    ] {
        let r = run(
            &mut s,
            "visual.add",
            json!({"page": "Main", "visual_type": ty, "x": 0, "y": 0, "width": 300, "height": 200,
                   "fields": [{"role": group, "field": "Big[N]"}, {"role": value, "field": "Sum(Big[N])"}]}),
        );
        let name = r["visual"].as_str().unwrap_or_default().to_string();
        for (field, down) in [("Big[N]", false), ("Sum(Big[N])", true)] {
            run(
                &mut s,
                "visual.set_sort",
                json!({"page": "Main", "visual": name, "field": field}),
            );
            let mut all: Vec<i64> = Vec::new();
            for offset in (0..2500).step_by(1000) {
                let w = run(
                    &mut s,
                    "visual.rows",
                    json!({"page": "Main", "visual": name, "offset": offset, "as_table": true}),
                );
                let d = &w["data"];
                assert_eq!(d["status"], "ok", "{ty} {field}: {d}");
                assert_eq!(d["total_rows"], 2500, "{ty} {field}");
                assert_eq!(d["truncated"], offset + 1000 < 2500, "{ty} {field}");
                for k in ["subtotals", "totals", "highlights", "categories", "body"] {
                    assert!(d.get(k).is_none(), "{ty} {field}: {k}");
                }
                all.extend(ns(d));
            }
            let mut want: Vec<i64> = (1..=2500).collect();
            if down {
                want.reverse();
            }
            assert_eq!(all, want, "{ty} {field}");
        }
    }
    for p in [
        json!({"page": "Main", "visual": "t", "as_table": "yes"}),
        json!({"page": "Main", "visual": "t", "as_table": true, "search": "1"}),
    ] {
        assert!(s.execute("visual.rows", &p).is_err(), "{p}");
    }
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

/// Big(N, R) of 4,950 rows, N 0 to 4,949 and R = N div 99 (50 regions of 99); on page `Main` a
/// matrix `m` of R and N in rows and Sum(Big[N]), expanded: 5,000 body rows (each region's row
/// with its subtotal, then its 99 items).
fn matrix_session() -> Session {
    matrix_session_of(4950, 99)
}

/// [`matrix_session`] of `n` rows, R = N div `per`.
fn matrix_session_of(n: usize, per: usize) -> Session {
    let mut s = Session::new();
    let big = format!(
        r#"Table.AddColumn(Table.FromColumns({{List.Numbers(0, {n})}}, {{"N"}}), "R", each Number.IntegerDivide([N], {per}))"#
    );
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
        (
            "column.add",
            json!({"table": "Big", "name": "R", "data_type": "int64"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
    ] {
        run(&mut s, id, p);
    }
    let r = run(
        &mut s,
        "visual.add",
        json!({"page": "Main", "visual_type": "pivotTable", "x": 0, "y": 0, "width": 400, "height": 300,
               "fields": [{"role": "Rows", "field": "Big[R]"}, {"role": "Rows", "field": "Big[N]"},
                          {"role": "Values", "field": "Sum(Big[N])"}]}),
    );
    let made = r["visual"].as_str().unwrap_or_default().to_string();
    run(
        &mut s,
        "visual.expand",
        json!({"page": "Main", "visual": made, "all": true}),
    );
    if let Some(v) = s
        .report
        .as_mut()
        .and_then(|r| r.pages.iter_mut().find(|p| p.display_name == "Main"))
        .and_then(|p| p.visuals.iter_mut().find(|v| v.name == made))
    {
        v.name = "m".into();
    }
    s
}

fn matrix_window(s: &mut Session, offset: usize) -> Value {
    let w = run(
        s,
        "visual.rows",
        json!({"page": "Main", "visual": "m", "offset": offset}),
    );
    assert_eq!(w["data"]["status"], "ok", "{w}");
    w["data"].clone()
}

/// The rows of level `rows` (row fields kept) of a matrix window's subtotals.
fn level(d: &Value, rows: u64) -> Vec<Value> {
    d["subtotals"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|l| l["rows"] == rows && l["columns"] == 0)
        .and_then(|l| l["data"].as_array().cloned())
        .unwrap_or_default()
}

/// Each row's (R, N, Sum).
fn rns(rows: &[Value]) -> Vec<(i64, i64, f64)> {
    let n = |x: &Value| x.as_f64().map_or(-1, |f| f as i64);
    rows.iter()
        .map(|r| (n(&r[0]), n(&r[1]), r[2].as_f64().unwrap_or(f64::NAN)))
        .collect()
}

#[test]
fn windows_read_a_matrixs_body_rows_past_the_snapshots() {
    let mut s = matrix_session();
    // the snapshot holds the first 1,000 of the 4,950 data rows
    let d = matrix_window(&mut s, 0);
    assert_eq!(d["body"]["rows"], 5000, "{}", d["body"]);
    assert_eq!(d["body"]["depth"], 2, "{}", d["body"]);
    // the windows hold every body row once: each region's subtotal and its items, with the
    // whole matrix's grand total
    let (mut leaves, mut regions, mut count) = (Vec::new(), Vec::new(), 0);
    for offset in (0..5000).step_by(1000) {
        let d = matrix_window(&mut s, offset);
        assert_eq!(d["truncated"], offset + 1000 < 5000, "{offset}");
        assert_eq!(rns(&level(&d, 0)), vec![(-1, -1, 12_248_775.0)], "{offset}");
        count += d["body"]["count"].as_u64().unwrap_or(0);
        for (r, n, sum) in rns(d["rows"].as_array().map_or(&[][..], Vec::as_slice)) {
            assert_eq!((r, n as f64), (n / 99, sum), "{offset}");
            leaves.push(n);
        }
        for (r, _, sum) in rns(&level(&d, 1)) {
            // a region above the window's first row comes again in the next one
            if regions.last() != Some(&r) {
                regions.push(r);
            }
            let first = r * 99;
            assert_eq!(sum, ((first..first + 99).sum::<i64>()) as f64, "R{r}");
        }
    }
    assert_eq!(count, 5000);
    leaves.sort_unstable();
    leaves.dedup();
    assert_eq!(leaves, (0..4950).collect::<Vec<i64>>());
    assert_eq!(regions, (0..50).collect::<Vec<i64>>());
    // a window from an item's row starts on it, under its region (one row above it)
    let d = matrix_window(&mut s, 4050);
    assert_eq!(d["body"]["lead"], 1, "{}", d["body"]);
    assert_eq!(d["body"]["count"], 950, "{}", d["body"]);
    assert_eq!(
        rns(d["rows"].as_array().map_or(&[][..], Vec::as_slice))
            .first()
            .map(|x| x.1),
        Some(40 * 99 + 49)
    );
    assert_eq!(rns(&level(&d, 1)).first().map(|x| x.0), Some(40));
    // the last one ends the matrix: the last item last
    assert_eq!(
        rns(d["rows"].as_array().map_or(&[][..], Vec::as_slice))
            .last()
            .map(|x| x.1),
        Some(4949)
    );
    assert_eq!(d["truncated"], false);
    // past the last body row: no rows, the same count
    let d = matrix_window(&mut s, 9000);
    assert_eq!(d["body"]["count"], 0, "{}", d["body"]);
    assert_eq!(d["body"]["rows"], 5000, "{}", d["body"]);
    assert!(d["rows"].as_array().is_some_and(Vec::is_empty), "{d}");
    // the largest offset taken: no rows, no error
    let w = run(
        &mut s,
        "visual.rows",
        json!({"page": "Main", "visual": "m", "offset": 2_000_000_000u64, "limit": 1}),
    );
    assert_eq!(w["data"]["body"]["count"], 0, "{w}");
}

/// Big(N, K, S, P) of 8,000 rows: N 0 to 8,999 less A's past N 6,000, K = "K" and N div 3 on
/// four digits (3,000 categories), S = A, B or C by N mod 3, P = "P" and N mod 2; on page `Main`
/// chart `c` of type `ty` with `cat` on its axis, `well` (a role) of `field`, and Sum(Big[N]).
fn chart_session(ty: &str, cat: &str, well: &str, field: &str) -> Session {
    visual_session(
        ty,
        json!([{"role": "Category", "field": cat}, {"role": well, "field": field},
               {"role": "Y", "field": "Sum(Big[N])"}]),
    )
}

/// Big as [`chart_session`]'s; on page `Main` visual `c` of type `ty` and fields `fields`.
fn visual_session(ty: &str, fields: Value) -> Session {
    let mut s = Session::new();
    let big = r#"let
        t = Table.FromColumns({List.Numbers(0, 9000)}, {"N"}),
        k = Table.AddColumn(t, "K", each "K" & Text.PadStart(Text.From(Number.IntegerDivide([N], 3)), 4, "0")),
        s = Table.AddColumn(k, "S", each {"A", "B", "C"}{Number.Mod([N], 3)}),
        p = Table.AddColumn(s, "P", each "P" & Text.From(Number.Mod([N], 2)))
    in Table.SelectRows(p, each not ([S] = "A" and [N] >= 6000))"#;
    for (id, p) in [
        ("model.new", json!({"name": "Chart"})),
        (
            "table.add",
            json!({"name": "Big", "partition": {"source_type": "m", "expression": big}}),
        ),
        (
            "column.add",
            json!({"table": "Big", "name": "N", "data_type": "int64"}),
        ),
        (
            "column.add",
            json!({"table": "Big", "name": "K", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Big", "name": "S", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Big", "name": "P", "data_type": "string"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
    ] {
        run(&mut s, id, p);
    }
    let r = run(
        &mut s,
        "visual.add",
        json!({"page": "Main", "visual_type": ty, "x": 0, "y": 0, "width": 400, "height": 300,
               "fields": fields}),
    );
    let made = r["visual"].as_str().unwrap_or_default().to_string();
    if let Some(v) = s
        .report
        .as_mut()
        .and_then(|r| r.pages.iter_mut().find(|p| p.display_name == "Main"))
        .and_then(|p| p.visuals.iter_mut().find(|v| v.name == made))
    {
        v.name = "c".into();
    }
    s
}

fn chart_window(s: &mut Session, offset: usize) -> Value {
    let w = run(
        s,
        "visual.rows",
        json!({"page": "Main", "visual": "c", "offset": offset}),
    );
    assert_eq!(w["data"]["status"], "ok", "{w}");
    w["data"].clone()
}

/// Each row's category, in order.
fn ks(d: &Value) -> Vec<String> {
    d["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r.get(0).and_then(Value::as_str).map(str::to_string))
        .collect()
}

/// The categories of rows `ks`, in order of first appearance.
fn firsts(ks: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for k in ks {
        if !out.contains(k) {
            out.push(k.clone());
        }
    }
    out
}

#[test]
fn windows_read_a_charts_categories_past_the_snapshots() {
    let mut s = chart_session("clusteredBarChart", "Big[K]", "Series", "Big[S]");
    // the snapshot holds 1,000 of the 8,000 rows: some of the 3,000 categories only (sorted by
    // the values, it does not count the rows past them)
    let snap = snapshot_data_of(&s, "c");
    assert_eq!(snap["truncated"], true, "{}", snap["truncated"]);
    assert_eq!(snap["rows"].as_array().map(Vec::len), Some(1000));
    // the windows hold every category once, every series of each, in the chart's order, with
    // the legend's values over the whole result
    let mut cats: Vec<String> = Vec::new();
    let mut offset = 0;
    while offset < 3000 {
        let d = chart_window(&mut s, offset);
        let w = &d["categories"];
        assert_eq!(w["all"], 3000, "{w}");
        assert_eq!(w["offset"], offset, "{w}");
        assert_eq!(w["lead"], 0, "{w}");
        let mut series: Vec<String> = w["series"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect();
        series.sort();
        assert_eq!(series, ["A", "B", "C"], "{w}");
        let here = firsts(&ks(&d));
        assert_eq!(w["count"], here.len(), "{w}");
        assert!(!here.is_empty() && here.len() <= 1000, "{w}");
        assert_eq!(d["truncated"], offset + here.len() < 3000, "{offset}");
        // every row of a category: three series before K2000, two from it
        for k in &here {
            let n = ks(&d).iter().filter(|x| *x == k).count();
            assert_eq!(n, if k.as_str() < "K2000" { 3 } else { 2 }, "{k}");
        }
        offset += here.len();
        cats.extend(here);
    }
    assert_eq!(cats.len(), 3000);
    let mut sorted = cats.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), 3000);
    // a window from any category continues the order
    let d = chart_window(&mut s, 2990);
    assert_eq!(firsts(&ks(&d)), cats.get(2990..).unwrap_or_default());
    // past the last category: none, the same count; the largest offset is no error
    let d = chart_window(&mut s, 5000);
    assert!(ks(&d).is_empty(), "{d}");
    assert_eq!(d["categories"]["all"], 3000);
    let w = run(
        &mut s,
        "visual.rows",
        json!({"page": "Main", "visual": "c", "offset": 2_000_000_000u64, "limit": 1}),
    );
    assert_eq!(w["data"]["categories"]["count"], 0, "{w}");
}

#[test]
fn windows_read_a_waterfalls_steps_past_the_snapshots() {
    let mut s = chart_session("waterfallChart", "Big[K]", "Breakdown", "Big[P]");
    let first = chart_window(&mut s, 0);
    let all = first["categories"]["steps"]["all"].as_u64().unwrap_or(0) as usize;
    assert!(all > 3000, "{}", first["categories"]);
    // the windows' steps follow one another to the last; each window after the first gives the
    // category its first steps change from, before its own
    let (mut offset, mut cats) = (0usize, 0usize);
    while offset < all {
        let d = chart_window(&mut s, offset);
        let w = &d["categories"];
        assert_eq!(w["steps"]["offset"], offset, "{w}");
        let held = w["steps"]["count"].as_u64().unwrap_or(0) as usize;
        assert!(held > 0 && held <= 1000, "{w}");
        let here = firsts(&ks(&d));
        let lead = usize::from(offset > 0);
        assert_eq!(w["lead"], lead, "{w}");
        assert_eq!(
            here.len(),
            lead + w["count"].as_u64().unwrap_or(0) as usize,
            "{w}"
        );
        cats += here.len() - lead;
        offset += held;
    }
    assert_eq!(offset, all);
    assert_eq!(cats, 3000);
    // a window asked from inside a category starts on that category's first step
    let d = chart_window(&mut s, 1001);
    let w = &d["categories"]["steps"];
    let at = w["offset"].as_u64().unwrap_or(0);
    assert!(at <= 1001 && at > 990, "{w}");
}

#[test]
fn charts_whose_categories_are_not_one_to_one_are_refused() {
    // a waterfall without a breakdown fits its steps
    let mut s = chart_session("waterfallChart", "Big[K]", "Tooltips", "Sum(Big[N])");
    let r = run(
        &mut s,
        "visual.rows",
        json!({"page": "Main", "visual": "c", "offset": 0}),
    );
    assert_eq!(r["data"]["status"], "unsupported", "{r}");
}

/// A window of small multiples names the legend's values over the whole result, in the same order whatever
/// panels it has, so that a series keeps its colour from one window to the next (G315).
#[test]
fn a_window_of_small_multiples_names_every_series() {
    let mut s = visual_session(
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Big[K]"}, {"role": "Series", "field": "Big[S]"}, {"role": "Y", "field": "Sum(Big[N])"}]),
    );
    run(
        &mut s,
        "visual.small_multiples",
        json!({"page": "Main", "visual": "c", "field": "Big[K]", "rows": 2, "columns": 3}),
    );
    let first = chart_window(&mut s, 0)["multiples"]["series"].clone();
    // (three texts before K2000, two of them from it)
    assert_eq!(first.as_array().map(Vec::len), Some(3), "{first}");
    assert_eq!(chart_window(&mut s, 2900)["multiples"]["series"], first);
}

#[test]
fn windows_read_a_charts_small_multiples_past_the_snapshots() {
    // a column chart of S split by K: 3,000 multiples over 8,000 rows, the snapshot 1,000 of
    // them; its windows are ranges of its multiples in the grid's order, each with every row of
    // its panel, and reach the last
    let mut s = visual_session(
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Big[S]"}, {"role": "Y", "field": "Sum(Big[N])"}]),
    );
    run(
        &mut s,
        "visual.small_multiples",
        json!({"page": "Main", "visual": "c", "field": "Big[K]", "rows": 2, "columns": 3}),
    );
    let snap = snapshot_data_of(&s, "c");
    assert_eq!(snap["truncated"], true, "{}", snap["truncated"]);
    let mi = snap["columns"]
        .as_array()
        .and_then(|c| c.iter().position(|c| c["role"] == "Rows"))
        .unwrap_or(usize::MAX);
    let of = |d: &Value| -> Vec<String> {
        d["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r.get(mi).and_then(Value::as_str).map(str::to_string))
            .collect()
    };
    let mut multiples: Vec<String> = Vec::new();
    while multiples.len() < 3000 {
        let d = chart_window(&mut s, multiples.len());
        let w = &d["multiples"];
        assert_eq!(w["all"], 3000, "{w}");
        assert_eq!(w["offset"], multiples.len(), "{w}");
        let rows = of(&d);
        let here = firsts(&rows);
        assert_eq!(w["count"], here.len(), "{w}");
        assert!(!here.is_empty(), "{w}");
        // every row of each multiple: three before K2000, two from it
        for k in &here {
            let n = rows.iter().filter(|x| *x == k).count();
            assert_eq!(n, if k.as_str() < "K2000" { 3 } else { 2 }, "{k}");
        }
        multiples.extend(here);
    }
    assert_eq!(multiples.first().map(String::as_str), Some("K0000"));
    assert_eq!(multiples.last().map(String::as_str), Some("K2999"));
    assert!(multiples.windows(2).all(|p| p[0] < p[1]), "in the grid's order");
    // past the last multiple: an empty window
    let d = chart_window(&mut s, 5000);
    assert_eq!(d["multiples"]["count"], 0, "{d}");
}

#[test]
fn windows_read_an_axis_expanded_two_levels_past_the_snapshots() {
    // a column chart's axis expanded from S down to K: 8,000 categories (S, K), the snapshot
    // 1,000 of them; its windows are ranges of those pairs, each row with its value at both
    // levels, so a group cut by a window's edge keeps its label, and they reach the last
    let mut s = visual_session(
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Big[S]"}, {"role": "Category", "field": "Big[K]"},
               {"role": "Y", "field": "Sum(Big[N])"}]),
    );
    // both levels shown, as Expand all down one level marks them
    let pages = &mut s.report.as_mut().unwrap().pages;
    let v = pages.iter_mut().flat_map(|p| &mut p.visuals).next().unwrap();
    let mut query = bicraft_report::query::effective(v).unwrap();
    for p in query["queryState"]["Category"]["projections"]
        .as_array_mut()
        .unwrap()
    {
        p["active"] = json!(true);
    }
    v.visual_extra.insert("query".into(), query);
    let snap = snapshot_data_of(&s, "c");
    assert_eq!(snap["truncated"], true, "{}", snap["truncated"]);
    let mut pairs: Vec<String> = Vec::new();
    let mut cut_groups = 0;
    while pairs.len() < 8000 {
        let d = chart_window(&mut s, pairs.len());
        let w = &d["categories"];
        assert_eq!(w["all"], 8000, "{w}");
        assert_eq!(w["offset"], pairs.len(), "{w}");
        let here: Vec<String> = d["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| {
                let (s, k) = (r[0].as_str().unwrap_or(""), r[1].as_str().unwrap_or(""));
                assert!(!s.is_empty() && !k.is_empty(), "{r}");
                format!("{s} {k}")
            })
            .collect();
        assert_eq!(w["count"], here.len(), "{w}");
        assert!(!here.is_empty(), "{w}");
        // a group of S that runs on from the window before keeps its label
        if pairs.last().map(|p| &p[..1]) == here.first().map(|p| &p[..1]) {
            cut_groups += 1;
        }
        pairs.extend(here);
    }
    assert!(cut_groups > 0, "no group was cut by a window's edge");
    let mut all = pairs.clone();
    all.sort();
    all.dedup();
    assert_eq!(all.len(), 8000, "every category once");
}

#[test]
fn windows_read_a_line_and_an_areas_categories_past_the_snapshots() {
    // line and area charts over a categorical axis scroll their categories as column charts do
    for ty in ["lineChart", "stackedAreaChart"] {
        let mut s = chart_session(ty, "Big[K]", "Series", "Big[S]");
        let mut cats: Vec<String> = Vec::new();
        while cats.len() < 3000 {
            let d = chart_window(&mut s, cats.len());
            let w = &d["categories"];
            assert_eq!(w["all"], 3000, "{ty}: {w}");
            assert_eq!(w["series"].as_array().map(Vec::len), Some(3), "{ty}: {w}");
            let here = firsts(&ks(&d));
            assert!(!here.is_empty(), "{ty}: {w}");
            cats.extend(here);
        }
        assert_eq!(cats.last().map(String::as_str), Some("K2999"), "{ty}");
    }
    // over a continuous axis (a number category) they give their whole range at once, the
    // legend's series the whole result's
    let mut s = chart_session("lineChart", "Big[N]", "Series", "Big[S]");
    let d = chart_window(&mut s, 0);
    let w = &d["categories"];
    assert_eq!(w["sampled"], 8000, "{w}");
    assert_eq!(w["series"].as_array().map(Vec::len), Some(3), "{w}");
    let rows = d["rows"].as_array().map_or(0, Vec::len);
    assert!(rows > 0 && rows <= bicraft_render::MAX_POINTS, "{rows}");
}

#[test]
fn windows_read_a_hierarchy_slicers_top_level_items_past_the_snapshots() {
    // a slicer of K (3,000 items) and S under it: its windows are ranges of its top-level
    // items, each with every row of the level under it
    let mut s = visual_session(
        "slicer",
        json!([{"role": "Values", "field": "Big[K]"}, {"role": "Values", "field": "Big[S]"}]),
    );
    let snap = snapshot_data_of(&s, "c");
    assert_eq!(snap["truncated"], true, "{snap}");
    let mut items: Vec<String> = Vec::new();
    while items.len() < 3000 {
        let d = chart_window(&mut s, items.len());
        let w = &d["categories"];
        assert_eq!(w["all"], 3000, "{w}");
        assert_eq!(w["offset"], items.len(), "{w}");
        let here = firsts(&ks(&d));
        assert_eq!(w["count"], here.len(), "{w}");
        assert!(!here.is_empty() && here.len() <= 1000, "{w}");
        // every row under each item: three before K2000, two from it
        for k in &here {
            let n = ks(&d).iter().filter(|x| *x == k).count();
            assert_eq!(n, if k.as_str() < "K2000" { 3 } else { 2 }, "{k}");
        }
        items.extend(here);
    }
    let mut sorted = items.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), 3000);
    // a hostile offset: no item, no error
    let w = run(
        &mut s,
        "visual.rows",
        json!({"page": "Main", "visual": "c", "offset": 2_000_000_000u64, "limit": 1}),
    );
    assert_eq!(w["data"]["categories"]["count"], 0, "{w}");
}

// --- the whole results kept between windows (G165) ----------------------------------------------

#[test]
fn scrolling_through_a_visual_evaluates_its_result_once() {
    // a table of 20,000 rows read through twenty windows: one evaluation
    let mut s = session(20_000);
    let (before, _, _) = crate::preview::window_counters(&s);
    let mut all: Vec<i64> = Vec::new();
    for k in 0..20 {
        let d = window(&mut s, k * 1000);
        assert_eq!(d["total_rows"], 20_000, "{k}");
        all.extend(ns(&d));
    }
    let (after, kept, _) = crate::preview::window_counters(&s);
    assert_eq!(after - before, 1, "one evaluation for twenty windows");
    assert_eq!(kept, 1);
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), 20_000, "every row once");
    // a matrix's body rows through its windows: one evaluation too
    let mut m = matrix_session();
    let (before, _, _) = crate::preview::window_counters(&m);
    for k in 0..5 {
        matrix_window(&mut m, k * 1000);
    }
    let (after, _, _) = crate::preview::window_counters(&m);
    assert_eq!(after - before, 1, "one evaluation for five windows");
}

#[test]
fn the_results_kept_for_windows_stay_within_their_cap() {
    use crate::visual_rows::{Cut, Held, MAX_TOO_LARGE, MAX_WHOLE_BYTES, MAX_WHOLES, Wholes};
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    // by count: the least recently used goes
    let mut w = Wholes::default();
    let small = |n: usize| {
        let d = json!({"status": "ok", "rows": [["x".repeat(n)]]});
        std::sync::Arc::new(Held::of(d, Cut::Rows, None))
    };
    for k in 0..(MAX_WHOLES as u64 + 3) {
        w.insert(k, small(10), pool);
        assert!(w.len() <= MAX_WHOLES, "{}", w.len());
    }
    assert!(w.get(0).is_none(), "the first went");
    assert!(w.get(MAX_WHOLES as u64 + 2).is_some(), "the last stays");
    // by bytes: results of a third of the cap each, at most the cap together
    let third = small(MAX_WHOLE_BYTES / 3 - 1000);
    assert!(third.size() * 3 > MAX_WHOLE_BYTES * 9 / 10 && third.size() * 3 <= MAX_WHOLE_BYTES);
    let mut w = Wholes::default();
    for k in 0..4 {
        assert!(w.insert(k, std::sync::Arc::clone(&third), pool));
        assert!(w.bytes() <= MAX_WHOLE_BYTES, "{}", w.bytes());
    }
    assert!(w.get(3).is_some() && w.get(0).is_none(), "the oldest went first");
    // one larger than the cap is kept alone: the next one kept takes its place
    let over = small(MAX_WHOLE_BYTES + 1);
    assert!(w.insert(9, std::sync::Arc::clone(&over), pool));
    assert!(w.get(9).is_some() && w.len() == 1 && !w.too_large(9));
    assert!(w.insert(3, std::sync::Arc::clone(&third), pool));
    assert!(w.get(9).is_none() && w.get(3).is_some());
    // one past the memory a result alone may take is not kept, and is remembered as too large
    crate::visual_rows::set_alone_bytes(Some(MAX_WHOLE_BYTES));
    assert!(!w.insert(9, std::sync::Arc::clone(&over), pool));
    assert!(w.get(9).is_none() && w.too_large(9) && !w.too_large(3));
    assert!(w.bytes() <= MAX_WHOLE_BYTES);
    // the keys remembered as too large stay few
    for k in 100..(100 + MAX_TOO_LARGE as u64) {
        w.insert(k, std::sync::Arc::clone(&over), pool);
    }
    crate::visual_rows::set_alone_bytes(None);
    assert!(!w.too_large(9) && w.too_large(100 + MAX_TOO_LARGE as u64 - 1));
    // under a memory limit what is kept is counted against it, and given back when it goes
    let tight: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    tight.set_limit(Some(1 << 20));
    let mut w = Wholes::default();
    assert!(!w.insert(1, std::sync::Arc::clone(&third), tight) && w.too_large(1));
    let kept = small(10_000);
    assert!(w.insert(2, std::sync::Arc::clone(&kept), tight));
    assert_eq!(tight.stats().used, kept.size());
    assert_eq!(w.release(), kept.size());
    assert_eq!((w.len(), tight.stats().used), (0, 0));
    // in a session: seven tables of other fields read in windows keep at most the cap
    let mut s = session(3000);
    for agg in ["Min", "Max", "Average", "Count", "CountNonNull", "Sum"] {
        let mut fields = vec![json!({"role": "Values", "field": "Big[N]"})];
        if agg != "Sum" {
            fields.push(json!({"role": "Values", "field": format!("{agg}(Big[N])")}));
        }
        run(
            &mut s,
            "visual.add",
            json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
                   "fields": fields}),
        );
    }
    let names: Vec<String> = s
        .report
        .as_ref()
        .and_then(|r| r.pages.iter().find(|p| p.display_name == "Main"))
        .map(|p| p.visuals.iter().map(|v| v.name.clone()).collect())
        .unwrap_or_default();
    assert_eq!(names.len(), 7);
    for n in &names {
        let w = run(
            &mut s,
            "visual.rows",
            json!({"page": "Main", "visual": n, "offset": 1000}),
        );
        assert_eq!(w["data"]["status"], "ok", "{w}");
        let (_, kept, size) = crate::preview::window_counters(&s);
        assert!(kept <= MAX_WHOLES && size <= MAX_WHOLE_BYTES, "{kept} {size}");
    }
}

/// Names visual `made` of page `Main` `name`.
fn name(s: &mut Session, made: &str, name: &str) {
    if let Some(v) = s
        .report
        .as_mut()
        .and_then(|r| r.pages.iter_mut().find(|p| p.display_name == "Main"))
        .and_then(|p| p.visuals.iter_mut().find(|v| v.name == made))
    {
        v.name = name.into();
    }
}

/// Visual `name`'s window from row `offset`.
fn window_of(s: &mut Session, name: &str, offset: usize) -> Value {
    let w = run(
        s,
        "visual.rows",
        json!({"page": "Main", "visual": name, "offset": offset}),
    );
    assert_eq!(w["data"]["status"], "ok", "{w}");
    w["data"].clone()
}

/// [`session`] with a measure Twice = SUM(Big[N]) * 2, a table `w` of N and Twice, a slicer `s`
/// of N and a role `Low` that keeps N up to 2,500.
fn fresh_session() -> Session {
    let mut s = session(5000);
    run(
        &mut s,
        "measure.add",
        json!({"table": "Big", "name": "Twice", "expression": "SUM(Big[N]) * 2"}),
    );
    let r = run(
        &mut s,
        "visual.add",
        json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 220, "width": 300, "height": 200,
               "fields": [{"role": "Values", "field": "Big[N]"}, {"role": "Values", "field": "[Twice]"}]}),
    );
    name(&mut s, r["visual"].as_str().unwrap_or_default(), "w");
    let r = run(
        &mut s,
        "visual.add",
        json!({"page": "Main", "visual_type": "slicer", "x": 320, "y": 0, "width": 200, "height": 200,
               "fields": [{"role": "Values", "field": "Big[N]"}]}),
    );
    name(&mut s, r["visual"].as_str().unwrap_or_default(), "s");
    run(&mut s, "role.add", json!({"name": "Low"}));
    run(
        &mut s,
        "role.set_filter",
        json!({"role": "Low", "table": "Big", "filter_expression": "Big[N] <= 2500"}),
    );
    s
}

/// Each row's (N, value).
fn pairs(d: &Value) -> Vec<(i64, f64)> {
    d["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| Some((r.get(0)?.as_f64()? as i64, r.get(1)?.as_f64()?)))
        .collect()
}

#[test]
fn a_window_follows_every_change_of_what_its_result_depends_on() {
    let mut s = fresh_session();
    let d = window_of(&mut s, "w", 2000);
    assert_eq!(d["total_rows"], 5000);
    assert!(pairs(&d).iter().all(|(n, v)| *v == 2.0 * *n as f64), "{d}");
    // a measure edit
    run(
        &mut s,
        "measure.set",
        json!({"name": "Twice", "expression": "SUM(Big[N]) * 3"}),
    );
    let d = window_of(&mut s, "w", 2000);
    let p = pairs(&d);
    assert_eq!(p.len(), 1000);
    assert!(p.iter().all(|(n, v)| *v == 3.0 * *n as f64), "{d}");
    // a page filter
    run(
        &mut s,
        "page.filter",
        json!({"page": "Main", "field": "Big[N]", "op": "<=", "value": 3000}),
    );
    let d = window_of(&mut s, "w", 2000);
    assert_eq!(d["total_rows"], 3000, "{d}");
    assert!(pairs(&d).iter().all(|(n, _)| *n <= 3000), "{d}");
    // a slicer selection
    run(
        &mut s,
        "view.interact",
        json!({"action": "slicer_toggle", "page": "Main", "visual": "s", "value": 2500}),
    );
    let d = window_of(&mut s, "w", 0);
    assert_eq!(d["total_rows"], 1, "{d}");
    assert_eq!(pairs(&d), vec![(2500, 7500.0)]);
    run(
        &mut s,
        "view.interact",
        json!({"action": "slicer_clear", "page": "Main", "visual": "s"}),
    );
    let d = window_of(&mut s, "w", 2000);
    assert_eq!(d["total_rows"], 3000, "{d}");
    // View as a role that keeps N up to 2,500, then the data as stored again
    run(
        &mut s,
        "view.interact",
        json!({"action": "view_as", "roles": ["Low"]}),
    );
    let d = window_of(&mut s, "w", 2000);
    assert_eq!(d["total_rows"], 2500, "{d}");
    assert!(pairs(&d).iter().all(|(n, _)| *n <= 2500), "{d}");
    run(&mut s, "view.interact", json!({"action": "view_as", "roles": []}));
    let d = window_of(&mut s, "w", 2000);
    assert_eq!(d["total_rows"], 3000, "{d}");
}

#[test]
fn a_window_follows_a_refresh_of_the_data() {
    use crate::tempdir::TempDir;
    let dir = TempDir::new("visual-rows-refresh");
    let data = dir.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let csv = data.join("n.csv");
    let write = |k: i64| {
        let mut t = String::from("N\n");
        for n in 1..=3000 {
            t.push_str(&format!("{}\n", n * k));
        }
        std::fs::write(&csv, t).unwrap();
    };
    write(1);
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Rows"}));
    let m = format!(
        "let Source = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\", Encoding=65001]), \
         Promoted = Table.PromoteHeaders(Source, [PromoteAllScalars=true]), \
         Typed = Table.TransformColumnTypes(Promoted, {{{{\"N\", Int64.Type}}}}) in Typed",
        csv.display().to_string().replace('\\', "\\\\")
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Big", "m": m, "data_root": data}),
    );
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    let r = run(
        &mut s,
        "visual.add",
        json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
               "fields": [{"role": "Values", "field": "Big[N]"}]}),
    );
    let made = r["visual"].as_str().unwrap_or_default().to_string();
    let path = dir.join("Rows.pbip");
    run(&mut s, "file.save_as", json!({"path": path}));
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path, "data_root": data}));
    run(&mut s, "model.refresh", json!({}));
    let read = |s: &mut Session| -> Vec<i64> {
        let w = run(
            s,
            "visual.rows",
            json!({"page": "Main", "visual": made, "offset": 2000}),
        );
        assert_eq!(w["data"]["status"], "ok", "{w}");
        ns(&w["data"])
    };
    let before = read(&mut s);
    assert_eq!(before.len(), 1000);
    assert!(before.iter().all(|n| *n <= 3000), "{before:?}");
    // the file's values become ten times larger: the next window shows them
    write(10);
    run(&mut s, "model.refresh", json!({}));
    let after = read(&mut s);
    assert_eq!(after.len(), 1000);
    assert!(after.iter().all(|n| n % 10 == 0), "{after:?}");
    assert_ne!(before, after);
}

// --- visual calculations and "Show value as" past the snapshot (G165) ---------------------------

/// Every row of table `t`, read through windows of 1,000.
fn every_row(s: &mut Session, total: usize) -> Vec<Value> {
    let mut rows = Vec::new();
    for offset in (0..total).step_by(1000) {
        let d = window(s, offset);
        rows.extend(d["rows"].as_array().cloned().unwrap_or_default());
    }
    rows
}

#[test]
fn running_sums_and_percents_of_the_total_past_the_snapshot_are_the_whole_tables() {
    // a running sum: each row's is the sum of its own and every row above it, past row 1,000 too
    let mut s = session(5000);
    run(
        &mut s,
        "visual.calculation.add",
        json!({"page": "Main", "visual": "t", "name": "Running", "expression": "RUNNINGSUM([Sum of N])"}),
    );
    let rows = every_row(&mut s, 5000);
    assert_eq!(rows.len(), 5000);
    let mut sum = 0.0;
    for (i, r) in rows.iter().enumerate() {
        sum += r[1].as_f64().unwrap_or(f64::NAN);
        assert_eq!(r[2].as_f64(), Some(sum), "row {i}: {r}");
    }
    // a percent of the grand total: each row's value over every row's
    let mut s = session(5000);
    run(
        &mut s,
        "visual.show_value_as",
        json!({"page": "Main", "visual": "t", "role": "Values", "index": 1, "as": "percent_of_grand_total"}),
    );
    let rows = every_row(&mut s, 5000);
    assert_eq!(rows.len(), 5000);
    let total = 5000.0 * 5001.0 / 2.0;
    for (i, r) in rows.iter().enumerate().skip(1000) {
        let n = r[0].as_f64().unwrap_or(f64::NAN);
        let share = r[1].as_f64().unwrap_or(f64::NAN);
        assert!((share - n / total).abs() < 1e-12, "row {i}: {r}");
    }
}

// --- a slicer's search over every value (G165) ----------------------------------------------------

#[test]
fn a_slicers_search_reads_every_value() {
    let mut s = fresh_session();
    let search = |s: &mut Session, q: &str, offset: usize| -> Value {
        let w = run(
            s,
            "visual.rows",
            json!({"page": "Main", "visual": "s", "offset": offset, "search": q}),
        );
        assert_eq!(w["data"]["status"], "ok", "{w}");
        w["data"].clone()
    };
    // values past the snapshot's 1,000: 4999 is one
    let d = search(&mut s, "4999", 0);
    assert_eq!(d["total_rows"], 1, "{d}");
    assert_eq!(ns(&d), vec![4999]);
    assert_eq!(d["search"], "4999");
    // every value holding 99, in windows: 50 of them (99, 199, …, 4999 and 990–999, 1990–1999 …)
    let d = search(&mut s, "99", 0);
    let all = d["total_rows"].as_u64().unwrap_or(0) as usize;
    let expected = (1..=5000).filter(|n| n.to_string().contains("99")).count();
    assert_eq!(all, expected);
    let d = search(&mut s, "99", 10);
    let want: Vec<i64> = (1..=5000i64)
        .filter(|n| n.to_string().contains("99"))
        .skip(10)
        .collect();
    let mut got = ns(&d);
    got.sort_unstable();
    assert_eq!(got, want);
    // nothing matches: no rows, no error; a search longer than 200 characters is refused
    let d = search(&mut s, "x", 0);
    assert_eq!(d["total_rows"], 0);
    let e = s.execute(
        "visual.rows",
        &json!({"page": "Main", "visual": "s", "search": "a".repeat(201)}),
    );
    assert!(e.is_err());
}

// --- results past 100,000 rows (G165) ------------------------------------------------------------

/// G246: a table's and a matrix's result of a million rows is kept for its windows, with room for
/// another: its first window past the snapshot evaluates it, the next ones only read their rows.
#[test]
fn a_million_rows_fit_what_is_kept_for_windows() {
    let n = 20_000;
    let fits = |s: &Session, what: &str| {
        let (_, kept, size) = crate::preview::window_counters(s);
        assert_eq!(kept, 1, "{what}");
        let million = size / n * 1_000_000;
        assert!(
            million * 2 <= crate::visual_rows::MAX_WHOLE_BYTES,
            "{what}: {million} bytes for a million rows"
        );
    };
    let mut m = matrix_session_of(n, 100);
    matrix_window(&mut m, 5000);
    fits(&m, "matrix");
    let mut t = matrix_session_of(n, 100);
    let made = run(
        &mut t,
        "visual.add",
        json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
               "fields": [{"role": "Values", "field": "Big[R]"}, {"role": "Values", "field": "Big[N]"},
                          {"role": "Values", "field": "Sum(Big[N])"}]}),
    );
    let w = run(
        &mut t,
        "visual.rows",
        json!({"page": "Main", "visual": made["visual"], "offset": 5000}),
    );
    assert_eq!(w["data"]["total_rows"], n, "{}", w["data"]["status"]);
    fits(&t, "table");
}

/// A memory limit roomy enough for the row-by-row evaluator to group these tests' tables past its
/// own cap (50,000 groups in tests): under a limit it makes as many groups as the limit admits.
fn roomy() -> &'static bicraft_mem::Pool {
    let p: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    p.set_limit(Some(8 << 30));
    p
}

#[test]
fn windows_past_100000_rows_are_cut_from_one_evaluation() {
    let mut s = session(150_000);
    s.preview.set_memory_pool(roomy());
    let (before, _, _) = crate::preview::window_counters(&s);
    for k in 0..10 {
        let offset = 100_000 + k * 5_000;
        let d = window(&mut s, offset);
        assert_eq!(d["total_rows"], 150_000, "{offset}");
        assert_eq!(
            ns(&d),
            ((offset as i64 + 1)..=(offset as i64 + 1000)).collect::<Vec<_>>()
        );
    }
    let (after, _, _) = crate::preview::window_counters(&s);
    assert_eq!(
        after - before,
        1,
        "one evaluation for ten windows past 100,000 rows"
    );
    // the last rows, then past the end: no rows, not an error
    let d = window(&mut s, 149_000);
    assert_eq!(ns(&d).last(), Some(&150_000));
    assert_eq!(d["truncated"], false);
    let d = window(&mut s, 150_000);
    assert!(ns(&d).is_empty(), "{d}");
    assert_eq!(d["total_rows"], 150_000);
}

#[test]
fn running_sums_and_percents_of_the_total_past_100000_rows_are_the_whole_tables() {
    let mut s = session(150_000);
    s.preview.set_memory_pool(roomy());
    run(
        &mut s,
        "visual.calculation.add",
        json!({"page": "Main", "visual": "t", "name": "Running", "expression": "RUNNINGSUM([Sum of N])"}),
    );
    for offset in [100_000, 149_000] {
        let d = window(&mut s, offset);
        assert_eq!(
            ns(&d),
            ((offset as i64 + 1)..=(offset as i64 + 1000)).collect::<Vec<_>>()
        );
        for r in d["rows"].as_array().into_iter().flatten() {
            let n = r[0].as_f64().unwrap_or(f64::NAN);
            assert_eq!(r[2].as_f64(), Some(n * (n + 1.0) / 2.0), "{r}");
        }
    }
    let mut s = session(150_000);
    s.preview.set_memory_pool(roomy());
    run(
        &mut s,
        "visual.show_value_as",
        json!({"page": "Main", "visual": "t", "role": "Values", "index": 1, "as": "percent_of_grand_total"}),
    );
    let total = 150_000.0 * 150_001.0 / 2.0;
    for offset in [100_000, 149_000] {
        let d = window(&mut s, offset);
        let rows = d["rows"].as_array().cloned().unwrap_or_default();
        assert_eq!(rows.len(), 1000);
        for r in &rows {
            let n = r[0].as_f64().unwrap_or(f64::NAN);
            let share = r[1].as_f64().unwrap_or(f64::NAN);
            assert!((share - n / total).abs() < 1e-12, "{r}");
        }
    }
}

#[test]
fn a_matrix_of_150000_data_rows_scrolls_to_its_last_row() {
    // 150 regions of 1,000 items: 150,150 body rows (each region's row, then its items)
    let mut s = matrix_session_of(150_000, 1000);
    s.preview.set_memory_pool(roomy());
    let first = matrix_window(&mut s, 0);
    let all = first["body"]["rows"].as_u64().unwrap_or(0) as usize;
    assert_eq!(all, 150_150, "{}", first["body"]);
    let last = matrix_window(&mut s, all - 1000);
    assert_eq!(last["body"]["count"], 1000);
    assert_eq!(last["truncated"], false);
    let rows = rns(last["rows"].as_array().map_or(&[][..], Vec::as_slice));
    assert!(
        rows.iter().any(|(r, n, _)| *r == 149 && *n == 149_999),
        "the last item is held"
    );
    // the last region's subtotal is the whole region's
    let sub: f64 = (149_000..150_000).map(f64::from).sum();
    let level1 = rns(&level(&last, 1));
    assert!(
        level1.iter().any(|(r, _, v)| *r == 149 && *v == sub),
        "{level1:?}"
    );
    // past the end: no body rows, not an error
    let past = matrix_window(&mut s, all + 10);
    assert_eq!(past["body"]["count"], 0);
}

#[test]
fn the_snapshots_matrix_rows_come_from_its_kept_result() {
    // the snapshot holds the first 1,000 of the 4,950 data rows: once the matrix's whole result
    // is kept for its windows, the snapshot's rows are its first window's, the same body rows
    // and subtotals the reader scrolls through
    let mut s = matrix_session();
    let before = snapshot_data_of(&s, "m");
    assert_eq!(before["truncated"], true, "{before}");
    let w = matrix_window(&mut s, 0);
    let after = snapshot_data_of(&s, "m");
    assert_eq!(after["body"], w["body"], "{}", after["body"]);
    assert_eq!(after["rows"], w["rows"]);
    assert_eq!(after["subtotals"], w["subtotals"]);
    // each region on the first screen with its own items only, under its whole subtotal
    let regions: Vec<i64> = rns(&level(&after, 1)).iter().map(|x| x.0).collect();
    let leaves = rns(after["rows"].as_array().map_or(&[][..], Vec::as_slice));
    assert!(leaves.iter().all(|(r, _, _)| regions.contains(r)), "{regions:?}");
    for (r, _, sum) in rns(&level(&after, 1)) {
        let first = r * 99;
        assert_eq!(sum, ((first..first + 99).sum::<i64>()) as f64, "R{r}");
        assert_eq!(leaves.iter().filter(|x| x.0 == r).count(), 99, "R{r}");
    }
}

#[test]
fn a_slicers_search_matches_its_values_as_the_reader_sees_them() {
    // past the snapshot's values, a search matches each value's label as the slicer shows it:
    // N formatted `#,0` reads 4,999, not 4999
    let mut s = fresh_session();
    run(
        &mut s,
        "column.set",
        json!({"table": "Big", "name": "N", "format_string": "#,0"}),
    );
    let search = |s: &mut Session, q: &str| -> Value {
        let w = run(
            s,
            "visual.rows",
            json!({"page": "Main", "visual": "s", "search": q}),
        );
        assert_eq!(w["data"]["status"], "ok", "{w}");
        w["data"].clone()
    };
    let d = search(&mut s, "4,999");
    assert_eq!(d["total_rows"], 1, "{d}");
    assert_eq!(ns(&d), vec![4999]);
    // the digits without the separator are not what the reader sees past 999
    let d = search(&mut s, "4999");
    assert_eq!(d["total_rows"], 0, "{d}");
    // every value from 1,000 to 1,999 shows "1,"
    let d = search(&mut s, "1,");
    assert_eq!(d["total_rows"], 1000, "{d}");
}

// --- charts past 100,000 rows and over a continuous axis (G165) ----------------------------------

/// Points(N, K, Y) of `n` rows: N 0 to `n` − 1, K = "K" and N on six digits, Y = N mod 100 but
/// 1,000,000 at N = `spike`; on page `Main` chart `c` of type `ty` with `cat` on its axis and
/// Sum(Points[Y]).
fn points_session(n: usize, spike: usize, ty: &str, cat: &str) -> Session {
    let mut s = Session::new();
    s.preview.set_memory_pool(roomy());
    let m = format!(
        r#"let
            t = Table.FromColumns({{List.Numbers(0, {n})}}, {{"N"}}),
            k = Table.AddColumn(t, "K", each "K" & Text.PadStart(Text.From([N]), 6, "0"))
        in Table.AddColumn(k, "Y", each if [N] = {spike} then 1000000 else Number.Mod([N], 100))"#
    );
    for (id, p) in [
        ("model.new", json!({"name": "Points"})),
        (
            "table.add",
            json!({"name": "Points", "partition": {"source_type": "m", "expression": m}}),
        ),
        (
            "column.add",
            json!({"table": "Points", "name": "N", "data_type": "int64"}),
        ),
        (
            "column.add",
            json!({"table": "Points", "name": "K", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Points", "name": "Y", "data_type": "int64"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
    ] {
        run(&mut s, id, p);
    }
    let r = run(
        &mut s,
        "visual.add",
        json!({"page": "Main", "visual_type": ty, "x": 0, "y": 0, "width": 400, "height": 300,
               "fields": [{"role": "Category", "field": cat}, {"role": "Y", "field": "Sum(Points[Y])"}]}),
    );
    let made = r["visual"].as_str().unwrap_or_default().to_string();
    if let Some(v) = s
        .report
        .as_mut()
        .and_then(|r| r.pages.iter_mut().find(|p| p.display_name == "Main"))
        .and_then(|p| p.visuals.iter_mut().find(|v| v.name == made))
    {
        v.name = "c".into();
    }
    s
}

#[test]
fn a_chart_of_150000_categories_scrolls_to_its_last_through_a_window() {
    // past the 100,000 rows a chart's categories were cut from before: one evaluation, windows
    // to the last category, then none past it
    let mut s = points_session(150_000, 0, "clusteredColumnChart", "Points[K]");
    let (before, _, _) = crate::preview::window_counters(&s);
    let d = chart_window(&mut s, 149_000);
    assert_eq!(d["categories"]["all"], 150_000, "{}", d["categories"]);
    assert_eq!(d["categories"]["count"], 1000, "{}", d["categories"]);
    assert_eq!(d["truncated"], false);
    let here = firsts(&ks(&d));
    assert_eq!(here.first().map(String::as_str), Some("K149000"));
    assert_eq!(here.last().map(String::as_str), Some("K149999"));
    let d = chart_window(&mut s, 100_000);
    assert_eq!(firsts(&ks(&d)).first().map(String::as_str), Some("K100000"));
    let (after, _, _) = crate::preview::window_counters(&s);
    assert_eq!(after - before, 1, "one evaluation for both windows");
    // past the last category: none, the same count
    let d = chart_window(&mut s, 150_000);
    assert!(ks(&d).is_empty(), "{d}");
    assert_eq!(d["categories"]["all"], 150_000);
}

/// The N of each row of chart data `d` (its category).
fn cat_ns(d: &Value) -> Vec<i64> {
    d["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r.get(0).and_then(Value::as_f64).map(|x| x as i64))
        .collect()
}

#[test]
fn a_line_over_a_continuous_axis_gives_its_whole_range_reduced() {
    // a line over a number axis of 50,000 points is not scrolled: its window is the whole range,
    // its points reduced to at most 3,500, the first and last among them, and a spike in the
    // middle survives
    let mut s = points_session(50_000, 31_337, "lineChart", "Points[N]");
    let d = chart_window(&mut s, 0);
    let w = &d["categories"];
    assert_eq!(w["sampled"], 50_000, "{w}");
    assert_eq!(d["truncated"], false, "{w}");
    let n = cat_ns(&d);
    assert_eq!(w["count"], n.len(), "{w}");
    assert!(
        n.len() > 1000 && n.len() <= bicraft_render::MAX_POINTS,
        "{}",
        n.len()
    );
    assert!(
        n.contains(&0) && n.contains(&49_999),
        "the axis spans every category"
    );
    let spike = d["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| r[0] == 31_337);
    assert_eq!(
        spike.map(|r| r[1].as_f64()),
        Some(Some(1_000_000.0)),
        "the spike is kept"
    );
    // every 100 points hold a low (0) and a high (99): the line keeps its band
    let lows = d["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r[1] == 0)
        .count();
    let highs = d["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r[1] == 99)
        .count();
    assert!(lows > 100 && highs > 100, "{lows} {highs}");
    // a window asked further gives the same range
    let later = chart_window(&mut s, 2_000);
    assert_eq!(cat_ns(&later), n);
    // a combo over the same axis too
    let mut s = points_session(5_000, 2_500, "lineClusteredColumnComboChart", "Points[N]");
    let d = chart_window(&mut s, 0);
    assert_eq!(d["categories"]["sampled"], 5_000, "{}", d["categories"]);
    assert!(cat_ns(&d).contains(&4_999) && cat_ns(&d).contains(&2_500));
}

/// The largest number among texts `ts` read as axis labels ("140K", "1,000", "150000").
fn largest_label(ts: &[String]) -> f64 {
    ts.iter()
        .filter_map(|t| {
            let t = t.trim().replace([',', '\u{a0}', ' '], "");
            let (n, by) = match t.strip_suffix('K') {
                Some(n) => (n.to_string(), 1e3),
                None => (t, 1.0),
            };
            n.parse::<f64>().ok().map(|x| x * by)
        })
        .fold(0.0, f64::max)
}

/// The texts `report.render {text_dump}` drew on page `Main` with params `extra`.
fn rendered_texts(s: &mut Session, extra: Value) -> Vec<String> {
    let mut p = json!({"page": "Main", "text_dump": true, "system_fonts": false});
    if let (Some(o), Some(e)) = (p.as_object_mut(), extra.as_object()) {
        o.extend(e.clone());
    }
    let r = run(s, "report.render", p);
    r["pages"][0]["texts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t["t"].as_str().map(str::to_string))
        .collect()
}

#[test]
fn a_png_export_of_a_line_over_150000_numbers_draws_its_whole_range() {
    // the snapshot gives the first 1,000 points; the export draws the whole range reduced, as the
    // app's canvas does, from the window visual.rows reads: its axis reaches the last number
    let mut s = points_session(150_000, 75_000, "lineChart", "Points[N]");
    let ts = rendered_texts(&mut s, json!({}));
    let top = largest_label(&ts);
    assert!(top >= 140_000.0, "the axis stops at {top}: {ts:?}");
}

#[test]
fn a_pdf_export_of_a_line_over_150000_numbers_draws_its_whole_range() {
    // the PDF draws the page as report.render does: its axis ends on the same last label, past
    // 140,000 (the PDF's text puts the axis' labels on one line)
    let mut s = points_session(150_000, 75_000, "lineChart", "Points[N]");
    let png = rendered_texts(&mut s, json!({}));
    let last = png.last().cloned().unwrap_or_default();
    assert!(largest_label(&png) >= 140_000.0, "{png:?}");
    let dir = crate::tempdir::TempDir::new("export-windows");
    let out = dir.join("line.pdf");
    run(
        &mut s,
        "report.export_pdf",
        json!({"out": out.display().to_string(), "pages": "all", "system_fonts": false}),
    );
    let info = bicraft_render::pdf_read::inspect(&std::fs::read(&out).unwrap()).unwrap();
    let text: String = info.pages.iter().map(|p| p.text.as_str()).collect();
    let axis = text.lines().last().unwrap_or_default().trim().to_string();
    assert!(
        !last.is_empty() && axis.ends_with(&last),
        "the axis ends on {axis:?}, not {last:?}"
    );
}

#[test]
fn an_exported_table_keeps_the_readers_scroll_position_past_the_snapshot() {
    // a table of 5,000 rows scrolled to its row 4,000 in the app: exported, it shows that row,
    // read past the snapshot's 1,000 rows; without a position, its first rows
    let mut s = session(5_000);
    let has = |ts: &[String], n: &str| ts.iter().any(|t| t.replace(',', "") == n);
    let first = rendered_texts(&mut s, json!({}));
    assert!(has(&first, "1") && !has(&first, "4001"), "{first:?}");
    let there = rendered_texts(&mut s, json!({"scroll": {"t": 4000}}));
    assert!(has(&there, "4001") && !has(&there, "1"), "{there:?}");
    // a hostile position is refused
    for bad in [
        json!({"t": -1}),
        json!({"t": "x"}),
        json!([4000]),
        json!({"t": 3_000_000_000u64}),
    ] {
        assert!(
            s.execute("report.render", &json!({"page": "Main", "scroll": bad}))
                .is_err(),
            "{bad}"
        );
    }
}

/// Series(N, C, D, S, Y) of three rows a category: C = N div 3 for `cats` categories, D the date
/// C days after 2000-01-01, S = "A", "B" or "C", Y blank every seventh row, 1,000,000 at N =
/// 4,000, else N × 37 mod 101; on page `Main` a line `c` of Sum(Series[Y]) by `cat`, one line
/// per S.
fn series_session(cats: usize, cat: &str) -> Session {
    let mut s = Session::new();
    let n = cats.saturating_mul(3);
    let m = format!(
        r#"let
            t = Table.FromColumns({{List.Numbers(0, {n})}}, {{"N"}}),
            c = Table.AddColumn(t, "C", each Number.IntegerDivide([N], 3)),
            d = Table.AddColumn(c, "D", each Date.AddDays(#date(2000, 1, 1), [C])),
            s = Table.AddColumn(d, "S", each if Number.Mod([N], 3) = 0 then "A" else if Number.Mod([N], 3) = 1 then "B" else "C")
        in Table.AddColumn(s, "Y", each if Number.Mod([N], 7) = 0 then null else if [N] = 4000 then 1000000 else Number.Mod([N] * 37, 101))"#
    );
    for (id, p) in [
        ("model.new", json!({"name": "Series"})),
        (
            "table.add",
            json!({"name": "Series", "partition": {"source_type": "m", "expression": m}}),
        ),
        (
            "column.add",
            json!({"table": "Series", "name": "N", "data_type": "int64"}),
        ),
        (
            "column.add",
            json!({"table": "Series", "name": "C", "data_type": "int64"}),
        ),
        (
            "column.add",
            json!({"table": "Series", "name": "D", "data_type": "dateTime"}),
        ),
        (
            "column.add",
            json!({"table": "Series", "name": "S", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Series", "name": "Y", "data_type": "int64"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
    ] {
        run(&mut s, id, p);
    }
    let r = run(
        &mut s,
        "visual.add",
        json!({"page": "Main", "visual_type": "lineChart", "x": 0, "y": 0, "width": 400, "height": 300,
               "fields": [{"role": "Category", "field": cat}, {"role": "Series", "field": "Series[S]"},
                          {"role": "Y", "field": "Sum(Series[Y])"}]}),
    );
    let made = r["visual"].as_str().unwrap_or_default().to_string();
    if let Some(v) = s
        .report
        .as_mut()
        .and_then(|r| r.pages.iter_mut().find(|p| p.display_name == "Main"))
        .and_then(|p| p.visuals.iter_mut().find(|v| v.name == made))
    {
        v.name = "c".into();
    }
    s
}

#[test]
fn a_continuous_axis_reduced_while_evaluated_draws_the_points_reduced_once_written() {
    // G212: the points of a line over a continuous axis are chosen while its result is
    // evaluated; they are those chosen from every row written, the old way: three series, blanks,
    // a spike, over a date axis and a number axis
    for cat in ["Series[D]", "Series[C]"] {
        let mut s = series_session(3_000, cat);
        let new = chart_window(&mut s, 0);
        let (_, _, new_bytes) = crate::preview::window_counters(&s);
        crate::preview::set_reduce_once_written(true);
        let old = chart_window(&mut s, 0);
        crate::preview::set_reduce_once_written(false);
        let (_, _, both_bytes) = crate::preview::window_counters(&s);
        let w = &new["categories"];
        assert_eq!(w["sampled"], 3_000, "{cat}: {w}");
        assert!(
            w["count"].as_u64().is_some_and(|k| k > 100 && k < 3_000),
            "{cat}: the axis is reduced: {w}"
        );
        let spike = new["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|r| r[2].as_f64() == Some(1_000_000.0));
        assert!(spike, "{cat}: the spike is drawn");
        assert_eq!(new, old, "{cat}: the same points as the old way");
        // the result kept for the next windows holds the points drawn, not every row, either way:
        // less than a table of the same fields, which keeps them all (written, as the chart's are,
        // not as columns)
        crate::preview::columns::set_columns_off(true);
        let made = run(
            &mut s,
            "visual.add",
            json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
                   "fields": [{"role": "Values", "field": cat}, {"role": "Values", "field": "Series[S]"},
                              {"role": "Values", "field": "Sum(Series[Y])"}]}),
        );
        let all = run(
            &mut s,
            "visual.rows",
            json!({"page": "Main", "visual": made["visual"], "offset": 1000}),
        );
        crate::preview::columns::set_columns_off(false);
        // (a row whose Y is blank is not in it)
        let rows = all["data"]["total_rows"].as_u64().unwrap_or(0);
        assert!(rows > 7_000, "{cat}: {rows} {}", all["data"]["status"]);
        let (_, kept, bytes) = crate::preview::window_counters(&s);
        assert_eq!(kept, 3, "{cat}");
        let every_row = bytes.saturating_sub(both_bytes);
        for drawn in [new_bytes, both_bytes.saturating_sub(new_bytes)] {
            assert!(drawn * 3 < every_row * 2, "{cat}: {drawn} {every_row}");
        }
    }
}

/// Dm(K, X, D) of `n` keys (X a number, D a date) and F(K, G, Y, Y2) of `3 n` rows related to
/// it many-to-one, some of F's keys in no Dm row (the axis' blank); Y blank every 11th row, a
/// spike down and few values (ties), Y2 small whole numbers, P and M a tenth and a quarter of Y as a
/// double and as a Currency; a measure `Rows` (`COUNTROWS(F)`).
/// On page `Main` a line chart `c` of `fields`, filtered by `filter` when given.
fn related_session(n: usize, fields: Value, filter: Option<Value>) -> Session {
    let mut s = Session::new();
    let rows = n.saturating_mul(3);
    let dim = format!(
        r#"let
            t = Table.FromColumns({{List.Numbers(0, {n})}}, {{"K"}}),
            x = Table.AddColumn(t, "X", each [K] * 1.5 - 700)
        in Table.AddColumn(x, "D", each Date.AddDays(#date(1990, 3, 1), [K] * 2))"#
    );
    let fact = format!(
        r#"let
            t = Table.FromColumns({{List.Numbers(0, {rows})}}, {{"N"}}),
            k = Table.AddColumn(t, "K", each Number.Mod([N] * 7919, {n} + 5)),
            g = Table.AddColumn(k, "G", each if Number.Mod([N], 2) = 0 then "P" else "Q"),
            y = Table.AddColumn(g, "Y", each if Number.Mod([N], 11) = 0 then null else if [N] = 1234 then -500000 else Number.Mod([N] * 13, 47)),
            y2 = Table.AddColumn(y, "Y2", each Number.Mod([N], 5)),
            p = Table.AddColumn(y2, "P", each [Y] * 0.1)
        in Table.AddColumn(p, "M", each [Y] * 0.25)"#
    );
    let mut steps = vec![
        ("model.new", json!({"name": "Related"})),
        (
            "table.add",
            json!({"name": "Dm", "partition": {"source_type": "m", "expression": dim}}),
        ),
        (
            "table.add",
            json!({"name": "F", "partition": {"source_type": "m", "expression": fact}}),
        ),
    ];
    for (t, c, ty) in [
        ("Dm", "K", "int64"),
        ("Dm", "X", "double"),
        ("Dm", "D", "dateTime"),
        ("F", "N", "int64"),
        ("F", "K", "int64"),
        ("F", "G", "string"),
        ("F", "Y", "int64"),
        ("F", "Y2", "int64"),
        ("F", "P", "double"),
        ("F", "M", "decimal"),
    ] {
        steps.push(("column.add", json!({"table": t, "name": c, "data_type": ty})));
    }
    steps.extend([
        (
            "measure.add",
            json!({"table": "F", "name": "Rows", "expression": "COUNTROWS(F)"}),
        ),
        ("relationship.add", json!({"from": "F[K]", "to": "Dm[K]"})),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
    ]);
    for (id, p) in steps {
        run(&mut s, id, p);
    }
    let r = run(
        &mut s,
        "visual.add",
        json!({"page": "Main", "visual_type": "lineChart", "x": 0, "y": 0, "width": 400, "height": 300,
               "fields": fields}),
    );
    let made = r["visual"].as_str().unwrap_or_default().to_string();
    if let Some(mut f) = filter {
        f["page"] = json!("Main");
        f["visual"] = json!(made);
        run(&mut s, "visual.filter", f);
    }
    if let Some(v) = s
        .report
        .as_mut()
        .and_then(|r| r.pages.iter_mut().find(|p| p.display_name == "Main"))
        .and_then(|p| p.visuals.iter_mut().find(|v| v.name == made))
    {
        v.name = "c".into();
    }
    s
}

#[test]
fn the_values_of_a_sorted_continuous_axis_are_not_looked_up() {
    // G1090: a million values of an axis were each hashed to be told apart, though they come sorted
    use crate::preview::columns::LOOKED_UP;
    for cat in ["Series[D]", "Series[C]"] {
        let mut s = series_session(5_000, cat);
        LOOKED_UP.with(|n| n.set(0));
        let w = chart_window(&mut s, 0)["categories"].clone();
        assert_eq!(w["sampled"], 5_000, "{cat}: {w}");
        // (the legend's three values are)
        let looked_up = LOOKED_UP.with(std::cell::Cell::get);
        assert!(looked_up < 100, "{cat}: {looked_up} values looked up");
    }
}

/// Sorts chart `c` by its field of role `role`, descending or not (its `sortDefinition`).
fn sort_chart_by(s: &mut Session, role: &str, desc: bool) {
    let Some(v) = s
        .report
        .as_mut()
        .and_then(|r| r.pages.iter_mut().find(|p| p.display_name == "Main"))
        .and_then(|p| p.visuals.iter_mut().find(|v| v.name == "c"))
    else {
        panic!("no chart");
    };
    let Some(b) = v.fields.iter().find(|b| b.role == role) else {
        panic!("no field of role {role}");
    };
    let field = bicraft_report::query::field_json(&b.field);
    let direction = if desc { "Descending" } else { "Ascending" };
    let query = v.visual_extra.entry("query").or_insert_with(|| json!({}));
    query["sortDefinition"] = json!({"sort": [{"field": field, "direction": direction}]});
}

/// Chart `c`'s whole range (`visual.rows`) with its points chosen from the column store's
/// codes when it can, how they were chosen (the Performance analyzer's detail), and the same
/// range with its points chosen from the evaluated rows only (G212's first step).
fn by_codes_and_by_rows(s: &mut Session) -> (Value, Value, Value) {
    run(s, "perf.clear", json!({}));
    run(s, "perf.start", json!({}));
    let codes = chart_window(s, 0);
    let events = run(s, "perf.results", json!({}))["events"].clone();
    run(s, "perf.stop", json!({}));
    let how = events
        .as_array()
        .into_iter()
        .flatten()
        .rfind(|e| e["cause"] == "window")
        .map_or(Value::Null, |e| e["detail"]["continuous_axis"].clone());
    crate::preview::set_reduce_by_codes(false);
    let rows = chart_window(s, 0);
    crate::preview::set_reduce_by_codes(true);
    (codes, how, rows)
}

#[test]
fn a_continuous_axis_reduced_from_its_codes_draws_the_points_of_the_evaluated_rows() {
    let _evaluator = crate::preview::by_evaluator();
    // G212: the points of a line over a continuous axis chosen straight from the column store's
    // codes are those chosen from the evaluated rows: series of a legend and of several values,
    // blanks, ties, a spike, over number and date axes, the axis on the chart's table or reached
    // through a many-to-one relationship (with keys it does not hold: the axis' blank), filtered
    let y = |f: &str| json!({"role": "Y", "field": f});
    let cat = |f: &str| json!({"role": "Category", "field": f});
    let legend = json!({"role": "Series", "field": "F[G]"});
    let mut cases: Vec<(String, Session)> = Vec::new();
    for c in ["Series[D]", "Series[C]"] {
        cases.push((format!("one table, legend, {c}"), series_session(3_000, c)));
    }
    for (name, fields, filter) in [
        (
            "related dates, legend",
            json!([cat("Dm[D]"), legend.clone(), y("Sum(F[Y])")]),
            None,
        ),
        (
            "related numbers, several values",
            json!([
                cat("Dm[X]"),
                y("Sum(F[Y])"),
                y("Min(F[Y])"),
                y("Max(F[Y])"),
                y("Avg(F[Y])"),
                y("CountNonNull(F[Y])"),
                y("F[Rows]")
            ]),
            None,
        ),
        (
            "related numbers, legend, filtered",
            json!([cat("Dm[X]"), legend.clone(), y("Max(F[Y])")]),
            Some(json!({"field": "F[Y2]", "op": ">=", "value": 1})),
        ),
        // every point is one row of the chart's table
        (
            "one row a point, several values",
            json!([
                cat("F[N]"),
                y("Sum(F[P])"),
                y("Avg(F[P])"),
                y("Min(F[P])"),
                y("CountNonNull(F[P])"),
                y("Sum(F[Y])"),
                y("Avg(F[Y])"),
                y("Sum(F[M])"),
                y("Avg(F[M])"),
                y("F[Rows]")
            ]),
            None,
        ),
        (
            "one row a point, legend, filtered",
            json!([cat("F[N]"), legend.clone(), y("Sum(F[P])")]),
            Some(json!({"field": "F[Y2]", "op": ">=", "value": 1})),
        ),
    ] {
        cases.push((name.to_string(), related_session(5_000, fields, filter)));
    }
    // the axis sorted down: the first point met among equal ones is the last on the axis
    let mut s = related_session(5_000, json!([cat("Dm[D]"), legend.clone(), y("Sum(F[Y])")]), None);
    sort_chart_by(&mut s, "Category", true);
    cases.push(("related dates, legend, sorted down".to_string(), s));
    for (name, s) in &mut cases {
        let (codes, how, rows) = by_codes_and_by_rows(s);
        assert_eq!(how["points_from"], "codes", "{name}: {how}");
        let w = &codes["categories"];
        assert!(
            w["count"]
                .as_u64()
                .zip(w["sampled"].as_u64())
                .is_some_and(|(k, all)| k > 100 && k < all),
            "{name}: the axis is reduced: {w}"
        );
        assert_eq!(codes, rows, "{name}: the same points as from the evaluated rows");
    }
    // the spikes are drawn
    let drawn = |d: &Value, col: usize, y: f64| {
        d["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|r| r[col].as_f64() == Some(y))
    };
    let (codes, _, _) = by_codes_and_by_rows(&mut cases[0].1);
    assert!(drawn(&codes, 2, 1_000_000.0), "{codes}");
    // what the codes do not answer exactly is chosen from the rows, the reason in the detail
    let mut s = related_session(3_000, json!([cat("Dm[X]"), y("Median(F[Y])")]), None);
    let (codes, how, rows) = by_codes_and_by_rows(&mut s);
    assert_eq!(how["points_from"], "rows", "{how}");
    assert!(
        how["reason"].as_str().is_some_and(|r| r.contains("aggregation")),
        "{how}"
    );
    assert_eq!(codes, rows);
    // sorted by its values: the points kept among equal values follow that order
    let mut s = related_session(3_000, json!([cat("Dm[X]"), y("Sum(F[Y])")]), None);
    sort_chart_by(&mut s, "Y", true);
    let (codes, how, rows) = by_codes_and_by_rows(&mut s);
    assert_eq!(how["points_from"], "rows", "{how}");
    assert_eq!(codes, rows);
}

/// A reader who sees "(Vide)" finds it by that word, and one of another language by theirs, over the
/// same kept result (G564).
#[test]
fn a_search_finds_the_blank_by_its_name_in_the_readers_language() {
    let mut s = Session::new();
    let m = r#"#table({"K"}, {{"alpha"}, {null}, {"beta"}})"#;
    for (id, p) in [
        ("model.new", json!({"name": "Blanks"})),
        (
            "table.add",
            json!({"name": "T", "partition": {"source_type": "m", "expression": m}}),
        ),
        (
            "column.add",
            json!({"table": "T", "name": "K", "data_type": "string"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
    ] {
        run(&mut s, id, p);
    }
    let r = run(
        &mut s,
        "visual.add",
        json!({"page": "Main", "visual_type": "slicer", "x": 0, "y": 0, "width": 200, "height": 200,
               "fields": [{"role": "Values", "field": "T[K]"}]}),
    );
    let slicer = r["visual"].clone();
    for (language, finds, misses) in [("en-US", "blank", "vide"), ("fr-FR", "vide", "blank")] {
        run(&mut s, "view.set_language", json!({"ui_language": language}));
        for (word, found) in [(finds, 1), (misses, 0)] {
            let w = run(
                &mut s,
                "visual.rows",
                json!({"page": "Main", "visual": slicer, "search": word}),
            );
            assert_eq!(w["data"]["total_rows"], found, "{language}, {word}: {w}");
            let c = run(
                &mut s,
                "column.values",
                json!({"table": "T", "column": "K", "search": word}),
            );
            assert_eq!(c["count"], found, "{language}, {word}: {c}");
        }
    }
}
