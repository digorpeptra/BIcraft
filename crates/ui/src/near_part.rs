//! A page brought far nearer than the window shows of it, where no thread draws (the browser): the page is kept
//! as it is drawn whole in the window, stretched, and the part in sight is drawn over it at the density of the
//! screen, once the page rests. Drawn whole at 400 %, a page took sixteen times the pixels, most of them out of
//! sight, and the window waited for all of them.
//!
//! Role: draw report page (ui)
//!
//! In the editor too: a visual that is resized is drawn from the part while the part holds it, else from the page's
//! own picture, soft until the page rests.

use egui::{Color32, Rect, TextureHandle, TextureOptions, Ui, Vec2, pos2, vec2};

use crate::App;
use crate::pages::Key;
use crate::phone_tiles::With;
use crate::source::Loaded;

/// How many times larger than what is in sight the page is before a part of it is drawn alone.
const MORE: f32 = 1.8;
/// How far the part goes past what is in sight, on each side (of its size): a short scroll shows no other.
const PAST: f32 = 0.15;
/// How long the page rests before its part is drawn (seconds).
const REST: f64 = 0.12;

/// The part drawn last.
#[derive(Default)]
pub struct Near {
    drawn: Option<Part>,
    /// The page as it is asked for and what is in sight of it, and since when.
    asked: Option<(Key, Rect, f64)>,
}

struct Part {
    key: Key,
    /// In report pixels.
    at: Rect,
    picture: TextureHandle,
}

impl Near {
    /// What the part was drawn of.
    pub(crate) fn key_mut(&mut self) -> Option<&mut Key> {
        self.drawn.as_mut().map(|p| &mut p.key)
    }

    /// The picture of the part and where `at` (report pixels) is in it, when it holds it and was drawn from the page
    /// that `page` was: the sharpest there is of what stands there.
    pub(crate) fn holding(&self, page: &Key, at: Rect) -> Option<(egui::TextureId, Rect)> {
        let p = self.drawn.as_ref().filter(|p| like(&p.key, page))?;
        let of = |q: egui::Pos2| ((q - p.at.min) / p.at.size()).to_pos2();
        p.at.contains_rect(at)
            .then(|| (p.picture.id(), Rect::from_min_max(of(at.min), of(at.max))))
    }

    /// The part drawn, in report pixels.
    #[cfg(test)]
    pub(crate) fn part(&self) -> Option<Rect> {
        self.drawn.as_ref().map(|p| p.at)
    }
}

/// The scale the whole page is drawn at (device pixels per report pixel) when the page, `size` report pixels, at
/// `rect` is far larger than what is in sight; `None`: it is drawn as it is shown.
pub(crate) fn base(app: &App, ui: &Ui, rect: Rect, size: Vec2) -> Option<f32> {
    let sight = ui.clip_rect().size();
    let here = !crate::phone::reads(app, ui.ctx())
        && !app.playing()
        && app.pages.as_ref().is_some_and(crate::pages::Pages::draws_here);
    if !here || !sight.x.is_finite() || !sight.y.is_finite() || rect.area() <= MORE * sight.x * sight.y {
        return None;
    }
    let fits = (sight.x / size.x.max(1.0)).min(sight.y / size.y.max(1.0));
    let scale = fits * ui.ctx().pixels_per_point();
    (scale.is_finite() && scale > 0.0).then_some(scale)
}

/// Draws over the page at `rect` its part in sight, at `key`'s scale, and asks for another once the page rests on
/// a place that the last one does not hold.
pub(crate) fn draw(app: &mut App, ui: &Ui, loaded: &Loaded, key: Key, rect: Rect, with: &With<'_>) {
    let ppp = ui.ctx().pixels_per_point();
    let (scale, zoom) = (key.scale(), key.scale() / ppp);
    let corner = pos2((rect.min.x * ppp).round() / ppp, (rect.min.y * ppp).round() / ppp);
    let seen = ui.clip_rect().intersect(rect);
    if !seen.is_positive() || scale <= 0.0 {
        return;
    }
    let sight = Rect::from_min_max(
        ((seen.min - corner) / zoom).to_pos2(),
        ((seen.max - corner) / zoom).to_pos2(),
    );
    if let Some(p) = app.near.drawn.as_ref().filter(|p| like(&p.key, &key)) {
        // (at another zoom the last part is stretched as the page is)
        let at = Rect::from_min_size(corner + p.at.min.to_vec2() * zoom, p.at.size() * zoom);
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        ui.painter().image(p.picture.id(), at, uv, Color32::WHITE);
        if p.key == key && p.at.expand(0.01).contains_rect(sight) {
            app.near.asked = None;
            return;
        }
    }
    let now = ui.input(|i| i.time);
    let since = match app.near.asked {
        Some((k, s, t)) if k == key && s == sight => t,
        _ => {
            app.near.asked = Some((key, sight, now));
            now
        }
    };
    // (the page changed under a reader who did not move: what they see is drawn at once)
    let held = app.near.drawn.as_ref().is_some_and(|p| {
        p.key.scale_milli == key.scale_milli && p.key != key && p.at.expand(0.01).contains_rect(sight)
    });
    let rest = if held { 0.0 } else { REST };
    let moves = ui.input(|i| i.pointer.any_down() || i.smooth_scroll_delta() != Vec2::ZERO);
    if moves || now - since < rest {
        let left = std::time::Duration::from_secs_f64((since + REST - now).clamp(0.01, REST));
        ui.ctx().request_repaint_after(left);
        return;
    }
    app.near.asked = None;
    // whole device pixels, so that its letters are those of the page drawn whole
    let page = rect.size() / zoom;
    let past = sight.size() * PAST;
    let from = (sight.min - past).max(pos2(0.0, 0.0)) * scale;
    let to = (sight.max + past).min(page.to_pos2()) * scale;
    let from = pos2(from.x.floor(), from.y.floor()) / scale;
    let size = vec2(
        ((to.x / scale - from.x) * scale).ceil(),
        ((to.y / scale - from.y) * scale).ceil(),
    ) / scale;
    let pointer = app.pointer.clone();
    let faces = app.faces.shared();
    let fonts = app
        .phone
        .fonts
        .get_or_insert_with(|| crate::pages::font_book_with(faces));
    let img = crate::pages::render_part(
        &loaded.snap,
        &loaded.assets,
        fonts,
        key,
        pointer.as_ref(),
        with.gantt,
        with.scroll,
        with.further,
        Some([from.x, from.y, size.x, size.y]),
    );
    let Ok(img) = img else { return };
    let pixels = [img.width as usize, img.height as usize];
    let picture = ui.ctx().load_texture(
        "bicraft-page-part",
        crate::pages::pixels_of(&img, [0, 0], pixels),
        TextureOptions::LINEAR,
    );
    app.near.drawn = Some(Part {
        key,
        at: Rect::from_min_size(from, vec2(img.width as f32, img.height as f32) / scale),
        picture,
    });
    ui.ctx().request_repaint();
}

/// Whether `a` and `b` are the same page but for their zoom, and the editor's grid that goes with it.
fn like(a: &Key, b: &Key) -> bool {
    Key {
        scale_milli: b.scale_milli,
        grid: b.grid,
        ..*a
    } == *b
}
