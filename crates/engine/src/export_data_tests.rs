//! `visual.export_data` and `report.settings {export_data}`: the CSV and XLSX files hold the visual's
//! query result, the row limits hold, the report's export setting is honoured.

use serde_json::{Value, json};

use super::*;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bicraft-export-data-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&d);
    d.join(name)
}

/// Sales(Product, Amount, Qty) related to Product(Product, Category), a Total measure, and a
/// Big(N) table of 40,000 rows; one page `Main`.
fn shop() -> Session {
    let mut s = Session::new();
    let sales = r#"#table({"Product", "Amount", "Qty"}, {{"Bike", 100, 1}, {"Bike", 50.5, 2}, {"Car", 1000, 1}, {"=Ball", 5, 10}, {"Kite, red", 7, 1}})"#;
    let product =
        r#"#table({"Product", "Category"}, {{"Bike", "Wheels"}, {"Car", "Wheels"}, {"=Ball", "Toys"}})"#;
    let big = r#"Table.FromColumns({List.Numbers(1, 40000)}, {"N"})"#;
    let steps = [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
        ),
        (
            "table.add",
            json!({"name": "Product", "partition": {"source_type": "m", "expression": product}}),
        ),
        (
            "table.add",
            json!({"name": "Big", "partition": {"source_type": "m", "expression": big}}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Product", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Qty", "data_type": "int64"}),
        ),
        (
            "column.add",
            json!({"table": "Product", "name": "Product", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Product", "name": "Category", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Big", "name": "N", "data_type": "int64"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        (
            "relationship.add",
            json!({"from": "Sales[Product]", "to": "Product[Product]"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
    ];
    for (id, p) in steps {
        run(&mut s, id, p);
    }
    s
}

fn add_visual(s: &mut Session, visual_type: &str, fields: Value) -> String {
    let r = run(
        s,
        "visual.add",
        json!({"page": "Main", "visual_type": visual_type, "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields}),
    );
    r["visual"].as_str().unwrap().to_string()
}

/// The visual's data as the snapshot shows it (the viewer's query result).
fn shown(s: &Session, visual: &str) -> Value {
    let snap = s.snapshot();
    for p in snap["report"]["pages"].as_array().unwrap() {
        for v in p["visuals"].as_array().unwrap() {
            if v["name"] == visual {
                return v["data"].clone();
            }
        }
    }
    panic!("no visual {visual}")
}

/// A CSV file's rows (RFC 4180 quoting), without the byte order mark.
fn read_csv(path: &Path) -> Vec<Vec<String>> {
    let text = std::fs::read_to_string(path).unwrap();
    let text = text.strip_prefix('\u{feff}').expect("a byte order mark");
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                chars.next();
                cell.push('"');
            }
            ('"', _) => quoted = !quoted,
            (',', false) => row.push(std::mem::take(&mut cell)),
            ('\r', false) => {}
            ('\n', false) => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            (c, _) => cell.push(c),
        }
    }
    rows
}

/// An XLSX file's cells, row by row (inline strings and numbers), read back through OPC.
fn read_xlsx(path: &Path) -> Vec<Vec<String>> {
    let pkg = bicraft_opc::Package::open(path).unwrap();
    for part in [
        "[Content_Types].xml",
        "_rels/.rels",
        "xl/workbook.xml",
        "xl/_rels/workbook.xml.rels",
        "xl/styles.xml",
    ] {
        assert!(pkg.get(part).is_some(), "{part}");
    }
    let sheet = String::from_utf8(
        pkg.get("xl/worksheets/sheet1.xml")
            .unwrap()
            .bytes()
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    let mut rows = Vec::new();
    for r in sheet.split("<row ").skip(1) {
        let mut cells = Vec::new();
        for c in r.split("<c ").skip(1) {
            let v = if let Some(t) = c.split("<t xml:space=\"preserve\">").nth(1) {
                t.split("</t>").next().unwrap_or("").to_string()
            } else if let Some(t) = c.split("<v>").nth(1) {
                t.split("</v>").next().unwrap_or("").to_string()
            } else {
                String::new()
            };
            cells.push(
                v.replace("&amp;", "&")
                    .replace("&lt;", "<")
                    .replace("&gt;", ">")
                    .replace("&quot;", "\""),
            );
        }
        rows.push(cells);
    }
    rows
}

fn cell_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

#[test]
fn summarized_csv_and_xlsx_equal_the_visual_query() {
    let mut s = shop();
    let v = add_visual(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Product]"}, {"role": "Y", "field": "[Total]"}]),
    );
    let d = shown(&s, &v);
    assert_eq!(d["status"], "ok", "{d}");
    let want: Vec<Vec<String>> = d["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r.as_array().unwrap().iter().map(cell_text).collect())
        .collect();
    // CSV
    let out = tmp("chart.csv");
    let r = run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "out": out.display().to_string()}),
    );
    assert_eq!(
        (r["format"].as_str(), r["kind"].as_str(), r["truncated"].as_bool()),
        (Some("csv"), Some("summarized"), Some(false))
    );
    assert_eq!(r["limit"], 30_000);
    let csv = read_csv(&out);
    assert_eq!(
        csv[0],
        vec!["Product".to_string(), "Total".to_string()],
        "{csv:?}"
    );
    let mut body: Vec<Vec<String>> = csv[1..].to_vec();
    // a text starting with = is written with a leading quote (no formula in a spreadsheet)
    for row in &mut body {
        if row[0] == "'=Ball" {
            row[0] = "=Ball".into();
        }
    }
    let mut want_sorted = want.clone();
    want_sorted.sort();
    body.sort();
    assert_eq!(body, want_sorted);
    assert!(std::fs::read_to_string(&out).unwrap().contains("\"Kite, red\""));
    // XLSX: the same cells, a header row
    let out = tmp("chart.xlsx");
    let r = run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "out": out.display().to_string()}),
    );
    assert_eq!(
        (r["format"].as_str(), r["limit"].as_u64()),
        (Some("xlsx"), Some(150_000))
    );
    let x = read_xlsx(&out);
    assert_eq!(x[0], vec!["Product".to_string(), "Total".to_string()]);
    let mut body = x[1..].to_vec();
    body.sort();
    assert_eq!(body, want_sorted);
}

#[test]
fn underlying_groups_aggregated_columns_and_follows_the_setting() {
    let mut s = shop();
    let v = add_visual(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Product[Category]"}, {"role": "Y", "field": "Sum(Sales[Amount])"}]),
    );
    let out = tmp("under.csv");
    let p = json!({"visual": v, "kind": "underlying", "out": out.display().to_string()});
    // a report without the setting allows summarized data only
    let e = s.execute("visual.export_data", &p).unwrap_err();
    assert!(e.contains("summarized data only"), "{e}");
    assert_eq!(s.snapshot()["report"]["export_data_mode"], "AllowSummarized");
    let r = run(
        &mut s,
        "report.settings",
        json!({"export_data": "AllowSummarizedAndUnderlying"}),
    );
    assert_eq!(
        (r["changed"].as_bool(), r["export_data"].as_str()),
        (Some(true), Some("AllowSummarizedAndUnderlying"))
    );
    assert_eq!(
        s.snapshot()["report"]["export_data_mode"],
        "AllowSummarizedAndUnderlying"
    );
    let r = run(&mut s, "visual.export_data", p.clone());
    assert_eq!(r["kind"], "underlying");
    let csv = read_csv(&out);
    // summarized: a row per category; underlying: a row per (category, amount)
    let summarized = tmp("summ.csv");
    run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "out": summarized.display().to_string()}),
    );
    let sum = read_csv(&summarized);
    assert_eq!(sum.len() - 1, 3, "{sum:?}"); // Wheels, Toys and the blank category of Kite
    assert!(csv.len() > 5, "{csv:?}");
    assert!(
        csv.iter().any(|r| r.get(1).map(String::as_str) == Some("50.5")),
        "{csv:?}"
    );
    // None forbids every export, and is undone like any report edit
    run(&mut s, "report.settings", json!({"export_data": "None"}));
    let e = s
        .execute(
            "visual.export_data",
            &json!({"visual": v, "out": summarized.display().to_string()}),
        )
        .unwrap_err();
    assert!(e.contains("does not allow exporting"), "{e}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(
        s.snapshot()["report"]["export_data_mode"],
        "AllowSummarizedAndUnderlying"
    );
    // the setting is kept in report.json
    let r = s.report.as_ref().unwrap();
    assert_eq!(
        r.extra["settings"]["exportDataMode"],
        "AllowSummarizedAndUnderlying"
    );
}

#[test]
fn row_limits_are_enforced() {
    let mut s = shop();
    let v = add_visual(&mut s, "tableEx", json!([{"role": "Values", "field": "Big[N]"}]));
    let out = tmp("big.csv");
    let r = run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "out": out.display().to_string()}),
    );
    assert_eq!(
        (r["rows"].as_u64(), r["truncated"].as_bool()),
        (Some(30_000), Some(true)),
        "{r}"
    );
    assert_eq!(r["total_rows"], 40_000);
    assert!(r["warnings"][0].as_str().unwrap().contains("30000"));
    assert_eq!(read_csv(&out).len(), 30_001);
    // XLSX takes them all (under 150,000)
    let out = tmp("big.xlsx");
    let r = run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "out": out.display().to_string()}),
    );
    assert_eq!(
        (r["rows"].as_u64(), r["truncated"].as_bool()),
        (Some(40_000), Some(false)),
        "{r}"
    );
    assert_eq!(read_xlsx(&out).len(), 40_001);
}

/// A table `name` of `rows` rows: `K` the numbers 0..rows in a scrambled order (each once), `T`
/// one of seven texts, `G` one of thirteen numbers or blank (one row in fifty).
fn add_scrambled(s: &mut Session, name: &str, rows: u32) {
    let m = format!(
        "let n = List.Numbers(0, {rows}) in Table.FromColumns({{\
         List.Transform(n, each Number.Mod(_ * 7919, {rows})), \
         List.Transform(n, each \"t\" & Text.From(Number.Mod(_ * 3, 7))), \
         List.Transform(n, each if Number.Mod(_, 50) = 0 then null else Number.Mod(_ * 5, 13))}}, \
         {{\"K\", \"T\", \"G\"}})"
    );
    run(
        s,
        "table.add",
        json!({"name": name, "partition": {"source_type": "m", "expression": m}}),
    );
    for (c, t) in [("K", "int64"), ("T", "string"), ("G", "int64")] {
        run(s, "column.add", json!({"table": name, "name": c, "data_type": t}));
    }
}

/// The rows of [`add_scrambled`] as (K, T, G) strings, in table order.
fn scrambled(rows: u32) -> Vec<(u32, String, Option<u32>)> {
    (0..rows)
        .map(|i| {
            let g = (i % 50 != 0).then_some((i * 5) % 13);
            (
                ((u64::from(i) * 7919) % u64::from(rows)) as u32,
                format!("t{}", (i * 3) % 7),
                g,
            )
        })
        .collect()
}

#[test]
fn an_export_past_the_grouping_caps_writes_the_first_rows_in_the_visual_order() {
    // 60,000 distinct rows: more than the row-by-row evaluator groups in tests (50,000) and the
    // general evaluator's 20,000 combinations, which refused the export before
    let mut s = shop();
    add_scrambled(&mut s, "Huge", 60_000);
    let v = add_visual(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Huge[T]"}, {"role": "Values", "field": "Huge[K]"}]),
    );
    let out = tmp("huge.csv");
    let r = run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "out": out.display().to_string()}),
    );
    assert_eq!(
        (r["rows"].as_u64(), r["truncated"].as_bool()),
        (Some(30_000), Some(true)),
        "{r}"
    );
    // the rows past the counting cap are not counted, and the answer says so
    assert!(r["total_rows"].is_null(), "{r}");
    assert!(r["warnings"][0].as_str().unwrap().contains("more than"), "{r}");
    // the visual's order: T, then K (its grouping columns in field order)
    let mut want: Vec<(String, u32)> = scrambled(60_000).into_iter().map(|(k, t, _)| (t, k)).collect();
    want.sort();
    let csv = read_csv(&out);
    let body: Vec<(String, u32)> = csv[1..]
        .iter()
        .map(|r| (r[0].clone(), r[1].parse().unwrap()))
        .collect();
    assert_eq!(body.len(), 30_000);
    assert!(body == want[..30_000], "the first rows differ");
    // a saved sort: K descending; XLSX takes every row, none left out
    run(
        &mut s,
        "visual.set_sort",
        json!({"page": "Main", "visual": v, "field": "Huge[K]", "direction": "desc"}),
    );
    let out = tmp("huge.xlsx");
    let r = run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "out": out.display().to_string()}),
    );
    assert_eq!(
        (
            r["rows"].as_u64(),
            r["truncated"].as_bool(),
            r["total_rows"].as_u64()
        ),
        (Some(60_000), Some(false), Some(60_000)),
        "{r}"
    );
    let x = read_xlsx(&out);
    let ks: Vec<u32> = x[1..].iter().map(|r| r[1].parse().unwrap()).collect();
    assert!(ks.windows(2).all(|w| w[0] > w[1]), "not K descending");
}

#[test]
fn a_columns_only_export_writes_the_rows_the_visual_shows() {
    // duplicates, blanks, text and a saved sort: the export's first rows are the visual's
    let mut s = shop();
    add_scrambled(&mut s, "Mixed", 3_000);
    let v = add_visual(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Mixed[G]"}, {"role": "Values", "field": "Mixed[T]"}]),
    );
    run(
        &mut s,
        "visual.set_sort",
        json!({"page": "Main", "visual": v, "field": "Mixed[T]", "direction": "desc"}),
    );
    run(
        &mut s,
        "visual.filter",
        json!({"page": "Main", "visual": v, "field": "Mixed[T]", "not_in": ["t3"]}),
    );
    let d = shown(&s, &v);
    assert_eq!(d["status"], "ok", "{d}");
    let want: Vec<Vec<String>> = d["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r.as_array().unwrap().iter().map(cell_text).collect())
        .collect();
    // (G, T) pairs: at most 14 × 6 of them, every one shown
    assert!(want.len() > 20 && !d["truncated"].as_bool().unwrap(), "{d}");
    let out = tmp("mixed.csv");
    let r = run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "out": out.display().to_string()}),
    );
    assert_eq!(r["total_rows"].as_u64(), Some(want.len() as u64), "{r}");
    assert_eq!(read_csv(&out)[1..].to_vec(), want);
}

/// Adds measure `name` = `dax` to table `table`.
fn add_measure(s: &mut Session, table: &str, name: &str, dax: &str) {
    run(
        s,
        "measure.add",
        json!({"table": table, "name": name, "expression": dax}),
    );
}

#[test]
fn an_export_with_a_measure_past_the_grouping_caps_writes_its_first_rows() {
    // 60,000 groups: more than the row-by-row evaluator groups in tests (50,000) and the general
    // evaluator's 20,000 combinations, which refused the export before
    let mut s = shop();
    add_scrambled(&mut s, "Huge", 60_000);
    add_measure(&mut s, "Huge", "SumG", "SUM(Huge[G])");
    let v = add_visual(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Huge[K]"}, {"role": "Values", "field": "[SumG]"}]),
    );
    // each K once with its G; a blank G is a blank sum, a row the visual does not show
    let mut want: Vec<(u32, u32)> = scrambled(60_000)
        .into_iter()
        .filter_map(|(k, _, g)| g.map(|g| (k, g)))
        .collect();
    assert_eq!(want.len(), 58_800);
    // the visual's order: K, its grouping column
    want.sort();
    let out = tmp("huge_measure.csv");
    let r = run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "out": out.display().to_string()}),
    );
    assert_eq!(
        (r["rows"].as_u64(), r["truncated"].as_bool()),
        (Some(30_000), Some(true)),
        "{r}"
    );
    assert!(r["warnings"][0].as_str().unwrap().contains("30000"), "{r}");
    let parse = |csv: &[Vec<String>]| -> Vec<(u32, u32)> {
        csv.iter()
            .map(|r| (r[0].parse().unwrap(), r[1].parse().unwrap()))
            .collect()
    };
    let body = parse(&read_csv(&out)[1..]);
    assert!(body == want[..30_000], "the first rows differ");
    // sorted by the measure, largest first (ties by K, ascending): every group's sum is needed
    run(
        &mut s,
        "visual.set_sort",
        json!({"page": "Main", "visual": v, "field": "[SumG]", "direction": "desc"}),
    );
    want.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let r = run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "out": out.display().to_string()}),
    );
    assert_eq!(
        (
            r["rows"].as_u64(),
            r["truncated"].as_bool(),
            r["total_rows"].as_u64()
        ),
        (Some(30_000), Some(true), Some(58_800)),
        "{r}"
    );
    let body = parse(&read_csv(&out)[1..]);
    assert!(body == want[..30_000], "the first rows by the measure differ");
    // XLSX takes every row, none left out
    let out = tmp("huge_measure.xlsx");
    let r = run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "out": out.display().to_string()}),
    );
    assert_eq!(
        (r["rows"].as_u64(), r["truncated"].as_bool()),
        (Some(58_800), Some(false)),
        "{r}"
    );
    let body = parse(&read_xlsx(&out)[1..]);
    assert!(body == want, "the rows by the measure differ");
}

#[test]
fn an_export_with_values_writes_the_rows_the_visual_shows() {
    // the visual's rows as the row-by-row evaluator computes every group of them (the old path
    // of an export over the general evaluator's cap) against the export's first rows: blank
    // grouping values, rows of blank measures left out, sorts by a grouping column or a value,
    // a relationship, an aggregation and a filter
    let mut s = shop();
    add_scrambled(&mut s, "Mixed", 3_000);
    add_measure(&mut s, "Mixed", "SumK", "SUM(Mixed[K])");
    add_measure(&mut s, "Mixed", "SumG", "SUM(Mixed[G])");
    add_measure(&mut s, "Mixed", "Rows", "COUNTROWS(Mixed)");
    let field = |f: &str| json!({"role": "Values", "field": f});
    // fields, saved sort (field, direction), filtered by Mixed[T]
    type Case = (Value, Option<(&'static str, &'static str)>, bool);
    let cases: Vec<Case> = vec![
        (
            json!([field("Mixed[T]"), field("Mixed[G]"), field("[SumK]")]),
            None,
            false,
        ),
        (
            json!([field("Mixed[T]"), field("Mixed[G]"), field("[SumK]")]),
            Some(("[SumK]", "asc")),
            false,
        ),
        (
            json!([field("Mixed[G]"), field("[SumG]")]),
            Some(("Mixed[G]", "desc")),
            false,
        ),
        (
            json!([field("Mixed[K]"), field("[SumG]"), field("[Rows]")]),
            Some(("[Rows]", "desc")),
            false,
        ),
        (json!([field("Mixed[K]"), field("[SumG]")]), None, true),
        (
            json!([field("Mixed[T]"), field("Sum(Mixed[G])"), field("[Rows]")]),
            None,
            true,
        ),
        (
            json!([
                field("Product[Category]"),
                field("Sales[Product]"),
                field("[Total]")
            ]),
            None,
            false,
        ),
        (
            json!([field("Sales[Product]"), field("[Total]")]),
            Some(("[Total]", "desc")),
            false,
        ),
    ];
    crate::preview::set_row_by_row_first(true);
    for (i, (fields, sort, filtered)) in cases.into_iter().enumerate() {
        let v = add_visual(&mut s, "tableEx", fields.clone());
        if let Some((f, dir)) = sort {
            run(
                &mut s,
                "visual.set_sort",
                json!({"page": "Main", "visual": v, "field": f, "direction": dir}),
            );
        }
        if filtered {
            run(
                &mut s,
                "visual.filter",
                json!({"page": "Main", "visual": v, "field": "Mixed[T]", "not_in": ["t3"]}),
            );
        }
        let d = shown(&s, &v);
        assert_eq!(d["status"], "ok", "case {i}: {d}");
        let want: Vec<Vec<String>> = d["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                r.as_array()
                    .unwrap()
                    .iter()
                    .map(|c| match c.as_str() {
                        Some(t) if t.starts_with('=') => format!("'{t}"),
                        _ => cell_text(c),
                    })
                    .collect()
            })
            .collect();
        assert!(!want.is_empty(), "case {i}: {d}");
        let out = tmp(&format!("values{i}.csv"));
        let r = run(
            &mut s,
            "visual.export_data",
            json!({"visual": v, "out": out.display().to_string()}),
        );
        assert_eq!(r["total_rows"], d["total_rows"], "case {i} {fields}: {r}");
        let csv = read_csv(&out);
        let got: Vec<Vec<String>> = csv[1..].iter().take(want.len()).cloned().collect();
        assert_eq!(got, want, "case {i} {fields}");
    }
    crate::preview::set_row_by_row_first(false);
}

#[test]
fn hostile_and_missing_params_are_errors() {
    let mut s = shop();
    let v = add_visual(&mut s, "card", json!([{"role": "Values", "field": "[Total]"}]));
    let out = tmp("card.csv").display().to_string();
    for p in [
        json!({"visual": v, "out": ""}),
        json!({"visual": v, "out": "  "}),
        json!({"visual": v, "out": "x.txt"}),
        json!({"visual": v, "out": out, "format": "pdf"}),
        json!({"visual": v, "out": out, "kind": "all"}),
        json!({"visual": "nope", "out": out}),
        json!({"visual": v, "page": "Nope", "out": out}),
        json!({"visual": 3, "out": out}),
        json!({"visual": v, "out": out, "extra": 1}),
    ] {
        assert!(s.execute("visual.export_data", &p).is_err(), "{p}");
    }
    for p in [
        json!({"export_data": "maybe"}),
        json!({"export_data": 1}),
        json!({"mode": "None"}),
    ] {
        assert!(s.execute("report.settings", &p).is_err(), "{p}");
    }
    // a card exports its one value; `format` wins over the extension
    let r = run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "out": tmp("card.dat").display().to_string(), "format": "csv"}),
    );
    assert_eq!(r["rows"], 1);
    // no report
    let mut empty = Session::new();
    assert!(
        empty
            .execute("visual.export_data", &json!({"visual": "v", "out": out}))
            .is_err()
    );
    assert!(
        empty
            .execute("report.settings", &json!({"export_data": "None"}))
            .is_err()
    );
}

#[test]
fn cells_are_quoted_dated_and_lettered() {
    assert_eq!(col_letters(0), "A");
    assert_eq!(col_letters(25), "Z");
    assert_eq!(col_letters(26), "AA");
    assert_eq!(col_letters(701), "ZZ");
    assert_eq!(col_letters(702), "AAA");
    assert_eq!(serial("1899-12-30"), Some((0.0, false)));
    assert_eq!(serial("2025-01-01"), Some((45658.0, false)));
    assert_eq!(serial("2025-01-01T12:00:00"), Some((45658.5, true)));
    assert_eq!(serial("2025-13-01"), None);
    assert_eq!(serial("nope"), None);
    let text = Col {
        name: "a".into(),
        text: true,
        date: false,
    };
    assert_eq!(csv_text(&json!("+1"), &text), "'+1");
    assert_eq!(csv_text(&json!("@x"), &text), "'@x");
    assert_eq!(csv_text(&json!(true), &text), "True");
    assert_eq!(xml_escape("a<b>&\"\u{1}"), "a&lt;b&gt;&amp;&quot;");
    let mut o = String::new();
    csv_field(&mut o, "a\"b");
    assert_eq!(o, "\"a\"\"b\"");
}

/// The cells of an XLSX file's sheet by reference (`B2` → text or value).
fn xlsx_cells(path: &Path) -> (std::collections::HashMap<String, String>, String) {
    let pkg = bicraft_opc::Package::open(path).unwrap();
    let sheet = String::from_utf8(
        pkg.get("xl/worksheets/sheet1.xml")
            .unwrap()
            .bytes()
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    let mut out = std::collections::HashMap::new();
    for c in sheet.split("<c r=\"").skip(1) {
        let r = c.split('"').next().unwrap().to_string();
        let v = if let Some(t) = c.split("<t xml:space=\"preserve\">").nth(1) {
            t.split("</t>").next().unwrap_or("").to_string()
        } else if let Some(t) = c.split("<v>").nth(1) {
            t.split("</v>").next().unwrap_or("").to_string()
        } else {
            String::new()
        };
        out.insert(r, v);
    }
    (out, sheet)
}

#[test]
fn current_layout_writes_a_matrix_as_a_cross_table() {
    let mut s = shop();
    let v = add_visual(
        &mut s,
        "pivotTable",
        json!([{"role": "Rows", "field": "Product[Category]"},
               {"role": "Columns", "field": "Sales[Product]"},
               {"role": "Values", "field": "[Total]"},
               {"role": "Values", "field": "Sum(Sales[Qty])"}]),
    );
    let out = tmp("matrix.xlsx");
    let r = run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "out": out.display().to_string(), "kind": "current_layout"}),
    );
    assert_eq!(r["kind"], "current_layout");
    let (cells, sheet) = xlsx_cells(&out);
    // the second header row: the row field, then the two values under each product
    assert_eq!(cells.get("A2").map(String::as_str), Some("Category"));
    assert_eq!(cells.get("B2").map(String::as_str), Some("Total"));
    assert_eq!(cells.get("D2").map(String::as_str), Some("Total"));
    // the first header row: each product once, over its two values (merged)
    let col = |i: usize| char::from(b'A' + i as u8).to_string();
    let products: Vec<(usize, String)> = (1..12)
        .step_by(2)
        .filter_map(|i| cells.get(&format!("{}1", col(i))).map(|p| (i, p.clone())))
        .collect();
    let mut names: Vec<&str> = products.iter().map(|p| p.1.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["=Ball", "Bike", "Car", "Kite, red"], "{cells:?}");
    assert_eq!(sheet.matches("<mergeCell ").count(), 4, "{sheet}");
    // the Wheels row has Bike's total under Bike, and nothing under the ball (a toy)
    let row = (3..8)
        .find(|n| cells.get(&format!("A{n}")).map(String::as_str) == Some("Wheels"))
        .unwrap_or_else(|| panic!("{cells:?}"));
    let under = |p: &str| products.iter().find(|x| x.1 == p).unwrap().0;
    assert_eq!(
        cells
            .get(&format!("{}{row}", col(under("Bike"))))
            .map(String::as_str),
        Some("150.5")
    );
    assert_eq!(cells.get(&format!("{}{row}", col(under("=Ball")))), None);
    // the summarized export of the same matrix is a flat table; CSV has no layout
    let flat = tmp("matrix-flat.xlsx");
    run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "out": flat.display().to_string()}),
    );
    let (fc, _) = xlsx_cells(&flat);
    assert_eq!(fc.get("A1").map(String::as_str), Some("Category"));
    assert_eq!(fc.get("B1").map(String::as_str), Some("Product"));
    let e = s
        .execute(
            "visual.export_data",
            &json!({"visual": v, "out": tmp("m.csv").display().to_string(), "kind": "current_layout"}),
        )
        .unwrap_err();
    assert!(e.contains("XLSX only"), "{e}");
}

#[test]
fn underlying_data_is_flattened_to_the_rows_of_the_aggregated_columns_table() {
    let mut s = shop();
    run(
        &mut s,
        "report.settings",
        json!({"export_data": "AllowSummarizedAndUnderlying"}),
    );
    let v = add_visual(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Product[Category]"}, {"role": "Y", "field": "Sum(Sales[Amount])"}]),
    );
    let out = tmp("flat.csv");
    let r = run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "kind": "underlying", "out": out.display().to_string()}),
    );
    let csv = read_csv(&out);
    // the visual's columns first, then the other visible columns of the aggregated column's table
    let head = csv[0].clone();
    assert_eq!(
        head[..2],
        ["Category".to_string(), "Amount".to_string()],
        "{head:?}"
    );
    for c in ["Product", "Qty"] {
        assert!(head.contains(&c.to_string()), "{c} not in {head:?}");
    }
    assert_eq!(r["columns"].as_array().map(Vec::len), Some(head.len()));
    // a row per Sales row: Bike's two sales stay two rows
    let at = |name: &str| head.iter().position(|h| h == name).unwrap();
    let bikes: Vec<&Vec<String>> = csv[1..].iter().filter(|r| r[at("Product")] == "Bike").collect();
    assert_eq!(bikes.len(), 2, "{csv:?}");
    assert!(
        bikes
            .iter()
            .any(|r| r[at("Qty")] == "2" && r[at("Amount")] == "50.5"),
        "{csv:?}"
    );
    assert_eq!(csv.len() - 1, 5, "{csv:?}");
    // a hidden column is left out
    run(
        &mut s,
        "column.set",
        json!({"table": "Sales", "name": "Qty", "hidden": true}),
    );
    run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "kind": "underlying", "out": out.display().to_string()}),
    );
    assert!(!read_csv(&out)[0].contains(&"Qty".to_string()));
}

#[test]
fn an_xlsx_export_starts_with_the_applied_filters_row() {
    let mut s = shop();
    let v = add_visual(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Sales[Product]"}, {"role": "Values", "field": "[Total]"}]),
    );
    let out = tmp("filters.xlsx");
    // no filter: the header row comes first
    run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "out": out.display().to_string()}),
    );
    assert_eq!(
        read_xlsx(&out)[0],
        vec!["Product".to_string(), "Total".to_string()]
    );
    run(
        &mut s,
        "page.filter",
        json!({"page": "Main", "field": "Sales[Product]", "in": ["Bike", "Car"]}),
    );
    let r = run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "out": out.display().to_string()}),
    );
    let x = read_xlsx(&out);
    assert!(x[0][0].starts_with("Applied filters:"), "{x:?}");
    for w in ["Product", "Bike", "Car"] {
        assert!(x[0][0].contains(w), "{w} not in {:?}", x[0][0]);
    }
    assert_eq!(x[1], vec!["Product".to_string(), "Total".to_string()]);
    assert_eq!(x.len(), 4, "{x:?}");
    assert_eq!(r["applied_filters"].as_array().map(Vec::len), Some(1), "{r}");
    // a CSV file keeps its first row for the header
    let csv_out = tmp("filters.csv");
    run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "out": csv_out.display().to_string()}),
    );
    assert_eq!(
        read_csv(&csv_out)[0],
        vec!["Product".to_string(), "Total".to_string()]
    );
}

/// The file of an answer without `out`: `data` in base64.
fn inline(r: &Value) -> Vec<u8> {
    assert!(r.get("path").is_none(), "{r}");
    crate::images::base64(r["data"].as_str().unwrap()).unwrap()
}

#[test]
fn without_out_the_file_comes_back_in_the_answer_and_nothing_is_written() {
    let mut s = shop();
    let v = add_visual(&mut s, "card", json!([{"role": "Values", "field": "[Total]"}]));
    let r = run(&mut s, "visual.export_data", json!({"visual": v}));
    assert_eq!(
        (r["name"].as_str(), r["media_type"].as_str()),
        (Some("data.csv"), Some("text/csv"))
    );
    let csv = String::from_utf8(inline(&r)).unwrap();
    assert!(csv.contains("Total") && csv.contains("1162.5"), "{csv}");
    let r = run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "format": "xlsx"}),
    );
    assert_eq!(r["name"], "data.xlsx");
    assert!(inline(&r).starts_with(b"PK"));
    let r = run(&mut s, "report.export_pdf", json!({"pages": "all"}));
    assert_eq!(r["media_type"], "application/pdf");
    assert!(inline(&r).starts_with(b"%PDF-"));
    // without `out`, both commands are open to readers; `out` writes and is not
    let dir = std::env::temp_dir().join(format!("bicraft-export-roles-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let server = Session::server(crate::ServerConfig::new(&dir).unwrap());
    for id in crate::VIEW_EXPORTS {
        assert!(server.reader_check(id, &json!({"visual": v})).is_ok(), "{id}");
        assert!(server.reader_check(id, &json!({"out": "x"})).is_err(), "{id}");
    }
}

#[test]
fn a_views_export_follows_its_own_state_and_view_as() {
    let mut s = shop();
    run(&mut s, "role.add", json!({"name": "Toys"}));
    run(
        &mut s,
        "role.set_filter",
        json!({"role": "Toys", "table": "Product", "filter_expression": "Product[Category] = \"Toys\""}),
    );
    let v = add_visual(&mut s, "card", json!([{"role": "Values", "field": "[Total]"}]));
    let revision = s.revision;
    // a viewer's own View as: its export holds the role's rows only; the session's does not
    let mut view = crate::Interactions::default();
    s.interact_view(&mut view, &json!({"action": "view_as", "roles": ["Toys"]}))
        .unwrap();
    let e = s
        .export_view(&view, "visual.export_data", &json!({"visual": v}))
        .unwrap();
    assert_eq!(e.name, "data.csv");
    let csv = String::from_utf8(e.bytes).unwrap();
    assert!(csv.contains('5') && !csv.contains("1162.5"), "{csv}");
    let r = run(&mut s, "visual.export_data", json!({"visual": v}));
    assert!(String::from_utf8(inline(&r)).unwrap().contains("1162.5"));
    // a PDF of the view; nothing else is an export, and `out` is never taken
    let pdf = s
        .export_view(&view, "report.export_pdf", &json!({"pages": "all"}))
        .unwrap();
    assert!(pdf.bytes.starts_with(b"%PDF-") && pdf.name.ends_with(".pdf"));
    assert!(s.export_view(&view, "file.save", &json!({})).is_err());
    let out = tmp("view.csv");
    let e = s
        .export_view(
            &view,
            "visual.export_data",
            &json!({"visual": v, "out": out.display().to_string()}),
        )
        .unwrap_err();
    assert!(e.contains("`out`"), "{e}");
    assert!(!out.exists());
    // the report's export setting holds for a view too
    run(&mut s, "report.settings", json!({"export_data": "None"}));
    let e = s
        .export_view(&view, "visual.export_data", &json!({"visual": v}))
        .unwrap_err();
    assert!(e.contains("does not allow exporting"), "{e}");
    assert_eq!(
        s.revision,
        revision + 1,
        "only report.settings changed the session"
    );
}
