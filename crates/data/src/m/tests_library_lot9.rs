//! G108's ninth lot (2026-12-12): `Pdf.Tables` on files built by the PDF reader's test writer.
//! The navigation table's `Name`, `Kind` and `Data` columns are those the Microsoft Learn page of
//! `Pdf.Tables` shows; `Id`, the page tables' contents, the tables found and the options' errors
//! are BIcraft's reading, compared with no Power Query implementation.

use crate::pdf::testpdf::{Writer, document, helvetica, ruled_grid, simple, table_page, text};

use super::*;

fn eq(actual: &str, expected: &str) {
    let e = format!("#table({{\"OK\"}}, {{{{({actual}) = ({expected})}}}})");
    let got = load_m_with(&e, &SourceOptions::default())
        .map(|t| t.columns()[0].values.clone())
        .map_err(|e| e.to_string());
    assert_eq!(got, Ok(vec![CellValue::Bool(true)]), "{actual} = {expected}");
}

/// `expr` raises an M error (`try` catches it).
fn fails(expr: &str) {
    eq(&format!("(try {expr})[HasError]"), "true");
}

/// `expr` stops the evaluation (an unsupported option, an encrypted file).
fn refused(expr: &str, why: &str) {
    let e = format!("#table({{\"A\"}}, {{{{{expr}}}}})");
    let got = load_m_with(&e, &SourceOptions::default())
        .map(|_| ())
        .map_err(|e| e.to_string());
    assert!(got.as_ref().is_err_and(|m| m.contains(why)), "{expr}: {got:?}");
}

fn binary(bytes: &[u8]) -> String {
    let items: Vec<String> = bytes.iter().map(u8::to_string).collect();
    format!("#binary({{{}}})", items.join(", "))
}

fn tables(file: &[u8], options: &str) -> String {
    format!("Pdf.Tables({}{options})", binary(file))
}

#[test]
fn pdf_tables_gives_a_row_per_page_with_its_text() {
    let file = simple(&[&table_page(), &text(72.0, 700.0, "Second page")]);
    let t = tables(&file, "");
    eq(
        &format!("Table.ColumnNames({t})"),
        "{\"Id\", \"Name\", \"Kind\", \"Data\"}",
    );
    // the page rows, then the table found on the first page
    eq(&format!("{t}[Id]"), "{\"Page001\", \"Page002\", \"Table001\"}");
    eq(&format!("{t}[Name]"), "{\"Page001\", \"Page002\", \"Table001\"}");
    eq(&format!("{t}[Kind]"), "{\"Page\", \"Page\", \"Table\"}");
    eq(
        &format!("{t}{{[Id = \"Page001\"]}}[Data]"),
        "#table({\"Column1\", \"Column2\"}, {{\"Fruit list\", null}, {\"Name\", \"Amount\"}, {\"Apple\", \"12\"}, {\"Pear tree\", \"3\"}})",
    );
    eq(
        &format!("{t}{{1}}[Data]"),
        "#table({\"Column1\"}, {{\"Second page\"}})",
    );
    // the page tables' columns are text
    eq(
        &format!("Type.Is(Value.Type({t}{{0}}[Data][Column2]{{1}}), type text)"),
        "true",
    );
}

#[test]
fn pdf_tables_honours_start_and_end_page() {
    let file = simple(&[
        &text(72.0, 700.0, "one"),
        &text(72.0, 700.0, "two"),
        &text(72.0, 700.0, "three"),
    ]);
    eq(
        &format!("{}[Id]", tables(&file, ", [StartPage = 2]")),
        "{\"Page002\", \"Page003\"}",
    );
    eq(
        &format!("{}[Id]", tables(&file, ", [EndPage = 1]")),
        "{\"Page001\"}",
    );
    eq(
        &format!(
            "{}{{0}}[Data]{{0}}[Column1]",
            tables(&file, ", [StartPage = 2, EndPage = 2]")
        ),
        "\"two\"",
    );
    eq(
        &format!("Table.RowCount({})", tables(&file, ", [StartPage = 9]")),
        "0",
    );
    eq(
        &format!("Table.RowCount({})", tables(&file, ", [Implementation = null]")),
        "3",
    );
    fails(&tables(&file, ", [StartPage = 0]"));
    fails(&tables(&file, ", [StartPage = 3, EndPage = 2]"));
    eq(
        &format!(
            "Table.RowCount({})",
            tables(&file, ", [MultiPageTables = false, EnforceBorderLines = true]")
        ),
        "3",
    );
    // the version Desktop's navigator writes runs BIcraft's detection; the older ones Learn lists
    // are refused by name, any other is an error
    eq(
        &format!(
            "Table.RowCount({})",
            tables(&file, ", [Implementation = \"1.3\"]")
        ),
        "3",
    );
    refused(&tables(&file, ", [Implementation = \"1.1\"]"), "\"1.1\"");
    refused(&tables(&file, ", [Implementation = \"1.2\"]"), "\"1.2\"");
    fails(&tables(&file, ", [Implementation = \"2.0\"]"));
    fails(&tables(&file, ", [Implementation = 1.3]"));
    fails(&tables(&file, ", [MultiPageTables = 1]"));
    fails(&tables(&file, ", [EnforceBorderLines = 1]"));
    refused(&tables(&file, ", [Pages = 1]"), "Pages");
}

#[test]
fn pdf_tables_says_why_a_page_or_a_file_is_not_read() {
    // a page whose font has no known text is an error in its Data, the other pages read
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
    let t = tables(&w.finish(root, ""), "");
    eq(&format!("Table.RowCount({t})"), "1");
    eq(
        &format!("Text.Contains((try {t}{{0}}[Data])[Error][Message], \"ToUnicode\")"),
        "true",
    );
    // encrypted files and other values are refused
    let mut w = Writer::new();
    let root = document(&mut w, &[table_page().into_bytes()], &helvetica(), false);
    let enc = w.add("<< /Filter /Standard /V 1 /R 2 /O <00> /U <00> /P -4 >>");
    refused(
        &tables(&w.finish(root, &format!("/Encrypt {enc} 0 R")), ""),
        "protected by a password",
    );
    fails("Pdf.Tables(#binary({1, 2, 3}))");
    fails("Pdf.Tables(\"not binary\")");
}

#[test]
fn pdf_tables_gives_the_tables_found_in_pages() {
    // a ruled grid on the first page, an aligned table that continues on the second
    let grid = ruled_grid(72.0, 760.0, 60.0, &[&["Item", "Qty"], &["Nut", "4"]]);
    let first = format!(
        "{grid}{}{}{}{}",
        text(72.0, 200.0, "Name"),
        text(200.0, 200.0, "Amount"),
        text(72.0, 186.0, "Apple"),
        text(200.0, 186.0, "12")
    );
    let second = [
        text(72.0, 760.0, "Pear"),
        text(200.0, 760.0, "3"),
        text(72.0, 746.0, "Plum"),
        text(200.0, 746.0, "5"),
    ]
    .concat();
    let file = simple(&[&first, &second]);
    let t = tables(&file, "");
    eq(
        &format!("Table.SelectRows({t}, each [Kind] = \"Table\")[Id]"),
        "{\"Table001\", \"Table002\"}",
    );
    eq(
        &format!("{t}{{[Id = \"Table001\"]}}[Data]"),
        "#table({\"Column1\", \"Column2\"}, {{\"Item\", \"Qty\"}, {\"Nut\", \"4\"}})",
    );
    eq(
        &format!("{t}{{[Id = \"Table002\"]}}[Data]"),
        "#table({\"Column1\", \"Column2\"}, {{\"Name\", \"Amount\"}, {\"Apple\", \"12\"}, {\"Pear\", \"3\"}, {\"Plum\", \"5\"}})",
    );
    // without MultiPageTables the second page's rows are a table of their own
    let t = tables(&file, ", [MultiPageTables = false]");
    eq(
        &format!("Table.SelectRows({t}, each [Kind] = \"Table\")[Id]"),
        "{\"Table001\", \"Table002\", \"Table003\"}",
    );
}

#[test]
fn pdf_tables_takes_border_lines_as_hints_unless_they_are_enforced() {
    // two records in one ruled row: lines between the columns and under the header only
    let mut page = ruled_grid(72.0, 700.0, 60.0, &[&["Item", "Qty"]]);
    for x in [72.0, 132.0] {
        page.push_str(&format!("{x} 640 60 40 re S\n"));
    }
    for (y, item, n) in [(666.0, "Nut", "4"), (646.0, "Bolt", "7")] {
        page.push_str(&(text(74.0, y, item) + &text(134.0, y, n)));
    }
    let file = simple(&[&page]);
    let data = |options: &str| format!("{}{{[Id = \"Table001\"]}}[Data]", tables(&file, options));
    let records =
        "#table({\"Column1\", \"Column2\"}, {{\"Item\", \"Qty\"}, {\"Nut\", \"4\"}, {\"Bolt\", \"7\"}})";
    for hints in [
        "",
        ", [EnforceBorderLines = false]",
        ", [EnforceBorderLines = null]",
    ] {
        eq(&data(hints), records);
    }
    eq(
        &data(", [EnforceBorderLines = true]"),
        "#table({\"Column1\", \"Column2\"}, {{\"Item\", \"Qty\"}, {\"Nut Bolt\", \"4 7\"}})",
    );
}
