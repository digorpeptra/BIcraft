//! PDF output tests: every page becomes one PDF page at its size, read back by our own
//! structural reader (`pdf_read.rs`): cross-reference table, objects, fonts embedded with a
//! ToUnicode map, text extracted, images, and the raster fallback of a visual too large to record.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::*;

fn opts() -> RenderOptions {
    RenderOptions {
        system_fonts: false,
        ..RenderOptions::default()
    }
}

fn report(pages: Value) -> Value {
    json!({
        "version": 1,
        "model": {"culture": "en-US", "tables": []},
        "report": {"theme": null, "pages": pages}
    })
}

fn chart(name: &str, title: &str) -> Value {
    json!({"name": name, "type": "clusteredColumnChart", "x": 20, "y": 60, "width": 400, "height": 250, "title": title,
           "fields": [{"role": "Category", "kind": "column", "table": "Sales", "name": "Region"},
                      {"role": "Y", "kind": "measure", "table": "Sales", "name": "Total"}],
           "data": {"status": "ok",
                    "columns": [{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                                {"name": "Total", "role": "Y", "kind": "measure"}],
                    "rows": [["North", 120.0], ["South", 80.0], ["East", 45.5]]}})
}

fn textbox(name: &str, text: &str) -> Value {
    json!({"name": name, "type": "textbox", "x": 20, "y": 10, "width": 500, "height": 40,
           "text": {"paragraphs": [{"runs": [{"text": text, "font_size": 18, "bold": true}]}]}})
}

fn sample() -> Value {
    report(json!([
        {"name": "p1", "display_name": "Overview", "width": 1280, "height": 720,
         "visuals": [textbox("t1", "Sales overview Δ 2025"), chart("c1", "Total by Region")]},
        {"name": "p2", "display_name": "Details", "width": 800, "height": 1200,
         "visuals": [textbox("t2", "Details page")]}
    ]))
}

fn pdf(s: &Value, pages: &[usize]) -> PdfDocument {
    let fonts = FontBook::bundled_only();
    render_pdf(
        s,
        pages,
        &HashMap::<String, Vec<u8>>::new(),
        &fonts,
        &opts(),
        "Sales",
    )
    .unwrap()
}

#[test]
fn pages_fonts_and_text_read_back() {
    let doc = pdf(&sample(), &[0, 1]);
    let info = pdf_read::inspect(&doc.bytes).unwrap();
    assert_eq!(info.version, "1.7");
    assert_eq!(info.title.as_deref(), Some("Sales"));
    // one PDF page per report page, at its aspect ratio (0.75 pt per report pixel)
    assert_eq!(info.pages.len(), 2);
    assert_eq!((info.pages[0].width, info.pages[0].height), (960.0, 540.0));
    assert_eq!((info.pages[1].width, info.pages[1].height), (600.0, 900.0));
    assert_eq!((doc.pages[1].width_pt, doc.pages[1].height_pt), (600.0, 900.0));
    // the text is real text: titles, labels and a Greek letter from the bundled Noto fallback
    let t0 = &info.pages[0].text;
    for want in [
        "Sales overview Δ 2025",
        "Total by Region",
        "North",
        "South",
        "East",
    ] {
        assert!(t0.contains(want), "`{want}` not in {t0:?}");
    }
    assert!(
        info.pages[1].text.contains("Details page"),
        "{:?}",
        info.pages[1].text
    );
    assert!(!info.pages[1].text.contains("North"));
    // every font is embedded as a subset, with a ToUnicode map
    assert!(!info.fonts.is_empty());
    for f in &info.fonts {
        assert!(f.embedded && f.to_unicode && f.subtype == "Type0", "{f:?}");
        assert!(f.base_font.chars().nth(6) == Some('+'), "{f:?}");
    }
    assert!(
        info.fonts.iter().any(|f| f.base_font.contains("Selawik")),
        "{:?}",
        info.fonts
    );
    assert!(
        info.fonts.iter().any(|f| f.base_font.contains("Noto")),
        "{:?}",
        info.fonts
    );
    assert!(doc.fonts.iter().all(|f| f.embedded && f.glyphs > 0));
    // vector, not images: no image drawn, nothing placed as a raster
    assert_eq!(info.pages[0].images, 0);
    assert_eq!(doc.pages[0].raster_parts, 0);
    // size sanity: font subsets keep the file small
    assert!(doc.bytes.len() < 200_000, "{} bytes", doc.bytes.len());
    assert!(doc.bytes.len() > 2_000);
}

#[test]
fn output_is_deterministic_and_structured() {
    let a = pdf(&sample(), &[0]);
    let b = pdf(&sample(), &[0]);
    assert_eq!(a.bytes, b.bytes);
    // the golden structure: header, objects, xref table, trailer
    let s = String::from_utf8_lossy(&a.bytes);
    assert!(s.starts_with("%PDF-1.7\n"));
    assert!(s.ends_with("%%EOF\n"));
    for key in [
        "/Type /Catalog",
        "/Type /Pages",
        "/Type /Page ",
        "/Subtype /Type0",
        "/Encoding /Identity-H",
        "/Subtype /CIDFontType2",
        "/CIDToGIDMap /Identity",
        "/FontFile2",
        "/ToUnicode",
        "/Type /FontDescriptor",
        "/Producer (BIcraft",
    ] {
        assert!(s.contains(key), "{key} missing");
    }
    let info = pdf_read::inspect(&a.bytes).unwrap();
    // catalog, pages, info, resources, a content stream and a page, and per font: type 0,
    // descendant, descriptor, file and ToUnicode
    assert!(info.objects >= 6 + 5 * info.fonts.len(), "{}", info.objects);
}

/// A disabled button, whose body is drawn dimmed.
fn dimmed() -> Value {
    json!({"name": "c2", "type": "actionButton", "x": 10, "y": 10, "width": 300, "height": 60,
        "title": "Way out", "format": {"title": {"show": true, "text": "Way out"}},
        "button": {"text": "Leave now"}, "interaction": {"button": {"kind": "Back", "enabled": false}}})
}

#[test]
fn transparency_and_images() {
    let mut pm = tiny_skia::Pixmap::new(4, 4).unwrap();
    pm.fill(tiny_skia::Color::from_rgba8(0, 0, 255, 128));
    let id = "0123456789abcdef0123456789abcdef".to_string();
    let mut assets = HashMap::new();
    assets.insert(id.clone(), pm.encode_png().unwrap());
    let dimmed = dimmed();
    let mut s = report(
        json!([{"name": "p1", "display_name": "P", "width": 640, "height": 360,
        "visuals": [dimmed, {"name": "im", "type": "image", "x": 450, "y": 10, "width": 100, "height": 100,
                              "image": {"id": id, "mime": "image/png", "width": 4, "height": 4}}]}]),
    );
    s["report"]["pages"][0]["background_image"] =
        json!({"image": {"id": id, "mime": "image/png", "width": 4, "height": 4}, "fit": "fit"});
    let fonts = FontBook::bundled_only();
    let doc = render_pdf(&s, &[0], &assets, &fonts, &opts(), "T").unwrap();
    let info = pdf_read::inspect(&doc.bytes).unwrap();
    let text = &info.pages[0].text;
    // the dimmed button is a transparency group whose text is still there
    assert!(text.contains("Leave now"), "{text:?}");
    assert!(String::from_utf8_lossy(&doc.bytes).contains("/S /Transparency"));
    assert!(String::from_utf8_lossy(&doc.bytes).contains("/SMask"));
    assert!(info.pages[0].images >= 1, "{:?}", info.pages[0]);
}

#[test]
fn a_visual_too_large_to_record_is_placed_as_an_image() {
    let s = sample();
    let fonts = FontBook::bundled_only();
    let assets = HashMap::<String, Vec<u8>>::new();
    let job = PdfJob {
        title: "T",
        cap: 40,
        conf: PdfConformance::default(),
    };
    let small = pdf_with_cap(&s, &[0], &assets, &fonts, &opts(), &job).unwrap();
    let full = pdf(&s, &[0]);
    assert_eq!(full.pages[0].raster_parts, 0);
    assert!(small.pages[0].raster_parts >= 1, "{:?}", small.pages[0]);
    let info = pdf_read::inspect(&small.bytes).unwrap();
    assert!(info.pages[0].images >= 1);
    // the text box still records as text
    assert!(
        info.pages[0].text.contains("Sales overview"),
        "{:?}",
        info.pages[0].text
    );
}

#[test]
fn links_go_where_the_reports_do() {
    let words = json!({"name": "t", "type": "textbox", "x": 20, "y": 10, "width": 500, "height": 40,
        "text": {"paragraphs": [{"runs": [{"text": "Read ", "font_size": 18},
            {"text": "the two pages", "font_size": 18, "url": "https://example.com/a (b)?q=\u{e9}"},
            {"text": " first", "font_size": 18}]}]}});
    let table = json!({"name": "tb", "type": "tableEx", "x": 20, "y": 100, "width": 400, "height": 200,
        "fields": [{"role": "Values", "name": "Site"}],
        "data": {"status": "ok", "columns": [{"name": "Site", "kind": "column", "data_type": "string"}],
            "rows": [["here"], ["there"]],
            "cell_styles": [{"r": 0, "c": 0, "url": "https://example.com/here"},
                            {"r": 1, "c": 0, "url": "javascript:alert(1)"}]}});
    let button = |name: &str, x: i32, b: Value| {
        json!({"name": name, "type": "actionButton", "x": x, "y": 400, "width": 100, "height": 40,
               "text": {"content": name}, "interaction": {"button": b}})
    };
    let s = report(json!([
        {"name": "p1", "display_name": "First", "width": 1280, "height": 720, "visuals": [words, table,
            button("next", 20, json!({"kind": "PageNavigation", "page": "p2", "enabled": true})),
            button("gone", 200, json!({"kind": "PageNavigation", "page": "p3", "enabled": true})),
            button("site", 400, json!({"kind": "WebUrl", "url": "https://example.com/", "enabled": true}))]},
        {"name": "p2", "display_name": "Second", "width": 800, "height": 600, "visuals": []},
        {"name": "p3", "display_name": "Third", "width": 800, "height": 600, "visuals": []}
    ]));
    let doc = pdf(&s, &[0, 1]);
    let info = pdf_read::inspect(&doc.bytes).unwrap();
    let links = &info.pages[0].links;
    let to = |url: &str| links.iter().filter(|l| l.url.as_deref() == Some(url)).count();
    // one link for the words of a run, one for a cell, one for a button
    assert_eq!(to("https://example.com/a%20(b)?q=%C3%A9"), 1, "{links:?}");
    assert_eq!(to("https://example.com/here"), 1, "{links:?}");
    assert_eq!(to("https://example.com/"), 1, "{links:?}");
    // a page of the document; not one it leaves out, nor an address that is no page of the web
    assert_eq!(links.iter().filter(|l| l.page == Some(1)).count(), 1);
    assert_eq!(links.len(), 4, "{links:?}");
    let words = links.iter().find(|l| l.contents == "the two pages").unwrap();
    // over its words: under the page's top, after the first word, narrower than the text box
    let [l, b, r, t] = words.rect;
    assert!(l > 15.0 + 10.0 && r < 390.0 && r - l > 50.0, "{:?}", words.rect);
    assert!(t <= 540.0 - 7.0 && b >= 540.0 - 38.0, "{:?}", words.rect);
    // tagged: the link's words are its own, in the paragraph they are read in
    let at = info
        .structure
        .iter()
        .position(|n| n.text == "the two pages")
        .unwrap();
    assert_eq!(info.structure[at].role, "Link");
    let para = info.structure[..at]
        .iter()
        .rev()
        .find(|n| n.depth < info.structure[at].depth);
    let para = para.unwrap();
    assert!(
        para.role == "P" && para.text.contains("Read") && para.text.contains("first"),
        "{para:?}"
    );
    assert!(info.ua_issues().is_empty(), "{:?}", info.ua_issues());
}

#[test]
fn a_character_no_face_has_is_still_text() {
    let s = report(
        json!([{"name": "p1", "display_name": "P", "width": 640, "height": 360,
        "visuals": [textbox("t", "ok \u{58f2}\u{4e0a} end")]}]),
    );
    let doc = pdf(&s, &[0]);
    let info = pdf_read::inspect(&doc.bytes).unwrap();
    let text = &info.pages[0].text;
    assert!(text.contains("ok \u{58f2}\u{4e0a} end"), "{text:?}");
    assert!(info.ua_issues().is_empty(), "{:?}", info.ua_issues());
}

#[test]
fn a_pages_pixels_are_drawn_only_when_something_reads_them() {
    let s = sample();
    let fonts = FontBook::bundled_only();
    let assets = HashMap::<String, Vec<u8>>::new();
    let blank = |d: &Drawn| d.cv.pm.data().iter().all(|b| *b == 0);
    // (operations a canvas records at most, high contrast, whether the pixels are read)
    for (cap, high_contrast, read) in [
        (canvas::MAX_VECTOR_OPS, false, false),
        (40, false, true),
        (canvas::MAX_VECTOR_OPS, true, true),
    ] {
        let o = RenderOptions {
            high_contrast,
            ..opts()
        };
        let _vector = canvas::VectorScope::with_cap(cap);
        let _contrast = canvas::ContrastScope::new(high_contrast);
        let (d, body) = record_page(&s, 0, &assets, &fonts, &o).unwrap();
        assert_eq!(blank(&d), !read, "{cap} {high_contrast}");
        // and what is recorded is what a painted drawing records, its images included
        let painted = draw_page(&s, 0, &assets, &fonts, &o).unwrap();
        assert!(!blank(&painted));
        let same = format!("{body:?}") == format!("{:?}", painted.cv.take_ops());
        assert!(same, "{cap} {high_contrast}");
    }
}

#[test]
fn missing_glyphs_and_hostile_pages_do_not_crash() {
    let s = report(
        json!([{"name": "p1", "display_name": "P", "width": 1e9, "height": 400,
        "visuals": [textbox("t", "北京 \u{200b}\u{fe0f} ok"), {"name": "x", "type": "card", "x": f64::MAX}]}]),
    );
    let doc = pdf(&s, &[0]);
    let info = pdf_read::inspect(&doc.bytes).unwrap();
    assert_eq!(info.pages.len(), 1);
    assert!(info.pages[0].text.contains("ok"), "{:?}", info.pages[0].text);
    // a page index past the end is an error, not a panic
    let fonts = FontBook::bundled_only();
    assert!(render_pdf(&s, &[7], &HashMap::<String, Vec<u8>>::new(), &fonts, &opts(), "").is_err());
    // no page: an empty document that still reads
    let empty = pdf(&s, &[]);
    assert_eq!(pdf_read::inspect(&empty.bytes).unwrap().pages.len(), 0);
}

#[test]
fn every_truncation_of_a_pdf_is_an_error_or_a_reading() {
    let doc = pdf(&sample(), &[0]);
    for cut in (0..doc.bytes.len()).step_by(61) {
        let _ = pdf_read::inspect(&doc.bytes[..cut]);
    }
    let mut flipped = doc.bytes.clone();
    for i in (0..flipped.len()).step_by(97) {
        flipped[i] ^= 0x55;
    }
    let _ = pdf_read::inspect(&flipped);
}

#[test]
fn rendering_raster_is_unchanged_by_recording() {
    // the PNG of a page is the same whether or not canvases record vectors
    let s = sample();
    let fonts = FontBook::bundled_only();
    let a = render_page(&s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &opts()).unwrap();
    let b = {
        let _v = canvas::VectorScope::new();
        render_page(&s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &opts()).unwrap()
    };
    assert_eq!(a.png, b.png);
}

/// Selawik Bold (the text boxes' bold runs) with its `OS/2` `fsType` set to `fs`.
fn selawik_with_fs_type(fs: u16) -> Vec<u8> {
    let mut b = crate::fonts::SELAWIK_BOLD.to_vec();
    let n = u16::from_be_bytes([b[4], b[5]]) as usize;
    for i in 0..n {
        let r = 12 + i * 16;
        if &b[r..r + 4] == b"OS/2" {
            let off = u32::from_be_bytes([b[r + 8], b[r + 9], b[r + 10], b[r + 11]]) as usize;
            b[off + 8..off + 10].copy_from_slice(&fs.to_be_bytes());
        }
    }
    b
}

#[test]
fn a_face_whose_licence_forbids_embedding_is_drawn_as_outlines_and_stays_searchable() {
    let dir = crate::tempdir::TempDir::new("pdf-fstype");
    std::fs::write(dir.join("restricted.ttf"), selawik_with_fs_type(0x0002)).unwrap();
    let fonts = FontBook::with(vec![dir.to_path_buf()], false);
    let s = report(
        json!([{"name": "p1", "display_name": "P", "width": 640, "height": 360,
        "visuals": [textbox("t", "Restricted face")]}]),
    );
    let doc = render_pdf(&s, &[0], &HashMap::<String, Vec<u8>>::new(), &fonts, &opts(), "T").unwrap();
    let info = pdf_read::inspect(&doc.bytes).unwrap();
    // the restricted face is listed as not embedded; the text is invisible Helvetica over the
    // outlines, so a search still finds it
    assert!(
        doc.fonts
            .iter()
            .any(|f| !f.embedded && f.name.contains("Selawik")),
        "{:?}",
        doc.fonts
    );
    assert!(
        info.fonts
            .iter()
            .any(|f| f.base_font == "Helvetica" && !f.embedded),
        "{:?}",
        info.fonts
    );
    assert!(
        info.pages[0].text.contains("Restricted"),
        "{:?}",
        info.pages[0].text
    );
}

#[test]
fn the_outline_has_an_entry_per_page_that_goes_to_it() {
    let doc = pdf(&sample(), &[1, 0]);
    let info = pdf_read::inspect(&doc.bytes).unwrap();
    let got: Vec<(usize, &str, Option<usize>)> = info
        .outline
        .iter()
        .map(|o| (o.depth, o.title.as_str(), o.page))
        .collect();
    assert_eq!(got, [(0, "Details", Some(0)), (0, "Overview", Some(1))]);
    // shown beside the pages when there are several, not for one page
    assert!(String::from_utf8_lossy(&doc.bytes).contains("/PageMode /UseOutlines"));
    let one = pdf(&sample(), &[0]);
    assert!(!String::from_utf8_lossy(&one.bytes).contains("/PageMode"));
    assert_eq!(pdf_read::inspect(&one.bytes).unwrap().outline.len(), 1);
    // a page without a display name is listed by its name
    let s = report(json!([{"name": "p9", "display_name": "", "width": 640, "height": 360, "visuals": []}]));
    let info = pdf_read::inspect(&pdf(&s, &[0]).bytes).unwrap();
    assert_eq!(info.outline[0].title, "p9");
}

#[test]
fn the_document_is_tagged_with_a_section_per_page_and_visual() {
    let mut s = sample();
    s["report"]["pages"][0]["visuals"][1]["alt_text"] = json!("Column chart of total sales by region");
    let doc = pdf(&s, &[0, 1]);
    let info = pdf_read::inspect(&doc.bytes).unwrap();
    assert!(info.marked);
    assert_eq!(info.lang.as_deref(), Some("en-US"));
    assert!(info.structure_issues.is_empty(), "{:?}", info.structure_issues);
    let tree: Vec<(usize, &str, Option<&str>)> = info
        .structure
        .iter()
        .filter(|n| !matches!(n.role.as_str(), "P" | "TR" | "TH" | "TD"))
        .map(|n| (n.depth, n.role.as_str(), n.title.as_deref()))
        .collect();
    assert_eq!(
        tree,
        [
            (0, "Document", None),
            (1, "Sect", Some("Overview")),
            (2, "H1", None),
            (2, "Sect", Some("textbox")),
            (2, "Sect", Some("Total by Region")),
            (3, "H2", None),
            (3, "Figure", None),
            (3, "Table", None),
            (1, "Sect", Some("Details")),
            (2, "H1", None),
            (2, "Sect", Some("textbox")),
        ]
    );
    // the chart (it has alt text) is a figure, its marks and labels inside it, its title a heading
    let head = info.structure.iter().find(|n| n.role == "H2").unwrap();
    assert_eq!(head.text, "Total by Region");
    let fig = info.structure.iter().find(|n| n.role == "Figure").unwrap();
    assert_eq!(fig.alt.as_deref(), Some("Column chart of total sales by region"));
    assert_eq!(fig.page, Some(0));
    assert!(fig.text.contains("North"), "{:?}", fig.text);
    // a text box's words are one paragraph per line
    let paras: Vec<&str> = info
        .structure
        .iter()
        .filter(|n| n.role == "P")
        .map(|n| n.text.as_str())
        .collect();
    assert_eq!(paras, ["Sales overview Δ 2025", "Details page"]);
    // where its values may not be given as data, a chart's labels are paragraphs of their own beside
    // the figure
    let kept = RenderOptions {
        data_tables: false,
        ..opts()
    };
    let none = HashMap::<String, Vec<u8>>::new();
    let d = render_pdf(&sample(), &[0], &none, &FontBook::bundled_only(), &kept, "T").unwrap();
    let plain = pdf_read::inspect(&d.bytes).unwrap();
    assert!(!plain.structure.iter().any(|n| n.role == "Table"));
    let fig = plain.structure.iter().find(|n| n.role == "Figure").unwrap();
    assert!(fig.alt.is_some() && fig.text.is_empty());
    let labels: Vec<&str> = plain
        .structure
        .iter()
        .filter(|n| n.role == "P")
        .map(|n| n.text.as_str())
        .collect();
    for want in ["North", "South", "East"] {
        assert!(labels.contains(&want), "`{want}` not in {labels:?}");
    }
    // every piece of text is tagged or an artifact, and marked content nests
    for p in &info.pages {
        assert!(p.untagged_text.is_empty(), "{:?}", p.untagged_text);
        assert!(!p.unbalanced_marks);
    }
    // the document's language follows the formatting culture
    let fonts = FontBook::bundled_only();
    let fr = RenderOptions {
        culture: Some("fr-FR".into()),
        ..opts()
    };
    let d = render_pdf(&s, &[0], &HashMap::<String, Vec<u8>>::new(), &fonts, &fr, "T").unwrap();
    assert_eq!(
        pdf_read::inspect(&d.bytes).unwrap().lang.as_deref(),
        Some("fr-FR")
    );
}

#[test]
fn text_inside_a_transparency_group_is_tagged_through_the_group() {
    // a disabled button is drawn dimmed: a form XObject with marked content of its own
    let c = dimmed();
    let s = report(json!([{"name": "p1", "display_name": "P", "width": 640, "height": 360, "visuals": [c]}]));
    let doc = pdf(&s, &[0]);
    let b = String::from_utf8_lossy(&doc.bytes);
    assert!(b.contains("/S /Transparency"));
    let form = b
        .split("/Subtype /Form")
        .nth(1)
        .and_then(|f| f.split("stream").next());
    assert!(
        form.is_some_and(|f| f.contains("/StructParents ")),
        "no key for the form's content"
    );
    let info = pdf_read::inspect(&doc.bytes).unwrap();
    assert!(info.structure_issues.is_empty(), "{:?}", info.structure_issues);
    assert!(
        info.structure.iter().any(|n| n.text.contains("Leave now")),
        "{:?}",
        info.structure
    );
    assert!(info.pages[0].untagged_text.is_empty());
}

#[test]
fn calibri_text_embeds_the_carlito_subset() {
    let s = report(json!([
        {"name": "p1", "display_name": "Overview", "width": 1280, "height": 720,
         "visuals": [{"name": "t1", "type": "textbox", "x": 20, "y": 10, "width": 500, "height": 40,
                      "text": {"paragraphs": [{"runs": [{"text": "Calibri text", "font_size": 18,
                                                          "font_family": "Calibri"}]}]}}]}
    ]));
    let doc = pdf(&s, &[0]);
    let info = pdf_read::inspect(&doc.bytes).unwrap();
    assert!(
        info.pages[0].text.contains("Calibri text"),
        "{:?}",
        info.pages[0].text
    );
    // the renamed subset (Carlito's Reserved Font Name is not used), not Selawik
    assert!(
        info.fonts
            .iter()
            .any(|f| f.base_font.contains("BIcraftMetricSans")),
        "{:?}",
        info.fonts
    );
    assert!(
        !info.fonts.iter().any(|f| f.base_font.contains("Selawik")),
        "{:?}",
        info.fonts
    );
    assert!(
        !info.fonts.iter().any(|f| f.base_font.contains("Carlito")),
        "{:?}",
        info.fonts
    );
}

fn table(name: &str, x: i64, y: i64) -> Value {
    json!({"name": name, "type": "tableEx", "x": x, "y": y, "width": 400, "height": 200, "title": "Sales table",
           "format": {"title": {"show": false}},
           "data": {"status": "ok", "rows": [["North", 120.0], ["South", 80.0]],
                    "totals": [null, 200.0],
                    "columns": [{"name": "Region", "role": "Values", "kind": "column", "data_type": "string"},
                                {"name": "Total", "role": "Values", "kind": "measure", "data_type": "double"}]}})
}

fn pdf_as(s: &Value, conf: PdfConformance) -> PdfDocument {
    let fonts = FontBook::bundled_only();
    render_pdf_as(
        s,
        &[0],
        &HashMap::<String, Vec<u8>>::new(),
        &fonts,
        &opts(),
        "Sales",
        conf,
    )
    .unwrap()
}

#[test]
fn a_table_visual_is_tagged_as_a_table_of_header_and_data_cells() {
    let s = report(
        json!([{"name": "p1", "display_name": "P", "width": 640, "height": 360,
        "visuals": [table("t", 20, 20)]}]),
    );
    let info = pdf_read::inspect(&pdf(&s, &[0]).bytes).unwrap();
    assert!(info.structure_issues.is_empty(), "{:?}", info.structure_issues);
    let under_table: Vec<(usize, &str, &str, Option<&str>)> = info
        .structure
        .iter()
        .skip_while(|n| n.role != "Table")
        .map(|n| (n.depth, n.role.as_str(), n.text.as_str(), n.scope.as_deref()))
        .collect();
    let d = under_table.first().map_or(0, |n| n.0);
    let head: Vec<(usize, &str, &str, Option<&str>)> = under_table
        .iter()
        .take(9)
        .map(|n| (n.0 - d, n.1, n.2, n.3))
        .collect();
    assert_eq!(
        head,
        [
            (0, "Table", "", None),
            (1, "TR", "", None),
            (2, "TH", "Region", Some("Column")),
            (2, "TH", "Total", Some("Column")),
            (1, "TR", "", None),
            (2, "TD", "North", None),
            (2, "TD", "120", None),
            (1, "TR", "", None),
            (2, "TD", "South", None),
        ],
        "{:?}",
        info.structure
    );
    // every row has a cell per column, an empty one included (the total row's first cell
    // when it has no label), so the cells stay under their headers
    let mut cells = Vec::new();
    for n in &under_table {
        match n.1 {
            "TR" => cells.push(0),
            "TH" | "TD" => {
                if let Some(c) = cells.last_mut() {
                    *c += 1;
                }
            }
            _ => {}
        }
    }
    assert!(cells.len() >= 3 && cells.iter().all(|c| *c == 2), "{cells:?}");
    assert!(info.ua_issues().is_empty(), "{:?}", info.ua_issues());
}

/// A matrix: Region > Category on rows (expanded), Channel on columns, two values.
fn matrix(name: &str) -> Value {
    let mut rows = Vec::new();
    for (r, c) in [("East", "Bikes"), ("East", "Kits"), ("West", "Bikes")] {
        for ch in ["Online", "Store"] {
            rows.push(json!([r, c, ch, 10.0, 2.0]));
        }
    }
    json!({"name": name, "type": "pivotTable", "x": 20, "y": 20, "width": 600, "height": 300, "title": "",
           "format": {"title": {"show": false}},
           "data": {"status": "ok", "rows": rows, "columns": [
               {"name": "Region", "role": "Rows", "kind": "column", "data_type": "string"},
               {"name": "Category", "role": "Rows", "kind": "column", "data_type": "string"},
               {"name": "Channel", "role": "Columns", "kind": "column", "data_type": "string"},
               {"name": "Amount", "role": "Values", "kind": "measure", "data_type": "double"},
               {"name": "Qty", "role": "Values", "kind": "measure", "data_type": "double"}]}})
}

#[test]
fn a_matrix_is_tagged_as_a_table_with_spanning_column_headers_and_row_headers_per_level() {
    let s = report(
        json!([{"name": "p1", "display_name": "P", "width": 700, "height": 400,
        "visuals": [matrix("m")]}]),
    );
    let info = pdf_read::inspect(&pdf(&s, &[0]).bytes).unwrap();
    assert!(info.structure_issues.is_empty(), "{:?}", info.structure_issues);
    assert!(info.ua_issues().is_empty(), "{:?}", info.ua_issues());
    let nodes: Vec<&pdf_read::StructNode> = info.structure.iter().skip_while(|n| n.role != "Table").collect();
    assert!(!nodes.is_empty(), "no Table: {:?}", info.structure);
    let by_id = |id: &str| {
        nodes
            .iter()
            .find(|n| n.id.as_deref() == Some(id))
            .map(|n| n.text.as_str())
    };
    // a column member's header spans its two values' columns
    let online = nodes
        .iter()
        .find(|n| n.role == "TH" && n.text == "Online")
        .unwrap_or_else(|| panic!("{nodes:?}"));
    assert_eq!(
        (online.scope.as_deref(), online.col_span),
        (Some("Column"), Some(2))
    );
    // the row members are row headers, a child's naming its parent's
    for t in ["East", "Bikes", "Kits", "West"] {
        assert!(
            nodes
                .iter()
                .any(|n| n.role == "TH" && n.text == t && n.scope.as_deref() == Some("Row")),
            "{t}: {nodes:?}"
        );
    }
    let kits = nodes.iter().find(|n| n.role == "TH" && n.text == "Kits").unwrap();
    let kit_heads: Vec<&str> = kits.headers.iter().filter_map(|h| by_id(h)).collect();
    assert!(kit_heads.contains(&"East"), "{kit_heads:?}");
    assert!(!kit_heads.contains(&"West"), "{kit_heads:?}");
    // a value cell is headed by its row's members and its column's member and value
    let mut row_of_kits = false;
    let mut cell_heads: Option<Vec<&str>> = None;
    for n in &nodes {
        match n.role.as_str() {
            "TR" => row_of_kits = false,
            "TH" if n.text == "Kits" => row_of_kits = true,
            "TD" if row_of_kits && cell_heads.is_none() => {
                cell_heads = Some(n.headers.iter().filter_map(|h| by_id(h)).collect());
            }
            _ => {}
        }
    }
    let cell_heads = cell_heads.unwrap_or_default();
    for h in ["East", "Kits", "Online", "Amount"] {
        assert!(cell_heads.contains(&h), "{h} not in {cell_heads:?}");
    }
    // every row covers every column (spans counted)
    let mut widths = Vec::new();
    let d = nodes.first().map_or(0, |n| n.depth);
    for n in &nodes {
        if n.depth <= d && n.role != "Table" {
            break;
        }
        match n.role.as_str() {
            "TR" => widths.push(0),
            "TH" | "TD" => {
                if let Some(w) = widths.last_mut() {
                    *w += n.col_span.unwrap_or(1);
                }
            }
            _ => {}
        }
    }
    assert!(
        widths.len() >= 6 && widths.iter().all(|w| *w == widths[0]),
        "{widths:?}"
    );
}

/// The rows of the first `Table` under a visual's section, each cell by what it says or shows.
fn table_rows(info: &pdf_read::PdfInfo) -> Vec<Vec<&str>> {
    let mut rows: Vec<Vec<&str>> = Vec::new();
    for n in info.structure.iter().skip_while(|n| n.role != "Table").skip(1) {
        match n.role.as_str() {
            "TR" => rows.push(Vec::new()),
            "TH" | "TD" => {
                if let Some(r) = rows.last_mut() {
                    r.push(n.said.as_deref().unwrap_or(&n.text));
                }
            }
            _ => break,
        }
    }
    rows
}

#[test]
fn a_chart_without_alt_text_says_what_it_shows_and_gives_its_values_as_a_table() {
    let info = pdf_read::inspect(&pdf(&sample(), &[0]).bytes).unwrap();
    let fig = info.structure.iter().find(|n| n.role == "Figure").unwrap();
    let alt = fig.alt.as_deref().unwrap();
    for want in ["Total by Region", "column chart", "North (120)", "East (45.5)"] {
        assert!(alt.contains(want), "`{want}` not in {alt:?}");
    }
    // its labels are the figure's: the table says them, once
    assert!(fig.text.contains("North"), "{:?}", fig.text);
    assert_eq!(
        table_rows(&info),
        [
            ["Region", "Total"],
            ["North", "120"],
            ["South", "80"],
            ["East", "45.5"]
        ]
    );
    // nothing of the table is drawn, so a copy of the page has its texts once
    assert_eq!(info.pages[0].text.matches("North").count(), 1);
    assert!(info.ua_issues().is_empty(), "{:?}", info.ua_issues());
    // a text box is no figure
    assert_eq!(info.structure.iter().filter(|n| n.role == "Figure").count(), 1);
}

#[test]
fn a_charts_words_are_in_the_documents_language_or_say_theirs() {
    let told = |culture: &str| {
        let mut s = sample();
        s["model"]["culture"] = json!(culture);
        let info = pdf_read::inspect(&pdf(&s, &[0]).bytes).unwrap();
        let fig = info.structure.into_iter().find(|n| n.role == "Figure").unwrap();
        (fig.alt.unwrap(), fig.lang)
    };
    let (fr, lang) = told("fr-FR");
    assert!(
        fr.contains("maximum North (120)") && fr.contains("(45,5)"),
        "{fr}"
    );
    assert_eq!(lang, None);
    let (ja, lang) = told("ja-JP");
    assert!(ja.contains("集合縦棒グラフ。") && lang.is_none(), "{ja}");
    // no words in Arabic: English ones, said to be
    let (ar, lang) = told("ar-SA");
    assert!(ar.contains("highest"), "{ar}");
    assert_eq!(lang.as_deref(), Some("en"));
}

#[test]
fn a_long_result_says_which_of_its_rows_are_given() {
    let mut s = sample();
    let rows: Vec<Value> = (0..150).map(|i| json!([format!("R{i}"), i])).collect();
    let v = &mut s["report"]["pages"][0]["visuals"][1];
    v["data"]["rows"] = json!(rows);
    v["data"]["total_rows"] = json!(2150);
    let info = pdf_read::inspect(&pdf(&s, &[0]).bytes).unwrap();
    let t = info.structure.iter().find(|n| n.role == "Table").unwrap();
    let summary = t.summary.as_deref().unwrap();
    assert!(
        summary.contains("Total by Region") && summary.contains("of 2,150"),
        "{summary}"
    );
    assert!(table_rows(&info).len() <= 101);
    // a table visual: the rows it shows, of all it has
    let mut t = table("t", 20, 20);
    t["data"]["rows"] = json!(rows);
    let s = report(json!([{"name": "p1", "display_name": "P", "width": 640, "height": 360, "visuals": [t]}]));
    let info = pdf_read::inspect(&pdf(&s, &[0]).bytes).unwrap();
    let t = info.structure.iter().find(|n| n.role == "Table").unwrap();
    let summary = t.summary.as_deref().unwrap();
    assert!(
        summary.starts_with("Rows 1 to ") && summary.ends_with(" of 150"),
        "{summary}"
    );
}

#[test]
fn a_result_of_unknown_length_is_not_counted() {
    let mut s = sample();
    let d = &mut s["report"]["pages"][0]["visuals"][1]["data"];
    d["total_rows"] = Value::Null;
    d["total_rows_over"] = json!(1000);
    let info = pdf_read::inspect(&pdf(&s, &[0]).bytes).unwrap();
    let t = info.structure.iter().find(|n| n.role == "Table").unwrap();
    let summary = t.summary.as_deref().unwrap();
    assert!(summary.contains("Rows 1 to 3 of more than 1,000"), "{summary}");
}

#[test]
fn a_slicer_says_what_is_selected() {
    let mut v = json!({"name": "s", "type": "slicer", "x": 10, "y": 10, "width": 200, "height": 200,
        "fields": [{"role": "Values", "kind": "column", "table": "Sales", "name": "Region"}],
        "data": {"status": "ok", "rows": [["North"], ["South"], ["East"]],
                 "columns": [{"name": "Region", "role": "Values", "kind": "column", "data_type": "string"}]}});
    let said = |v: &Value| -> Vec<String> {
        let s =
            report(json!([{"name": "p1", "display_name": "P", "width": 640, "height": 360, "visuals": [v]}]));
        let info = pdf_read::inspect(&pdf(&s, &[0]).bytes).unwrap();
        let p = info.structure.into_iter().filter(|n| n.role == "P");
        p.filter_map(|n| n.said).collect()
    };
    assert!(said(&v).is_empty(), "{:?}", said(&v));
    v["slicer"] = json!({"mode": "list", "selected": ["South", "East"]});
    assert_eq!(said(&v), ["Selected: South, East"]);
}

#[test]
fn a_table_with_alt_text_is_still_a_table_after_it() {
    let mut t = table("t", 20, 20);
    t["alt_text"] = json!("Sales of each region");
    let s = report(json!([{"name": "p1", "display_name": "P", "width": 640, "height": 360, "visuals": [t]}]));
    let info = pdf_read::inspect(&pdf(&s, &[0]).bytes).unwrap();
    let at = |p: &dyn Fn(&pdf_read::StructNode) -> bool| info.structure.iter().position(p);
    let alt = at(&|n| n.said.as_deref() == Some("Sales of each region")).unwrap();
    assert!(alt < at(&|n| n.role == "Table").unwrap());
    assert_eq!(table_rows(&info)[1], ["North", "120"]);
    assert!(info.ua_issues().is_empty(), "{:?}", info.ua_issues());
}

#[test]
fn a_text_cut_to_fit_and_one_from_right_to_left_are_said_whole() {
    let long = "A region whose name is far too long for the column that shows it in this small table";
    let mut t = table("t", 20, 20);
    t["width"] = json!(160);
    t["data"]["rows"] = json!([[long, 120.0], ["المنطقة (1)", 80.0]]);
    let s = report(json!([{"name": "p1", "display_name": "P", "width": 640, "height": 360, "visuals": [t]}]));
    let info = pdf_read::inspect(&pdf(&s, &[0]).bytes).unwrap();
    let rows = table_rows(&info);
    assert_eq!((rows[1][0], rows[2][0]), (long, "المنطقة (1)"));
}

/// A letter drawn with several glyphs, or with one that stands for other letters elsewhere, is copied as it
/// is written: each group of such glyphs carries its text, and every other glyph is in the font's map.
#[test]
fn marked_letters_carry_their_text() {
    let s = report(
        json!([{"name": "p1", "display_name": "P", "width": 640, "height": 360,
        "visuals": [textbox("t", "ที่อื่น กำไร ที่")]}]),
    );
    let bytes = pdf(&s, &[0]).bytes;
    let info = pdf_read::inspect(&bytes).unwrap();
    assert!(
        info.pages[0].text.contains("ที่อื่น กำไร ที่"),
        "{:?}",
        info.pages[0].text
    );
    assert!(info.ua_issues().is_empty(), "{:?}", info.ua_issues());
}

/// An emoji is a picture in a PDF, and its text is there to copy, a flag's and a family's too.
#[test]
fn an_emoji_is_a_picture_and_still_text() {
    let words = "On time \u{1f7e2} \u{1f1eb}\u{1f1f7} \u{1f469}\u{200d}\u{1f4bb} late";
    let of = |words: &str| {
        let s = report(
            json!([{"name": "p1", "display_name": "P", "width": 640, "height": 360,
            "visuals": [textbox("t", words)]}]),
        );
        pdf(&s, &[0]).bytes
    };
    let images = |b: &[u8]| b.windows(14).filter(|w| *w == b"/Subtype /Imag").count();
    let bytes = of(words);
    let info = pdf_read::inspect(&bytes).unwrap();
    assert!(info.pages[0].text.contains(words), "{:?}", info.pages[0].text);
    assert!(info.ua_issues().is_empty(), "{:?}", info.ua_issues());
    assert!(images(&bytes) >= 3 && images(&of("On time")) == 0);
}

#[test]
fn the_reading_order_is_the_tab_order_then_top_to_bottom_and_left_to_right() {
    // drawn back to front: c, b, a; read a, b, c (top to bottom)
    let mut a = textbox("a", "First");
    a["y"] = json!(10);
    a["z"] = json!(3);
    let mut b = textbox("b", "Second");
    b["y"] = json!(100);
    b["z"] = json!(2);
    let mut c = textbox("c", "Third");
    c["y"] = json!(200);
    c["z"] = json!(1);
    let read = |v: Vec<Value>| -> Vec<String> {
        let s =
            report(json!([{"name": "p1", "display_name": "P", "width": 640, "height": 360, "visuals": v}]));
        let info = pdf_read::inspect(&pdf(&s, &[0]).bytes).unwrap();
        info.structure
            .iter()
            .filter(|n| n.role == "P")
            .map(|n| n.text.clone())
            .collect()
    };
    assert_eq!(
        read(vec![c.clone(), b.clone(), a.clone()]),
        ["First", "Second", "Third"]
    );
    // the tab order goes first, whatever the position
    c["tab_order"] = json!(0);
    b["tab_order"] = json!(1000);
    assert_eq!(read(vec![c, b, a]), ["Third", "Second", "First"]);
}

#[test]
fn the_default_file_is_identified_as_pdf_ua_and_passes_our_checks() {
    let mut s = sample();
    if let Some(v) = s["report"]["pages"][0]["visuals"].as_array_mut() {
        v.push(table("t", 500, 400));
    }
    let doc = pdf(&s, &[0, 1]);
    let info = pdf_read::inspect(&doc.bytes).unwrap();
    let c = &info.conformance;
    assert_eq!(c.pdf_ua.as_deref(), Some("1"));
    assert_eq!(c.pdf_a, None);
    assert_eq!(c.xmp_title.as_deref(), Some("Sales"));
    assert!(c.display_doc_title && c.file_id && !c.xmp_filtered);
    assert!(info.ua_issues().is_empty(), "{:?}", info.ua_issues());
    // not PDF/A unless asked
    assert!(!info.pdfa_issues().is_empty());
    // PDF/UA off: no identification (the tags stay)
    let off = pdf_as(
        &s,
        PdfConformance {
            ua: false,
            archive: false,
        },
    );
    let off = pdf_read::inspect(&off.bytes).unwrap();
    assert_eq!(off.conformance.pdf_ua, None);
    assert!(off.marked && !off.structure.is_empty());
}

#[test]
fn pdf_a_2b_has_metadata_an_srgb_output_intent_and_an_id() {
    let s = sample();
    let both = PdfConformance {
        ua: true,
        archive: true,
    };
    let doc = pdf_as(&s, both);
    let info = pdf_read::inspect(&doc.bytes).unwrap();
    let c = &info.conformance;
    assert_eq!(c.pdf_a.as_deref(), Some("2B"));
    assert_eq!(c.pdf_ua.as_deref(), Some("1"));
    assert!(c.ua_schema_described);
    assert!(c.producer.is_some() && c.producer == c.xmp_producer);
    assert!(info.pdfa_issues().is_empty(), "{:?}", info.pdfa_issues());
    assert!(info.ua_issues().is_empty(), "{:?}", info.ua_issues());
    let p = c.output_intents.first().and_then(|o| o.profile.as_ref()).unwrap();
    assert_eq!(
        (p.class.as_str(), p.colour_space.as_str(), p.n),
        ("mntr", "RGB ", Some(3))
    );
    // the same input still gives the same bytes
    assert_eq!(doc.bytes, pdf_as(&s, both).bytes);
    // PDF/A alone: no PDF/UA identification, no schema to describe
    let a = pdf_as(
        &s,
        PdfConformance {
            ua: false,
            archive: true,
        },
    );
    let a = pdf_read::inspect(&a.bytes).unwrap();
    assert_eq!(a.conformance.pdf_ua, None);
    assert!(a.pdfa_issues().is_empty(), "{:?}", a.pdfa_issues());
    // a title with XML's characters round-trips through the metadata
    let fonts = FontBook::bundled_only();
    let t = render_pdf_as(
        &s,
        &[0],
        &HashMap::<String, Vec<u8>>::new(),
        &fonts,
        &opts(),
        "Q&A <2025>",
        both,
    )
    .unwrap();
    let ti = pdf_read::inspect(&t.bytes).unwrap();
    assert_eq!(ti.conformance.xmp_title.as_deref(), Some("Q&A <2025>"));
    assert!(ti.pdfa_issues().is_empty(), "{:?}", ti.pdfa_issues());
}

/// A minimal OpenType face with CFF outlines, built here (no font file from elsewhere): family
/// "Cefftest", `.notdef`, space and the ASCII letters, each glyph an empty charstring 600 units
/// wide.
fn cff_face() -> Vec<u8> {
    fn index(items: &[Vec<u8>]) -> Vec<u8> {
        let mut b = (items.len() as u16).to_be_bytes().to_vec();
        if items.is_empty() {
            return b;
        }
        b.push(4);
        let mut off = 1u32;
        b.extend_from_slice(&off.to_be_bytes());
        for it in items {
            off += it.len() as u32;
            b.extend_from_slice(&off.to_be_bytes());
        }
        for it in items {
            b.extend_from_slice(it);
        }
        b
    }
    fn int5(v: usize) -> Vec<u8> {
        let mut b = vec![29];
        b.extend_from_slice(&(v as i32).to_be_bytes());
        b
    }
    fn be16(v: u16) -> Vec<u8> {
        v.to_be_bytes().to_vec()
    }
    fn be32(v: u32) -> Vec<u8> {
        v.to_be_bytes().to_vec()
    }
    let n = 1 + 1 + 26 + 26;
    // CFF: header, Name, Top DICT (CharStrings, Private), String and Global Subr INDEXes,
    // CharStrings (each `endchar`), Private DICT (defaultWidthX 0)
    let header = vec![1u8, 0, 4, 4];
    let name = index(&[b"Cefftest-Regular".to_vec()]);
    let strings = index(&[]);
    let gsubrs = index(&[]);
    let charstrings = index(&vec![vec![14u8]; n]);
    let private = vec![139u8, 20];
    let top_index_len = 2 + 1 + 8 + 17;
    let cs_off = header.len() + name.len() + top_index_len + strings.len() + gsubrs.len();
    let priv_off = cs_off + charstrings.len();
    let mut top = int5(cs_off);
    top.push(17);
    top.extend(int5(private.len()));
    top.extend(int5(priv_off));
    top.push(18);
    let cff = [header, name, index(&[top]), strings, gsubrs, charstrings, private].concat();
    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    head[38..40].copy_from_slice(&(-200i16).to_be_bytes());
    head[40..42].copy_from_slice(&600i16.to_be_bytes());
    head[42..44].copy_from_slice(&800i16.to_be_bytes());
    head[48..50].copy_from_slice(&2i16.to_be_bytes());
    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    hhea[4..6].copy_from_slice(&800i16.to_be_bytes());
    hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes());
    hhea[10..12].copy_from_slice(&600u16.to_be_bytes());
    hhea[18..20].copy_from_slice(&1i16.to_be_bytes());
    hhea[34..36].copy_from_slice(&(n as u16).to_be_bytes());
    let maxp = [be32(0x0000_5000), be16(n as u16)].concat();
    let hmtx: Vec<u8> = (0..n).flat_map(|_| [be16(600), be16(0)].concat()).collect();
    // cmap: one format 12 table (Windows, full Unicode)
    let groups: [(u32, u32, u32); 3] = [(0x20, 0x20, 1), (0x41, 0x5A, 2), (0x61, 0x7A, 28)];
    let mut sub = [be16(12), be16(0), be32(16 + 12 * 3), be32(0), be32(3)].concat();
    for (a, b, g) in groups {
        sub.extend([be32(a), be32(b), be32(g)].concat());
    }
    let cmap = [be16(0), be16(1), be16(3), be16(10), be32(12), sub].concat();
    // name: family, subfamily, PostScript name (Windows, UTF-16BE)
    let names = [(1u16, "Cefftest"), (2, "Regular"), (6, "Cefftest-Regular")];
    let mut storage = Vec::new();
    let mut recs = Vec::new();
    for (id, t) in names {
        let u: Vec<u8> = t.encode_utf16().flat_map(u16::to_be_bytes).collect();
        recs.extend(
            [
                be16(3),
                be16(1),
                be16(0x409),
                be16(id),
                be16(u.len() as u16),
                be16(storage.len() as u16),
            ]
            .concat(),
        );
        storage.extend(u);
    }
    let name_t = [be16(0), be16(3), be16(6 + 12 * 3), recs, storage].concat();
    let mut os2 = vec![0u8; 96];
    os2[0..2].copy_from_slice(&4u16.to_be_bytes());
    os2[4..6].copy_from_slice(&400u16.to_be_bytes());
    os2[6..8].copy_from_slice(&5u16.to_be_bytes());
    os2[62..64].copy_from_slice(&0x40u16.to_be_bytes());
    os2[68..70].copy_from_slice(&800i16.to_be_bytes());
    os2[70..72].copy_from_slice(&(-200i16).to_be_bytes());
    os2[74..76].copy_from_slice(&800u16.to_be_bytes());
    os2[76..78].copy_from_slice(&200u16.to_be_bytes());
    os2[88..90].copy_from_slice(&700i16.to_be_bytes());
    let mut post = vec![0u8; 32];
    post[0..4].copy_from_slice(&0x0003_0000u32.to_be_bytes());
    crate::ttf_subset::sfnt(
        u32::from_be_bytes(*b"OTTO"),
        vec![
            (*b"CFF ", cff),
            (*b"OS/2", os2),
            (*b"cmap", cmap),
            (*b"head", head),
            (*b"hhea", hhea),
            (*b"hmtx", hmtx),
            (*b"maxp", maxp),
            (*b"name", name_t),
            (*b"post", post),
        ],
    )
}

#[test]
fn a_cff_face_is_embedded_whole_as_opentype() {
    let dir = crate::tempdir::TempDir::new("pdf-cff");
    std::fs::write(dir.join("cefftest.otf"), cff_face()).unwrap();
    let fonts = FontBook::with(vec![dir.to_path_buf()], false);
    let mut t = textbox("t", "Cff Text");
    t["text"]["paragraphs"][0]["runs"][0]["font_family"] = json!("Cefftest");
    let s = report(json!([{"name": "p1", "display_name": "P", "width": 640, "height": 360, "visuals": [t]}]));
    let both = PdfConformance {
        ua: true,
        archive: true,
    };
    let doc = render_pdf_as(
        &s,
        &[0],
        &HashMap::<String, Vec<u8>>::new(),
        &fonts,
        &opts(),
        "T",
        both,
    )
    .unwrap();
    let info = pdf_read::inspect(&doc.bytes).unwrap();
    assert!(
        doc.fonts
            .iter()
            .any(|f| f.embedded && f.name == "Cefftest-Regular"),
        "{:?}",
        doc.fonts
    );
    let f = info
        .fonts
        .iter()
        .find(|f| f.base_font == "Cefftest-Regular")
        .unwrap_or_else(|| panic!("{:?}", info.fonts));
    assert!(f.embedded && f.to_unicode, "{f:?}");
    assert_eq!(f.file.as_deref(), Some("FontFile3/OpenType"));
    assert_eq!(f.cid_subtype.as_deref(), Some("CIDFontType0"));
    // no Helvetica stand-in: the text is the face's own
    assert!(
        info.fonts.iter().all(|f| f.base_font != "Helvetica"),
        "{:?}",
        info.fonts
    );
    assert!(
        info.pages[0].text.contains("Cff Text"),
        "{:?}",
        info.pages[0].text
    );
    assert!(info.pdfa_issues().is_empty(), "{:?}", info.pdfa_issues());
}

/// The contrast ratio of two colours (RGB from 0 to 1, WCAG relative luminance).
fn ratio(a: [f64; 3], b: [f64; 3]) -> f64 {
    let lum = |c: [f64; 3]| {
        let l = |v: f64| {
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * l(c[0]) + 0.7152 * l(c[1]) + 0.0722 * l(c[2])
    };
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// High contrast (`RenderOptions::high_contrast`) reaches the PDF: the page is filled dark and
/// every text run reads on it at 7:1 or more; without the option the same page is light with
/// dark text, which would not.
#[test]
fn high_contrast_reaches_the_pdf() {
    let s = sample();
    let fonts = FontBook::bundled_only();
    let none = HashMap::<String, Vec<u8>>::new();
    let page = |hc: bool| {
        let o = RenderOptions {
            high_contrast: hc,
            ..opts()
        };
        let doc = render_pdf(&s, &[0], &none, &fonts, &o, "Sales").unwrap();
        pdf_read::inspect(&doc.bytes).unwrap().pages.remove(0)
    };
    let (plain, hc) = (page(false), page(true));
    for p in [&plain, &hc] {
        assert!(!p.fills.is_empty() && !p.text_fills.is_empty(), "{p:?}");
    }
    let black = [0.0, 0.0, 0.0];
    // the page: light without the option, dark with it
    assert!(ratio(plain.fills[0], black) > 15.0, "{:?}", plain.fills[0]);
    assert!(ratio(hc.fills[0], black) < 1.1, "{:?}", hc.fills[0]);
    for c in &hc.text_fills {
        assert!(ratio(*c, hc.fills[0]) >= 7.0, "{c:?} on {:?}", hc.fills[0]);
    }
    assert!(
        plain.text_fills.iter().any(|c| ratio(*c, black) < 7.0),
        "{:?}",
        plain.text_fills
    );
    // the option is scoped to that render: the next one is plain again
    assert_eq!(page(false).fills, plain.fills);
}

/// The figure's text and the rows of the table after it, of a page with visual `v` alone.
fn told_of(v: Value) -> (String, Vec<Vec<String>>, String) {
    let s =
        report(json!([{"name": "p1", "display_name": "P", "width": 1000, "height": 600, "visuals": [v]}]));
    let info = pdf_read::inspect(&pdf(&s, &[0]).bytes).unwrap();
    assert!(info.ua_issues().is_empty(), "{:?}", info.ua_issues());
    let of = |role: &str| info.structure.iter().find(|n| n.role == role);
    let alt = of("Figure").and_then(|n| n.alt.clone()).unwrap_or_default();
    let summary = of("Table").and_then(|n| n.summary.clone()).unwrap_or_default();
    let rows = table_rows(&info).into_iter();
    let rows = rows.map(|r| r.into_iter().map(str::to_string).collect());
    (alt, rows.collect(), summary)
}

#[test]
fn a_chart_with_a_legend_gives_a_column_for_each_series() {
    let chart = |rows: Value, second: bool| {
        let mut v = chart("c", "Total by Region and Year");
        let mut columns = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
            {"name": "Year", "role": "Series", "kind": "column", "data_type": "int64"},
            {"name": "Total", "role": "Y", "kind": "measure"}]);
        if second {
            let units = json!({"name": "Units", "role": "Tooltips", "kind": "measure"});
            columns.as_array_mut().unwrap().push(units);
        }
        v["data"] = json!({"status": "ok", "columns": columns, "rows": rows});
        told_of(v)
    };
    let rows = json!([["North", 2024, 10], ["North", 2025, 20], ["South", 2025, 40]]);
    let (_, got, _) = chart(rows, false);
    assert_eq!(
        got,
        [
            ["Region", "2024", "2025"],
            ["North", "10", "20"],
            ["South", "", "40"]
        ]
    );
    let rows = json!([["North", 2024, 10, 1], ["North", 2025, 20, 2]]);
    let (_, got, _) = chart(rows, true);
    assert_eq!(
        got[0],
        [
            "Region",
            "2024, Total",
            "2024, Units",
            "2025, Total",
            "2025, Units"
        ]
    );
    assert_eq!(got[1], ["North", "10", "1", "20", "2"]);
    // more series than a table has columns: a line for each, as before
    let many: Vec<Value> = (0..30).map(|y| json!(["North", 2000 + y, y])).collect();
    let (_, got, _) = chart(json!(many), false);
    assert_eq!((got[0].len(), got.len()), (3, 31));
    // lines past those given are counted as lines, not as rows of the result
    let long: Vec<Value> = (0..300)
        .map(|i| json!([format!("R{:03}", i / 2), 2024 + i % 2, i]))
        .collect();
    let (_, got, summary) = chart(json!(long), false);
    assert_eq!(got.len(), 101);
    assert!(summary.contains("Rows 1 to 100 of 150"), "{summary}");
}

#[test]
fn a_tree_key_influencers_and_a_gantt_chart_are_told() {
    let tree = json!({"name": "dt", "type": "decompositionTreeVisual", "x": 0, "y": 0, "width": 640, "height": 400, "title": "Tree",
        "fields": [{"role": "Analyze", "kind": "measure", "table": "Sales", "name": "Total"},
                   {"role": "ExplainBy", "kind": "column", "table": "Sales", "name": "Region"}],
        "data": {"status": "ok", "rows": [],
            "columns": [{"name": "Total", "role": "Analyze", "kind": "measure"},
                        {"name": "Region", "role": "ExplainBy", "kind": "column", "data_type": "string"}],
            "decomp": {"analyze": 0, "root": 300.0, "options": {}, "levels": [
                {"column": 1, "nodes": [["North", 200.0], ["South", 100.0]], "total": 5, "selected": 0}]}}});
    let (alt, rows, _) = told_of(tree);
    for want in ["Total: 300", "Region: North (200)", "Rows 1 to 2 of 5"] {
        assert!(alt.contains(want), "`{want}` not in {alt}");
    }
    assert_eq!(
        rows,
        [
            ["Field", "Category", "Total"],
            ["Region", "North", "200"],
            ["Region", "South", "100"]
        ]
    );

    let influencers = |analysis: &str| {
        json!({"name": "k", "type": "keyDriversVisual", "x": 0, "y": 0, "width": 900, "height": 500, "title": "Why",
            "data": {"status": "unsupported"},
            "fields": [{"role": "Target", "kind": "column", "table": "T", "name": "Score", "label": "Score"},
                       {"role": "ExplainBy", "kind": "column", "table": "T", "name": "Region", "label": "Region"}],
            "key_influencers": {"analysis": analysis, "target": 0, "explain_by": [1], "goal": "increase", "estimate":
                {"status": "ok", "influencers": [{"field": 1, "kind": "is", "value": "North", "effect": 20.1, "count": 300, "share": 0.25}],
                 "segments": [{"conditions": [{"field": 1, "op": "is_not", "value": "West"}], "mean": 99.0, "count": 150, "share": 0.125}]}}})
    };
    let (alt, rows, _) = told_of(influencers("key_influencers"));
    assert!(
        alt.contains("estimate") && alt.contains("higher when Region is North"),
        "{alt}"
    );
    assert_eq!(rows[1], ["Region is North", "20.1", "300 (25%)"]);
    let (alt, rows, _) = told_of(influencers("top_segments"));
    assert!(alt.contains("Region is not West (Score: 99)"), "{alt}");
    assert_eq!(rows[1], ["Segment 1", "Region is not West", "99", "150 (12.5%)"]);

    let gantt = json!({"name": "g", "type": "ganttChart", "x": 0, "y": 0, "width": 900, "height": 300, "title": "Plan",
        "fields": [{"role": "Task", "kind": "column", "table": "T", "name": "Task"},
                   {"role": "StartDate", "kind": "aggregation", "table": "T", "name": "Start", "function": "Min"},
                   {"role": "EndDate", "kind": "aggregation", "table": "T", "name": "End", "function": "Max"}],
        "data": {"status": "ok", "columns": [
                {"name": "Task", "role": "Task", "kind": "column", "data_type": "string"},
                {"name": "Start", "role": "StartDate", "kind": "aggregation", "function": "Min", "data_type": "dateTime"},
                {"name": "End", "role": "EndDate", "kind": "aggregation", "function": "Max", "data_type": "dateTime"}],
            "rows": [["Ship", "2025-04-07", "2025-04-30"], ["Design", "2025-01-06", "2025-01-31"], ["Review", "2025-05-01", null]]}});
    let (alt, rows, _) = told_of(gantt);
    assert!(alt.contains("3 tasks, from") && alt.contains("2025"), "{alt}");
    assert_eq!((rows.len(), rows[2][0].as_str()), (4, "Design"));
}

/// The lines, the trend, the forecast and the anomalies of a chart are in its description (G315).
#[test]
fn a_chart_says_its_lines_and_its_forecast() {
    let mut v = json!({"name": "l", "type": "lineChart", "x": 0, "y": 0, "width": 800, "height": 400, "title": "Sales",
        "fields": [{"role": "Category", "kind": "column", "table": "S", "name": "Day"},
                   {"role": "Y", "kind": "measure", "table": "S", "name": "Total"}],
        "format": {"reference_lines": [
            {"kind": "constant", "axis": "y", "value": 25}, {"kind": "average", "axis": "y", "column": 1},
            {"kind": "percentile", "axis": "y", "column": 1, "percentile": 90}, {"kind": "trend", "axis": "y"},
            {"kind": "forecast", "axis": "y"}]},
        "data": {"status": "ok",
            "columns": [{"name": "Day", "role": "Category", "kind": "column", "data_type": "dateTime"},
                        {"name": "Total", "role": "Y", "kind": "measure"}],
            "rows": [["2025-01-01", 10], ["2025-01-02", 20], ["2025-01-04", 40]],
            "forecast": {"column": 1, "series": [{"legend": null, "from": {"at": "2025-01-04", "value": 40},
                "steps": [{"at": "2025-01-05", "value": 50, "low": 45, "high": 55}]}]}}});
    let (alt, _, _) = told_of(v.clone());
    let average = "Average line of Total: 23.33";
    for want in [
        "Constant line: 25",
        average,
        "Percentile 90 of Total: 36",
        // against the days, the third point being two days after the second
        "Trend line of Total: from 10 to 40",
        "Forecast of Total: 50 at",
        "between 45 and 55",
    ] {
        assert!(alt.contains(want), "`{want}` not in {alt}");
    }
    // the value from every row of the result, where the data gives it
    v["data"]["lines"] = json!([{"column": 1, "average": 99}]);
    let (alt, _, _) = told_of(v.clone());
    assert!(alt.contains("Average line of Total: 99"), "{alt}");
    // a 100 % chart draws no such line: none is told
    v["type"] = json!("hundredPercentStackedAreaChart");
    let (alt, _, _) = told_of(v);
    assert!(!alt.contains("line of") && !alt.contains("Forecast"), "{alt}");
}

/// A button or a navigator that applies a bookmark goes to its page, a drillthrough button to its details; the page a reader is on
/// already is no link, nor a bookmark without a page (G532).
#[test]
fn bookmarks_and_details_are_links_to_their_pages() {
    let button = |name: &str, x: i32, b: Value| {
        json!({"name": name, "type": "actionButton", "x": x, "y": 400, "width": 100, "height": 40,
               "text": {"content": name}, "interaction": {"button": b}})
    };
    let nav = json!({"name": "n", "type": "bookmarkNavigator", "x": 20, "y": 20, "width": 600, "height": 40});
    let mut s = report(json!([
        {"name": "p1", "display_name": "First", "width": 1280, "height": 720, "visuals": [nav,
            button("there", 20, json!({"kind": "Bookmark", "bookmark": "b2", "enabled": true})),
            button("here", 200, json!({"kind": "Bookmark", "bookmark": "b1", "enabled": true})),
            button("details", 400, json!({"kind": "Drillthrough", "page": "p2", "enabled": true})),
            button("greyed", 600, json!({"kind": "Drillthrough", "page": "p2", "enabled": false}))]},
        {"name": "p2", "display_name": "Second", "width": 800, "height": 600, "visuals": []}
    ]));
    s["bookmarks"] = json!({"bookmarks": [
        {"name": "b1", "display_name": "Start", "page": "p1"},
        {"name": "b2", "display_name": "Story", "page": "p2"},
        {"name": "b3", "display_name": "Anywhere"}]});
    let info = pdf_read::inspect(&pdf(&s, &[0, 1]).bytes).unwrap();
    let links = &info.pages[0].links;
    let mut names: Vec<&str> = links.iter().map(|l| l.contents.as_str()).collect();
    names.sort_unstable();
    // (a button of this test draws no words: its link is named by the page)
    assert_eq!(names, ["Second", "Second", "Story"], "{links:?}");
    assert!(links.iter().all(|l| l.page == Some(1)), "{links:?}");
    assert!(info.ua_issues().is_empty(), "{:?}", info.ua_issues());
}

/// What is too large to be drawn as vectors is placed as an image, with the links of what it shows where they were (G532).
#[test]
fn a_part_placed_as_an_image_keeps_its_links() {
    let table = json!({"name": "tb", "type": "tableEx", "x": 20, "y": 100, "width": 400, "height": 200,
        "fields": [{"role": "Values", "name": "Site"}],
        "data": {"status": "ok", "columns": [{"name": "Site", "kind": "column", "data_type": "string"}],
            "rows": [["here"], ["there"]],
            "cell_styles": [{"r": 0, "c": 0, "url": "https://example.com/here"}]}});
    let s =
        report(json!([{"name": "p1", "display_name": "P", "width": 640, "height": 360, "visuals": [table]}]));
    let fonts = FontBook::bundled_only();
    let links = |cap: usize| {
        let _vector = canvas::VectorScope::with_cap(cap);
        let (_, body) = record_page(&s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &opts()).unwrap();
        let (body, _) = body.unwrap();
        fn placed(body: &canvas::LayerBody) -> bool {
            match body {
                canvas::LayerBody::Raster(..) => true,
                canvas::LayerBody::Vector(ops) => {
                    (ops.iter()).any(|op| matches!(op, canvas::Op::Layer { body, .. } if placed(body)))
                }
            }
        }
        (placed(&body), canvas::links_in(body))
    };
    let (image, kept) = links(4);
    let (vectors, drawn) = links(canvas::MAX_VECTOR_OPS);
    assert!(image && !vectors);
    assert_eq!(drawn.len(), 1);
    assert_eq!(kept, drawn);
}

/// A scatter chart of 12,000 points in two cells, one of which is far from the others.
pub(crate) fn heat_map() -> Value {
    json!({"name": "s", "type": "scatterChart", "x": 20, "y": 20, "width": 640, "height": 360, "title": "Points",
        "fields": [{"role": "Category", "kind": "column", "table": "T", "name": "K"}],
        "data": {"status": "ok", "total_rows": 12_000, "rows": [["P1", 80, 45]],
            "columns": [{"name": "K", "role": "Category", "kind": "column", "data_type": "string"},
                {"name": "Cost", "role": "X", "kind": "measure"}, {"name": "Gain", "role": "Y", "kind": "measure"}],
            "scatter": {"mode": "heat", "points": 12_000, "x": [0, 90], "y": [5, 50], "room": [600, 300], "radius": 10,
                "far": 1, "seal": "0123456789abcdef", "cells": [[2, 2, 7_000, 5, 9, 6, 12], [5, 4, 4_999, 14, 18, 14, 20]]}}})
}

/// What is told of a heat map is of every point, not of the few its rows hold.
#[test]
fn a_heat_map_is_told_by_all_its_points() {
    let mut s = sample();
    s["report"]["pages"][0]["visuals"] = json!([heat_map()]);
    let info = pdf_read::inspect(&pdf(&s, &[0]).bytes).unwrap();
    let fig = info.structure.iter().find(|n| n.role == "Figure").unwrap();
    let alt = fig.alt.as_deref().unwrap();
    for want in ["12,000 points", "Cost: 0 – 90", "Gain: 5 – 50"] {
        assert!(alt.contains(want), "`{want}` not in {alt:?}");
    }
    assert!(!alt.contains("highest"), "{alt:?}");
    assert!(table_rows(&info).is_empty());
}
