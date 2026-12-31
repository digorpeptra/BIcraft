//! A phone's page made sharp piece by piece (docs/dev/interface.md, "On a phone"). Where no thread draws (the
//! browser), a page as long as five screens at a phone's density takes the window for a second or more. The
//! page is drawn small first, whole, which is quick and has all that a touch needs; then each piece in sight
//! at the density of the screen, one a frame, while no finger moves; then the pieces around.
//!
//! Role: draw report page (ui)

use std::collections::BTreeMap;

use egui::{Color32, Rect, TextureHandle, TextureOptions, Ui, pos2, vec2};
use serde_json::{Value, json};

use crate::App;
use crate::pages::{GanttViews, Key, Scrolls};
use crate::source::Loaded;
use crate::visual_rows::Further;

/// The height of a piece (device pixels).
const HIGH: usize = 384;
/// How far a panel goes past its piece (report pixels): more than the round of its corners.
const BEYOND: f64 = 40.0;
/// The most pieces kept: some 24 million pixels at the width of a phone.
const MOST: usize = 54;

/// The least device pixels per point of a dense screen.
const DENSE: f32 = 1.5;

/// The pieces of the page drawn last.
#[derive(Default)]
pub struct Tiles {
    key: Option<Key>,
    /// The snapshot with this page alone.
    page: Value,
    drawn: BTreeMap<usize, TextureHandle>,
    /// Every piece in sight is drawn.
    sharp: bool,
}

/// What draws a page besides its key.
pub(crate) struct With<'a> {
    pub gantt: &'a GanttViews,
    pub scroll: &'a Scrolls,
    pub further: &'a Further,
}

/// Whether the page is drawn small first: a phone's, where the window itself draws, on a dense screen.
pub(crate) fn wanted(app: &App, ui: &Ui) -> bool {
    app.chrome.reading()
        && crate::mobile::drawn(app)
        && ui.ctx().pixels_per_point() >= DENSE
        && app.pages.as_ref().is_some_and(crate::pages::Pages::draws_here)
}

/// Whether what is in sight of the page is as sharp as it will be.
pub(crate) fn sharp(app: &App, ppp: f32) -> bool {
    ppp < DENSE || app.phone.tiles.sharp || !app.pages.as_ref().is_some_and(crate::pages::Pages::draws_here)
}

/// Paints over the page at `rect` the pieces that are drawn at `key`'s scale, and draws one more when
/// nothing moves.
pub(crate) fn draw(app: &mut App, ui: &Ui, loaded: &Loaded, key: Key, rect: Rect, with: &With<'_>) {
    let ppp = ui.ctx().pixels_per_point();
    let new = app.phone.tiles.key != Some(key);
    if new {
        app.phone.tiles = Tiles {
            key: Some(key),
            page: alone(&loaded.snap, key.page),
            drawn: BTreeMap::new(),
            sharp: false,
        };
    }
    let high = HIGH as f32 / ppp;
    let n = (rect.height() / high).ceil().max(1.0) as usize;
    let top = (rect.min.y * ppp).round() / ppp;
    let place = |i: usize, h: f32| {
        Rect::from_min_size(pos2(rect.min.x, top + i as f32 * high), vec2(rect.width(), h))
    };
    let sight = ui.clip_rect();
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    for (i, t) in &app.phone.tiles.drawn {
        let at = place(*i, t.resolution_vec2().y / ppp);
        if at.intersects(sight) {
            ui.painter().image(t.id(), at, uv, Color32::WHITE);
        }
    }
    let still = ui.input(|i| !i.pointer.any_down() && i.smooth_scroll_delta() == egui::Vec2::ZERO);
    // (the small page is on screen before the first piece is drawn)
    if new || !still {
        ui.ctx().request_repaint();
        return;
    }
    let middle = ((sight.center().y - top) / high).max(0.0) as usize;
    let next = (0..n)
        .filter(|i| !app.phone.tiles.drawn.contains_key(i))
        .min_by_key(|i| (!place(*i, high).intersects(sight), i.abs_diff(middle)));
    app.phone.tiles.sharp = next.is_none_or(|i| !place(i, high).intersects(sight));
    let Some(next) = next else { return };
    if app.phone.tiles.drawn.len() >= MOST {
        // the farthest goes, unless the one to come is farther still
        let far = app
            .phone
            .tiles
            .drawn
            .keys()
            .copied()
            .max_by_key(|i| i.abs_diff(middle));
        match far {
            Some(f) if f.abs_diff(middle) > next.abs_diff(middle) + 1 => {
                app.phone.tiles.drawn.remove(&f);
            }
            _ => return,
        }
    }
    if let Some(t) = piece(app, ui, loaded, key, next, n, with) {
        app.phone.tiles.drawn.insert(next, t);
        ui.ctx().request_repaint();
    }
}

/// `snap` with page `page` alone, the others empty: what is cut again for each piece.
fn alone(snap: &Value, page: usize) -> Value {
    let Some(all) = snap.as_object() else {
        return Value::Null;
    };
    let mut out: serde_json::Map<String, Value> = all
        .iter()
        .filter(|(k, _)| k.as_str() != "report")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let mut report: serde_json::Map<String, Value> = snap
        .get("report")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(k, _)| k.as_str() != "pages")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let mine = snap.pointer(&format!("/report/pages/{page}")).cloned();
    report.insert("pages".into(), json!([mine]));
    out.insert("report".into(), Value::Object(report));
    Value::Object(out)
}

/// Leaves in `snap` the part of its page `high` report pixels high from `from`; the visuals and the height it
/// had.
fn cut(snap: &mut Value, from: f64, high: f64) -> Option<(Value, Value)> {
    let num = |v: &Value, k: &str| v.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let p = snap.pointer_mut("/report/pages/0")?.as_object_mut()?;
    let part: Vec<Value> = p
        .get("visuals")?
        .as_array()?
        .iter()
        .filter(|v| num(v, "y") < from + high && num(v, "y") + num(v, "height") > from)
        .map(|v| {
            let mut out = v.clone();
            let (mut y, mut end) = (num(v, "y") - from, num(v, "y") + num(v, "height") - from);
            // a visual is drawn no higher than four times its page: a panel far higher than the piece is as
            // high as it, its corners out of sight
            if v.get(crate::recompose::PANEL).is_some() {
                y = y.max(-BEYOND);
                end = end.min(high + BEYOND);
            }
            if let Some(o) = out.as_object_mut() {
                o.insert("y".into(), json!(y));
                o.insert("height".into(), json!(end - y));
            }
            out
        })
        .collect();
    let height = p.insert("height".into(), json!(high))?;
    let all = p.insert("visuals".into(), Value::Array(part))?;
    Some((all, height))
}

/// Piece `i` of `n` of the page, drawn at `key`'s scale.
fn piece(
    app: &mut App,
    ui: &Ui,
    loaded: &Loaded,
    key: Key,
    i: usize,
    n: usize,
    with: &With<'_>,
) -> Option<TextureHandle> {
    let faces = app.faces.shared();
    let scale = f64::from(key.scale());
    let high = HIGH as f64 / scale;
    let from = i as f64 * high;
    let whole = app
        .phone
        .tiles
        .page
        .pointer("/report/pages/0/height")
        .and_then(Value::as_f64)?;
    let high = if i.saturating_add(1) == n {
        (whole - from).max(1.0)
    } else {
        high
    };
    // the page's own snapshot holds the visuals of the piece while it is drawn, and no more is copied
    let mut snap = std::mem::take(&mut app.phone.tiles.page);
    let kept = cut(&mut snap, from, high);
    let fonts = app
        .phone
        .fonts
        .get_or_insert_with(|| crate::pages::font_book_with(faces));
    let key = Key { page: 0, ..key };
    let img = kept.as_ref().and_then(|_| {
        crate::pages::render_at(
            &snap,
            &loaded.assets,
            fonts,
            key,
            None,
            with.gantt,
            with.scroll,
            with.further,
        )
        .ok()
    });
    if let Some((all, height)) = kept
        && let Some(p) = snap.pointer_mut("/report/pages/0").and_then(Value::as_object_mut)
    {
        p.insert("visuals".into(), all);
        p.insert("height".into(), height);
    }
    app.phone.tiles.page = snap;
    let img = img?;
    let size = [img.width as usize, img.height as usize];
    let pixels = crate::pages::pixels_of(&img, [0, 0], size);
    Some(
        ui.ctx()
            .load_texture("bicraft-page-piece", pixels, TextureOptions::LINEAR),
    )
}

/// How many pieces are drawn.
#[cfg(test)]
pub(crate) fn count(app: &App) -> usize {
    app.phone.tiles.drawn.len()
}
