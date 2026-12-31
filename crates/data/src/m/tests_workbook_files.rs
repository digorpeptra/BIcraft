//! `.xls`, `.xlsb` and `.ods` files read as the `.xlsx` of the same workbook is.

use super::navigate::{NavKind, NavOptions, list};
use super::tests_fastexcel::{Rng, compare, excel_fast, query};
use super::*;
use crate::CellValue;
use crate::tempdir::TempDir;

#[path = "../../../../testsupport/workbook_files.rs"]
#[allow(dead_code)]
pub(super) mod files;

use files::{Book, Name, Sheet, Table, V, Xls};

const V8: Xls = Xls {
    page: None,
    record: 8224,
};

fn western(record: usize) -> Xls {
    Xls {
        page: Some((1252, encoding_rs::WINDOWS_1252)),
        record,
    }
}

struct Files {
    dir: TempDir,
    opts: SourceOptions,
}

impl Files {
    fn new() -> Self {
        let dir = TempDir::new("workbook_files");
        let opts = SourceOptions {
            file_roots: vec![dir.to_path_buf()],
            culture: Some("en-US".into()),
            ..SourceOptions::default()
        };
        Files { dir, opts }
    }

    fn put(&self, name: &str, bytes: &[u8]) -> String {
        let path = self.dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path.to_str().unwrap().to_string()
    }

    /// Every item of a workbook: its name, kind and whether it is hidden, then a line for its
    /// columns' names and one per row, each value with its kind.
    fn read(&self, path: &str) -> Result<Vec<(String, Vec<String>)>, Error> {
        let m = format!(
            "let
                S = Excel.Workbook(File.Contents(\"{path}\"), null, true),
                Show = (v) => if v = null then \"-\"
                    else if v is datetime then \"d \" & DateTime.ToText(v, [Format = \"yyyy-MM-dd HH:mm:ss.fff\"])
                    else (if v is text then \"t \" else if v is number then \"n \" else if v is logical then \"l \" else \"? \")
                        & Text.From(v, \"en-US\"),
                Cell = (r, c) => let v = try Record.Field(r, c) in
                    if v[HasError] then \"e \" & v[Error][Message] else Show(v[Value]),
                Item = (i) => let t = i[Data], n = Table.ColumnNames(t) in
                    {{{{i[Item] & \"|\" & i[Kind] & \"|\" & Text.From(i[Hidden]), Text.Combine(n, \"|\")}}}}
                    & List.Transform(Table.ToRecords(t), (r) => {{\"\", Text.Combine(List.Transform(n, (c) => Cell(r, c)), \"|\")}})
            in Table.FromRows(List.Combine(List.Transform(Table.ToRecords(S), Item)), {{\"Item\", \"Row\"}})"
        );
        let t = load_m_with(&m, &self.opts)?;
        let text = |c: usize, r: usize| match t.columns()[c].values.get(r) {
            Some(CellValue::Text(t)) => t.to_string(),
            _ => String::new(),
        };
        let mut out: Vec<(String, Vec<String>)> = Vec::new();
        for r in 0..t.row_count() {
            match text(0, r) {
                k if k.is_empty() => out.last_mut().unwrap().1.push(text(1, r)),
                k => out.push((k, vec![text(1, r)])),
            }
        }
        Ok(out)
    }
}

/// The first item or row that differs says so, not the whole workbook.
fn same(got: &[(String, Vec<String>)], want: &[(String, Vec<String>)], what: &str) {
    let keys = |b: &[(String, Vec<String>)]| b.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>();
    assert_eq!(keys(got), keys(want), "{what}");
    for ((k, a), (_, b)) in got.iter().zip(want) {
        assert_eq!(a.len(), b.len(), "{what}: rows of {k}");
        for (r, (a, b)) in a.iter().zip(b).enumerate() {
            assert_eq!(a, b, "{what}: {k}, row {r}");
        }
    }
}

/// What each reader is held to: every item and cell the `.xlsx` of the same random workbook has,
/// its values, blanks, errors, names of columns, hidden items and their order.
#[test]
fn every_file_of_a_random_workbook_reads_as_its_xlsx() {
    let f = Files::new();
    let mut rng = Rng(0x583_5eed_0626_0627);
    let mut cells = 0;
    for i in 0..60 {
        let old = i % 3 == 0;
        let b = files::random(|| rng.next() >> 8, old);
        let x = f.read(&f.put("a.xlsx", &files::xlsx(&b))).unwrap();
        cells += x.iter().map(|(_, rows)| rows.len()).sum::<usize>();
        // a record as long as the format lets it be, or so short that every text is cut
        let v8 = Xls {
            page: None,
            record: [8224, 40, 41][i % 3],
        };
        same(
            &f.read(&f.put("a.xls", &v8.write(&b))).unwrap(),
            &x,
            &format!("xls {i}"),
        );
        same(
            &f.read(&f.put("a.xlsb", &files::xlsb(&b))).unwrap(),
            &x,
            &format!("xlsb {i}"),
        );
        // no print area in an OpenDocument sheet's names, no names of columns without a header row
        let print = |k: &str| k.contains("Print_Area");
        let mut open: Vec<_> = x
            .iter()
            .filter(|(k, _)| !print(k))
            .map(|(k, rows)| {
                let mut rows = rows.clone();
                if let Some(h) = rows
                    .first_mut()
                    .filter(|h| k.contains("|Table|") && *h == "Clé|Valeur")
                    && b.sheets
                        .iter()
                        .flat_map(|s| &s.tables)
                        .any(|t| t.headless.is_some() && k.starts_with(&t.name))
                {
                    *h = "Column1|Column2".into();
                }
                // (OpenDocument has no hidden name)
                (
                    if k.contains("DefinedName") {
                        k.replace("|true", "|false")
                    } else {
                        k.clone()
                    },
                    rows,
                )
            })
            .collect();
        let mut read = f.read(&f.put("a.ods", &files::ods(&b))).unwrap();
        // (a sheet's own names are in the sheet, before the workbook's)
        let by_name = |b: &mut Vec<(String, Vec<String>)>| {
            let at = b
                .iter()
                .position(|(k, _)| k.contains("|DefinedName|"))
                .unwrap_or(b.len());
            b[at..].sort();
        };
        by_name(&mut read);
        by_name(&mut open);
        same(&read, &open, &format!("ods {i}"));
        if old {
            // version 5 has no tables
            let five: Vec<_> = x
                .iter()
                .filter(|(k, _)| !k.contains("|Table|"))
                .cloned()
                .collect();
            assert_eq!(
                f.read(&f.put("b.xls", &western(8224).write(&b))).unwrap(),
                five,
                "xls 5 {i}"
            );
        }
    }
    assert!(cells > 2000, "{cells}");
}

/// The Navigator's query of a sheet or table loads the same by the fast path as by the evaluator,
/// and the same as the `.xlsx`.
#[test]
fn every_file_loads_the_same_by_the_fast_path() {
    let f = Files::new();
    let mut rng = Rng(0xfa57_0583);
    let mut b = Book::default();
    let mut s = Sheet {
        name: "Ventes".into(),
        ..Sheet::default()
    };
    for (c, h) in ["Jour", "Produit", "Montant", "Vrai"].iter().enumerate() {
        s.cells.insert((2, c as u32), V::Text((*h).into()));
    }
    for r in 3..150 {
        s.cells
            .insert((r, 0), V::Moment(45_000 + rng.below(400) as u32, 0));
        s.cells
            .insert((r, 1), V::Text(["Vélo", "Casque", "日本"][rng.below(3)].into()));
        s.cells
            .insert((r, 2), V::Number(rng.below(100_000) as f64 / 100.0));
        s.cells.insert((r, 3), V::Logical(rng.below(2) == 0));
    }
    s.tables.push(Table {
        name: "T".into(),
        rows: (2, 149),
        cols: (0, 3),
        headless: None,
    });
    b.sheets.push(s);
    let types = [
        ("Jour", "type date"),
        ("Produit", "type text"),
        ("Montant", "type number"),
        ("Vrai", "type logical"),
    ];
    let types = types.map(|(n, t)| (n.to_string(), t));
    let load = |path: &str, key: &str, promote| {
        let q = query(path, "null", key, promote, &types, None);
        assert!(compare(excel_fast, &q, &f.opts, false));
        format!("{:?}", load_m_with(&q, &f.opts).unwrap())
    };
    let all = [
        ("a.xlsx", files::xlsx(&b)),
        ("a.xls", V8.write(&b)),
        ("a.xlsb", files::xlsb(&b)),
        ("a.ods", files::ods(&b)),
    ];
    for (key, promote) in [
        (
            "[Item=\"Ventes\",Kind=\"Sheet\"]",
            Some("[PromoteAllScalars=true]"),
        ),
        ("[Item=\"T\",Kind=\"Table\"]", None),
    ] {
        let read: Vec<String> = all
            .iter()
            .map(|(n, d)| load(&f.put(n, d), key, promote))
            .collect();
        assert!(read.iter().all(|r| *r == read[0]), "{read:?}");
    }
    for (name, data) in all {
        let nav = list(
            NavKind::from_extension(name).unwrap(),
            &f.put(name, &data),
            &f.opts,
            &NavOptions::default(),
        );
        let nav = nav.unwrap();
        let items: Vec<_> = nav
            .items
            .iter()
            .map(|i| (i.name.as_str(), i.kind.as_str(), i.error.as_deref()))
            .collect();
        assert_eq!(items, [("Ventes", "Sheet", None), ("T", "Table", None)], "{name}");
    }
}

/// Files another program saved (`tests/workbooks/SOURCE.txt`): merged cells, both date systems, errors
/// LibreOffice has names of its own for.
#[test]
fn files_libreoffice_saved_read_as_its_xlsx() {
    let from = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/workbooks");
    let f = Files::new();
    for book in ["days1900", "days1904"] {
        let read = |ext: &str| {
            let name = format!("{book}.{ext}");
            let mut items = f
                .read(&f.put(&name, &std::fs::read(from.join(&name)).unwrap()))
                .unwrap();
            // it writes 15 digits of a number in an .xlsx, all of them in an .xls: 13 are compared
            for row in items.iter_mut().flat_map(|(_, rows)| rows) {
                let cells = row
                    .split('|')
                    .map(|c| match c.strip_prefix("n ").map(str::parse::<f64>) {
                        Some(Ok(n)) => format!("n {n:.12e}"),
                        _ => c.to_string(),
                    });
                *row = cells.collect::<Vec<_>>().join("|");
            }
            items
        };
        let mut x = read("xlsx");
        assert!(
            x.iter()
                .any(|(_, rows)| rows.iter().any(|r| r.contains("e #VALUE!")))
        );
        same(&read("ods"), &x, &format!("{book}.ods"));
        // LibreOffice keeps no table in an .xls
        x.retain(|(k, _)| !k.contains("|Table|"));
        same(&read("xls"), &x, &format!("{book}.xls"));
    }
}

#[test]
fn an_empty_sheet_is_listed_with_why_it_does_not_load() {
    let f = Files::new();
    let mut b = one(&[(0, 0, V::Number(1.0))]);
    b.sheets.push(Sheet {
        name: "Empty".into(),
        ..Sheet::default()
    });
    for (name, data) in [
        ("e.xlsx", files::xlsx(&b)),
        ("e.xls", V8.write(&b)),
        ("e.xlsb", files::xlsb(&b)),
        ("e.ods", files::ods(&b)),
    ] {
        let nav = list(
            NavKind::Excel,
            &f.put(name, &data),
            &f.opts,
            &NavOptions::default(),
        )
        .unwrap();
        let told: Vec<_> = nav
            .items
            .iter()
            .map(|i| i.error.as_deref().unwrap_or(""))
            .collect();
        assert_eq!(told.len(), 2, "{name}");
        assert!(
            told[0].is_empty() && told[1].contains("empty"),
            "{name}: {told:?}"
        );
    }
}

fn one(cells: &[(u32, u32, V)]) -> Book {
    let mut s = Sheet {
        name: "S".into(),
        ..Sheet::default()
    };
    s.cells
        .extend(cells.iter().map(|(r, c, v)| ((*r, *c), v.clone())));
    Book {
        sheets: vec![s],
        ..Book::default()
    }
}

/// The texts of Excel 5 and 95 are in the workbook's code page, one for several bytes a character
/// and Mac OS's among them.
#[test]
fn an_old_workbooks_texts_are_read_in_its_code_page() {
    let f = Files::new();
    for (page, encoding, text) in [
        (1251, encoding_rs::WINDOWS_1251, "Привет"),
        (932, encoding_rs::SHIFT_JIS, "日本語"),
        (1253, encoding_rs::WINDOWS_1253, "Αθήνα"),
        (10000, encoding_rs::MACINTOSH, "Été"),
        (0x8000, encoding_rs::MACINTOSH, "Été"),
        (0x8001, encoding_rs::WINDOWS_1252, "Été €"),
    ] {
        let mut b = one(&[
            (0, 0, V::Text(text.into())),
            (0, 1, V::Rich(text.into())),
            (0, 2, V::Formula(Box::new(V::Text(text.into())))),
        ]);
        b.sheets[0].name = text.into();
        let book = Xls {
            page: Some((page, encoding)),
            record: 8224,
        };
        // in a compound file, and as bare records
        for data in [book.write(&b), book.stream(&b)] {
            let read = f.read(&f.put("a.xls", &data)).unwrap();
            assert_eq!(read[0].0, format!("{text}|Sheet|false"));
            assert_eq!(read[0].1[1], format!("t {text}|t {text}z|t {text}"));
        }
    }
}

/// A stream long enough for sectors of its own, whose allocation table takes several, and texts
/// cut by records.
#[test]
fn a_large_xls_reads_whole() {
    let f = Files::new();
    let text = "日本 et plus ".repeat(900);
    let mut b = one(&[(65_535, 255, V::Text(text.clone()))]);
    for r in 0..12_000 {
        b.sheets[0].cells.insert((r, 0), V::Text(format!("ligne {r} é")));
    }
    let data = V8.write(&b);
    assert!(data.len() > 64 * 1024 * 5);
    let path = f.put("a.xls", &data);
    let load = |m: &str| {
        let m = format!(
            "let T = Excel.Workbook(File.Contents(\"{path}\")){{0}}[Data] in #table({{\"V\"}}, {{{{{m}}}}})"
        );
        format!(
            "{:?}",
            load_m_with(&m, &f.opts).unwrap().columns()[0]
                .values
                .first()
                .unwrap()
        )
    };
    assert_eq!(load("Table.RowCount(T)"), "Int(65536)");
    assert_eq!(load("T{11999}[Column1]"), "Text(\"ligne 11999 é\")");
    assert_eq!(
        load("T{65535}[Column256]"),
        format!("{:?}", CellValue::Text(text.as_str().into()))
    );
}

fn content(rows: &str) -> Vec<u8> {
    let b = one(&[]);
    let x = files::ods_content(&b);
    let (head, rest) = x.split_once("<table:table-row").unwrap();
    let (_, tail) = rest.split_once("</table:table-row>").unwrap();
    let mut pkg = bicraft_opc::Package::read_bytes(&files::ods(&b)).unwrap();
    pkg.put("content.xml", format!("{head}{rows}{tail}").into_bytes(), false);
    pkg.to_bytes().unwrap()
}

/// Rows and cells written once for many: blank ones cost nothing, and a small file cannot ask for
/// more cells than the limits let through.
#[test]
fn repeated_rows_and_cells_of_an_ods_are_not_unrolled_when_blank() {
    let f = Files::new();
    let cell = |n: u32, v: &str| {
        format!(
            "<table:table-cell table:number-columns-repeated=\"{n}\" office:value-type=\"float\" office:value=\"{v}\"/>"
        )
    };
    let row = |n: u32, cells: &str| {
        format!("<table:table-row table:number-rows-repeated=\"{n}\">{cells}</table:table-row>")
    };
    let blank = "<table:table-cell table:style-name=\"x\" table:number-columns-repeated=\"16384\"/>";
    let rows = [
        row(2, &cell(2, "1")),
        row(1_000_000, blank),
        row(1, &cell(1, "5")),
    ]
    .concat();
    let path = f.put("a.ods", &content(&rows));
    let load = |m: &str, opts: &SourceOptions| {
        let m = format!(
            "let T = Excel.Workbook(File.Contents(\"{path}\")){{0}}[Data] in #table({{\"V\"}}, {{{{{m}}}}})"
        );
        load_m_with(&m, opts).map(|t| format!("{:?}", t.columns()[0].values.first().unwrap()))
    };
    // the rows between are the sheet's, blank
    assert_eq!(load("Table.RowCount(T)", &f.opts).unwrap(), "Int(1000003)");
    assert_eq!(
        load("T{1}[Column2] + T{1000002}[Column1]", &f.opts).unwrap(),
        "Int(6)"
    );
    // 17 billion cells in 200 bytes, rows past the last a sheet has
    f.put("a.ods", &content(&row(u32::MAX, &cell(u32::MAX, "1"))));
    let mut opts = f.opts.clone();
    opts.limits.max_steps = 3_000_000;
    for m in ["Table.RowCount(T)", "T{0}[Column1]"] {
        load(m, &opts).unwrap_err();
    }
    let e = load("T{0}[Column1]", &f.opts).unwrap_err();
    assert!(e.to_string().contains("repeated"), "{e}");
}

/// What an OpenDocument cell shows beside its own text is not read as part of it.
#[test]
fn an_ods_cells_text_is_its_own_paragraphs() {
    let f = Files::new();
    let text =
        |inside: &str| format!("<table:table-cell office:value-type=\"string\">{inside}</table:table-cell>");
    let cells = [
        text("<text:p>a<text:s text:c=\"3\"/>b<text:tab/>c<text:line-break/>d</text:p>"),
        text("<text:p>two  \n <text:span>words</text:span></text:p>"),
        text(
            "<draw:frame><draw:text-box><text:p>drawn</text:p></draw:text-box></draw:frame><text:p>own</text:p>",
        ),
        text(
            "<table:table><table:table-row><table:table-cell><text:p>in</text:p></table:table-cell></table:table-row></table:table><text:p>out</text:p>",
        ),
        text(
            "<text:p><text:ruby><text:ruby-base>漢</text:ruby-base><text:ruby-text>kan</text:ruby-text></text:ruby></text:p>",
        ),
        "<table:covered-table-cell office:value-type=\"float\" office:value=\"7\"/>".to_string(),
        "<table:table-cell office:value-type=\"currency\" office:currency=\"EUR\" office:value=\"1234.5\"/>"
            .to_string(),
        "<table:table-cell office:value-type=\"date\" office:date-value=\"1850-06-01\"/>".to_string(),
        "<table:table-cell office:value-type=\"time\" office:time-value=\"P1DT1H30M0.5S\"/>".to_string(),
    ];
    let shapes = "<table:shapes><draw:frame><table:table><table:table-row><table:table-cell office:value-type=\"float\" office:value=\"9\"/></table:table-row></table:table></draw:frame></table:shapes>";
    let rows = format!(
        "{shapes}<table:table-header-rows><table:table-row>{}</table:table-row></table:table-header-rows>",
        cells.concat()
    );
    let read = f.read(&f.put("a.ods", &content(&rows))).unwrap();
    assert_eq!(read.len(), 1);
    assert_eq!(
        read[0].1[1..],
        [
            "t a   b\tc\nd|t two  \n words|t own|t out|t 漢|n 7|n 1234.5|d 1850-06-01 00:00:00.000|d 1900-01-01 01:30:00.500"
        ]
    );
}

/// A sheet kept of another file for the formulas that read it is no sheet of the workbook.
#[test]
fn an_ods_sheet_linked_to_another_file_is_not_listed() {
    let f = Files::new();
    let mut b = one(&[(0, 0, V::Number(1.0))]);
    b.sheets.push(Sheet {
        name: "Last".into(),
        ..Sheet::default()
    });
    b.names.push(Name {
        name: "N".into(),
        hidden: false,
        local: None,
        sheet: 1,
        rows: (0, 0),
        cols: (0, 0),
    });
    let x = files::ods_content(&b);
    let linked = "<table:table table:name=\"'file:///other.ods'#$S\"><table:table-source table:table-name=\"S\"/></table:table>";
    let x = x.replacen("<table:table ", &format!("{linked}<table:table "), 1);
    let mut pkg = bicraft_opc::Package::read_bytes(&files::ods(&b)).unwrap();
    pkg.put("content.xml", x.into_bytes(), false);
    let read = f.read(&f.put("a.ods", &pkg.to_bytes().unwrap())).unwrap();
    let items: Vec<&str> = read.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(
        items,
        ["S|Sheet|false", "Last|Sheet|false", "N|DefinedName|false"]
    );
}

/// Files that are not read, or not to their end, say why; none is read in part.
#[test]
fn a_locked_old_or_cut_workbook_says_what_it_is() {
    let f = Files::new();
    let b = one(&[(0, 0, V::Number(1.0)), (1, 0, V::Text("é".into()))]);
    let stream = V8.stream(&b);
    let record =
        |kind: u16, body: &[u8]| [&kind.to_le_bytes()[..], &(body.len() as u16).to_le_bytes(), body].concat();
    // after the first record (a BOF of 20 bytes), the one that says how the others are encrypted
    let locked = [&stream[..20], &record(0x2F, &[1, 0, 1, 0]), &stream[20..]].concat();
    let mut sealed = bicraft_opc::Package::read_bytes(&files::ods(&b)).unwrap();
    sealed.put(
        "META-INF/manifest.xml",
        b"<manifest:manifest><manifest:file-entry><manifest:encryption-data/></manifest:file-entry></manifest:manifest>".to_vec(),
        false,
    );
    let mut text = bicraft_opc::Package::default();
    text.put(
        "mimetype",
        b"application/vnd.oasis.opendocument.text".to_vec(),
        true,
    );
    let mut cut = bicraft_opc::Package::read_bytes(&files::xlsb(&b)).unwrap();
    let sheet = cut
        .parts
        .iter()
        .find(|p| p.name.ends_with("sheet1.bin"))
        .unwrap()
        .data
        .to_vec();
    cut.put(
        "xl/worksheets/sheet1.bin",
        sheet[..sheet.len() - 20].to_vec(),
        false,
    );
    // two sheets read from one place: a small file could say so a million times
    let mut two = one(&[]);
    two.sheets.push(Sheet {
        name: "S2".into(),
        ..Sheet::default()
    });
    let mut twice = V8.stream(&two);
    let mut at = Vec::new();
    let mut from = 0;
    while let Some(head) = twice.get(from..from + 4) {
        if head[..2] == [0x85, 0] {
            at.push(from + 4);
        }
        from += 4 + usize::from(u16::from_le_bytes([head[2], head[3]]));
    }
    twice.copy_within(at[0]..at[0] + 4, at[1]);
    let password = "protected by a password";
    let cases = [
        ("a.xls", files::compound("Workbook", &locked), password),
        (
            "a.xlsx",
            files::compound("EncryptedPackage", &[7; 5000]),
            password,
        ),
        ("a.ods", sealed.to_bytes().unwrap(), password),
        ("b.ods", text.to_bytes().unwrap(), "no spreadsheet"),
        (
            "b.xls",
            record(0x0209, &[0, 3, 0x10, 0, 0, 0]),
            "Excel 4 or older",
        ),
        (
            "c.xls",
            files::compound("WordDocument", &stream),
            "holds no workbook",
        ),
        (
            "d.xls",
            files::compound("Workbook", &stream[..stream.len() - 6]),
            "cut short",
        ),
        (
            "e.xls",
            files::compound("Workbook", &stream)[..2048].to_vec(),
            "cut short",
        ),
        ("a.xlsb", cut.to_bytes().unwrap(), "cut short"),
        ("f.xls", files::compound("Workbook", &twice), "the same place"),
    ];
    for (name, data, says) in cases {
        let e = f.read(&f.put(name, &data)).unwrap_err().to_string();
        assert!(e.contains(says), "{name}: {e}");
    }
}

/// A compound file whose chains lead back to themselves ends with an error.
#[test]
fn a_chain_that_loops_ends() {
    let f = Files::new();
    let mut b = one(&[]);
    for r in 0..2000 {
        b.sheets[0].cells.insert((r, 0), V::Text(format!("ligne {r}")));
    }
    let data = V8.write(&b);
    let table = data.len() - 512 * data[0x2C] as usize;
    let mut looped = data.clone();
    // the sector after the stream's third is its second
    let start = u32::from_le_bytes(data[512 + 3 * 128 + 116..][..4].try_into().unwrap()) as usize;
    looped[table + 4 * (start + 2)..][..4].copy_from_slice(&(start as u32 + 1).to_le_bytes());
    let e = f.read(&f.put("a.xls", &looped)).unwrap_err().to_string();
    assert!(e.contains("not a valid Excel workbook"), "{e}");
    // the directory's
    looped = data;
    looped[table..][..4].copy_from_slice(&0u32.to_le_bytes());
    let e = f.read(&f.put("a.xls", &looped)).unwrap_err().to_string();
    assert!(e.contains("does not end"), "{e}");
}

/// So does one whose list of tables goes on in a last sector too short for a number.
#[test]
fn a_list_of_tables_cut_in_its_sector_is_an_error() {
    let f = Files::new();
    for more in 1..4 {
        let mut data = vec![0u8; 512 + more];
        data[..8].copy_from_slice(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]);
        data[30] = 9;
        let e = f.read(&f.put("a.xls", &data)).unwrap_err().to_string();
        assert!(e.contains("cut short"), "{e}");
    }
}

/// Writes the files of random workbooks to `BICRAFT_WORKBOOKS_OUT`, for another program to read
/// (docs/formats/workbooks.md).
#[test]
#[ignore = "writes files for another program to read"]
fn write_files_for_another_program() {
    let Ok(dir) = bicraft_env::var("BICRAFT_WORKBOOKS_OUT") else {
        return;
    };
    let dir = std::path::Path::new(&dir);
    let mut rng = Rng(0x10);
    for i in 0..12 {
        let mut b = files::random(|| rng.next() >> 8, true);
        // (it would calculate the formulas again)
        for v in b.sheets.iter_mut().flat_map(|s| s.cells.values_mut()) {
            if let V::Formula(kept) = v {
                *v = (**kept).clone();
            }
        }
        let put = |name: String, data: Vec<u8>| std::fs::write(dir.join(name), data).unwrap();
        put(format!("{i}.xlsx"), files::xlsx(&b));
        put(format!("{i}-8.xls"), V8.write(&b));
        put(format!("{i}-5.xls"), western(8224).write(&b));
        put(format!("{i}.xlsb"), files::xlsb(&b));
        put(format!("{i}.ods"), files::ods(&b));
    }
}

/// Workbooks encrypted though no password is asked, in each of the ways of Excel 97 to 2003, and one that
/// asks for its password.
#[test]
fn a_workbook_whose_structure_alone_is_protected_opens() {
    let f = Files::new();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/xls");
    let whole = f.read(dir.join("rc4.xls").to_str().unwrap());
    // (read under the folder of the session only)
    assert!(whole.is_err());
    let read = |name: &str| {
        let bytes = std::fs::read(dir.join(name)).unwrap();
        (f.read(&f.put(name, &bytes)), bytes)
    };
    for name in ["rc4.xls", "rc4-api.xls", "rc4-api-40.xls"] {
        let (items, bytes) = read(name);
        let items = items.unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(items.len(), 2, "{name}");
        let rows = &items[0].1;
        assert_eq!(rows.len(), 61, "{name}");
        assert!(
            rows[1].contains("t Item") && rows[1].contains("t Day"),
            "{name}: {}",
            rows[1]
        );
        let last = &rows[60];
        for v in [
            "t Écrou 59 long enough",
            "n 59",
            "n 14.75",
            "d 2026-03-01 00:00:00",
        ] {
            assert!(last.contains(v), "{name} {v}: {last}");
        }
        assert!(
            items[1].0.contains("Été") && items[1].1[2].contains("n 7"),
            "{name}: {:?}",
            items[1]
        );
        for at in (0..bytes.len()).step_by(97) {
            let mut damaged = bytes.clone();
            damaged[at] ^= 0x41;
            let _ = f.read(&f.put("damaged.xls", &damaged));
        }
    }
    let why = read("password.xls").0.unwrap_err().to_string();
    assert!(why.contains("protected by a password"), "{why}");
}
