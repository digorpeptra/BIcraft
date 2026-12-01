//! `Web.Page` and `Html.Table` (G69, 2026-12-01) on synthetic pages: the behaviours the public
//! reference pages describe, plus edge cases and hostile inputs; none was compared with Desktop.

use super::*;

fn eq(actual: &str, expected: &str) {
    let e = format!("#table({{\"OK\"}}, {{{{({actual}) = ({expected})}}}})");
    let got = load_m_with(&e, &SourceOptions::default())
        .map(|t| t.columns()[0].values.clone())
        .map_err(|e| e.to_string());
    assert_eq!(got, Ok(vec![CellValue::Bool(true)]), "{actual} = {expected}");
}

fn fails(expr: &str) {
    eq(&format!("(try {expr})[HasError]"), "true");
}

fn lit(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

const PAGE: &str = "<!doctype html><html><head><title>Shop</title></head><body>\
<h1>Sales</h1><table id=\"sales\" class=\"grid\"><caption>Q1</caption>\
<tr><th>Region</th><th>Units</th></tr><tr><td>North</td><td>12</td></tr>\
<tr><td>South<td>7</table>\
<table><tr><td>a<td>b</table></body></html>";

#[test]
fn web_page_lists_tables_then_the_document() {
    let p = lit(PAGE);
    eq(
        &format!("Table.ColumnNames(Web.Page({p}))"),
        "{\"Caption\", \"Source\", \"ClassName\", \"Id\", \"Data\"}",
    );
    eq(
        &format!("Web.Page({p})[Source]"),
        "{\"Table\", \"Table\", \"Document\"}",
    );
    eq(&format!("Web.Page({p}){{0}}[Caption]"), "\"Q1\"");
    eq(&format!("Web.Page({p}){{0}}[Id]"), "\"sales\"");
    eq(&format!("Web.Page({p}){{0}}[ClassName]"), "\"grid\"");
    eq(
        &format!("Web.Page({p}){{0}}[Data]"),
        "#table({\"Region\", \"Units\"}, {{\"North\", \"12\"}, {\"South\", \"7\"}})",
    );
    eq(&format!("Web.Page({p}){{1}}[Caption]"), "null");
    eq(
        &format!("Web.Page({p}){{1}}[Data]"),
        "#table({\"Column1\", \"Column2\"}, {{\"a\", \"b\"}})",
    );
    // the document as a tree of elements, attributes and texts
    eq(
        &format!("Web.Page({p}){{[Source = \"Document\"]}}[Data]{{0}}[Name]"),
        "\"HTML\"",
    );
    eq(
        &format!(
            "Web.Page({p}){{[Source = \"Document\"]}}[Data]{{0}}[Children]{{[Name = \"BODY\"]}}[Children]\
             {{[Name = \"H1\"]}}[Children]{{0}}[Text]"
        ),
        "\"Sales\"",
    );
    eq(
        &format!(
            "Table.SelectRows(Table.SelectRows(Web.Page({p}){{[Source = \"Document\"]}}[Data]{{0}}\
             [Children]{{[Name = \"BODY\"]}}[Children], each [Name] = \"TABLE\"){{0}}[Children], \
             each [Kind] = \"Attribute\")[Text]"
        ),
        "{\"sales\", \"grid\"}",
    );
    // bytes are read as text; null stays null; a page without tables has only its document
    eq(&format!("Table.RowCount(Web.Page(Text.ToBinary({p})))"), "3");
    eq("Web.Page(null)", "null");
    eq("Web.Page(\"plain text\")[Source]", "{\"Document\"}");
    fails("Web.Page(1)");
}

#[test]
fn html_table_picks_columns_by_selector() {
    // the public reference's examples, in our words: a row selector, then a transform
    eq(
        "Html.Table(\"<div class=\"\"name\"\">Jo</div><span>Manager</span>\", \
         {{\"Name\", \".name\"}, {\"Title\", \"span\"}}, [RowSelector = \".name\"])",
        "#table({\"Name\", \"Title\"}, {{\"Jo\", \"Manager\"}})",
    );
    eq(
        "Html.Table(\"<a href=\"\"/test.html\"\">Test</a>\", {{\"Link\", \"a\", each [Attributes][href]}})",
        "#table({\"Link\"}, {{\"/test.html\"}})",
    );
    let p = lit(PAGE);
    // the selectors the Navigator's table extraction uses
    eq(
        &format!(
            "Html.Table({p}, {{{{\"Column1\", \"TABLE#sales > * > TR > :nth-child(1)\"}}, \
             {{\"Column2\", \"TABLE#sales > * > TR > :nth-child(2)\"}}}}, \
             [RowSelector = \"TABLE#sales > * > TR\"])"
        ),
        "#table({\"Column1\", \"Column2\"}, {{\"Region\", \"Units\"}, {\"North\", \"12\"}, {\"South\", \"7\"}})",
    );
    // without a row selector, each column lists its matches; shorter ones end with nulls
    eq(
        &format!("Html.Table({p}, {{{{\"H\", \"th\"}}, {{\"T\", \"title\"}}}})"),
        "#table({\"H\", \"T\"}, {{\"Region\", \"Shop\"}, {\"Units\", null}})",
    );
    eq(
        &format!("Html.Table({p}, {{{{\"X\", \"li\"}}}})"),
        "#table({\"X\"}, {})",
    );
    fails(&format!("Html.Table({p}, {{{{\"X\", \"a:hover\"}}}})"));
    fails(&format!("Html.Table({p}, {{{{\"X\"}}}})"));
    fails(&format!("Html.Table({p}, {{{{\"X\", \"td\", 1}}}})"));
    fails(&format!("Html.Table({p}, {{}}, [RowSelector = 1])"));
}

#[test]
fn hostile_pages_are_capped_and_never_panic() {
    // deep nesting is kept flat beyond the depth cap, and the tree is built without overflow
    let deep = "<div>".repeat(100_000);
    eq(&format!("Table.RowCount(Web.Page({}))", lit(&deep)), "1");
    // many nodes stop at the node cap
    let limits = Limits {
        max_rows: 64,
        ..Limits::default()
    };
    let wide = "<b>x</b>".repeat(5_000);
    let e = format!(
        "#table({{\"X\"}}, {{{{Table.RowCount(Web.Page({}))}}}})",
        lit(&wide)
    );
    assert!(load_m(&e, &limits).is_err());
    // a huge span is refused rather than allocated
    let span = "<table><tr><td colspan=1000 rowspan=65534>x</td></tr>".to_string()
        + &"<tr><td>y</td></tr>".repeat(20_000)
        + "</table>";
    let e = format!(
        "#table({{\"X\"}}, {{{{Table.RowCount(Web.Page({}){{0}}[Data])}}}})",
        lit(&span)
    );
    assert!(load_m_with(&e, &SourceOptions::default()).is_err());
    // random markup never panics
    let mut seed = 11u64;
    for _ in 0..400 {
        let n = (seed % 120) as usize;
        let mut s = String::new();
        for _ in 0..n {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let words: [&str; 24] = [
                "<", ">", "/", "=", "\"", "'", " ", "&", ";", "#x", "!--", "-->", "table", "tr", "td", "th",
                "colspan=", "rowspan=", "0", "9999", "caption", "script", "é", "<br>",
            ];
            s.push_str(words[(seed >> 33) as usize % words.len()]);
        }
        for f in [
            "Table.RowCount(Web.Page(S))".to_string(),
            "List.Sum(List.Transform(Web.Page(S)[Data], Table.RowCount))".into(),
            "Table.RowCount(Html.Table(S, {{\"A\", \"td:nth-child(2n)\"}, {\"B\", \"tr > *\"}}, [RowSelector = \"tr\"]))".into(),
        ] {
            let e = format!(
                "let S = {} in #table({{\"X\"}}, {{{{try {f} otherwise -1}}}})",
                lit(&s)
            );
            let _ = load_m_with(&e, &SourceOptions::default());
        }
    }
}
