//! `visual.export_data` and `report.settings {export_data}`: the CSV and XLSX files hold the visual's
//! query result, the row limits hold, the report's export setting is honoured.

use serde_json::{Value, json};

use super::*;

pub(super) fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn tmp(name: &str) -> crate::tempdir::TempPath {
    crate::tempdir::TempPath::new("export-data", name)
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

/// The visual's data as the snapshot shows it (the viewer's query result), once it is there: a
/// snapshot gives its data a second, and what is left comes with the next one.
fn shown(s: &Session, visual: &str) -> Value {
    for _ in 0..100 {
        let snap = s.snapshot();
        let mut visuals = snap["report"]["pages"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|p| p["visuals"].as_array().unwrap());
        let data = &visuals
            .find(|v| v["name"] == visual)
            .unwrap_or_else(|| panic!("no visual {visual}"))["data"];
        if !data.is_null() {
            return data.clone();
        }
    }
    panic!("visual {visual} never got its data")
}

/// A CSV file's rows (RFC 4180 quoting), without the byte order mark.
fn read_csv(path: &Path) -> Vec<Vec<String>> {
    parse_csv(&std::fs::read_to_string(path).unwrap())
}

/// The rows of CSV text `text`.
pub(super) fn parse_csv(text: &str) -> Vec<Vec<String>> {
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

/// A visual drilled to a level of its hierarchy, or opened to several, exports the levels it shows.
#[test]
fn a_drilled_visual_exports_the_levels_it_shows() {
    let mut s = shop();
    for (kind, axis, value) in [
        ("clusteredColumnChart", "Category", "Y"),
        ("pivotTable", "Rows", "Values"),
    ] {
        let v = add_visual(
            &mut s,
            kind,
            json!([{"role": axis, "field": "Product[Category]"}, {"role": axis, "field": "Product[Product]"},
                   {"role": value, "field": "[Total]"}]),
        );
        let point = json!([{"c": 0, "v": "Wheels"}]);
        let mut levels = std::collections::HashSet::new();
        for action in [
            json!({"action": "drill_up"}),
            json!({"action": "drill_down", "point": point}),
            json!({"action": "drill_up"}),
            json!({"action": "drill_next"}),
            json!({"action": "drill_up"}),
            json!({"action": "drill_expand"}),
        ] {
            let mut p = action.clone();
            p["page"] = json!("Main");
            p["visual"] = json!(v);
            p["role"] = json!(axis);
            if s.execute("view.interact", &p).is_err() {
                // (nothing to come up from at the start)
                assert_eq!(action["action"], "drill_up");
            }
            let d = shown(&s, &v);
            let names: Vec<&Value> = d["columns"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| &c["name"])
                .collect();
            let r = run(&mut s, "visual.export_data", json!({"visual": v}));
            assert_eq!(r["columns"], json!(names), "{kind} {action}");
            if kind != "pivotTable" {
                assert_eq!(r["rows"], d["rows"].as_array().unwrap().len(), "{kind} {action}");
            }
            levels.insert(r["columns"].to_string());
        }
        assert!(levels.len() > 1, "{kind}: {levels:?}");
    }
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

/// A measure that gives a text in one row and a date in another: the text that writes a date is exported as it is, the date as a
/// date (G611).
#[test]
fn a_text_that_writes_a_date_beside_dates_is_exported_as_a_text() {
    let mut s = shop();
    let one = "SWITCH(SELECTEDVALUE(Sales[Product]), \"Bike\", \"2024-02-29\", \"Car\", DATE(2025, 1, 31), \"later\")";
    add_measure(&mut s, "Sales", "When", one);
    let fields =
        json!([{"role": "Values", "field": "Sales[Product]"}, {"role": "Values", "field": "[When]"}]);
    let v = add_visual(&mut s, "tableEx", fields);
    let mut export = |name: &str| {
        let out = tmp(name);
        let p = json!({"visual": v, "out": out.display().to_string()});
        run(&mut s, "visual.export_data", p);
        out
    };
    let of =
        |rows: Vec<Vec<String>>, product: &str| rows.iter().find(|r| r[0] == product).unwrap()[1].clone();
    let csv = export("when.csv");
    assert_eq!(of(read_csv(&csv), "Bike"), "2024-02-29");
    assert_eq!(of(read_csv(&csv), "Car"), "2025-01-31 00:00:00");
    let book = export("when.xlsx");
    assert_eq!(of(read_xlsx(&book), "Bike"), "2024-02-29");
    assert_ne!(of(read_xlsx(&book), "Car"), "2025-01-31");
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
    let card = tmp("card.csv");
    let out = card.display().to_string();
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
    let dat = tmp("card.dat");
    let r = run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "out": dat.display().to_string(), "format": "csv"}),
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
        dated: Default::default(),
        format: None,
    };
    let en = bicraft_locale::Locale::en_us();
    assert_eq!(csv_text(&json!("+1"), &text), "'+1");
    assert_eq!(csv_text(&json!("@x"), &text), "'@x");
    assert_eq!(csv_text(&json!("\t=1+1"), &text), "'\t=1+1");
    // a measure's column has no type: its text is text, its date a date
    let untyped = Col::of(&json!({"name": "m"}));
    assert_eq!(visual_csv_text(&json!("=1"), &untyped, None, en), "'=1");
    assert_eq!(
        visual_csv_text(&json!("2025-01-31"), &untyped, None, en),
        "2025-01-31 00:00:00"
    );
    assert_eq!(csv_text(&json!(true), &text), "True");
    // a visual's export: as Desktop 2.160 writes it (docs/formats/export-data.md)
    assert_eq!(visual_csv_text(&json!("@x"), &text, None, en), "'@x");
    assert_eq!(visual_csv_text(&json!(true), &text, None, en), "true");
    assert_eq!(xml_escape("a<b>&\"\u{1}"), "a&lt;b&gt;&amp;&quot;_x0001_");
    // a reader of XML takes a carriage return for a line feed
    assert_eq!(xml_escape("a\r\nb\rc\u{ffff}"), "a&#13;\nb&#13;c_xFFFF_");
    // text that reads as an escaped character stays that text
    assert_eq!(xml_escape("_x0041_ a_xyz _x00"), "_x005F_x0041_ a_xyz _x00");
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

/// Each cell of an XLSX file's sheet (`B2`) with its type, its format's code and its value.
fn formatted_cells(path: &Path) -> HashMap<String, (bool, String, String)> {
    let pkg = bicraft_opc::Package::open(path).unwrap();
    let styles = String::from_utf8(pkg.get("xl/styles.xml").unwrap().bytes().unwrap().to_vec()).unwrap();
    let after = |t: &str, a: &str| {
        t.split(a)
            .nth(1)
            .map(|x| x.split('"').next().unwrap().to_string())
    };
    let codes: HashMap<String, String> = styles
        .split("<numFmt ")
        .skip(1)
        .map(|f| {
            (
                after(f, "numFmtId=\"").unwrap(),
                after(f, "formatCode=\"").unwrap(),
            )
        })
        .collect();
    let xfs: Vec<String> = styles
        .split("<cellXfs")
        .nth(1)
        .unwrap()
        .split("<xf ")
        .skip(1)
        .map(|x| {
            let id = after(x, "numFmtId=\"").unwrap();
            codes.get(&id).cloned().unwrap_or(id)
        })
        .collect();
    let (values, sheet) = xlsx_cells(path);
    sheet
        .split("<c r=\"")
        .skip(1)
        .map(|c| {
            let tag = c.split('>').next().unwrap();
            let at = c.split('"').next().unwrap();
            let style = after(tag, " s=\"").map_or(0, |s| s.parse().unwrap());
            let text = tag.contains("t=\"inlineStr\"");
            (at.to_string(), (text, xfs[style].clone(), values[at].clone()))
        })
        .collect()
}

/// `T(Id, Day, Stamp, Clock, Name, Share, Price)`, each with a format string, and measures.
fn typed() -> Session {
    let mut s = Session::new();
    let m = r##"#table(type table [Id=Int64.Type, Day=date, Stamp=datetime, Clock=time, Name=text, Share=number, Price=number], {
        {1, #date(1850,7,4), #datetime(1850,7,4,6,30,0), #time(13,45,30), "_x0041_", 0.125, 1234.5},
        {9007199254740993, #date(1900,2,28), #datetime(2025,12,24,13,45,30), #time(0,0,0), "=1+1", 0.5, -3},
        {7000000000000000000, #date(1900,3,1), #datetime(2025,12,24,0,0,0), null, Text.Repeat("x", 40000), null, 0}})"##;
    run(&mut s, "model.new", json!({"name": "Typed"}));
    run(&mut s, "table.import", json!({"name": "T", "m": m}));
    for (c, f) in [
        ("Id", "0"),
        ("Day", "dd/mm/yyyy"),
        ("Clock", "hh:nn"),
        ("Share", "0.0%"),
        ("Price", "#,0.00 \"EUR\""),
    ] {
        let set = json!({"table": "T", "name": c, "format_string": f});
        run(&mut s, "column.set", set);
    }
    for (n, dax, f) in [
        ("When", "MAX(T[Stamp])", "mmm yyyy"),
        ("Total", "SUM(T[Price])", "#,0.0"),
    ] {
        let add = json!({"table": "T", "name": n, "expression": dax, "format_string": f});
        run(&mut s, "measure.add", add);
    }
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    s
}

/// Excel opens no workbook where a format has some 120 characters of text (G1106): such a column has its values alone.
#[test]
fn a_format_with_a_long_text_stays_out_of_a_workbook() {
    let mut s = typed();
    let short = format!("0 \"{}\"", "u".repeat(90));
    let long = format!("0 \"{}\"", "u".repeat(70)) + &"\\v".repeat(60);
    for (c, f) in [("Id", &short), ("Price", &long)] {
        let set = json!({"table": "T", "name": c, "format_string": f});
        run(&mut s, "column.set", set);
    }
    let fields = ["T[Id]", "T[Price]"].map(|f| json!({"role": "Values", "field": f}));
    let v = add_visual(&mut s, "tableEx", json!(fields));
    let out = tmp("long-format.xlsx");
    let to = json!({"visual": v, "out": out.display().to_string()});
    run(&mut s, "visual.export_data", to);
    let cells = formatted_cells(&out);
    assert!(cells["A2"].1.contains(&"u".repeat(90)), "{cells:?}");
    assert_eq!(cells["B2"], (false, "0".into(), "1234.5".into()));
}

#[test]
fn a_workbooks_cells_keep_their_values_and_show_them_as_the_report_does() {
    let mut s = typed();
    let field = |f: &str| json!({"role": "Values", "field": f});
    let fields = [
        "T[Id]", "T[Day]", "T[Stamp]", "T[Clock]", "T[Name]", "T[Share]", "T[Price]", "[When]",
    ]
    .map(field);
    let v = add_visual(&mut s, "tableEx", json!(fields));
    let out = tmp("typed.xlsx");
    let r = run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "out": out.display().to_string()}),
    );
    let cells = formatted_cells(&out);
    let at = |c: &str| {
        let (text, code, value) = cells.get(c).unwrap_or_else(|| panic!("no {c}: {cells:?}"));
        (*text, code.as_str(), value.as_str())
    };
    // the first row: Id 1
    assert_eq!(at("A2"), (false, "0", "1"));
    // no spreadsheet has a day before 1900, and they disagree on January and February 1900
    assert_eq!(at("B2"), (true, "0", "1850-07-04"));
    assert_eq!(at("C2"), (true, "0", "1850-07-04 06:30:00"));
    assert_eq!(at("B3"), (true, "0", "1900-02-28"));
    assert_eq!(at("B4"), (false, "dd/mm/yyyy", "61"));
    // a time of day is not a date in 1899, midnight included
    assert_eq!(at("D2").1, "hh:mm");
    assert_eq!(at("D3"), (false, "hh:mm", "0"));
    // text that would read as a character, or run
    assert_eq!(at("E2").2, "_x005F_x0041_");
    assert_eq!(at("E3"), (true, "0", "=1+1"));
    assert_eq!(at("F2"), (false, "0.0%", "0.125"));
    assert_eq!(at("G2"), (false, "#,0.00&quot; EUR&quot;", "1234.5"));
    // a date a measure gives, though its column has no type
    let (text, code, _) = at("H3");
    assert_eq!((text, code), (false, "mmm yyyy"));
    // digits a cell's number would lose; a long number that loses none stays one
    assert_eq!(at("A3"), (true, "0", "9007199254740993"));
    assert_eq!(at("A4"), (false, "0", "7000000000000000000"));
    // a text longer than a cell holds is cut, and the answer says so
    assert_eq!(at("E4").2.chars().count(), CELL_TEXT);
    assert!(r["warnings"][0].as_str().unwrap().contains("cut"), "{r}");
    // a column is wide enough for its numbers
    let (_, sheet) = xlsx_cells(&out);
    let width = |n: usize| -> usize {
        let col = sheet.split("<col ").nth(n).unwrap();
        col.split("width=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .parse()
            .unwrap()
    };
    assert!(width(3) > "1850-07-04 06:30:00".len());
    assert!(sheet.find("<cols>").unwrap() < sheet.find("<sheetData>").unwrap());
}

#[test]
fn a_cross_table_has_its_columns_in_the_matrixs_order() {
    let mut s = typed();
    // the first row met (the largest Share comes last) holds the last days
    let fields = json!([{"role": "Rows", "field": "T[Share]"}, {"role": "Columns", "field": "T[Day]"},
                        {"role": "Values", "field": "[Total]"}]);
    let v = add_visual(&mut s, "pivotTable", fields);
    let out = tmp("ordered.xlsx");
    let params = json!({"visual": v, "kind": "current_layout", "out": out.display().to_string()});
    run(&mut s, "visual.export_data", params);
    let cells = formatted_cells(&out);
    let head: Vec<&str> = ["B1", "C1", "D1"].iter().map(|c| cells[*c].2.as_str()).collect();
    assert_eq!(head, ["04/07/1850", "28/02/1900", "01/03/1900"]);
    // under their own headers, by their formats: the blank share is on the last day
    assert_eq!(cells["D3"].2, "0");
    assert_eq!(cells["B4"], (false, "#,0.0".to_string(), "1234.5".to_string()));
}

/// More column groups than a worksheet has columns.
#[test]
fn a_cross_table_stays_within_a_worksheets_columns() {
    let cols = ["R", "C", "V", "W"].map(Col::text);
    let rows: Vec<Value> = (0..10_000)
        .map(|i| json!(["r", format!("{i:05}"), i, i]))
        .collect();
    let roles = ["Rows", "Columns", "Values", "Values"];
    let en = bicraft_locale::Locale::en_us();
    let grid = cross_table(&cols, &roles, &rows, &AxisOrder::default(), en, &|r, c| {
        ((r, c) == (3, 2)).then_some("0.0%")
    });
    assert!(grid.cols.len() <= 16_384, "{}", grid.cols.len());
    assert_eq!((grid.cols.len() - 1) / 2 + grid.left_out, 10_000);
    // a value's own format follows it: the fourth column key's first value
    assert_eq!(grid.formats, HashMap::from([((0, 7), "0.0%")]));
    assert_eq!(grid.merges.last().map(|m| m.2 + 1), Some(grid.cols.len()));
}

/// The sheet of a visual that reads from right to left has its first column at the right; its cells are
/// where they are in any other.
#[test]
fn a_turned_visuals_sheet_reads_from_the_right() {
    let mut s = shop();
    let fields =
        json!([{"role": "Values", "field": "Product[Category]"}, {"role": "Values", "field": "[Total]"}]);
    let v = add_visual(&mut s, "tableEx", fields);
    let mut sheet = |direction: &str| {
        let set = json!({"page": "Main", "visual": v, "direction": direction});
        run(&mut s, "page.set_direction", set);
        let out = tmp("turned.xlsx");
        let params = json!({"visual": v, "out": out.display().to_string()});
        run(&mut s, "visual.export_data", params);
        xlsx_cells(&out)
    };
    let ((cells, ltr), (turned, rtl)) = (sheet("ltr"), sheet("rtl"));
    assert_eq!(cells, turned);
    assert_eq!(cells.get("A1").map(String::as_str), Some("Category"));
    assert!(!ltr.contains("rightToLeft"), "{ltr}");
    // the schema wants the views before the rows
    let view = rtl.find("<sheetView rightToLeft=\"1\"").expect("the view");
    assert!(view < rtl.find("<sheetData>").unwrap());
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
    let dir = crate::tempdir::TempDir::new("export-roles");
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

#[test]
fn a_views_rows_and_records_follow_its_view_as() {
    // G165 (#35): a reader's windows and See records read under its own View as, as its
    // snapshot and exports do; the session's are not
    let mut s = shop();
    run(&mut s, "role.add", json!({"name": "Toys"}));
    run(
        &mut s,
        "role.set_filter",
        json!({"role": "Toys", "table": "Product", "filter_expression": "Product[Category] = \"Toys\""}),
    );
    let v = add_visual(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Sales[Product]"}, {"role": "Values", "field": "[Total]"}]),
    );
    let mut view = crate::Interactions::default();
    s.interact_view(&mut view, &json!({"action": "view_as", "roles": ["Toys"]}))
        .unwrap();
    let read = |s: &mut Session, view: &mut crate::Interactions, action: &str| {
        s.interact_view(view, &json!({"action": action, "page": "Main", "visual": v}))
            .unwrap()
    };
    let rows = read(&mut s, &mut view, "rows");
    assert_eq!(rows["rows"]["data"]["rows"], json!([["=Ball", 5]]), "{rows}");
    let records = read(&mut s, &mut view, "records");
    let n = |x: &Value| x["rows"].as_array().map_or(0, Vec::len);
    let all = run(&mut s, "visual.records", json!({"page": "Main", "visual": v}));
    assert!(n(&records["records"]) == 1 && n(&all) > 1, "{records} {all}");
}

/// The measures the row-by-row evaluator now streams: iterators over the visual's table (or a
/// filtered one), `CALCULATE` with a filter on that table's columns, and the arithmetic of them.
const STREAMED_MEASURES: &[(&str, &str)] = &[
    ("TwiceK", "SUMX(Mixed, Mixed[K] * 2)"),
    ("SumK", "SUMX(Mixed, Mixed[K])"),
    ("Filtered", "SUMX(FILTER(Mixed, Mixed[G] > 5), Mixed[K])"),
    ("CountG", "COUNTX(Mixed, Mixed[G])"),
    ("RowsFilt", "COUNTROWS(FILTER(Mixed, Mixed[G] > 5))"),
    ("MinX", "MINX(Mixed, Mixed[K] * 3)"),
    ("MaxG", "MAXX(FILTER(Mixed, Mixed[T] <> \"t3\"), Mixed[G])"),
    ("AvgX", "AVERAGEX(Mixed, Mixed[K] - 1)"),
    (
        "RowsT1",
        "CALCULATE(COUNTROWS(Mixed), AND(Mixed[T] = \"t1\", Mixed[G] >= 2))",
    ),
    ("CalcEq", "CALCULATE(SUM(Mixed[K]), Mixed[T] = \"t1\")"),
    ("CalcIn", "CALCULATE(SUM(Mixed[K]), Mixed[G] IN {1, 2, 3})"),
    (
        "CalcKeep",
        "CALCULATE(SUM(Mixed[G]), KEEPFILTERS(Mixed[T] <> \"t2\"))",
    ),
    ("CalcNone", "CALCULATE(SUM(Mixed[K]), Mixed[G] = 999)"),
    (
        "Ratio",
        "DIVIDE(SUMX(Mixed, Mixed[K] * Mixed[G]), CALCULATE(SUM(Mixed[K]), Mixed[T] = \"t2\"))",
    ),
];

/// A visual's rows as its CSV file writes them (a blank an empty cell).
fn shown_rows(d: &Value) -> Vec<Vec<String>> {
    d["rows"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .map(|r| {
                    r.as_array()
                        .map(|cells| cells.iter().map(cell_csv).collect())
                        .unwrap_or_default()
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A cell as the CSV file writes it (a text value starting with `=` or `+` gets a `'`; a date
/// is `yyyy-mm-dd hh:mm:ss`, a boolean `true` or `false`).
fn cell_csv(v: &Value) -> String {
    match v {
        Value::String(t) if t.starts_with(['=', '+', '-', '@']) => format!("'{t}"),
        Value::String(t) if serial(t).is_some() => desktop_date_time(t),
        Value::Bool(b) => b.to_string(),
        _ => cell_text(v),
    }
}

#[test]
fn an_export_with_an_iterator_or_a_filtered_measure_writes_the_rows_the_visual_shows() {
    // the new shapes under the general evaluator's 20,000 combinations: the export's rows are
    // those of the full row-by-row evaluation, and, any order, the general evaluator's
    let setup = || {
        let mut s = shop();
        add_scrambled(&mut s, "Mixed", 3_000);
        for (name, dax) in STREAMED_MEASURES {
            add_measure(&mut s, "Mixed", name, dax);
        }
        add_measure(
            &mut s,
            "Sales",
            "IterAmount",
            "SUMX(Sales, Sales[Amount] * Sales[Qty])",
        );
        add_measure(
            &mut s,
            "Sales",
            "KeepQty",
            "CALCULATE(SUM(Sales[Amount]), Sales[Qty] >= 2)",
        );
        s
    };
    let mut s = setup();
    // a session of its own for the general evaluator: the preview cache keeps a visual's result
    // by its fields, not by the evaluator that computed it
    let mut gs = setup();
    let field = |f: &str| json!({"role": "Values", "field": f});
    type Case = (Value, Option<(&'static str, &'static str)>, bool);
    let cases: Vec<Case> = vec![
        (
            json!([
                field("Mixed[T]"),
                field("Mixed[G]"),
                field("[TwiceK]"),
                field("[RowsFilt]")
            ]),
            None,
            false,
        ),
        (
            json!([field("Mixed[T]"), field("Mixed[G]"), field("[SumK]")]),
            Some(("Mixed[T]", "asc")),
            false,
        ),
        (
            json!([
                field("Mixed[T]"),
                field("Mixed[G]"),
                field("[CountG]"),
                field("[RowsT1]")
            ]),
            Some(("[CountG]", "desc")),
            true,
        ),
        (
            json!([field("Mixed[T]"), field("[Filtered]"), field("[MaxG]")]),
            None,
            false,
        ),
        (
            json!([
                field("Mixed[T]"),
                field("Mixed[G]"),
                field("[MinX]"),
                field("[AvgX]")
            ]),
            Some(("[MaxG]", "desc")),
            false,
        ),
        (
            json!([field("Mixed[T]"), field("[CalcEq]"), field("[CalcIn]")]),
            None,
            false,
        ),
        (
            json!([field("Mixed[T]"), field("[CalcKeep]"), field("[CalcNone]")]),
            Some(("[CalcKeep]", "asc")),
            false,
        ),
        (
            json!([field("Mixed[T]"), field("Mixed[G]"), field("[Ratio]")]),
            Some(("[Ratio]", "desc")),
            true,
        ),
        // no grouping column: the visual's one row of values
        (
            json!([field("[SumK]"), field("[CalcEq]"), field("[CalcNone]")]),
            None,
            false,
        ),
        // grouping by a related table: the iterator's rows reach the groups through the
        // relationship
        (
            json!([
                field("Product[Category]"),
                field("Sales[Product]"),
                field("[IterAmount]"),
                field("[KeepQty]")
            ]),
            Some(("[IterAmount]", "desc")),
            false,
        ),
    ];
    for (i, (fields, sort, filtered)) in cases.into_iter().enumerate() {
        let v = add_visual(&mut s, "tableEx", fields.clone());
        let gv = add_visual(&mut gs, "tableEx", fields.clone());
        let arrange = |s: &mut Session, v: &str| {
            if let Some((f, dir)) = sort {
                run(
                    s,
                    "visual.set_sort",
                    json!({"page": "Main", "visual": v, "field": f, "direction": dir}),
                );
            }
            if filtered {
                run(
                    s,
                    "visual.filter",
                    json!({"page": "Main", "visual": v, "field": "Mixed[T]", "not_in": ["t3"]}),
                );
            }
        };
        arrange(&mut s, &v);
        arrange(&mut gs, &gv);
        // the general evaluator's answer (under its 20,000 combinations)
        crate::preview::set_row_by_row_first(false);
        let g = shown(&gs, &gv);
        assert_eq!(g["status"], "ok", "case {i}: {g}");
        let mut general = shown_rows(&g);
        general.sort();
        // the full row-by-row evaluation, then the export from the row-by-row evaluator's own
        // streaming pass (its first groups): the same rows, in the visual's order
        crate::preview::set_row_by_row_first(true);
        let d = shown(&s, &v);
        assert_eq!(d["status"], "ok", "case {i}: {d}");
        assert!(!d["truncated"].as_bool().unwrap_or(true), "case {i}: {d}");
        let want = shown_rows(&d);
        let out = tmp(&format!("streamed{i}.csv"));
        let r = run(
            &mut s,
            "visual.export_data",
            json!({"visual": v, "out": out.display().to_string()}),
        );
        crate::preview::set_row_by_row_first(false);
        assert_eq!(r["total_rows"].as_u64(), Some(want.len() as u64), "case {i}: {r}");
        assert_eq!(g["total_rows"].as_u64(), Some(want.len() as u64), "case {i}: {g}");
        let got: Vec<Vec<String>> = read_csv(&out)[1..].to_vec();
        assert_eq!(got, want, "case {i} {fields}");
        let mut sorted = got;
        sorted.sort();
        assert_eq!(
            sorted, general,
            "case {i}: the general evaluator differs ({fields})"
        );
    }
}

#[test]
fn an_export_with_an_iterator_over_the_grouping_cap_writes_the_rows_the_visual_shows() {
    // 21,000 groups: past the general evaluator's 20,000 combinations, which refused the export
    // before, and under the row-by-row evaluator's 50,000 in tests
    let mut s = shop();
    add_scrambled(&mut s, "Wide", 21_000);
    add_measure(&mut s, "Wide", "TwiceK", "SUMX(Wide, Wide[K] * 2)");
    add_measure(
        &mut s,
        "Wide",
        "ThreeK",
        "CALCULATE(SUM(Wide[K]), Wide[G] < 1000) * 3",
    );
    let v = add_visual(
        &mut s,
        "tableEx",
        json!([
            {"role": "Values", "field": "Wide[K]"},
            {"role": "Values", "field": "[TwiceK]"},
            {"role": "Values", "field": "[ThreeK]"},
        ]),
    );
    crate::preview::set_row_by_row_first(true);
    let d = shown(&s, &v);
    assert_eq!(d["status"], "ok", "{d}");
    assert_eq!(d["truncated"], true, "{d}");
    let want = shown_rows(&d);
    assert_eq!(want.len(), 1000);
    let out = tmp("wide_iterator.csv");
    let r = run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "out": out.display().to_string()}),
    );
    crate::preview::set_row_by_row_first(false);
    assert_eq!(
        (r["rows"].as_u64(), r["total_rows"].as_u64()),
        (Some(21_000), Some(21_000)),
        "{r}"
    );
    let csv = read_csv(&out);
    assert_eq!(&csv[1..1 + want.len()], &want[..], "the first rows differ");
}

#[test]
fn an_export_with_an_iterator_past_the_grouping_caps_writes_its_first_rows() {
    // 60,000 groups: more than the general evaluator's 20,000 combinations, which refused the
    // export before, and more than the row-by-row evaluator groups in tests (50,000)
    let mut s = shop();
    add_scrambled(&mut s, "Huge", 60_000);
    add_measure(&mut s, "Huge", "TwiceK", "SUMX(Huge, Huge[K] * 2)");
    add_measure(
        &mut s,
        "Huge",
        "KeepT1",
        "CALCULATE(SUM(Huge[K]), Huge[T] = \"t1\")",
    );
    let v = add_visual(
        &mut s,
        "tableEx",
        json!([
            {"role": "Values", "field": "Huge[K]"},
            {"role": "Values", "field": "[TwiceK]"},
            {"role": "Values", "field": "[KeepT1]"},
        ]),
    );
    let out = tmp("huge_iterator.csv");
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
    // K, twice K, and K where the row's T is t1 (blank elsewhere): every K appears once
    let mut want: Vec<(u32, u32, String)> = scrambled(60_000)
        .into_iter()
        .map(|(k, t, _)| (k, 2 * k, if t == "t1" { k.to_string() } else { String::new() }))
        .collect();
    want.sort_by_key(|w| w.0);
    let body: Vec<(u32, u32, String)> = read_csv(&out)[1..]
        .iter()
        .map(|r| (r[0].parse().unwrap(), r[1].parse().unwrap(), r[2].clone()))
        .collect();
    assert_eq!(body, want[..30_000], "the first rows differ");
}

/// A measure's name, its DAX and its value for each K.
type Expected<'a> = (&'a str, &'a str, &'a dyn Fn(usize) -> String);

/// Lifts an export's time budget on this thread for a test that does not test it, so a slow
/// machine (a debug build on a CI runner) writes every row instead of stopping at the budget;
/// the budget comes back when the guard drops.
struct SlowMachine;

impl SlowMachine {
    fn lift_deadline() -> Self {
        crate::preview::set_export_caps(None, Some(std::time::Duration::from_secs(3600)));
        SlowMachine
    }
}

impl Drop for SlowMachine {
    fn drop(&mut self) {
        crate::preview::set_export_caps(None, None);
    }
}

/// The CSV rows of an export of `Huge[K]` and measure `name` = `dax` (added to `Huge`), which
/// must write its first 30,000 rows of more than 30,000.
fn first_rows_of(s: &mut Session, name: &str, dax: &str) -> Vec<Vec<String>> {
    add_measure(s, "Huge", name, dax);
    let v = add_visual(
        s,
        "tableEx",
        json!([
            {"role": "Values", "field": "Huge[K]"},
            {"role": "Values", "field": format!("[{name}]")},
        ]),
    );
    let out = tmp(&format!("first_rows_{name}.csv"));
    let r = s
        .execute(
            "visual.export_data",
            &json!({"visual": v, "out": out.display().to_string()}),
        )
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    assert_eq!(
        (r["rows"].as_u64(), r["truncated"].as_bool()),
        (Some(30_000), Some(true)),
        "{name}: {r}"
    );
    assert!(
        r["warnings"][0].as_str().unwrap().contains("30000"),
        "{name}: {r}"
    );
    read_csv(&out)[1..].to_vec()
}

#[test]
fn an_iterator_bicraft_does_not_stream_takes_the_general_evaluators_values() {
    let _deadline = SlowMachine::lift_deadline();
    // a filter on another table, an iterator over another table and a filter on a grouping
    // column are not computed row by row: past 20,000 combinations (refused before) the general
    // evaluator computes the export's first rows, K from 0; a measure that refers to itself is
    // still an error
    let mut s = shop();
    add_scrambled(&mut s, "Huge", 60_000);
    let value_of: [Expected<'_>; 4] = [
        // Product does not filter Huge: each K's own sum
        (
            "OtherFilter",
            "CALCULATE(SUM(Huge[K]), Product[Category] = \"Toys\")",
            &|k| k.to_string(),
        ),
        (
            "OtherTable",
            "SUMX(Product, IF(Product[Product] = \"Bike\", 1, 0))",
            &|_| "1".to_string(),
        ),
        // the filter replaces the group's K
        ("GroupedFilter", "CALCULATE(SUM(Huge[K]), Huge[K] = 1)", &|_| {
            "1".to_string()
        }),
        // an iterator over a table no grouping column is reachable from
        ("OtherIterator", "SUMX(Sales, Sales[Qty] * 2)", &|_| {
            "30".to_string()
        }),
    ];
    for (name, dax, value) in value_of {
        let rows = first_rows_of(&mut s, name, dax);
        for (k, row) in rows.iter().enumerate() {
            assert_eq!(row, &vec![k.to_string(), value(k)], "{name}");
        }
    }
    add_measure(&mut s, "Huge", "Loop", "[Loop]");
    let v = add_visual(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Huge[K]"}, {"role": "Values", "field": "[Loop]"}]),
    );
    let out = tmp("first_rows_loop.csv");
    let e = s
        .execute(
            "visual.export_data",
            &json!({"visual": v, "out": out.display().to_string()}),
        )
        .expect_err("a measure that refers to itself was exported");
    assert!(e.contains("Loop"), "{e}");
}

#[test]
fn an_export_with_a_currency_iterator_writes_the_visuals_values_exactly() {
    // Currency (fixed decimal) values: an iterator's product and an average are kept in 1/10 000
    // units, as the general evaluator keeps them, not summed as doubles
    let mut s = shop();
    let money = r#"#table({"Prix", "Qte"}, {{0.1, 2}, {0.2, 2}, {12.34, 3}, {0.0001, 3}, {99.9999, 1}})"#;
    run(
        &mut s,
        "table.add",
        json!({"name": "Money", "partition": {"source_type": "m", "expression": money}}),
    );
    for (c, t) in [("Prix", "decimal"), ("Qte", "int64")] {
        run(
            &mut s,
            "column.add",
            json!({"table": "Money", "name": c, "data_type": t}),
        );
    }
    add_measure(
        &mut s,
        "Money",
        "Produit",
        "SUMX(Money, Money[Prix] * Money[Qte])",
    );
    add_measure(
        &mut s,
        "Money",
        "Filtre",
        "CALCULATE(SUM(Money[Prix]), Money[Qte] > 1)",
    );
    add_measure(
        &mut s,
        "Money",
        "FiltrePrix",
        "CALCULATE(SUM(Money[Prix]), Money[Prix] < 50)",
    );
    add_measure(&mut s, "Money", "Moyenne", "AVERAGEX(Money, Money[Prix] / 3)");
    // [Filtre] filters the grouping column, which replaces the group's filter: the row-by-row
    // evaluator leaves that visual to the general one. [FiltrePrix] filters another column, so
    // the row-by-row evaluator computes the second visual and the comparison is between the two.
    let mut shown_by = Vec::new();
    for (i, filtered) in ["[Filtre]", "[FiltrePrix]"].into_iter().enumerate() {
        let v = add_visual(
            &mut s,
            "tableEx",
            json!([
                {"role": "Values", "field": "Money[Qte]"},
                {"role": "Values", "field": "[Produit]"},
                {"role": "Values", "field": filtered},
                {"role": "Values", "field": "[Moyenne]"},
            ]),
        );
        crate::preview::set_row_by_row_first(false);
        let g = shown(&s, &v);
        assert_eq!(g["status"], "ok", "{g}");
        let mut general = shown_rows(&g);
        general.sort();
        crate::preview::set_row_by_row_first(true);
        let d = shown(&s, &v);
        assert_eq!(d["status"], "ok", "{d}");
        let want = shown_rows(&d);
        let out = tmp(&format!("money{i}.csv"));
        let r = run(
            &mut s,
            "visual.export_data",
            json!({"visual": v, "out": out.display().to_string()}),
        );
        crate::preview::set_row_by_row_first(false);
        let got = read_csv(&out)[1..].to_vec();
        assert_eq!(got, want, "{filtered}: {r}");
        let mut sorted = got;
        sorted.sort();
        assert_eq!(sorted, general, "{filtered}: the general evaluator differs");
        // exact sums in 1/10 000 units: (0.1 + 0.2) × 2 = 0.6 (0.6000000000000001 as doubles)
        assert!(
            want.iter().any(|r| r[0] == "2" && r[1] == "0.6"),
            "{filtered}: the iterator's sum is not exact: {want:?}"
        );
        shown_by.push(want);
    }
    // 0.1 + 0.2 + 12.34 + 0.0001 = 12.6401 on every row; 0.1 + 0.2 = 0.3 in the group of 2
    // (0.30000000000000004 as doubles)
    assert!(
        shown_by[0].iter().any(|r| r[2] == "12.6401"),
        "the filtered sum is not exact: {:?}",
        shown_by[0]
    );
    assert!(
        shown_by[1].iter().any(|r| r[0] == "2" && r[2] == "0.3"),
        "the filtered sum is not exact: {:?}",
        shown_by[1]
    );
}

/// The counts a grouped visual reads from table expressions: `COUNTROWS(FILTER(…))` and its
/// siblings (an iterator over a filtered table, `COUNTROWS` of `VALUES` and of `ALL`, a
/// `CALCULATE` whose filter argument is a `FILTER`).
const COUNTED_SHAPES: &[(&str, &str)] = &[
    // never blank: it keeps a group's row visible where every other value is blank
    ("CountG", "COUNTX(Mixed, Mixed[G])"),
    ("RowsGt5", "COUNTROWS(FILTER(Mixed, Mixed[G] > 5))"),
    (
        "RowsT1",
        "COUNTROWS(FILTER(Mixed, AND(Mixed[T] = \"t1\", Mixed[G] >= 2)))",
    ),
    ("RowsK", "COUNTROWS(FILTER(Mixed, Mixed[K] > 100))"),
    ("SumG", "SUMX(FILTER(Mixed, Mixed[G] > 5), Mixed[G])"),
    ("ValsG", "COUNTROWS(VALUES(Mixed[G]))"),
    ("AllRows", "COUNTROWS(ALL(Mixed))"),
    (
        "CalcRows",
        "CALCULATE(COUNTROWS(Mixed), FILTER(Mixed, Mixed[G] > 5))",
    ),
];

/// A `dax.evaluate` query's rows as cells, in the order of its columns.
fn dax_cells(d: &Value) -> Vec<Vec<String>> {
    let Some(result) = d["results"].get(0) else {
        return Vec::new();
    };
    let columns: Vec<String> = result["columns"]
        .as_array()
        .map(|cs| {
            cs.iter()
                .filter_map(|c| c["name"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    result["rows"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .map(|r| {
                    columns
                        .iter()
                        .map(|c| cell_csv(r.get(c).unwrap_or(&Value::Null)))
                        .collect()
                })
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn a_grouped_visual_counts_the_rows_its_filter_keeps() {
    // `COUNTROWS(FILTER(fact, predicate))` in a group's filter context: `FILTER` iterates the
    // fact's rows the group leaves, so the count is the group's (blank when none of them pass),
    // and the general evaluator, the row-by-row evaluator, the export and `dax.evaluate` agree
    let setup = || {
        let mut s = shop();
        add_scrambled(&mut s, "Mixed", 300);
        for (name, dax) in COUNTED_SHAPES {
            add_measure(&mut s, "Mixed", name, dax);
        }
        s
    };
    let mut s = setup();
    // a session of its own per evaluator: the preview cache keeps a visual's result by its
    // fields, not by the evaluator that computed it
    let mut gs = setup();
    let field = |f: &str| json!({"role": "Values", "field": f});
    // (grouping fields, value fields)
    let cases: Vec<(Vec<&str>, Vec<&str>)> = vec![
        (
            vec!["Mixed[T]", "Mixed[G]"],
            vec!["CountG", "RowsGt5", "RowsT1", "RowsK", "SumG", "CalcRows"],
        ),
        (vec!["Mixed[T]"], vec!["ValsG", "AllRows", "RowsGt5"]),
        (vec!["Mixed[G]"], vec!["ValsG", "AllRows", "CalcRows"]),
    ];
    let mut saw_none = false;
    let mut saw_some = false;
    let mut saw_all = false;
    for (i, (groups, values)) in cases.into_iter().enumerate() {
        let mut fields: Vec<Value> = groups.iter().map(|g| field(g)).collect();
        fields.extend(values.iter().map(|v| field(&format!("[{v}]"))));
        let v = add_visual(&mut s, "tableEx", Value::Array(fields.clone()));
        let gv = add_visual(&mut gs, "tableEx", Value::Array(fields));
        // the general evaluator
        crate::preview::set_row_by_row_first(false);
        let g = shown(&gs, &gv);
        assert_eq!(g["status"], "ok", "case {i}: {g}");
        let general = shown_rows(&g);
        // the full row-by-row evaluation, then the export from its streaming pass
        crate::preview::set_row_by_row_first(true);
        let d = shown(&s, &v);
        assert_eq!(d["status"], "ok", "case {i}: {d}");
        let want = shown_rows(&d);
        let out = tmp(&format!("counted{i}.csv"));
        let r = run(
            &mut s,
            "visual.export_data",
            json!({"visual": v, "out": out.display().to_string()}),
        );
        crate::preview::set_row_by_row_first(false);
        assert_eq!(r["total_rows"].as_u64(), Some(want.len() as u64), "case {i}: {r}");
        assert_eq!(read_csv(&out)[1..].to_vec(), want, "case {i}: the export");
        // both evaluators give dax.evaluate's values for the same grouping
        let args: Vec<String> = groups.iter().map(|g| g.to_string()).collect();
        let items: Vec<String> = values
            .iter()
            .enumerate()
            .map(|(k, name)| format!("\"v{k}\", [{name}]"))
            .collect();
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS({}, {})",
            args.join(", "),
            items.join(", ")
        );
        let dax = run(&mut s, "dax.evaluate", json!({"query": q}));
        let mut dax = dax_cells(&dax);
        let mut general_sorted = general.clone();
        let mut want_sorted = want.clone();
        general_sorted.sort();
        want_sorted.sort();
        dax.sort();
        assert_eq!(general_sorted, dax, "case {i}: the general evaluator, {q}");
        assert_eq!(want_sorted, dax, "case {i}: the row-by-row evaluator, {q}");
        if i == 0 {
            // case 0 groups by T and G, so a dax row is T, G, then the values CountG, RowsGt5,
            // RowsT1, RowsK, SumG, CalcRows
            for row in &dax {
                let g: f64 = row[1].parse().unwrap_or(0.0);
                let all = row[2].clone();
                let (gt5, t1, k) = (row[3].clone(), row[4].clone(), row[5].clone());
                let (sum, calc) = (row[6].clone(), row[7].clone());
                // a group of each kind: none of its rows kept, some, all
                saw_none |= gt5.is_empty() || t1.is_empty() || k.is_empty();
                saw_some |= !k.is_empty() && k != all;
                saw_all |= gt5 == all;
                // above 5 every row of the group passes, and `SUMX` over the same rows adds the
                // column once per row; `CALCULATE(COUNTROWS(Mixed), FILTER(…))` counts them too
                if g > 5.0 {
                    assert_eq!(gt5, all, "a group above 5 keeps its rows: {row:?}");
                    assert_eq!(calc, all, "and CALCULATE counts them: {row:?}");
                    assert_eq!(
                        sum.parse::<f64>().unwrap_or(0.0),
                        g * all.parse::<f64>().unwrap_or(0.0),
                        "and SUMX adds the column once per row: {row:?}"
                    );
                } else {
                    assert!(gt5.is_empty(), "a group at or below 5 keeps none: {row:?}");
                    assert!(calc.is_empty(), "and CALCULATE counts none: {row:?}");
                }
            }
        }
    }
    assert!(
        saw_none && saw_some && saw_all,
        "the groups do not cover none, some and all rows"
    );
}

#[test]
fn an_export_with_counted_rows_streams_past_the_grouping_cap() {
    // 60,000 groups: more than the general evaluator's 20,000 combinations, which refused the
    // export before; `COUNTROWS(FILTER(…))` streams as `SUMX(FILTER(…))` does
    let mut s = shop();
    add_scrambled(&mut s, "Huge", 60_000);
    for (name, dax) in [
        ("RowsT1", "COUNTROWS(FILTER(Huge, Huge[T] = \"t1\"))"),
        // never blank, so every one of the 60,000 groups is shown
        ("Lignes", "COUNTROWS(Huge)"),
    ] {
        add_measure(&mut s, "Huge", name, dax);
    }
    let v = add_visual(
        &mut s,
        "tableEx",
        json!([
            {"role": "Values", "field": "Huge[K]"},
            {"role": "Values", "field": "[RowsT1]"},
            {"role": "Values", "field": "[Lignes]"},
        ]),
    );
    let out = tmp("counted_rows.csv");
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
    // one row per K, counting the row where its T is t1
    let mut want: Vec<(u32, String, String)> = scrambled(60_000)
        .into_iter()
        .map(|(k, t, _)| {
            (
                k,
                if t == "t1" { "1".to_string() } else { String::new() },
                "1".to_string(),
            )
        })
        .collect();
    want.sort_by_key(|w| w.0);
    let body: Vec<(u32, String, String)> = read_csv(&out)[1..]
        .iter()
        .map(|r| (r[0].parse().unwrap(), r[1].clone(), r[2].clone()))
        .collect();
    assert_eq!(body, want[..30_000], "the first rows differ");
}

/// A visual's case: its fields, its saved sort (field, direction), whether it is filtered by
/// `<table>[T]` not in `t3`.
type Shape = (Value, Option<(&'static str, &'static str)>, Option<&'static str>);

/// Each case's visual three ways, in two sessions `setup` makes: the general evaluator's answer
/// (under its 20,000 combinations), the full row-by-row evaluation, and the export from the
/// row-by-row evaluator's streaming pass. The export writes the row-by-row rows in the visual's
/// order, and they are the general evaluator's rows in any order.
fn agrees_with_the_general_evaluator(setup: &dyn Fn() -> Session, cases: Vec<Shape>, name: &str) {
    let mut s = setup();
    // a session of its own for the general evaluator: the preview cache keeps a visual's result
    // by its fields, not by the evaluator that computed it
    let mut gs = setup();
    for (i, (fields, sort, filtered)) in cases.into_iter().enumerate() {
        let v = add_visual(&mut s, "tableEx", fields.clone());
        let gv = add_visual(&mut gs, "tableEx", fields.clone());
        let arrange = |s: &mut Session, v: &str| {
            if let Some((f, dir)) = sort {
                run(
                    s,
                    "visual.set_sort",
                    json!({"page": "Main", "visual": v, "field": f, "direction": dir}),
                );
            }
            if let Some(t) = filtered {
                run(
                    s,
                    "visual.filter",
                    json!({"page": "Main", "visual": v, "field": format!("{t}[T]"), "not_in": ["t3"]}),
                );
            }
        };
        arrange(&mut s, &v);
        arrange(&mut gs, &gv);
        crate::preview::set_row_by_row_first(false);
        let g = shown(&gs, &gv);
        assert_eq!(g["status"], "ok", "case {i}: {g}");
        let mut general = shown_rows(&g);
        general.sort();
        crate::preview::set_row_by_row_first(true);
        let d = shown(&s, &v);
        assert_eq!(d["status"], "ok", "case {i}: {d}");
        assert!(!d["truncated"].as_bool().unwrap_or(true), "case {i}: {d}");
        let want = shown_rows(&d);
        let out = tmp(&format!("{name}{i}.csv"));
        let r = run(
            &mut s,
            "visual.export_data",
            json!({"visual": v, "out": out.display().to_string()}),
        );
        crate::preview::set_row_by_row_first(false);
        assert_eq!(r["total_rows"].as_u64(), Some(want.len() as u64), "case {i}: {r}");
        assert_eq!(g["total_rows"].as_u64(), Some(want.len() as u64), "case {i}: {g}");
        let got: Vec<Vec<String>> = read_csv(&out)[1..].to_vec();
        assert_eq!(got, want, "case {i} {fields}");
        let mut sorted = got;
        sorted.sort();
        assert_eq!(
            sorted, general,
            "case {i}: the general evaluator differs ({fields})"
        );
    }
}

/// Measures whose conditions are on a group's aggregated values: `IF`, `SWITCH`, `ISBLANK`,
/// `COALESCE`, comparisons, `AND`/`OR`/`NOT`; the last ones are not blank where their
/// aggregations are, so every group of the table shows.
const CONDITIONS: &[(&str, &str)] = &[
    ("SumK", "SUM(Mixed[K])"),
    ("SumG", "SUM(Mixed[G])"),
    ("Rows", "COUNTROWS(Mixed)"),
    ("Cond", "IF([SumG] > 30, [SumK] / [Rows])"),
    ("IfElse", "IF(SUM(Mixed[G]) >= 24, SUM(Mixed[K]), -SUM(Mixed[G]))"),
    ("NoZero", "IF([SumG] = 0, BLANK(), DIVIDE([SumK], [SumG]))"),
    ("Ne", "IF([SumG] <> 0, [SumK] * 2)"),
    (
        "AndOr",
        "IF(AND([SumG] > 10, NOT(ISBLANK([SumK]))) || [Rows] = 1, [Rows], [SumK] * 2)",
    ),
    ("Sw", "SWITCH(MAX(Mixed[G]), 1, 10, 2, 20, 12, [Rows], 99)"),
    // not blank where the aggregations are
    (
        "Bucket",
        "SWITCH(TRUE(), [SumG] > 100, 3, [SumG] > 20, 2, ISBLANK([SumG]), 0, 1)",
    ),
    ("Coal", "COALESCE([SumG], 0)"),
    ("EqEq", "IF([SumG] == 0, 1, 2)"),
    ("SwBlank", "SWITCH(MAX(Mixed[G]), BLANK(), -1, 0, -2, 7)"),
];

#[test]
fn an_export_with_conditions_over_aggregates_writes_the_rows_the_visual_shows() {
    let setup = || {
        let mut s = shop();
        add_scrambled(&mut s, "Mixed", 3_000);
        for (name, dax) in CONDITIONS {
            add_measure(&mut s, "Mixed", name, dax);
        }
        s
    };
    let field = |f: &str| json!({"role": "Values", "field": f});
    let cases: Vec<Shape> = vec![
        (
            json!([
                field("Mixed[T]"),
                field("[Cond]"),
                field("[IfElse]"),
                field("[NoZero]")
            ]),
            None,
            None,
        ),
        (
            json!([
                field("Mixed[T]"),
                field("Mixed[G]"),
                field("[Ne]"),
                field("[AndOr]"),
                field("[Sw]")
            ]),
            Some(("[AndOr]", "desc")),
            None,
        ),
        // a group of a blank G has a blank sum: shown by the values that are not blank there
        (
            json!([
                field("Mixed[T]"),
                field("Mixed[G]"),
                field("[Bucket]"),
                field("[Coal]")
            ]),
            None,
            None,
        ),
        (
            json!([
                field("Mixed[G]"),
                field("Mixed[T]"),
                field("[EqEq]"),
                field("[SwBlank]")
            ]),
            Some(("[EqEq]", "asc")),
            Some("Mixed"),
        ),
        (
            json!([field("Mixed[G]"), field("[Bucket]"), field("[IfElse]")]),
            Some(("[Bucket]", "desc")),
            Some("Mixed"),
        ),
        (
            json!([field("Mixed[G]"), field("[Coal]"), field("[Cond]")]),
            Some(("Mixed[G]", "desc")),
            None,
        ),
    ];
    agrees_with_the_general_evaluator(&setup, cases, "conditions");
}

/// Adds `Gs(G, Price, Money)`: G from 0 to 11 (12 is missing, so some rows find no related row),
/// Price `3 G + 1`, Money a Currency `G / 8`, and the relationship `<fact>[G]` → `Gs[G]`.
fn add_prices(s: &mut Session, fact: &str) {
    let m = "Table.FromColumns({List.Numbers(0, 12), List.Transform(List.Numbers(0, 12), each _ * 3 + 1), \
             List.Transform(List.Numbers(0, 12), each _ / 8)}, {\"G\", \"Price\", \"Money\"})";
    run(
        s,
        "table.add",
        json!({"name": "Gs", "partition": {"source_type": "m", "expression": m}}),
    );
    for (c, t) in [("G", "int64"), ("Price", "int64"), ("Money", "decimal")] {
        run(s, "column.add", json!({"table": "Gs", "name": c, "data_type": t}));
    }
    run(
        s,
        "relationship.add",
        json!({"from": format!("{fact}[G]"), "to": "Gs[G]"}),
    );
}

#[test]
fn an_export_with_related_values_writes_the_rows_the_visual_shows() {
    // `RELATED` in an iterator over the fact: each key's related value looked up once
    let setup = || {
        let mut s = shop();
        add_scrambled(&mut s, "Rel", 3_000);
        add_prices(&mut s, "Rel");
        for (name, dax) in [
            ("RelSum", "SUMX(Rel, Rel[K] * RELATED(Gs[Price]))"),
            ("RelMax", "MAXX(Rel, RELATED(Gs[Price]))"),
            (
                "RelFilt",
                "SUMX(FILTER(Rel, Rel[T] <> \"t2\"), RELATED(Gs[Price]) - Rel[K])",
            ),
            ("RelMoney", "SUMX(Rel, RELATED(Gs[Money]) * 3)"),
            ("RelAvg", "AVERAGEX(Rel, RELATED(Gs[Money]))"),
            ("RelIf", "IF([RelSum] > 100000, [RelSum], 0)"),
        ] {
            add_measure(&mut s, "Rel", name, dax);
        }
        s
    };
    let field = |f: &str| json!({"role": "Values", "field": f});
    let cases: Vec<Shape> = vec![
        (
            json!([
                field("Rel[T]"),
                field("[RelSum]"),
                field("[RelMax]"),
                field("[RelFilt]")
            ]),
            None,
            None,
        ),
        (
            json!([
                field("Rel[T]"),
                field("Rel[G]"),
                field("[RelSum]"),
                field("[RelMoney]"),
                field("[RelAvg]")
            ]),
            Some(("[RelMoney]", "desc")),
            Some("Rel"),
        ),
        (
            json!([field("Gs[Price]"), field("[RelSum]"), field("[RelFilt]")]),
            Some(("[RelSum]", "asc")),
            None,
        ),
        (
            json!([
                field("Rel[G]"),
                field("Rel[T]"),
                field("[RelSum]"),
                field("[RelIf]")
            ]),
            Some(("Rel[G]", "desc")),
            None,
        ),
    ];
    agrees_with_the_general_evaluator(&setup, cases, "related");
}

#[test]
fn an_export_with_conditions_or_related_values_past_the_grouping_caps_writes_its_first_rows() {
    // 60,000 groups: past the general evaluator's 20,000 combinations, which refused the export
    // before, and the row-by-row evaluator's 50,000 groups in tests
    let mut s = shop();
    add_scrambled(&mut s, "Huge", 60_000);
    add_prices(&mut s, "Huge");
    add_measure(&mut s, "Huge", "Big", "IF(SUM(Huge[G]) > 5, SUM(Huge[K]), -1)");
    add_measure(
        &mut s,
        "Huge",
        "Priced",
        "SUMX(Huge, Huge[K] * RELATED(Gs[Price]))",
    );
    let v = add_visual(
        &mut s,
        "tableEx",
        json!([
            {"role": "Values", "field": "Huge[K]"},
            {"role": "Values", "field": "[Big]"},
            {"role": "Values", "field": "[Priced]"},
        ]),
    );
    let out = tmp("huge_conditions.csv");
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
    // [Big] is -1 where G is blank or at most 5, never blank, so every K shows; [Priced] is
    // blank where G has no price (blank or 12)
    let mut want: Vec<(u32, String, String)> = scrambled(60_000)
        .into_iter()
        .map(|(k, _, g)| {
            let big = match g {
                Some(g) if g > 5 => k.to_string(),
                _ => "-1".to_string(),
            };
            let priced = match g {
                Some(g) if g < 12 => (u64::from(k) * u64::from(g * 3 + 1)).to_string(),
                _ => String::new(),
            };
            (k, big, priced)
        })
        .collect();
    want.sort_by_key(|w| w.0);
    let body: Vec<(u32, String, String)> = read_csv(&out)[1..]
        .iter()
        .map(|r| (r[0].parse().unwrap(), r[1].clone(), r[2].clone()))
        .collect();
    assert_eq!(body, want[..30_000], "the first rows differ");
    // sorted by a value: every group's row is made, the first ones kept
    run(
        &mut s,
        "visual.set_sort",
        json!({"page": "Main", "visual": v, "field": "[Big]", "direction": "desc"}),
    );
    let r = run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "out": out.display().to_string()}),
    );
    assert_eq!(
        (r["rows"].as_u64(), r["total_rows"].as_u64()),
        (Some(30_000), Some(60_000)),
        "{r}"
    );
    let bigs: Vec<i64> = read_csv(&out)[1..]
        .iter()
        .map(|r| r[1].parse().unwrap())
        .collect();
    assert!(bigs.windows(2).all(|w| w[0] >= w[1]), "not [Big] descending");
}

#[test]
fn a_value_bicraft_cannot_group_exactly_takes_the_general_evaluators_answer() {
    // `COALESCE(SUM(…), 0)` over a fact, grouped by a dimension's column: the general evaluator
    // shows a category no sale reaches (0); the row-by-row evaluator, whose groups come from the
    // fact's rows, leaves it to the general evaluator instead of dropping that row
    let mut s = shop();
    let cats = r#"#table({"Category"}, {{"Wheels"}, {"Toys"}, {"Empty"}})"#;
    run(
        &mut s,
        "table.add",
        json!({"name": "Cat", "partition": {"source_type": "m", "expression": cats}}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "Cat", "name": "Category", "data_type": "string"}),
    );
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Product[Category]", "to": "Cat[Category]"}),
    );
    add_measure(&mut s, "Sales", "Zeroed", "COALESCE(SUM(Sales[Amount]), 0)");
    let v = add_visual(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Cat[Category]"}, {"role": "Values", "field": "[Zeroed]"}]),
    );
    crate::preview::set_row_by_row_first(true);
    let d = shown(&s, &v);
    crate::preview::set_row_by_row_first(false);
    assert_eq!(d["status"], "ok", "{d}");
    let rows = shown_rows(&d);
    assert!(
        rows.contains(&vec!["Empty".to_string(), "0".to_string()]),
        "the category without sales is missing: {rows:?}"
    );
    // past 20,000 combinations (refused before), a text result, a value over another table and
    // a comparison of texts: the general evaluator's values for the export's first rows, K from 0
    add_scrambled(&mut s, "Huge", 60_000);
    let mut t_of = vec![String::new(); 60_000];
    for (k, t, _) in scrambled(60_000) {
        t_of[k as usize] = t;
    }
    let value_of: [Expected<'_>; 3] = [
        ("Text", "IF(SUM(Huge[K]) > 0, \"a\", \"b\")", &|k| {
            if k > 0 { "a" } else { "b" }.to_string()
        }),
        // Sales does not filter Huge: every K shows the sales' total
        ("Other", "COALESCE(SUM(Sales[Amount]), 0)", &|_| {
            "1162.5".to_string()
        }),
        ("TextMax", "IF(MAX(Huge[T]) = \"t1\", 1, 2)", &|k| {
            if t_of[k] == "t1" { "1" } else { "2" }.to_string()
        }),
    ];
    for (name, dax, value) in value_of {
        let rows = first_rows_of(&mut s, name, dax);
        for (k, row) in rows.iter().enumerate() {
            assert_eq!(row, &vec![k.to_string(), value(k)], "{name}");
        }
    }
}

#[test]
fn an_export_with_values_over_several_tables_writes_the_rows_the_visual_shows() {
    // values over the fact and over its dimension, grouped by the dimension's columns: each
    // table's rows reach the groups through the relationship
    let setup = || {
        let mut s = shop();
        add_measure(&mut s, "Product", "Products", "COUNTROWS(Product)");
        add_measure(&mut s, "Product", "Names", "DISTINCTCOUNT(Product[Product])");
        add_measure(&mut s, "Sales", "PerProduct", "DIVIDE([Total], [Products])");
        s
    };
    let field = |f: &str| json!({"role": "Values", "field": f});
    let cases: Vec<Shape> = vec![
        (
            json!([
                field("Product[Category]"),
                field("[Total]"),
                field("[Products]"),
                field("[PerProduct]")
            ]),
            None,
            None,
        ),
        (
            json!([
                field("Product[Category]"),
                field("Product[Product]"),
                field("[Total]"),
                field("[Names]")
            ]),
            Some(("Product[Product]", "desc")),
            None,
        ),
    ];
    agrees_with_the_general_evaluator(&setup, cases, "several");
}

#[test]
fn an_export_with_values_over_several_tables_past_the_grouping_caps_writes_its_first_rows() {
    // a dimension of 60,000 keys and a fact related to it: past the general evaluator's 20,000
    // combinations and the row-by-row evaluator's 50,000 groups in tests, which refused it
    let mut s = shop();
    add_scrambled(&mut s, "Huge", 60_000);
    add_scrambled(&mut s, "Ks", 60_000);
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Huge[K]", "to": "Ks[K]"}),
    );
    add_measure(&mut s, "Huge", "FactG", "SUM(Huge[G])");
    add_measure(&mut s, "Ks", "DimG", "SUM(Ks[G]) * 2");
    let v = add_visual(
        &mut s,
        "tableEx",
        json!([
            {"role": "Values", "field": "Ks[K]"},
            {"role": "Values", "field": "[FactG]"},
            {"role": "Values", "field": "[DimG]"},
        ]),
    );
    let out = tmp("several_tables.csv");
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
    // both tables hold the same rows: each K's G from the fact, twice it from the dimension; a
    // blank G is a row the visual does not show
    let mut want: Vec<(u32, String, String)> = scrambled(60_000)
        .into_iter()
        .filter_map(|(k, _, g)| g.map(|g| (k, g.to_string(), (2 * g).to_string())))
        .collect();
    want.sort_by_key(|w| w.0);
    let body: Vec<(u32, String, String)> = read_csv(&out)[1..]
        .iter()
        .map(|r| (r[0].parse().unwrap(), r[1].clone(), r[2].clone()))
        .collect();
    assert_eq!(body, want[..30_000], "the first rows differ");
}

/// [`shop`] with a fact `Ev` (2,000 rows: `Date` over 2023-2024, `ShopKey` 0 to 10, `T` one of
/// five texts, `Amount` blank one row in thirteen), a calendar `Cal` (every day of 2023 and 2024)
/// and a dimension `Store` (`ShopKey` 0 to 9, so key 10 is its blank row; `Region` R0 to R2),
/// related to `Ev`, and measures only the general evaluator computes: time intelligence, a
/// `CALCULATE` filter on a column the visuals group by, `IF` inside an iterator, a text result.
fn calendar_shop() -> Session {
    let mut s = shop();
    let ev = "let n = List.Numbers(0, 2000) in Table.FromColumns({\
              List.Transform(n, each Date.AddDays(#date(2023, 1, 1), Number.Mod(_ * 37, 700))), \
              List.Transform(n, each Number.Mod(_ * 7, 11)), \
              List.Transform(n, each \"t\" & Text.From(Number.Mod(_, 5))), \
              List.Transform(n, each if Number.Mod(_, 13) = 0 then null else Number.Mod(_ * 17, 97))}, \
              {\"Date\", \"ShopKey\", \"T\", \"Amount\"})";
    let cal = "Table.FromColumns({List.Transform(List.Numbers(0, 731), each \
               Date.AddDays(#date(2023, 1, 1), _))}, {\"Date\"})";
    let store = "let k = List.Numbers(0, 10) in Table.FromColumns({k, \
                 List.Transform(k, each \"R\" & Text.From(Number.Mod(_, 3)))}, {\"ShopKey\", \"Region\"})";
    for (name, m) in [("Ev", ev), ("Cal", cal), ("Store", store)] {
        run(
            &mut s,
            "table.add",
            json!({"name": name, "partition": {"source_type": "m", "expression": m}}),
        );
    }
    for (t, c, ty) in [
        ("Ev", "Date", "dateTime"),
        ("Ev", "ShopKey", "int64"),
        ("Ev", "T", "string"),
        ("Ev", "Amount", "int64"),
        ("Cal", "Date", "dateTime"),
        ("Store", "ShopKey", "int64"),
        ("Store", "Region", "string"),
    ] {
        run(
            &mut s,
            "column.add",
            json!({"table": t, "name": c, "data_type": ty}),
        );
    }
    for (from, to) in [("Ev[Date]", "Cal[Date]"), ("Ev[ShopKey]", "Store[ShopKey]")] {
        run(&mut s, "relationship.add", json!({"from": from, "to": to}));
    }
    for (name, dax) in [
        ("Amt", "SUM(Ev[Amount])"),
        ("YTD", "TOTALYTD([Amt], Cal[Date])"),
        ("PY", "CALCULATE([Amt], SAMEPERIODLASTYEAR(Cal[Date]))"),
        ("OfT1", "CALCULATE([Amt], Ev[T] = \"t1\")"),
        ("Over50", "SUMX(Ev, IF(Ev[Amount] > 50, Ev[Amount], 0))"),
        ("Size", "IF([Amt] > 500, \"big\", \"small\")"),
    ] {
        add_measure(&mut s, "Ev", name, dax);
    }
    s
}

#[test]
fn an_export_the_general_evaluator_computes_writes_the_rows_the_visual_shows() {
    // the combinations cap lowered to 1: every visual below is past it, and the row-by-row
    // evaluator computes none of its measures, so the export reads the general evaluator's
    // values for its first rows; they are the rows the visual shows (its full evaluation)
    let mut s = calendar_shop();
    let field = |f: &str| json!({"role": "Values", "field": f});
    let slicer = add_visual(&mut s, "slicer", json!([field("Store[Region]")]));
    let cases: Vec<PastCap> = vec![
        // every day of the calendar: YTD carries over the days without sales; PY blank in 2023
        (
            json!([field("Cal[Date]"), field("[YTD]"), field("[PY]")]),
            None,
            None,
            false,
            false,
        ),
        // PY only: the 2023 rows are all blank and dropped
        (
            json!([field("Cal[Date]"), field("[PY]")]),
            None,
            Some(("Ev[T]", "t3")),
            false,
            false,
        ),
        // the filter on T replaces each group's T; ties on ShopKey broken by T
        (
            json!([
                field("Ev[T]"),
                field("Ev[ShopKey]"),
                field("[OfT1]"),
                field("[Over50]")
            ]),
            Some(("Ev[ShopKey]", "desc")),
            None,
            true,
            false,
        ),
        // a text measure, the dimension's blank row (key 10)
        (
            json!([
                field("Store[Region]"),
                field("Store[ShopKey]"),
                field("[Size]"),
                field("[Amt]")
            ]),
            None,
            None,
            false,
            false,
        ),
        // a slicer on the dimension, sorted by date, latest first
        (
            json!([field("Cal[Date]"), field("[Amt]"), field("[YTD]")]),
            Some(("Cal[Date]", "desc")),
            None,
            false,
            true,
        ),
    ];
    exports_like_the_visual(&mut s, Some(&slicer), cases, "general");
}

/// A visual's case past the general evaluator's cap: its fields, its saved sort (field,
/// direction), a visual filter (field, value not in), totals off, the slicer on R0 and R1.
type PastCap = (
    Value,
    Option<(&'static str, &'static str)>,
    Option<(&'static str, &'static str)>,
    bool,
    bool,
);

/// Each case's visual (in `s`, whose `slicer` filters it when the case says so) shows more than
/// five rows, and its export with the combinations cap lowered to 1 (every visual is past it;
/// the row-by-row evaluator computes none of them) writes as many, the ones the viewer shows (its
/// first 1,000) first, in the visual's order.
fn exports_like_the_visual(s: &mut Session, slicer: Option<&str>, cases: Vec<PastCap>, name: &str) {
    for (i, (fields, sort, filter, totals_off, sliced)) in cases.into_iter().enumerate() {
        let v = add_visual(s, "tableEx", fields.clone());
        if let Some((f, dir)) = sort {
            run(
                s,
                "visual.set_sort",
                json!({"page": "Main", "visual": v, "field": f, "direction": dir}),
            );
        }
        if let Some((f, out)) = filter {
            run(
                s,
                "visual.filter",
                json!({"page": "Main", "visual": v, "field": f, "not_in": [out]}),
            );
        }
        if totals_off {
            run(
                s,
                "visual.format",
                json!({"page": "Main", "visual": v, "objects": [{"object": "total", "property": "totals", "value": false}]}),
            );
        }
        if let Some(slicer) = slicer {
            let values: Value = if sliced { json!(["R0", "R1"]) } else { json!([]) };
            run(
                s,
                "view.interact",
                json!({"action": "slicer_set", "page": "Main", "visual": slicer, "values": values}),
            );
        }
        // the viewer shows its first 1,000 rows and counts them all
        let d = shown(s, &v);
        assert_eq!(d["status"], "ok", "{name} case {i}: {d}");
        let want = shown_rows(&d);
        assert!(want.len() > 5, "case {i}: {d}");
        let total = d["total_rows"].as_u64();
        assert!(total.is_some(), "case {i}: {d}");
        let out = tmp(&format!("{name}{i}.csv"));
        // cold, as an export of its own: nothing the viewer kept answers for it
        run(s, "dax.clear_cache", json!({}));
        crate::preview::set_export_caps(Some(1), None);
        let r = s.execute(
            "visual.export_data",
            &json!({"visual": v, "out": out.display().to_string()}),
        );
        crate::preview::set_export_caps(None, None);
        let r = r.unwrap_or_else(|e| panic!("case {i}: {e}"));
        assert_eq!(
            (r["total_rows"].as_u64(), r["truncated"].as_bool()),
            (total, Some(false)),
            "case {i}: {r}"
        );
        let got = read_csv(&out)[1..].to_vec();
        assert_eq!(got.len() as u64, total.unwrap_or(0), "case {i}");
        assert_eq!(got[..want.len()], want[..], "case {i} {fields}");
    }
}

#[test]
fn an_export_over_several_tables_the_general_evaluator_computes_writes_the_rows_the_visual_shows() {
    // grouping columns of the fact and of its dimensions: the candidates are each table's
    // combinations crossed, in the visual's order (the dimension's blank row, the days without
    // sales YTD carries over, a filter on the fact, a slicer on the dimension)
    let mut s = calendar_shop();
    let field = |f: &str| json!({"role": "Values", "field": f});
    let slicer = add_visual(&mut s, "slicer", json!([field("Store[Region]")]));
    let cases: Vec<PastCap> = vec![
        // a date of the calendar and a region (and the blank region of key 10)
        (
            json!([field("Cal[Date]"), field("Store[Region]"), field("[YTD]")]),
            None,
            None,
            false,
            false,
        ),
        // the fact's key (descending) and T, then the region: the fact's columns come together
        (
            json!([
                field("Ev[T]"),
                field("Ev[ShopKey]"),
                field("Store[Region]"),
                field("[OfT1]"),
                field("[Size]")
            ]),
            Some(("Ev[ShopKey]", "desc")),
            Some(("Ev[T]", "t3")),
            false,
            false,
        ),
        // T first though the region is the first field
        (
            json!([field("Store[Region]"), field("Ev[T]"), field("[OfT1]")]),
            Some(("Ev[T]", "desc")),
            None,
            false,
            false,
        ),
        // three tables, sliced, latest date first
        (
            json!([
                field("Store[Region]"),
                field("Cal[Date]"),
                field("Ev[T]"),
                field("[PY]")
            ]),
            Some(("Cal[Date]", "desc")),
            None,
            true,
            true,
        ),
    ];
    exports_like_the_visual(&mut s, Some(&slicer), cases, "crossed");
}

#[test]
fn an_export_sorted_by_a_value_the_general_evaluator_computes_writes_the_rows_the_visual_shows() {
    // sorted by [Amt], which the row-by-row evaluator computes, beside measures it does not:
    // the groups with an amount in its order, then (descending) or first (ascending) the groups
    // whose amount is blank but whose size shows ("small"), in the order of the grouping columns
    let mut s = calendar_shop();
    let field = |f: &str| json!({"role": "Values", "field": f});
    let slicer = add_visual(&mut s, "slicer", json!([field("Store[Region]")]));
    let cases: Vec<PastCap> = vec![
        (
            json!([
                field("Ev[ShopKey]"),
                field("Ev[T]"),
                field("[Amt]"),
                field("[OfT1]")
            ]),
            Some(("[Amt]", "desc")),
            None,
            false,
            false,
        ),
        (
            json!([field("Ev[Date]"), field("[Size]"), field("[Amt]")]),
            Some(("[Amt]", "asc")),
            None,
            false,
            false,
        ),
        (
            json!([field("Ev[Date]"), field("[Amt]"), field("[Size]")]),
            Some(("[Amt]", "desc")),
            Some(("Ev[T]", "t3")),
            false,
            false,
        ),
        // most dates have no sale of t1: their blank [OfT1] sorts last, then first
        (
            json!([field("Ev[Date]"), field("[OfT1]"), field("[Size]")]),
            Some(("[OfT1]", "desc")),
            None,
            false,
            false,
        ),
        (
            json!([field("Ev[Date]"), field("[Size]"), field("[OfT1]")]),
            Some(("[OfT1]", "asc")),
            None,
            false,
            false,
        ),
        // over two tables: every region and T (the region of no sale too) shows its size
        (
            json!([
                field("Store[Region]"),
                field("Ev[T]"),
                field("[Amt]"),
                field("[Size]")
            ]),
            Some(("[Amt]", "desc")),
            None,
            false,
            true,
        ),
        (
            json!([
                field("Ev[T]"),
                field("Store[Region]"),
                field("[Size]"),
                field("[Amt]")
            ]),
            Some(("[Amt]", "asc")),
            None,
            false,
            false,
        ),
    ];
    exports_like_the_visual(&mut s, Some(&slicer), cases, "by_value");
}

#[test]
fn an_export_whose_order_interleaves_tables_writes_the_rows_the_visual_shows() {
    // a table's column, another table's, then the first table's again: each table's later
    // columns are walked within the values its earlier ones picked
    let mut s = calendar_shop();
    let field = |f: &str| json!({"role": "Values", "field": f});
    let slicer = add_visual(&mut s, "slicer", json!([field("Store[Region]")]));
    let cases: Vec<PastCap> = vec![
        (
            json!([
                field("Ev[T]"),
                field("Store[Region]"),
                field("Ev[ShopKey]"),
                field("[Size]"),
                field("[Amt]")
            ]),
            None,
            None,
            false,
            false,
        ),
        // the dimension's blank row (key 10) on both of its columns
        (
            json!([
                field("Store[Region]"),
                field("Ev[T]"),
                field("Store[ShopKey]"),
                field("[Size]"),
                field("[PY]")
            ]),
            None,
            None,
            false,
            false,
        ),
        // a saved sort, largest key first, then the region and T; a filter, the slicer, totals off
        (
            json!([
                field("Ev[ShopKey]"),
                field("Store[Region]"),
                field("Ev[T]"),
                field("[OfT1]"),
                field("[Size]")
            ]),
            Some(("Ev[ShopKey]", "desc")),
            Some(("Ev[T]", "t3")),
            true,
            true,
        ),
    ];
    exports_like_the_visual(&mut s, Some(&slicer), cases, "interleaved");
}

/// [`calendar_shop`] with `Tie(Label, Rank, G, Amount)`: `Label` sorted by `Rank`, which
/// repeats (labels of one rank tie), related to `Kind(G, Name)` on `G`.
fn tied_shop() -> Session {
    let mut s = calendar_shop();
    let tie = "let n = List.Numbers(0, 400) in Table.FromColumns({\
               List.Transform(n, each \"L\" & Text.From(Number.Mod(_ * 7, 23))), \
               List.Transform(n, each Number.Mod(Number.Mod(_ * 7, 23), 5)), \
               List.Transform(n, each Number.Mod(_ * 3, 4)), \
               List.Transform(n, each if Number.Mod(_, 9) = 0 then null else Number.Mod(_ * 11, 61))}, \
               {\"Label\", \"Rank\", \"G\", \"Amount\"})";
    let kind = "Table.FromColumns({{0, 1, 2}, {\"g0\", \"g1\", \"g2\"}}, {\"G\", \"Name\"})";
    for (name, m) in [("Tie", tie), ("Kind", kind)] {
        run(
            &mut s,
            "table.add",
            json!({"name": name, "partition": {"source_type": "m", "expression": m}}),
        );
    }
    for (t, c, ty) in [
        ("Tie", "Rank", "int64"),
        ("Tie", "G", "int64"),
        ("Tie", "Amount", "int64"),
        ("Kind", "G", "int64"),
        ("Kind", "Name", "string"),
    ] {
        run(
            &mut s,
            "column.add",
            json!({"table": t, "name": c, "data_type": ty}),
        );
    }
    run(
        &mut s,
        "column.add",
        json!({"table": "Tie", "name": "Label", "data_type": "string", "sort_by_column": "Rank"}),
    );
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Tie[G]", "to": "Kind[G]"}),
    );
    for (name, dax) in [
        ("TieAmt", "SUM(Tie[Amount])"),
        ("TieG1", "CALCULATE([TieAmt], Tie[G] = 1)"),
        ("TieSize", "IF([TieAmt] > 400, \"big\", \"small\")"),
    ] {
        add_measure(&mut s, "Tie", name, dax);
    }
    s
}

#[test]
fn an_export_whose_order_ties_values_writes_the_rows_the_visual_shows() {
    // labels of one rank sort as equal: the rows they leave tied keep the visual's order (the
    // order of their first row, then the other columns, then across tables)
    let mut s = tied_shop();
    let field = |f: &str| json!({"role": "Values", "field": f});
    let cases: Vec<PastCap> = vec![
        (
            json!([field("Tie[Label]"), field("[TieSize]")]),
            None,
            None,
            false,
            false,
        ),
        (
            json!([
                field("Tie[Label]"),
                field("Tie[G]"),
                field("[TieG1]"),
                field("[TieSize]")
            ]),
            Some(("Tie[Label]", "desc")),
            None,
            false,
            false,
        ),
        // ties on the label only, the next column decides
        (
            json!([field("Tie[G]"), field("Tie[Label]"), field("[TieSize]")]),
            Some(("Tie[Label]", "asc")),
            None,
            false,
            false,
        ),
        // tied labels crossed with a dimension's names
        (
            json!([
                field("Kind[Name]"),
                field("Tie[Label]"),
                field("[TieG1]"),
                field("[TieSize]")
            ]),
            Some(("Tie[Label]", "asc")),
            None,
            false,
            false,
        ),
    ];
    exports_like_the_visual(&mut s, None, cases, "tied");
}

#[test]
fn an_export_reading_other_columns_values_in_its_groups_writes_the_rows_the_visual_shows() {
    // a measure over the distinct values of a column the visual does not group by, in a table
    // large enough for the storage engine (70,000 rows): read for every group from one scan
    // grouped by the group's column, or (the grouping column itself, crossed with a related
    // table's names) from the values the other filters leave; a name no row reaches is dropped
    let mut s = shop();
    add_scrambled(&mut s, "Wide", 70_000);
    let side = "let g = List.Combine({List.Numbers(0, 13), {99}}) in \
                Table.FromColumns({g, List.Transform(g, each \"s\" & Text.From(_))}, {\"G\", \"Name\"})";
    run(
        &mut s,
        "table.add",
        json!({"name": "Side", "partition": {"source_type": "m", "expression": side}}),
    );
    for (c, ty) in [("G", "int64"), ("Name", "string")] {
        run(
            &mut s,
            "column.add",
            json!({"table": "Side", "name": c, "data_type": ty}),
        );
    }
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Wide[G]", "to": "Side[G]"}),
    );
    add_measure(&mut s, "Wide", "SumK", "SUM(Wide[K])");
    add_measure(
        &mut s,
        "Wide",
        "Ts",
        "CONCATENATEX(VALUES(Wide[T]), Wide[T], \",\", Wide[T], ASC)",
    );
    add_measure(&mut s, "Wide", "Ks", "COUNTROWS(VALUES(Wide[K]))");
    let field = |f: &str| json!({"role": "Values", "field": f});
    let cases: Vec<PastCap> = vec![
        (
            json!([field("Wide[G]"), field("[Ts]"), field("[Ks]")]),
            None,
            None,
            false,
            false,
        ),
        (
            json!([field("Wide[T]"), field("Side[Name]"), field("[Ts]")]),
            None,
            None,
            false,
            false,
        ),
        (
            json!([field("Wide[G]"), field("[SumK]"), field("[Ts]")]),
            Some(("[SumK]", "desc")),
            None,
            false,
            false,
        ),
    ];
    exports_like_the_visual(&mut s, None, cases, "by_group");
}

/// The shop with Sale(Date, Cust, T, Amount): 70,000 rows of `customers` customers over two
/// years, a null amount every eleventh row; measures Amt, SaleYTD (`TOTALYTD` of Sale[Date])
/// and OfC7 (`CALCULATE` on customer c7).
fn ytd_shop(customers: u32) -> Session {
    let mut s = shop();
    let m = format!(
        "let n = List.Numbers(0, 70000) in Table.FromColumns({{\
         List.Transform(n, each Date.AddDays(#date(2023, 1, 1), Number.Mod(_ * 37, 700))), \
         List.Transform(n, each \"c\" & Text.From(Number.Mod(_ * 7919, {customers}))), \
         List.Transform(n, each \"t\" & Text.From(Number.Mod(_, 3))), \
         List.Transform(n, each if Number.Mod(_, 11) = 0 then null else Number.Mod(_ * 13, 101))}}, \
         {{\"Date\", \"Cust\", \"T\", \"Amount\"}})"
    );
    run(
        &mut s,
        "table.add",
        json!({"name": "Sale", "partition": {"source_type": "m", "expression": m}}),
    );
    for (c, ty) in [
        ("Date", "dateTime"),
        ("Cust", "string"),
        ("T", "string"),
        ("Amount", "int64"),
    ] {
        run(
            &mut s,
            "column.add",
            json!({"table": "Sale", "name": c, "data_type": ty}),
        );
    }
    for (name, dax) in [
        ("Amt", "SUM(Sale[Amount])"),
        ("SaleYTD", "TOTALYTD([Amt], Sale[Date])"),
        ("OfC7", "CALCULATE([Amt], Sale[Cust] = \"c7\")"),
    ] {
        add_measure(&mut s, "Sale", name, dax);
    }
    s
}

#[test]
fn an_export_sorted_by_a_value_beside_time_intelligence_writes_the_rows_the_visual_shows() {
    // the bench's shape on a fact large enough for the storage engine (70,000 rows, 1,001
    // customers): each customer's year to date beside its total, sorted by the total; the
    // groups sorted are known before they are evaluated, so their grouped scans and their dates
    // are read by the customers asked for only (a measure reads one customer on every row; a
    // filter on another column leaves out some of each customer's rows); a session per case,
    // so that the viewer evaluates each visual cold within its work cap, also on a loaded machine
    let field = |f: &str| json!({"role": "Values", "field": f});
    let cases: Vec<PastCap> = vec![
        (
            json!([
                field("Sale[Cust]"),
                field("[Amt]"),
                field("[SaleYTD]"),
                field("[OfC7]")
            ]),
            Some(("[Amt]", "desc")),
            None,
            false,
            false,
        ),
        (
            json!([field("Sale[Cust]"), field("[Amt]"), field("[SaleYTD]")]),
            Some(("[Amt]", "asc")),
            None,
            false,
            false,
        ),
        (
            json!([
                field("Sale[Cust]"),
                field("Sale[T]"),
                field("[Amt]"),
                field("[SaleYTD]")
            ]),
            Some(("[Amt]", "desc")),
            Some(("Sale[T]", "t2")),
            false,
            false,
        ),
    ];
    for (i, case) in cases.into_iter().enumerate() {
        exports_like_the_visual(
            &mut ytd_shop(1001),
            None,
            vec![case],
            &format!("by_value_ytd{i}_"),
        );
    }
}

#[test]
fn an_export_sorted_by_a_value_past_the_grouping_caps_writes_its_first_rows() {
    let _evaluator = crate::preview::by_evaluator();
    let _deadline = SlowMachine::lift_deadline();
    // the general evaluator takes over 1 ms a group: 3,000 rows are written (more than one block
    // of groups, and than the first rows held), not the 30,000 of a CSV file (the other exports
    // past the caps write those); `BICRAFT_EXPORT_ROWS` sets another number (30,000 in the
    // nightly run, `xtask/src/heavy.rs`)
    let limit = bicraft_env::var("BICRAFT_EXPORT_ROWS")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .map_or(3_000, |n| n.clamp(1, 30_000));
    super::CSV_LIMIT.with(|c| c.set(Some(limit as usize)));
    // 60,000 groups sorted by their sum of K, beside a measure only the general evaluator
    // computes (its filter replaces the group's K): refused before; descending, the largest K
    // first; ascending, every K has a sum, so the rows are counted. Both measures computed over
    // every cell at once (`preview_eval_cells.rs`), the whole result is held and counted
    let mut s = shop();
    add_scrambled(&mut s, "Huge", 60_000);
    add_measure(&mut s, "Huge", "SumK", "SUM(Huge[K])");
    add_measure(&mut s, "Huge", "OfK1", "CALCULATE(SUM(Huge[K]), Huge[K] = 1)");
    let v = add_visual(
        &mut s,
        "tableEx",
        json!([
            {"role": "Values", "field": "Huge[K]"},
            {"role": "Values", "field": "[SumK]"},
            {"role": "Values", "field": "[OfK1]"},
        ]),
    );
    for (dir, cells, total) in [
        ("desc", false, None),
        ("asc", false, Some(60_000)),
        ("desc", true, Some(60_000)),
    ] {
        crate::preview::set_cells_off(!cells);
        run(
            &mut s,
            "visual.set_sort",
            json!({"page": "Main", "visual": v, "field": "[SumK]", "direction": dir}),
        );
        let out = tmp(&format!("huge_by_value_{dir}.csv"));
        let r = s
            .execute(
                "visual.export_data",
                &json!({"visual": v, "out": out.display().to_string()}),
            )
            .unwrap_or_else(|e| panic!("{dir}: {e}"));
        assert_eq!(
            (
                r["rows"].as_u64(),
                r["truncated"].as_bool(),
                r["total_rows"].as_u64()
            ),
            (Some(u64::from(limit)), Some(true), total),
            "{dir}: {r}"
        );
        let ks: Vec<u32> = (0..limit)
            .map(|i| if dir == "desc" { 59_999 - i } else { i })
            .collect();
        let want: Vec<Vec<String>> = ks
            .iter()
            .map(|k| vec![k.to_string(), k.to_string(), "1".to_string()])
            .collect();
        assert!(read_csv(&out)[1..] == want[..], "{dir}: the first rows differ");
    }
    crate::preview::set_cells_off(false);
    super::CSV_LIMIT.with(|c| c.set(None));
}

/// The blank member of a dimension some sales have no row of, among the groups an export asks for: the
/// values a table lists in its cells hold the blank row too, though the scan they are read from numbers
/// the groups asked for.
#[test]
fn an_export_lists_the_blank_row_in_the_cells_of_its_blank_group() {
    let mut s = shop();
    let table = |s: &mut Session, name: &str, m: &str, columns: &[(&str, &str)]| {
        run(
            s,
            "table.add",
            json!({"name": name, "partition": {"source_type": "m", "expression": m}}),
        );
        for (c, ty) in columns {
            run(
                s,
                "column.add",
                json!({"table": name, "name": c, "data_type": ty}),
            );
        }
    };
    // 300 cities of clients, the last ones without a city, enough for the scans of the storage engine, and
    // sales of 40 unknown clients
    table(
        &mut s,
        "Client",
        "let n = List.Numbers(0, 70000) in Table.FromColumns({n, \
         List.Transform(n, each if _ >= 69990 then null else \"v\" & Text.From(Number.Mod(_, 300))), \
         List.Transform(n, each \"n\" & Text.From(_))}, {\"Id\", \"City\", \"Name\"})",
        &[("Id", "int64"), ("City", "string"), ("Name", "string")],
    );
    table(
        &mut s,
        "Buy",
        "let n = List.Numbers(0, 70000) in Table.FromColumns({\
         List.Transform(n, each Number.Mod(_ * 7919, 70040)), \
         List.Transform(n, each Number.Mod(_, 7)), \
         List.Transform(n, each Number.Mod(_ * 13, 101))}, {\"Id\", \"T\", \"Amount\"})",
        &[("Id", "int64"), ("T", "int64"), ("Amount", "int64")],
    );
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Buy[Id]", "to": "Client[Id]", "cross_filter": "both"}),
    );
    add_measure(&mut s, "Buy", "Bought", "SUM(Buy[Amount])");
    add_measure(
        &mut s,
        "Buy",
        "Names",
        "SUMX(VALUES(Buy[T]), CALCULATE(SUMX(VALUES(Client[Name]), 1)))",
    );
    let v = add_visual(
        &mut s,
        "tableEx",
        json!([
            {"role": "Values", "field": "Client[City]"},
            {"role": "Values", "field": "[Bought]"},
            {"role": "Values", "field": "[Names]"},
        ]),
    );
    for dir in ["desc", "asc"] {
        run(
            &mut s,
            "visual.set_sort",
            json!({"page": "Main", "visual": v, "field": "[Bought]", "direction": dir}),
        );
        let [at_once, one_by_one] = [false, true].map(|off| {
            let out = tmp(&format!("blank_group_{dir}_{off}.csv"));
            run(&mut s, "dax.clear_cache", json!({}));
            crate::preview::set_export_caps(Some(1), None);
            crate::preview::set_cells_off(off);
            let r = s.execute(
                "visual.export_data",
                &json!({"visual": v, "out": out.display().to_string()}),
            );
            crate::preview::set_cells_off(false);
            crate::preview::set_export_caps(None, None);
            r.unwrap_or_else(|e| panic!("{dir}: {e}"));
            read_csv(&out)
        });
        let blank = |rows: &[Vec<String>]| rows.iter().find(|r| r[0].is_empty()).cloned();
        assert!(blank(&one_by_one).is_some());
        assert_eq!(blank(&at_once), blank(&one_by_one), "{dir}");
        assert_eq!(at_once, one_by_one, "{dir}");
    }
}

#[test]
fn an_ascending_export_past_the_grouping_caps_finds_its_blank_values_among_every_group() {
    let _deadline = SlowMachine::lift_deadline();
    // 60,000 groups sorted ascending by their sum of G, blank for the 1,200 K whose G is null,
    // beside a measure only the general evaluator computes: the blank ones come first, in K's
    // order, found without evaluating the 58,800 groups that have a sum; every group is a row,
    // so the rows are counted
    let mut s = shop();
    add_scrambled(&mut s, "Huge", 60_000);
    add_measure(&mut s, "Huge", "SumG", "SUM(Huge[G])");
    add_measure(&mut s, "Huge", "OfK1", "CALCULATE(SUM(Huge[K]), Huge[K] = 1)");
    let v = add_visual(
        &mut s,
        "tableEx",
        json!([
            {"role": "Values", "field": "Huge[K]"},
            {"role": "Values", "field": "[SumG]"},
            {"role": "Values", "field": "[OfK1]"},
        ]),
    );
    run(
        &mut s,
        "visual.set_sort",
        json!({"page": "Main", "visual": v, "field": "[SumG]", "direction": "asc"}),
    );
    let out = tmp("huge_blank_first.csv");
    let r = s
        .execute(
            "visual.export_data",
            &json!({"visual": v, "out": out.display().to_string()}),
        )
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        (
            r["rows"].as_u64(),
            r["truncated"].as_bool(),
            r["total_rows"].as_u64()
        ),
        (Some(30_000), Some(true), Some(60_000)),
        "{r}"
    );
    // blank sums first by K, then the sums ascending, ties by K
    let mut want: Vec<(Option<u32>, u32)> = scrambled(60_000).into_iter().map(|(k, _, g)| (g, k)).collect();
    want.sort();
    let want: Vec<Vec<String>> = want
        .iter()
        .take(30_000)
        .map(|(g, k)| {
            vec![
                k.to_string(),
                g.map_or(String::new(), |g| g.to_string()),
                "1".into(),
            ]
        })
        .collect();
    assert!(read_csv(&out)[1..] == want[..], "the first rows differ");
}

/// The same by the plan by blocks, which makes every group at once: the first rows both ways, and all of them counted.
#[test]
fn an_export_sorted_by_a_value_writes_its_first_rows_by_blocks() {
    super::CSV_LIMIT.with(|c| c.set(Some(200)));
    let mut s = shop();
    add_scrambled(&mut s, "Huge", 60_000);
    add_measure(&mut s, "Huge", "SumK", "SUM(Huge[K])");
    add_measure(&mut s, "Huge", "OfK1", "CALCULATE(SUM(Huge[K]), Huge[K] = 1)");
    let fields = ["Huge[K]", "[SumK]", "[OfK1]"].map(|f| json!({"role": "Values", "field": f}));
    let v = add_visual(&mut s, "tableEx", json!(fields));
    for (dir, first) in [("desc", 59_999i64), ("asc", 0)] {
        let sort = json!({"page": "Main", "visual": v, "field": "[SumK]", "direction": dir});
        run(&mut s, "visual.set_sort", sort);
        let out = tmp(&format!("huge_by_blocks_{dir}.csv"));
        let p = json!({"visual": v, "out": out.display().to_string()});
        crate::preview::by_blocks(|| {
            let r = run(&mut s, "visual.export_data", p);
            assert_eq!(
                (&r["rows"], &r["total_rows"]),
                (&json!(200), &json!(60_000)),
                "{dir}: {r}"
            );
        });
        let way = if first == 0 { 1 } else { -1 };
        for (i, row) in (0i64..).zip(&read_csv(&out)[1..]) {
            let k = (first + way * i).to_string();
            assert_eq!(row, &[k.clone(), k, "1".into()], "{dir}: row {i}");
        }
    }
    super::CSV_LIMIT.with(|c| c.set(None));
}

#[test]
fn an_export_stops_evaluating_its_groups_at_its_time_budget() {
    let _evaluator = crate::preview::by_evaluator();
    // a budget of no time: the first row is made, then the export stops and says so, instead of
    // evaluating every group
    let mut s = shop();
    add_scrambled(&mut s, "Huge", 60_000);
    add_measure(&mut s, "Huge", "OfK1", "CALCULATE(SUM(Huge[K]), Huge[K] = 1)");
    let v = add_visual(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Huge[K]"}, {"role": "Values", "field": "[OfK1]"}]),
    );
    let out = tmp("stopped.csv");
    // group by group: computed over every cell at once, the measure needs no such budget
    crate::preview::set_cells_off(true);
    crate::preview::set_export_caps(None, Some(std::time::Duration::ZERO));
    let r = s.execute(
        "visual.export_data",
        &json!({"visual": v, "out": out.display().to_string()}),
    );
    crate::preview::set_export_caps(None, None);
    crate::preview::set_cells_off(false);
    let r = r.unwrap_or_else(|e| panic!("{e}"));
    let rows = r["rows"].as_u64().unwrap();
    assert!((1..30_000).contains(&rows), "{r}");
    assert_eq!(r["truncated"].as_bool(), Some(true), "{r}");
    assert!(r["total_rows"].is_null(), "{r}");
    assert!(
        r["warnings"][0].as_str().unwrap().contains("took more than 0 s"),
        "{r}"
    );
    // the rows written are the first ones: K from 0, each K's value 1
    let csv = read_csv(&out);
    assert_eq!(csv.len() as u64, rows + 1);
    for (k, row) in csv[1..].iter().enumerate() {
        assert_eq!(row, &vec![k.to_string(), "1".to_string()]);
    }
}

#[test]
fn a_visual_filtered_beside_time_intelligence_counts_the_rows_dax_gives() {
    // G160: a table of 3,001 customers and a year to date of the fact's own date, under a visual
    // filter on the customer column: SUMMARIZECOLUMNS keeps the customers the filter keeps whose
    // measures are not all blank (3,000 when it leaves out c7). The filter and each group's code
    // are two filters on one column; the storage engine keeps them as one grouping key, so every
    // customer's year to date reads one grouped scan and the visual is evaluated within the
    // preview's work cap instead of being shown unfiltered. The viewer, the export and
    // `dax.evaluate` give the same rows, with and without the filter, with a plain sum, another
    // time-intelligence function, in a matrix and with a filter keeping one customer.
    let field = |role: &str, f: &str| json!({"role": role, "field": f});
    // (visual type, values, filter: (keeps the value, customer))
    type Case<'a> = (&'a str, Vec<&'a str>, Option<(bool, &'a str)>);
    let cases: Vec<Case> = vec![
        ("tableEx", vec!["SaleYTD"], Some((false, "c7"))),
        ("tableEx", vec!["SaleYTD"], None),
        ("tableEx", vec!["Amt"], Some((false, "c7"))),
        ("tableEx", vec!["Amt", "SaleYTD"], Some((false, "c7"))),
        ("tableEx", vec!["SaleQTD"], Some((false, "c7"))),
        ("pivotTable", vec!["SaleYTD"], Some((false, "c7"))),
        ("tableEx", vec!["SaleYTD", "SaleQTD"], Some((true, "c7"))),
    ];
    let mut s = ytd_shop(3001);
    add_measure(&mut s, "Sale", "SaleQTD", "TOTALQTD([Amt], Sale[Date])");
    for (i, (visual_type, values, filter)) in cases.into_iter().enumerate() {
        // the viewer evaluates each visual cold: alone on its page, nothing kept but the data
        run(&mut s, "dax.clear_cache", json!({}));
        let group_role = if visual_type == "pivotTable" {
            "Rows"
        } else {
            "Values"
        };
        let mut fields = vec![field(group_role, "Sale[Cust]")];
        fields.extend(values.iter().map(|v| field("Values", &format!("[{v}]"))));
        let v = add_visual(&mut s, visual_type, Value::Array(fields));
        if let Some((keeps, cust)) = filter {
            let op = if keeps { "in" } else { "not_in" };
            run(
                &mut s,
                "visual.filter",
                json!({"page": "Main", "visual": v, "field": "Sale[Cust]", op: [cust]}),
            );
        }
        let d = shown(&s, &v);
        assert_eq!(d["status"], "ok", "case {i}: {d}");
        // every filter applied: no unfiltered data shown instead
        assert!(
            d.get("filters_ignored").is_none(),
            "case {i}: {}",
            d["filters_ignored_reason"]
        );
        let kept = match filter {
            Some((keeps, cust)) => {
                let op = if keeps { "=" } else { "<>" };
                format!("FILTER(ALL(Sale[Cust]), Sale[Cust] {op} \"{cust}\"), ")
            }
            None => String::new(),
        };
        let items: Vec<String> = values
            .iter()
            .enumerate()
            .map(|(k, name)| format!("\"v{k}\", [{name}]"))
            .collect();
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS(Sale[Cust], {kept}{})",
            items.join(", ")
        );
        let mut dax = dax_cells(&run(&mut s, "dax.evaluate", json!({"query": q})));
        dax.sort();
        assert!(!dax.is_empty(), "case {i}: {q}");
        // the viewer counts dax's rows and shows some of them
        assert_eq!(
            d["total_rows"].as_u64(),
            Some(dax.len() as u64),
            "case {i}: the viewer, {q}"
        );
        for row in shown_rows(&d) {
            assert!(
                dax.binary_search(&row).is_ok(),
                "case {i}: the viewer's {row:?}, {q}"
            );
        }
        // the export writes dax's rows
        let out = tmp(&format!("g160_{i}.csv"));
        let r = run(
            &mut s,
            "visual.export_data",
            json!({"visual": v, "out": out.display().to_string()}),
        );
        assert_eq!(r["total_rows"].as_u64(), Some(dax.len() as u64), "case {i}: {r}");
        let mut rows = read_csv(&out)[1..].to_vec();
        rows.sort();
        assert!(rows == dax, "case {i}: the export's rows, {q}");
        run(&mut s, "visual.remove", json!({"page": "Main", "visual": v}));
    }
}

/// The general evaluator's time cap lowered on this thread while it lives, as a loaded machine
/// reaches it; restored when dropped, also when a test fails.
struct TimeCap;

impl TimeCap {
    fn set(d: std::time::Duration) -> Self {
        crate::preview::set_time_cap(Some(d));
        TimeCap
    }
}

impl Drop for TimeCap {
    fn drop(&mut self) {
        crate::preview::set_time_cap(None);
    }
}

#[test]
fn a_visual_stopped_at_its_time_cap_says_so_instead_of_showing_other_rows() {
    // a loaded machine reaches the general evaluator's time cap (here at once): the visual says
    // so. It is not shown without its filters (the row-by-row evaluator refuses the measure's
    // filter on a column the visual filters by, and computes it unfiltered: other products), nor
    // from the row-by-row evaluator, whose rows could differ; with time to spare it gives
    // dax.evaluate's rows, filtered
    let build = |filtered: bool| {
        let mut s = shop();
        add_measure(
            &mut s,
            "Sales",
            "OfQty1",
            "CALCULATE(SUM(Sales[Amount]), Sales[Qty] = 1)",
        );
        let v = add_visual(
            &mut s,
            "tableEx",
            json!([
                {"role": "Values", "field": "Sales[Product]"},
                {"role": "Values", "field": "[OfQty1]"},
            ]),
        );
        if filtered {
            run(
                &mut s,
                "visual.filter",
                json!({"page": "Main", "visual": v, "field": "Sales[Qty]", "in": [2, 10]}),
            );
        }
        (s, v)
    };
    for filtered in [true, false] {
        let (s, v) = build(filtered);
        let d = {
            let _cap = TimeCap::set(std::time::Duration::ZERO);
            shown(&s, &v)
        };
        assert!(
            d.get("filters_ignored").is_none(),
            "filtered {filtered}: shown without its filters: {d}"
        );
        assert_eq!(d["status"], "unsupported", "filtered {filtered}: {d}");
        assert!(
            d["reason"]
                .as_str()
                .is_some_and(|r| r.contains("take longer than the preview allows")),
            "filtered {filtered}: {d}"
        );
    }
    let (mut s, v) = build(true);
    let d = {
        let _cap = TimeCap::set(std::time::Duration::from_secs(3600));
        shown(&s, &v)
    };
    assert_eq!(d["status"], "ok", "{d}");
    assert!(d.get("filters_ignored").is_none(), "{d}");
    let q = "EVALUATE SUMMARIZECOLUMNS(Sales[Product], \
             FILTER(ALL(Sales[Qty]), Sales[Qty] IN {2, 10}), \"v\", [OfQty1])";
    // (product, value): the viewer writes 1000, dax.evaluate 1000.0
    let pairs = |rows: Vec<Vec<String>>| {
        let mut p: Vec<(String, f64)> = rows
            .iter()
            .map(|r| (r[0].clone(), r[1].parse::<f64>().unwrap()))
            .collect();
        p.sort_by(|a, b| a.0.cmp(&b.0));
        p
    };
    let dax = pairs(dax_cells(&run(&mut s, "dax.evaluate", json!({"query": q}))));
    let rows = pairs(shown_rows(&d));
    assert!(
        !dax.is_empty() && rows == dax,
        "the viewer's {rows:?}, dax's {dax:?}"
    );
}

/// A table visual on `Sales` (from `csv`, with `types`) with `fields` and the measures
/// `(name, expression, format string)`, exported to CSV in `culture`: the file's text.
fn csv_of(
    csv: &str,
    types: Value,
    columns: &[(&str, Value)],
    measures: &[(&str, &str, Option<&str>)],
    fields: &[&str],
    culture: &str,
) -> String {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Export"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "Sales", "csv": csv, "types": types}),
    );
    for (name, set) in columns {
        let mut p = json!({"table": "Sales", "name": name});
        if let (Some(p), Some(set)) = (p.as_object_mut(), set.as_object()) {
            p.extend(set.clone());
        }
        run(&mut s, "column.set", p);
    }
    for (name, expression, format) in measures {
        let mut p = json!({"table": "Sales", "name": name, "expression": expression});
        if let Some(f) = format {
            p["format_string"] = json!(f);
        }
        run(&mut s, "measure.add", p);
    }
    run(&mut s, "report.new", json!({}));
    let fields: Vec<Value> = fields
        .iter()
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": "Page 1", "visual_type": "tableEx", "x": 0, "y": 0, "width": 1200, "height": 300, "fields": fields}),
    );
    let v = v["visual"].as_str().unwrap().to_string();
    let out = tmp(&format!("desktop-{}.csv", fields.len()));
    run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "out": out.display().to_string(), "format_culture": culture}),
    );
    std::fs::read_to_string(&out).unwrap()
}

/// The CSV files Power BI Desktop 2.160.1233.0 wrote for these two synthetic tables
/// (docs/formats/export-data.md, display culture fr-FR, model culture en-US): booleans in
/// lower case, dates and date-times as `yyyy-mm-dd hh:mm:ss` whatever their format string,
/// numbers with a format string formatted by it without group separators, numbers without
/// one as their exact text with a `.`.
#[test]
fn a_csv_export_writes_values_as_desktop_does() {
    let two = csv_of(
        "Region,Stamp,Amount,Qty,Flag,Note\n\
         North,2025-01-15T13:45:30,1234.5,3000,true,plain\n\
         North,2025-02-01T00:00:00,-56.25,1,false,\"a \"\"q\"\" b\"\n\
         South,2025-03-10T08:05:00,0.1,7,true,\n\
         South,2025-03-11T23:59:59,1000000,2,false,x\n",
        json!({"Stamp": "dateTime", "Amount": "double", "Qty": "int64", "Flag": "boolean"}),
        &[],
        &[
            ("Big", "SUM(Sales[Amount])*1000", Some("#,0")),
            ("Pct", "DIVIDE(SUM(Sales[Amount]),1000000)", Some("0.0%")),
            ("Last", "MAX(Sales[Stamp])", Some("dd/mm/yyyy")),
            ("Label", "\"n=\" & COUNTROWS(Sales)", None),
            ("Raw", "SUM(Sales[Amount])/3", None),
        ],
        &[
            "Sales[Region]",
            "Sales[Stamp]",
            "Sales[Qty]",
            "Sales[Flag]",
            "Sales[Note]",
            "[Big]",
            "[Pct]",
            "[Last]",
            "[Label]",
            "[Raw]",
        ],
        "fr-FR",
    );
    assert_eq!(
        two,
        "\u{feff}Region,Stamp,Qty,Flag,Note,Big,Pct,Last,Label,Raw\r\n\
         North,2025-01-15 13:45:30,3000,true,plain,1234500,\"0,1%\",2025-01-15 13:45:30,n=1,411.5\r\n\
         North,2025-02-01 00:00:00,1,false,\"a \"\"q\"\" b\",-56250,\"0,0%\",2025-02-01 00:00:00,n=1,-18.75\r\n\
         South,2025-03-10 08:05:00,7,true,,100,\"0,0%\",2025-03-10 08:05:00,n=1,0.03333333333333333\r\n\
         South,2025-03-11 23:59:59,2,false,x,1000000000,\"100,0%\",2025-03-11 23:59:59,n=1,333333.3333333333\r\n"
    );
    let three = csv_of(
        "Region,Day,Price,Amount\nNorth,2025-01-15,1234.5,1234.567\nSouth,2025-03-10,0.125,-0.5\n",
        json!({"Day": "dateTime", "Price": "double", "Amount": "double"}),
        &[
            (
                "Price",
                json!({"format_string": "#,0.00", "summarize_by": "none"}),
            ),
            ("Day", json!({"format_string": "dd/mm/yyyy"})),
        ],
        &[
            ("Cur", "SUM(Sales[Amount])", Some("\\$#,0.00;(\\$#,0.00)")),
            ("Sci", "SUM(Sales[Amount])", Some("0.00E+00")),
            ("Gen", "SUM(Sales[Amount])", Some("General Number")),
            ("Int", "SUM(Sales[Amount])", Some("0")),
            ("Thou", "SUM(Sales[Amount])*1000", Some("#,0.0")),
            ("Whole", "INT(SUM(Sales[Amount]))", None),
        ],
        &[
            "Sales[Region]",
            "Sales[Day]",
            "Sales[Price]",
            "Sales[Amount]",
            "[Cur]",
            "[Sci]",
            "[Gen]",
            "[Int]",
            "[Thou]",
            "[Whole]",
        ],
        "fr-FR",
    );
    assert_eq!(
        three,
        "\u{feff}Region,Day,Price,Amount,Cur,Sci,Gen,Int,Thou,Whole\r\n\
         North,2025-01-15 00:00:00,\"1234,50\",1234.567,\"$1234,57\",\"1,23E+03\",\"1234,567\",1235,\"1234567,0\",1234\r\n\
         South,2025-03-10 00:00:00,\"0,13\",-0.5,\"($0,50)\",\"-5,00E-01\",\"-0,5\",-1,\"-500,0\",-1\r\n"
    );
}

/// The CSV Power BI Desktop 2.160.1233.0 wrote for a table visual sorted by a text column of
/// mixed case, accents, digits, punctuation, an empty text, a blank and other scripts
/// (tests/desktop/export_text_order.json, docs/formats/export-data.md "Text order"): the rows in
/// Desktop's text order, the blank first and empty, the empty text next and quoted.
#[test]
fn a_csv_export_sorts_text_as_desktop_does() {
    let doc: Value = serde_json::from_str(include_str!("../tests/desktop/export_text_order.json")).unwrap();
    let rows: Vec<String> = doc["words"]
        .as_array()
        .unwrap()
        .iter()
        .zip(1..)
        .map(|(w, n)| match w.as_str() {
            Some(w) => format!("{{\"{}\", {n}}}", w.replace('"', "\"\"")),
            None => format!("{{null, {n}}}"),
        })
        .collect();
    let m = format!(
        "#table(type table [Word = nullable text, N = Int64.Type], {{{}}})",
        rows.join(", ")
    );
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Export"}));
    run(&mut s, "table.import", json!({"name": "Words", "m": m}));
    run(
        &mut s,
        "measure.add",
        json!({"table": "Words", "name": "WN", "expression": "SUM(Words[N])", "format_string": "0"}),
    );
    run(&mut s, "report.new", json!({}));
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": "Page 1", "visual_type": "tableEx", "x": 0, "y": 0, "width": 500, "height": 680,
               "fields": [{"role": "Values", "field": "Words[Word]"}, {"role": "Values", "field": "[WN]"}]}),
    );
    let v = v["visual"].as_str().unwrap().to_string();
    run(
        &mut s,
        "visual.set_sort",
        json!({"page": "Page 1", "visual": v, "field": "Words[Word]", "direction": "asc"}),
    );
    let out = tmp("desktop-text-order.csv");
    run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "out": out.display().to_string()}),
    );
    let ours = std::fs::read_to_string(&out).unwrap();
    let ours: Vec<&str> = ours
        .trim_start_matches('\u{feff}')
        .split("\r\n")
        .filter(|l| !l.is_empty())
        .collect();
    let desktop: Vec<&str> = doc["csv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l.as_str().unwrap())
        .collect();
    assert_eq!(ours, desktop);
}

/// The underlying data of a line by day of `calendar_shop`, the first `rows` of them, with `measures` alone beside its first
/// one: the file, and the cells of which a row was made.
fn first_underlying(measures: &[&str], rows: usize, cap: Option<usize>) -> (Vec<Vec<String>>, usize) {
    let mut s = calendar_shop();
    for m in ["Amt", "YTD", "PY", "OfT1", "Over50", "Size"] {
        if !measures.contains(&m) {
            run(&mut s, "measure.set", json!({"name": m, "hidden": true}));
        }
    }
    run(
        &mut s,
        "report.settings",
        json!({"export_data": "AllowSummarizedAndUnderlying"}),
    );
    let fields = json!([
        {"role": "Category", "field": "Cal[Date]"},
        {"role": "Y", "field": format!("[{}]", measures[0])}
    ]);
    let v = add_visual(&mut s, "lineChart", fields);
    let out = tmp("first-underlying.csv");
    let p = json!({"visual": v, "kind": "underlying", "out": out.display().to_string()});
    super::set_rows(Some(rows));
    crate::preview::set_export_caps(cap, None);
    crate::preview::rows_made();
    let mut r = Err(String::new());
    crate::preview::by_blocks(|| r = s.execute("visual.export_data", &p));
    crate::preview::set_export_caps(None, None);
    super::set_rows(None);
    let made = crate::preview::rows_made();
    r.unwrap_or_else(|e| panic!("{measures:?}: {e}"));
    (read_csv(&out), made)
}

/// Each day is crossed with each sale, and `Size` has a value everywhere: 1.4 million rows, of which 100 are written.
#[test]
fn an_export_makes_the_rows_it_writes_and_no_others() {
    let (rows, made) = first_underlying(&["Amt", "Size"], 100, None);
    assert_eq!(rows.len(), 101);
    assert!(made <= 1_000, "{made} rows made for 100");
}

/// The sales of a day a year before are among those of two days, not of every day; so are those of a condition on a
/// column that is exported too.
#[test]
fn an_export_of_other_days_or_values_looks_at_the_rows_that_may_have_one() {
    for measures in [["Amt", "PY"], ["Amt", "OfT1"]] {
        let (rows, made) = first_underlying(&measures, 200, Some(1_000));
        assert_eq!(rows.len(), 201, "{measures:?}");
        assert!(made <= 2_000, "{measures:?}: {made} cells for 200 rows");
    }
}

/// Listing the combinations of a large table takes longer than a visual shown may: an export has its own time for it.
#[test]
fn an_export_lists_its_combinations_in_its_own_time() {
    let _cap = TimeCap::set(std::time::Duration::ZERO);
    for measures in [["Amt", "Size"], ["Amt", "OfT1"]] {
        let (rows, _) = first_underlying(&measures, 100, None);
        assert_eq!(rows.len(), 101, "{measures:?}");
    }
}

/// A file of many rows takes seconds to write: it is left when who asked for it is gone.
#[test]
fn a_file_being_written_stops_when_its_caller_left() {
    let looked = std::cell::Cell::new(0);
    // (they leave while the rows are written)
    let left = || looked.replace(looked.get() + 1) > 2;
    let loc = bicraft_locale::Locale::en_us();
    let cols = [super::Col::text("N")];
    let rows = vec![json!(["a"]); 10 * super::ROWS_AT_ONCE];
    assert_eq!(
        super::csv(&cols, &rows, loc, &|_, _| None, &left),
        Err(crate::CANCELLED.to_string())
    );
    looked.set(0);
    let sheet = super::Sheet {
        note: None,
        head: &[],
        cols: &cols,
        rows: &rows,
        merges: &[],
        truncated: false,
        rtl: false,
        loc,
        own: &|_, _| None,
        stopped: &left,
    };
    assert_eq!(super::xlsx(&sheet).err().as_deref(), Some(crate::CANCELLED));
}

/// Moments that differ by a fraction of a second, or by their time on one day: each is written with its fraction in the data and
/// in the files, and a click on one filters by that one (G532).
#[test]
fn a_moment_keeps_its_fraction_of_a_second() {
    let mut s = shop();
    let runs = "#table({\"At\", \"Ms\"}, {{#datetime(2024, 1, 31, 23, 59, 59.5), 1}, {#datetime(2024, 1, 31, 23, 59, 59.25), 2}, \
                {#datetime(2024, 1, 31, 8, 0, 0), 4}, {#datetime(2024, 1, 31, 8, 0, 0.123), 8}, {#datetime(2024, 1, 31, 0, 0, 0), 16}})";
    let table = json!({"name": "Runs", "partition": {"source_type": "m", "expression": runs}});
    run(&mut s, "table.add", table);
    for (name, ty) in [("At", "dateTime"), ("Ms", "int64")] {
        run(
            &mut s,
            "column.add",
            json!({"table": "Runs", "name": name, "data_type": ty}),
        );
    }
    add_measure(&mut s, "Runs", "Sum", "SUM(Runs[Ms])");
    let fields = json!([{"role": "Values", "field": "Runs[At]"}, {"role": "Values", "field": "[Sum]"}]);
    let v = add_visual(&mut s, "tableEx", fields);
    let slicer = add_visual(&mut s, "slicer", json!([{"role": "Values", "field": "Runs[At]"}]));
    let card = add_visual(&mut s, "card", json!([{"role": "Values", "field": "[Sum]"}]));

    let want = [
        ("2024-01-31", 16),
        ("2024-01-31T08:00:00", 4),
        ("2024-01-31T08:00:00.123", 8),
        ("2024-01-31T23:59:59.250", 2),
        ("2024-01-31T23:59:59.500", 1),
    ];
    let mut rows: Vec<Value> = shown(&s, &v)["rows"].as_array().unwrap().clone();
    rows.sort_by_key(|r| r[0].as_str().unwrap().to_string());
    assert_eq!(json!(rows), json!(want));

    let file = |s: &mut Session, name: &str| {
        let out = tmp(name);
        run(
            s,
            "visual.export_data",
            json!({"visual": v, "out": out.display().to_string()}),
        );
        out
    };
    let csv = read_csv(&file(&mut s, "moments.csv"));
    let of = |sum: &str| csv.iter().find(|r| r[1] == sum).unwrap()[0].clone();
    assert_eq!(of("1"), "2024-01-31 23:59:59.500");
    assert_eq!(of("4"), "2024-01-31 08:00:00");
    let book = read_xlsx(&file(&mut s, "moments.xlsx"));
    let of = |sum: &str| {
        book.iter().find(|r| r[1] == sum).unwrap()[0]
            .parse::<f64>()
            .unwrap()
    };
    let apart = (of("1") - of("2")) * 86_400.0;
    assert!((apart - 0.25).abs() < 1e-3, "{apart}");

    for (at, sum) in want {
        let toggle = json!({"action": "slicer_toggle", "page": "Main", "visual": slicer, "value": at});
        run(&mut s, "view.interact", toggle);
        assert_eq!(shown(&s, &card)["rows"], json!([[sum]]), "{at}");
    }
    let clear = json!({"action": "slicer_clear", "page": "Main", "visual": slicer});
    run(&mut s, "view.interact", clear);
    // the records behind a point are read by a DAX literal of the moment
    for (at, sum) in want {
        let point = json!({"page": "Main", "visual": v, "point": [{"c": 0, "v": at}]});
        let r = run(&mut s, "visual.records", point);
        assert_eq!(r["row_count"], 1, "{at} {sum}: {r}");
    }
}
