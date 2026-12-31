//! The shapes public data files have and made-up ones had not (docs/formats/data-sources.md, *Shapes of
//! real files*), each in a file made here.

use super::navigate::{Listed, NavKind, NavOptions, list};
use crate::tempdir::TempDir;
use crate::{CellValue, DataType, DoubtKind, SourceOptions, TableData};

/// `bytes` as the file `name`, listed, and the rows of each item that loads.
fn listed(name: &str, bytes: &[u8]) -> (Listed, Vec<TableData>) {
    let dir = TempDir::new("real_shapes");
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    let o = SourceOptions {
        file_roots: vec![dir.path().to_path_buf()],
        culture: Some("en-US".into()),
        ..SourceOptions::default()
    };
    let path = path.to_str().unwrap();
    let kind = NavKind::from_extension(path).expect("a kind");
    let l = list(kind, path, &o, &NavOptions::default()).unwrap();
    let ok = l.items.iter().filter(|i| i.error.is_none());
    let tables = ok
        .map(|i| super::load_m_with(&i.m, &o).unwrap_or_else(|e| panic!("{e}\n{}", i.m)))
        .collect();
    (l, tables)
}

fn names(t: &TableData) -> Vec<&str> {
    t.columns().iter().map(|c| c.name.as_str()).collect()
}

fn blanks(t: &TableData, column: &str) -> usize {
    let c = t.column(column).unwrap();
    c.values.iter().filter(|v| matches!(v, CellValue::Null)).count()
}

fn kinds(l: &Listed, column: &str) -> Vec<DoubtKind> {
    let of = l.doubts.iter().filter(|(_, d)| d.column == column);
    of.map(|(_, d)| d.kind).collect()
}

/// A file of a column `id`, then `column` whose rows are `values`.
fn csv(column: &str, values: impl Iterator<Item = String>) -> Vec<u8> {
    let mut out = format!("id,{column}\n");
    for (i, v) in values.enumerate() {
        out.push_str(&format!("r{i},{v}\n"));
    }
    out.into_bytes()
}

#[test]
fn codes_that_start_as_numbers_keep_their_texts() {
    let codes = (0..900).map(|i| {
        if i < 600 {
            format!("{}", i + 1)
        } else {
            "2A".into()
        }
    });
    let (l, t) = listed("departments.csv", &csv("code", codes));
    assert_eq!(t[0].column("code").unwrap().data_type, DataType::String);
    assert_eq!(blanks(&t[0], "code"), 0);
    assert!(kinds(&l, "code").is_empty(), "{:?}", l.doubts);
    // a mark for a missing number leaves the numbers, and is told
    let marks = (0..900).map(|i| if i == 700 { "n/a".into() } else { format!("{i}") });
    let (l, t) = listed("measure.csv", &csv("v", marks));
    assert_eq!(t[0].column("v").unwrap().data_type, DataType::Int64);
    assert_eq!(kinds(&l, "v"), [DoubtKind::Unread]);
}

#[test]
fn a_column_blank_at_first_gets_the_type_of_its_later_values() {
    let late = (0..900).map(|i| if i < 500 { String::new() } else { format!("{i}.5") });
    let (_, t) = listed("tested.csv", &csv("tests", late));
    let c = t[0].column("tests").unwrap();
    assert_eq!(c.data_type, DataType::Double);
    assert_eq!(c.values.last(), Some(&CellValue::Real(899.5)));
}

#[test]
fn whole_numbers_followed_by_decimals_are_not_rounded() {
    let v = (0..900).map(|i| {
        if i < 500 {
            format!("{i}")
        } else {
            format!("{i}.25")
        }
    });
    let (_, t) = listed("rain.csv", &csv("mm", v));
    assert_eq!(
        t[0].column("mm").unwrap().values.last(),
        Some(&CellValue::Real(899.25))
    );
}

#[test]
fn zeros_lost_in_front_of_a_code_are_told() {
    let (l, _) = listed("towns.csv", b"code,n\n01001,4\n2002,5\n");
    assert_eq!(kinds(&l, "code"), [DoubtKind::Zeros]);
    assert!(kinds(&l, "n").is_empty());
    // codes of one width stay texts: nothing is lost, and nothing told
    let (l, t) = listed("towns.csv", b"code,n\n01001,4\n01002,5\n");
    assert_eq!(
        t[0].column("code").unwrap().values,
        [CellValue::Text("01001".into()), CellValue::Text("01002".into())]
    );
    assert!(kinds(&l, "code").is_empty());
    // JSON writes numbers without quotes: a text of digits after a zero is a code
    let (_, t) = listed(
        "towns.json",
        br#"[{"code": "01", "n": 1}, {"code": "02", "n": 2}]"#,
    );
    assert_eq!(
        t[0].column("code").unwrap().values,
        [CellValue::Text("01".into()), CellValue::Text("02".into())]
    );
}

#[test]
fn a_first_row_with_years_is_headers() {
    let (_, t) = listed(
        "wide.csv",
        b"Country,Code,2019,2020,2021\nFrance,FR,1.5,2,3\nSpain,ES,4,5,6\n",
    );
    assert_eq!(names(&t[0]), ["Country", "Code", "2019", "2020", "2021"]);
    assert_eq!(t[0].column("2020").unwrap().data_type, DataType::Int64);
    // numbers that are not years in order are a row
    let (_, t) = listed("rows.csv", b"France,12,2020,7\nSpain,13,2020,8\n");
    assert_eq!(t[0].row_count(), 2);
}

#[test]
fn json_records_without_the_same_fields_load() {
    let (_, t) = listed(
        "airports.json",
        br#"[{"iata": "AAA", "lon": 1.5}, {"iata": "BBB", "size": "large"}, {"iata": "CCC", "lon": 2}]"#,
    );
    assert_eq!(names(&t[0]), ["iata", "lon", "size"]);
    assert_eq!((blanks(&t[0], "lon"), blanks(&t[0], "size")), (1, 2));
}

#[test]
fn json_records_inside_records_are_columns_and_lists_are_left_out() {
    let (l, t) = listed(
        "places.geojson",
        br#"{"type": "FeatureCollection", "features": [
            {"type": "Feature", "properties": {"name": "A", "geo": {"lat": 1.5}}, "geometry": {"type": "Point", "coordinates": [1, 2]}},
            {"type": "Feature", "properties": {"name": "B", "geo": null}, "geometry": null}]}"#,
    );
    let features = l.items.iter().position(|i| i.name == "features").unwrap();
    assert_eq!(l.items[features].error, None);
    let t = t.iter().find(|t| t.column("geometry.type").is_some()).unwrap();
    assert_eq!(
        names(t),
        ["type", "properties.name", "properties.geo.lat", "geometry.type"]
    );
    assert_eq!(blanks(t, "properties.geo.lat"), 1);
    // what is left out is told
    assert_eq!(kinds(&l, "geometry.coordinates"), [DoubtKind::Nested]);
}

#[test]
fn a_json_record_of_records_is_one_table() {
    let towns: Vec<String> = (0..60)
        .map(|i| format!(r#""{i}": {{"name": "T{i}", "pop": {}}}"#, i * 10))
        .collect();
    let (l, t) = listed("towns.json", format!("{{{}}}", towns.join(",")).as_bytes());
    assert_eq!(l.items.len(), 1);
    assert_eq!(names(&t[0]), ["Name", "Value.name", "pop"]);
    assert_eq!(t[0].row_count(), 60);
}

#[test]
fn json_rows_as_lists_take_the_names_beside_them() {
    let (_, t) = listed(
        "split.json",
        br#"{"columns": ["key", "n"], "data": [["a", 1], ["b", null]]}"#,
    );
    let t = t.iter().find(|t| t.column("key").is_some()).unwrap();
    assert_eq!((names(t), t.row_count()), (vec!["key", "n"], 2));
}

#[test]
fn a_file_of_one_json_record_per_line_is_a_table() {
    let lines = b"{\"id\": 1, \"name\": \"a\"}\n{\"id\": 2, \"geo\": {\"city\": \"x\"}}\n";
    for name in ["export.jsonl", "export.json"] {
        let (_, t) = listed(name, lines);
        assert_eq!(names(&t[0]), ["id", "name", "geo.city"]);
        assert_eq!(t[0].row_count(), 2);
    }
}

/// A gzip member that stores `bytes` as they are.
fn gzip(bytes: &[u8]) -> Vec<u8> {
    let len = bytes.len() as u16;
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255, 1];
    out.extend(len.to_le_bytes());
    out.extend((!len).to_le_bytes());
    out.extend(bytes);
    out.extend([0; 8]);
    out
}

#[test]
fn a_file_compressed_with_gzip_is_read_as_the_file_in_it() {
    // written in two members, as a file one appends to is
    let mut bytes = gzip(b"day,rain\n2024-01-05,1.5\n");
    bytes.extend(gzip(b"2024-01-06,2\n"));
    let (l, t) = listed("station.csv.gz", &bytes);
    assert_eq!(l.items[0].name, "station");
    assert_eq!(t[0].column("day").unwrap().data_type, DataType::DateTime);
    assert_eq!(t[0].row_count(), 2);
}

#[test]
fn lines_above_the_table_are_left_out_and_told() {
    let (l, t) = listed(
        "stats.csv",
        b"Population by region\nSource: an office, 2024\n\ncode,region,value\n1,North,2.5\n2,South,3\n3,East,4\n4,West,5\n",
    );
    assert_eq!(names(&t[0]), ["code", "region", "value"]);
    assert_eq!(t[0].row_count(), 4);
    assert_eq!((l.doubts[0].1.kind, l.doubts[0].1.count), (DoubtKind::Skipped, 3));
    let (l, t) = listed("excel.csv", b"sep=;\r\na;b\r\n1;2\r\n");
    assert_eq!((names(&t[0]), t[0].row_count()), (vec!["a", "b"], 1));
    assert!(l.doubts.is_empty(), "{:?}", l.doubts);
}

#[test]
fn a_table_cut_by_spaces_has_its_columns() {
    let (_, t) = listed(
        "buoy.dat",
        b"year  jan   feb\n1950  23.1  -4.25\n1951   3.5  24\n",
    );
    assert_eq!(names(&t[0]), ["year", "jan", "feb"]);
    assert_eq!(
        t[0].column("feb").unwrap().values,
        [CellValue::Real(-4.25), CellValue::Real(24.0)]
    );
    // a line that starts with a space would have a field more: no name on another's values
    let (_, t) = listed("buoy.dat", b" year  jan\n1950  23.1\n1951   3.5\n");
    assert_eq!(t[0].columns().len(), 1);
}

#[test]
fn a_header_shorter_than_the_rows_loses_no_field() {
    let (l, t) = listed("rows.csv", b"x;y\n1;2;3\n4;5;6\n7;8;9\n");
    assert_eq!((t[0].row_count(), t[0].columns().len()), (3, 3));
    assert!(l.doubts.is_empty(), "{:?}", l.doubts);
}

#[test]
fn names_that_differ_by_their_case_load() {
    let (_, t) = listed("case.csv", b"ID,id,v\n1,2,3\n");
    assert_eq!(names(&t[0]), ["ID", "id_1", "v"]);
    let (_, t) = listed("case.json", br#"[{"ID": 1, "id": {"x": 2}}]"#);
    assert_eq!(names(&t[0]), ["ID", "id_1.x"]);
}

#[test]
fn a_file_lined_up_with_spaces_keeps_its_first_line() {
    let (_, t) = listed(
        "stations.txt",
        b"AB0001  17.1  NORTH PIER\nAB0002  18.0  OLD MILL\n",
    );
    assert_eq!(t[0].row_count(), 2);
}

#[test]
fn later_json_records_correct_the_types_of_the_first_ones() {
    let records: Vec<String> = (0..600)
        .map(|i| match i {
            0..400 => format!(
                r#"{{"code": "{0}", "zip": "{0}", "n": {i}, "late": null, "ok": null}}"#,
                i + 100
            ),
            _ => format!(r#"{{"code": "2A{i}", "zip": "0{i}", "n": {i}.5, "late": {i}, "ok": true}}"#),
        })
        .collect();
    let (_, t) = listed("codes.json", format!("[{}]", records.join(",")).as_bytes());
    let last = |c: &str| t[0].column(c).unwrap().values.last().cloned();
    assert_eq!(last("code"), Some(CellValue::Text("2A599".into())));
    assert_eq!(last("zip"), Some(CellValue::Text("0599".into())));
    assert_eq!(last("n"), Some(CellValue::Real(599.5)));
    assert_eq!(last("late"), Some(CellValue::Int(599)));
    assert_eq!(last("ok"), Some(CellValue::Bool(true)));
}

/// The rows of the item's query whose marks for a missing value are blank.
fn blanked(name: &str, bytes: &[u8], culture: &str) -> (Listed, TableData, Option<TableData>) {
    let dir = TempDir::new("real_shapes");
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    let o = SourceOptions {
        file_roots: vec![dir.path().to_path_buf()],
        culture: Some(culture.into()),
        ..SourceOptions::default()
    };
    let path = path.to_str().unwrap();
    let kind = NavKind::from_extension(path).expect("a kind");
    let l = list(kind, path, &o, &NavOptions::default()).unwrap();
    assert_eq!(l.items[0].error, None);
    let load = |m: &str| super::load_m_with(m, &o).unwrap_or_else(|e| panic!("{e}\n{m}"));
    let plain = load(&l.items[0].m);
    let blank = l.blanked.first().map(|(_, b)| load(&b.m));
    (l, plain, blank)
}

#[test]
fn marks_for_a_missing_number_are_told_and_can_be_made_blank() {
    let file = b"day,rain,wind,code,town\n2024-01-05,NA,1.5,01,-\n2024-01-06,2,..,NA,Lyon\n-,3,4.5,02,Nice\n";
    let (l, plain, blank) = blanked("rain.csv", file, "en-US");
    // nothing is changed without a word: the texts are there
    for c in ["day", "rain", "wind", "code", "town"] {
        assert_eq!(plain.column(c).unwrap().data_type, DataType::String, "{c}");
        assert_eq!(blanks(&plain, c), 0, "{c}");
    }
    for c in ["day", "rain", "wind"] {
        assert_eq!(kinds(&l, c), [DoubtKind::Marks], "{c}");
    }
    // codes that lose their zeros and words are no numbers
    assert!(kinds(&l, "code").is_empty() && kinds(&l, "town").is_empty());
    let t = blank.unwrap();
    let types: Vec<DataType> = t.columns().iter().map(|c| c.data_type).collect();
    use DataType::{DateTime, Double, Int64, String as Text};
    assert_eq!(types, [DateTime, Int64, Double, Text, Text]);
    assert_eq!(
        t.column("rain").unwrap().values,
        [CellValue::Null, CellValue::Int(2), CellValue::Int(3)]
    );
    assert_eq!(
        (blanks(&t, "day"), blanks(&t, "wind"), blanks(&t, "town")),
        (1, 1, 0)
    );
    assert!(l.blanked[0].1.doubts.is_empty(), "{:?}", l.blanked[0].1.doubts);
}

#[test]
fn marks_after_or_before_the_first_rows_are_made_blank_too() {
    // marks only in the first rows, numbers later
    let late = (0..900).map(|i| if i < 400 { "n/a".into() } else { format!("{i}.5") });
    let (l, plain, blank) = blanked("late.csv", &csv("v", late), "en-US");
    assert_eq!(plain.column("v").unwrap().data_type, DataType::String);
    assert_eq!(kinds(&l, "v"), [DoubtKind::Marks]);
    let t = blank.unwrap();
    assert_eq!(t.column("v").unwrap().data_type, DataType::Double);
    assert_eq!(blanks(&t, "v"), 400);
    // a text that is no mark, later: nothing would say what became of it
    let words = (0..900).map(|i| match i {
        3 => "-".into(),
        700 => "closed".into(),
        _ => format!("{i}"),
    });
    let (l, plain, blank) = blanked("words.csv", &csv("v", words), "en-US");
    assert_eq!(
        plain.column("v").unwrap().values[700],
        CellValue::Text("closed".into())
    );
    assert!(blank.is_none() && l.doubts.is_empty(), "{:?}", l.doubts);
}

#[test]
fn marks_in_a_sheet_and_in_json_are_told() {
    let rows: String = (2..40)
        .map(|r| match r {
            5 => format!("<row r=\"{r}\"><c r=\"A{r}\"><v>{r}</v></c><c r=\"B{r}\" t=\"inlineStr\"><is><t>NA</t></is></c></row>"),
            _ => format!("<row r=\"{r}\"><c r=\"A{r}\"><v>{r}</v></c><c r=\"B{r}\"><v>{r}.5</v></c></row>"),
        })
        .collect();
    let head = "<row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>id</t></is></c><c r=\"B1\" t=\"inlineStr\"><is><t>v</t></is></c></row>";
    let book = super::tests_navigate::workbook(&[("S", format!("{head}{rows}"))]);
    for culture in ["en-US", "fr-FR"] {
        let (l, _, blank) = blanked("m.xlsx", &book, culture);
        assert_eq!(kinds(&l, "v"), [DoubtKind::Marks], "{culture}");
        let t = blank.unwrap();
        assert_eq!(t.column("v").unwrap().data_type, DataType::Double);
        assert_eq!(t.column("v").unwrap().values[0], CellValue::Real(2.5));
        assert_eq!(blanks(&t, "v"), 1);
    }
    let json = br#"[{"k": "a", "v": 1.5}, {"k": "b", "v": "NaN"}, {"k": "c", "v": 2}]"#;
    let (l, _, blank) = blanked("m.json", json, "en-US");
    assert_eq!(kinds(&l, "v"), [DoubtKind::Marks]);
    assert_eq!(
        blank.unwrap().column("v").unwrap().values[2],
        CellValue::Real(2.0)
    );
}

/// A text among a sheet's later numbers is read in the culture of the type step, unlike the numbers, which
/// have none: the query that makes the marks blank lost `7.5` in French without a word.
#[test]
fn a_sheets_later_text_that_is_no_number_of_the_culture_is_not_lost() {
    let row = |r: usize| match r {
        5 => format!("<row r=\"{r}\"><c r=\"A{r}\" t=\"inlineStr\"><is><t>NA</t></is></c></row>"),
        400 => format!("<row r=\"{r}\"><c r=\"A{r}\" t=\"inlineStr\"><is><t>7.5</t></is></c></row>"),
        _ => format!("<row r=\"{r}\"><c r=\"A{r}\"><v>{r}.25</v></c></row>"),
    };
    let rows: String = (2..500).map(row).collect();
    let head = "<row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>v</t></is></c></row>";
    let book = super::tests_navigate::workbook(&[("S", format!("{head}{rows}"))]);
    for (culture, reads) in [("en-US", true), ("fr-FR", false)] {
        let (_, plain, blank) = blanked("later.xlsx", &book, culture);
        assert_eq!(blanks(&plain, "v"), 0, "{culture}");
        assert_eq!(blank.is_some(), reads, "{culture}");
        assert!(blank.is_none_or(|t| blanks(&t, "v") == 1), "{culture}");
    }
}

#[test]
fn a_sheets_later_decimals_are_not_rounded() {
    let row = |r: usize| {
        let v = if r < 7_000 {
            format!("{r}")
        } else {
            format!("{r}.25")
        };
        format!("<row r=\"{r}\"><c r=\"A{r}\"><v>{v}</v></c><c r=\"B{r}\"><v>{r}</v></c></row>")
    };
    let rows: String = (2..7_050).map(row).collect();
    let head = "<row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>v</t></is></c><c r=\"B1\" t=\"inlineStr\"><is><t>n</t></is></c></row>";
    let book = super::tests_navigate::workbook(&[("S", format!("{head}{rows}"))]);
    let (_, t, _) = blanked("late.xlsx", &book, "en-US");
    assert_eq!(
        t.column("v").unwrap().values.last(),
        Some(&CellValue::Real(7_049.25))
    );
    assert_eq!(t.column("n").unwrap().data_type, DataType::Int64);
}

#[test]
fn percentages_and_spaces_between_thousands_are_numbers() {
    let file = "a;b;c;d\n12,5 %;1 234,5;\u{2212}5;1\u{a0}234 €\n3 %;12;7;5 €\n-;12\u{a0}000\u{a0}000;8;6 €\n";
    let (l, plain, blank) = blanked("f.csv", file.as_bytes(), "fr-FR");
    assert_eq!(kinds(&l, "a"), [DoubtKind::Marks]);
    let b = plain.column("b").unwrap();
    assert_eq!(
        b.values,
        [
            CellValue::Real(1234.5),
            CellValue::Real(12.0),
            CellValue::Real(12_000_000.0)
        ]
    );
    assert_eq!(plain.column("c").unwrap().values[0], CellValue::Int(-5));
    assert_eq!(
        plain.column("d").unwrap().values[0],
        CellValue::Decimal(12_340_000)
    );
    let t = blank.unwrap();
    assert_eq!(t.column("a").unwrap().values[0], CellValue::Real(0.125));
    assert_eq!(t.date_kind(0), Some(crate::DateKind::Percentage));
    // later rows where the spaces are not between thousands: phone numbers, not numbers
    let phones = (0..900).map(|i| {
        if i < 500 {
            "1 234".into()
        } else {
            "01 23 45".to_string()
        }
    });
    let (_, plain, _) = blanked("p.csv", &csv("v", phones), "fr-FR");
    assert_eq!(
        plain.column("v").unwrap().values[600],
        CellValue::Text("01 23 45".into())
    );
}

#[test]
fn a_file_of_fixed_width_has_its_columns() {
    let places = ["NORTH PIER", "OLD MILL", "BAY", "LONG VALLEY", "ST JOHN'S WOOD"];
    let line = |i: usize| {
        format!(
            "AB{i:05} {:>8.4} {:>7.1}  {:<16} {}\n",
            (i % 90) as f64 - 45.5,
            i as f64 / 3.0,
            places[i % 5],
            i % 7
        )
    };
    // the 9,000 lines are more than the first bytes looked at
    let text: String = (0..9_000).map(line).collect();
    let (l, t) = listed("stations.txt", text.as_bytes());
    assert_eq!((t[0].columns().len(), t[0].row_count()), (5, 9_000));
    assert_eq!(l.doubts[0].1.kind, DoubtKind::Cut);
    let value = |c: &str, r: usize| t[0].column(c).unwrap().values[r].clone();
    assert_eq!(value("Column1", 3), CellValue::Text("AB00003".into()));
    assert_eq!(value("Column3", 8_999), CellValue::Real(2999.7));
    assert_eq!(value("Column4", 3), CellValue::Text("LONG VALLEY".into()));
    assert_eq!(value("Column5", 8), CellValue::Int(1));
    let (_, t) = listed(
        "named.txt",
        format!("STATION  LAT      ELEV     NAME             N\n{text}").as_bytes(),
    );
    assert_eq!(names(&t[0]), ["STATION", "LAT", "ELEV", "NAME", "N"]);
}

/// A line of dashes under the names, as database tools write their listings, says where the columns are
/// however few the lines, and is not a row.
#[test]
fn a_line_of_dashes_under_the_names_draws_the_columns() {
    let text = "id    city             amount\n----- ---------------- -------\n    1 NORTH PIER          12.5\n   12 BAY                1003\n";
    let (_, t) = listed("listing.txt", text.as_bytes());
    assert_eq!(names(&t[0]), ["id", "city", "amount"]);
    let values = |c: &str| t[0].column(c).unwrap().values.clone();
    assert_eq!(values("id"), [CellValue::Int(1), CellValue::Int(12)]);
    assert_eq!(values("city")[0], CellValue::Text("NORTH PIER".into()));
    assert_eq!(values("amount"), [CellValue::Real(12.5), CellValue::Real(1003.0)]);
    // dashes that draw no column the lines keep to are texts
    let (_, t) = listed("notes.txt", b"a note on it\n---- -------\nof several words\n");
    assert_eq!(t[0].columns().len(), 1);
}

#[test]
fn lists_deep_in_a_json_document_are_items() {
    let (l, t) = listed(
        "state.json",
        br#"{"updated": "2024-01-05", "total": 3, "cases": {"unit": "people", "values": [{"d": 1, "n": 2}, {"d": 2, "n": 1}],
            "by": {"age": [{"a": "0-9", "n": 3}]}}}"#,
    );
    let items: Vec<&str> = l.items.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(items, ["state", "cases", "cases.values", "cases.by.age"]);
    // each loads: the document's own values without the lists
    assert_eq!(t.len(), 4, "{:?}", l.items);
    assert_eq!((t[0].row_count(), t[1].row_count(), t[2].row_count()), (2, 1, 2));
    assert_eq!(names(&t[3]), ["a", "n"]);
}

#[test]
fn a_packed_file_is_listed_from_its_start_and_loaded_past_the_cap_of_one_held_whole() {
    let dir = TempDir::new("real_shapes");
    let path = dir.join("big.csv.gz");
    let rows: String = (0..60_000).map(|i| format!("r{i},{i}\n")).collect();
    let mut bytes = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255];
    bytes.extend(miniz_oxide::deflate::compress_to_vec(
        format!("id,v\n{rows}").as_bytes(),
        6,
    ));
    bytes.extend([0; 4]);
    bytes.extend((rows.len() as u32 + 5).to_le_bytes());
    std::fs::write(&path, &bytes).unwrap();
    let mut o = SourceOptions {
        file_roots: vec![dir.path().to_path_buf()],
        culture: Some("en-US".into()),
        ..SourceOptions::default()
    };
    // smaller than its text, larger than the file
    o.limits.max_bytes = 400_000;
    assert!(bytes.len() < o.limits.max_bytes && rows.len() > o.limits.max_bytes);
    let l = list(NavKind::Csv, path.to_str().unwrap(), &o, &NavOptions::default()).unwrap();
    let t = super::load_m_with(&l.items[0].m, &o).unwrap();
    assert_eq!(t.row_count(), 60_000);
    assert_eq!(
        t.column("v").unwrap().values.last(),
        Some(&CellValue::Int(59_999))
    );
    // the cap of a streamed file holds for what it unpacks to
    o.limits.max_file_bytes = 500_000;
    assert!(super::load_m_with(&l.items[0].m, &o).is_err());
    // a file cut short is an error, not fewer rows
    std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
    o.limits = crate::Limits::default();
    assert!(super::load_m_with(&l.items[0].m, &o).is_err());
}

/// A web page saved on the disk lists its tables, whether it says what it is or has a workbook's name, as the
/// exports of many programs do.
#[test]
fn a_page_saved_on_the_disk_lists_its_tables() {
    let page = "<html><head><meta charset=\"utf-8\"></head><body><h1>Relevé</h1><table><caption>Dépôts</caption>\
                <tr><th>Ville</th><th>Unités</th></tr><tr><td>Nîmes</td><td>12</td></tr>\
                <tr><td>Metz</td><td>7</td></tr></table></body></html>";
    for name in ["page.html", "page.HTM", "export.xls"] {
        let (l, t) = listed(name, page.as_bytes());
        assert_eq!(l.items[0].name, "Dépôts", "{name}");
        assert_eq!(
            t[0].columns()[0].values[0],
            CellValue::Text("Nîmes".into()),
            "{name}"
        );
        assert_eq!(t[0].columns()[1].values[1], CellValue::Int(7), "{name}");
    }
}

/// What a file's numbers may be in another culture is asked once, with the columns it is about.
#[test]
fn a_files_culture_is_asked_once() {
    let rows = "a;b;c;d\n1.234;2.345;x;05/01/2026\n3.456;4.567;y;06/02/2026\n";
    let (l, _) = listed("measures.csv", rows.as_bytes());
    let told: Vec<_> = l
        .doubts
        .iter()
        .map(|(_, d)| (d.column.as_str(), d.kind, d.also.clone()))
        .collect();
    assert_eq!(
        told,
        [
            ("a", DoubtKind::Separator, vec!["b".to_string()]),
            ("d", DoubtKind::DayMonth, vec![]),
        ]
    );
    assert!(l.doubts[0].1.message().starts_with("`a`, `b`: `1.234`"));
}

/// Columns that touch have no space to be found by: their places are given. A later line whose value goes over
/// a cut is told, with its number.
#[test]
fn the_places_of_columns_are_given_or_checked_to_the_end() {
    let dir = TempDir::new("real_shapes_places");
    let path = dir.join("touching.txt");
    std::fs::write(&path, "IDQTYNAME \nA1012Lyon  \nB2 7 Nice  \n").unwrap();
    let o = SourceOptions {
        file_roots: vec![dir.path().to_path_buf()],
        culture: Some("en-US".into()),
        ..SourceOptions::default()
    };
    let nav = NavOptions {
        starts: Some(vec![0, 2, 5]),
        ..NavOptions::default()
    };
    let l = list(NavKind::Csv, path.to_str().unwrap(), &o, &nav).unwrap();
    let t = super::load_m_with(&l.items[0].m, &o).unwrap();
    assert_eq!(names(&t), ["ID", "QTY", "NAME"]);
    assert_eq!(t.columns()[1].values, [CellValue::Int(12), CellValue::Int(7)]);
    assert_eq!(t.columns()[2].values[1], CellValue::Text("Nice".into()));

    let line = |i: usize| format!("AB{i:07}  {:<12} {:>9}\n", ["NORTH PIER", "BAY"][i % 2], i % 977);
    let mut text: String = (0..30_000).map(line).collect();
    text.push_str("AB0030000  THE VERY LONG VALLEY 12\n");
    let (l, _) = listed("stations.txt", text.as_bytes());
    let d = &l.doubts[0].1;
    assert_eq!((d.kind, d.row, d.count), (DoubtKind::Crossed, 30_001, 1), "{d:?}");
}

/// Files of old programs: lines that end with a carriage return alone, a first line that names the delimiter
/// over any number of columns, and numbers with decimal commas lined up with spaces.
#[test]
fn files_of_old_programs_keep_their_headers_and_columns() {
    let (l, t) = listed("mac.csv", b"id,note,units\r1,\"two\rlines\",3\r2,b,4\r");
    assert_eq!(names(&t[0]), ["id", "note", "units"], "{}", l.items[0].m);
    assert_eq!((t[0].row_count(), blanks(&t[0], "units")), (2, 0));
    assert_eq!(t[0].columns()[1].values[0], CellValue::Text("two\rlines".into()));
    let (_, t) = listed("title.csv", b"The year\r\rid,units,note\r1,3,a\r2,4,b\r3,5,c\r");
    assert_eq!((names(&t[0]), t[0].row_count()), (vec!["id", "units", "note"], 3));

    let (l, t) = listed("told.csv", b"sep=;\na;b;c;d\n1;2;3;x\n4;5;6;y\n");
    assert_eq!(names(&t[0]), ["a", "b", "c", "d"], "{}", l.items[0].m);
    assert_eq!(t[0].columns()[3].values[1], CellValue::Text("y".into()));

    let place = ["LYON", "NICE", "METZ"];
    let line = |i: usize| format!("{:<4}{:<8}{:>9},{:02}  {}\n", i, place[i % 3], i * 37, i, i * 2);
    let text: String = (1..9).map(line).collect();
    let (l, t) = listed("lined.txt", text.as_bytes());
    assert_eq!(
        (t[0].columns().len(), t[0].row_count()),
        (4, 8),
        "{}",
        l.items[0].m
    );
    // an empty line is a row, as in Power Query, and is told
    let (l, t) = listed("end.csv", b"a,b\n1,2\n\n3,4\n\n\n");
    let told: Vec<_> = l.doubts.iter().map(|(_, d)| (d.kind, d.row, d.count)).collect();
    assert_eq!((t[0].row_count(), told), (5, vec![(DoubtKind::Blank, 2, 3)]));
    let (_, t) = listed("commas.csv", b"1,2\n3,4\n5,6\n");
    assert_eq!(t[0].columns().len(), 2);
}
