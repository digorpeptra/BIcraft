//! A phone's page made sharp piece by piece (docs/dev/browser-app.md, "On a phone"). Where no thread draws (the
//! browser), a page as long as five screens at a phone's density takes the window for a second or more. The
//! page is drawn small first, whole, which is quick and has all that a touch needs; then each piece in sight
//! at the density of the screen, one a frame, while no finger moves; then the pieces around.
//!
//! Role: draw report page (ui)

use std::collections::BTreeMap;

use egui::{Color32, Rect, TextureHandle, TextureOptions, Ui, pos2, vec2};

use crate::App;
use crate::pages::{GanttViews, Key, Scrolls};
use crate::source::Loaded;
use crate::visual_rows::Further;

/// The height of a piece (device pixels).
const HIGH: usize = 384;
/// The most pieces kept: some 24 million pixels at the width of a phone.
const MOST: usize = 54;

/// The least device pixels per point of a dense screen.
const DENSE: f32 = 1.5;

/// The pieces of the page drawn last.
#[derive(Default)]
pub struct Tiles {
    key: Option<Key>,
    drawn: BTreeMap<usize, TextureHandle>,
    /// Every piece in sight is drawn.
    sharp: bool,
}

impl Tiles {
    /// What the pieces were drawn of.
    pub(crate) fn key_mut(&mut self) -> Option<&mut Key> {
        self.key.as_mut()
    }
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
    // (the computer's page, on a phone on its side, is drawn in one piece)
    ppp < DENSE
        || !crate::mobile::drawn(app)
        || app.phone.tiles.sharp
        || !app.pages.as_ref().is_some_and(crate::pages::Pages::draws_here)
}

/// Paints over the page at `rect` the pieces that are drawn at `key`'s scale, and draws one more when
/// nothing moves.
pub(crate) fn draw(app: &mut App, ui: &Ui, loaded: &Loaded, key: Key, rect: Rect, with: &With<'_>) {
    let ppp = ui.ctx().pixels_per_point();
    let new = app.phone.tiles.key != Some(key);
    if new {
        app.phone.tiles = Tiles {
            key: Some(key),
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
    if let Some(t) = piece(app, ui, loaded, key, next, with) {
        app.phone.tiles.drawn.insert(next, t);
        ui.ctx().request_repaint();
    }
}

/// Piece `i` of the page, drawn at `key`'s scale: the page's own drawing there.
fn piece(
    app: &mut App,
    ui: &Ui,
    loaded: &Loaded,
    key: Key,
    i: usize,
    with: &With<'_>,
) -> Option<TextureHandle> {
    let faces = app.faces.shared();
    let high = HIGH as f32 / key.scale();
    let fonts = app
        .phone
        .fonts
        .get_or_insert_with(|| crate::pages::font_book_with(faces));
    let img = crate::pages::render_part(
        &loaded.snap,
        &loaded.assets,
        fonts,
        key,
        None,
        with.gantt,
        with.scroll,
        with.further,
        // (as wide as the page, and to its foot at the most)
        Some([0.0, i as f32 * high, f32::MAX, high]),
    )
    .ok()?;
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
