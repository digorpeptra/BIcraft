//! What is exported is what is shown (G646): random reports whose tables and matrices are read as
//! the page draws them (the PNG, PDF, SVG and app share its cells), through `visual.rows`, and from
//! the CSV and XLSX files `visual.export_data` writes, under the session's state or a reader's own.
//!
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` set how many random reports are compared and from
//! which seed; `BICRAFT_AGREE_OUT` a folder that gets each report's workbook with the texts drawn
//! (another program can then be asked what it shows).

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::tests::{parse_csv, run};
use crate::Session;
use crate::preview::store::ColData;

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        // (splitmix64)
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % n
    }

    fn pick<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.below(of.len() as u64) as usize]
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
}

const CULTURES: [&str; 8] = [
    "en-US", "fr-FR", "de-DE", "ar-SA", "he-IL", "de-CH", "en-IN", "ja-JP",
];

const TYPES: [(&str, &str); 10] = [
    ("G", "string"),
    ("Name", "string"),
    ("Id", "int64"),
    ("Year", "int64"),
    ("Day", "dateTime"),
    ("At", "dateTime"),
    ("C", "decimal"),
    ("X", "double"),
    ("On", "boolean"),
    ("Big", "int64"),
];

const NUMBER_FORMATS: [&str; 14] = [
    "0",
    "#,0",
    "#,0.00",
    "0.0%",
    "0.00%;-0.00%;0.00%",
    "\\$#,0.00;(\\$#,0.00);\\$#,0.00",
    "#,0.0 \"units\"",
    "#,0.0,\"K\"",
    "0.00E+00",
    "General Number",
    "Currency",
    "Percent",
    "+0.0;-0.0;zero",
    "#,0.###",
];

const DATE_FORMATS: [&str; 8] = [
    "dd/mm/yyyy",
    "yyyy-mm-dd",
    "mmm yyyy",
    "Long Date",
    "Short Date",
    "General Date",
    "dd/mm/yyyy hh:nn",
    "dddd d mmmm yyyy",
];

const MEASURES: [(&str, &str, bool); 14] = [
    ("Sum C", "SUM(T[C])", true),
    ("Sum X", "SUM(T[X])", true),
    ("Avg X", "AVERAGE(T[X])", true),
    ("Rows", "COUNTROWS(T)", true),
    ("Sum Big", "MAX(T[Big])", true),
    ("Last day", "MAX(T[Day])", false),
    ("Last at", "MAX(T[At])", false),
    ("A name", "MIN(T[Name])", true),
    ("Any on", "MAX(T[Id]) > 5", true),
    ("Blank", "IF(MAX(T[Id]) > 6, SUM(T[X]))", true),
    ("Per", "DIVIDE(SUM(T[X]), SUM(T[C]))", true),
    ("Dyn", "SUM(T[X])", true),
    ("Dyn 2", "AVERAGE(T[C])", true),
    ("Number text", "FORMAT(MAX(T[Id]), \"000\")", true),
];

const TEXTS: [&str; 14] = [
    "Ada",
    "=1+1",
    "-3",
    "@sum",
    "a, \"b\"",
    "two\nlines",
    "مرحبا 12",
    "שלום (רבעון)",
    "日本語",
    "2024-01-31",
    "_x0041_",
    "0012",
    "",
    " spaced ",
];

/// A random report: a table of rows of every type and measures in random formats.
fn report(r: &mut Rng) -> Session {
    let mut s = Session::new();
    let culture = *r.pick(&CULTURES);
    run(&mut s, "model.new", json!({"name": "Agree", "culture": culture}));
    run(
        &mut s,
        "table.add",
        json!({"name": "T", "partition": {"source_type": "m", "expression": "#table({}, {})"}}),
    );
    for (name, ty) in TYPES {
        let mut p = json!({"table": "T", "name": name, "data_type": ty});
        match ty {
            "dateTime" if !r.one_in(4) => p["format_string"] = json!(r.pick(&DATE_FORMATS)),
            "decimal" | "double" | "int64" if !r.one_in(2) => {
                p["format_string"] = json!(r.pick(&NUMBER_FORMATS));
            }
            _ => {}
        }
        run(&mut s, "column.add", p);
    }
    for (name, dax, number) in MEASURES {
        let mut p = json!({"table": "T", "name": name, "expression": dax});
        if name.starts_with("Dyn") {
            p["format_string_definition"] = json!(*r.pick(&[
                "IF(SUM(T[X]) > 50, \"#,0.0\", \"0.00%\")",
                "SWITCH(MAX(T[G]), \"Ada\", \"$ #,0.00\", \"b\", \"0.0 \\k\\g\", \"0\")",
            ]));
        } else if !r.one_in(3) {
            p["format_string"] = json!(if number {
                r.pick(&NUMBER_FORMATS)
            } else {
                r.pick(&DATE_FORMATS)
            });
        }
        run(&mut s, "measure.add", p);
    }
    run(
        &mut s,
        "hierarchy.add",
        json!({"table": "T", "name": "H", "levels": ["Year", "G"]}),
    );
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    let n = 1 + r.below(25) as usize;
    let mut columns: Vec<Vec<CellValue>> = vec![Vec::new(); TYPES.len()];
    for i in 0..n {
        for (at, c) in columns.iter_mut().enumerate() {
            let blank = at != 2 && r.one_in(9);
            c.push(match at {
                _ if blank => CellValue::Null,
                0 => CellValue::Text((*r.pick(&["Ada", "b", "ç", "=G", "ب"])).into()),
                1 if r.one_in(12) => CellValue::Text("long ".repeat(60)),
                1 => CellValue::Text((*r.pick(&TEXTS)).into()),
                2 => CellValue::Int(i as i64),
                3 => CellValue::Int(2022 + r.below(3) as i64),
                // from 1890 to 2030, some before March 1900
                4 => CellValue::DateTime(if r.one_in(8) {
                    r.below(60) as f64 - 3000.0
                } else {
                    44_000.0 + r.below(2_000) as f64
                }),
                5 => CellValue::DateTime(45_000.0 + r.below(86_400 * 30) as f64 / 86_400.0),
                6 => CellValue::Decimal(r.below(40_000_000) as i64 - 10_000_000),
                7 => CellValue::Real(match r.below(6) {
                    0 => 0.0,
                    1 => 2.5,
                    2 => -0.004,
                    _ => (r.below(2_000_000) as f64 - 500_000.0) / 700.0,
                }),
                8 => CellValue::Bool(r.one_in(2)),
                _ => CellValue::Int(9_007_199_254_740_000 + r.below(2_000) as i64),
            });
        }
    }
    let columns = TYPES
        .iter()
        .zip(columns)
        .map(|((name, _), v)| ((*name).to_string(), ColData::from_stored(v).unwrap()))
        .collect();
    crate::preview::inject_table(&s, "T", n, columns);
    s
}

/// A random table or matrix of the report, with its own formats, names, calculations, sort and
/// filters.
fn visual(s: &mut Session, r: &mut Rng) -> String {
    let matrix = r.one_in(3);
    // or a chart, whose rows are read and exported only
    let chart = !matrix && r.one_in(4);
    let mut fields: Vec<Value> = Vec::new();
    let add = |fields: &mut Vec<Value>, role: &str, f: String| {
        if !fields.iter().any(|x| x["field"] == f.as_str()) {
            fields.push(json!({"role": role, "field": f}));
        }
    };
    if matrix {
        for c in ["Year", "G"].iter().take(1 + r.below(2) as usize) {
            add(&mut fields, "Rows", format!("T[{c}]"));
        }
        if r.one_in(2) {
            add(&mut fields, "Columns", format!("T[{}]", r.pick(&["On", "Day"])));
        }
    } else if chart {
        add(
            &mut fields,
            "Category",
            format!("T[{}]", r.pick(&["G", "Year", "Day", "On"])),
        );
        if r.one_in(2) {
            add(&mut fields, "Series", format!("T[{}]", r.pick(&["G", "On"])));
        }
    } else {
        for _ in 0..=r.below(4) {
            add(&mut fields, "Values", format!("T[{}]", r.pick(&TYPES).0));
        }
    }
    let value = if chart { "Y" } else { "Values" };
    // (a legend splits one value)
    let split = fields.iter().any(|f| f["role"] == "Series");
    for _ in 0..=if split { 0 } else { r.below(4) } {
        add(&mut fields, value, format!("T[{}]", r.pick(&MEASURES).0));
    }
    if !split && r.one_in(3) {
        let f = r.pick(&[
            "Sum(T[X])",
            "Avg(T[C])",
            "Count(T[Name])",
            "Max(T[Day])",
            "Sum(T[Big])",
        ]);
        add(&mut fields, value, (*f).to_string());
    }
    let kind = match (matrix, chart) {
        (true, _) => "pivotTable",
        (_, true) => r.pick(&["clusteredColumnChart", "barChart", "lineChart", "pieChart"]),
        _ => "tableEx",
    };
    let v = run(
        s,
        "visual.add",
        json!({"page": "Main", "visual_type": kind, "x": 0, "y": 0, "width": 1200, "height": 700,
               "fields": fields}),
    )["visual"]
        .as_str()
        .unwrap()
        .to_string();
    let values: Vec<String> = fields
        .iter()
        .filter(|f| f["role"] == value)
        .map(|f| f["field"].as_str().unwrap().to_string())
        .collect();
    let at = |f: &str| json!({"page": "Main", "visual": v, "role": value, "field": f});
    for f in &values {
        let mut p = at(f);
        match r.below(12) {
            0 => {
                p["name"] = json!(format!("My {f}"));
                run(s, "visual.rename_field", p);
            }
            1 | 2 => {
                let date = ["Day]", "At]", "day]", "at]", "Day])"]
                    .iter()
                    .any(|e| f.ends_with(e));
                p["type"] = json!("custom");
                p["format"] = json!(if date {
                    r.pick(&DATE_FORMATS)
                } else {
                    r.pick(&NUMBER_FORMATS)
                });
                run(s, "visual.set_data_format", p);
            }
            3 if f.contains("Sum") => {
                p["as"] = json!("percent_of_grand_total");
                run(s, "visual.show_value_as", p);
            }
            4 if matrix && f.contains("Sum") => {
                p["as"] = json!("percent_of_row_total");
                run(s, "visual.show_value_as", p);
            }
            _ => {}
        }
    }
    if r.one_in(4) {
        let e = r.pick(&["ROWNUMBER()", "\"n\" & ROWNUMBER()", "DATE(2024, 1, 5)", "0.25"]);
        let p = json!({"page": "Main", "visual": v, "name": "Calc", "expression": e, "hidden": r.one_in(3)});
        let _ = s.execute("visual.calculation.add", &p);
    }
    if r.one_in(2) {
        let f = r.pick(&values).clone();
        let p = json!({"page": "Main", "visual": v, "field": f, "direction": *r.pick(&["asc", "desc"])});
        run(s, "visual.set_sort", p);
    }
    if r.one_in(4) {
        let p = json!({"page": "Main", "visual": v, "field": "T[Year]", "in": [2022, 2023]});
        run(s, "visual.filter", p);
    }
    v
}

/// The place of the page `Main` in a snapshot.
fn main_page(snap: &Value) -> usize {
    let pages = snap["report"]["pages"].as_array().unwrap();
    pages.iter().position(|p| p["display_name"] == "Main").unwrap()
}

/// The cells of the page's only visual as they are drawn: its headers and its body rows.
fn drawn(snap: &Value) -> (Vec<String>, Vec<Vec<String>>) {
    let opts = bicraft_render::RenderOptions {
        hits: true,
        ..Default::default()
    };
    let assets = std::collections::HashMap::<String, Vec<u8>>::new();
    let page = bicraft_render::render_page(
        snap,
        main_page(snap),
        &assets,
        &bicraft_render::FontBook::bundled_only(),
        &opts,
    )
    .unwrap();
    let g = page.grids.first().unwrap_or_else(|| panic!("no grid: {snap}"));
    let rows = g
        .rows
        .iter()
        .map(|r| r.iter().map(|(_, t, _)| t.clone()).collect())
        .collect();
    (g.heads.clone(), rows)
}

fn export(s: &Session, view: &crate::Interactions, v: &str, format: &str, kind: &str) -> (Value, Vec<u8>) {
    let p = json!({"page": "Main", "visual": v, "format": format, "kind": kind});
    let e = s.export_view(view, "visual.export_data", &p);
    let e = e.unwrap_or_else(|e| panic!("{p}: {e}"));
    (e.result, e.bytes)
}

/// Every row `visual.rows` gives, a window of `limit` at a time, as a table lists them.
fn windows(s: &Session, view: &mut crate::Interactions, v: &str, limit: usize) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    loop {
        let p = json!({"action": "rows", "page": "Main", "visual": v, "offset": out.len(), "limit": limit,
                       "as_table": true});
        let r = s.interact_view(view, &p).unwrap();
        let d = &r["rows"]["data"];
        assert_eq!(d["status"], "ok", "{d}");
        let rows = d["rows"].as_array().unwrap();
        out.extend(rows.iter().cloned());
        if rows.is_empty() || d["truncated"] == false {
            return out;
        }
    }
}

/// A workbook's row: each cell's value and its format code.
type Line = Vec<(Value, String)>;

/// A workbook's rows: each cell's value (a date as its text) and its format code (none: General).
fn cells_of(bytes: &[u8]) -> Vec<Line> {
    let pkg = bicraft_opc::Package::read(std::io::Cursor::new(bytes)).unwrap();
    let part = |name: &str| String::from_utf8(pkg.get(name).unwrap().bytes().unwrap().to_vec()).unwrap();
    let plain = |t: &str| {
        let t = t
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"");
        t.replace("_x005F_", "_").replace("&amp;", "&")
    };
    let styles = part("xl/styles.xml");
    let codes: Vec<String> = styles
        .split("formatCode=\"")
        .skip(1)
        .map(|t| plain(t.split('"').next().unwrap()))
        .collect();
    let sheet = part("xl/worksheets/sheet1.xml");
    let mut rows = Vec::new();
    for r in sheet.split("<row ").skip(1) {
        let mut cells: Line = Vec::new();
        for c in r.split("<c ").skip(1) {
            let letters: String = c[3..].chars().take_while(char::is_ascii_uppercase).collect();
            let at = letters
                .bytes()
                .fold(0usize, |n, b| n * 26 + usize::from(b - b'A') + 1)
                - 1;
            cells.resize(at, (Value::Null, String::new()));
            let style = c
                .split(" s=\"")
                .nth(1)
                .and_then(|t| t.split('"').next()?.parse::<usize>().ok());
            let code = match style {
                None => "",
                Some(1) => "date",
                Some(2) => "date and time",
                Some(3) => "head",
                Some(n) => &codes[n - super::FIRST_FORMAT],
            };
            let v = match (
                c.split("<t xml:space=\"preserve\">").nth(1),
                c.split("<v>").nth(1),
            ) {
                (Some(t), _) => json!(plain(t.split("</t>").next().unwrap())),
                (_, Some(t)) if c.contains("t=\"b\"") => json!(t.starts_with('1')),
                (_, Some(t)) => serde_json::from_str(t.split("</v>").next().unwrap()).unwrap(),
                _ => Value::Null,
            };
            cells.push((v, code.to_string()));
        }
        rows.push(cells);
    }
    rows
}

/// The rows of a workbook under its last header row, and that row.
fn table_of(bytes: &[u8]) -> (Vec<String>, Vec<Line>) {
    let mut rows = cells_of(bytes);
    let bold = |r: &Line| r.last().is_some_and(|c| c.1 == "head");
    let head = rows.iter().rposition(bold).unwrap();
    let body = rows.split_off(head + 1);
    let head = rows.pop().unwrap();
    let head = head
        .iter()
        .map(|c| c.0.as_str().unwrap_or("").to_string())
        .collect();
    (head, body)
}

/// Text `t` without what separates its groups of digits in `culture`, nor its no-break spaces.
fn ungrouped(t: &str, culture: &str) -> String {
    let decimal = if matches!(culture, "fr-FR" | "de-DE") {
        ','
    } else {
        '.'
    };
    let chars: Vec<char> = t.chars().collect();
    let digit = |i: Option<usize>| i.and_then(|i| chars.get(i)).is_some_and(char::is_ascii_digit);
    chars
        .iter()
        .enumerate()
        .filter(|(i, c)| match c {
            ' ' | '\u{a0}' | '\u{202f}' => false,
            '.' | ',' | '\'' | '’' | '٬' if **c != decimal => {
                !(digit(i.checked_sub(1)) && digit(Some(i + 1)))
            }
            _ => true,
        })
        .map(|(_, c)| c)
        .collect()
}

/// A text without the `'` that keeps a spreadsheet from running it.
fn unguarded<'a>(t: &'a str, whole: &str) -> &'a str {
    if t == whole {
        t
    } else {
        t.strip_prefix('\'').unwrap_or(t)
    }
}

/// Whether text `t` is an ISO date or date-time.
fn is_date(t: &str) -> bool {
    t.len() >= 10 && super::serial(t).is_some()
}

/// What differs between a cell drawn as `text`, its value `x`, its CSV text and its workbook cell.
/// `format`: whether the visual shows it by a format string.
fn cell_faults(
    (x, text, format): (&Value, &str, bool),
    dated: bool,
    csv: &str,
    (cell, code): &(Value, String),
    culture: &str,
) -> Option<String> {
    let fault = |what: &str| {
        Some(format!(
            "{what}: {x} drawn {text:?}, CSV {csv:?}, cell {cell} ({code})"
        ))
    };
    match x {
        Value::Null if csv.is_empty() && cell.is_null() && text.is_empty() => None,
        Value::Bool(b) if csv == b.to_string() && cell == x && text.eq_ignore_ascii_case(csv) => None,
        Value::Number(n) => {
            let long = n.as_i64().is_some_and(|n| !super::fits_a_number(n));
            if long && *cell != json!(n.to_string()) || !long && cell.as_f64() != n.as_f64() {
                return fault("the workbook's number");
            }
            if format && ungrouped(unguarded(csv, ""), culture) != ungrouped(text, culture) {
                return fault("the CSV file's number");
            }
            (!format && csv != n.to_string()).then(|| fault("the CSV file's exact number"))?
        }
        Value::String(t) if dated && is_date(t) => {
            let day = t.get(..10)?;
            if !csv.starts_with(day) || csv.len() != 19 {
                return fault("the CSV file's date");
            }
            let early = super::serial(t).is_some_and(|s| s.0 < super::FIRST_DATE);
            let typed = cell.as_f64() == super::serial(t).map(|s| s.0);
            (!(typed || early && cell.is_string())).then(|| fault("the workbook's date"))?
        }
        Value::String(t) => {
            let cut: String = t.chars().take(bicraft_render::hits::CELL_CHARS).collect();
            if unguarded(csv, t) != t || cell != x || text != cut {
                return fault("the text");
            }
            None
        }
        _ => fault("the value"),
    }
}

fn setting(name: &str, default: u64) -> u64 {
    bicraft_env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// Writes what report `case` shows and exports where `BICRAFT_AGREE_OUT` says, for other programs.
fn keep(case: u64, snap: &Value, (heads, rows): &(Vec<String>, Vec<Vec<String>>), files: [&[u8]; 3]) {
    let Ok(dir) = bicraft_env::var("BICRAFT_AGREE_OUT") else {
        return;
    };
    let at = |e: &str| std::path::Path::new(&dir).join(format!("{case:04}{e}"));
    let [csv, xlsx, layout] = files;
    std::fs::write(at(".xlsx"), xlsx).unwrap();
    std::fs::write(at("-layout.xlsx"), layout).unwrap();
    let v = &snap["report"]["pages"][main_page(snap)]["visuals"][0];
    let d = &v["data"];
    let doc = json!({"case": case, "matrix": v["type"] == "pivotTable", "heads": heads, "rows": rows,
        "csv": parse_csv(std::str::from_utf8(csv).unwrap()), "columns": d["columns"], "data": d["rows"],
        "culture": snap["model"]["culture"], "fields": v["fields"], "formats": d["formats"], "snap": snap});
    std::fs::write(at(".json"), doc.to_string()).unwrap();
}

/// What differs between the cells of report `case`'s visual as drawn, read and exported.
fn compare(case: u64, seed: u64) -> Vec<String> {
    let mut r = Rng(seed.wrapping_add(case).wrapping_mul(1_000_003));
    let mut s = report(&mut r);
    let v = visual(&mut s, &mut r);
    let mut view = crate::Interactions::default();
    // a reader held to a role, or who chose a value of a column
    if r.one_in(4) {
        run(&mut s, "role.add", json!({"name": "Some"}));
        let p = json!({"role": "Some", "table": "T", "filter_expression": "T[Id] >= 4"});
        run(&mut s, "role.set_filter", p);
        s.interact_view(&mut view, &json!({"action": "view_as", "roles": ["Some"]}))
            .unwrap();
    }
    let snap = s.snapshot_view(&view);
    let sv = &snap["report"]["pages"][main_page(&snap)]["visuals"][0];
    let d = &sv["data"];
    if d["status"] != "ok" {
        return vec![format!("no data: {}", d["reason"])];
    }
    let culture = snap["model"]["culture"].as_str().unwrap();
    let grid = matches!(sv["type"].as_str(), Some("tableEx" | "pivotTable"));
    let (heads, rows) = if grid { drawn(&snap) } else { Default::default() };
    let (_, csv_file) = export(&s, &view, &v, "csv", "summarized");
    let (_, book) = export(&s, &view, &v, "xlsx", "summarized");
    let (_, layout) = export(&s, &view, &v, "xlsx", "current_layout");
    let cells = (heads, rows);
    if grid {
        keep(case, &snap, &cells, [&csv_file, &book, &layout]);
    }
    let (heads, rows) = cells;
    let mut out = Vec::new();
    // the columns shown, by their place in the data
    let columns = d["columns"].as_array().unwrap();
    let shown: Vec<usize> = (0..columns.len())
        .filter(|c| columns[*c]["hidden"] != true)
        .collect();
    let csv = parse_csv(std::str::from_utf8(&csv_file).unwrap());
    let (names, table) = table_of(&book);
    let read = windows(&s, &mut view, &v, 7);
    if csv.len() != table.len() + 1 || read.len() != table.len() {
        out.push(format!(
            "rows: {} read, {} in the CSV file, {} in the workbook",
            read.len(),
            csv.len() - 1,
            table.len()
        ));
        return out;
    }
    for (i, row) in read.iter().enumerate() {
        for (c, x) in shown.iter().map(|at| &row[*at]).enumerate() {
            let cell = table[i].get(c).map_or(&Value::Null, |c| &c.0);
            let same = match x {
                Value::Number(n) if cell.is_number() => n.as_f64() == cell.as_f64(),
                Value::Number(n) => cell.as_str() == Some(n.to_string().as_str()),
                Value::String(t) if !cell.is_string() => super::serial(t).map(|s| s.0) == cell.as_f64(),
                x => x == cell || super::iso_text(x.as_str().unwrap_or("")) == cell.as_str().unwrap_or("-"),
            };
            if !same {
                out.push(format!("row {i}, column {c}: {x} read, {cell} in the workbook"));
            }
        }
    }
    if !grid {
        return out;
    }
    if sv["type"] == "pivotTable" {
        out.extend(matrix_faults(sv, (&heads, &rows), &table_of(&layout), culture));
        return out;
    }
    if heads != names || csv[0].len() != heads.len() {
        out.push(format!("names: {heads:?} drawn, {names:?} exported"));
    }
    if rows.len() != table.len() {
        out.push(format!("{} rows drawn, {} exported", rows.len(), table.len()));
        return out;
    }
    let none = (Value::Null, String::new());
    for (i, row) in rows.iter().enumerate() {
        for (c, text) in row.iter().enumerate() {
            let at = shown[c];
            let x = &d["rows"][i][at];
            let formatted = crate::preview::own_format(d, i, at).is_some() || shown_by_format(&snap, sv, at);
            let dated = columns[at]["data_type"] != "string";
            let cell = table[i].get(c).unwrap_or(&none);
            if let Some(f) = cell_faults((x, text, formatted), dated, &csv[i + 1][c], cell, culture) {
                out.push(format!("{} ({culture}): {f}", heads[c]));
            }
        }
    }
    out
}

/// Whether the visual shows the values of data column `c` by a format string: its own, or the one
/// of the model's column or measure.
fn shown_by_format(snap: &Value, v: &Value, c: usize) -> bool {
    let col = &v["data"]["columns"][c];
    if col["format_string"].is_string() {
        return true;
    }
    let f = &v["fields"][c];
    if f["function"].as_str().is_some_and(|f| f.contains("Count")) {
        return false;
    }
    let tables = snap["model"]["tables"].as_array().unwrap();
    let list = if f["kind"] == "measure" {
        "measures"
    } else {
        "columns"
    };
    let own = tables
        .iter()
        .flat_map(|t| t[list].as_array().unwrap())
        .find(|x| x["name"] == f["name"]);
    own.is_some_and(|x| x["format_string"].is_string())
}

/// What differs between a matrix as drawn and its workbook in the current layout: the rows of its
/// last level, cell by cell.
fn matrix_faults(
    v: &Value,
    (heads, rows): (&[String], &[Vec<String>]),
    (names, table): &(Vec<String>, Vec<Line>),
    culture: &str,
) -> Vec<String> {
    let role = |r: &str| {
        v["fields"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["role"] == r)
            .count()
    };
    let levels = role("Rows");
    if levels != 1 {
        return Vec::new();
    }
    let mut out = Vec::new();
    if rows.len() != table.len() {
        return vec![format!(
            "{} matrix rows drawn, {} exported",
            rows.len(),
            table.len()
        )];
    }
    if names.len() > heads.len() {
        out.push(format!("matrix columns: {heads:?} drawn, {names:?} exported"));
    }
    for (row, line) in rows.iter().zip(table) {
        for (c, text) in row.iter().enumerate().take(names.len()).skip(1) {
            let cell = line.get(c).map_or(&Value::Null, |c| &c.0);
            let blank = cell.is_null() || *cell == json!("");
            if text.is_empty() != blank {
                out.push(format!(
                    "matrix, {} ({culture}): {text:?} drawn, {cell} exported",
                    heads[c]
                ));
            }
            if let Value::String(t) = cell
                && !text.contains(|c: char| c.is_ascii_digit())
                && !t.starts_with(text.as_str())
            {
                out.push(format!(
                    "matrix, {} ({culture}): {text:?} drawn, {cell} exported",
                    heads[c]
                ));
            }
        }
    }
    out
}

#[test]
fn random_reports_export_what_they_draw() {
    let seed = setting("BICRAFT_FUZZ_SEED", 1);
    let cases = setting("BICRAFT_FUZZ_CASES", 80);
    let faults: Vec<String> = (0..cases)
        .flat_map(|case| {
            let all = compare(case, seed);
            let more = all.len().saturating_sub(4);
            let more = (more > 0).then(|| format!("case {case}: {more} more"));
            let first: Vec<String> = all
                .into_iter()
                .take(4)
                .map(|f| format!("case {case}: {f}"))
                .collect();
            first.into_iter().chain(more)
        })
        .collect();
    assert!(
        faults.is_empty(),
        "{} differ:\n{}",
        faults.len(),
        faults.join("\n")
    );
}

/// A table of `n` rows: each its number, a text and a value many rows share, sorted by that value.
fn long_table(n: usize) -> (Session, String) {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Long", "culture": "fr-FR"}));
    let m = json!({"source_type": "m", "expression": "#table({}, {})"});
    run(&mut s, "table.add", json!({"name": "T", "partition": m}));
    for (c, ty, f) in [
        ("Id", "int64", "0"),
        ("Name", "string", ""),
        ("X", "double", "#,0.00"),
    ] {
        let p = json!({"table": "T", "name": c, "data_type": ty, "format_string": f});
        run(&mut s, "column.add", p);
    }
    let p = json!({"table": "T", "name": "Total", "expression": "SUM(T[X])", "format_string": "0.0%"});
    run(&mut s, "measure.add", p);
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    let cells = |f: &dyn Fn(usize) -> CellValue| ColData::from_stored((0..n).map(f).collect()).unwrap();
    let columns = vec![
        ("Id".to_string(), cells(&|i| CellValue::Int(i as i64))),
        (
            "Name".to_string(),
            cells(&|i| CellValue::Text(format!("n{}", i % 977))),
        ),
        (
            "X".to_string(),
            cells(&|i| CellValue::Real((i * 7919 % 4001) as f64 / 8.0)),
        ),
    ];
    crate::preview::inject_table(&s, "T", n, columns);
    let fields: Vec<Value> = ["T[Id]", "T[Name]", "T[Total]"]
        .iter()
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    let p = json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 600, "height": 400,
                   "fields": fields});
    let v = run(&mut s, "visual.add", p)["visual"]
        .as_str()
        .unwrap()
        .to_string();
    let p = json!({"page": "Main", "visual": v, "field": "T[Total]", "direction": "desc"});
    run(&mut s, "visual.set_sort", p);
    (s, v)
}

#[test]
fn a_long_table_is_read_and_exported_in_one_order() {
    let n = 50_000;
    let (s, v) = long_table(n);
    let mut view = crate::Interactions::default();
    let read = windows(&s, &mut view, &v, 1_000);
    assert_eq!(read.len(), n);
    let (said, book) = export(&s, &view, &v, "xlsx", "summarized");
    assert_eq!(said["truncated"], false, "{said}");
    let (_, table) = table_of(&book);
    let (said, csv) = export(&s, &view, &v, "csv", "summarized");
    // the CSV file is cut, and says so
    let csv = parse_csv(std::str::from_utf8(&csv).unwrap());
    let kept = csv.len() - 1;
    assert!(kept < n && table.len() == n, "{kept} and {} rows", table.len());
    assert!(
        said["truncated"] == true && said["warnings"][0].is_string(),
        "{said}"
    );
    for (i, row) in read.iter().enumerate() {
        let cells: Vec<Value> = table[i].iter().map(|c| c.0.clone()).collect();
        let same = (0..3).all(|c| match (&row[c], &cells[c]) {
            (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
            (a, b) => a == b,
        });
        assert!(same, "row {i}: {row} read, {cells:?} in the workbook");
        if let Some(line) = csv.get(i + 1) {
            assert_eq!(line[0], row[0].to_string(), "row {i}");
        }
    }
}
