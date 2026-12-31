//! `GET /api/contrast/<page>`: a page of the latest snapshot drawn in high contrast by the
//! renderer (`RenderOptions::high_contrast`, the palette of `report.render {high_contrast}`, the
//! app's View › High-contrast colours and the PDF export), for the page's high-contrast option
//! (docs/dev/interface.md, "The older HTML page"). The answer is JSON
//! `{seq, page, asset, width, height, hits}`: the image is served at `/api/asset/<asset>` and the
//! hit map (the renderer's, in report pixels) carries the `view.interact` action of a click and
//! the tooltip rows, as a BIcraft visual's `drawing` does. A page is drawn once per snapshot; the
//! last few drawings are kept.
//!
//! `GET /api/drawn/<page>` answers the same for the page drawn in its own colours: page.html
//! shows a report-page tooltip with it (the tooltip page under the hovered point, as the
//! snapshot evaluated it after `view.interact {action: "tooltip"}`, docs/dev/interface.md, "The older HTML page"), and
//! each visual that reads from right to left with its part of it (docs/dev/right-to-left.md): every hit
//! and plot names its `visual`.
//!
//! Both take the reader's scroll positions (#35) as the query's `s` ([`scroll_of`]): the page is
//! drawn from them (`RenderOptions::scroll`), and the hit map carries each `scroll_view` region,
//! where page.html lays a visual's scroll bar.

use std::collections::HashMap;
use std::net::TcpStream;
use std::sync::{Arc, OnceLock};

use bicraft_http::{Status, random_token, respond_status, write_response};
use bicraft_render::{FontBook, RenderOptions};
use serde_json::{Value, json};

use crate::Shared;

/// The route's prefix; the page index (0-based) follows.
pub(crate) const ROUTE: &str = "/api/contrast/";
/// The route of a page drawn in its own colours (report-page tooltips); the page index follows.
pub(crate) const DRAWN_ROUTE: &str = "/api/drawn/";
/// Drawings kept (a few pages of the latest snapshots).
const KEEP: usize = 8;
/// Most hit regions sent for a page.
const MAX_HITS: usize = 20_000;
/// Device pixels per report pixel (sharp when the page is zoomed in), as the BIcraft visuals'
/// drawings.
const SCALE: f32 = 2.0;
/// The highest page index asked for.
const MAX_PAGE: usize = 10_000;
/// Most scroll positions one drawing takes.
const MAX_SCROLLED: usize = 64;
/// The farthest item a scroll position names (the renderer clamps it to the items it has).
const MAX_SCROLL: usize = 2_000_000_000;

/// A page drawn (in high contrast, or in its own colours for `DRAWN_ROUTE`).
pub(crate) struct Drawn {
    seq: u64,
    /// The page index, with [`OWN_COLOURS`] for a drawing in the page's own colours.
    page: usize,
    /// The reader's scroll positions it was drawn from (the query's `s`, as sent).
    scroll: String,
    /// The image's asset id (unique to this run, snapshot and page).
    id: String,
    png: Arc<[u8]>,
    /// The JSON answer.
    body: Arc<str>,
}

/// This run's prefix of the drawings' asset ids, so a browser's cache never mixes two runs.
fn run_prefix() -> &'static str {
    static P: OnceLock<String> = OnceLock::new();
    P.get_or_init(|| random_token().chars().take(16).collect())
}

/// Marks the page key of a drawing in the page's own colours (page indexes stay far below).
const OWN_COLOURS: usize = 1 << 31;

/// The asset id of page key `page` of snapshot `seq` drawn from scroll positions `scroll`: 48
/// hex digits.
fn asset_id(seq: u64, page: usize, scroll: &str) -> String {
    // FNV-1a of the positions: drawings of one page at other positions get other ids
    let h = scroll.bytes().fold(0x811c_9dc5_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    format!("{}{seq:016x}{:08x}{h:08x}", run_prefix(), page & 0xFFFF_FFFF)
}

/// The reader's scroll positions on page `page` of `snap` from the query's `s` value (#35):
/// entries `<visual>.<first>[.<across>[.<legend>]]` joined by `-`, where `<visual>` is
/// the visual's index in the page's `visuals`, `<first>` the first item shown down (or along a
/// visual's only bar), `<across>` a grid's first column shown sideways and `<legend>` a legend's
/// first entry shown. They become `RenderOptions::scroll` (by the visual's name, the second under
/// `hits::across_key`, the third under `hits::legend_key`). `Err`
/// for anything else: a malformed entry, an index past the page's visuals or a visual without a
/// name, a position past [`MAX_SCROLL`], more than [`MAX_SCROLLED`] entries.
fn scroll_of(snap: &Value, page: usize, raw: Option<&str>) -> Result<HashMap<String, usize>, String> {
    let mut out = HashMap::new();
    let raw = raw.unwrap_or_default();
    if raw.is_empty() {
        return Ok(out);
    }
    let visuals = snap
        .pointer(&format!("/report/pages/{page}/visuals"))
        .and_then(Value::as_array);
    let number = |t: &str, most: usize| -> Result<usize, String> {
        if t.is_empty() || t.len() > 10 || !t.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("malformed scroll position {t:?}"));
        }
        t.parse::<usize>()
            .ok()
            .filter(|n| *n <= most)
            .ok_or_else(|| format!("scroll position {t} out of range"))
    };
    for (k, entry) in raw.split('-').enumerate() {
        if k >= MAX_SCROLLED {
            return Err(format!("more than {MAX_SCROLLED} scroll positions"));
        }
        let mut parts = entry.split('.');
        let (Some(vi), Some(first), across, legend, None) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) else {
            return Err(format!(
                "malformed scroll entry {:?}",
                entry.chars().take(40).collect::<String>()
            ));
        };
        let vi = number(vi, MAX_PAGE)?;
        let name = visuals
            .and_then(|v| v.get(vi))
            .and_then(|v| v.get("name"))
            .and_then(Value::as_str)
            .filter(|n| !n.is_empty())
            .ok_or_else(|| format!("the page has no visual {vi}"))?;
        let first = number(first, MAX_SCROLL)?;
        if first > 0 {
            out.insert(name.to_string(), first);
        }
        if let Some(across) = across {
            let across = number(across, MAX_SCROLL)?;
            if across > 0 {
                out.insert(bicraft_render::hits::across_key(name), across);
            }
        }
        if let Some(legend) = legend {
            let legend = number(legend, MAX_SCROLL)?;
            if legend > 0 {
                out.insert(bicraft_render::hits::legend_key(name), legend);
            }
        }
    }
    Ok(out)
}

/// The image of a drawing whose asset id is `id`, if it is kept.
pub(crate) fn png(shared: &Shared, id: &str) -> Option<Arc<[u8]>> {
    let kept = shared.contrast.lock().unwrap_or_else(|e| e.into_inner());
    kept.iter().find(|d| d.id == id).map(|d| Arc::clone(&d.png))
}

/// The answer for page `page` of `snap` (the snapshot published as `seq`), with its image, in
/// high contrast or in the page's own colours: `Err` with a status and a message when there is
/// nothing to draw.
pub(crate) fn draw(
    snap: &Value,
    assets: &HashMap<String, Arc<[u8]>>,
    seq: u64,
    page: usize,
    high_contrast: bool,
    scroll: Option<&str>,
) -> Result<(Value, Vec<u8>), (Status, String)> {
    let pages = snap
        .pointer("/report/pages")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    if page >= pages {
        return Err((Status::NotFound, format!("the report has no page {page}")));
    }
    let positions = scroll_of(snap, page, scroll).map_err(|e| (Status::BadRequest, e))?;
    let fonts = FontBook::with(Vec::new(), true);
    let opts = RenderOptions {
        scale: SCALE,
        system_fonts: true,
        hits: true,
        whole_trees: true,
        high_contrast,
        scroll: positions,
        unread: bicraft_render::further::given_only(snap, page),
        ..RenderOptions::default()
    };
    let img = bicraft_render::render_page(snap, page, assets, &fonts, &opts)
        .map_err(|e| (Status::InternalError, e.to_string()))?;
    if img.png.is_empty() {
        return Err((Status::InternalError, "the page drew nothing".into()));
    }
    let scale = f64::from(img.scale.max(0.01));
    let hits: Vec<Value> = bicraft_render::hits::list_json(&img.hits)
        .map(|(j, h)| of_visual(j, &h.visual))
        .take(MAX_HITS)
        .collect();
    let plots: Vec<Value> = bicraft_render::hover::plots_json(&img.plots)
        .into_iter()
        .zip(&img.plots)
        .map(|(j, p)| of_visual(j, &p.visual))
        .collect();
    let body = json!({
        "seq": seq,
        "page": page,
        "asset": asset_id(seq, key(page, high_contrast), scroll.unwrap_or_default()),
        "width": f64::from(img.width) / scale,
        "height": f64::from(img.height) / scale,
        "hits": hits,
        "plots": plots,
    });
    Ok((body, img.png))
}

/// Page `page` of `snap` in its own colours, at most `width` pixels wide ([`crate::page_picture`]).
pub(crate) fn picture(
    snap: &Value,
    assets: &HashMap<String, Arc<[u8]>>,
    page: usize,
    width: u32,
) -> Option<Vec<u8>> {
    let own = snap
        .pointer(&format!("/report/pages/{page}/width"))
        .and_then(Value::as_f64)
        .filter(|w| *w >= 1.0)?;
    let opts = RenderOptions {
        scale: (f64::from(width) / own).min(1.0) as f32,
        system_fonts: true,
        still: true,
        ..RenderOptions::default()
    };
    let fonts = FontBook::with(Vec::new(), true);
    let img = bicraft_render::render_page(snap, page, assets, &fonts, &opts).ok()?;
    (!img.png.is_empty()).then_some(img.png)
}

/// `region` (a hit or a plot) with the name of its visual, by which the page shows one visual of the
/// drawing.
fn of_visual(mut region: Value, visual: &str) -> Value {
    if let Some(o) = region.as_object_mut() {
        o.insert("visual".into(), json!(visual));
    }
    region
}

/// The page key of page `page` drawn in high contrast or not.
fn key(page: usize, high_contrast: bool) -> usize {
    if high_contrast { page } else { page | OWN_COLOURS }
}

/// The page index of a route's tail: a 0-based decimal up to [`MAX_PAGE`].
pub(crate) fn page_index(rest: &str) -> Option<usize> {
    rest.parse::<usize>().ok().filter(|p| *p <= MAX_PAGE)
}

/// Answers `GET /api/contrast/<page>` (`high_contrast`) or `GET /api/drawn/<page>` for the
/// latest snapshot, from the reader's scroll positions `scroll` (the query's `s`).
pub(crate) fn serve(
    stream: &mut TcpStream,
    shared: &Shared,
    rest: &str,
    high_contrast: bool,
    scroll: Option<&str>,
) {
    let json_reply = |stream: &mut TcpStream, status: Status, body: &str| {
        let _ = write_response(
            stream,
            status,
            "application/json; charset=utf-8",
            &[("Cache-Control", "no-store")],
            body.as_bytes(),
        );
    };
    let Some(page) = page_index(rest) else {
        respond_status(stream, Status::BadRequest, &[]);
        return;
    };
    let (json, seq) = {
        let latest = shared.lock();
        (Arc::clone(&latest.json), latest.seq)
    };
    let kept = {
        let kept = shared.contrast.lock().unwrap_or_else(|e| e.into_inner());
        kept.iter()
            .find(|d| {
                d.seq == seq && d.page == key(page, high_contrast) && d.scroll == scroll.unwrap_or_default()
            })
            .map(|d| Arc::clone(&d.body))
    };
    if let Some(body) = kept {
        json_reply(stream, Status::Ok, &body);
        return;
    }
    let Ok(snap) = serde_json::from_str::<Value>(&json) else {
        json_reply(stream, Status::NotFound, r#"{"error":"no snapshot yet"}"#);
        return;
    };
    let assets: HashMap<String, Arc<[u8]>> = shared
        .assets()
        .iter()
        .map(|(id, (_, bytes))| (id.clone(), Arc::clone(bytes)))
        .collect();
    match draw(&snap, &assets, seq, page, high_contrast, scroll) {
        Ok((body, png)) => {
            let text: Arc<str> = Arc::from(body.to_string());
            let id = asset_id(seq, key(page, high_contrast), scroll.unwrap_or_default());
            {
                let mut kept = shared.contrast.lock().unwrap_or_else(|e| e.into_inner());
                kept.retain(|d| d.id != id);
                kept.push(Drawn {
                    seq,
                    page: key(page, high_contrast),
                    scroll: scroll.unwrap_or_default().to_string(),
                    id,
                    png: Arc::from(png),
                    body: Arc::clone(&text),
                });
                let extra = kept.len().saturating_sub(KEEP);
                kept.drain(..extra);
            }
            json_reply(stream, Status::Ok, &text);
        }
        Err((status, message)) => {
            json_reply(stream, status, &json!({ "error": message }).to_string());
        }
    }
}
