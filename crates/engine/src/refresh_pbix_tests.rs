//! `model.refresh` on a PBIX (refresh_pbix.rs): a PBIX built by bicraft from CSV and Excel
//! sources, the sources changed, the file refreshed, then reopened with bicraft's reader (new
//! rows, refresh state, the other tables' storage byte for byte); partial refreshes and what
//! depends on them; a failing source and every refusal leave the file as it was.

use std::path::Path;

use bicraft_pbix::structural::DataModelEditor;
use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::*;
use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

#[test]
fn filetime_of_the_refresh_clock() {
    // 1970-01-01T00:00Z: 25 569 days after 1899-12-30, 116 444 736 000 000 000 FILETIME ticks
    assert_eq!(filetime(25_569 * 86_400_000), 116_444_736_000_000_000);
}

/// A minimal `.xlsx` with one sheet `Sales` of inline strings and numbers (first row: headers).
pub(crate) fn xlsx(rows: &[Vec<&str>]) -> Vec<u8> {
    let mut sheet = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>",
    );
    for (r, row) in rows.iter().enumerate() {
        sheet.push_str(&format!("<row r=\"{}\">", r + 1));
        for (c, v) in row.iter().enumerate() {
            let col = char::from(b'A' + u8::try_from(c).unwrap());
            let at = format!("{col}{}", r + 1);
            if r > 0 && v.parse::<f64>().is_ok() {
                sheet.push_str(&format!("<c r=\"{at}\"><v>{v}</v></c>"));
            } else if !v.is_empty() {
                sheet.push_str(&format!("<c r=\"{at}\" t=\"inlineStr\"><is><t>{v}</t></is></c>"));
            }
        }
        sheet.push_str("</row>");
    }
    sheet.push_str("</sheetData></worksheet>");
    let mut p = bicraft_opc::Package::default();
    p.put(
        "[Content_Types].xml",
        b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
          <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
          <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
          <Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\
          <Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/></Types>"
            .to_vec(),
        false,
    );
    p.put(
        "_rels/.rels",
        b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
          <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>"
            .to_vec(),
        false,
    );
    p.put(
        "xl/workbook.xml",
        b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" \
          xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>\
          <sheet name=\"Sales\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>"
            .to_vec(),
        false,
    );
    p.put(
        "xl/_rels/workbook.xml.rels",
        b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
          <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/></Relationships>"
            .to_vec(),
        false,
    );
    p.put("xl/worksheets/sheet1.xml", sheet.into_bytes(), false);
    p.to_bytes().unwrap()
}

fn escape(p: &Path) -> String {
    p.display().to_string().replace('\\', "\\\\")
}

/// Product from a CSV file, Sales from an Excel sheet (a calculated column reading Product's
/// price through the relationship), Notes an unrelated `#table` literal, Big Sales a calculated
/// table over Sales, a measure and an RLS role.
fn bim(data: &Path) -> String {
    let csv = escape(&data.join("products.csv"));
    let xl = escape(&data.join("sales.xlsx"));
    let m_product = format!(
        "let Source = Csv.Document(File.Contents(\"{csv}\"), [Delimiter=\",\", Encoding=65001, QuoteStyle=QuoteStyle.Csv]), \
         Promoted = Table.PromoteHeaders(Source, [PromoteAllScalars=true]), \
         Typed = Table.TransformColumnTypes(Promoted, {{{{\"Key\", Int64.Type}}, {{\"Name\", type text}}, {{\"Price\", type number}}}}) in Typed"
    );
    let m_sales = format!(
        "let Source = Excel.Workbook(File.Contents(\"{xl}\"), null, true), \
         Sheet = Source{{[Item=\"Sales\",Kind=\"Sheet\"]}}[Data], \
         Promoted = Table.PromoteHeaders(Sheet, [PromoteAllScalars=true]), \
         Typed = Table.TransformColumnTypes(Promoted, {{{{\"Order\", Int64.Type}}, {{\"Key\", Int64.Type}}, {{\"Qty\", Int64.Type}}}}) in Typed"
    );
    serde_json::to_string_pretty(&json!({
        "name": "Shop",
        "compatibilityLevel": 1606,
        "model": {
            "culture": "en-US",
            "defaultPowerBIDataSourceVersion": "powerBI_V3",
            "tables": [
                {
                    "name": "Product",
                    "columns": [
                        {"name": "Key", "dataType": "int64", "sourceColumn": "Key", "summarizeBy": "none"},
                        {"name": "Name", "dataType": "string", "sourceColumn": "Name"},
                        {"name": "Price", "dataType": "double", "sourceColumn": "Price"}
                    ],
                    "partitions": [{"name": "Product", "mode": "import", "source": {"type": "m", "expression": m_product}}],
                    "measures": [{"name": "Products", "expression": "COUNTROWS(Product)"}]
                },
                {
                    "name": "Sales",
                    "columns": [
                        {"name": "Order", "dataType": "int64", "sourceColumn": "Order", "summarizeBy": "none"},
                        {"name": "Key", "dataType": "int64", "sourceColumn": "Key", "summarizeBy": "none"},
                        {"name": "Qty", "dataType": "int64", "sourceColumn": "Qty"},
                        {"name": "Amount", "dataType": "double", "type": "calculated",
                         "expression": "Sales[Qty] * RELATED(Product[Price])"}
                    ],
                    "partitions": [{"name": "Sales", "mode": "import", "source": {"type": "m", "expression": m_sales}}],
                    "measures": [{"name": "Total", "expression": "SUM(Sales[Amount])"}]
                },
                {
                    "name": "Notes",
                    "columns": [
                        {"name": "Id", "dataType": "int64", "sourceColumn": "Id"},
                        {"name": "Text", "dataType": "string", "sourceColumn": "Text"}
                    ],
                    "partitions": [{"name": "Notes", "mode": "import", "source": {"type": "m",
                        "expression": "let Source = #table(type table [Id = Int64.Type, Text = text], {{1, \"keep\"}, {2, \"me\"}}) in Source"}}]
                },
                {
                    "name": "Big Sales",
                    "partitions": [{"name": "Big Sales", "source": {"type": "calculated",
                        "expression": "FILTER(Sales, Sales[Qty] >= 3)"}}]
                }
            ],
            "relationships": [
                {"name": "0b7c1d52-2b55-4b1c-a3c9-8f3a5d7e9b01", "fromTable": "Sales", "fromColumn": "Key", "toTable": "Product", "toColumn": "Key"}
            ],
            "roles": [
                {"name": "Cheap", "modelPermission": "read",
                 "tablePermissions": [{"name": "Product", "filterExpression": "Product[Price] < 2"}]}
            ]
        }
    }))
    .unwrap()
}

const PRODUCTS: &str = "Key,Name,Price\n1,Apple,1.5\n2,Banana,0.25\n3,Leek,2\n";

fn sales_rows() -> Vec<Vec<&'static str>> {
    vec![
        vec!["Order", "Key", "Qty"],
        vec!["10", "1", "2"],
        vec!["11", "2", "5"],
        vec!["12", "1", "3"],
    ]
}

/// A PBIX built by bicraft in `dir` from the sources in `dir/data`; the session has it open.
fn fixture(dir: &TempDir) -> (Session, std::path::PathBuf, std::path::PathBuf) {
    let data = dir.join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("products.csv"), PRODUCTS).unwrap();
    std::fs::write(data.join("sales.xlsx"), xlsx(&sales_rows())).unwrap();
    let bim_path = dir.join("model.bim");
    std::fs::write(&bim_path, bim(&data)).unwrap();
    let path = dir.join("shop.pbix");
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": bim_path, "data_root": data}));
    let out = run(&mut s, "file.save_as", json!({"path": path}));
    assert_eq!(out["built_from_scratch"], true, "{out}");
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path, "data_root": data}));
    (s, path, data)
}

fn editor(path: &Path) -> DataModelEditor<'static> {
    let pkg = bicraft_opc::Package::open(path).unwrap();
    let part = pkg.get(bicraft_pbix::DATA_MODEL).unwrap();
    DataModelEditor::open(&part.data, &bicraft_pbix::DataModelLimits::default()).unwrap()
}

fn values(e: &DataModelEditor<'_>, table: &str, column: &str) -> Vec<CellValue> {
    e.column_values(table, column)
        .unwrap_or_else(|err| panic!("{table}[{column}]: {err}"))
}

fn ints(v: &[i64]) -> Vec<CellValue> {
    v.iter().map(|i| CellValue::Int(*i)).collect()
}

fn reals(v: &[f64]) -> Vec<CellValue> {
    v.iter().map(|x| CellValue::Real(*x)).collect()
}

/// The backup's storage files under `table`'s folder, with their bytes.
pub(crate) fn table_files(path: &Path, table: &str) -> Vec<(String, Vec<u8>)> {
    let pkg = bicraft_opc::Package::open(path).unwrap();
    let part = pkg.get(bicraft_pbix::DATA_MODEL).unwrap();
    let (_, abf) =
        bicraft_pbix::read_data_model_keeping(&part.data, &bicraft_pbix::DataModelLimits::default()).unwrap();
    let abf = abf.unwrap();
    let parsed = bicraft_abf::Abf::parse(&abf).unwrap();
    let prefix = format!("{table} (");
    let mut out: Vec<(String, Vec<u8>)> = parsed
        .files()
        .iter()
        .filter(|f| f.path.split('/').any(|seg| seg.starts_with(&prefix)))
        .map(|f| (f.path.clone(), parsed.data(f).unwrap().to_vec()))
        .collect();
    out.sort();
    out
}

fn refresh_state(s: &mut Session, table: &str) -> Value {
    let t = run(s, "table.get", json!({"name": table}));
    t["partitions"][0]["refresh"].clone()
}

fn origins(out: &Value) -> Vec<(String, String, u64)> {
    out["tables"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            (
                t["table"].as_str().unwrap().to_string(),
                t["origin"].as_str().unwrap().to_string(),
                t["rows"].as_u64().unwrap(),
            )
        })
        .collect()
}

fn has(list: &[(String, String, u64)], table: &str, origin: &str, rows: u64) -> bool {
    list.iter()
        .any(|(t, o, r)| t == table && o == origin && *r == rows)
}

#[test]
fn refresh_reads_the_new_rows_into_the_pbix() {
    let dir = TempDir::new("pbix-refresh-all");
    let (mut s, path, data) = fixture(&dir);
    assert!(!table_files(&path, "Notes").is_empty(), "Notes has storage files");
    let before = refresh_state(&mut s, "Product");
    assert_eq!(before["state"], "Ready", "{before}");

    // the sources change: a new product, a new price, two more sales lines
    std::fs::write(
        data.join("products.csv"),
        "Key,Name,Price\n1,Apple,2\n2,Banana,0.25\n3,Leek,2\n4,Kale,4\n",
    )
    .unwrap();
    let mut rows = sales_rows();
    rows.push(vec!["13", "4", "1"]);
    rows.push(vec!["14", "3", "4"]);
    std::fs::write(data.join("sales.xlsx"), xlsx(&rows)).unwrap();

    let out = run(&mut s, "model.refresh", json!({}));
    assert_eq!(out["format"], "pbix", "{out}");
    assert_eq!(out["verified"], true);
    let list = origins(&out);
    assert!(has(&list, "Product", "m", 4), "{out}");
    assert!(has(&list, "Sales", "m", 5), "{out}");
    assert!(has(&list, "Notes", "m", 2), "{out}");
    assert!(has(&list, "Big Sales", "dax", 3), "{out}");
    assert_eq!(out["kept"], 0);
    assert!(!dir.join("shop.pbix.bicraft-tmp").exists());
    assert!(!dir.join("shop.pbix.bak").exists(), "no backup unless asked");

    // bicraft's reader sees the new rows
    let e = editor(&path);
    assert_eq!(e.row_count("Product").unwrap(), Some(4));
    assert_eq!(values(&e, "Product", "Price"), reals(&[2.0, 0.25, 2.0, 4.0]));
    assert_eq!(values(&e, "Sales", "Order"), ints(&[10, 11, 12, 13, 14]));
    // the calculated column follows the new prices
    assert_eq!(values(&e, "Sales", "Amount"), reals(&[4.0, 1.25, 6.0, 4.0, 8.0]));
    assert_eq!(e.row_count("Big Sales").unwrap(), Some(3));
    // the structure is the one of the file before
    let m = e.base();
    let names: Vec<&str> = m.tables.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Product", "Sales", "Notes", "Big Sales"]);
    assert_eq!(m.relationships.len(), 1);
    assert_eq!(m.roles.len(), 1);
    // the session reads the new data, the measures follow
    let q = run(
        &mut s,
        "dax.evaluate",
        json!({"query": "EVALUATE ROW(\"p\", [Products], \"t\", [Total])"}),
    );
    assert_eq!(q["results"][0]["rows"][0]["[p]"], 4, "{q}");
    assert_eq!(q["results"][0]["rows"][0]["[t]"], 23.25, "{q}");
    // the refresh state: Ready, refreshed at the refresh time, as Desktop writes it
    let after = refresh_state(&mut s, "Product");
    assert_eq!(after["state"], "Ready", "{after}");
    let at = after["refreshed_time"].as_str().unwrap();
    let want = out["refreshed_at"].as_str().unwrap();
    assert_eq!(at.get(..16), want.get(..16), "{after} vs {out}");
    assert_ne!(after["refreshed_time"], before["refreshed_time"]);
    assert!(!s.dirty, "a refresh writes the file: nothing left to save");
    // a fresh session opens the file the same way
    let mut again = Session::new();
    run(&mut again, "file.open", json!({"path": path}));
    let q = run(
        &mut again,
        "dax.evaluate",
        json!({"query": "EVALUATE ROW(\"t\", [Total])"}),
    );
    assert_eq!(q["results"][0]["rows"][0]["[t]"], 23.25, "{q}");
}

#[test]
fn refreshing_one_table_keeps_the_others_byte_for_byte() {
    let dir = TempDir::new("pbix-refresh-one");
    let (mut s, path, data) = fixture(&dir);
    let notes_before = table_files(&path, "Notes");
    let sales_order_before = values(&editor(&path), "Sales", "Order");
    let big_before = table_files(&path, "Big Sales");
    // both sources change; only Product is refreshed
    std::fs::write(
        data.join("products.csv"),
        "Key,Name,Price\n1,Apple,10\n2,Banana,0.25\n3,Leek,2\n",
    )
    .unwrap();
    let mut rows = sales_rows();
    rows.push(vec!["99", "1", "7"]);
    std::fs::write(data.join("sales.xlsx"), xlsx(&rows)).unwrap();

    let out = run(&mut s, "model.refresh", json!({"tables": ["Product"]}));
    let list = origins(&out);
    assert!(has(&list, "Product", "m", 3), "{out}");
    // Sales[Amount] reads Product[Price]: recomputed over Sales' stored rows
    assert!(has(&list, "Sales", "stored", 3), "{out}");
    // Big Sales reads Sales as a whole: evaluated again
    assert!(has(&list, "Big Sales", "dax", 2), "{out}");
    assert!(!list.iter().any(|(t, _, _)| t == "Notes"), "{out}");
    assert_eq!(out["kept"], 1);

    let e = editor(&path);
    assert_eq!(values(&e, "Product", "Price"), reals(&[10.0, 0.25, 2.0]));
    // Sales keeps its stored rows (the new Excel line is not read), its column is recomputed
    assert_eq!(values(&e, "Sales", "Order"), sales_order_before);
    assert_eq!(values(&e, "Sales", "Amount"), reals(&[20.0, 1.25, 30.0]));
    // Notes: every storage file byte for byte
    assert_eq!(table_files(&path, "Notes"), notes_before);
    assert_ne!(table_files(&path, "Big Sales"), big_before);
    // its partition keeps its refresh time, Product's moves
    let notes = refresh_state(&mut s, "Notes");
    let product = refresh_state(&mut s, "Product");
    assert_ne!(
        notes["refreshed_time"], product["refreshed_time"],
        "{notes} {product}"
    );
}

#[test]
fn a_failing_source_leaves_the_file_untouched() {
    let dir = TempDir::new("pbix-refresh-fail");
    let (mut s, path, data) = fixture(&dir);
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(data.join("sales.xlsx")).unwrap();
    let e = s.execute("model.refresh", &json!({})).unwrap_err();
    assert!(e.contains("nothing was refreshed"), "{e}");
    assert!(e.contains("Sales"), "{e}");
    assert_eq!(std::fs::read(&path).unwrap(), bytes, "the file is untouched");
    assert!(!dir.join("shop.pbix.bicraft-tmp").exists());
    // new rows that break a relationship (its "one" side not unique) are refused too
    std::fs::write(data.join("sales.xlsx"), xlsx(&sales_rows())).unwrap();
    std::fs::write(
        data.join("products.csv"),
        "Key,Name,Price\n1,Apple,1\n1,Again,2\n",
    )
    .unwrap();
    let e = s
        .execute("model.refresh", &json!({"tables": ["Product"]}))
        .unwrap_err();
    assert!(e.contains("nothing was refreshed"), "{e}");
    assert_eq!(std::fs::read(&path).unwrap(), bytes, "the file is untouched");
    // the session goes on with the file as it was
    let q = run(
        &mut s,
        "dax.evaluate",
        json!({"query": "EVALUATE ROW(\"p\", [Products])"}),
    );
    assert_eq!(q["results"][0]["rows"][0]["[p]"], 3, "{q}");
}

#[test]
fn refusals_and_force() {
    let dir = TempDir::new("pbix-refresh-refusals");
    let (mut s, path, _data) = fixture(&dir);
    let bytes = std::fs::read(&path).unwrap();
    let e = s
        .execute("model.refresh", &json!({"tables": ["Nope"]}))
        .unwrap_err();
    assert!(e.contains("no table named `Nope`"), "{e}");
    let e = s
        .execute("model.refresh", &json!({"allow_connectors": ["ftp"]}))
        .unwrap_err();
    assert!(e.contains("unknown connector"), "{e}");
    // unsaved edits: refused without force
    run(
        &mut s,
        "measure.add",
        json!({"table": "Product", "name": "Top", "expression": "MAX(Product[Price])"}),
    );
    let e = s.execute("model.refresh", &json!({})).unwrap_err();
    assert!(e.contains("unsaved edits") && e.contains("force"), "{e}");
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    // with force: the saved model is refreshed, the edit stays unsaved and is saved afterwards
    let out = run(&mut s, "model.refresh", json!({"force": true, "backup": true}));
    assert!(s.dirty);
    assert!(out["warnings"][0].as_str().unwrap().contains("unsaved"), "{out}");
    assert_eq!(std::fs::read(dir.join("shop.pbix.bak")).unwrap(), bytes, "{out}");
    run(&mut s, "file.save", json!({"backup": false}));
    let back = editor(&path);
    let product = back.base().tables.iter().find(|t| t.name == "Product").unwrap();
    assert!(
        product.measures.iter().any(|m| m.name == "Top"),
        "the edit is saved over the refreshed file"
    );
    assert_eq!(back.row_count("Product").unwrap(), Some(3));
}

#[test]
fn a_pbit_holds_no_data() {
    let dir = TempDir::new("pbix-refresh-pbit");
    let (mut s, path, data) = fixture(&dir);
    let pbit = dir.join("shop.pbit");
    run(&mut s, "file.convert", json!({"from": path, "to": pbit}));
    let mut t = Session::new();
    run(&mut t, "file.open", json!({"path": pbit, "data_root": data}));
    let e = t.execute("model.refresh", &json!({})).unwrap_err();
    assert!(e.contains("PBIT holds no data"), "{e}");
    // the button: enabled on the PBIX, greyed on the PBIT
    use crate::command_ui::Caller;
    assert!(s.command_enabled("model.refresh", Caller::Editor).is_ok());
    assert!(t.command_enabled("model.refresh", Caller::Editor).is_err());
}

#[test]
fn over_the_memory_limit_nothing_is_written() {
    let dir = TempDir::new("pbix-refresh-limit");
    let (mut s, path, data) = fixture(&dir);
    let bytes = std::fs::read(&path).unwrap();
    std::fs::write(data.join("products.csv"), "Key,Name,Price\n1,Apple,2\n").unwrap();
    // a pool of its own, so that the limit does not reach the other tests of the process: room
    // for reading the part, not for the rows
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    let part = bicraft_opc::Package::open(&path)
        .unwrap()
        .get(bicraft_pbix::DATA_MODEL)
        .unwrap()
        .data
        .len();
    let held = part * 2;
    pool.set_limit(Some(held + 64));
    s.preview.set_memory_pool(pool);
    let e = s.execute("model.refresh", &json!({})).unwrap_err();
    assert!(e.contains("memory") && e.contains("nothing was refreshed"), "{e}");
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(pool.stats().used, 0, "every reservation is given back");
    // with room, the same refresh goes through
    pool.set_limit(None);
    run(&mut s, "model.refresh", json!({}));
    assert_eq!(editor(&path).row_count("Product").unwrap(), Some(1));
}

/// Under any limit a refresh and a save either go through within it or are refused, naming it,
/// with the file as it was and the session ready for the next try.
#[test]
fn a_refresh_and_a_save_are_whole_or_refused_under_any_limit() {
    let dir = TempDir::new("pbix-write-limits");
    let (mut s, path, data) = fixture(&dir);
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    s.preview.set_memory_pool(pool);
    let pkg = bicraft_opc::Package::open(&path).unwrap();
    let part = pkg.get(bicraft_pbix::DATA_MODEL).unwrap().data.len();
    let (mut refused, mut done) = ([0, 0], [0, 0]);
    let mut limit = part / 2;
    for round in 0..14 {
        pool.set_limit(Some(limit));
        let csv = format!("Key,Name,Price\n1,Apple,{round}\n");
        std::fs::write(data.join("products.csv"), csv).unwrap();
        let steps = [
            ("model.refresh", json!({})),
            ("file.save", json!({"backup": false})),
        ];
        for (i, (command, params)) in steps.into_iter().enumerate() {
            if i == 1 {
                let measure = json!({"table": "Product", "name": format!("M{round}"), "expression": "1"});
                run(&mut s, "measure.add", measure);
            }
            let before = std::fs::read(&path).unwrap();
            match s.execute(command, &params) {
                Ok(_) => {
                    done[i] += 1;
                    assert_ne!(std::fs::read(&path).unwrap(), before, "{command} at {limit}");
                }
                Err(e) => {
                    refused[i] += 1;
                    assert!(e.contains("over the memory limit"), "{command} at {limit}: {e}");
                    assert_eq!(std::fs::read(&path).unwrap(), before, "{command} at {limit}");
                    assert_eq!(done[i], 0, "refused at {limit} after a smaller limit did");
                }
            }
            // (the edits of a refused save are still there; without them the next refresh starts)
            if s.dirty {
                pool.set_limit(None);
                run(&mut s, "file.save", json!({"backup": false}));
                pool.set_limit(Some(limit));
            }
            let st = pool.stats();
            assert!(st.peak <= limit, "{command} at {limit}: {st:?}");
        }
        limit = limit * 3 / 2;
    }
    assert!(
        refused.iter().chain(&done).all(|n| *n > 0),
        "{refused:?} {done:?}"
    );
}

/// A part whose backup does not fit is refused by what its framing says, before it is decoded
/// (here it could not be).
#[test]
fn a_backup_over_the_limit_is_refused_before_it_is_decompressed() {
    let dir = TempDir::new("pbix-open-limit");
    let (_s, path, _) = fixture(&dir);
    let mut pkg = bicraft_opc::Package::open(&path).unwrap();
    let mut part = pkg.get(bicraft_pbix::DATA_MODEL).unwrap().data.clone();
    let backup = editor(&path).backup_len();
    let n = part.len();
    part[n * 3 / 4..].fill(0x55);
    pkg.put(bicraft_pbix::DATA_MODEL, part, true);
    let part = pkg.get(bicraft_pbix::DATA_MODEL).unwrap();
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    let open = || {
        let stored = crate::preview::store::StoredPart::of(part);
        crate::write_memory::WriteMemory::open(pool, part, &stored)
            .map(|_| ())
            .unwrap_err()
    };
    pool.set_limit(Some(n + backup / 2));
    let e = open();
    assert!(
        e.contains("decompressed DataModel") && e.contains("over the memory limit"),
        "{e}"
    );
    pool.set_limit(None);
    let e = open();
    assert!(!e.contains("memory"), "{e}");
}

/// A larger table (200,000 rows from a CSV file) refreshed under a memory limit: what the
/// refresh holds is counted against the limit, stays under it, and is given back.
#[test]
fn a_large_table_refreshes_within_the_memory_limit() {
    let dir = TempDir::new("pbix-refresh-large");
    let data = dir.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let csv = data.join("lines.csv");
    let lines = |n: usize, k: i64| {
        let mut s = String::from("Id,Shop,Amount\n");
        for i in 0..n {
            s.push_str(&format!("{i},S{},{}\n", i % 97, (i as i64 * k) % 1000));
        }
        s
    };
    std::fs::write(&csv, lines(200_000, 7)).unwrap();
    let m = format!(
        "let Source = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\", Encoding=65001]), \
         Promoted = Table.PromoteHeaders(Source, [PromoteAllScalars=true]), \
         Typed = Table.TransformColumnTypes(Promoted, {{{{\"Id\", Int64.Type}}, {{\"Shop\", type text}}, {{\"Amount\", Int64.Type}}}}) in Typed",
        escape(&csv)
    );
    let path = dir.join("large.pbix");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Large"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "Lines", "m": m, "data_root": data}),
    );
    run(&mut s, "file.save_as", json!({"path": path}));
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path, "data_root": data}));
    std::fs::write(&csv, lines(250_000, 11)).unwrap();
    let part = bicraft_opc::Package::open(&path)
        .unwrap()
        .get(bicraft_pbix::DATA_MODEL)
        .unwrap()
        .data
        .len();
    let held = part * 2;
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    let limit = 256usize << 20;
    pool.set_limit(Some(limit));
    s.preview.set_memory_pool(pool);
    let out = run(&mut s, "model.refresh", json!({}));
    assert_eq!(out["tables"][0]["rows"], 250_000, "{out}");
    let st = pool.stats();
    // the rows were counted on top of what reads the part (3 columns of 250,000 values: a
    // 4-byte code and a 4-byte data id each at least), under the limit, then given back
    assert!(st.peak > held + 250_000 * 3 * 8, "{st:?}");
    assert!(st.peak <= limit, "{st:?}");
    assert_eq!(st.used, 0, "{st:?}");
    assert_eq!(editor(&path).row_count("Lines").unwrap(), Some(250_000));
}

/// A PBIX whose table query fails at a known step (the source renames the column the query
/// selects): the refresh names that step and suggests the closest column, as a PBIP refresh does
/// (G124).
#[test]
fn a_failing_query_in_a_pbix_names_the_step_where_its_error_starts() {
    let dir = TempDir::new("pbix-refresh-m-error-step");
    let data = dir.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let csv = data.join("sales.csv");
    std::fs::write(&csv, "Qty\n2\n5\n").unwrap();
    let m = format!(
        "let Source = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\", Encoding=65001, QuoteStyle=QuoteStyle.Csv]), \
         Promoted = Table.PromoteHeaders(Source, [PromoteAllScalars=true]), \
         Selected = Table.SelectColumns(Promoted, {{\"Qty\"}}) in Selected",
        escape(&csv)
    );
    let path = dir.join("sales.pbix");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "Sales", "m": m, "data_root": data}),
    );
    run(&mut s, "file.save_as", json!({"path": path}));
    let bytes = std::fs::read(&path).unwrap();

    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path, "data_root": data}));
    // the source renames the column the query selects
    std::fs::write(&csv, "Quantity\n2\n5\n").unwrap();
    let e = s.execute("model.refresh", &json!({})).unwrap_err();
    assert!(e.contains("nothing was refreshed"), "{e}");
    assert!(e.contains("table 'Sales'"), "{e}");
    assert!(e.contains("at step `Selected`"), "{e}");
    assert!(e.contains("closest column is `Quantity`"), "{e}");
    assert_eq!(std::fs::read(&path).unwrap(), bytes, "the file is untouched");
}

/// A PBIX refresh that fails because its queries read files without a `data_root` keeps its
/// message and hint: it is not an M error the query raised, so no context follows it (G124).
#[test]
fn a_pbix_query_without_a_data_root_keeps_its_text_and_hint() {
    let dir = TempDir::new("pbix-refresh-m-error-file");
    let (_s, path, _data) = fixture(&dir);
    // a session that gives the refresh no file root: the queries' files are refused
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    let e = s.execute("model.refresh", &json!({})).unwrap_err();
    assert!(e.contains("nothing was refreshed"), "{e}");
    assert!(
        e.contains("file access is disabled (no file root was given)"),
        "{e}"
    );
    assert!(
        e.contains("pass `data_root` (the folder they are in, or a parent) to allow it"),
        "{e}"
    );
    assert!(!e.contains("— at step"), "no context for it: {e}");
}

/// The fixture file's import and calculated tables gathered with `parallel` loads at once
/// (`admit` called with each table's rows), as a refresh gathers them.
fn gather_fixture(
    path: &Path,
    data: &Path,
    parallel: usize,
    admit: Option<crate::pbix_struct::Admit<'_>>,
) -> Result<
    (
        DataModelEditor<'static>,
        Vec<String>,
        crate::pbix_struct::Gathered,
    ),
    String,
> {
    gather_fixture_with(path, data, parallel, admit, &[])
}

/// [`gather_fixture`], the tables `stored` read back from the file.
fn gather_fixture_with(
    path: &Path,
    data: &Path,
    parallel: usize,
    admit: Option<crate::pbix_struct::Admit<'_>>,
    stored: &[&str],
) -> Result<
    (
        DataModelEditor<'static>,
        Vec<String>,
        crate::pbix_struct::Gathered,
    ),
    String,
> {
    let pkg = bicraft_opc::Package::open(path).unwrap();
    let part = pkg.get(bicraft_pbix::DATA_MODEL).unwrap();
    let editor = DataModelEditor::open(&part.data, &bicraft_pbix::DataModelLimits::default()).unwrap();
    let base = editor.base().clone();
    let all: Vec<String> = ["Product", "Sales", "Notes", "Big Sales"]
        .map(String::from)
        .to_vec();
    let changes = editor.changes_refreshing(&base, &all);
    let ld = Load {
        root: Some(data),
        clock: Some(46_000 * 86_400_000),
        admit,
        parallel,
        stored: stored.iter().map(|t| (*t).to_string()).collect(),
        ..Load::default()
    };
    let g = crate::pbix_struct::gather(
        &changes,
        &base,
        &editor,
        crate::pbix_struct::Stored::Part(part),
        &ld,
    )?;
    Ok((editor, all, g))
}

/// Import tables loaded in parallel give the DataModel a serial load gives, byte for byte, their
/// tables in the same order (G106).
#[test]
fn a_parallel_pbix_load_writes_the_serial_bytes() {
    let dir = TempDir::new("pbix-refresh-parallel-bytes");
    let (_s, path, data) = fixture(&dir);
    let written = |parallel: usize| {
        let (editor, all, g) = gather_fixture(&path, &data, parallel, None).unwrap();
        let names: Vec<String> = g.stats.iter().map(|t| t.name.clone()).collect();
        let bytes = editor
            .write_refreshed(
                &g.model,
                &g.data,
                &g.partitions,
                &all,
                Some(filetime(46_000 * 86_400_000)),
            )
            .unwrap();
        (names, bytes)
    };
    let (serial_names, serial) = written(1);
    let (parallel_names, parallel) = written(4);
    assert_eq!(parallel_names, serial_names);
    assert!(parallel == serial, "the parallel load wrote other bytes");
}

/// Every text column a refresh hands the encoder is marked canonical for how the encoder stores
/// it, read from its source or back from the file, so that it is not made canonical again there
/// (G236).
#[test]
fn a_pbix_refresh_hands_over_canonical_text() {
    let dir = TempDir::new("pbix-refresh-canonical");
    let (mut s, path, data) = fixture(&dir);
    // the file holds its tables' rows once refreshed
    run(&mut s, "model.refresh", json!({"full": true}));
    let kept = ["Product", "Sales", "Notes"];
    let (_, _, g) = gather_fixture(&path, &data, 1, None).unwrap();
    let (_, _, back) = gather_fixture_with(&path, &data, 1, None, &kept).unwrap();
    let origins = |g: &crate::pbix_struct::Gathered| g.stats.iter().filter(|t| t.origin == "stored").count();
    assert_eq!((origins(&g), origins(&back)), (0, kept.len()));
    canonical_texts(&g);
    canonical_texts(&back);
}

fn canonical_texts(g: &crate::pbix_struct::Gathered) {
    let mut texts = 0;
    for values in &g.data.tables {
        let t = g.model.table(&values.name).unwrap();
        let calculated = t.partitions.iter().any(|p| p.source_type == "calculated");
        for c in &values.columns {
            if !c
                .values
                .distinct()
                .iter()
                .any(|v| matches!(v, CellValue::Text(_)))
            {
                continue;
            }
            let imported = !calculated && t.column(&c.name).unwrap().expression.is_none();
            let storage = crate::datasrc::text_storage(&g.model, imported);
            assert!(c.values.is_canonical(&storage), "'{}'[{}]", values.name, c.name);
            texts += 1;
        }
    }
    assert!(texts > 0);
}

/// A panic while a table loads on a worker is that table's error only: the others load, the
/// gather fails naming it (G106).
#[test]
fn a_panic_while_a_pbix_table_loads_is_that_tables_error() {
    let dir = TempDir::new("pbix-refresh-parallel-panic");
    let (_s, path, data) = fixture(&dir);
    let admit = |table: &str, _rows: usize, _cols: &Cols| -> Result<(), String> {
        if table == "Sales" {
            panic!("the Sales load breaks");
        }
        Ok(())
    };
    let e = match gather_fixture(&path, &data, 4, Some(&admit)) {
        Ok(_) => panic!("the gather succeeded"),
        Err(e) => e,
    };
    assert!(e.contains("table 'Sales'") && e.contains("internal error"), "{e}");
    assert!(!e.contains("'Product'") && !e.contains("'Notes'"), "{e}");
}

/// Tables loaded in parallel share the refresh's memory budget: one that would exceed it fails
/// alone, with its reason, while the others still load and are counted; the total stays within
/// the limit and every reservation is given back (G106).
#[test]
fn a_pbix_table_over_the_shared_memory_budget_fails_alone() {
    let dir = TempDir::new("pbix-refresh-parallel-budget");
    let data = dir.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let csv = data.join("big.csv");
    let mut text = String::from("Id,Code\n");
    for i in 0..30_000 {
        text.push_str(&format!("{i},C{}\n", i % 101));
    }
    std::fs::write(&csv, text).unwrap();
    let big = format!(
        "let Source = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\", Encoding=65001]), \
         Promoted = Table.PromoteHeaders(Source, [PromoteAllScalars=true]), \
         Typed = Table.TransformColumnTypes(Promoted, {{{{\"Id\", Int64.Type}}, {{\"Code\", type text}}}}) in Typed",
        escape(&csv)
    );
    let path = dir.join("budget.pbix");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Budget"}));
    // the big table first: loaded one at a time, its refusal would stop the others
    run(
        &mut s,
        "table.import",
        json!({"name": "Big", "m": big, "data_root": data}),
    );
    for name in ["A", "C"] {
        run(
            &mut s,
            "table.import",
            json!({"name": name, "m": "#table(type table [K = Int64.Type, V = text], {{1, \"x\"}, {2, \"y\"}})"}),
        );
    }
    run(&mut s, "model.set", json!({"parallel_loading": 4}));
    run(&mut s, "file.save_as", json!({"path": path}));
    let bytes = std::fs::read(&path).unwrap();

    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path, "data_root": data}));
    let part = bicraft_opc::Package::open(&path)
        .unwrap()
        .get(bicraft_pbix::DATA_MODEL)
        .unwrap()
        .data
        .len();
    let held = part * 2;
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    // room for reading the part and for the small tables, not for Big's 30,000 rows
    let limit = held + (16 << 10);
    pool.set_limit(Some(limit));
    s.preview.set_memory_pool(pool);
    let e = s.execute("model.refresh", &json!({})).unwrap_err();
    assert!(
        e.contains("table 'Big'") && e.contains("memory") && e.contains("nothing was refreshed"),
        "{e}"
    );
    assert!(!e.contains("'A'") && !e.contains("'C'"), "{e}");
    assert_eq!(std::fs::read(&path).unwrap(), bytes, "the file is untouched");
    let st = pool.stats();
    assert!(st.peak >= held, "{st:?}");
    // (refused beside the others, Big loads once more by itself)
    assert!(
        (1..=2).contains(&st.refused),
        "the small tables were admitted: {st:?}"
    );
    assert!(st.peak <= limit, "{st:?}");
    assert_eq!(st.used, 0, "every reservation is given back: {st:?}");
}

/// A sheet whose first cell of a second column comes after the rows read at once (65,536): the
/// refresh failed on the first ones, which lack a column the model has (G285).
#[test]
fn a_sheet_whose_last_column_starts_far_down_is_refreshed() {
    let dir = TempDir::new("pbix-refresh-wider");
    let book = dir.join("sales.xlsx");
    std::fs::write(&book, xlsx(&[vec!["Id"], vec!["1", "7"]])).unwrap();
    let m = format!(
        "let Source = Excel.Workbook(File.Contents(\"{}\"), null, true), \
         Sheet = Source{{[Item=\"Sales\",Kind=\"Sheet\"]}}[Data], \
         Promoted = Table.PromoteHeaders(Sheet, [PromoteAllScalars=true]), \
         Typed = Table.TransformColumnTypes(Promoted, {{{{\"Id\", Int64.Type}}, {{\"Column2\", Int64.Type}}}}) in Typed",
        book.to_string_lossy()
    );
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Wider"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "T", "m": m, "data_root": dir.to_path_buf()}),
    );
    run(
        &mut s,
        "file.save_as",
        json!({"path": dir.join("wider.pbix"), "data_root": dir.to_path_buf()}),
    );
    let mut rows = vec![vec!["1"]; 66_000];
    rows[0] = vec!["Id"];
    rows.push(vec!["2", "9"]);
    std::fs::write(&book, xlsx(&rows)).unwrap();
    run(&mut s, "model.refresh", json!({"data_root": dir.to_path_buf()}));
    let q = run(
        &mut s,
        "dax.evaluate",
        json!({"query": "EVALUATE ROW(\"n\", COUNTROWS(T), \"s\", SUM(T[Column2]))"}),
    );
    assert_eq!(q["results"][0]["rows"][0], json!({"[n]": 66_000, "[s]": 9}));
}

/// A table read by the ranges of its refresh policy holds its stored rows beside those it puts
/// together: both are counted, and a refresh that has no room for them is refused as they are read.
#[test]
fn the_rows_a_refresh_by_ranges_holds_are_counted() {
    let dir = TempDir::new("pbix-refresh-ranges-memory");
    let data = dir.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let csv = data.join("days.csv");
    let mut text = String::from("Day,Amount\n");
    for i in 0..100_000 {
        text.push_str(&format!("2026-{:02}-{:02},{}\n", i % 12 + 1, i % 28 + 1, i));
    }
    std::fs::write(&csv, text).unwrap();
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Ranges"}));
    for (name, date) in [("RangeStart", "2026, 1, 1"), ("RangeEnd", "2027, 1, 1")] {
        let e = format!("#datetime({date}, 0, 0, 0) meta [IsParameterQuery=true, Type=\"DateTime\"]");
        run(&mut s, "expression.add", json!({"name": name, "expression": e}));
    }
    let m = format!(
        "let Source = Table.PromoteHeaders(Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\"])), \
         Typed = Table.TransformColumnTypes(Source, {{{{\"Day\", type datetime}}, {{\"Amount\", Int64.Type}}}}, \"en-US\") \
         in Table.SelectRows(Typed, each [Day] >= RangeStart and [Day] < RangeEnd)",
        escape(&csv)
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Days", "m": m, "data_root": data}),
    );
    run(
        &mut s,
        "table.set_refresh_policy",
        json!({"table": "Days", "store": {"n": 2, "unit": "year"}, "refresh": {"n": 1, "unit": "day"}}),
    );
    let path = dir.join("ranges.pbix");
    run(&mut s, "file.save_as", json!({"path": path}));
    let on = |day: &str| json!({"apply_refresh_policy": true, "effective_date": day});
    run(&mut s, "model.refresh", on("2027-01-01"));
    let bytes = std::fs::read(&path).unwrap();
    let part = bicraft_opc::Package::open(&path)
        .unwrap()
        .get(bicraft_pbix::DATA_MODEL)
        .unwrap()
        .data
        .len();
    let e = editor(&path);
    // the rows as they are stored, and those kept of them beside
    let (mut stored, mut kept) = (0, 0);
    for c in ["Day", "Amount"] {
        let rows = e.column_coded("Days", c).unwrap();
        stored += rows.heap_bytes();
        kept += rows.range(0, 100_000).unwrap().heap_bytes();
    }
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    // room for the rows once, not for both
    let limit = part * 2 + stored + kept / 2;
    pool.set_limit(Some(limit));
    s.preview.set_memory_pool(pool);
    let refused = s.execute("model.refresh", &on("2027-01-02")).unwrap_err();
    assert!(
        refused.contains("partition `2026`") && refused.contains("rows need about"),
        "{refused}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(pool.stats().used, 0, "every reservation is given back");
    pool.set_limit(None);
    run(&mut s, "model.refresh", on("2027-01-02"));
    assert_eq!(editor(&path).row_count("Days").unwrap(), Some(100_000));
}

/// Values that no longer read as their column's type are told by the refresh of a PBIX too.
#[test]
fn a_pbix_refresh_says_which_values_no_longer_read_as_their_type() {
    let dir = TempDir::new("pbix-refresh-unread");
    let (mut s, _path, data) = fixture(&dir);
    std::fs::write(
        data.join("products.csv"),
        "Key,Name,Price\n1,Apple,1\n2,Pear,soon\n3,Fig,\n",
    )
    .unwrap();
    for reused in [false, true] {
        let out = run(&mut s, "model.refresh", json!({}));
        assert_eq!(out["reused"].to_string().contains("Product"), reused, "{out}");
        let said = out["warnings"].to_string();
        assert!(
            said.contains("'Product'") && said.contains("`Price` (1)"),
            "{out}"
        );
    }
}

/// A PBIX of two tables of 40,000 rows, its folder of sources, and what writes them again, other amounts
/// for each number given.
fn two_large(dir: &TempDir) -> (std::path::PathBuf, std::path::PathBuf, impl Fn(i64)) {
    let data = dir.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let write = {
        let data = data.clone();
        move |k: i64| {
            for (name, step) in [("a.csv", 7), ("b.csv", 13)] {
                let mut s = String::from("Id,Shop,Amount\n");
                for i in 0..40_000i64 {
                    s.push_str(&format!("{i},S{},{}\n", i % 97, i * step * k % 1000));
                }
                std::fs::write(data.join(name), s).unwrap();
            }
        }
    };
    write(1);
    let path = dir.join("two.pbix");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Two"}));
    for (name, file) in [("A", "a.csv"), ("B", "b.csv")] {
        let m = format!(
            "let Source = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\", Encoding=65001]), \
             Promoted = Table.PromoteHeaders(Source, [PromoteAllScalars=true]), \
             Typed = Table.TransformColumnTypes(Promoted, {{{{\"Id\", Int64.Type}}, {{\"Shop\", type text}}, {{\"Amount\", Int64.Type}}}}) in Typed",
            escape(&data.join(file))
        );
        run(
            &mut s,
            "table.import",
            json!({"name": name, "m": m, "data_root": data}),
        );
    }
    run(&mut s, "model.set", json!({"parallel_loading": 4}));
    run(&mut s, "file.save_as", json!({"path": path}));
    (path, data, write)
}

/// What is computed from a table read in a refresh is computed from its encoded form, once its rows are
/// gone: the calculated tables and columns have the values of a file written from the same rows.
#[test]
fn what_is_computed_reads_the_tables_already_encoded() {
    let dir = TempDir::new("pbix-refresh-encoded");
    let (path, data, write) = two_large(&dir);
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path, "data_root": data}));
    for (table, name, expression) in [
        ("A", "Double", "A[Amount] * 2"),
        ("A", "Rank", "LEN(A[Shop]) * 100 + A[Amount]"),
        ("B", "Twice", "B[Amount] + B[Id]"),
    ] {
        run(
            &mut s,
            "column.add",
            json!({"table": table, "name": name, "expression": expression}),
        );
    }
    run(
        &mut s,
        "table.import",
        json!({"name": "Shops", "dax": "SUMMARIZE(B, B[Shop], \"Total\", SUM(B[Amount]))"}),
    );
    run(&mut s, "file.save", json!({}));
    write(3);
    run(&mut s, "model.refresh", json!({}));
    let e = editor(&path);
    let amounts = |step: i64| (0..40_000i64).map(move |i| i * step * 3 % 1000);
    assert_eq!(values(&e, "A", "Amount"), ints(&amounts(7).collect::<Vec<_>>()));
    let double: Vec<i64> = amounts(7).map(|a| a * 2).collect();
    assert_eq!(values(&e, "A", "Double"), ints(&double));
    let twice: Vec<i64> = amounts(13).zip(0..).map(|(a, i)| a + i).collect();
    assert_eq!(values(&e, "B", "Twice"), ints(&twice));
    assert_eq!(e.row_count("Shops").unwrap(), Some(97));
    let mut totals = vec![0i64; 97];
    for (i, a) in amounts(13).enumerate() {
        totals[i % 97] += a;
    }
    assert_eq!(values(&e, "Shops", "Total"), ints(&totals));
}

/// The rows of a table loaded for a write are held until it is encoded, not until the last table is
/// loaded: the write is then given the files of both and no value, and the files are what is reserved.
#[test]
fn a_table_lets_go_of_its_rows_once_encoded() {
    let dir = TempDir::new("pbix-refresh-lets-go");
    let (path, data, _) = two_large(&dir);
    let pkg = bicraft_opc::Package::open(&path).unwrap();
    let part = pkg.get(bicraft_pbix::DATA_MODEL).unwrap();
    let all = ["A", "B"].map(String::from);
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    pool.set_limit(Some(1 << 30));
    let gathered = |counted: bool| {
        let stored = crate::preview::store::StoredPart::of(part);
        let (memory, editor) = WriteMemory::open(pool, part, &stored).unwrap();
        let before = pool.stats().used;
        let base = editor.base().clone();
        let ld = Load {
            root: Some(&data),
            memory: counted.then_some(&memory),
            ..Load::default()
        };
        let changes = editor.changes_refreshing(&base, &all);
        let of = crate::pbix_struct::Stored::Part(part);
        let g = crate::pbix_struct::gather(&changes, &base, &editor, of, &ld).unwrap();
        (g, pool.stats().used - before)
    };
    let (whole, _) = gathered(false);
    // (a caller that does not write reads the values)
    assert!(whole.encoded.is_empty());
    assert!(whole.data.tables.iter().all(|t| t.columns.len() == 3));
    let (g, held) = gathered(true);
    let names: Vec<&str> = g.encoded.iter().map(|t| t.name()).collect();
    assert_eq!(names, ["A", "B"]);
    assert!(g.data.tables.iter().all(|t| t.columns.is_empty()));
    let files: usize = g.encoded.iter().map(|t| t.heap_bytes()).sum();
    assert!(files > 0);
    assert_eq!(held, files);
}

/// Two tables whose rows do not fit together under a limit are refreshed under it, one after the other.
#[test]
fn tables_that_do_not_fit_together_load_one_after_the_other() {
    let dir = TempDir::new("pbix-refresh-one-at-a-time");
    let (path, data, write) = two_large(&dir);
    let refresh = |tables: Value, limit: usize| {
        let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
        pool.set_limit(Some(limit));
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": path, "data_root": data}));
        s.preview.set_memory_pool(pool);
        let out = s.execute("model.refresh", &json!({"tables": tables, "full": true}));
        assert_eq!(pool.stats().used, 0);
        (out, pool.stats())
    };
    // the least that one table takes, about
    let mut limit = 4usize << 20;
    let one = loop {
        write(2);
        let (out, stats) = refresh(json!(["A"]), limit);
        match out {
            Ok(_) => break stats.peak,
            Err(e) => assert!(e.contains("over the memory limit"), "{e}"),
        }
        limit = limit * 9 / 8;
        assert!(limit < 1 << 30);
    };
    write(5);
    let (out, stats) = refresh(json!(["A", "B"]), limit * 5 / 4);
    let out = out.unwrap_or_else(|e| panic!("{one} for one table, {limit}: {e}"));
    assert_eq!(out["tables"].as_array().unwrap().len(), 2, "{out}");
    assert!(stats.peak <= limit * 5 / 4, "{stats:?}");
}

/// The large files of a save and of a refresh wait in a temporary file, not in memory: the tables are stored as they are
/// when it cannot be made, in less memory, and nothing stays of it. Who listens is told of each step.
#[test]
fn large_files_wait_on_the_disk_and_each_step_is_told() {
    use crate::Writing;
    use crate::preview::memory::TEST_SPILL_DIR;
    use crate::write_memory::SET_ASIDE;

    const ROWS: usize = 150_000;
    let dir = TempDir::new("pbix-aside");
    let (data, waits) = (dir.join("data"), dir.join("waits"));
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&waits).unwrap();
    let csv = data.join("lines.csv");
    let write = |k: usize| {
        let mut s = String::from("Id,Name,Amount\n");
        for i in 0..ROWS {
            s.push_str(&format!("{i},name {},{}\n", i * k, i * 7919 % 100_003));
        }
        std::fs::write(&csv, s).unwrap();
    };
    let m = format!(
        "let Source = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\", Encoding=65001]), \
         Promoted = Table.PromoteHeaders(Source, [PromoteAllScalars=true]), \
         Typed = Table.TransformColumnTypes(Promoted, {{{{\"Id\", Int64.Type}}, {{\"Name\", type text}}, {{\"Amount\", Int64.Type}}}}) in Typed",
        escape(&csv)
    );
    // the files of the table after a save and after a refresh, and the most memory each reserved
    let made = |to: &Path, name: &str| {
        TEST_SPILL_DIR.with(|d| *d.borrow_mut() = Some(to.to_path_buf()));
        let path = dir.join(name);
        let steps = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut out = Vec::new();
        write(1);
        for command in ["file.save_as", "model.refresh"] {
            let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
            pool.set_limit(Some(1 << 30));
            let mut s = Session::new();
            let params = if command == "file.save_as" {
                run(&mut s, "model.new", json!({"name": "Lines"}));
                let import = json!({"name": "Lines", "m": m, "data_root": data});
                run(&mut s, "table.import", import);
                // a file to save into, whose table is then replaced
                run(&mut s, "file.save_as", json!({"path": path}));
                write(3);
                run(
                    &mut s,
                    "partition.set",
                    json!({"table": "Lines", "expression": format!("{m} ")}),
                );
                json!({"path": path, "overwrite": true})
            } else {
                write(5);
                run(&mut s, "file.open", json!({"path": path, "data_root": data}));
                json!({})
            };
            s.preview.set_memory_pool(pool);
            let told = std::sync::Arc::clone(&steps);
            s.set_writing(move |now| {
                told.lock().unwrap().push(match now {
                    Writing::Loading(t) => format!("loading {t}"),
                    // (told by the clock)
                    Writing::Read(..) => return,
                    Writing::Table(t, rows) => format!("writing {t} {rows}"),
                    Writing::File => "file".to_string(),
                    now @ Writing::Drawing(..) => now.to_string(),
                });
            });
            SET_ASIDE.with(|b| b.set(0));
            run(&mut s, command, params);
            let on_disk = SET_ASIDE.with(std::cell::Cell::get);
            assert_eq!(on_disk > 0, *to == waits, "{command}: {on_disk} bytes");
            out.push((table_files(&path, "Lines"), pool.stats().peak));
            let steps = std::mem::take(&mut *steps.lock().unwrap());
            assert_eq!(
                steps,
                ["loading Lines", &format!("writing Lines {ROWS}"), "file"],
                "{command}"
            );
        }
        TEST_SPILL_DIR.with(|d| *d.borrow_mut() = None);
        out
    };
    let (aside, held) = (made(&waits, "aside.pbix"), made(&dir.join("none"), "held.pbix"));
    for ((files, peak), (same, more)) in aside.iter().zip(&held) {
        assert!(files == same && !files.is_empty());
        assert!(peak < more, "{peak} beside {more}");
    }
    assert_eq!(std::fs::read_dir(&waits).unwrap().count(), 0);
}

/// What a PBIX says the rows of a table were read by follows it through a rename: with another query since, it was named as older
/// than its model, and no more once it had another name (G1331).
#[test]
fn a_renamed_table_still_says_its_rows_are_older() {
    let dir = TempDir::new("pbix-refresh-renamed");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let m = "#table(type table [N = Int64.Type], {{1}, {2}})";
    run(&mut s, "table.import", json!({"name": "Log", "m": m}));
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbix")}));
    run(&mut s, "model.refresh", json!({}));
    let older = |s: &Session| -> Vec<String> {
        let of = crate::newest_rows::older(s).into_iter();
        of.map(|o| o.table).collect()
    };
    assert!(older(&s).is_empty());
    // (as another program, or an earlier version, leaves it)
    let t = &mut s.model.as_mut().unwrap().tables[0];
    t.partitions[0].expression = Some(m.replace("{2}", "{3}"));
    (s.dirty, s.revision) = (true, s.revision + 1);
    assert_eq!(older(&s), ["Log"]);
    run(
        &mut s,
        "table.rename",
        json!({"name": "Log", "new_name": "Journal"}),
    );
    assert_eq!(older(&s), ["Journal"]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(older(&s), ["Log"]);
}
