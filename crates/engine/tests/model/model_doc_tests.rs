//! `model.document` (G148): a fixture model holding every kind of object documented in each
//! format with where its objects are used; the HTML is one file that loads nothing; the workbook
//! reads back through BIcraft's own workbook reader (`source.navigate`); hidden objects and the
//! Power Query text can be left out or redacted; the same model gives the same bytes.

use bicraft_report::{FieldBinding, FieldRef, NamedDocument, Page, Report, Visual};
use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn col(t: &str, c: &str) -> Value {
    json!({"Column": {"Expression": {"SourceRef": {"Entity": t}}, "Property": c}})
}

/// Sales(Amount, ProductKey, Secret hidden) → Product(ProductKey, Name, SortOrder), measures,
/// a hierarchy, a role with a row filter, a calculation group, a perspective, a French
/// translation, a shared parameter used by Sales' query, a report with a visual and a bookmark.
fn shop() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "expression.add",
            json!({"name": "Server", "expression": "\"sql-secret.example.com\" meta [IsParameterQuery=true, Type=\"Text\", IsParameterQueryRequired=true]"}),
        ),
        (
            "table.add",
            json!({"name": "Sales", "description": "One row per order line.", "partition": {"source_type": "m",
                "expression": "let Source = Sql.Database(Server, \"ShopDb\") in Source"}}),
        ),
        ("table.add", json!({"name": "Product"})),
        (
            "column.add",
            json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "ProductKey", "data_type": "int64"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Secret", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Product", "name": "ProductKey", "data_type": "int64"}),
        ),
        (
            "column.add",
            json!({"table": "Product", "name": "Name", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Product", "name": "SortOrder", "data_type": "int64"}),
        ),
        (
            "column.set",
            json!({"table": "Sales", "name": "Amount", "format_string": "#,0.00", "display_folder": "Money",
                   "description": "Net amount."}),
        ),
        (
            "column.set",
            json!({"table": "Sales", "name": "Secret", "hidden": true}),
        ),
        (
            "column.set",
            json!({"table": "Product", "name": "Name", "sort_by_column": "SortOrder"}),
        ),
        (
            "relationship.add",
            json!({"from": "Sales[ProductKey]", "to": "Product[ProductKey]", "name": "Sales_Product"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        (
            "measure.set",
            json!({"name": "Total", "format_string": "#,0", "display_folder": "KPI", "description": "Sum of amounts."}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Double", "expression": "[Total] * 2"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Hidden one", "expression": "1"}),
        ),
        ("measure.set", json!({"name": "Hidden one", "hidden": true})),
        (
            "hierarchy.add",
            json!({"table": "Product", "name": "Products", "levels": ["Name", "ProductKey"]}),
        ),
        ("role.add", json!({"name": "Readers"})),
        (
            "role.set_filter",
            json!({"role": "Readers", "table": "Product", "filter_expression": "Product[Name] = \"Apple\""}),
        ),
        ("calculation_group.add", json!({"name": "Time Calc"})),
        (
            "calculation_item.add",
            json!({"group": "Time Calc", "name": "Current", "expression": "SELECTEDMEASURE()"}),
        ),
        (
            "perspective.add",
            json!({"name": "Sales view", "tables": [{"table": "Sales", "measures": ["Total"]}]}),
        ),
        ("culture.add", json!({"name": "fr-FR"})),
        (
            "translation.set",
            json!({"culture": "fr-FR", "object": {"table": "Sales", "column": "Amount"}, "property": "caption", "value": "Montant"}),
        ),
    ] {
        run(&mut s, id, p);
    }
    s.report = Some(Report {
        pages: vec![Page {
            name: "p1".into(),
            display_name: "Overview".into(),
            visuals: vec![Visual {
                name: "v1".into(),
                visual_type: Some("card".into()),
                fields: vec![FieldBinding {
                    display_name: None,
                    show_as: None,
                    role: "Values".into(),
                    field: FieldRef::Measure {
                        table: "Sales".into(),
                        measure: "Double".into(),
                    },
                }],
                ..Default::default()
            }],
            ..Default::default()
        }],
        bookmarks: vec![NamedDocument {
            name: "B1".into(),
            document: json!({"explorationState": {"sections": {"p1": {"filters": {"byExpr": [{"expression": col("Product", "SortOrder")}]}}}}}).into(),
        }],
        ..Default::default()
    });
    s
}

fn read(p: &std::path::Path) -> String {
    std::fs::read_to_string(p).unwrap()
}

#[test]
fn a_document_holds_every_kind_of_object_and_where_it_is_used() {
    let dir = TempDir::new("model-doc-kinds");
    let mut s = shop();
    let out = dir.path().join("doc.md");
    let r = run(&mut s, "model.document", json!({"out": out.to_string_lossy()}));
    assert_eq!(r["format"], "markdown");
    let md = read(&out);
    for want in [
        // tables, their description and source
        "Table Sales",
        "One row per order line.",
        "Sql.Database(Server, \"ShopDb\")",
        // columns: format, folder, description, sort-by
        "| Amount | data | double | #,0.00 | Money | no |",
        "Net amount.",
        "| Name | data | string |  |  | no | SortOrder |",
        // measures: DAX, format string, folder, description
        "Measure Total",
        "SUM(Sales[Amount])",
        "Sum of amounts.",
        "| #,0 | KPI | no |",
        // relationships, hierarchies, roles, calculation groups, perspectives, translations
        "| Sales\\[ProductKey\\] | Product\\[ProductKey\\] | many-to-one | single | yes | Sales\\_Product |",
        "| Products | Name › ProductKey |",
        "Role Readers",
        "Product[Name] = \"Apple\"",
        "Item Current",
        "SELECTEDMEASURE()",
        "Perspective Sales view",
        "| fr-FR | table Sales › column Amount | caption | Montant |",
        "Server (m)",
        // usage: a visual, the DAX that reads a measure, a row filter, a bookmark, a sort-by, a query
        "visual: page Overview, visual v1, visual type card, role Values",
        "measure: table Sales, name Double",
        "row filter: role Readers, table Product",
        "bookmark",
        "sort by: table Product, column Name",
        "relationship",
        "M query: table Sales",
    ] {
        assert!(md.contains(want), "missing {want:?} in:\n{md}");
    }
    assert!(r["counts"]["tables"].as_u64().unwrap() >= 3, "{r}");
    assert_eq!(r["counts"]["roles"], 1);
    assert_eq!(r["counts"]["perspectives"], 1);
    assert_eq!(r["counts"]["translations"], 1);

    // the same in the HTML and the workbook
    let html = dir.path().join("doc.html");
    run(&mut s, "model.document", json!({"out": html.to_string_lossy()}));
    let h = read(&html);
    for want in [
        "Table Sales",
        "SUM(Sales[Amount])",
        "Product[Name] = &quot;Apple&quot;",
        "Item Current",
        "Perspective Sales view",
        "Montant",
        "visual: page Overview, visual v1, visual type card, role Values",
        "row filter: role Readers, table Product",
    ] {
        assert!(h.contains(want), "missing {want:?} in the HTML");
    }

    // without usage, nothing says where an object is used
    let r = run(&mut s, "model.document", json!({"include_usage": false}));
    let bytes = bicraft_engine_test_base64(&r["data"]);
    let md = String::from_utf8(bytes).unwrap();
    assert!(!md.contains("Used by"), "{md}");
    assert!(md.contains("Measure Total"));
}

/// Base64 (standard alphabet) decoded, for answers that carry the file.
fn bicraft_engine_test_base64(v: &Value) -> Vec<u8> {
    let s = v.as_str().unwrap();
    let mut out = Vec::new();
    let mut buf = 0u32;
    let mut bits = 0;
    for c in s.bytes() {
        let x = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        buf = (buf << 6) | u32::from(x);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    out
}

#[test]
fn the_html_is_one_file_that_loads_nothing() {
    let dir = TempDir::new("model-doc-html");
    let mut s = shop();
    let out = dir.path().join("doc.html");
    let r = run(&mut s, "model.document", json!({"out": out.to_string_lossy()}));
    assert_eq!(r["format"], "html");
    let h = read(&out);
    assert!(h.starts_with("<!DOCTYPE html>"));
    // no external script, style, image, font or frame: every link is to a place in the page
    for bad in [
        "<link", " src=", "@import", "url(", "<iframe", "<img", "http://", "https://",
    ] {
        assert!(!h.contains(bad), "{bad} in the HTML");
    }
    let hrefs: Vec<&str> = h.split("href=\"").skip(1).collect();
    assert!(!hrefs.is_empty());
    for x in hrefs {
        assert!(
            x.starts_with('#'),
            "a link out of the page: {}",
            &x[..x.len().min(40)]
        );
    }
    // a contents list, a search box and both colour schemes
    assert!(h.contains("<nav aria-label=\"Contents\">"));
    assert!(h.contains("type=\"search\""));
    assert!(h.contains("prefers-color-scheme: dark"));
    // the model's own text is escaped, never markup
    let mut s2 = shop();
    run(
        &mut s2,
        "measure.set",
        json!({"name": "Total", "description": "<script>alert(1)</script> & co"}),
    );
    let out2 = dir.path().join("doc2.html");
    run(&mut s2, "model.document", json!({"out": out2.to_string_lossy()}));
    let h2 = read(&out2);
    assert!(h2.contains("&lt;script&gt;alert(1)&lt;/script&gt; &amp; co"));
    assert_eq!(
        h2.matches("<script>").count(),
        1,
        "only the page's own search script"
    );
}

#[test]
fn the_workbook_reads_back_with_a_sheet_per_kind() {
    let dir = TempDir::new("model-doc-xlsx");
    let mut s = shop();
    let out = dir.path().join("doc.xlsx");
    let r = run(&mut s, "model.document", json!({"out": out.to_string_lossy()}));
    assert_eq!(r["format"], "xlsx");
    // BIcraft's own workbook reader (Get data's Navigator) lists every sheet
    let nav = run(&mut s, "source.navigate", json!({"path": out.to_string_lossy()}));
    let text = nav.to_string();
    for sheet in [
        "Model",
        "Tables",
        "Columns",
        "Measures",
        "Relationships",
        "Hierarchies",
        "Roles",
        "Calculation groups",
        "Perspectives",
        "Translations",
        "Queries",
    ] {
        assert!(
            text.contains(&format!("\"{sheet}\"")),
            "sheet {sheet} missing: {text}"
        );
    }
    // and reads a sheet's rows: the measures with their DAX
    let item = nav["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"] == "Measures")
        .unwrap_or_else(|| panic!("{nav}"));
    let m = item["m"].as_str().unwrap().to_string();
    let p = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "data_root": dir.path().to_string_lossy()}),
    );
    let rows = p.to_string();
    assert!(rows.contains("SUM(Sales[Amount])"), "{rows}");
    assert!(rows.contains("Total"), "{rows}");
    // each column as wide as what it holds: the measures' names are shorter than their DAX
    let book = bicraft_opc::Package::open(&out).unwrap();
    let sheet = book.get("xl/worksheets/sheet4.xml").unwrap().bytes().unwrap();
    let sheet = String::from_utf8(sheet.to_vec()).unwrap();
    let widths: Vec<f64> = sheet
        .split(" width=\"")
        .skip(1)
        .map(|w| w.split('"').next().unwrap().parse().unwrap())
        .collect();
    assert!(widths[2] > widths[1], "{widths:?}");
    assert!(sheet.find("<cols>") < sheet.find("<sheetData>"));
}

#[test]
fn hidden_objects_and_power_query_text_can_be_left_out_or_redacted() {
    let dir = TempDir::new("model-doc-options");
    let mut s = shop();
    let out = dir.path().join("a.md");
    run(&mut s, "model.document", json!({"out": out.to_string_lossy()}));
    let all = read(&out);
    assert!(all.contains("| Secret |") && all.contains("Measure Hidden one"));
    assert!(all.contains("sql-secret.example.com") && all.contains("ShopDb"));

    run(
        &mut s,
        "model.document",
        json!({"out": out.to_string_lossy(), "include_hidden": false, "m_source": "redact"}),
    );
    let red = read(&out);
    assert!(
        !red.contains("| Secret |") && !red.contains("Hidden one"),
        "{red}"
    );
    assert!(
        !red.contains("sql-secret.example.com") && !red.contains("ShopDb"),
        "{red}"
    );
    assert!(
        red.contains("Sql.Database(Server"),
        "the query keeps its shape: {red}"
    );
    assert!(red.contains("Measure Total"));

    run(
        &mut s,
        "model.document",
        json!({"out": out.to_string_lossy(), "m_source": "omit"}),
    );
    let none = read(&out);
    assert!(
        !none.contains("Sql.Database") && !none.contains("sql-secret.example.com"),
        "{none}"
    );
    assert!(none.contains("Power Query (M) text is left out."));
    // the session's model is not changed
    let m = s.model.as_ref().unwrap();
    assert!(m.expressions[0].expression.contains("sql-secret.example.com"));
}

#[test]
fn the_same_model_gives_the_same_bytes_and_no_local_path() {
    let dir = TempDir::new("model-doc-stable");
    let mut s = shop();
    for f in ["markdown", "html", "xlsx"] {
        let a = run(&mut s, "model.document", json!({"format": f}));
        let b = run(&mut shop(), "model.document", json!({"format": f}));
        assert_eq!(a["data"], b["data"], "{f}");
        let bytes = bicraft_engine_test_base64(&a["data"]);
        if f != "xlsx" {
            let t = String::from_utf8(bytes).unwrap();
            assert!(!t.contains('\r'), "{f}: CR in the output");
            assert!(!t.contains(&*dir.path().to_string_lossy()));
        }
    }
    // a folder: an index and a file per table, linked
    let folder = dir.path().join("docs");
    let r = run(
        &mut s,
        "model.document",
        json!({"out": folder.to_string_lossy(), "split": true}),
    );
    let files: Vec<String> = r["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_str().unwrap().to_string())
        .collect();
    assert_eq!(files.first().map(String::as_str), Some("index.md"));
    assert!(files.contains(&"tables/001-sales.md".to_string()), "{files:?}");
    let index = read(&folder.join("index.md"));
    assert!(index.contains("](tables/001-sales.md)"));
    assert!(read(&folder.join("tables/001-sales.md")).contains("SUM(Sales[Amount])"));
}

#[test]
fn the_usage_in_other_reports_is_listed_too() {
    let dir = TempDir::new("engine-modeldoc-reports");
    // another file's report shows a measure the open one does not
    let mut other = shop();
    if let Some(FieldRef::Measure { measure, .. }) = other
        .report
        .as_mut()
        .map(|r| &mut r.pages[0].visuals[0].fields[0].field)
    {
        *measure = "Hidden one".into();
    }
    run(
        &mut other,
        "file.save_as",
        json!({"path": dir.join("Regional.pbip")}),
    );
    let mut s = shop();
    let doc = |s: &mut Session, name: &str, reports: Value| {
        let out = dir.join(name);
        run(s, "model.document", json!({"out": out, "reports": reports}));
        read(&out)
    };
    let alone = doc(&mut s, "alone.md", Value::Null);
    assert!(!alone.contains("Regional.pbip"));
    let both = doc(&mut s, "both.md", json!([dir.join("Regional.pbip")]));
    let line = both
        .lines()
        .find(|l| l.contains("Regional.pbip"))
        .unwrap_or_else(|| panic!("{both}"));
    assert!(line.contains("visual"), "{line}");
    // named by its file, never by its folder
    assert!(!both.contains(&dir.path().display().to_string()));
    let e = s
        .execute(
            "model.document",
            &json!({"include_usage": false, "reports": [dir.join("Regional.pbip")]}),
        )
        .unwrap_err();
    assert!(e.contains("include_usage"), "{e}");
}

#[test]
fn invalid_requests_are_refused() {
    let mut s = shop();
    for p in [
        json!({"format": "pdf"}),
        json!({"m_source": "some"}),
        json!({"split": true}),
        json!({"split": true, "format": "html", "out": "x"}),
        json!({"out": ""}),
        json!({"include_usage": "yes"}),
        json!({"bogus": 1}),
    ] {
        assert!(s.execute("model.document", &p).is_err(), "{p}");
    }
    assert!(Session::new().execute("model.document", &json!({})).is_err());
}

/// A PBIX gives its model no name: the document takes the file's stem, and with no file either it
/// writes no name (no `Model documentation: ` with nothing after it, no empty Name row).
#[test]
fn a_model_without_a_name_takes_the_files() {
    let dir = TempDir::new("model-doc-name");
    let mut s = shop();
    if let Some(m) = s.model.as_mut() {
        m.name = String::new();
    }
    let text = |s: &mut Session, f: &str| {
        let r = run(s, "model.document", json!({"format": f}));
        String::from_utf8(bicraft_engine_test_base64(&r["data"])).unwrap()
    };
    let md = text(&mut s, "markdown");
    assert!(md.starts_with("# Model documentation\n"), "{md}");
    assert!(!md.contains("Model documentation:"), "{md}");
    assert!(!text(&mut s, "html").contains("Model documentation:"));
    // the workbook's Model sheet has no Name row
    let out = dir.path().join("doc.xlsx");
    run(&mut s, "model.document", json!({"out": out.to_string_lossy()}));
    let nav = run(&mut s, "source.navigate", json!({"path": out.to_string_lossy()}));
    let item = nav["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"] == "Model")
        .unwrap_or_else(|| panic!("{nav}"));
    let p = run(
        &mut s,
        "query.preview",
        json!({"expression": item["m"], "data_root": dir.path().to_string_lossy()}),
    );
    assert!(p.to_string().contains("Culture"), "{p}");
    assert!(!p.to_string().contains("\"Name\""), "{p}");

    s.source = Some(bicraft_engine::Source::Bim {
        path: dir.path().join("Quarterly sales.bim"),
    });
    let md = text(&mut s, "markdown");
    assert!(md.starts_with("# Model documentation: Quarterly sales\n"), "{md}");
}

/// A text means the same in every format: an end of line that is a carriage return alone, an entity
/// that is only text, and characters that count twice in a cell.
#[test]
fn a_text_is_the_same_in_every_format() {
    let dir = TempDir::new("model-doc-texts");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(&mut s, "table.add", json!({"name": "T"}));
    for (name, description) in [
        ("Lines", "one\rtwo\r\nR&amp;D".to_string()),
        ("Code", "\t1. first".to_string()),
        ("Faces", "\u{1f600}".repeat(20_000)),
    ] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "T", "name": name, "expression": "1", "description": description}),
        );
    }
    let mut made = |ext: &str| {
        let out = dir.path().join(format!("doc.{ext}"));
        run(
            &mut s,
            "model.document",
            json!({"out": out.display().to_string()}),
        );
        out
    };
    let html = read(&made("html"));
    assert!(html.contains("<p>one\ntwo\nR&amp;amp;D</p>"));
    let markdown = read(&made("md"));
    assert!(markdown.contains("\none two R\\&amp;D\n"));
    // neither code nor a list
    assert!(markdown.contains("\n1\\. first\n"));
    // a cell holds 32,767 UTF-16 units; a program that finds more calls the workbook damaged
    let book = bicraft_opc::Package::open(&made("xlsx")).unwrap();
    let sheets = book.parts.iter().filter(|p| p.name.starts_with("xl/worksheets/"));
    let xml: String = sheets
        .map(|p| String::from_utf8(p.data.clone()).unwrap())
        .collect();
    let longest = xml
        .split("<t xml:space=\"preserve\">")
        .filter_map(|t| t.split("</t>").next())
        .map(|t| t.encode_utf16().count())
        .max();
    assert!(longest.is_some_and(|n| n > 20_000 && n <= 32_767), "{longest:?}");
}
