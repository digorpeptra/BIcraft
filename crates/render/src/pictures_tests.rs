//! An image as a fill and as a ground: how it is laid, seams, stencils, hostile files, the pictures of a
//! page and of a PDF.

use super::*;
use crate::spec::Prim;
use std::collections::HashMap;

/// An image `w` by `h` of the pixels `at` gives.
pub(super) fn image(w: u32, h: u32, at: impl Fn(u32, u32) -> [u8; 4]) -> Pixmap {
    let mut p = Pixmap::new(w, h).unwrap();
    for (i, d) in p.pixels_mut().iter_mut().enumerate() {
        let [r, g, b, a] = at(i as u32 % w, i as u32 / w);
        *d = tiny_skia::ColorU8::from_rgba(r, g, b, a).premultiply();
    }
    p
}

fn png(p: &Pixmap) -> Vec<u8> {
    png_of(p).unwrap().0
}

fn with_kind(mut settings: Value) -> Value {
    settings["kind"] = json!("image");
    settings
}

/// The canvas of a box 120 by 90 filled as `settings` say with `img`.
fn drawn(img: &Pixmap, settings: Value, scale: f32) -> Pixmap {
    let path = tiny_skia::PathBuilder::from_rect(tiny_skia::Rect::from_xywh(0.0, 0.0, 120.0, 90.0).unwrap());
    let cv = Canvas::new(120.0, 90.0, scale).unwrap();
    drawn_in(cv, &path, img, settings)
}

/// `cv` with `path` filled as `settings` say with `img`.
fn drawn_in(mut cv: Canvas, path: &Path, img: &Pixmap, settings: Value) -> Pixmap {
    let id = format!(
        "{:?}",
        img.data()
            .iter()
            .fold(7u64, |a, b| a.wrapping_mul(31).wrapping_add(u64::from(*b)))
    );
    let known = json!({"id": id, "w": img.width(), "h": img.height(), "opaque": img.pixels().iter().all(|p| p.alpha() == 255)});
    let id_ = Identity::of(Some(
        &json!({"fills": with_kind(settings), "images": {"i": known}}),
    ))
    .unwrap();
    let pic = Pic::of(&id_, "fills", "i", "#204080", "").unwrap();
    let assets: HashMap<String, Vec<u8>> = HashMap::from([(id, png(img))]);
    draw(&mut cv, path, &pic, Rgb(255, 0, 0), 1.0, Some(&assets));
    cv.pm
}

fn gray(p: &Pixmap, x: u32, y: u32) -> i32 {
    i32::from(p.pixel(x, y).unwrap().green())
}

/// On the softened edge of a round shape a faint image is as faint as inside.
#[test]
fn a_faint_image_leaves_no_speck_on_an_edge() {
    let black = image(8, 8, |_, _| [0, 0, 0, 255]);
    let path = tiny_skia::PathBuilder::from_circle(60.0, 45.0, 40.0).unwrap();
    for scale in [1.0, 2.0] {
        let mut cv = Canvas::new(120.0, 90.0, scale).unwrap();
        cv.rect(0.0, 0.0, 120.0, 90.0, Rgb::WHITE, 1.0);
        cv.fill_path(&path, Rgb::WHITE, 1.0);
        let p = drawn_in(cv, &path, &black, json!({"imageOpacity": 10}));
        let ground = p.pixel(p.width() / 2, p.height() / 2).unwrap().green();
        let darkest = p.pixels().iter().map(|p| p.green()).min().unwrap();
        assert!(
            darkest.abs_diff(ground) <= 2,
            "{scale}: {darkest}, {ground} inside"
        );
    }
}

/// A smooth ramp across and down: mirrored, no pixel is far from its neighbour; side by side, it jumps.
#[test]
fn mirrored_edges_meet_without_a_seam() {
    let ramp = image(40, 40, |x, y| {
        let v = (x * 3 + y * 3) as u8;
        [v, v, v, 255]
    });
    let steepest = |p: &Pixmap| {
        let (w, h) = (p.width(), p.height());
        (1..h - 1)
            .flat_map(|y| (1..w - 1).map(move |x| (x, y)))
            .map(|(x, y)| {
                (gray(p, x, y) - gray(p, x - 1, y))
                    .abs()
                    .max((gray(p, x, y) - gray(p, x, y - 1)).abs())
            })
            .max()
            .unwrap()
    };
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let m = drawn(&ramp, json!({"imageRepeat": "mirror"}), scale);
        assert!(steepest(&m) <= 5, "{scale}: {}", steepest(&m));
        // (the last row and column may be cut by the box)
        let inside = (0..m.height() - 1).flat_map(|y| (0..m.width() - 1).map(move |x| (x, y)));
        let whole = inside
            .filter_map(|(x, y)| m.pixel(x, y))
            .all(|p| p.alpha() == 255);
        assert!(whole, "{scale}: a hole");
        let s = drawn(&ramp, json!({"imageRepeat": "side"}), scale);
        assert!(steepest(&s) > 60, "{scale}: {}", steepest(&s));
    }
}

/// One flat colour stays one colour in every way of repeating it without a gap, turned or not: no line
/// between two tiles.
#[test]
fn a_flat_image_shows_no_line() {
    let flat = image(37, 23, |_, _| [90, 140, 60, 255]);
    for repeat in ["side", "bricks", "mirror", "cover"] {
        for turn in [0, 30] {
            for scale in [1.0, 1.25, 2.0] {
                let p = drawn(&flat, json!({"imageRepeat": repeat, "imageTurn": turn}), scale);
                let (w, h) = (p.width() - 1, p.height() - 1);
                for (x, y) in (1..h).flat_map(|y| (1..w).map(move |x| (x, y))) {
                    let c = p.pixel(x, y).unwrap();
                    let near = [(c.red(), 90), (c.green(), 140), (c.blue(), 60), (c.alpha(), 255)];
                    assert!(
                        near.iter().all(|(a, b): &(u8, u8)| a.abs_diff(*b) <= 2),
                        "{repeat} {turn} {scale} at {x},{y}: {c:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_row_is_moved_by_half_and_a_gap_is_left() {
    // white with a black left column, 20 px wide
    let img = image(20, 10, |x, _| {
        if x < 4 {
            [0, 0, 0, 255]
        } else {
            [255, 255, 255, 255]
        }
    });
    let dark = |p: &Pixmap, y: u32| (0..p.width()).filter(|x| gray(p, *x, y) < 60).min().unwrap();
    let side = drawn(&img, json!({}), 1.0);
    assert_eq!(dark(&side, 5), dark(&side, 15));
    let bricks = drawn(&img, json!({"imageRepeat": "bricks"}), 1.0);
    assert_eq!((dark(&bricks, 5) as i32 - dark(&bricks, 15) as i32).abs(), 10);
    let gap = drawn(&img, json!({"imageGap": 6}), 1.0);
    let clear = gap.pixels().iter().filter(|p| p.alpha() == 0).count() as f64 / gap.pixels().len() as f64;
    let share = 1.0 - 20.0 * 10.0 / (26.0 * 16.0);
    assert!((clear - share).abs() < 0.08, "{clear} {share}");
}

#[test]
fn once_whole_is_seen_whole_and_once_filling_leaves_no_room() {
    let img = image(60, 20, |_, _| [10, 20, 30, 255]);
    let whole = drawn(&img, json!({"imageRepeat": "whole"}), 1.0);
    let inked = |p: &Pixmap| p.pixels().iter().filter(|p| p.alpha() > 200).count() as f64;
    // 120 by 40 in 120 by 90
    assert!((inked(&whole) / 4800.0 - 1.0).abs() < 0.05, "{}", inked(&whole));
    let cover = drawn(&img, json!({"imageRepeat": "cover"}), 1.0);
    assert_eq!(inked(&cover), 120.0 * 90.0);
}

/// A stencil has one colour: of an image without transparency its dark parts, of another what is there.
#[test]
fn a_stencil_is_in_the_mark_s_colour() {
    let half = |a: u8| {
        image(
            16,
            16,
            move |x, _| if x < 8 { [0, 0, 0, 255] } else { [255, 255, 255, a] },
        )
    };
    let set = json!({"imageInk": "mark"});
    let p = drawn(&half(255), set.clone(), 1.0);
    let q = drawn(&half(0), set, 1.0);
    for p in [&p, &q] {
        let (a, b) = (p.pixel(3, 80).unwrap(), p.pixel(12, 80).unwrap());
        assert_eq!((a.red(), a.green(), a.blue(), a.alpha()), (0x20, 0x40, 0x80, 255));
        assert_eq!(b.alpha(), 0);
    }
}

/// Without its image a shape keeps its colour.
#[test]
fn an_image_that_is_not_there_leaves_the_colour() {
    let id = Identity::of(Some(
        &json!({"fills": {"kind": "image"}, "images": {"i": {"id": "gone", "w": 9, "h": 9}}}),
    ))
    .unwrap();
    let pic = Pic::of(&id, "fills", "i", "", "").unwrap();
    let mut cv = Canvas::new(10.0, 10.0, 1.0).unwrap();
    let path = tiny_skia::PathBuilder::from_rect(tiny_skia::Rect::from_xywh(0.0, 0.0, 10.0, 10.0).unwrap());
    draw(&mut cv, &path, &pic, Rgb(1, 2, 3), 1.0, None);
    assert_eq!(cv.pm.pixel(5, 5).unwrap().blue(), 3);
}

fn chunk(kind: &[u8], data: &[u8]) -> Vec<u8> {
    let mut c = (data.len() as u32).to_be_bytes().to_vec();
    let body: Vec<u8> = kind.iter().chain(data).copied().collect();
    c.extend(&body);
    c.extend(flate2::Crc::new().sum().to_be_bytes());
    c
}

/// Thirty broken, enormous or hostile files: refused in words, at once.
#[test]
fn hostile_images_are_refused_in_words() {
    let good = png(&image(40, 30, |x, y| [(x * 6) as u8, (y * 8) as u8, 90, 255]));
    let ihdr = |w: u32, h: u32| {
        let mut d = [w.to_be_bytes(), h.to_be_bytes()].concat();
        d.extend([8, 6, 0, 0, 0]);
        [
            b"\x89PNG\r\n\x1a\n".to_vec(),
            chunk(b"IHDR", &d),
            chunk(b"IDAT", &[1; 20]),
            chunk(b"IEND", &[]),
        ]
        .concat()
    };
    let svg = |body: &str| {
        format!("<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'>{body}</svg>").into_bytes()
    };
    let deep = format!("{}{}", "<g>".repeat(5_000), "</g>".repeat(5_000));
    let mut files: Vec<Vec<u8>> = vec![
        Vec::new(),
        vec![0],
        b"not an image".to_vec(),
        b"<html><script>alert(1)</script></html>".to_vec(),
        b"%PDF-1.7".to_vec(),
        b"\x89PNG\r\n\x1a\n".to_vec(),
        ihdr(0, 0),
        ihdr(60_000, 60_000),
        ihdr(u32::MAX, u32::MAX),
        ihdr(16_385, 2),
        ihdr(5_000, 5_000),
        ihdr(100, 100),
        vec![0xff, 0xd8, 0xff],
        [&[0xff, 0xd8, 0xff, 0xc0, 0, 17, 8, 0xff, 0xff, 0xff, 0xff, 3][..], &[0; 60]].concat(),
        [&[0xff, 0xd8, 0xff, 0xe0][..], &[0xff; 4_000]].concat(),
        b"RIFF\x00\x00\x00\x00WEBPVP8 ".to_vec(),
        [&b"RIFF\xff\xff\xff\xffWEBPVP8L\x10\x00\x00\x00\x2f\xff\xff\xff\xff"[..], &[0; 30]].concat(),
        b"GIF89a\xff\xff\xff\xff\x00\x00\x00".to_vec(),
        svg(&deep),
        svg("<defs><g id='a'><use href='#a'/></g></defs><use href='#a'/>"),
        svg("<path d='M0 0 A 1e30 1e30 0 0 1 1e30 1e30'/>"),
        b"<svg xmlns='http://www.w3.org/2000/svg'><g></svg>".to_vec(),
        b"<svg xmlns='http://www.w3.org/2000/svg' width='0' height='0'/>".to_vec(),
        b"<!DOCTYPE svg [<!ENTITY a 'aaaaaaaaaa'><!ENTITY b '&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;'><!ENTITY c '&b;&b;&b;&b;&b;&b;&b;&b;&b;&b;'><!ENTITY d '&c;&c;&c;&c;&c;&c;&c;&c;&c;&c;'><!ENTITY e '&d;&d;&d;&d;&d;&d;&d;&d;&d;&d;'><!ENTITY f '&e;&e;&e;&e;&e;&e;&e;&e;&e;&e;'><!ENTITY g '&f;&f;&f;&f;&f;&f;&f;&f;&f;&f;'>]><svg>&g;&g;&g;</svg>".to_vec(),
        png(&image(400, 4, |_, _| [1, 2, 3, 255])),
        vec![b'<'; 200_000],
    ];
    for cut in [20, 40, good.len() / 2, good.len() - 14] {
        files.push(good[..cut].to_vec());
    }
    assert_eq!(files.len(), 30);
    let start = std::time::Instant::now();
    for (i, f) in files.iter().enumerate() {
        match tile(f, 90_000) {
            Err(e) => assert!(e.contains("image") || e.contains("SVG"), "{i}: {e}"),
            Ok(t) => panic!("{i} gives {} by {}", t.width, t.height),
        }
    }
    assert!(start.elapsed().as_secs() < 20);
}

/// An SVG draws nothing it would have to fetch, and no script.
#[test]
fn an_svg_is_drawn_once_without_what_it_points_to() {
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' width='20' height='10'><script>1</script><image xlink:href='file:///etc/hostname' width='20' height='10'/><rect width='10' height='10' fill='#ff0000'/></svg>";
    let t = tile(svg, 90_000).unwrap();
    assert!((t.width, t.height) == (MAX_TILE_SIDE, MAX_TILE_SIDE / 2) && !t.opaque);
    let imgs::Image::Raster(p) = imgs::decode(&t.png).unwrap() else {
        panic!()
    };
    assert_eq!(
        (p.pixel(10, 10).unwrap().red(), p.pixel(500, 10).unwrap().alpha()),
        (255, 0)
    );
}

/// A photograph's worth of noise is brought under the weight, and says its header's truth.
#[test]
fn a_heavy_image_is_brought_down() {
    let noise = image(1200, 800, |x, y| {
        let n = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503).wrapping_mul(x + 7)).to_be_bytes();
        [n[0], n[1], n[2], 255]
    });
    let t = tile(&png(&noise), 90_000).unwrap();
    assert!(
        t.png.len() <= 90_000 && t.opaque && png_opaque(&t.png),
        "{}",
        t.png.len()
    );
    assert!(t.width > t.height && t.from == (1200, 800));
}

/// 500 bars filled with an image are drawn from one cell.
#[test]
fn the_marks_of_a_visual_share_one_cell() {
    let img = image(48, 48, |x, y| [(x * 5) as u8, (y * 5) as u8, 128, 255]);
    let id = "five hundred".to_string();
    let known = json!({"id": id, "w": 48, "h": 48, "opaque": true});
    let ident = Identity::of(Some(&json!({"fills": {"kind": "image"}, "images": {"i": known}}))).unwrap();
    let pic = Pic::of(&ident, "fills", "i", "", "#FFFFFF").unwrap();
    let assets: HashMap<String, Vec<u8>> = HashMap::from([(id.clone(), png(&img))]);
    let mut cv = Canvas::new(1200.0, 600.0, 1.0).unwrap();
    for i in 0..500u32 {
        let r = tiny_skia::Rect::from_xywh(i as f32 * 2.4, 0.0, 2.0, 10.0 + i as f32).unwrap();
        draw(
            &mut cv,
            &tiny_skia::PathBuilder::from_rect(r),
            &pic,
            Rgb(0, 0, 0),
            1.0,
            Some(&assets),
        );
    }
    let l = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    assert_eq!(l.iter().filter(|x| x.0.starts_with(&id)).count(), 1);
}

#[test]
fn a_page_is_covered_by_one_picture() {
    let img = png(&image(32, 32, |x, _| {
        if x < 16 {
            [200, 0, 0, 255]
        } else {
            [0, 0, 200, 255]
        }
    }));
    let out = mosaic(&img, &json!({"repeat": "bricks", "opacity": 50}), 640.0, 360.0).unwrap();
    let imgs::Image::Raster(p) = imgs::decode(&out).unwrap() else {
        panic!()
    };
    assert_eq!((p.width(), p.height()), (640, 360));
    assert!(p.pixels().iter().all(|p| p.alpha().abs_diff(128) <= 1));
    let red = p.pixels().iter().filter(|p| p.red() > p.blue()).count() as f64 / p.pixels().len() as f64;
    assert!((red - 0.5).abs() < 0.02, "{red}");
}

/// The identity of a layout with an image as ground: every text it writes stands on a plate.
#[test]
fn every_text_over_an_image_stands_on_a_plate() {
    let theme = json!({"identity": {"ground": {"image": "i"}, "title": {"show": true},
        "images": {"i": {"w": 40, "h": 40}}}});
    let look = crate::look::Look::of(None, Some(&theme));
    let mut prims = vec![
        crate::chart_pack::text(40.0, 20.0, "North".into(), 11.0, &look.text, "middle"),
        crate::chart_pack::text(40.0, 40.0, "set by the author".into(), 11.0, "#C00000", "middle"),
        crate::chart_pack::rect(0.0, 60.0, 80.0, 40.0, "#117568", 1.0),
        crate::chart_pack::text(40.0, 80.0, "42".into(), 11.0, &look.label, "middle"),
    ];
    crate::readable::settle(&mut prims, &look, 400.0, 200.0);
    let plate = |p: &Prim| matches!(p, Prim::Text { font, .. } if !font.plate.is_empty());
    assert!(
        plate(&prims[0]) && plate(&prims[1]) && !plate(&prims[3]),
        "{prims:?}"
    );
    let f = crate::identity::frame_of(&look, "Sales", 300.0, 200.0, false).unwrap();
    assert!(
        f.prims.iter().any(|p| matches!(p, Prim::Text { .. }))
            && f.prims
                .iter()
                .all(|p| !matches!(p, Prim::Text { .. }) || plate(p))
    );
}
