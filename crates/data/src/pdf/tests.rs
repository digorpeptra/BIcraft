//! The PDF reader on files the test writer builds: text in rows and columns, page ranges, the
//! compressed file structure, CID fonts with a ToUnicode map, encodings and their refusals,
//! damaged and hostile files; tables found in pages (aligned, ruled, across pages) and pages where
//! none is.

use super::testpdf::{Writer, document, helvetica, line, rows_at, ruled_grid, simple, table_page, text};
use super::*;

fn s(v: &str) -> Option<String> {
    Some(v.to_string())
}

fn expected_table() -> Vec<Vec<Option<String>>> {
    vec![
        vec![s("Fruit list"), None],
        vec![s("Name"), s("Amount")],
        vec![s("Apple"), s("12")],
        vec![s("Pear tree"), s("3")],
    ]
}

fn read(bytes: &[u8]) -> Vec<Page> {
    pages(bytes, &Caps::default(), &Options::default()).unwrap()
}

#[test]
fn a_page_reads_as_rows_and_columns() {
    let file = simple(&[&table_page()]);
    let p = read(&file);
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].number, 1);
    assert_eq!(p[0].rows, Ok(expected_table()));
}

#[test]
fn page_ranges_select_pages() {
    let file = simple(&[
        &text(72.0, 700.0, "one"),
        &text(72.0, 700.0, "two"),
        &text(72.0, 700.0, "three"),
    ]);
    let all = read(&file);
    assert_eq!(all.len(), 3);
    let second = Options {
        first: 2,
        last: Some(2),
        ..Options::default()
    };
    let some = pages(&file, &Caps::default(), &second).unwrap();
    assert_eq!(some.len(), 1);
    assert_eq!(some[0].number, 2);
    assert_eq!(some[0].rows, Ok(vec![vec![s("two")]]));
}

#[test]
fn compressed_streams_xref_streams_and_object_streams_read_the_same() {
    let mut w = Writer::new();
    let root = document(&mut w, &[table_page().into_bytes()], &helvetica(), true);
    // the font (1), the page tree (2), the page (4) and the catalog in the object stream
    let file = w.finish_compressed(root, &[1, 2, 4, root]);
    assert_eq!(read(&file)[0].rows, Ok(expected_table()));
}

#[test]
fn a_file_whose_offsets_are_wrong_is_rebuilt_by_scanning() {
    let mut file = simple(&[&table_page()]);
    // an incremental-update-like prefix shifts every offset
    file.splice(9..9, b"%junk junk junk\n".iter().copied());
    assert_eq!(read(&file)[0].rows, Ok(expected_table()));
}

#[test]
fn kerning_and_spacing_operators_place_text() {
    let content = "BT /F1 10 Tf 72 700 Td [(Na) 20 (me) -3000 (Amount)] TJ ET\n\
        BT /F1 10 Tf 72 686 Td (Apple) Tj 60 0 Td (12) Tj ET\n";
    let p = read(&simple(&[content]));
    assert_eq!(
        p[0].rows,
        Ok(vec![vec![s("Name"), s("Amount")], vec![s("Apple"), s("12")]])
    );
}

#[test]
fn a_cid_font_with_a_to_unicode_map_reads() {
    let mut w = Writer::new();
    let cmap = b"/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n\
        1 begincodespacerange <0000> <FFFF> endcodespacerange\n\
        2 beginbfchar <0003> <0048> <0004> <00E9> endbfchar\n\
        1 beginbfrange <0010> <0012> <0061> endbfrange endcmap end end";
    let to_unicode = w.add(Writer::stream("", cmap));
    let descendant =
        w.add("<< /Type /Font /Subtype /CIDFontType2 /BaseFont /ABCDEF+Sans /DW 500 /W [3 [600 600]] >>");
    let font = format!(
        "<< /Type /Font /Subtype /Type0 /BaseFont /ABCDEF+Sans /Encoding /Identity-H \
         /DescendantFonts [{descendant} 0 R] /ToUnicode {to_unicode} 0 R >>"
    );
    let content = b"BT /F1 10 Tf 72 700 Td <0003000400100011 0012> Tj ET".to_vec();
    let root = document(&mut w, &[content], &font, false);
    let p = read(&w.finish(root, ""));
    assert_eq!(p[0].rows, Ok(vec![vec![s("Héabc")]]));
}

#[test]
fn a_cid_font_without_a_to_unicode_map_is_refused_for_its_page() {
    let mut w = Writer::new();
    let descendant = w.add("<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Sans >>");
    let font = format!(
        "<< /Type /Font /Subtype /Type0 /BaseFont /Sans /Encoding /Identity-H /DescendantFonts [{descendant} 0 R] >>"
    );
    let root = document(
        &mut w,
        &[b"BT /F1 10 Tf 72 700 Td <0003> Tj ET".to_vec()],
        &font,
        false,
    );
    let p = read(&w.finish(root, ""));
    let why = p[0].rows.clone().unwrap_err();
    assert!(why.contains("ToUnicode"), "{why}");
}

#[test]
fn differences_name_glyphs_and_unknown_names_are_refused() {
    let font = |diffs: &str| {
        format!(
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /FirstChar 32 /Widths [500] \
             /Encoding << /Type /Encoding /BaseEncoding /WinAnsiEncoding /Differences [{diffs}] >> >>"
        )
    };
    let mut w = Writer::new();
    let root = document(
        &mut w,
        &[b"BT /F1 10 Tf 72 700 Td (ABC) Tj ET".to_vec()],
        &font("65 /eacute /uni20AC"),
        false,
    );
    assert_eq!(read(&w.finish(root, ""))[0].rows, Ok(vec![vec![s("é€C")]]));
    let mut w = Writer::new();
    let root = document(
        &mut w,
        &[b"BT /F1 10 Tf 72 700 Td (AB) Tj ET".to_vec()],
        &font("66 /g17"),
        false,
    );
    let why = read(&w.finish(root, ""))[0].rows.clone().unwrap_err();
    assert!(why.contains("g17"), "{why}");
}

#[test]
fn a_symbolic_font_without_an_encoding_is_refused_for_its_page() {
    let mut w = Writer::new();
    let descriptor = w.add("<< /Type /FontDescriptor /FontName /Dings /Flags 4 >>");
    let font =
        format!("<< /Type /Font /Subtype /TrueType /BaseFont /Dings /FontDescriptor {descriptor} 0 R >>");
    let root = document(
        &mut w,
        &[b"BT /F1 10 Tf 72 700 Td (A) Tj ET".to_vec()],
        &font,
        false,
    );
    let why = read(&w.finish(root, ""))[0].rows.clone().unwrap_err();
    assert!(why.contains("built-in encoding"), "{why}");
}

/// The encodings that fonts carry in themselves, as TeX's do: a Type 1 program's array, a Compact Font Format
/// program's table, alone or under the file's `Differences`.
#[test]
fn an_embedded_fonts_own_encoding_is_read() {
    let type1 = b"%!PS-AdobeFont-1.0: Tiny\n/Encoding 256 array\n0 1 255 {1 index exch /.notdef put} for\n\
        dup 1 /A put\ndup 2 /p put\ndup 3 /l put\ndup 4 /e put\ndup 5 /ffi put\nreadonly def\n\
        currentdict end\ncurrentfile eexec\ndup 1 /Z put";
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pdf");
    let cff = std::fs::read(dir.join("tiny.cff")).unwrap();
    // (some glyphs of the second program are at other codes: a ligature's name and a letter's)
    let content = |last: &str| format!("BT /F1 10 Tf 72 700 Td <0102020304> Tj 200 0 Td <{last}> Tj ET");
    for (key, program, last, want) in [
        ("FontFile", type1.as_slice(), "05", "\u{fb03}"),
        ("FontFile3", &cff, "054142", "\u{fb03}7Ł"),
    ] {
        for (encoding, want) in [
            ("", want.to_string()),
            (
                "/Encoding << /Differences [5 /B] >>",
                want.replace('\u{fb03}', "B"),
            ),
        ] {
            let mut w = Writer::new();
            let file = w.add(Writer::flate("/Subtype /Type1C", program));
            let d = w.add(format!("<< /Type /FontDescriptor /Flags 4 /{key} {file} 0 R >>"));
            let font = format!(
                "<< /Type /Font /Subtype /Type1 /BaseFont /ABCDEF+Tiny {encoding} /FirstChar 0 /LastChar 255 \
                 /Widths [{}] /FontDescriptor {d} 0 R >>",
                "500 ".repeat(256)
            );
            let root = document(&mut w, &[content(last).into_bytes()], &font, false);
            let rows = read(&w.finish(root, ""))[0].rows.clone();
            assert_eq!(rows, Ok(vec![vec![s("Apple"), s(&want)]]), "{key} {encoding}");
        }
    }
    for n in 0..cff.len() {
        let mut damaged = cff.clone();
        damaged[n] = damaged[n].wrapping_mul(7).wrapping_add(113);
        let _ = super::builtin::cff(&damaged);
        let _ = super::builtin::cff(&cff[..n]);
    }
}

/// Text that no reader shows: beside the page, outside a clipping path, in a layer that is off, white on the
/// paper. White text on a dark ground, and what comes after the clip or the layer, is there.
#[test]
fn text_that_does_not_show_is_left_out() {
    let hidden = [
        text(-300.0, 700.0, "beside"),
        text(72.0, 900.0, "above"),
        format!("q 72 600 100 50 re W n {} Q\n", text(300.0, 620.0, "clipped")),
        format!("/OC /L1 BDC {} EMC\n", text(72.0, 640.0, "layer")),
        format!(
            "/OC /M1 BDC /P << >> BDC {} EMC EMC\n",
            text(72.0, 640.0, "layers")
        ),
        format!("q 1 g {} Q\n", text(72.0, 660.0, "white")),
        format!("q 1 1 1 rg {} Q\n", text(72.0, 660.0, "white")),
    ];
    let shown = [
        format!(
            "0 0 0.4 rg 70 695 300 14 re f 1 g {} 0 g\n",
            text(72.0, 700.0, "Name")
        ),
        format!(
            "q 0 g 1 G 300 700 m 500 700 l 30 w S 0 G 200 703 m 300 703 l 20 w S 1 g {} Q\n",
            text(210.0, 700.0, "Units")
        ),
        format!(
            "q 60 670 400 30 re W n {} {} Q\n",
            text(72.0, 680.0, "Nut"),
            text(210.0, 680.0, "4")
        ),
        format!("/OC /L2 BDC {} EMC\n", text(72.0, 660.0, "Bolt")),
        text(210.0, 660.0, "7"),
    ];
    let content = format!("{}{}", hidden.concat(), shown.concat());
    let mut w = Writer::new();
    document(&mut w, &[content.into_bytes()], &helvetica(), false);
    let (off, on) = (
        w.add("<< /Type /OCG /Name (a) >>"),
        w.add("<< /Type /OCG /Name (b) >>"),
    );
    let layers = w.add(format!("<< /Type /OCMD /OCGs [{off} 0 R] >>"));
    w.set(
        2,
        format!(
            "<< /Type /Pages /Kids [4 0 R] /Count 1 /Resources << /Font << /F1 1 0 R >> \
             /Properties << /L1 {off} 0 R /L2 {on} 0 R /M1 {layers} 0 R >> >> >>"
        ),
    );
    let root = w.add(format!(
        "<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [{off} 0 R {on} 0 R] /D << /OFF [{off} 0 R] >> >> >>"
    ));
    let rows = read(&w.finish(root, ""))[0].rows.clone();
    let want = [["Name", "Units"], ["Nut", "4"], ["Bolt", "7"]];
    assert_eq!(
        rows,
        Ok(want.iter().map(|r| r.iter().map(|c| s(c)).collect()).collect())
    );
    // all of it white: the ground was not seen
    let page = read(&simple(&[&format!("1 g {}", table_page())]));
    assert_eq!(page[0].rows, Ok(expected_table()));
}

#[test]
fn text_in_a_form_xobject_is_read() {
    let mut w = Writer::new();
    let form = w.add(Writer::stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 600 800] /Matrix [1 0 0 1 0 -14]",
        text(72.0, 700.0, "Inside").as_bytes(),
    ));
    let font = w.add(helvetica());
    let content = format!("{}/Fm1 Do\n", text(72.0, 700.0, "Outside"));
    let c = w.add(Writer::stream("", content.as_bytes()));
    let page = w.add(format!(
        "<< /Type /Page /Parent 5 0 R /Contents {c} 0 R /Resources << /Font << /F1 {font} 0 R >> /XObject << /Fm1 {form} 0 R >> >> >>"
    ));
    let tree = w.add(format!("<< /Type /Pages /Kids [{page} 0 R] /Count 1 >>"));
    assert_eq!(tree, 5);
    let root = w.add(format!("<< /Type /Catalog /Pages {tree} 0 R >>"));
    let p = read(&w.finish(root, ""));
    assert_eq!(p[0].rows, Ok(vec![vec![s("Outside")], vec![s("Inside")]]));
}

#[test]
fn a_page_of_images_only_says_it_has_no_text() {
    let content = "q 600 0 0 800 0 0 cm BI /W 1 /H 1 /CS /G /BPC 8 ID \x00 EI Q";
    let p = read(&simple(&[content, ""]));
    let why = p[0].rows.clone().unwrap_err();
    assert!(why.contains("only images"), "{why}");
    // a blank page is an empty table
    assert_eq!(p[1].rows, Ok(vec![]));
}

/// Files that open without a password in any reader, encrypted by another program in each way there is, and one
/// that asks for its password.
#[test]
fn encrypted_files_open_with_an_empty_password() {
    let fixture = |name: &str| {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pdf");
        std::fs::read(dir.join(format!("{name}.pdf"))).unwrap()
    };
    let read = |file: &[u8]| pages(file, &Caps::default(), &Options::default());
    for name in [
        "rc4-40",
        "rc4-128",
        "rc4-filters",
        "aes-128",
        "aes-256",
        "aes-256-r5",
    ] {
        let mut file = fixture(name);
        let whole = read(&file).unwrap_or_else(|e| panic!("{name}: {e}"));
        let rows = &whole[0].tables[0].rows;
        let cells: Vec<Vec<&str>> = rows
            .iter()
            .map(|r| r.iter().map(|c| c.as_deref().unwrap_or("")).collect())
            .collect();
        let expected = [
            ["Item", "Units"],
            ["Apple", "3"],
            ["Pear", "12"],
            ["Plum (red)", "7"],
        ];
        assert_eq!(cells, expected, "{name}");
        // without the offset of its cross-reference, which is made again from the objects
        let at = super::doc::find(&file, b"startxref", 0).unwrap();
        file.truncate(at);
        assert_eq!(read(&file).as_ref(), Ok(&whole), "{name}");
        for n in (0..file.len()).step_by(7) {
            let mut damaged = file.clone();
            damaged[n] ^= 0x15;
            let _ = read(&damaged);
        }
    }
    let why = read(&fixture("password")).unwrap_err().to_string();
    assert!(why.contains("protected by a password"), "{why}");
}

#[test]
fn hostile_files_are_errors_never_panics() {
    assert!(pages(b"not a pdf", &Caps::default(), &Options::default()).is_err());
    assert!(pages(b"%PDF-1.7\n", &Caps::default(), &Options::default()).is_err());
    let file = simple(&[&table_page()]);
    // every cut of the file
    for n in 0..file.len() {
        let _ = pages(&file[..n], &Caps::default(), &Options::default());
    }
    // a page tree that refers to itself, and deep nesting
    let mut w = Writer::new();
    let tree = w.reserve();
    w.set(
        tree,
        format!("<< /Type /Pages /Kids [{tree} 0 R {tree} 0 R] /Count 2 >>"),
    );
    let root = w.add(format!("<< /Type /Catalog /Pages {tree} 0 R >>"));
    assert_eq!(
        pages(&w.finish(root, ""), &Caps::default(), &Options::default()),
        Ok(vec![])
    );
    // a stream that inflates past the cap
    let mut w = Writer::new();
    let big = vec![b' '; 1 << 16];
    let root = document(&mut w, &[big], &helvetica(), true);
    let caps = Caps {
        max_stream_bytes: 1000,
        ..Caps::default()
    };
    assert!(matches!(
        pages(&w.finish(root, ""), &caps, &Options::default()),
        Err(PdfError::Limit(_))
    ));
    // too many operators
    let many = "q Q ".repeat(10_000);
    let caps = Caps {
        max_ops: 1000,
        ..Caps::default()
    };
    assert!(matches!(
        pages(&simple(&[&many]), &caps, &Options::default()),
        Err(PdfError::Limit(_))
    ));
}

fn found(file: &[u8], multi: bool) -> Vec<Vec<Vec<Option<String>>>> {
    tables(&read(file), multi).into_iter().map(|t| t.rows).collect()
}

#[test]
fn aligned_text_is_a_table() {
    // the title is not part of it: it overlaps no column of its own
    let file = simple(&[&table_page()]);
    assert_eq!(
        found(&file, true),
        vec![vec![
            vec![s("Name"), s("Amount")],
            vec![s("Apple"), s("12")],
            vec![s("Pear tree"), s("3")],
        ]]
    );
}

/// Without lines: rows set far apart at one distance, a text that goes on under itself in its cell, and a
/// row left alone at the top of the next page.
#[test]
fn rows_without_lines_are_kept_whole_and_together() {
    let xs = [72.0, 200.0, 320.0];
    let far = |rows: &[&[&str]], step: f64| -> String {
        let one = |(r, row): (usize, &&[&str])| rows_at(&xs, 700.0 - step * r as f64, &[*row]);
        rows.iter().enumerate().map(one).collect()
    };
    let rows: [&[&str]; 4] = [
        &["Item", "Place", "Units"],
        &["Nut", "Lyon", "4"],
        &["Bolt", "Nice", "12"],
        &["Nail", "Metz", "7"],
    ];
    let want = vec![cells(&[
        "Item|Place|Units",
        "Nut|Lyon|4",
        "Bolt|Nice|12",
        "Nail|Metz|7",
    ])];
    for step in [20.0, 34.0, 50.0] {
        assert_eq!(found(&simple(&[&far(&rows, step)]), true), want, "{step}");
    }
    // two lines far apart are not rows
    assert!(found(&simple(&[&far(&rows[..2], 50.0)]), true).is_empty());

    let line = |y: f64, row: &[&str]| rows_at(&xs, y, &[row]);
    let wrapped = [
        line(700.0, &["Item", "Place", "Units"]),
        line(678.0, &["Nut", "Lyon, near", "4"]),
        line(666.0, &["", "the station", ""]),
        line(644.0, &["Bolt with a", "Nice", "12"]),
        line(632.0, &["long name", "", ""]),
        line(610.0, &["Nail", "Metz", "7"]),
        line(598.0, &["in steel", "", ""]),
    ];
    let want = vec![cells(&[
        "Item|Place|Units",
        "Nut|Lyon, near the station|4",
        "Bolt with a long name|Nice|12",
        "Nail in steel|Metz|7",
    ])];
    assert_eq!(found(&simple(&[&wrapped.concat()]), true), want);
    // rows of groups set apart are rows
    let groups = [
        line(700.0, &["Item", "Place", "Units"]),
        line(688.0, &["Nut", "Lyon", "4"]),
        line(666.0, &["Bolt", "Nice", "12"]),
        line(654.0, &["Nail", "", "7"]),
    ];
    assert_eq!(found(&simple(&[&groups.concat()]), true)[0].len(), 4);

    let first = far(&rows, 20.0);
    let alone = simple(&[&first, &line(740.0, &["Screw", "Pau", "30"])]);
    assert_eq!(found(&alone, true)[0].len(), 5);
    let heading = simple(&[&first, &line(740.0, &["Stock", "2026", "Page 2"])]);
    assert_eq!(found(&heading, true)[0].len(), 4);
}

#[test]
fn a_ruled_grid_is_a_table_with_its_cells() {
    // cells so close that their texts are one cell for the aligned rule, an empty cell, a cell
    // of two words, and a title above the grid
    let page = format!(
        "{}{}",
        text(72.0, 760.0, "Stock"),
        ruled_grid(
            72.0,
            740.0,
            45.0,
            &[
                &["Item", "Qty", "Bin"],
                &["Nut", "", "A"],
                &["Big bolt", "7", "B"]
            ]
        )
    );
    let file = simple(&[&page]);
    assert_eq!(
        found(&file, true),
        vec![vec![
            vec![s("Item"), s("Qty"), s("Bin")],
            vec![s("Nut"), None, s("A")],
            vec![s("Big bolt"), s("7"), s("B")],
        ]]
    );
    // the page row still has all its text
    let rows = read(&file)[0].rows.clone().unwrap();
    assert_eq!(rows.first().and_then(|r| r.first().cloned()), Some(s("Stock")));
}

#[test]
fn a_page_without_a_table_has_none() {
    // a title, paragraph lines, an underline and a lone rectangle draw no table
    let page = [
        text(72.0, 760.0, "Report"),
        "72 755 200 0.5 re f\n72 600 300 100 re S\n".to_string(),
        text(72.0, 700.0, "First line of a paragraph that runs on"),
        text(72.0, 686.0, "and its second line."),
    ]
    .concat();
    assert!(found(&simple(&[&page]), true).is_empty());
}

#[test]
fn a_table_continued_on_the_next_page_is_joined() {
    let header = [text(72.0, 700.0, "Name"), text(200.0, 700.0, "Amount")].concat();
    let first = format!(
        "{header}{}{}",
        text(72.0, 686.0, "Apple"),
        text(200.0, 686.0, "12")
    );
    // the header printed again, then the rest of the rows
    let second = format!(
        "{}{}{}{}{}",
        header.replace(" 700 ", " 760 "),
        text(72.0, 746.0, "Pear"),
        text(200.0, 746.0, "3"),
        text(72.0, 732.0, "Plum"),
        text(200.0, 732.0, "5")
    );
    let file = simple(&[&first, &second]);
    assert_eq!(
        found(&file, true),
        vec![vec![
            vec![s("Name"), s("Amount")],
            vec![s("Apple"), s("12")],
            vec![s("Pear"), s("3")],
            vec![s("Plum"), s("5")],
        ]]
    );
    assert_eq!(found(&file, false).len(), 2);
    // a table with other columns is not joined
    let other = [
        text(72.0, 760.0, "A"),
        text(400.0, 760.0, "B"),
        text(72.0, 746.0, "1"),
        text(400.0, 746.0, "2"),
    ]
    .concat();
    assert_eq!(found(&simple(&[&first, &other]), true).len(), 2);
}

#[test]
fn a_huge_ruled_grid_is_not_a_table() {
    // 3000 vertical and 3000 horizontal lines 3 units apart
    let mut page = String::new();
    for i in 0..3000 {
        let p = 10.0 + 3.0 * f64::from(i);
        page.push_str(&format!("{p} 0 m {p} 9010 l S 0 {p} m 9010 {p} l S\n"));
    }
    page.push_str(&text(72.0, 700.0, "x"));
    let p = read(&simple(&[&page]));
    assert!(p[0].tables.is_empty());
}

/// Rows of cells written `a|b|c`, an empty cell for none.
fn cells(rows: &[&str]) -> Vec<Vec<Option<String>>> {
    let cell = |c: &str| (!c.is_empty()).then(|| c.to_string());
    rows.iter().map(|r| r.split('|').map(cell).collect()).collect()
}

fn found_strictly(file: &[u8]) -> Vec<Vec<Vec<Option<String>>>> {
    let options = Options {
        enforce_border_lines: true,
        ..Options::default()
    };
    let pages = pages(file, &Caps::default(), &options).unwrap();
    tables(&pages, true).into_iter().map(|t| t.rows).collect()
}

/// The lines of a grid 20 high per row from (72, 700) down, its columns 60 wide, but the sides
/// `left_out`: (row, column, whether the side is the cell's bottom, else its right).
fn grid_but(rows: usize, cols: usize, left_out: &[(usize, usize, bool)]) -> String {
    let (x, y) = (
        |c: usize| 72.0 + 60.0 * c as f64,
        |r: usize| 700.0 - 20.0 * r as f64,
    );
    let mut out = line(x(0), y(0), x(cols), y(0)) + &line(x(0), y(0), x(0), y(rows));
    for r in 0..rows {
        for c in 0..cols {
            if !left_out.contains(&(r, c, true)) {
                out.push_str(&line(x(c), y(r + 1), x(c + 1), y(r + 1)));
            }
            if !left_out.contains(&(r, c, false)) {
                out.push_str(&line(x(c + 1), y(r), x(c + 1), y(r + 1)));
            }
        }
    }
    out
}

/// The columns of [`grid_but`]'s texts.
const AT: [f64; 4] = [76.0, 136.0, 196.0, 256.0];

#[test]
fn a_merged_cell_keeps_its_text_whole_in_its_first_cell() {
    // a title in the middle of three merged columns and a remark that runs across them; a label
    // over two rows, drawn at the bottom of its cell as spreadsheets do, and one in its middle
    let merged = [
        (0, 0, false),
        (0, 1, false),
        (6, 0, false),
        (6, 1, false),
        (2, 0, true),
        (4, 0, true),
    ];
    let rows: [&[&str]; 6] = [
        &["", "Sales"],
        &["Region", "Item", "Qty"],
        &["", "Nut", "4"],
        &["North", "Bolt", "7"],
        &["", "Nut", "5"],
        &["", "Bolt", "1"],
    ];
    let page = [
        grid_but(7, 3, &merged),
        rows_at(&AT, 686.0, &rows),
        text(76.0, 596.0, "South"),
        text(100.0, 566.0, "Counted in December"),
    ]
    .concat();
    let want = cells(&[
        "Sales||",
        "Region|Item|Qty",
        "North|Nut|4",
        "|Bolt|7",
        "South|Nut|5",
        "|Bolt|1",
        "Counted in December||",
    ]);
    let file = simple(&[&page]);
    assert_eq!(found(&file, true), vec![want.clone()]);
    assert_eq!(found_strictly(&file), vec![want]);
}

#[test]
fn cells_merged_in_most_of_a_row_are_merged_in_a_table_ruled_throughout() {
    // the line under the second row runs along the last of three columns only
    let rows: [&[&str]; 4] = [
        &["Region", "City", "Qty"],
        &["", "", "4"],
        &["North", "Lille", "7"],
        &["South", "Nice", "5"],
    ];
    let page = grid_but(4, 3, &[(1, 0, true), (1, 1, true)]) + &rows_at(&AT, 686.0, &rows);
    assert_eq!(
        found(&simple(&[&page]), true),
        vec![cells(&[
            "Region|City|Qty",
            "North|Lille|4",
            "||7",
            "South|Nice|5"
        ])]
    );
}

#[test]
fn inner_borders_alone_make_the_outer_cells_too() {
    let mut page = String::new();
    for i in 1..4 {
        let at = f64::from(i);
        page.push_str(&line(72.0, 700.0 - 20.0 * at, 312.0, 700.0 - 20.0 * at));
        page.push_str(&line(72.0 + 60.0 * at, 700.0, 72.0 + 60.0 * at, 620.0));
    }
    let rows: [&[&str]; 4] = [
        &["Item", "Qty", "Bin", "Note"],
        &["Nut", "4", "A", "steel"],
        &["Bolt", "", "B", ""],
        &["Pin", "2", "C", "brass"],
    ];
    page.push_str(&rows_at(&AT, 686.0, &rows));
    assert_eq!(
        found(&simple(&[&page]), true),
        vec![cells(&[
            "Item|Qty|Bin|Note",
            "Nut|4|A|steel",
            "Bolt||B|",
            "Pin|2|C|brass"
        ])]
    );
}

/// A frame with lines between its columns and under its header only.
fn columns_ruled(rows: &[&[&str]]) -> String {
    let bottom = 684.0 - 20.0 * rows.len() as f64;
    let mut out = line(72.0, 700.0, 252.0, 700.0) + &line(72.0, 680.0, 252.0, 680.0);
    out.push_str(&line(72.0, bottom, 252.0, bottom));
    for x in [72.0, 132.0, 192.0, 252.0] {
        out.push_str(&line(x, 700.0, x, bottom));
    }
    out + &rows_at(&AT, 686.0, rows)
}

#[test]
fn records_without_lines_between_them_are_rows_unless_lines_are_enforced() {
    // a record's second line of description is a row of its own
    let page = columns_ruled(&[
        &["Item", "Note", "Price"],
        &["Nut", "steel", "4.50"],
        &["Bolt", "long", "7"],
        &["", "thread", ""],
        &["Screw", "", "12.10"],
    ]);
    let file = simple(&[&page]);
    assert_eq!(
        found(&file, true),
        vec![cells(&[
            "Item|Note|Price",
            "Nut|steel|4.50",
            "Bolt|long|7",
            "|thread|",
            "Screw||12.10"
        ])]
    );
    assert_eq!(
        found_strictly(&file),
        vec![cells(&[
            "Item|Note|Price",
            "Nut Bolt Screw|steel long thread|4.50 7 12.10"
        ])]
    );
}

#[test]
fn a_record_whose_cells_hold_several_lines_stays_one_row() {
    // a name on one line beside three telephone numbers, then on two beside two
    let header: &[&str] = &["Name", "City", "Phone"];
    let three = columns_ruled(&[
        header,
        &["Ada", "Paris", "01 23 45"],
        &["", "Lyon", "06 12 34"],
        &["", "Nice", "07 65 43"],
    ]);
    assert_eq!(
        found(&simple(&[&three]), true),
        vec![cells(&[
            "Name|City|Phone",
            "Ada|Paris Lyon Nice|01 23 45 06 12 34 07 65 43"
        ])]
    );
    let two = columns_ruled(&[header, &["Ada", "Paris", "01 23 45"], &["Byron", "", "06 12 34"]]);
    assert_eq!(
        found(&simple(&[&two]), true),
        vec![cells(&["Name|City|Phone", "Ada Byron|Paris|01 23 45 06 12 34"])]
    );
}

#[test]
fn a_ruled_column_whose_text_lines_up_in_columns_is_cut_into_them() {
    // one line after the labels, none between the quarters; their header is over them all
    let mut page = String::new();
    for r in 0..5 {
        page.push_str(&line(
            72.0,
            700.0 - 20.0 * f64::from(r),
            372.0,
            700.0 - 20.0 * f64::from(r),
        ));
    }
    for x in [72.0, 132.0, 372.0] {
        page.push_str(&line(x, 700.0, x, 620.0));
    }
    let rows: [&[&str]; 4] = [
        &["", "Amounts"],
        &["Region", "Q1", "Q2", "Q3"],
        &["North", "10", "12", "9"],
        &["South", "7", "8", "11"],
    ];
    page.push_str(&rows_at(&[76.0, 136.0, 216.0, 296.0], 686.0, &rows));
    let file = simple(&[&page]);
    assert_eq!(
        found(&file, true),
        vec![cells(&[
            "|Amounts||",
            "Region|Q1|Q2|Q3",
            "North|10|12|9",
            "South|7|8|11"
        ])]
    );
    assert_eq!(
        found_strictly(&file),
        vec![cells(&[
            "|Amounts",
            "Region|Q1 Q2 Q3",
            "North|10 12 9",
            "South|7 8 11"
        ])]
    );
}

#[test]
fn a_line_under_the_header_only_cuts_the_whole_table() {
    // boxes around the header, lines under the rows; two texts nearer to each other than cells
    // are, on both sides of an edge
    let mut page = String::new();
    for r in 0..4 {
        page.push_str(&line(
            72.0,
            700.0 - 20.0 * f64::from(r),
            252.0,
            700.0 - 20.0 * f64::from(r),
        ));
    }
    for x in [72.0, 132.0, 192.0, 252.0] {
        page.push_str(&line(x, 700.0, x, 680.0));
    }
    let rows: [&[&str]; 3] = [&["Item", "Qty", "Bin"], &["Nut", "", "A"], &["Bolt", "", "B"]];
    page.push_str(&rows_at(&AT, 686.0, &rows));
    page.push_str(&(text(174.0, 666.0, "412") + &text(174.0, 646.0, "980")));
    assert_eq!(
        found(&simple(&[&page]), true),
        vec![cells(&["Item|Qty|Bin", "Nut|412|A", "Bolt|980|B"])]
    );
}

#[test]
fn stripes_under_every_other_row_leave_no_row_out() {
    // each cell of the first and the third record is filled; the header and the last row are not
    let mut page = String::from("0.9 g\n");
    for y in [660.0, 620.0] {
        for x in [72.0, 132.0, 192.0] {
            page.push_str(&format!("{x} {y} 60 20 re f\n"));
        }
    }
    let rows: [&[&str]; 5] = [
        &["Item", "Qty", "Bin"],
        &["Nut", "4", "A"],
        &["Bolt", "7", "B"],
        &["Pin", "2", "C"],
        &["Cap", "9", "D"],
    ];
    page.push_str(&rows_at(&AT, 686.0, &rows));
    assert_eq!(
        found(&simple(&[&page]), true),
        vec![cells(&[
            "Item|Qty|Bin",
            "Nut|4|A",
            "Bolt|7|B",
            "Pin|2|C",
            "Cap|9|D"
        ])]
    );
}

#[test]
fn rows_far_apart_are_a_table_when_lines_separate_them() {
    // 40 units between baselines at size 10, and a line between them
    let words = |y: f64, a: &str, b: &str| text(72.0, y, a) + &text(200.0, y, b);
    let rows = words(700.0, "Name", "Amount") + &words(660.0, "Apple", "12") + &words(620.0, "Pear", "3");
    let lines = line(60.0, 680.0, 300.0, 680.0) + &line(60.0, 640.0, 300.0, 640.0);
    assert_eq!(
        found(&simple(&[&(lines + &rows)]), true),
        vec![cells(&["Name|Amount", "Apple|12", "Pear|3"])]
    );
    // alone, such rows may be anything
    assert!(found(&simple(&[&rows]), true).is_empty());
}

#[test]
fn a_drawing_with_labels_is_not_a_table() {
    // a histogram: two axes, bars side by side, a label at the top of each
    let mut bars = line(72.0, 300.0, 400.0, 300.0) + &line(72.0, 300.0, 72.0, 560.0);
    for (i, h) in [120.0, 200.0, 80.0, 160.0].iter().enumerate() {
        let x = 90.0 + 40.0 * i as f64;
        bars.push_str(&format!("{x} 300 40 {h} re f\n"));
        bars.push_str(&text(x + 8.0, 300.0 + h - 14.0, &h.to_string()));
    }
    // bars of two heights only, over the lines of a scale
    let mut level: String = (0..7)
        .map(|i| {
            line(
                72.0,
                300.0 + 20.0 * f64::from(i),
                432.0,
                300.0 + 20.0 * f64::from(i),
            )
        })
        .collect();
    for (i, h) in [120.0, 120.0, 60.0, 120.0, 60.0].iter().enumerate() {
        let x = 90.0 + 70.0 * i as f64;
        level.push_str(&format!("{x} 300 40 {h} re f\n"));
        level.push_str(&text(x + 8.0, 300.0 + h - 14.0, &h.to_string()));
    }
    // a line chart: a grid of lines, a label at each point
    let mut points = String::new();
    for i in 0..6 {
        let at = 60.0 * f64::from(i);
        points.push_str(
            &(line(72.0 + at, 200.0, 72.0 + at, 500.0) + &line(72.0, 200.0 + at, 372.0, 200.0 + at)),
        );
    }
    for (i, y) in [220.0, 340.0, 280.0, 460.0].iter().enumerate() {
        points.push_str(&text(76.0 + 60.0 * i as f64, *y, "42"));
    }
    // boxes joined by lines
    let mut steps = String::new();
    for (i, name) in ["Order", "Check", "Ship"].iter().enumerate() {
        let x = 72.0 + 150.0 * i as f64;
        steps.push_str(&format!("{x} 600 90 40 re S\n"));
        steps.push_str(&text(x + 10.0, 616.0, name));
        steps.push_str(&format!("{x} 500 90 40 re S\n"));
        steps.push_str(&text(x + 10.0, 516.0, "Done"));
        steps.push_str(&line(x + 45.0, 540.0, x + 45.0, 600.0));
        if i < 2 {
            steps.push_str(&line(x + 90.0, 620.0, x + 150.0, 620.0));
        }
    }
    for (what, page) in [
        ("bars", bars),
        ("level", level),
        ("points", points),
        ("steps", steps),
    ] {
        assert_eq!(read(&simple(&[&page]))[0].tables, vec![], "{what}");
    }
}

#[test]
fn text_set_in_two_columns_is_not_a_table() {
    let left = [
        "the report shows that orders of",
        "the north rose while those from",
        "the south fell late in the year",
    ];
    let right = [
        "and parcels left the depot at a",
        "slower pace than in the spring",
        "when the new trucks had arrived",
    ];
    let mut page = String::new();
    for (i, (l, r)) in left.iter().zip(right).enumerate() {
        let y = 700.0 - 12.0 * i as f64;
        page.push_str(&(text(72.0, y, l) + &text(300.0, y, r)));
    }
    assert!(found(&simple(&[&page]), true).is_empty());
}

#[test]
fn a_page_drawn_sideways_reads_upright() {
    // the same grid with its axes turned by each right angle
    let upright = ruled_grid(
        72.0,
        760.0,
        60.0,
        &[&["Item", "Qty"], &["Nut", "4"], &["Bolt", "7"]],
    );
    let want = vec![cells(&["Item|Qty", "Nut|4", "Bolt|7"])];
    for turn in [
        "1 0 0 1 0 0",
        "0 1 -1 0 800 0",
        "-1 0 0 -1 600 800",
        "0 -1 1 0 -200 600",
    ] {
        let file = simple(&[&format!("q {turn} cm\n{upright}Q\n")]);
        assert_eq!(found(&file, true), want, "{turn}");
        assert_eq!(read(&file)[0].rows, Ok(want[0].clone()), "{turn}");
    }
}

#[test]
fn text_that_runs_another_way_stays_whole_and_out_of_the_way() {
    let turned =
        |x: f64, y: f64, matrix: &str, t: &str| format!("BT /F1 10 Tf {matrix} {x} {y} Tm ({t}) Tj ET\n");
    // a header turned to save room in a ruled cell, and a stamp across the table
    let page = [
        format!(
            "72 640 60 60 re S 132 640 60 60 re S\n{}",
            ruled_grid(72.0, 640.0, 60.0, &[&["North", "4"], &["South", "7"]])
        ),
        text(76.0, 664.0, "Region"),
        turned(166.0, 644.0, "0 1 -1 0", "January"),
        turned(80.0, 590.0, "0.7071 0.7071 -0.7071 0.7071", "DRAFT"),
    ]
    .concat();
    let file = simple(&[&page]);
    assert_eq!(
        found(&file, true),
        vec![cells(&["Region|January", "North|4", "South|7"])]
    );
    // the page's own rows end with these texts, each a row
    let rows = read(&file)[0].rows.clone().unwrap();
    assert_eq!(rows[..3], cells(&["Region|", "North|4", "South|7"]));
    let mut last: Vec<_> = rows[3..].iter().map(|r| r[0].clone()).collect();
    last.sort();
    assert_eq!(last, [s("DRAFT"), s("January")]);
}

#[test]
fn a_single_ruled_row_at_the_top_of_a_page_continues_the_table() {
    let first = ruled_grid(72.0, 400.0, 60.0, &[&["Item", "Qty"], &["Nut", "4"]]);
    let rest = |x: f64| ruled_grid(x, 760.0, 60.0, &[&["Bolt", "7"]]);
    assert_eq!(
        found(&simple(&[&first, &rest(72.0)]), true),
        vec![cells(&["Item|Qty", "Nut|4", "Bolt|7"])]
    );
    // not under other columns, nor when each page is to be read alone
    let table = vec![cells(&["Item|Qty", "Nut|4"])];
    assert_eq!(found(&simple(&[&first, &rest(90.0)]), true), table);
    assert_eq!(found(&simple(&[&first, &rest(72.0)]), false), table);
}

#[test]
fn a_page_of_too_many_lines_gives_no_ruled_table() {
    // after so many lines, there would be room for those of the grid's first two rows only: read
    // in part, it would be a wrong table
    let rows: [&[&str]; 3] = [&["Item", "Qty", "Bin"], &["Nut", "4", "A"], &["Bolt", "7", "B"]];
    let grid = ruled_grid(72.0, 760.0, 60.0, &rows);
    let apart = |i: usize| line(300.0, i as f64, 303.0, i as f64);
    let hatching: String = (0..4096 - 24).map(apart).collect();
    let same = apart(1).repeat((1 << 16) - 24);
    for lines in [hatching, same] {
        let found = found(&simple(&[&(lines + &grid)]), true);
        assert_eq!(found, vec![cells(&["Item|Qty|Bin", "Nut|4|A", "Bolt|7|B"])]);
    }
}

#[test]
fn a_standard_font_without_widths_has_its_own() {
    // narrow letters, then a cell that starts one font size after them
    let content = b"BT /F1 10 Tf 72 700 Td (illicit) Tj 30 0 Td (412) Tj ET\n\
        BT /F1 10 Tf 72 686 Td (little) Tj 30 0 Td (7) Tj ET\n"
        .to_vec();
    let mut w = Writer::new();
    let font = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";
    let root = document(&mut w, &[content], font, false);
    assert_eq!(
        read(&w.finish(root, ""))[0].rows,
        Ok(cells(&["illicit|412", "little|7"]))
    );
}

#[test]
fn the_standard_symbol_fonts_read_by_their_own_codes() {
    let read_as = |font: &str| {
        let mut w = Writer::new();
        let root = document(
            &mut w,
            &[b"BT /F1 10 Tf 72 700 Td (a4) Tj ET".to_vec()],
            font,
            false,
        );
        read(&w.finish(root, ""))[0].rows.clone()
    };
    assert_eq!(
        read_as("<< /Type /Font /Subtype /Type1 /BaseFont /Symbol >>"),
        Ok(cells(&["α4"]))
    );
    assert_eq!(
        read_as("<< /Type /Font /Subtype /Type1 /BaseFont /ZapfDingbats >>"),
        Ok(cells(&["\u{2741}\u{2714}"]))
    );
    // an embedded font of that name may hold other glyphs, and small capitals are not letters
    let embedded = "<< /Type /Font /Subtype /Type1 /BaseFont /ABCDEF+Symbol /FontDescriptor << /Flags 4 /FontFile 9 0 R >> >>";
    assert!(read_as(embedded).is_err_and(|e| e.contains("built-in encoding")));
    let expert = "<< /Type /Font /Subtype /Type1 /BaseFont /Garamond /Encoding /MacExpertEncoding >>";
    assert!(read_as(expert).is_err_and(|e| e.contains("MacExpertEncoding")));
}

#[test]
fn reading_stops_at_the_deadline() {
    let file = simple(&[&"q Q ".repeat(5000)]);
    let caps = Caps {
        deadline: Some(Instant::now()),
        ..Caps::default()
    };
    std::thread::sleep(std::time::Duration::from_millis(2));
    assert!(matches!(
        pages(&file, &caps, &Options::default()),
        Err(PdfError::Limit(_))
    ));
    assert!(pages(&file, &Caps::default(), &Options::default()).is_ok());
}

/// A page of texts drawn from the left of the paper, at 10 points, by a font whose codes are UTF-16.
fn utf16_page(texts: &[(f64, f64, &str)]) -> Vec<u8> {
    let mut w = Writer::new();
    let map = b"1 begincodespacerange <0000> <FFFF> endcodespacerange\n1 beginbfrange <0000> <FFFF> <0000> endbfrange";
    let map = w.add(Writer::stream("", map));
    let descendant = w.add("<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Sans /DW 500 >>");
    let font = format!(
        "<< /Type /Font /Subtype /Type0 /BaseFont /Sans /Encoding /Identity-H /DescendantFonts [{descendant} 0 R] \
         /ToUnicode {map} 0 R >>"
    );
    let content: String = texts
        .iter()
        .map(|(x, y, t)| {
            let codes: String = t.encode_utf16().map(|u| format!("{u:04X}")).collect();
            format!("BT /F1 10 Tf {x} {y} Td <{codes}> Tj ET\n")
        })
        .collect();
    let root = document(&mut w, &[content.into_bytes()], &font, false);
    w.finish(root, "")
}

/// A table in Hebrew or Arabic, whose letters a page draws from the left: each cell, in a page's rows and in the table
/// found, is the text as it is read; the columns are those of the paper.
#[test]
fn text_from_right_to_left_is_read_in_its_order() {
    let back = |t: &str| t.chars().rev().collect::<String>();
    let sum = format!("1,250 {}", back("סכום"));
    let (name, city, apple) = (back("שם"), back("תל אביב"), back("תפוח ירוק"));
    let page = utf16_page(&[
        (72.0, 700.0, &sum),
        (250.0, 700.0, &name),
        (72.0, 686.0, "12"),
        (250.0, 686.0, &apple),
        (72.0, 672.0, "3-"),
        (250.0, 672.0, &city),
    ]);
    let wanted = vec![
        vec![s("סכום 1,250"), s("שם")],
        vec![s("12"), s("תפוח ירוק")],
        vec![s("-3"), s("תל אביב")],
    ];
    let p = read(&page);
    assert_eq!(p[0].rows, Ok(wanted.clone()));
    let found: Vec<_> = p[0].tables.iter().map(|t| t.rows.clone()).collect();
    assert_eq!(found, [wanted]);
    // the joined forms of Arabic letters, from the left: meem final, lam-alef, seen initial
    let page = utf16_page(&[(72.0, 700.0, "\u{FEE2}\u{FEFC}\u{FEB3}")]);
    assert_eq!(read(&page)[0].rows, Ok(vec![vec![s("سلام")]]));
}

/// A TrueType program of the tables given, each a name and its bytes.
fn sfnt(tables: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![0, 1, 0, 0];
    out.extend((tables.len() as u16).to_be_bytes());
    out.extend([0; 6]);
    let mut at = 12 + 16 * tables.len() as u32;
    for (tag, data) in tables {
        out.extend(*tag);
        out.extend([0; 4]);
        out.extend(at.to_be_bytes());
        out.extend((data.len() as u32).to_be_bytes());
        at += data.len() as u32;
    }
    for (_, data) in tables {
        out.extend(data);
    }
    out
}

fn words(w: &[u16]) -> Vec<u8> {
    w.iter().flat_map(|w| w.to_be_bytes()).collect()
}

/// A `cmap` of one subtable.
fn cmap_table(platform: u16, encoding: u16, subtable: &[u8]) -> (&'static [u8; 4], Vec<u8>) {
    let mut t = words(&[0, 1, platform, encoding, 0, 12]);
    t.extend(subtable);
    (b"cmap", t)
}

/// A `post` table that names the glyphs after 0: `A` by its number of the Macintosh set, the others by text.
fn post_table(own: &[&str]) -> (&'static [u8; 4], Vec<u8>) {
    let mut t = vec![0, 2, 0, 0];
    t.extend([0; 28]);
    t.extend(words(&[2 + own.len() as u16, 0, 36]));
    t.extend((258u16..).take(own.len()).flat_map(u16::to_be_bytes));
    for name in own {
        t.push(name.len() as u8);
        t.extend(name.as_bytes());
    }
    (b"post", t)
}

/// What a page that shows `shown` reads in a TrueType font without `Encoding` nor `ToUnicode`.
fn shown_by_truetype(program: &[u8], shown: &str) -> Result<Vec<Vec<Option<String>>>, String> {
    let mut w = Writer::new();
    let file = w.add(Writer::flate("", program));
    let descriptor = w.add(format!(
        "<< /Type /FontDescriptor /FontName /Own /Flags 4 /FontFile2 {file} 0 R >>"
    ));
    let font = format!(
        "<< /Type /Font /Subtype /TrueType /BaseFont /ABCDEF+Own /FirstChar 0 /LastChar 255 /Widths [{}] \
         /FontDescriptor {descriptor} 0 R >>",
        "500 ".repeat(256)
    );
    let content = format!("BT /F1 10 Tf 72 700 Td {shown} Tj ET").into_bytes();
    let root = document(&mut w, &[content], &font, false);
    read(&w.finish(root, ""))[0].rows.clone()
}

#[test]
fn a_symbolic_truetype_font_reads_by_its_own_tables() {
    // codes 0x21 to 0x23 at 0xf021: glyphs 1 to 3
    let symbol = words(&[
        4, 32, 0, 4, 0, 0, 0, 0xf023, 0xffff, 0, 0xf021, 0xffff, 0x0fe0, 1, 0, 0,
    ]);
    let named = post_table(&["eacute", "uni4E2D"]);
    let file = sfnt(&[cmap_table(3, 0, &symbol), named.clone()]);
    assert_eq!(shown_by_truetype(&file, "<212223>"), Ok(cells(&["Aé中"])));
    // the Macintosh subtable, its codes as they are
    let mac = words(&[6, 16, 0, 1, 3, 1, 2, 3]);
    let file = sfnt(&[cmap_table(1, 0, &mac), named]);
    assert_eq!(shown_by_truetype(&file, "<010203>"), Ok(cells(&["Aé中"])));
    // a glyph nothing names keeps the page's reason
    let odd = sfnt(&[cmap_table(1, 0, &mac), post_table(&["eacute", "glyph3"])]);
    assert_eq!(shown_by_truetype(&odd, "<0102>"), Ok(cells(&["Aé"])));
    assert!(shown_by_truetype(&odd, "<0103>").is_err_and(|e| e.contains("number 3")));
    let silent = sfnt(&[cmap_table(1, 0, &mac)]);
    assert!(shown_by_truetype(&silent, "<01>").is_err_and(|e| e.contains("built-in encoding")));
    for n in 0..file.len() {
        let mut damaged = file.clone();
        damaged[n] = damaged[n].wrapping_mul(7).wrapping_add(113);
        let _ = super::builtin::truetype(&damaged);
        let _ = super::builtin::glyph_texts(&file[..n]);
    }
}

/// What a page that shows `shown` reads in a composite font: its encoding, what its descendant has more, and
/// the objects both may name, numbered from 1.
fn shown_by_composite(
    encoding: &str,
    descendant: &str,
    objects: &[Vec<u8>],
    shown: &str,
) -> Result<Vec<Vec<Option<String>>>, String> {
    let mut w = Writer::new();
    for object in objects {
        w.add(object.clone());
    }
    let descendant = w.add(format!(
        "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Own {descendant} >>"
    ));
    let font = format!(
        "<< /Type /Font /Subtype /Type0 /BaseFont /Own /Encoding {encoding} /DescendantFonts [{descendant} 0 R] >>"
    );
    let content = format!("BT /F1 10 Tf 72 700 Td {shown} ET").into_bytes();
    let root = document(&mut w, &[content], &font, false);
    read(&w.finish(root, ""))[0].rows.clone()
}

#[test]
fn a_composite_font_without_a_map_reads_by_its_program() {
    let unicode = words(&[6, 16, 0, 0x41, 3, 1, 2, 3]);
    let program = sfnt(&[cmap_table(3, 1, &unicode)]);
    let objects = [
        Writer::flate("", &program),
        b"<< /Type /FontDescriptor /FontName /Own /FontFile2 1 0 R >>".to_vec(),
        // CID 7 is glyph 3
        Writer::stream("", &words(&[0, 0, 0, 0, 0, 0, 0, 3])),
    ];
    let read = |more: &str, shown: &str| {
        let descendant = format!("/FontDescriptor 2 0 R {more}");
        shown_by_composite("/Identity-H", &descendant, &objects, shown)
    };
    assert_eq!(read("", "<000100020003> Tj"), Ok(cells(&["ABC"])));
    assert_eq!(read("/CIDToGIDMap 3 0 R", "<0007> Tj"), Ok(cells(&["C"])));
    assert!(read("", "<0004> Tj").is_err_and(|e| e.contains("ToUnicode")));
}

#[test]
fn the_predefined_maps_of_east_asia_read_by_their_character_set() {
    for (encoding, shown, want) in [
        ("90ms-RKSJ-H", "<93FA967B41B1>", "日本Aｱ"),
        ("H", "<467C4B5C>", "日本"),
        ("EUC-H", "<C6FCCBDC>", "日本"),
        ("UniJIS-UTF16-H", "<65E5672CD842DFB7>", "日本\u{20bb7}"),
        ("GBK-EUC-H", "<D6D0CEC441>", "中文A"),
        ("GBK2K-H", "<D6D08139EE39>", "中㐀"),
        ("ETen-B5-H", "<A4A4A4E5>", "中文"),
        ("KSCms-UHC-H", "<C7D1B1DB>", "한글"),
        ("UniKS-UCS2-H", "<D55CAE00>", "한글"),
    ] {
        let read = shown_by_composite(&format!("/{encoding}"), "", &[], &format!("{shown} Tj"));
        let read = read.map(|r| r.into_iter().flatten().flatten().collect::<String>());
        assert_eq!(read.as_deref(), Ok(want), "{encoding}");
    }
    // a half-width letter takes its own width: the second word starts far enough to be another cell
    let apart = "(AAAAAAAA) Tj 52 0 Td (B) Tj";
    let widths = "/W [231 389 500]";
    assert_eq!(
        shown_by_composite("/90ms-RKSJ-H", widths, &[], apart),
        Ok(cells(&["AAAAAAAA|B"]))
    );
    // a set BIcraft has no table of keeps its reason
    let cns = shown_by_composite("/CNS-EUC-H", "", &[], "<A4A4> Tj");
    assert!(cns.is_err_and(|e| e.contains("ToUnicode")));
}

#[test]
fn a_map_built_on_another_reads_both() {
    let own = b"/90ms-RKSJ-H usecmap 1 begincidchar <8140> 7000 endcidchar endcmap".to_vec();
    let objects = [Writer::stream("", &own)];
    assert_eq!(
        shown_by_composite("1 0 R", "", &objects, "<93FA> Tj"),
        Ok(cells(&["日"]))
    );
    // what the file maps itself is a character of its own
    assert!(shown_by_composite("1 0 R", "", &objects, "<8140> Tj").is_err());
    // maps that are streams, and one that builds on itself
    let program = sfnt(&[cmap_table(3, 1, &words(&[6, 16, 0, 0x41, 3, 1, 2, 3]))]);
    let objects = [
        Writer::flate("", &program),
        b"<< /Type /FontDescriptor /FontName /Own /FontFile2 1 0 R >>".to_vec(),
        Writer::stream(
            "",
            b"1 begincodespacerange <00> <FF> endcodespacerange 2 begincidchar <61> 1 <62> 2 endcidchar",
        ),
        Writer::stream("/UseCMap 3 0 R", b"1 begincidchar <62> 3 endcidchar"),
        Writer::stream("/UseCMap 5 0 R", b"1 begincidchar <62> 3 endcidchar"),
    ];
    let descendant = "/FontDescriptor 2 0 R";
    assert_eq!(
        shown_by_composite("4 0 R", descendant, &objects, "(ab) Tj"),
        Ok(cells(&["AC"]))
    );
    assert!(shown_by_composite("5 0 R", descendant, &objects, "(ab) Tj").is_err());
}
