//! `query.profile` (`query_profile.rs`): column quality, distribution and a column profile over
//! the first 1000 rows or the whole query, at a step, with error values counted.

use serde_json::{Value, json};

use super::*;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// Qty has an error (text "x" typed as a number), a null and a repeated value; City has an empty
/// text and a null.
const SALES: &str = "let\n    Source = #table({\"Product\", \"Qty\", \"City\"}, {{\"Bike\", \"2\", \"Paris\"}, {\"Car\", \"x\", \"Lyon\"}, {\"Pen\", \"9\", \"\"}, {\"Kite\", null, \"Paris\"}, {\"Cup\", \"2\", null}}),\n    Typed = Table.TransformColumnTypes(Source, {{\"Product\", type text}, {\"Qty\", Int64.Type}, {\"City\", type text}}),\n    Kept = Table.SelectRows(Typed, each [Product] <> \"Cup\")\nin\n    Kept";

fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "expression.add",
        json!({"name": "Sales", "expression": SALES}),
    );
    s
}

fn col<'a>(v: &'a Value, name: &str) -> &'a Value {
    v["columns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("no column {name}: {v}"))
}

#[test]
fn profile_counts_valid_error_and_empty_values_and_distinct_and_unique_ones() {
    let mut s = session();
    let v = run(&mut s, "query.profile", json!({"name": "Sales", "step": "Typed"}));
    assert_eq!(v["rows"], 5);
    assert_eq!(v["full"], false);
    assert_eq!(v["truncated"], false);
    assert_eq!(v["step"], "Typed");
    let q = col(&v, "Qty");
    assert_eq!(q["data_type"], "int64");
    assert_eq!(
        (
            q["count"].clone(),
            q["valid"].clone(),
            q["errors"].clone(),
            q["empty"].clone()
        ),
        (json!(5), json!(3), json!(1), json!(1))
    );
    assert_eq!(q["error_share"], 0.2);
    assert_eq!(q["valid_share"], 0.6);
    // 2, 9 and null: three distinct values, 9 and null seen once
    assert_eq!(q["distinct"], 3);
    assert_eq!(q["unique"], 2);
    assert_eq!(q["distribution"][0], json!({"value": 2, "count": 2}));
    let c = col(&v, "City");
    // "" and null are both empty
    assert_eq!(
        (c["valid"].clone(), c["empty"].clone(), c["errors"].clone()),
        (json!(3), json!(2), json!(0))
    );
    // at the last step the row with Cup is gone
    let v = run(&mut s, "query.profile", json!({"name": "Sales"}));
    assert_eq!(v["rows"], 4);
    assert_eq!(col(&v, "Product")["unique"], 4);
    assert!(v["column"].is_null());
}

#[test]
fn a_column_profile_has_statistics_and_the_value_distribution() {
    let mut s = session();
    let v = run(
        &mut s,
        "query.profile",
        json!({"name": "Sales", "step": "Typed", "column": "Qty"}),
    );
    let st = &v["column"]["statistics"];
    assert_eq!(v["column"]["name"], "Qty");
    assert_eq!((st["min"].clone(), st["max"].clone()), (json!(2.0), json!(9.0)));
    assert_eq!(st["errors"], 1);
    assert_eq!(st["even"], 2);
    assert_eq!(st["odd"], 1);
    assert_eq!(st["zero"], 0);
    assert!((st["average"].as_f64().unwrap() - 13.0 / 3.0).abs() < 1e-9);
    assert_eq!(v["column"]["values"][0], json!({"value": 2, "count": 2}));
    let v = run(
        &mut s,
        "query.profile",
        json!({"name": "Sales", "column": "city"}),
    );
    let st = &v["column"]["statistics"];
    assert_eq!(
        (st["min"].clone(), st["max"].clone(), st["empty_string"].clone()),
        (json!("Lyon"), json!("Paris"), json!(1))
    );
    assert!(
        s.execute("query.profile", &json!({"name": "Sales", "column": "Nope"}))
            .is_err()
    );
}

#[test]
fn profiling_reads_the_top_1000_rows_unless_the_entire_data_set_is_asked() {
    let mut s = session();
    s.dirty = false;
    let m = "let Source = Table.FromColumns({List.Numbers(1, 1500)}, {\"N\"}) in Source";
    let v = run(&mut s, "query.profile", json!({"expression": m}));
    assert_eq!(v["rows"], 1000);
    assert_eq!(v["truncated"], true);
    assert_eq!(col(&v, "N")["distinct"], 1000);
    let v = run(
        &mut s,
        "query.profile",
        json!({"expression": m, "full": true, "column": "N"}),
    );
    assert_eq!(v["rows"], 1500);
    assert_eq!(v["truncated"], false);
    assert_eq!(v["column"]["statistics"]["max"], 1500.0);
    // nothing changed
    assert!(!s.dirty);
}

#[test]
fn hostile_profile_params_are_errors() {
    let mut s = session();
    for bad in [
        json!({}),
        json!({"name": "Nope"}),
        json!({"name": "Sales", "full": "yes"}),
        json!({"name": "Sales", "step": "Nope"}),
        json!({"name": "Sales", "column": 3}),
        json!({"name": "Sales", "other": 1}),
        json!({"expression": "1"}),
    ] {
        assert!(s.execute("query.profile", &bad).is_err(), "{bad}");
    }
}

/// The entire data set of a CSV query of the fast path's shape is streamed in chunks (G135):
/// its profile is the evaluator's, error values counted, statistics and distributions the same
/// as when the query is evaluated whole.
#[test]
fn the_entire_data_set_of_a_csv_file_streams_with_the_same_profile() {
    let dir = crate::tempdir::TempDir::new("profile-stream");
    let mut text = String::from("Id,Name,Amount\r\n");
    for i in 1..=30_000 {
        let amount = if i % 997 == 0 {
            "n/a".to_string()
        } else {
            format!("{}.{}", i % 89, i % 10)
        };
        let name = if i % 13 == 0 {
            String::new()
        } else {
            format!("N{}", i % 41)
        };
        text.push_str(&format!("{i},{name},{amount}\r\n"));
    }
    let path = dir.join("rows.csv");
    std::fs::write(&path, text).unwrap();
    let p = path.to_string_lossy().replace('\\', "/");
    let q = format!(
        "let Source = Csv.Document(File.Contents(\"{p}\"), [Delimiter = \",\", Encoding = 65001, \
         QuoteStyle = QuoteStyle.None]), Promoted = Table.PromoteHeaders(Source, \
         [PromoteAllScalars = true]), Typed = Table.TransformColumnTypes(Promoted, {{{{\"Id\", \
         Int64.Type}}, {{\"Name\", type text}}, {{\"Amount\", type number}}}}, \"en-US\") in Typed"
    );
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Big"}));
    let root = dir.to_string_lossy().to_string();
    let profile = |s: &mut Session, m: &str, column: &str| {
        run(
            s,
            "query.profile",
            json!({"expression": m, "full": true, "column": column, "data_root": root}),
        )
    };
    for column in ["Id", "Name", "Amount"] {
        let streamed = profile(&mut s, &q, column);
        // Table.Buffer: the evaluator, whole
        let whole = profile(&mut s, &format!("Table.Buffer({q})"), column);
        assert_eq!(streamed["rows"], 30_000);
        assert_eq!(streamed["columns"], whole["columns"], "{column}");
        let (a, b) = (&streamed["column"], &whole["column"]);
        assert_eq!(a["values"], b["values"], "{column}");
        for k in [
            "count", "errors", "empty", "distinct", "unique", "min", "max", "zero", "even",
        ] {
            assert_eq!(a["statistics"][k], b["statistics"][k], "{column} {k}");
        }
    }
    let amount = profile(&mut s, &q, "Amount");
    assert_eq!(col(&amount, "Amount")["errors"], 30_000 / 997);
    assert_eq!(col(&amount, "Name")["empty"], 30_000 / 13);
}

/// The bins of a column profile's histogram, as (from, to, count).
fn bins(v: &Value) -> Vec<(Value, Value, u64)> {
    v["column"]["histogram"]["bins"]
        .as_array()
        .unwrap_or_else(|| panic!("no histogram: {v}"))
        .iter()
        .map(|b| (b["from"].clone(), b["to"].clone(), b["count"].as_u64().unwrap()))
        .collect()
}

/// Bins follow each other without a gap, each holds the values from its `from` up to its `to`,
/// and together they hold every valid value once.
fn assert_contiguous(b: &[(Value, Value, u64)]) {
    assert!(!b.is_empty() && b.len() <= 20, "{b:?}");
    for w in b.windows(2) {
        assert_eq!(w[0].1, w[1].0, "{b:?}");
    }
}

#[test]
fn a_number_column_profile_has_a_histogram_with_nice_bounds_nulls_and_errors_apart() {
    let mut s = session();
    // 1 to 100, then a null and an error
    let m = "let Source = Table.FromColumns({List.Numbers(1, 100) & {null, \"x\"}}, {\"N\"}), \
             Typed = Table.TransformColumnTypes(Source, {{\"N\", Int64.Type}}) in Typed";
    let v = run(&mut s, "query.profile", json!({"expression": m, "column": "N"}));
    let h = &v["column"]["histogram"];
    assert_eq!(h["kind"], "number");
    assert_eq!((h["nulls"].clone(), h["errors"].clone()), (json!(1), json!(1)));
    let b = bins(&v);
    assert_contiguous(&b);
    // nice bounds: every bound a multiple of one step of 1, 2 or 5 times a power of ten
    let step = h["step"].as_f64().unwrap();
    let mantissa = step / 10f64.powf(step.log10().floor());
    assert!(
        [1.0, 2.0, 5.0].iter().any(|m| (m - mantissa).abs() < 1e-9),
        "{step}"
    );
    for (from, _, _) in &b {
        let k = from.as_f64().unwrap() / step;
        assert!((k - k.round()).abs() < 1e-9, "{from} not on a step of {step}");
    }
    assert!(b[0].0.as_f64().unwrap() <= 1.0);
    assert!(b[b.len() - 1].1.as_f64().unwrap() > 100.0);
    assert_eq!(b.iter().map(|x| x.2).sum::<u64>(), 100);
    // the same bins over the entire data set, and the same twice
    let full = run(
        &mut s,
        "query.profile",
        json!({"expression": m, "column": "N", "full": true}),
    );
    assert_eq!(full["column"]["histogram"], v["column"]["histogram"]);
    // a decimal column spread below 1: bounds stay round
    let m = "let Source = Table.FromColumns({{0.12, 0.31, 0.47, 0.5, 0.93}}, {\"R\"}), \
             Typed = Table.TransformColumnTypes(Source, {{\"R\", type number}}) in Typed";
    let v = run(&mut s, "query.profile", json!({"expression": m, "column": "R"}));
    let b = bins(&v);
    assert_contiguous(&b);
    assert_eq!(b[0].0, json!(0.1));
    assert_eq!(b.iter().map(|x| x.2).sum::<u64>(), 5);
    // one value only: one bin that holds it
    let m = "let Source = Table.FromColumns({{7, 7, 7}}, {\"K\"}), \
             Typed = Table.TransformColumnTypes(Source, {{\"K\", Int64.Type}}) in Typed";
    let v = run(&mut s, "query.profile", json!({"expression": m, "column": "K"}));
    let b = bins(&v);
    assert_eq!(b.len(), 1);
    assert!(b[0].0.as_f64().unwrap() <= 7.0 && b[0].1.as_f64().unwrap() > 7.0);
    assert_eq!(b[0].2, 3);
}

#[test]
fn date_and_datetime_histograms_have_calendar_bounds_and_text_has_none() {
    let mut s = session();
    let m = "let Source = Table.FromColumns({{#date(2024, 1, 15), #date(2024, 3, 2), \
             #date(2024, 3, 31), #date(2024, 11, 20), null}}, {\"D\"}), \
             Typed = Table.TransformColumnTypes(Source, {{\"D\", type date}}) in Typed";
    let v = run(&mut s, "query.profile", json!({"expression": m, "column": "D"}));
    assert_eq!(v["column"]["histogram"]["kind"], "date");
    assert_eq!(v["column"]["histogram"]["nulls"], 1);
    let b = bins(&v);
    assert_contiguous(&b);
    // months: each bin starts on the first of a month
    assert_eq!(b[0].0, json!("2024-01-01"));
    assert!(b.iter().all(|x| x.0.as_str().unwrap().ends_with("-01")), "{b:?}");
    assert_eq!(b.iter().map(|x| x.2).sum::<u64>(), 4);
    let m = "let Source = Table.FromColumns({{#datetime(2024, 5, 1, 8, 10, 0), \
             #datetime(2024, 5, 1, 9, 45, 0), #datetime(2024, 5, 1, 17, 5, 0)}}, {\"T\"}), \
             Typed = Table.TransformColumnTypes(Source, {{\"T\", type datetime}}) in Typed";
    let v = run(&mut s, "query.profile", json!({"expression": m, "column": "T"}));
    assert_eq!(v["column"]["histogram"]["kind"], "datetime");
    let b = bins(&v);
    assert_contiguous(&b);
    // whole hours of that day
    assert!(
        b.iter().all(|x| x.0.as_str().unwrap().ends_with(":00:00")),
        "{b:?}"
    );
    assert_eq!(b.iter().map(|x| x.2).sum::<u64>(), 3);
    let v = run(
        &mut s,
        "query.profile",
        json!({"name": "Sales", "column": "City"}),
    );
    assert!(v["column"]["histogram"].is_null(), "{v}");
}

#[test]
fn a_duration_column_profiles_as_a_duration_and_its_range_filters_the_step() {
    let mut s = session();
    let m = "let Source = #table(type table [D = duration], {{#duration(0, 6, 0, 0)}, {#duration(1, 12, 0, 0)}, {#duration(3, 0, 0, 0)}, {#duration(4, 0, 0, 0)}}) in Source";
    let v = run(&mut s, "query.profile", json!({"expression": m, "column": "D"}));
    assert_eq!(col(&v, "D")["data_type"], "double", "{v}");
    assert_eq!(col(&v, "D")["date_kind"], "duration", "{v}");
    assert_eq!(v["column"]["date_kind"], "duration", "{v}");
    // still a number histogram, in days
    assert_eq!(v["column"]["histogram"]["kind"], "number", "{v}");
    let b = bins(&v);
    assert_contiguous(&b);
    let (from, to, count) = b[1].clone();
    // the range the editor writes: the histogram's numbers, read as days on a duration column
    let step = run(
        &mut s,
        "query.apply_step",
        json!({"expression": m, "step": {"kind": "filter_rows", "column": "D",
            "op": "greater_or_equal", "value": from, "and": {"op": "less", "value": to}}}),
    );
    let text = step["expression"].as_str().unwrap();
    assert!(text.contains("#duration("), "{text}");
    let p = run(&mut s, "query.preview", json!({"expression": text}));
    assert_eq!(p["row_count"].as_u64(), Some(count), "{text}");
}

#[test]
fn a_histogram_range_filters_the_step_with_one_filter_rows_step() {
    let mut s = session();
    let m = "let Source = Table.FromColumns({List.Numbers(1, 100), List.Transform(List.Numbers(0, 100), \
             each Date.AddDays(#date(2024, 1, 1), _ * 3))}, {\"N\", \"D\"}), \
             Typed = Table.TransformColumnTypes(Source, {{\"N\", Int64.Type}, {\"D\", type date}}) in Typed";
    for (column, wrap) in [("N", None), ("D", Some("date"))] {
        let v = run(
            &mut s,
            "query.profile",
            json!({"expression": m, "column": column}),
        );
        let b = bins(&v);
        let (from, to, count) = b[1].clone();
        let lit = |x: Value| match wrap {
            Some(k) => json!({ k: x }),
            None => x,
        };
        let step = run(
            &mut s,
            "query.apply_step",
            json!({"expression": m, "step": {"kind": "filter_rows", "column": column,
                "op": "greater_or_equal", "value": lit(from), "and": {"op": "less", "value": lit(to)}}}),
        );
        let text = step["expression"].as_str().unwrap();
        let p = run(&mut s, "query.preview", json!({"expression": text}));
        assert_eq!(p["row_count"].as_u64(), Some(count), "{column}: {text}");
    }
    // a bad second condition is refused
    for bad in [
        json!({"op": "less"}),
        json!({"op": "nope", "value": 1}),
        json!(3),
        json!({"op": "less", "value": 1, "x": 1}),
    ] {
        let p = json!({"expression": m, "step": {"kind": "filter_rows", "column": "N",
            "op": "greater", "value": 1, "and": bad}});
        assert!(s.execute("query.apply_step", &p).is_err(), "{p}");
    }
}
