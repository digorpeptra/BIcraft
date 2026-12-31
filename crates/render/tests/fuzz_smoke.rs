//! Fuzz smoke test: mutated report images (PNG, JPEG, GIF, WebP, SVG), fonts and answers of the
//! face server must be drawn, read or left out, never a panic that leaves the crate, a hang, a
//! stack overflow or an unbounded allocation. Mirrors the `report_image` and `font_faces`
//! cargo-fuzz targets (docs/dev/checks.md, "The smoke tests").

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;

use std::sync::Arc;

use bicraft_render::fallback::FoundFace;
use bicraft_render::{face_server, image_rgba, image_size};

/// Shared logic with the `report_image` fuzz target.
fn image(data: &[u8]) {
    let _ = image_size(data);
    let _ = image_rgba(data, 32);
}

/// Shared logic with the `font_faces` fuzz target: the font as an answer of the face server and
/// as a face the server answers from.
fn font(data: &[u8]) {
    let _ = face_server::parse(&String::from_utf8_lossy(data));
    if let Some(answer) = face_server::decode(data) {
        let _ = face_server::encode(&answer);
    }
    // a font file of a folder the server looks in: indexed, read, cut to the glyphs asked
    let dir = tempdir::TempDir::new("render-fuzz-font");
    std::fs::write(dir.join("fuzz.ttf"), data).unwrap();
    let server = face_server::FaceServer::new(vec![dir.to_path_buf()], false);
    let _ = server.answer("fr/61-e9-5d0");
}

fn png() -> Vec<u8> {
    let mut p = tiny_skia::Pixmap::new(9, 5).unwrap();
    p.fill(tiny_skia::Color::from_rgba8(200, 10, 40, 128));
    p.encode_png().unwrap()
}

/// A 2 × 2 GIF, written from the public GIF89a layout.
const GIF: &[u8] = b"GIF89a\x02\x00\x02\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff!\xf9\x04\x01\x0a\x00\x00\x00,\x00\x00\x00\x00\x02\x00\x02\x00\x00\x02\x03\x44\x02\x05\x00;";

const SVGS: &[&str] = &[
    "<svg xmlns='http://www.w3.org/2000/svg' width='40' height='30' viewBox='0 0 40 30'><defs><linearGradient id='g'><stop offset='0' stop-color='red'/><stop offset='1' stop-color='#00f8'/></linearGradient><clipPath id='c'><circle cx='9' cy='9' r='8'/></clipPath><filter id='f'><feGaussianBlur stdDeviation='2'/><feOffset dx='1'/></filter></defs><g clip-path='url(#c)' transform='rotate(12) scale(1.5)'><rect width='20' height='9' rx='2' fill='url(#g)' filter='url(#f)'/></g></svg>",
    "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' viewBox='0 0 9 9'><style>.a{fill:none;stroke:#123}</style><symbol id='s'><path class='a' stroke-dasharray='2 1' d='M0 0C1 2 3 4 5 6S7 8 9 9Q1 1 2 2T3 3A4 5 6 0 1 7 8Z'/></symbol><use xlink:href='#s' x='1'/><mask id='m'><rect width='5' height='5' fill='white'/></mask><pattern id='p' width='2' height='2' patternUnits='userSpaceOnUse'><rect width='1' height='1'/></pattern><polygon mask='url(#m)' fill='url(#p)' points='0,0 9,0 9,9'/><image href='file:///x.png' width='3' height='3'/></svg>",
];

#[test]
fn report_image() {
    let mut seeds = vec![png(), GIF.to_vec()];
    seeds.extend(SVGS.iter().map(|s| s.as_bytes().to_vec()));
    for s in &seeds {
        assert!(image_size(s).is_some(), "a seed is not drawn");
    }
    let dict: &[&[u8]] = &[
        b"<g>",
        b"</g>",
        b"<use href='#s'/>",
        b"id='s'",
        b"url(#c)",
        b"url(#m)",
        b"1e30",
        b"-1",
        b"0",
        b"%",
        b"<svg",
        b"stroke-dasharray='0.001'",
        b"IDAT",
        b"IHDR",
        b"\xff\xd8\xff",
        b"RIFF\x20\0\0\0WEBPVP8L",
        b"&#0;",
    ];
    smoke::run("report_image", &seeds, dict, 3000, image);
}

#[test]
fn font_faces() {
    let font_file = include_bytes!("../fonts/NotoSansMono-Regular-subset.ttf").to_vec();
    let answer: bicraft_render::fallback::Answer = vec![(
        Arc::new(FoundFace {
            name: String::new(),
            data: Arc::new(font_file.clone()),
            index: 0,
        }),
        vec!['a', 'é'],
    )];
    let seeds = vec![
        font_file,
        face_server::encode(&answer),
        b"fr,ar/61-5d0-10ffff".to_vec(),
    ];
    let dict: &[&[u8]] = &[
        b"glyf",
        b"loca",
        b"head",
        b"cmap",
        b"CFF ",
        b"OTTO",
        b"ttcf",
        b"GSUB",
        b"OS/2",
        b"\xff\xff",
    ];
    smoke::run("font_faces", &seeds, dict, 1500, font);
}

/// Pictures of an organization chart's nodes, inside their `data:` URLs: mutated images of a type
/// their URL does not say, and mutated URLs, drawn on a page or left out.
#[test]
fn org_pictures() {
    let fonts = bicraft_render::FontBook::with(Vec::new(), false);
    let none: std::collections::HashMap<String, Arc<[u8]>> = Default::default();
    let page = |url: &str| {
        let rows = serde_json::json!([["a", null, "Name", url], ["b", "a", "Name", url]]);
        let col = |role: &str| serde_json::json!({"name": role, "role": role, "kind": "column", "data_type": "string"});
        let snap = serde_json::json!({"model": {"tables": []}, "report": {"pages": [{"name": "p", "width": 160, "height": 120, "visuals": [
            {"name": "o", "type": "bicraftOrgChart", "x": 0, "y": 0, "width": 160, "height": 120,
             "chart_pack": {"kind": "org", "options": {}},
             "data": {"status": "ok", "rows": rows, "columns": [col("id"), col("parent"), col("label"), col("image")]}}]}]}});
        let opts = bicraft_render::RenderOptions {
            raw: true,
            ..Default::default()
        };
        bicraft_render::render_page(&snap, 0, &none, &fonts, &opts)
            .unwrap()
            .rgba
    };
    let text = |b: &[u8]| -> String {
        const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        // six bits a character, the last ones filled up with zeros
        let bits: Vec<u8> = b
            .iter()
            .flat_map(|x| (0..8).rev().map(move |i| x >> i & 1))
            .collect();
        bits.chunks(6)
            .map(|c| A[c.iter().chain([&0; 5]).take(6).fold(0, |n, b| n << 1 | b) as usize] as char)
            .collect()
    };
    let url = |b: &[u8]| format!("data:image/png;base64,{}", text(b));
    assert_ne!(page(&url(&png())), page("no picture"), "a seed is not drawn");
    let seeds = vec![png(), GIF.to_vec()];
    smoke::run(
        "org_pictures",
        &seeds,
        &[b"IHDR", b"IDAT", b"RIFF", b"\xff\xd8\xff"],
        1200,
        |b| {
            page(&url(b));
        },
    );
    let urls = vec![url(&png()).into_bytes(), url(GIF).into_bytes()];
    smoke::run(
        "org_picture_urls",
        &urls,
        &[b"data:", b";base64,", b"image/svg+xml", b"=", b"%"],
        1200,
        |b| {
            page(&String::from_utf8_lossy(b));
        },
    );
}

/// Images that took far longer than their size, once each.
#[test]
fn long_images() {
    let svg = |inner: &str| {
        format!("<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'>{inner}</svg>").into_bytes()
    };
    let inputs = [
        (
            "a huge arc (found by report_image)",
            svg("<path stroke='#123' d='M0 0L9 9T31e30 3A4 5 6 0 1 7 8Z'/>"),
        ),
        (
            "rules and elements",
            svg(&format!(
                "<style>{}</style>{}",
                ".a{fill:red}".repeat(20_000),
                "<g class='a'/>".repeat(20_000)
            )),
        ),
    ];
    smoke::long("report_image", &inputs, image);
}
