//! The organization chart's tree and pictures (docs/formats/chart-pack.md "Organization chart"):
//! small subtrees spread between large ones, a tree larger than its visual moved over all of its
//! nodes, the pictures of `data:` URLs drawn round and only those.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::{Value, json};

use super::*;
use crate::{FontBook, RenderOptions, render_page, render_pdf};

fn base64(data: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = c
            .iter()
            .chain([&0, &0])
            .take(3)
            .fold(0u32, |n, b| n << 8 | u32::from(*b));
        for i in 0..4 {
            out.push(if i <= c.len() {
                A[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

/// A picture `w` × `h` of one colour, red in its corners, as a `data:` URL.
fn picture(w: u32, h: u32, (r, g, b): (u8, u8, u8)) -> String {
    let mut pm = tiny_skia::Pixmap::new(w, h).unwrap();
    pm.fill(tiny_skia::Color::from_rgba8(r, g, b, 255));
    format!("data:image/png;base64,{}", base64(&pm.encode_png().unwrap()))
}

/// Each node's box: its left, top, width and height, by id.
fn boxes(out: &Out) -> BTreeMap<String, (f64, f64, f64, f64)> {
    out.hits
        .iter()
        .filter(|h| h.get("toggle").is_none() && h.get("reset").is_none())
        .map(|h| {
            let p = out.prims[h["prim"].as_u64().unwrap() as usize].json();
            let n = |k: &str| p[k].as_f64().unwrap();
            (
                h["id"].as_str().unwrap().to_string(),
                (n("x"), n("y"), n("w"), n("h")),
            )
        })
        .collect()
}

/// Rows of a tree of `n` nodes, each under a random one before it.
fn random_rows(seed: u64, n: usize) -> Vec<Value> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut below = |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % n as u64) as usize
    };
    (0..n)
        .map(|i| {
            let parent = if i == 0 || below(20) == 0 {
                Value::Null
            } else {
                json!(format!("n{}", below(i)))
            };
            json!([format!("n{i}"), parent, "x"])
        })
        .collect()
}

#[test]
fn small_subtrees_are_spread_evenly_between_large_ones() {
    let mut rows = vec![json!(["r", null, "R"])];
    for big in ["a", "b"] {
        if big == "b" {
            for small in ["s1", "s2", "s3"] {
                rows.push(json!([small, "r", "S"]));
            }
        }
        rows.push(json!([big, "r", "B"]));
        for i in 0..7 {
            rows.push(json!([format!("{big}{i}"), big, "x"]));
        }
    }
    let b = boxes(&layout("org", &json!({"rows": rows}), 1400.0, 300.0));
    let line: Vec<f64> = ["a", "s1", "s2", "s3", "b"].iter().map(|k| b[*k].0).collect();
    let gaps: Vec<f64> = line.windows(2).map(|w| w[1] - w[0]).collect();
    for g in &gaps {
        assert!((g - gaps[0]).abs() < 0.02, "{gaps:?}");
    }
    // the large ones' own children set the room
    assert!(gaps[0] > b["a1"].0 - b["a0"].0 + 1.0, "{gaps:?}");
}

/// Whatever the tree, the boxes of a level never overlap, stay in their order and take no more
/// room than the leaves in equal slots.
#[test]
fn spread_subtrees_never_overlap() {
    // two subtrees wide at their third level only; between them one of five children and a leaf:
    // equal gaps would lay the five over the first one's child
    let mut uneven = vec![json!(["r", null, "x"])];
    for (id, kids) in [("a", 1), ("m", 5), ("s", 0), ("b", 1)] {
        uneven.push(json!([id, "r", "x"]));
        uneven.extend((0..kids).map(|i| json!([format!("{id}{i}"), id, "x"])));
        if kids == 1 {
            uneven.extend((0..8).map(|i| json!([format!("{id}0{i}"), format!("{id}0"), "x"])));
        }
    }
    let random = (1..60).map(|seed| random_rows(seed, 10 + seed as usize));
    for (seed, rows) in std::iter::once(uneven).chain(random).enumerate() {
        for ltr in [false, true] {
            let input = json!({"rows": rows, "options": {"leftToRight": ltr, "whole": true}});
            // narrow enough that no box is at its largest, which would hide a gap too small
            let b = boxes(&layout("org", &input, 900.0, 600.0));
            assert_eq!(b.len(), rows.len());
            let mut levels: BTreeMap<i64, Vec<(f64, f64)>> = BTreeMap::new();
            for (x, y, w, h) in b.values() {
                let (level, at, len) = if ltr { (x, y, h) } else { (y, x, w) };
                levels
                    .entry((level * 100.0).round() as i64)
                    .or_default()
                    .push((*at, *len));
            }
            for l in levels.values_mut() {
                l.sort_by(|a, b| a.0.total_cmp(&b.0));
                for w in l.windows(2) {
                    assert!(w[0].0 + w[0].1 <= w[1].0 + 0.01, "seed {seed}: {w:?}");
                }
            }
        }
    }
}

fn scroll_of(out: &Out, across: bool) -> &table::Scroll {
    out.scroll.iter().find(|s| s.across == across).unwrap()
}

/// A tree larger than its visual opens on its root, never shrinks its boxes past reading, draws
/// nothing outside, and every node is whole somewhere along its bars; the button comes once it is
/// moved and is not in a file.
#[test]
fn a_tree_larger_than_its_visual_is_moved_over_all_of_its_nodes() {
    let rows = random_rows(7, 90);
    let (w, h) = (320.0, 180.0);
    for options in [
        json!({}),
        json!({"leftToRight": true}),
        json!({"compact": false, "stylePreset": "minimal"}),
        json!({"styleDirection": "rtl"}),
    ] {
        let at = |down: Value, across: Value, still: bool| {
            let mut o = options.clone();
            o["still"] = json!(still);
            layout(
                "org",
                &json!({"rows": rows, "options": o, "first": down, "firstAcross": across}),
                w,
                h,
            )
        };
        let start = at(Value::Null, Value::Null, false);
        let root = boxes(&start)["n0"];
        assert!(root.2 >= 60.0 && root.3 >= 28.0, "{options}: {root:?}");
        assert!(!start.hits.iter().any(|h| h.get("reset").is_some()));
        let (down, across) = (scroll_of(&start, false), scroll_of(&start, true));
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let stops = |s: &table::Scroll| -> Vec<usize> {
            (0..=s.count - s.shown)
                .step_by(3)
                .chain([s.count - s.shown])
                .collect()
        };
        for y in stops(down) {
            for x in stops(across) {
                let out = at(json!(y), json!(x), false);
                for p in out.prims.iter().map(Prim::json).filter(|p| p["role"] != "card") {
                    let n = |k: &str| p[k].as_f64().unwrap_or(0.0);
                    let (l, t, r, b) = match p["t"].as_str().unwrap() {
                        "rect" => (n("x"), n("y"), n("x") + n("w"), n("y") + n("h")),
                        "line" => (
                            n("x1").min(n("x2")),
                            n("y1").min(n("y2")),
                            n("x1").max(n("x2")),
                            n("y1").max(n("y2")),
                        ),
                        "circle" => (
                            n("cx") - n("r"),
                            n("cy") - n("r"),
                            n("cx") + n("r"),
                            n("cy") + n("r"),
                        ),
                        _ => (n("x"), n("y"), n("x"), n("y")),
                    };
                    assert!(
                        l > -0.1 && t > -0.1 && r < w + 0.1 && b < h + 0.1,
                        "{options}: {p}"
                    );
                }
                for (id, b) in boxes(&out) {
                    if (b.2 - root.2).abs() < 0.02 && (b.3 - root.3).abs() < 0.02 {
                        seen.insert(id);
                    }
                }
                let moved = (y, x) != (down.start, across.start);
                assert_eq!(out.hits.iter().any(|h| h.get("reset").is_some()), moved);
            }
        }
        assert_eq!(seen.len(), rows.len(), "{options}: some nodes are never whole");
        assert!(
            !at(json!(0), json!(0), true)
                .hits
                .iter()
                .any(|h| h.get("reset").is_some())
        );
        // a front end that cannot move it: every node, no bar
        let mut whole = options.clone();
        whole["whole"] = json!(true);
        let out = layout("org", &json!({"rows": rows, "options": whole}), 700.0, 400.0);
        assert!(out.scroll.is_empty());
        assert_eq!(boxes(&out).len(), rows.len());
    }
}

#[test]
fn only_pictures_inside_their_url_are_drawn() {
    let yes = [
        "data:image/png;base64,iVBORw0KGgo=",
        "data:image/jpeg;base64,/9j/4A==",
        "data:image/gif;base64,R0lG",
        "data:image/webp;base64,UklG",
    ];
    let no = [
        "",
        "https://example.com/p.png",
        "file:///etc/passwd",
        "data:image/svg+xml;base64,PHN2Zz4=",
        "data:image/png,abc",
        "data:image/PNG;base64,iVBORw0KGgo=",
        "data:image/png;base64,",
        "data:image/png;base64,=",
        "data:image/png;base64,iVBO Rw0K",
        "data:image/png;base64,iVBORw0KGgo=\n",
        "data:image/png;base64,iVBO===",
        "data:text/html;base64,iVBO",
    ];
    for u in yes {
        assert!(org::is_picture(Some(&json!(u))), "{u}");
    }
    for u in no {
        assert!(!org::is_picture(Some(&json!(u))), "{u}");
    }
    let long = format!("data:image/png;base64,{}", "A".repeat(org::MAX_IMAGE_URL));
    assert!(!org::is_picture(Some(&json!(long))) && !org::is_picture(Some(&json!(7))));
}

/// A page of one organization chart whose nodes hold `images`.
fn page(images: &[String]) -> Value {
    let rows: Vec<Value> = images
        .iter()
        .enumerate()
        .map(|(i, u)| json!([format!("n{i}"), Value::Null, "Wide name", u]))
        .collect();
    json!({"model": {"tables": []}, "report": {"pages": [{"name": "p", "width": 700, "height": 120, "visuals": [
        {"name": "o", "type": "bicraftOrgChart", "x": 0, "y": 0, "width": 700, "height": 120,
         "chart_pack": {"kind": "org", "options": {}},
         "data": {"status": "ok", "columns": [
             {"name": "Id", "role": "id", "kind": "column", "data_type": "string"},
             {"name": "Parent", "role": "parent", "kind": "column", "data_type": "string"},
             {"name": "Label", "role": "label", "kind": "column", "data_type": "string"},
             {"name": "Photo", "role": "image", "kind": "column", "data_type": "string"}],
          "rows": rows}}]}]}})
}

/// The colours of the page `snap` at each avatar's centre, its edge at the left, and just past
/// the circle along its diagonal.
fn avatars(snap: &Value) -> Vec<[[u8; 3]; 3]> {
    let none: HashMap<String, std::sync::Arc<[u8]>> = HashMap::new();
    let opts = RenderOptions {
        raw: true,
        hits: true,
        ..RenderOptions::default()
    };
    let img = render_page(snap, 0, &none, &FontBook::with(Vec::new(), false), &opts).unwrap();
    let px = img.rgba;
    let at = |x: f32, y: f32| -> [u8; 3] {
        let i = (y as usize * img.width as usize + x as usize) * 4;
        [px[i], px[i + 1], px[i + 2]]
    };
    let mut nodes: Vec<(f32, f32, f32, f32)> = img
        .hits
        .iter()
        .filter(|h| matches!(h.action, crate::hits::HitAction::Send { .. }))
        .map(|h| h.shape.bounds())
        .collect();
    nodes.sort_by(|a, b| a.0.total_cmp(&b.0));
    nodes
        .iter()
        .map(|(x, y, _, h)| {
            // Modern's box: the strip, 6 px, the circle
            let r = f32::min(16.0, (h - 8.0) / 2.0);
            let (cx, cy) = (x + 10.0 + r, y + h / 2.0);
            let d = r * 0.8;
            [at(cx, cy), at(cx - r + 2.0, cy), at(cx - d, cy - d)]
        })
        .collect()
}

#[test]
fn a_picture_is_drawn_round_over_its_avatar_and_a_broken_one_is_not() {
    let blue = (10, 20, 230);
    let broken = picture(40, 40, blue).replace("SUhEUg", "SUhEVg");
    let none = String::new();
    let seen = avatars(&page(&[
        picture(40, 40, blue),
        // larger than its avatar, and wider than high: its middle, not squeezed
        picture(900, 300, blue),
        broken,
        "https://example.com/p.png".into(),
        none,
    ]));
    assert_eq!(seen.len(), 5);
    for s in &seen[..2] {
        assert_eq!((s[0], s[1]), ([10, 20, 230], [10, 20, 230]));
        assert_ne!(s[2], [10, 20, 230], "clipped round");
    }
    for s in &seen[2..] {
        assert!(s.iter().all(|c| *c != [10, 20, 230]), "{s:?}");
    }
    // the avatar's own tint stays behind a broken picture
    assert_eq!(seen[2][1], seen[3][1]);
}

/// The PDF holds the picture too.
#[test]
fn a_pdf_holds_the_pictures() {
    let none: HashMap<String, std::sync::Arc<[u8]>> = HashMap::new();
    let fonts = FontBook::with(Vec::new(), false);
    let images = |url: String| {
        let doc = render_pdf(&page(&[url]), &[0], &none, &fonts, &RenderOptions::default(), "t").unwrap();
        String::from_utf8_lossy(&doc.bytes)
            .matches("/Subtype /Image")
            .count()
    };
    let without = images("https://example.com/p.png".into());
    assert!(images(picture(40, 40, (1, 2, 200))) > without, "{without}");
}

/// The pictures of a chart are decoded within one budget of pixels: the nodes past it keep their
/// placeholder. Hundreds of the largest pictures would otherwise take minutes.
#[test]
fn pictures_past_the_pixel_budget_keep_their_placeholder() {
    // distinct pictures of 16 million pixels, a few kB each
    let list: Vec<String> = (0..6).map(|i| picture(4000, 4000, (0, 200, i))).collect();
    let seen = avatars(&page(&list));
    let drawn = seen.iter().filter(|s| s[0][1] == 200 && s[0][0] == 0).count();
    assert_eq!(drawn, 4);
}

/// G534: past the number of nodes drawn, the tree keeps its top: a manager written after everyone else is
/// drawn over them, nobody is a root for want of a manager who is left out, and the count says the rest.
#[test]
fn a_tree_of_too_many_nodes_keeps_its_top() {
    let (teams, people) = (30usize, 1_500usize);
    let mut rows: Vec<Value> = (0..people)
        .map(|i| json!([format!("p{i}"), format!("t{}", i % teams)]))
        .collect();
    rows.extend((0..teams).map(|t| json!([format!("t{t}"), "boss"])));
    rows.push(json!(["boss", null]));
    // room for every box of the thousand
    let out = layout("org", &json!({"rows": rows}), 120_000.0, 6_000.0);
    let b = boxes(&out);
    assert_eq!(b.len(), org::MAX_NODES);
    let top = |id: &str| {
        b.get(id)
            .map(|b| b.1)
            .unwrap_or_else(|| panic!("{id} is not drawn"))
    };
    for t in 0..teams {
        assert!(top(&format!("t{t}")) > top("boss"));
    }
    for id in b.keys().filter(|id| id.starts_with('p')) {
        assert!(top(id) > top("t0"), "{id}");
    }
    let note = out.cuts.note().unwrap_or_default();
    assert!(
        note.to_string()
            .contains(&(people + teams + 1 - org::MAX_NODES).to_string()),
        "{note}"
    );
}

/// What an org chart writes in a box goes with it when another selection dims the box: its texts, its bar and its
/// avatar (G114); its button stays.
#[test]
fn a_box_is_dimmed_with_its_texts() {
    let rows = json!([["a", null, "Ada", 5], ["b", "a", "Bo", 3], ["c", "a", "Cy", 2]]);
    let out = super::layout(
        "org",
        &json!({"rows": rows, "highlights": [5, 3, null]}),
        500.0,
        300.0,
    );
    for (name, row) in [("Ada", 0), ("Bo", 1), ("Cy", 2)] {
        let at = out
            .prims
            .iter()
            .position(|p| p.json()["text"] == name)
            .unwrap_or_else(|| panic!("no {name}"));
        let hit = out.hits.iter().find(|h| h["row"] == row && h["toggle"].is_null());
        let hit = hit.unwrap_or_else(|| panic!("no box of {name}"));
        assert!(
            hit["more"].as_array().is_some_and(|l| l.contains(&json!(at))),
            "{name}, primitive {at}: {hit}"
        );
    }
}
