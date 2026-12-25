//! The Excel fast path (`fastexcel.rs`) against the evaluator: generated workbooks (shared and
//! inline strings, rich text, numbers, date styles of both date systems, booleans, errors, ISO
//! dates, empty cells, blank rows, sheets that start away from A1, Excel tables) and the
//! Navigator's queries over them, loaded both ways, must give the same table or the same error.

use super::*;
use crate::tempdir::TempDir;

/// Tiny deterministic PRNG (xorshift64*).
pub(super) struct Rng(pub(super) u64);

impl Rng {
    pub(super) fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    pub(super) fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    pub(super) fn pick<'a>(&mut self, xs: &[&'a str]) -> &'a str {
        xs[self.below(xs.len())]
    }
}

pub(super) const TYPES: &[&str] = &[
    "Int64.Type",
    "type number",
    "Currency.Type",
    "type date",
    "type datetime",
    "type text",
    "type logical",
    "Percentage.Type",
    "Int32.Type",
    "type time",
    "type duration",
    "Decimal.Type",
    "Double.Type",
    "type any",
];

/// A fast path's entry point.
pub(super) type Fast = fn(
    &ast::Expr,
    &mut eval::Interp,
    &SourceOptions,
    Option<fastcsv::CountSink<'_>>,
) -> Option<Result<(TableData, usize), Error>>;

fn same_tables(f: &TableData, s: &TableData, expr: &str) {
    let names = |t: &TableData| {
        t.columns()
            .iter()
            .map(|c| (c.name.clone(), c.data_type))
            .collect::<Vec<_>>()
    };
    assert_eq!(names(f), names(s), "{expr}");
    assert_eq!(f.row_count(), s.row_count(), "{expr}");
    for (a, b) in f.columns().iter().zip(s.columns()) {
        for (r, (x, y)) in a.values.iter().zip(&b.values).enumerate() {
            let nan = matches!((x, y), (CellValue::Real(p), CellValue::Real(q)) if p.is_nan() && q.is_nan());
            assert!(
                nan || x == y,
                "column {} row {}: {x:?} != {y:?}\n{expr}",
                a.name,
                r + 1
            );
        }
    }
    for i in 0..f.columns().len() {
        assert_eq!(f.date_kind(i), s.date_kind(i), "{expr}");
    }
}

/// Loads `expr` by the fast path `fast` (whole, then through a sink) and by the evaluator: the
/// same table, error counts and errors. The fast path must take the query unless
/// `may_fall_back`. Returns whether it did.
pub(super) fn compare(fast: Fast, expr: &str, opts: &SourceOptions, may_fall_back: bool) -> bool {
    let main = parser::parse(expr, &opts.limits).unwrap();
    let mut interp = eval::Interp::new(opts, Vec::new());
    let got = fast(&main, &mut interp, opts, None);
    drop(interp);
    let slow = evaluate_with(expr, opts, false);
    let Some(got) = got else {
        assert!(may_fall_back, "fast path not taken:\n{expr}\nevaluator: {slow:?}");
        return false;
    };
    match (&got, &slow) {
        (Ok((f, rows)), Ok(s)) => {
            same_tables(f, s, expr);
            assert_eq!(*rows, s.row_count(), "{expr}");
        }
        (Err(f), Err(s)) => assert_eq!(f, s, "{expr}"),
        _ => panic!("fast {got:?}\nslow {slow:?}\n{expr}"),
    }
    // through a sink: the chunks, end to end, are the table; the error counts the evaluator's
    let mut chunks: Vec<(TableData, Vec<usize>)> = Vec::new();
    let mut sink = |t: crate::Chunk, e: &[usize]| -> Result<(), Error> {
        chunks.push((t.into_table().unwrap(), e.to_vec()));
        Ok(())
    };
    let mut interp = eval::Interp::new(opts, Vec::new());
    let streamed = fast(&main, &mut interp, opts, Some(&mut sink));
    drop(interp);
    match (&got, streamed) {
        (Ok((f, _)), Some(Ok((columns, rows)))) => {
            assert_eq!(rows, f.row_count(), "{expr}");
            assert_eq!(columns.row_count(), 0, "{expr}");
            let shape = |t: &TableData| -> Vec<_> {
                let kinds = (0..t.columns().len()).map(|i| t.date_kind(i));
                let cols = t.columns().iter().map(|c| (c.name.clone(), c.data_type));
                cols.zip(kinds).collect()
            };
            for (t, _) in &chunks {
                assert_eq!(shape(t), shape(f), "{expr}");
            }
            assert_eq!(shape(&columns), shape(f), "{expr}");
            let mut all: Vec<Vec<CellValue>> = f.columns().iter().map(|_| Vec::new()).collect();
            let mut errors = vec![0usize; f.columns().len()];
            for (t, e) in &chunks {
                for (a, c) in all.iter_mut().zip(t.columns()) {
                    a.extend(c.values.iter().cloned());
                }
                for (x, y) in errors.iter_mut().zip(e) {
                    *x += y;
                }
            }
            for (a, c) in all.iter().zip(f.columns()) {
                // Debug where they differ, since a NaN is not equal to itself
                let same = a == &c.values || format!("{a:?}") == format!("{:?}", c.values);
                assert!(same, "chunked column {} differs\n{expr}", c.name);
            }
            let t = evaluate_table(expr, opts).unwrap();
            assert_eq!(errors, error_counts(&t), "{expr}");
        }
        (Err(f), Some(Err(s))) => assert_eq!(f, &s, "{expr}"),
        (f, s) => panic!("whole {f:?}\nchunked {s:?}\n{expr}"),
    }
    true
}

pub(super) fn excel_fast(
    main: &ast::Expr,
    interp: &mut eval::Interp,
    opts: &SourceOptions,
    sink: Option<fastcsv::CountSink<'_>>,
) -> Option<Result<(TableData, usize), Error>> {
    fastexcel::try_load_into(main, interp, opts, sink)
}

/// A worksheet: its name, the XML of its `sheetData` rows and its tables (name, range).
pub(super) struct SheetSpec {
    pub(super) name: String,
    pub(super) rows: String,
    pub(super) tables: Vec<(String, String)>,
}

/// An `.xlsx` package of `sheets`, with `shared` strings, date and other number formats.
pub(super) fn xlsx(sheets: &[SheetSpec], shared: &[&str], date1904: bool) -> Vec<u8> {
    let mut pkg = bicraft_opc::Package::default();
    let mut list = String::new();
    let mut rels = String::new();
    let mut table_n = 0;
    for (i, s) in sheets.iter().enumerate() {
        let n = i + 1;
        list.push_str(&format!(
            "<sheet name=\"{}\" sheetId=\"{n}\" r:id=\"rId{n}\"/>",
            s.name
        ));
        rels.push_str(&format!(
            "<Relationship Id=\"rId{n}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{n}.xml\"/>"
        ));
        pkg.put(
            &format!("xl/worksheets/sheet{n}.xml"),
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><x:worksheet xmlns:x=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><x:sheetData>{}</x:sheetData></x:worksheet>",
                s.rows
            )
            .into_bytes(),
            false,
        );
        let mut srels = String::new();
        for (k, (tname, range)) in s.tables.iter().enumerate() {
            table_n += 1;
            srels.push_str(&format!(
                "<Relationship Id=\"rIdT{k}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/table\" Target=\"../tables/table{table_n}.xml\"/>"
            ));
            pkg.put(
                &format!("xl/tables/table{table_n}.xml"),
                format!("<table id=\"{table_n}\" name=\"{tname}\" displayName=\"{tname}\" ref=\"{range}\"/>")
                    .into_bytes(),
                false,
            );
        }
        if !srels.is_empty() {
            pkg.put(
                &format!("xl/worksheets/_rels/sheet{n}.xml.rels"),
                format!("<Relationships>{srels}</Relationships>").into_bytes(),
                false,
            );
        }
    }
    let n = sheets.len() + 1;
    rels.push_str(&format!(
        "<Relationship Id=\"rId{n}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings\" Target=\"sharedStrings.xml\"/>"
    ));
    let si: String = shared.iter().map(|s| format!("<si>{s}</si>")).collect();
    pkg.put(
        "xl/sharedStrings.xml",
        format!("<sst>{si}</sst>").into_bytes(),
        false,
    );
    pkg.put(
        "xl/styles.xml",
        b"<styleSheet><numFmts><numFmt numFmtId=\"164\" formatCode=\"yyyy-mm-dd hh:mm\"/><numFmt numFmtId=\"165\" formatCode=\"0.00\"/><numFmt numFmtId=\"166\" formatCode=\"[Red]0\"/></numFmts><cellXfs><xf numFmtId=\"0\"/><xf numFmtId=\"14\"/><xf numFmtId=\"164\"/><xf numFmtId=\"165\"/><xf numFmtId=\"166\"/><xf numFmtId=\"22\"/></cellXfs></styleSheet>".to_vec(),
        false,
    );
    pkg.put(
        "xl/workbook.xml",
        format!(
            "<workbook xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><workbookPr{}/><sheets>{list}</sheets></workbook>",
            if date1904 { " date1904=\"1\"" } else { "" }
        )
        .into_bytes(),
        false,
    );
    pkg.put(
        "xl/_rels/workbook.xml.rels",
        format!("<Relationships>{rels}</Relationships>").into_bytes(),
        false,
    );
    pkg.to_bytes().unwrap()
}

/// `book` with `names` (the XML of its `definedName` elements).
pub(super) fn with_names(book: &[u8], names: &str) -> Vec<u8> {
    let mut pkg = bicraft_opc::Package::read_bytes(book).unwrap();
    let part = pkg.parts.iter().find(|p| p.name == "xl/workbook.xml").unwrap();
    let xml = String::from_utf8(part.data.to_vec()).unwrap().replace(
        "</workbook>",
        &format!("<definedNames>{names}</definedNames></workbook>"),
    );
    pkg.put("xl/workbook.xml", xml.into_bytes(), false);
    pkg.to_bytes().unwrap()
}

/// Names of the sheet `S1`: a range that may go past its cells, its first columns, a print area.
pub(super) fn names_xml(rng: &mut Rng, r0: usize, c0: usize, cols: usize) -> String {
    let (a, b) = (col_name(c0), col_name(c0 + rng.below(cols + 1)));
    let from = r0 + 1 + rng.below(4);
    format!(
        "<definedName name=\"Closed\">'S1'!${a}${from}:${b}${}</definedName>\
         <definedName name=\"Columns\">S1!${a}:${b}</definedName>\
         <definedName name=\"_xlnm.Print_Area\" localSheetId=\"0\">S1!${a}${from}</definedName>",
        from + rng.below(50)
    )
}

pub(super) const SHARED: &[&str] = &[
    "<t>Name</t>",
    "<t>Qty</t>",
    "<t xml:space=\"preserve\"> padded </t>",
    "<r><t>ri</t></r><r><t>ch</t></r>",
    "<t>ph</t><rPh><t>ignored</t></rPh>",
    "<t>a &amp; b</t>",
    "<t>2026-01-05</t>",
    "<t>12.5</t>",
    "<t></t>",
    "<t>Dup</t>",
];

const NUMBERS: &[&str] = &[
    "0",
    "7",
    "-12",
    "49",
    "123456789012345678",
    "9999999999999999999",
    "435.96",
    "1.5",
    "-0.25",
    "12.34567",
    "0.1",
    "1E-3",
    "1.2345678901234567E+20",
    " 7 ",
    "abc",
    "45680",
    "1",
    "59",
    "60",
    "61",
    "-1",
    "0.5",
    "45680.75",
    "2958465",
    "2958466",
    "1e10",
];

pub(super) fn col_name(c: usize) -> String {
    let mut c = c + 1;
    let mut s = Vec::new();
    while c > 0 {
        s.push(b'A' + ((c - 1) % 26) as u8);
        c = (c - 1) / 26;
    }
    s.reverse();
    String::from_utf8(s).unwrap()
}

/// One cell's XML at (row, col), 0-based; `r` writes its reference.
pub(super) fn cell(rng: &mut Rng, row: usize, col: usize, r: bool) -> String {
    let at = if r {
        format!(" r=\"{}{}\"", col_name(col), row + 1)
    } else {
        String::new()
    };
    match rng.below(22) {
        0..=8 => {
            let style = match rng.below(6) {
                0 | 1 => String::new(),
                k => format!(" s=\"{}\"", k - 1),
            };
            format!("<c{at}{style}><v>{}</v></c>", rng.pick(NUMBERS))
        }
        9 | 10 => {
            let i = rng.below(SHARED.len() + 2);
            let i = if rng.below(10) == 0 {
                format!(" {i} ")
            } else {
                i.to_string()
            };
            format!("<c{at} t=\"s\"><v>{i}</v></c>")
        }
        11 => format!(
            "<c{at} t=\"inlineStr\"><is>{}</is></c>",
            rng.pick(&[
                "<t>in</t>",
                "<r><t>a</t></r><r><t>b</t></r>",
                "<t>x &lt; y</t>",
                "<t/>",
                "<t>2026-02-30</t>",
                "<t>ph</t><rPh sb=\"0\" eb=\"1\"><t>ignored</t></rPh>"
            ])
        ),
        12 => format!(
            "<c{at} t=\"str\"><f>A1</f><v>{}</v></c>",
            rng.pick(&["txt", "12", ""])
        ),
        13 => format!("<c{at} t=\"b\"><v>{}</v></c>", rng.pick(&["1", "0", " 1"])),
        14 => format!("<c{at} t=\"e\"><v>{}</v></c>", rng.pick(&["#N/A", "#DIV/0!"])),
        15 => format!(
            "<c{at} t=\"d\"><v>{}</v></c>",
            rng.pick(&["2026-01-05T10:30:00", "2026-01-05", "garbage"])
        ),
        16 => format!("<c{at} s=\"1\"/>"),
        17 => format!("<c{at}><v></v></c>"),
        18 => format!("<c{at}><v><![CDATA[5]]></v></c><!-- x -->"),
        _ => format!("<c{at}><v>{}</v></c>", rng.below(1000)),
    }
}

/// A sheet of `cols` columns from (`r0`, `c0`): a header row, then `rows` rows, some blank.
/// `odd` adds a layout the fast path may not take (a cell outside the header's columns, a row
/// written out of order).
pub(super) fn sheet_rows(
    rng: &mut Rng,
    r0: usize,
    c0: usize,
    cols: usize,
    rows: usize,
    odd: bool,
) -> (String, Vec<String>) {
    let mut s = String::new();
    let mut names = Vec::new();
    s.push_str(&format!("<row r=\"{}\">", r0 + 1));
    for c in 0..cols {
        let name = match rng.below(10) {
            0 => {
                s.push_str(&format!(
                    "<c r=\"{}{}\"><v>{}</v></c>",
                    col_name(c0 + c),
                    r0 + 1,
                    c + 1
                ));
                (c + 1).to_string()
            }
            1 => {
                // a blank header (a cell without a value) when not the first one
                if c > 0 {
                    s.push_str(&format!("<c r=\"{}{}\" s=\"1\"/>", col_name(c0 + c), r0 + 1));
                    format!("Column{}", c + 1)
                } else {
                    s.push_str(&format!(
                        "<c r=\"{}{}\" t=\"inlineStr\"><is><t>H0</t></is></c>",
                        col_name(c0),
                        r0 + 1
                    ));
                    "H0".into()
                }
            }
            2 => {
                s.push_str(&format!(
                    "<c r=\"{}{}\" t=\"s\"><v>9</v></c>",
                    col_name(c0 + c),
                    r0 + 1
                ));
                "Dup".into()
            }
            _ => {
                let n = format!("H{c}");
                s.push_str(&format!(
                    "<c r=\"{}{}\" t=\"inlineStr\"><is><t>{n}</t></is></c>",
                    col_name(c0 + c),
                    r0 + 1
                ));
                n
            }
        };
        names.push(name);
    }
    s.push_str("</row>");
    let mut r = r0 + 1;
    for _ in 0..rows {
        // a blank row now and then (a gap in the row numbers, or a row of empty cells)
        match rng.below(12) {
            0 => r += 1,
            1 => {
                s.push_str(&format!(
                    "<row r=\"{}\"><c r=\"{}{}\"/></row>",
                    r + 1,
                    col_name(c0),
                    r + 1
                ));
                r += 1;
                continue;
            }
            _ => {}
        }
        let with_r = rng.below(8) != 0;
        if with_r {
            s.push_str(&format!("<row r=\"{}\">", r + 1));
        } else {
            s.push_str("<row>");
        }
        for c in 0..cols {
            // a missing cell now and then
            if rng.below(9) == 0 && with_r {
                continue;
            }
            let refs = with_r || c0 > 0 || rng.below(2) == 0;
            s.push_str(&cell(rng, r, c0 + c, refs));
        }
        s.push_str("</row>");
        r += 1;
    }
    if odd {
        match rng.below(3) {
            0 => s.push_str(&format!(
                "<row r=\"{}\"><c r=\"{}{}\"><v>1</v></c></row>",
                r + 2,
                col_name(c0 + cols + 1),
                r + 2
            )),
            1 if c0 > 0 => s.push_str(&format!(
                "<row r=\"{}\"><c r=\"A{}\"><v>1</v></c></row>",
                r + 2,
                r + 2
            )),
            _ => s.push_str(&format!(
                "<row r=\"{}\"><c r=\"{}{}\"><v>1</v></c></row>",
                r0 + 1,
                col_name(c0),
                r0 + 1
            )),
        }
    }
    (s, names)
}

fn options(dir: &TempDir, culture: Option<&str>, strict: bool) -> SourceOptions {
    SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        culture: culture.map(str::to_string),
        strict_errors: strict,
        ..SourceOptions::default()
    }
}

/// The Navigator's query of an item, with or without its header and type steps.
pub(super) fn query(
    p: &str,
    headers: &str,
    key: &str,
    promote: Option<&str>,
    types: &[(String, &str)],
    culture: Option<&str>,
) -> String {
    let mut s = format!(
        "let\n    Source = Excel.Workbook(File.Contents(\"{p}\"), {headers}, true),\n    Item = Source{{{key}}}[Data]"
    );
    let mut last = "Item";
    if let Some(o) = promote {
        s.push_str(&format!(
            ",\n    #\"Promoted Headers\" = Table.PromoteHeaders(Item, {o})"
        ));
        last = "#\"Promoted Headers\"";
    }
    if !types.is_empty() {
        let t: Vec<String> = types.iter().map(|(c, ty)| format!("{{\"{c}\", {ty}}}")).collect();
        let c = culture.map(|c| format!(", \"{c}\"")).unwrap_or_default();
        s.push_str(&format!(
            ",\n    #\"Changed Type\" = Table.TransformColumnTypes({last}, {{{}}}{c})",
            t.join(", ")
        ));
        last = "#\"Changed Type\"";
    }
    format!("{s}\nin\n    {last}")
}

#[test]
fn generated_workbooks_load_the_same_by_the_fast_path() {
    let mut rng = Rng(0x5eed_1234_abcd_0001);
    let mut taken = 0;
    let mut runs = 0;
    for round in 0..60 {
        let cols = 1 + rng.below(6);
        let (r0, c0) = if rng.below(3) == 0 { (2, 1) } else { (0, 0) };
        let odd = rng.below(6) == 0;
        let n = 5 + rng.below(60);
        let (rows_xml, names) = sheet_rows(&mut rng, r0, c0, cols, n, odd);
        let (other_xml, _) = sheet_rows(&mut rng, 0, 0, 2, 4, false);
        let range = format!(
            "{}{}:{}{}",
            col_name(c0),
            r0 + 1,
            col_name(c0 + cols - 1),
            r0 + 1 + rng.below(30)
        );
        let date1904 = rng.below(5) == 0;
        let book = xlsx(
            &[
                SheetSpec {
                    name: "S1".into(),
                    rows: rows_xml,
                    tables: vec![("T1".into(), range)],
                },
                SheetSpec {
                    name: "Other".into(),
                    rows: other_xml,
                    tables: Vec::new(),
                },
            ],
            SHARED,
            date1904,
        );
        let dir = TempDir::new("fastexcel");
        let path = dir.join("book.xlsx");
        std::fs::write(&path, &book).unwrap();
        let p = path.to_str().unwrap().replace('"', "\"\"");
        for _ in 0..4 {
            let table = rng.below(4) == 0;
            let key = match (table, rng.below(3)) {
                (true, _) => "[Item=\"T1\",Kind=\"Table\"]",
                (false, 0) => "[Kind=\"Sheet\",Item=\"S1\"]",
                (false, _) => "[Item=\"S1\",Kind=\"Sheet\"]",
            };
            let headers = rng.pick(&["null", "null", "true", "false"]);
            let promote = match rng.below(4) {
                0 => None,
                1 => Some("[PromoteAllScalars=true, Culture=\"fr-FR\"]"),
                _ => Some("[PromoteAllScalars=true]"),
            };
            let mut types: Vec<(String, &str)> = Vec::new();
            // the names the item has: its header row's when one row is promoted
            let promoted = usize::from(table || headers == "true") + usize::from(promote.is_some());
            let cols_named: Vec<String> = if promoted == 1 {
                names.clone()
            } else {
                (1..=names.len()).map(|i| format!("Column{i}")).collect()
            };
            if promoted < 2 && rng.below(5) != 0 {
                for n in &cols_named {
                    if rng.below(4) != 0 && !types.iter().any(|(m, _)| m == n) {
                        types.push((n.clone(), rng.pick(TYPES)));
                    }
                }
            }
            let culture = rng.pick(&["", "", "en-US", "fr-FR"]);
            let culture = (!culture.is_empty()).then_some(culture);
            let model_culture = rng.pick(&["en-US", "fr-FR", "de-DE"]);
            let strict = rng.below(5) == 0;
            let q = query(&p, headers, key, promote, &types, culture);
            let opts = options(&dir, Some(model_culture), strict);
            runs += 1;
            if compare(excel_fast, &q, &opts, true) {
                taken += 1;
            }
            let _ = round;
        }
    }
    // the plain shapes are taken; odd layouts and values the evaluator reports fall back
    assert!(taken * 2 > runs, "fast path taken {taken} times of {runs}");
}

/// The bench's workbook in small: a header row, a date column (a date style), whole numbers
/// and amounts, and the Navigator's query.
fn bench_book(rows: usize) -> (TempDir, String) {
    let mut s = String::from("<row r=\"1\">");
    for (i, n) in ["Date", "ProduitKey", "Quantite", "Montant"].iter().enumerate() {
        s.push_str(&format!(
            "<c r=\"{}1\" t=\"inlineStr\"><is><t>{n}</t></is></c>",
            col_name(i)
        ));
    }
    s.push_str("</row>");
    for r in 2..rows + 2 {
        s.push_str(&format!(
            "<row r=\"{r}\"><c r=\"A{r}\" s=\"1\"><v>{}</v></c><c r=\"B{r}\"><v>{}</v></c><c r=\"C{r}\"><v>{}</v></c><c r=\"D{r}\"><v>{}.{}</v></c></row>",
            44000 + r,
            r % 997,
            r % 7,
            r * 3,
            r % 100
        ));
    }
    let dir = TempDir::new("fastexcel-bench");
    let path = dir.join("Ventes.xlsx");
    std::fs::write(
        &path,
        xlsx(
            &[SheetSpec {
                name: "Ventes".into(),
                rows: s,
                tables: Vec::new(),
            }],
            &[],
            false,
        ),
    )
    .unwrap();
    let p = path.to_str().unwrap().replace('"', "\"\"");
    (dir, p)
}

#[test]
fn the_navigators_query_of_a_sheet_takes_the_fast_path() {
    let (dir, p) = bench_book(300);
    let types: Vec<(String, &str)> = vec![
        ("Date".into(), "type date"),
        ("ProduitKey".into(), "Int64.Type"),
        ("Quantite".into(), "Int64.Type"),
        ("Montant".into(), "Currency.Type"),
    ];
    let key = "[Item=\"Ventes\",Kind=\"Sheet\"]";
    for (headers, promote) in [("null", Some("[PromoteAllScalars=true]")), ("true", None)] {
        for types in [&types[..], &[]] {
            for strict in [false, true] {
                let q = query(&p, headers, key, promote, types, None);
                assert!(compare(excel_fast, &q, &options(&dir, None, strict), false));
            }
        }
    }
    // the row cap holds
    let mut opts = options(&dir, None, false);
    opts.limits.max_rows = 100;
    let q = query(&p, "null", key, Some("[PromoteAllScalars=true]"), &types, None);
    assert!(compare(excel_fast, &q, &opts, false));
}

/// G137: a long sheet's rows reach a refresh's sink in chunks as they are read, not in one table
/// at the end; the chunks, end to end, are the whole read (`compare`).
#[test]
fn a_long_sheets_rows_reach_the_sink_in_chunks() {
    let rows = 150_000;
    let (dir, p) = bench_book(rows);
    let types: Vec<(String, &str)> = vec![
        ("Date".into(), "type date"),
        ("ProduitKey".into(), "Int64.Type"),
        ("Quantite".into(), "Int64.Type"),
        ("Montant".into(), "Currency.Type"),
    ];
    let key = "[Item=\"Ventes\",Kind=\"Sheet\"]";
    let q = query(&p, "null", key, Some("[PromoteAllScalars=true]"), &types, None);
    let opts = options(&dir, None, false);
    assert!(compare(excel_fast, &q, &opts, false));
    let main = parser::parse(&q, &opts.limits).unwrap();
    let mut sizes = Vec::new();
    let mut sink = |t: crate::Chunk, _: &[usize]| -> Result<(), Error> {
        sizes.push(t.row_count());
        Ok(())
    };
    let mut interp = eval::Interp::new(&opts, Vec::new());
    let got = excel_fast(&main, &mut interp, &opts, Some(&mut sink));
    assert!(matches!(got, Some(Ok((_, n))) if n == rows), "{got:?}");
    assert!(sizes.len() > 1, "{sizes:?}");
    assert_eq!(sizes.iter().sum::<usize>(), rows);
}

/// G137, G138: a workbook file's worksheets, inflated as they are read (and stopped after the
/// first rows wanted, with the used range kept for the next read of the same sheet), give what
/// the workbook read whole in memory gives: every item, whole and its first rows, twice.
#[test]
fn generated_workbooks_read_from_the_file_as_from_memory() {
    let mut rng = Rng(0x5eed_1234_abcd_0138);
    for _ in 0..25 {
        let cols = 1 + rng.below(5);
        let (r0, c0) = if rng.below(3) == 0 { (2, 1) } else { (0, 0) };
        let odd = rng.below(4) == 0;
        let n = 5 + rng.below(80);
        let (rows_xml, _) = sheet_rows(&mut rng, r0, c0, cols, n, odd);
        let other_odd = rng.below(2) == 0;
        let (other_xml, _) = sheet_rows(&mut rng, 0, 0, 2, 4, other_odd);
        let range = format!(
            "{}{}:{}{}",
            col_name(c0),
            r0 + 1,
            col_name(c0 + cols - 1),
            r0 + 1 + rng.below(30)
        );
        let book = xlsx(
            &[
                SheetSpec {
                    name: "S1".into(),
                    rows: rows_xml,
                    tables: vec![("T1".into(), range)],
                },
                SheetSpec {
                    name: "Other".into(),
                    rows: other_xml,
                    tables: Vec::new(),
                },
            ],
            SHARED,
            rng.below(5) == 0,
        );
        let book = with_names(&book, &names_xml(&mut rng, r0, c0, cols));
        let dir = TempDir::new("fastexcel-stream");
        let path = dir.join("book.xlsx");
        std::fs::write(&path, &book).unwrap();
        let p = path.to_str().unwrap().replace('"', "\"\"");
        let opts = options(&dir, Some("en-US"), false);
        let file = format!("File.Contents(\"{p}\")");
        let memory = format!("Binary.Combine({{{file}}})");
        let headers = rng.pick(&["null", "true"]);
        for key in [
            "[Item=\"S1\",Kind=\"Sheet\"]",
            "[Item=\"Other\",Kind=\"Sheet\"]",
            "[Item=\"T1\",Kind=\"Table\"]",
            "[Item=\"Closed\",Kind=\"DefinedName\"]",
            "[Item=\"Columns\",Kind=\"DefinedName\"]",
        ] {
            for wrap in [
                "{}",
                "Table.FirstN({}, 1)",
                "Table.FirstN({}, 3)",
                "Table.FirstN({}, 3)",
            ] {
                let q = |src: &str| {
                    wrap.replace(
                        "{}",
                        &format!("Excel.Workbook({src}, {headers}, true){{{key}}}[Data]"),
                    )
                };
                let a = load_m_with(&q(&file), &opts);
                let b = load_m_with(&q(&memory), &opts);
                assert_eq!(a, b, "{}", q(&file));
            }
        }
    }
}
