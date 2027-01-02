//! `GET /api/first`: the page a phone opens on, drawn by the server while the browser app is still on its way
//! (docs/dev/browser-app.md, "The first page on a phone"). It is drawn from the snapshot of the reader who asks, the one
//! their app is given next, laid out as the app lays it out ([`bicraft_render::phone_page`]) at the size of
//! their screen: the app takes its place without anything moving.
//!
//! Role: draw report page (server)
//!
//! The answer is a run of blocks, each its length on four bytes (the first byte the highest) then its bytes:
//! what the page needs in JSON, the picture of what is in sight, the picture of what is under it (empty when
//! nothing is), the snapshot, as `api/state` gives it, then its images: their ids and lengths in JSON, and their
//! bytes, one after the other. The page shows each as it comes. Nothing of it is
//! kept, here or in a cache on the way: it holds what this reader may see.

use std::collections::HashMap;
use std::sync::Arc;

use bicraft_render::face_server::{self, FaceServer};
use bicraft_render::fallback::Fallback;
use bicraft_render::{FontBook, RenderOptions, phone_page, words};
use serde_json::{Value, json};

/// The height of the band that says that roles are applied, on one line (`crates/ui/src/view_as.rs`).
const BAND: f64 = 34.5;
/// The route.
pub const ROUTE: &str = "/api/first";
/// A window this wide or wider (CSS pixels) is no phone held upright (`bicraft-ui`, `phone::NARROW`).
const NARROW: f64 = 600.0;
/// A screen for fingers lower than this is a phone on its side (`bicraft-ui`, `phone::LOW`), and the widest one.
const LOW: f64 = 480.0;
const WIDEST: f64 = 1200.0;
/// The sharpest a page is drawn (device pixels per CSS pixel): past it a phone's eye sees nothing more.
const DENSEST: f64 = 3.0;
/// How far under what is in sight the page is drawn, in screens.
const UNDER: f64 = 2.0;
/// Most pixels drawn.
const MAX_PIXELS: u64 = 16_000_000;
/// Most visuals told in words, and most rows and characters of each.
const MAX_TOLD: usize = 200;
const MAX_ROWS: usize = 50;
const MAX_TEXT: usize = 5_000;
/// The most bytes of images sent with the snapshot: more are left for the app to ask one by one.
const MAX_IMAGES: usize = 2 << 20;
/// Under this many device pixels for a report pixel the app draws text by subpixel (`pages::LCD_TEXT_BELOW`).
const LCD_BELOW: f64 = 1.75;

/// The screen the page is drawn for: the window's width, the height in sight of the page, device pixels
/// per CSS pixel, and whether it is a phone's on its side, which shows the computer's page whole.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Screen {
    width: f64,
    height: f64,
    density: f64,
    lying: bool,
}

impl Screen {
    /// Reads the query's `w`, `h` and `d`, of a screen `lying` on its side or not; `None` for anything but a
    /// phone.
    pub fn of(w: Option<&str>, h: Option<&str>, d: Option<&str>, lying: bool) -> Option<Screen> {
        let number = |t: Option<&str>| {
            let t = t.filter(|t| t.len() <= 16)?;
            t.parse::<f64>().ok().filter(|n| n.is_finite())
        };
        let (width, height, density) = (number(w)?, number(h)?, number(d)?);
        let phone = if lying {
            (NARROW..=WIDEST).contains(&width) && (100.0..LOW).contains(&height)
        } else {
            (200.0..NARROW).contains(&width) && (100.0..=2000.0).contains(&height)
        };
        (phone && density > 0.0).then_some(Screen {
            width,
            height,
            density: density.clamp(1.0, DENSEST),
            lying,
        })
    }
}

/// The page drawn.
pub struct First {
    /// What the page needs beside the pictures.
    pub said: Value,
    /// The picture of what is in sight, then of what is under it (empty: nothing is).
    pub pictures: [Vec<u8>; 2],
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn list<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v.get(k).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn num(v: &Value, k: &str) -> f64 {
    v.get(k)
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
        .unwrap_or(0.0)
}

/// The page the report opens on.
fn active(snap: &Value) -> Option<usize> {
    let pages = snap.pointer("/report/pages")?.as_array()?;
    let name = snap.pointer("/report/active_page").and_then(Value::as_str);
    let at = name.and_then(|n| pages.iter().position(|p| text(p, "name") == n));
    at.or((!pages.is_empty()).then_some(0))
}

/// Whether the window has a bar over the page: a reader's always, one that shows the report alone when it has
/// an export or a way back to offer (`crates/ui/src/reading.rs`, `frame_toolbar`).
fn bar(snap: &Value, alone: bool) -> bool {
    let on = |at: &str| snap.pointer(at).and_then(Value::as_bool) == Some(true);
    !alone || on("/view/embed_export/pdf") || on("/view/kept/restored")
}

/// The report's name as the window's bar has it: its file's.
fn report_name(snap: &Value) -> &str {
    let path = snap.pointer("/source/path").and_then(Value::as_str).unwrap_or("");
    path.rsplit(['/', '\\']).next().unwrap_or("")
}

/// Whether the page `snap` opens on is the one an address names (`page=`), by its name or by the one shown.
pub fn opens_on(snap: &Value, named: &str) -> bool {
    let page = active(snap).and_then(|i| snap.pointer(&format!("/report/pages/{i}")));
    page.is_some_and(|p| text(p, "name") == named || text(p, "display_name").eq_ignore_ascii_case(named))
}

/// The page `snap` opens on, as a phone shows it to its reader, drawn for `screen`; `None` when there is
/// nothing to draw. `alone`: in a window that shows the report and nothing else (an embedded one). `faces` gives the letters the program holds no face for, as it gives them to the app.
pub fn draw(
    snap: &Value,
    assets: &HashMap<String, Arc<[u8]>>,
    faces: Option<&FaceServer>,
    screen: Screen,
    alone: bool,
) -> Option<First> {
    let page = active(snap)?;
    let p = snap.pointer(&format!("/report/pages/{page}"))?;
    let found = Fallback::new();
    let fonts = FontBook::bundled_only().with_fallback(Arc::clone(&found));
    let mut laid = if screen.lying {
        // (a page without a visual is no page to wait for)
        list(p, "visuals").first()?;
        snap.clone()
    } else {
        let (slicers, pills) = phone_page::pills(snap, page, &fonts);
        let own = phone_page::has_layout(snap, page);
        phone_page::for_reader(snap, page, assets, &fonts, own, &slicers, pills)?
    };
    let at = format!("/report/pages/{page}");
    // (the whole page in words, further than it is drawn)
    let words = told(&laid, page, &fonts);
    let of = laid.pointer_mut(&at)?;
    let (width, whole) = (num(of, "width").max(1.0), num(of, "height").max(1.0));
    // (on its side the whole page is in sight, `phone::page`)
    let zoom = if screen.lying {
        // (less the band that says that roles are applied, on one line)
        let band = if roles(snap) > 0 { BAND } else { 0.0 };
        let room = (screen.height - band).max(1.0);
        (screen.width / width).min(room / whole).clamp(0.05, 8.0)
    } else {
        screen.width / width
    };
    let scale = zoom * screen.density;
    // what is far under the screen waits for the app
    let high = whole.min((screen.height * (1.0 + UNDER) / zoom).ceil());
    let o = of.as_object_mut()?;
    o.insert("height".into(), json!(high));
    if let Some(all) = o.get_mut("visuals").and_then(Value::as_array_mut) {
        all.retain(|v| num(v, "y") < high);
    }
    let ground = text(laid.pointer(&at)?, "background").to_string();
    let options = RenderOptions {
        scale: scale as f32,
        raw: true,
        hits: true,
        max_pixels: MAX_PIXELS,
        lcd_text: scale < LCD_BELOW,
        unread: bicraft_render::further::given_only(&laid, page),
        ..RenderOptions::default()
    };
    let mut image = bicraft_render::render_page(&laid, page, assets, &fonts, &options).ok()?;
    // the characters of regular text, then those of bold text
    for _ in 0..2 {
        let Some(ask) = faces.and_then(|_| found.take()) else {
            break;
        };
        let answer = faces.and_then(|f| f.answer(&face_server::path(&ask)));
        if let Some(answer) = answer
            .and_then(|b| face_server::decode_for(&b, ask.bold))
            .filter(|a| !a.is_empty())
        {
            found.provide(&ask, answer);
            image = bicraft_render::render_page(&laid, page, assets, &fonts, &options).ok()?;
        }
    }
    let row = usize::try_from(image.width).ok()?.checked_mul(4)?;
    let rows = usize::try_from(image.height).ok()?;
    let sight = if screen.lying {
        rows
    } else {
        ((screen.height * screen.density).ceil() as usize).clamp(1, rows.max(1))
    };
    let cut = sight.checked_mul(row)?.min(image.rgba.len());
    let (seen, under) = image.rgba.split_at(cut);
    let pictures = [
        bicraft_render::png_of(image.width, seen)?,
        if under.is_empty() {
            Vec::new()
        } else {
            bicraft_render::png_of(image.width, under)?
        },
    ];
    let css = |rows: usize| rows as f64 / screen.density;
    Some(First {
        said: json!({
            "page": text(p, "display_name"),
            "report": report_name(snap),
            "width": if screen.lying { width * zoom } else { screen.width },
            "lying": screen.lying,
            "heights": [css(sight), css(rows.saturating_sub(sight))],
            "whole": whole * zoom,
            "ground": ground,
            "bar": bar(snap, alone),
            "roles": roles(snap),
            "words": words,
        }),
        pictures,
    })
}

/// How many roles of the model the server applies to what is shown.
fn roles(snap: &Value) -> usize {
    let all = snap.pointer("/view/model_roles").and_then(Value::as_array);
    all.map_or(0, Vec::len)
}

/// The visuals of the page in words, from its top: `{name, text, columns, rows}` of each, for a screen reader.
fn told(snap: &Value, page: usize, fonts: &FontBook) -> Vec<Value> {
    let tables = words::text_tables(snap, page, fonts, None, MAX_ROWS, &HashMap::new());
    let at = format!("/report/pages/{page}/visuals");
    let all = snap
        .pointer(&at)
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let mut all: Vec<&Value> = all
        .iter()
        .filter(|v| {
            !bicraft_render::recompose::hidden(all, v) && v.get(bicraft_render::recompose::PANEL).is_none()
        })
        .take(MAX_TOLD)
        .collect();
    all.sort_by(|a, b| {
        num(a, "y")
            .total_cmp(&num(b, "y"))
            .then(num(a, "x").total_cmp(&num(b, "x")))
    });
    let mut out = Vec::new();
    for v in all {
        let name = [text(v, "title"), text(v, "auto_title"), text(v, "alt_text")]
            .into_iter()
            .map(str::trim)
            .find(|t| !t.is_empty())
            .unwrap_or("");
        let paragraphs = v.get("text").map_or(&[][..], |t| list(t, "paragraphs"));
        let lines: Vec<String> = paragraphs
            .iter()
            .map(|p| list(p, "runs").iter().map(|r| text(r, "text")).collect())
            .collect();
        let words: String = lines.join("\n").trim().chars().take(MAX_TEXT).collect();
        let table = tables.get(text(v, "name")).filter(|t| !t.rows.is_empty());
        if name.is_empty() && words.is_empty() && table.is_none() {
            continue;
        }
        out.push(json!({
            "name": name,
            "text": words,
            "columns": table.map(|t| &t.columns),
            "rows": table.map(|t| &t.rows),
        }));
    }
    out
}

/// The answer's body: `first` when there is one, else nothing to show, then the snapshot `state` and its images.
pub fn body(first: Option<&First>, state: &[u8], images: &HashMap<String, Arc<[u8]>>) -> Vec<u8> {
    let said = first.map_or_else(|| b"null".to_vec(), |f| f.said.to_string().into_bytes());
    let [seen, under] = first.map_or([&[][..], &[][..]], |f| {
        let [seen, under] = &f.pictures;
        [seen, under]
    });
    let total = images.values().fold(0usize, |n, b| n.saturating_add(b.len()));
    let mut sent: Vec<(&String, &Arc<[u8]>)> = images.iter().filter(|_| total <= MAX_IMAGES).collect();
    sent.sort_by_key(|(id, _)| *id);
    let names = json!(
        sent.iter()
            .map(|(id, b)| json!([id, b.len()]))
            .collect::<Vec<_>>()
    );
    let images: Vec<u8> = sent.iter().flat_map(|(_, b)| b.iter().copied()).collect();
    let mut out = Vec::new();
    for block in [&said, seen, under, state, names.to_string().as_bytes(), &images] {
        // (a snapshot is far under 4 GB: `MAX_SNAPSHOT_BYTES`)
        out.extend(u32::try_from(block.len()).unwrap_or(0).to_be_bytes());
        out.extend(block);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(w: &str, h: &str, d: &str) -> Option<Screen> {
        Screen::of(Some(w), Some(h), Some(d), false)
    }

    fn blocks(mut body: &[u8]) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        while let Some((n, rest)) = body.split_first_chunk::<4>() {
            let (block, rest) = rest.split_at(u32::from_be_bytes(*n) as usize);
            out.push(block.to_vec());
            body = rest;
        }
        out
    }

    fn report(visuals: Value) -> Value {
        json!({"source": {"path": "shops/sales.pbix"}, "report": {"active_page": "b", "pages": [
            {"name": "a", "display_name": "First", "width": 1280, "height": 720, "visuals": []},
            {"name": "b", "display_name": "Sales", "width": 1280, "height": 720, "visuals": visuals},
        ]}})
    }

    fn text_box(name: &str, y: u32, text: &str) -> Value {
        json!({"name": name, "type": "textbox", "x": 40, "y": y, "width": 1200, "height": 120,
               "text": {"paragraphs": [{"runs": [{"text": text, "font_size": 14}]}]}})
    }

    #[test]
    fn only_a_phone_has_a_picture() {
        assert!(screen("390", "738", "3").is_some());
        for (w, h, d) in [
            ("600", "738", "3"),
            ("1280", "720", "1"),
            ("0", "738", "3"),
            ("NaN", "738", "3"),
            ("390", "1e9", "3"),
            ("390", "738", "-1"),
            ("390", "738", "inf"),
            ("390", "", "3"),
        ] {
            assert_eq!(screen(w, h, d), None, "{w} {h} {d}");
        }
        assert_eq!(
            screen("390", "738", "3"),
            screen("390", "738", "40"),
            "no denser than an eye"
        );
        assert_eq!(Screen::of(None, Some("738"), Some("3"), false), None);
        let lying = |w: &str, h: &str| Screen::of(Some(w), Some(h), Some("3"), true).is_some();
        assert!(lying("844", "342"));
        assert!(!lying("390", "342") && !lying("844", "700") && !lying("1280", "342"));
    }

    /// On its side a phone shows the computer's page, whole, whatever its shape.
    #[test]
    fn a_phone_on_its_side_has_the_whole_page() {
        let snap = report(json!([text_box("low", 590, "At the foot")]));
        for (w, h) in [("844", "342"), ("1100", "150")] {
            let screen = Screen::of(Some(w), Some(h), Some("2"), true).unwrap();
            let first = draw(&snap, &HashMap::new(), None, screen, false).unwrap();
            let png = &first.pictures[0];
            let at = |i: usize| f64::from(u32::from_be_bytes(png[i..i + 4].try_into().unwrap()));
            let (wide, high) = (at(16) / 2.0, at(20) / 2.0);
            assert!(wide <= screen.width + 1.0 && high <= screen.height + 1.0);
            assert!(
                (wide / high - 1280.0 / 720.0).abs() < 0.02,
                "the page keeps its shape: {wide} x {high}"
            );
            assert!(first.pictures[1].is_empty(), "nothing is under it");
            assert!((first.said["width"].as_f64().unwrap() - wide).abs() <= 1.0);
            assert!(first.said["words"].to_string().contains("At the foot"));
        }
        // under the band that says that roles are applied, where the app shows it
        let phone = Screen::of(Some("844"), Some("342"), Some("2"), true).unwrap();
        let mut served = snap.clone();
        served["view"] = json!({"model_roles": ["East"]});
        let high = |snap: &Value| {
            let first = draw(snap, &HashMap::new(), None, phone, false).unwrap();
            first.said["whole"].as_f64().unwrap()
        };
        assert!(high(&snap) > phone.height - 1.0 && high(&served) <= phone.height - BAND);
        let bare = Screen::of(Some("844"), Some("342"), Some("2"), true).unwrap();
        assert!(draw(&report(json!([])), &HashMap::new(), None, bare, false).is_none());
    }

    /// The two pictures are the page from its top, one under the other, as wide as the screen; the words are
    /// those of the page, in the order it is read.
    #[test]
    fn the_page_the_report_opens_on_is_drawn_and_told() {
        let all: Vec<Value> = (0..5)
            .map(|i| {
                text_box(
                    &format!("t{i}"),
                    20 + i * 140,
                    &format!("Words {i} {}", "of a page ".repeat(40)),
                )
            })
            .collect();
        let snap = report(json!(all));
        let first = draw(
            &snap,
            &HashMap::new(),
            None,
            screen("390", "300", "2").unwrap(),
            false,
        )
        .unwrap();
        let size = |png: &[u8]| {
            let at = |i: usize| u32::from_be_bytes(png[i..i + 4].try_into().unwrap());
            (at(16), at(20))
        };
        let [seen, under] = &first.pictures;
        assert_eq!(size(seen).1, 600);
        assert_eq!(size(seen).0, size(under).0);
        assert!(
            size(under).1 <= 1200 + 8,
            "no more than two screens under the first"
        );
        let said = &first.said;
        assert_eq!(
            (said["page"].as_str(), said["report"].as_str()),
            (Some("Sales"), Some("sales.pbix"))
        );
        assert!(said["whole"].as_f64().unwrap() >= 300.0);
        let told: Vec<&str> = said["words"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| text(w, "text"))
            .collect();
        assert_eq!(told.len(), 5);
        assert!(
            told[0].starts_with("Words 0") && told[4].starts_with("Words 4"),
            "{told:?}"
        );

        let images = HashMap::from([
            ("b".to_string(), Arc::from(&b"two"[..])),
            ("a".to_string(), Arc::from(&b"one!"[..])),
        ]);
        let sent = blocks(&body(Some(&first), b"{}", &images));
        assert_eq!(
            (sent[4].as_slice(), sent[5].as_slice()),
            (&br#"[["a",4],["b",3]]"#[..], &b"one!two"[..])
        );
        let heavy = HashMap::from([("a".to_string(), Arc::from(vec![0u8; MAX_IMAGES + 1]))]);
        assert_eq!(blocks(&body(None, b"{}", &heavy))[4], b"[]", "asked one by one");
        assert_eq!(
            (&sent[1], &sent[2], sent[3].as_slice()),
            (seen, under, &b"{}"[..])
        );
        assert_eq!(blocks(&body(None, b"{}", &HashMap::new()))[0], b"null");
        assert!(opens_on(&snap, "sales") && opens_on(&snap, "b") && !opens_on(&snap, "First"));
    }

    #[test]
    fn a_report_with_nothing_to_draw_has_no_picture_and_ends_nothing() {
        let phone = screen("390", "738", "3").unwrap();
        let hostile = [
            json!(null),
            json!({"report": {"pages": []}}),
            json!({"report": {"pages": 3, "active_page": 4}}),
            report(json!([])),
            report(
                json!([null, 3, {}, {"type": "slicer", "fields": [1], "slicer": {"mode": "between", "domain": 3}}]),
            ),
            report(
                json!([{"name": "x", "type": "card", "x": -1e300, "y": 1e300, "width": 1e308, "height": null}]),
            ),
        ];
        for snap in hostile {
            let _ = draw(&snap, &HashMap::new(), None, phone, true);
        }
        assert!(draw(&report(json!([])), &HashMap::new(), None, phone, false).is_none());
    }
}
