//! Workbooks as spreadsheet programs and libraries write them: named ranges, tables without a
//! header row, titles, number formats that look like dates, times, files that are not workbooks.

use super::navigate::{NavKind, NavOptions, list, navigate};
use super::tests_fastexcel::{
    Rng, SHARED, SheetSpec, compare, excel_fast, names_xml, query, sheet_rows, with_names, xlsx,
};
use super::*;
use crate::tempdir::TempDir;
use crate::{CellValue, DoubtKind};

fn sheet(name: &str, rows: &str) -> SheetSpec {
    SheetSpec {
        name: name.into(),
        rows: rows.into(),
        tables: Vec::new(),
    }
}

/// Rows of texts (`'…`), numbers and blanks (an empty text), from A1.
fn rows(cells: &[&[&str]]) -> String {
    let mut s = String::new();
    for (r, row) in cells.iter().enumerate() {
        s.push_str(&format!("<row r=\"{}\">", r + 1));
        for (c, v) in row.iter().enumerate() {
            let at = format!("{}{}", super::tests_fastexcel::col_name(c), r + 1);
            match v.strip_prefix('\'') {
                Some(t) => s.push_str(&format!("<c r=\"{at}\" t=\"inlineStr\"><is><t>{t}</t></is></c>")),
                None if v.is_empty() => {}
                None => s.push_str(&format!("<c r=\"{at}\"><v>{v}</v></c>")),
            }
        }
        s.push_str("</row>");
    }
    s
}

struct File {
    _dir: TempDir,
    path: String,
    opts: SourceOptions,
}

fn file(name: &str, bytes: &[u8]) -> File {
    let dir = TempDir::new("workbooks");
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    File {
        path: path.to_str().unwrap().to_string(),
        opts: SourceOptions {
            file_roots: vec![dir.to_path_buf()],
            culture: Some("en-US".into()),
            ..SourceOptions::default()
        },
        _dir: dir,
    }
}

impl File {
    fn load(&self, rest: &str) -> Result<TableData, Error> {
        self.load_with("null, true", rest)
    }

    fn load_with(&self, args: &str, rest: &str) -> Result<TableData, Error> {
        load_m_with(
            &format!("Excel.Workbook(File.Contents(\"{}\"), {args}){rest}", self.path),
            &self.opts,
        )
    }
}

/// The column names, then the rows, each cell as text.
fn text(t: &TableData) -> Vec<String> {
    let cell = |v: Option<&CellValue>| match v {
        None | Some(CellValue::Null) => "-".to_string(),
        Some(CellValue::Text(t)) => t.to_string(),
        Some(CellValue::Int(n)) => n.to_string(),
        Some(CellValue::Real(n) | CellValue::DateTime(n)) => n.to_string(),
        Some(v) => format!("{v:?}"),
    };
    let names: Vec<&str> = t.columns().iter().map(|c| c.name.as_str()).collect();
    let mut out = vec![names.join("|")];
    for r in 0..t.row_count() {
        let row: Vec<String> = t.columns().iter().map(|c| cell(c.values.get(r))).collect();
        out.push(row.join("|"));
    }
    out
}

/// A part of a workbook with `from` replaced.
fn replaced(book: &[u8], part: &str, from: &str, to: &str) -> Vec<u8> {
    let mut pkg = bicraft_opc::Package::read_bytes(book).unwrap();
    let p = pkg.parts.iter().find(|p| p.name == part).unwrap();
    let x = String::from_utf8(p.data.to_vec()).unwrap();
    assert!(x.contains(from), "{x}");
    pkg.put(part, x.replace(from, to).into_bytes(), false);
    pkg.to_bytes().unwrap()
}

#[test]
fn a_workbooks_named_ranges_are_items_and_what_is_no_range_is_not() {
    let book = xlsx(
        &[
            sheet(
                "Data",
                &rows(&[&["'K", "'V", "'W"], &["'a", "1", "5"], &["'b", "2", "6"]]),
            ),
            sheet("It's, two", &rows(&[&["7", "8"]])),
        ],
        &[],
        false,
    );
    let f = file(
        "names.xlsx",
        &with_names(
            &book,
            "<definedName name=\"Part\">Data!$A$1:$B$3</definedName>\
             <definedName name=\"Past\">Data!$C$2:$D$5</definedName>\
             <definedName name=\"Cols\">data!$B:$C</definedName>\
             <definedName name=\"Line\">Data!$2:$2</definedName>\
             <definedName name=\"One\">'It''s, two'!$B$1</definedName>\
             <definedName name=\"_xlnm.Print_Area\" localSheetId=\"1\">'It''s, two'!$A$1:$B$1</definedName>\
             <definedName name=\"_xlnm._FilterDatabase\" localSheetId=\"0\" hidden=\"1\">Data!$A$1:$C$3</definedName>\
             <definedName name=\"Rate\">0.2</definedName>\
             <definedName name=\"Sum\">SUM(Data!$B$2:$B$3)</definedName>\
             <definedName name=\"Two\">Data!$A$1:$A$2,Data!$C$1:$C$2</definedName>\
             <definedName name=\"Gone\">#REF!$A$1</definedName>\
             <definedName name=\"Other\">[1]Data!$A$1:$A$2</definedName>",
        ),
    );
    let listed = f
        .load("[[Name], [Kind], [Hidden]]")
        .map(|t| text(&t).join("\n"))
        .unwrap();
    assert_eq!(
        listed,
        "Name|Kind|Hidden\nData|Sheet|Bool(false)\nIt's, two|Sheet|Bool(false)\nPart|DefinedName|Bool(false)\n\
         Past|DefinedName|Bool(false)\nCols|DefinedName|Bool(false)\nLine|DefinedName|Bool(false)\n\
         One|DefinedName|Bool(false)\n'It's, two'!Print_Area|DefinedName|Bool(false)\n\
         Data!_FilterDatabase|DefinedName|Bool(true)"
            .replace("'It's, two'", "'It''s, two'")
    );
    let item = |n: &str| {
        text(
            &f.load(&format!("{{[Item=\"{n}\",Kind=\"DefinedName\"]}}[Data]"))
                .unwrap(),
        )
    };
    // no row is promoted, and blank cells of the range are kept
    assert_eq!(item("Part"), ["Column1|Column2", "K|V", "a|1", "b|2"]);
    assert_eq!(item("Past"), ["Column1|Column2", "5|-", "6|-", "-|-", "-|-"]);
    // whole columns and rows have the rows and columns the sheet uses
    assert_eq!(item("Cols"), ["Column1|Column2", "V|W", "1|5", "2|6"]);
    assert_eq!(item("Line"), ["Column1|Column2|Column3", "a|1|5"]);
    assert_eq!(item("One"), ["Column1", "8"]);
    // the Navigator leaves out the names a filter keeps, and reads headers as in a sheet
    let items = navigate(NavKind::Excel, &f.path, &f.opts, &NavOptions::default()).unwrap();
    assert!(items.iter().all(|i| i.error.is_none()), "{items:?}");
    assert!(!items.iter().any(|i| i.name.contains("_FilterDatabase")));
    let part = items.iter().find(|i| i.name == "Part").unwrap();
    assert_eq!(
        text(&load_m_with(&part.m, &f.opts).unwrap()),
        ["K|V", "a|1", "b|2"]
    );
}

#[test]
fn a_table_without_a_header_row_keeps_its_first_row() {
    let mut s = sheet("S", &rows(&[&["1", "'a"], &["2", "'b"]]));
    s.tables.push(("T".into(), "A1:B2".into()));
    let book = replaced(
        &xlsx(&[s], &[], false),
        "xl/tables/table1.xml",
        "ref=\"A1:B2\"/>",
        "ref=\"A1:B2\" headerRowCount=\"0\"><tableColumns count=\"2\"><tableColumn id=\"1\" name=\"Id\"/><tableColumn id=\"2\" name=\"Label\"/></tableColumns></table>",
    );
    let f = file("table.xlsx", &book);
    let t = f.load("{[Item=\"T\",Kind=\"Table\"]}[Data]").unwrap();
    assert_eq!(text(&t), ["Id|Label", "1|a", "2|b"]);
}

#[test]
fn the_second_argument_may_be_an_options_record() {
    let book = xlsx(&[sheet("S", &rows(&[&["'A"], &["1"]]))], &[], false);
    let f = file("options.xlsx", &book);
    let load = |args: &str| {
        f.load_with(args, "{[Item=\"S\",Kind=\"Sheet\"]}[Data]")
            .map(|t| text(&t))
    };
    assert_eq!(
        load("[UseHeaders=true, InferSheetDimensions=true]").unwrap(),
        ["A", "1"]
    );
    assert_eq!(
        load("[DelayTypes=true, UseHeaders=null]").unwrap(),
        ["Column1", "A", "1"]
    );
    let e = load("[Headers=true]").unwrap_err().to_string();
    assert!(e.contains("Headers") && e.contains("UseHeaders"), "{e}");
}

#[test]
fn a_number_format_is_a_date_by_its_codes_not_by_its_literal_characters() {
    let numbers = [
        "0\\ \\d",
        "0_d",
        "0*s",
        "0.00\\ \\h",
        "0&quot;days&quot;",
        "[Red]0",
        "[$€-40C]0",
    ];
    let dates = ["[h]", "[mm]", "[h]:mm", "yyyy\\-mm", "[$-409]d", "m/d;@"];
    let all: Vec<&str> = numbers.iter().chain(&dates).copied().collect();
    let cells: String = (0..all.len())
        .map(|i| {
            let at = super::tests_fastexcel::col_name(i);
            format!("<c r=\"{at}1\" s=\"{i}\"><v>45000.25</v></c>")
        })
        .collect();
    let formats: String = all
        .iter()
        .enumerate()
        .map(|(i, f)| format!("<numFmt numFmtId=\"{}\" formatCode=\"{f}\"/>", 200 + i))
        .collect();
    let xfs: String = (0..all.len())
        .map(|i| format!("<xf numFmtId=\"{}\"/>", 200 + i))
        .collect();
    let mut pkg = bicraft_opc::Package::read_bytes(&xlsx(
        &[sheet("S", &format!("<row r=\"1\">{cells}</row>"))],
        &[],
        false,
    ))
    .unwrap();
    pkg.put(
        "xl/styles.xml",
        format!("<styleSheet><numFmts>{formats}</numFmts><cellXfs>{xfs}</cellXfs></styleSheet>").into_bytes(),
        false,
    );
    let f = file("formats.xlsx", &pkg.to_bytes().unwrap());
    let t = f.load("{0}[Data]").unwrap();
    for (c, code) in t.columns().iter().zip(&all) {
        let date = matches!(c.values.first(), Some(CellValue::DateTime(_)));
        assert_eq!(date, dates.contains(code), "{code}: {:?}", c.values);
    }
}

/// Japanese workbooks keep the reading of a text beside it, in shared strings and in cells alike.
#[test]
fn the_reading_of_a_text_is_not_part_of_it() {
    let si = "<t>東京</t><rPh sb=\"0\" eb=\"2\"><t>トウキョウ</t></rPh>";
    let cells = format!(
        "<row r=\"1\"><c r=\"A1\" t=\"s\"><v>0</v></c><c r=\"B1\" t=\"inlineStr\"><is>{si}</is></c></row>"
    );
    let f = file("reading.xlsx", &xlsx(&[sheet("S", &cells)], &[si], false));
    assert_eq!(
        text(&f.load("{0}[Data]").unwrap()),
        ["Column1|Column2", "東京|東京"]
    );
}

/// A character written by its code is read as the character, wherever a cell's text is held, and the
/// underscore of a text that only looks so stays one.
#[test]
fn a_character_written_by_its_code_is_read_as_the_character() {
    let written = "a_x000D_b _x0041_ _x005F_x0041_ _xD83D__xDE00_ _xD83D_ _x41_ _x00é1_";
    let read = "a\rb A _x0041_ \u{1F600} _xD83D_ _x41_ _x00é1_";
    let cells = format!(
        "<row r=\"1\"><c r=\"A1\" t=\"s\"><v>0</v></c><c r=\"B1\" t=\"inlineStr\"><is><t>{written}</t></is></c>\
         <c r=\"C1\" t=\"str\"><v>{written}</v></c><c r=\"D1\" t=\"str\"><f>A1</f><v>{written}</v></c></row>"
    );
    let shared = format!("<t>{written}</t>");
    let f = file(
        "codes.xlsx",
        &xlsx(&[sheet("S", &cells)], &[shared.as_str()], false),
    );
    let all = [read; 4].join("|");
    assert_eq!(
        text(&f.load("{0}[Data]").unwrap()),
        ["Column1|Column2|Column3|Column4", all.as_str()]
    );
    // by the fast path too
    assert_eq!(
        text(&f.load("{[Item=\"S\",Kind=\"Sheet\"]}[Data]").unwrap())[1],
        all
    );
}

/// A time of day and a duration under a day are on 1899-12-31, the day before 1900-01-01, so that
/// they go on from the hour before to the hour after a whole day.
#[test]
fn hours_under_a_day_are_on_the_day_before_the_first_one() {
    let cells = "<row r=\"1\"><c r=\"A1\" s=\"2\"><v>0.5</v></c><c r=\"B1\" s=\"2\"><v>1.5</v></c><c r=\"C1\" s=\"2\"><v>0</v></c></row>";
    let q = "Table.FromRows({List.Transform(Table.ToRows(Excel.Workbook(File.Contents(\"@\"), null, true){0}[Data]){0}, each DateTime.ToText(_, \"yyyy-MM-dd HH:mm\"))})";
    let read = |date1904: bool| {
        let f = file("times.xlsx", &xlsx(&[sheet("S", cells)], &[], date1904));
        text(&load_m_with(&q.replace('@', &f.path), &f.opts).unwrap()).remove(1)
    };
    assert_eq!(read(false), "1899-12-31 12:00|1900-01-01 12:00|1899-12-31 00:00");
    assert_eq!(read(true), "1904-01-01 12:00|1904-01-02 12:00|1904-01-01 00:00");
}

#[test]
fn a_title_or_a_row_of_groups_is_not_taken_for_the_headers() {
    let f = file(
        "titles.xlsx",
        &xlsx(
            &[
                sheet(
                    "Title",
                    &rows(&[&["'Sales 2024"], &[], &["'K", "'V"], &["'a", "1"]]),
                ),
                sheet(
                    "Under",
                    &rows(&[&["'Sales 2024"], &["'K", "'V", "'W"], &["'a", "1", "2"]]),
                ),
                sheet(
                    "Groups",
                    &rows(&[
                        &["'N", "", "'S", ""],
                        &["'Q", "'A", "'Q", "'A"],
                        &["1", "2", "3", "4"],
                    ]),
                ),
                // headers with a hole, an index column without a name, a list
                sheet("Hole", &rows(&[&["'A", "'B", "", "'D"], &["1", "2", "3", "4"]])),
                sheet("Index", &rows(&[&["", "'A"], &["0", "5"]])),
                sheet("List", &rows(&[&["'A"], &["5"]])),
            ],
            &[],
            false,
        ),
    );
    let items = navigate(NavKind::Excel, &f.path, &f.opts, &NavOptions::default()).unwrap();
    let promoted: Vec<&str> = items
        .iter()
        .filter(|i| i.m.contains("PromoteHeaders"))
        .map(|i| i.name.as_str())
        .collect();
    // (the table under each title is offered beside its sheet)
    assert_eq!(promoted, ["Title A3", "Under A2", "Hole", "Index", "List"]);
}

/// The items of a workbook of one sheet of `cells`, each with its rows as text.
fn items_of(cells: &[&[&str]]) -> Vec<(String, String, Vec<String>)> {
    let f = file("blocks.xlsx", &xlsx(&[sheet("S", &rows(cells))], &[], false));
    let items = navigate(NavKind::Excel, &f.path, &f.opts, &NavOptions::default()).unwrap();
    let load = |m: &str| load_m_with(m, &f.opts).unwrap_or_else(|e| panic!("{e}\n{m}"));
    items
        .iter()
        .map(|i| (i.name.clone(), i.kind.clone(), text(&load(&i.m))))
        .collect()
}

/// Two header rows name the columns together, as they are when the query runs; two that make a name twice, or
/// a title alone, are left as rows.
#[test]
fn the_names_of_groups_join_those_of_their_columns() {
    let named = |cells: &[&[&str]]| items_of(cells).remove(0).2;
    assert_eq!(
        named(&[
            &["", "'North", "", "'2026", ""],
            &["'Item", "'Units", "'Price", "'Units", "'Price"],
            &["'Nut", "4", "1.5", "6", "2"],
            &["'Bolt", "3", "2", "1", "2.5"],
        ]),
        [
            "Item|North Units|North Price|2026 Units|2026 Price",
            "Nut|4|1.5|6|2",
            "Bolt|3|2|1|2.5"
        ]
    );
    let twice = named(&[
        &["'N", "", "", "'S"],
        &["'Q", "'Q", "'A", "'Q"],
        &["1", "2", "3", "4"],
    ]);
    assert_eq!(twice[0], "Column1|Column2|Column3|Column4");
}

/// The tables that blank rows and columns set apart in a sheet are offered beside it, down to their own last
/// row, whatever is under or beside them; a sheet that is one table offers none.
#[test]
fn the_tables_in_a_sheet_are_offered() {
    let found = items_of(&[
        &["'Stock of the year"],
        &[],
        &["'Item", "'Units", "", "'Town", "'Open"],
        &["'Nut", "4", "", "'Lyon", "2001"],
        &["'Bolt", "3", "", "'Metz", "1998"],
        &["'Nail", "7"],
        &[],
        &["'Notes", "", "", ""],
        &["'Month", "'Sales", "'Costs"],
        &["1", "10.5", "3"],
        &["2", "12", "4"],
    ]);
    let suggested: Vec<_> = found.iter().filter(|(_, kind, _)| kind == "Suggested").collect();
    let told: Vec<(&str, String)> = suggested
        .iter()
        .map(|(name, _, t)| (name.as_str(), t.join(" ")))
        .collect();
    assert_eq!(
        told,
        [
            ("S A3", "Item|Units Nut|4 Bolt|3 Nail|7".to_string()),
            ("S D3", "Town|Open Lyon|2001 Metz|1998".to_string()),
            ("S A9", "Month|Sales|Costs 1|10.5|3 2|12|4".to_string()),
        ]
    );
    assert_eq!(found[0].1, "Sheet");
    let one = items_of(&[&["'Item", "'Units"], &["'Nut", "4"], &["'Bolt", ""]]);
    assert_eq!(one.len(), 1);
}

/// `Total` under dates and numbers: they keep their types, and the word is told.
#[test]
fn a_word_under_a_column_does_not_make_it_text() {
    let mut cells: Vec<Vec<String>> = vec![["'Day", "'Id", "'Code", "'Units"].map(String::from).to_vec()];
    cells.extend((0..6).map(|i| {
        let code = if i == 2 { "'2A".to_string() } else { i.to_string() };
        vec![
            format!("d{}", 46_027 + i),
            (i + 1).to_string(),
            code,
            format!("{i}.5"),
        ]
    }));
    cells.push(["'Total", "'Total", "'all", "18"].map(String::from).to_vec());
    let refs: Vec<Vec<&str>> = cells
        .iter()
        .map(|r| r.iter().map(String::as_str).collect())
        .collect();
    let slices: Vec<&[&str]> = refs.iter().map(Vec::as_slice).collect();
    // `d`: a number shown as a date
    let sheet_xml = rows(&slices).replace("><v>d", " s=\"1\"><v>");
    let f = file(
        "total.xlsx",
        &xlsx(&[sheet("S", &sheet_xml)], &["yyyy-mm-dd"], false),
    );
    let l = list(NavKind::Excel, &f.path, &f.opts, &NavOptions::default()).unwrap();
    let t = load_m_with(&l.items[0].m, &f.opts).unwrap();
    let types: Vec<DataType> = t.columns().iter().map(|c| c.data_type).collect();
    assert_eq!(
        types,
        [
            DataType::DateTime,
            DataType::Int64,
            DataType::String,
            DataType::Double
        ],
        "{}",
        l.items[0].m
    );
    assert_eq!(text(&t)[1], "46027|1|0|0.5");
    assert_eq!(text(&t)[7], "-|-|all|18");
    let told: Vec<(&str, DoubtKind, &str)> = l
        .doubts
        .iter()
        .map(|(_, d)| (d.column.as_str(), d.kind, d.text.as_str()))
        .collect();
    assert_eq!(
        told,
        [
            ("Day", DoubtKind::Unread, "Total"),
            ("Id", DoubtKind::Unread, "Total")
        ]
    );
}

#[test]
fn a_text_among_a_sheets_numbers_past_those_that_gave_the_type_is_remarked() {
    let mut cells: Vec<Vec<String>> = vec![vec!["'K".into(), "'V".into()]];
    cells.extend((0..300).map(|i| vec![i.to_string(), "1.5".into()]));
    cells.push(vec!["'Total".into(), "450".into()]);
    let refs: Vec<Vec<&str>> = cells
        .iter()
        .map(|r| r.iter().map(String::as_str).collect())
        .collect();
    let slices: Vec<&[&str]> = refs.iter().map(Vec::as_slice).collect();
    let f = file("total.xlsx", &xlsx(&[sheet("S", &rows(&slices))], &[], false));
    let l = list(NavKind::Excel, &f.path, &f.opts, &NavOptions::default()).unwrap();
    let [(0, d)] = l.doubts.as_slice() else {
        panic!("{:?}", l.doubts)
    };
    assert_eq!((d.column.as_str(), d.text.as_str(), d.count), ("K", "Total", 1));
}

/// The rows past those types are detected from say the types of a sheet's columns as they do of a text
/// file's: whole numbers followed by decimals are not rounded, codes that start as numbers and values
/// after blanks are kept.
#[test]
fn a_sheets_later_rows_say_its_types_as_a_text_files_do() {
    for culture in ["en-US", "fr-FR"] {
        let mut cells: Vec<Vec<String>> = vec![
            ["'Mm", "'Code", "'Late", "'Day", "'Few", "'Note"]
                .map(String::from)
                .to_vec(),
        ];
        cells.extend((0..600).map(|i| {
            let first = i < 400;
            let of = |a: String, b: String| if first { a } else { b };
            vec![
                of(i.to_string(), format!("{i}.25")),
                of(i.to_string(), "'2A".into()),
                of(String::new(), format!("{i}.5")),
                of(String::new(), i.to_string()),
                of(
                    i.to_string(),
                    if i == 500 { "'n/a".into() } else { format!("{i}.5") },
                ),
                of(String::new(), if i % 2 == 0 { "'x".into() } else { "7".into() }),
            ]
        }));
        let refs: Vec<Vec<&str>> = cells
            .iter()
            .map(|r| r.iter().map(String::as_str).collect())
            .collect();
        let slices: Vec<&[&str]> = refs.iter().map(Vec::as_slice).collect();
        let mut f = file("later.xlsx", &xlsx(&[sheet("S", &rows(&slices))], &[], false));
        f.opts.culture = Some(culture.into());
        let l = list(NavKind::Excel, &f.path, &f.opts, &NavOptions::default()).unwrap();
        let t = load_m_with(&l.items[0].m, &f.opts).unwrap_or_else(|e| panic!("{e}\n{}", l.items[0].m));
        let last: Vec<&CellValue> = t.columns().iter().map(|c| c.values.last().unwrap()).collect();
        assert_eq!(
            last,
            [
                &CellValue::Real(599.25),
                &CellValue::Text("2A".into()),
                &CellValue::Real(599.5),
                &CellValue::Int(599),
                &CellValue::Real(599.5),
                &CellValue::Text("7".into()),
            ],
            "{culture}: {}",
            l.items[0].m
        );
        let told: Vec<(&str, &str)> = l
            .doubts
            .iter()
            .map(|(_, d)| (d.column.as_str(), d.text.as_str()))
            .collect();
        assert_eq!(told, [("Few", "n/a")], "{culture}");
    }
}

#[test]
fn files_that_are_not_read_as_workbooks_say_what_they_are() {
    let cases = [
        ("a.xlsx", b"A;B\r\n1;2\r\n".to_vec(), "text/CSV"),
        ("page.xls", b"<html><table></table></html>".to_vec(), "HTML"),
    ];
    for (name, bytes, says) in cases {
        let f = file(name, &bytes);
        assert_eq!(NavKind::from_extension(&f.path), Some(NavKind::Excel), "{name}");
        let e = navigate(NavKind::Excel, &f.path, &f.opts, &NavOptions::default()).unwrap_err();
        assert!(e.to_string().contains(says), "{name}: {e}");
        // the same from memory
        let q = format!(
            "Excel.Workbook(Binary.Combine({{File.Contents(\"{}\")}}))",
            f.path
        );
        let m = load_m_with(&q, &f.opts).unwrap_err();
        assert!(m.to_string().contains(says), "{name}: {m}");
    }
}

#[test]
fn a_range_of_the_whole_sheet_makes_no_cell_the_sheet_does_not_use() {
    let mut s = sheet("S", &rows(&[&["1", "2"]]));
    let named = with_names(
        &xlsx(&[s], &[], false),
        "<definedName name=\"All\">S!$A$1:$XFD$1048576</definedName>\
         <definedName name=\"Most\">S!$A$1:$B$1048575</definedName>\
         <definedName name=\"Past\">S!$A$1:$A$99999999999999999999</definedName>",
    );
    let f = file("all.xlsx", &named);
    for n in ["All", "Most"] {
        let t = f.load(&format!("{{[Item=\"{n}\"]}}[Data]")).unwrap();
        assert_eq!(text(&t), ["Column1|Column2", "1|2"], "{n}");
    }
    assert_eq!(f.load("[[Name]]").unwrap().row_count(), 3);
    // a table's range is the file's word: held to the limits before its cells are made
    s = sheet("S", &rows(&[&["1", "2"]]));
    s.tables.push(("T".into(), "A1:XFD1048576".into()));
    let f = file("table.xlsx", &xlsx(&[s], &[], false));
    let e = f.load("{[Item=\"T\"]}[Data]").unwrap_err();
    assert!(matches!(e, Error::LimitExceeded(_)), "{e}");
}

/// A named range loads the same by the fast path (its cells known before the sheet is read) as by the
/// evaluator, over generated sheets, whole and in chunks.
#[test]
fn a_named_range_loads_the_same_by_the_fast_path() {
    let mut rng = Rng(0x5eed_1234_abcd_0582);
    let mut taken = 0;
    for _ in 0..60 {
        let cols = 1 + rng.below(5);
        let (r0, c0) = if rng.below(3) == 0 { (2, 1) } else { (0, 0) };
        let n = 5 + rng.below(60);
        let (cells, _) = sheet_rows(&mut rng, r0, c0, cols, n, false);
        let date1904 = rng.below(5) == 0;
        let book = xlsx(&[sheet("S1", &cells)], SHARED, date1904);
        let f = file(
            "generated.xlsx",
            &with_names(&book, &names_xml(&mut rng, r0, c0, cols)),
        );
        for name in ["Closed", "S1!Print_Area"] {
            let promote = (rng.below(2) == 0).then_some("[PromoteAllScalars=true]");
            let key = format!("[Item=\"{name}\",Kind=\"DefinedName\"]");
            let types = match promote {
                None => vec![(
                    "Column1".to_string(),
                    rng.pick(&["type text", "type number", "type any"]),
                )],
                Some(_) => Vec::new(),
            };
            let q = query(&f.path, "null", &key, promote, &types, None);
            taken += usize::from(compare(excel_fast, &q, &f.opts, true));
        }
    }
    assert!(taken > 60, "fast path taken {taken} times of 120");
}
