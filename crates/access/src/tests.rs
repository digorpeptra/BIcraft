//! Unit tests: the value decoders on bytes built here, and the databases of
//! `oracles/access-fixtures/make-fixtures.ps1` (`tests/data`) against the rows the script wrote
//! next to them (`items.tsv`).

use crate::row::{date_time, text};
use crate::{Caps, ColumnType, Database, Error, Format, ObjectKind, Value};

#[test]
fn compressed_text_switches_between_one_and_two_bytes_per_character() {
    // "ab", then two-byte "Ω" (U+03A9), then "c"
    let bytes = [0xFF, 0xFE, b'a', b'b', 0x00, 0xA9, 0x03, 0x00, b'c'];
    assert_eq!(text(&bytes), "abΩc");
    // without the marker: UTF-16LE
    assert_eq!(text(&[b'h', 0, b'i', 0]), "hi");
}

#[test]
fn a_negative_date_keeps_its_fraction_as_the_time_of_day() {
    // -1.25: the day before 1899-12-30, at 06:00
    assert_eq!(date_time(-1.25), Value::DateTime(-86_400_000 + 6 * 3_600_000));
    assert_eq!(date_time(1.5), Value::DateTime(86_400_000 + 12 * 3_600_000));
    assert!(matches!(date_time(f64::NAN), Value::Error(_)));
}

fn fixture(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// A value as the fixture script writes it (`Format-Cell`).
fn cell(v: &Value) -> String {
    fn scaled(magnitude: u128, scale: u32, negative: bool) -> String {
        let p = 10u128.pow(scale);
        let mut s = format!("{}", magnitude / p);
        let frac = format!("{:0w$}", magnitude % p, w = scale as usize);
        let frac = frac.trim_end_matches('0');
        if !frac.is_empty() {
            s = format!("{s}.{frac}");
        }
        if negative && magnitude != 0 {
            format!("-{s}")
        } else {
            s
        }
    }
    match v {
        Value::Null => "\\N".into(),
        Value::Bool(b) => b.to_string(),
        Value::Byte(b) => b.to_string(),
        Value::Int16(i) => i.to_string(),
        Value::Int32(i) => i.to_string(),
        Value::Int64(i) => i.to_string(),
        Value::Single(x) => f64::from(*x).to_string(),
        Value::Double(x) => x.to_string(),
        Value::Currency(c) => scaled(c.unsigned_abs().into(), 4, *c < 0),
        Value::Decimal {
            magnitude,
            scale,
            negative,
        } => scaled(*magnitude, u32::from(*scale), *negative),
        Value::DateTime(ms) => {
            let base = jiff::civil::date(1899, 12, 30).at(0, 0, 0, 0);
            let at = base.checked_add(jiff::Span::new().milliseconds(*ms)).unwrap();
            at.strftime("%Y-%m-%dT%H:%M:%S").to_string()
        }
        Value::Guid(g) => {
            let h: Vec<String> = g.iter().map(|b| format!("{b:02X}")).collect();
            format!(
                "{{{}-{}-{}-{}-{}}}",
                h[..4].concat(),
                h[4..6].concat(),
                h[6..8].concat(),
                h[8..10].concat(),
                h[10..].concat()
            )
        }
        Value::Text(t) => t.clone(),
        other => format!("{other:?}"),
    }
}

/// Table Items gives the rows the script inserted, in order, without the deleted row 11, with
/// the long memos whole.
fn items_match_the_script(file: &str) {
    let bytes = fixture(file);
    let db = Database::open(&bytes, &Caps::default()).unwrap();
    let table = db.table("Items").unwrap();
    let tsv = String::from_utf8(fixture("items.tsv")).unwrap();
    let mut lines = tsv.lines();
    let header: Vec<&str> = lines.next().unwrap().split('\t').collect();
    let names: Vec<&str> = table.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, header);
    let expected: Vec<Vec<&str>> = lines.map(|l| l.split('\t').collect()).collect();
    assert_eq!(table.rows.len(), expected.len(), "{file}: row count");
    for (row, want) in table.rows.iter().zip(&expected) {
        let got: Vec<String> = row.iter().map(cell).collect();
        assert_eq!(got, *want, "{file}: row {}", want[0]);
    }
    // the deleted row is not read
    assert!(table.rows.iter().all(|r| r[0] != Value::Int32(11)));
    // the long memos (over a page) are whole
    let notes = |id: i32| match &table.rows.iter().find(|r| r[0] == Value::Int32(id)).unwrap()[3] {
        Value::Text(t) => t.chars().count(),
        other => panic!("{other:?}"),
    };
    assert!(notes(2) >= 9000, "{file}: memo of row 2");
    assert_eq!(notes(7), 2999, "{file}: memo of row 7");
}

#[test]
fn an_accdb_file_gives_the_rows_the_script_inserted() {
    items_match_the_script("items.accdb");
}

#[test]
fn an_mdb_file_gives_the_rows_the_script_inserted() {
    items_match_the_script("items.mdb");
}

#[test]
fn the_catalog_lists_user_tables_then_queries() {
    for (file, format) in [("items.accdb", Format::Ace(2)), ("items.mdb", Format::Jet4)] {
        let bytes = fixture(file);
        let db = Database::open(&bytes, &Caps::default()).unwrap();
        assert_eq!(db.format(), format);
        let objects = db.objects().unwrap();
        let listed: Vec<(&str, ObjectKind)> = objects.iter().map(|o| (o.name.as_str(), o.kind)).collect();
        let mut want = vec![
            ("Blobs", ObjectKind::Table),
            ("Codes", ObjectKind::Table),
            ("Empty", ObjectKind::Table),
        ];
        if file.ends_with(".accdb") {
            want.push(("Files", ObjectKind::Table));
        }
        want.push(("Items", ObjectKind::Table));
        for q in [
            "BigItems",
            "ByCode",
            "CodesAndItems",
            "CodeTitles",
            "CountByFlag",
            "DropNothing",
            "Flags",
            "LikeItems",
            "TopPrices",
        ] {
            want.push((q, ObjectKind::Query));
        }
        assert_eq!(listed, want, "{file}");
        assert!(db.table("Empty").unwrap().rows.is_empty());
    }
}

#[test]
fn ole_and_attachment_columns_are_reported_not_guessed() {
    let bytes = fixture("items.accdb");
    let db = Database::open(&bytes, &Caps::default()).unwrap();
    let blobs = db.table("Blobs").unwrap();
    assert_eq!(blobs.columns[1].ty, ColumnType::Ole);
    assert!(matches!(&blobs.rows[0][1], Value::Error(m) if m.contains("OLE Object")));
    let files = db.table("Files").unwrap();
    assert_eq!(files.columns[1].ty, ColumnType::Complex);
    assert_eq!(files.rows[0][0], Value::Text("no file".into()));
    assert!(matches!(&files.rows[0][1], Value::Error(m) if m.contains("Attachment")));
}

#[test]
fn encrypted_and_password_files_are_refused() {
    for file in ["encrypted.mdb", "password.accdb"] {
        let bytes = fixture(file);
        let r = Database::open(&bytes, &Caps::default());
        assert!(
            matches!(&r, Err(Error::Unsupported(m)) if m.contains("encrypted")),
            "{file}"
        );
    }
}

#[test]
fn caps_stop_a_large_read() {
    let bytes = fixture("items.mdb");
    let small = |max_rows, max_value_bytes| Caps {
        max_rows,
        max_value_bytes,
        max_total_bytes: 1 << 30,
    };
    let db = Database::open(&bytes, &small(100, 1 << 20)).unwrap();
    assert!(matches!(db.table("Items"), Err(Error::Limit(_))));
    let db = Database::open(&bytes, &small(1000, 1000)).unwrap();
    assert!(matches!(db.table("Items"), Err(Error::Limit(_))));
}

/// The rows of `items.tsv` as maps from column name to the cell the script wrote.
fn script_items() -> Vec<std::collections::HashMap<String, String>> {
    let tsv = String::from_utf8(fixture("items.tsv")).unwrap();
    let mut lines = tsv.lines();
    let header: Vec<String> = lines.next().unwrap().split('\t').map(String::from).collect();
    lines
        .map(|l| {
            header
                .iter()
                .cloned()
                .zip(l.split('\t').map(String::from))
                .collect()
        })
        .collect()
}

/// The script's table Codes: its codes, each titled `Title of <code>`.
const CODES: [&str; 5] = ["C1", "C2", "C5", "C12", "C999"];

/// Runs a saved query: its column names and its rows as the script writes cells.
fn run(file: &str, query: &str) -> (Vec<String>, Vec<Vec<String>>) {
    let bytes = fixture(file);
    let db = Database::open(&bytes, &Caps::default()).unwrap();
    let t = db.table(query).unwrap_or_else(|e| panic!("{file} {query}: {e}"));
    let names = t.columns.iter().map(|c| c.name.clone()).collect();
    (
        names,
        t.rows.iter().map(|r| r.iter().map(cell).collect()).collect(),
    )
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn simple_saved_queries_give_the_rows_the_script_predicts() {
    let items = script_items();
    let pick = |r: &std::collections::HashMap<String, String>, cols: &[&str]| -> Vec<String> {
        cols.iter().map(|c| r[*c].clone()).collect()
    };
    for file in ["items.accdb", "items.mdb"] {
        // one table, WHERE with a number, in the table's order
        let want: Vec<Vec<String>> = items
            .iter()
            .filter(|r| r["Big"].parse::<i64>().unwrap() > 1_000_000)
            .map(|r| pick(r, &["ID", "Label"]))
            .collect();
        assert!(!want.is_empty());
        assert_eq!(run(file, "BigItems"), (strs(&["ID", "Label"]), want), "{file}");

        // an inner join through aliases, with an alias, ordered by ID
        let mut want: Vec<Vec<String>> = items
            .iter()
            .filter(|r| CODES.contains(&r["Code"].as_str()))
            .map(|r| vec![r["ID"].clone(), format!("Title of {}", r["Code"])])
            .collect();
        want.sort_by_key(|r| r[0].parse::<i64>().unwrap());
        assert_eq!(
            run(file, "CodeTitles"),
            (strs(&["ID", "CodeTitle"]), want),
            "{file}"
        );

        // a left join keeps the code no item has; ORDER BY DESC on text
        let mut want: Vec<Vec<String>> = CODES
            .iter()
            .flat_map(|code| {
                let labels: Vec<String> = items
                    .iter()
                    .filter(|r| r["Code"] == *code)
                    .map(|r| r["Label"].clone())
                    .collect();
                if labels.is_empty() {
                    vec![vec![code.to_string(), "\\N".to_string()]]
                } else {
                    labels.into_iter().map(|l| vec![code.to_string(), l]).collect()
                }
            })
            .collect();
        want.sort_by(|a, b| b[0].to_lowercase().cmp(&a[0].to_lowercase()));
        assert_eq!(want.first().map(|r| r[1].as_str()), Some("\\N"));
        assert_eq!(
            run(file, "CodesAndItems"),
            (strs(&["Code", "Label"]), want),
            "{file}"
        );

        // LIKE with a range and `*`, OR, NOT ... IS NULL
        let want: Vec<Vec<String>> = items
            .iter()
            .filter(|r| {
                let l = &r["Label"];
                let range = l.starts_with("Item 1")
                    && l.chars().nth(6).is_some_and(|c| ('0'..='2').contains(&c))
                    && l.chars().nth(7) == Some('5');
                (range || l.to_lowercase().contains("mega")) && r["Code"] != "\\N"
            })
            .map(|r| pick(r, &["ID", "Label"]))
            .collect();
        assert_eq!(want.len(), 3, "the script's data has three such rows");
        assert_eq!(run(file, "LikeItems"), (strs(&["ID", "Name"]), want), "{file}");

        // TOP 3 by price, highest first, of the active rows with a date
        let mut want: Vec<&std::collections::HashMap<String, String>> = items
            .iter()
            .filter(|r| r["Active"] == "true" && r["Stamp"] != "\\N")
            .collect();
        want.sort_by(|a, b| {
            let p = |r: &std::collections::HashMap<String, String>| r["Price"].parse::<f64>().unwrap();
            p(b).total_cmp(&p(a))
        });
        let want: Vec<Vec<String>> = want.iter().take(3).map(|r| pick(r, &["ID", "Price"])).collect();
        assert_eq!(run(file, "TopPrices"), (strs(&["ID", "Cost"]), want), "{file}");

        // DISTINCT, ordered: Yes (-1) sorts before No (0)
        let want = vec![strs(&["true"]), strs(&["false"])];
        assert_eq!(run(file, "Flags"), (strs(&["Active"]), want), "{file}");
    }
}

#[test]
fn saved_queries_keep_their_columns_types_and_sql() {
    let bytes = fixture("items.accdb");
    let db = Database::open(&bytes, &Caps::default()).unwrap();
    let t = db.table("TopPrices").unwrap();
    let types: Vec<ColumnType> = t.columns.iter().map(|c| c.ty).collect();
    assert_eq!(types, [ColumnType::Int32, ColumnType::Currency]);
    let objects = db.objects().unwrap();
    let sql = |name: &str| db.query_sql(objects.iter().find(|o| o.name == name).unwrap());
    // the SQL the script wrote, rebuilt
    assert_eq!(
        sql("CodeTitles").unwrap(),
        "SELECT i.ID, c.Title AS CodeTitle FROM Items AS i INNER JOIN Codes AS c ON i.Code = c.Code ORDER BY i.ID;"
    );
    assert_eq!(
        sql("TopPrices").unwrap(),
        "SELECT TOP 3 ID, Price AS Cost FROM Items WHERE Active = True AND Stamp IS NOT NULL ORDER BY Price DESC;"
    );
    assert!(matches!(sql("DropNothing"), Err(Error::Unsupported(m)) if m.contains("delete query")));
}

#[test]
fn unsupported_saved_queries_say_why_and_show_their_sql() {
    for file in ["items.accdb", "items.mdb"] {
        let bytes = fixture(file);
        let db = Database::open(&bytes, &Caps::default()).unwrap();
        let Err(Error::Unsupported(m)) = db.table("CountByFlag") else {
            panic!("{file}: CountByFlag runs");
        };
        assert!(m.contains("`CountByFlag`") && m.contains("GROUP BY"), "{m}");
        assert!(
            m.contains("SELECT Active, Count(*) AS N FROM Items GROUP BY Active;"),
            "{m}"
        );
        let Err(Error::Unsupported(m)) = db.table("DropNothing") else {
            panic!("{file}: DropNothing runs");
        };
        assert!(m.contains("`DropNothing`") && m.contains("delete query"), "{m}");
    }
}

/// Every saved query BIcraft runs gives the rows the Access database engine gave the fixture
/// script (`queries.tsv`): in the engine's order when the query has an `ORDER BY` (nulls first
/// ascending, ties broken by the next item), as the same set of rows otherwise.
#[test]
fn saved_queries_give_the_rows_the_access_engine_gave() {
    let tsv = String::from_utf8(fixture("queries.tsv")).unwrap();
    let mut answers: Vec<(String, Vec<String>, Vec<Vec<String>>)> = Vec::new();
    for line in tsv.lines() {
        if let Some(head) = line.strip_prefix("# ") {
            let mut parts = head.split('\t').map(String::from);
            let name = parts.next().unwrap();
            answers.push((name, parts.collect(), Vec::new()));
        } else {
            answers
                .last_mut()
                .unwrap()
                .2
                .push(line.split('\t').map(String::from).collect());
        }
    }
    assert_eq!(answers.len(), 7);
    for file in ["items.accdb", "items.mdb"] {
        for (query, columns, rows) in &answers {
            let (got_columns, mut got) = run(file, query);
            assert_eq!(&got_columns, columns, "{file} {query}");
            let mut want = rows.clone();
            if !["BigItems", "LikeItems"].contains(&query.as_str()) {
                assert_eq!(got, want, "{file} {query}");
            } else {
                // no ORDER BY: Access promises no order
                got.sort();
                want.sort();
                assert_eq!(got, want, "{file} {query}");
            }
        }
    }
}
