//! The PDF reader on files the test writer builds: text in rows and columns, page ranges, the
//! compressed file structure, CID fonts with a ToUnicode map, encodings and their refusals,
//! damaged and hostile files; tables found in pages (aligned, ruled, across pages).

use super::testpdf::{Writer, document, helvetica, ruled_grid, simple, table_page, text};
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
    pages(bytes, &Caps::default(), 1, None).unwrap()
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
    let some = pages(&file, &Caps::default(), 2, Some(2)).unwrap();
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

#[test]
fn encrypted_files_are_refused() {
    let mut w = Writer::new();
    let root = document(&mut w, &[table_page().into_bytes()], &helvetica(), false);
    let enc = w.add("<< /Filter /Standard /V 1 /R 2 /O <00> /U <00> /P -4 >>");
    let file = w.finish(root, &format!("/Encrypt {enc} 0 R"));
    assert!(matches!(
        pages(&file, &Caps::default(), 1, None),
        Err(PdfError::Unsupported(_))
    ));
}

#[test]
fn hostile_files_are_errors_never_panics() {
    assert!(pages(b"not a pdf", &Caps::default(), 1, None).is_err());
    assert!(pages(b"%PDF-1.7\n", &Caps::default(), 1, None).is_err());
    let file = simple(&[&table_page()]);
    // every cut of the file
    for n in 0..file.len() {
        let _ = pages(&file[..n], &Caps::default(), 1, None);
    }
    // a page tree that refers to itself, and deep nesting
    let mut w = Writer::new();
    let tree = w.reserve();
    w.set(
        tree,
        format!("<< /Type /Pages /Kids [{tree} 0 R {tree} 0 R] /Count 2 >>"),
    );
    let root = w.add(format!("<< /Type /Catalog /Pages {tree} 0 R >>"));
    assert_eq!(pages(&w.finish(root, ""), &Caps::default(), 1, None), Ok(vec![]));
    // a stream that inflates past the cap
    let mut w = Writer::new();
    let big = vec![b' '; 1 << 16];
    let root = document(&mut w, &[big], &helvetica(), true);
    let caps = Caps {
        max_stream_bytes: 1000,
        ..Caps::default()
    };
    assert!(matches!(
        pages(&w.finish(root, ""), &caps, 1, None),
        Err(PdfError::Limit(_))
    ));
    // too many operators
    let many = "q Q ".repeat(10_000);
    let caps = Caps {
        max_ops: 1000,
        ..Caps::default()
    };
    assert!(matches!(
        pages(&simple(&[&many]), &caps, 1, None),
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
    // 3000 vertical and 3000 horizontal lines 3 units apart: the lines past the cap are not
    // used, and the grid the others draw has more cells than a table may have
    let mut page = String::new();
    for i in 0..3000 {
        let p = 10.0 + 3.0 * f64::from(i);
        page.push_str(&format!("{p} 0 m {p} 9010 l S 0 {p} m 9010 {p} l S\n"));
    }
    page.push_str(&text(72.0, 700.0, "x"));
    let p = read(&simple(&[&page]));
    assert!(p[0].tables.is_empty());
}
