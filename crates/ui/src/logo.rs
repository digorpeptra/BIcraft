//! BIcraft's logo, in the style the user chose (File › Options and settings › Options ›
//! Appearance): drawn in the window, on the window's icon and on the browser tab's. The drawings
//! are the SVG files of `assets/logo/`, which `build.rs` turns into two pictures a style: the
//! icon, and a plainer drawing for 24 pixels and less. Each size shown is made once from them.
//!
//! Role: draw image (ui)

use std::sync::Arc;

use egui::{Color32, Id, Rect, Response, Sense, Stroke, Ui, pos2, vec2};
use tiny_skia::{Pixmap, PremultipliedColorU8};

use crate::i18n::Lang;
use crate::theme::{self, Tokens};

/// The largest size, in pixels, at which the plainer drawing is used.
const SMALL_PX: u32 = 24;
/// The size a window's icon is given at: the system makes the others from it.
pub const WINDOW_PX: u32 = 256;

/// A style of the logo. The first one is the main logo, which the program's file, its shortcuts
/// and its menu entries have whatever is chosen here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Logo {
    #[default]
    Modern,
    Retro,
    Glass,
    Paper,
    Pixel,
    Blueprint,
    Relief,
    Bevel,
    Classic,
}

/// The pictures of a style, as PNG: the icon, then the plainer drawing.
macro_rules! pictures {
    ($name:literal) => {
        (
            include_bytes!(concat!(env!("OUT_DIR"), "/logo-", $name, "-icon.png")).as_slice(),
            include_bytes!(concat!(env!("OUT_DIR"), "/logo-", $name, "-small.png")).as_slice(),
        )
    };
}

impl Logo {
    /// In the order the setting shows them.
    pub const ALL: [Logo; 9] = [
        Logo::Modern,
        Logo::Retro,
        Logo::Glass,
        Logo::Paper,
        Logo::Pixel,
        Logo::Blueprint,
        Logo::Relief,
        Logo::Bevel,
        Logo::Classic,
    ];

    /// The name kept in the preferences, which is the drawing's file name too.
    pub fn name(self) -> &'static str {
        match self {
            Logo::Modern => "modern",
            Logo::Retro => "retro",
            Logo::Glass => "glass",
            Logo::Paper => "paper",
            Logo::Pixel => "pixel",
            Logo::Blueprint => "blueprint",
            Logo::Relief => "relief",
            Logo::Bevel => "bevel",
            Logo::Classic => "classic",
        }
    }

    /// The style of that name.
    pub fn find(name: &str) -> Option<Logo> {
        Logo::ALL.into_iter().find(|s| s.name() == name)
    }

    pub fn label(self, l: Lang) -> &'static str {
        match self {
            Logo::Modern => l.t("Modern", "Moderne"),
            Logo::Retro => l.t("Retro", "Rétro"),
            Logo::Glass => l.t("Glass", "Verre"),
            Logo::Paper => l.t("Paper", "Papier"),
            Logo::Pixel => l.t("Pixel", "Pixel"),
            Logo::Blueprint => l.t("Blueprint", "Plan d'atelier"),
            Logo::Relief => l.t("Relief", "Relief"),
            Logo::Bevel => l.t("Bevel", "Biseau"),
            Logo::Classic => l.t("Classic", "Classique"),
        }
    }

    fn pictures(self) -> (&'static [u8], &'static [u8]) {
        match self {
            Logo::Modern => pictures!("modern"),
            Logo::Retro => pictures!("retro"),
            Logo::Glass => pictures!("glass"),
            Logo::Paper => pictures!("paper"),
            Logo::Pixel => pictures!("pixel"),
            Logo::Blueprint => pictures!("blueprint"),
            Logo::Relief => pictures!("relief"),
            Logo::Bevel => pictures!("bevel"),
            Logo::Classic => pictures!("classic"),
        }
    }

    /// The logo `px` pixels square, or as large as its picture is when that is smaller.
    fn pixmap(self, px: u32) -> Option<Pixmap> {
        let (icon, small) = self.pictures();
        let whole = Pixmap::decode_png(if px <= SMALL_PX { small } else { icon }).ok()?;
        if px >= whole.width() {
            return Some(whole);
        }
        shrink(&whole, px.max(1))
    }

    /// A window's icon.
    pub fn window_icon(self, px: u32) -> Option<egui::IconData> {
        let pm = self.pixmap(px)?;
        let mut rgba = Vec::with_capacity(pm.data().len());
        for p in pm.pixels() {
            let c = p.demultiply();
            rgba.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
        }
        Some(egui::IconData {
            rgba,
            width: pm.width(),
            height: pm.height(),
        })
    }

    /// A page's icon as a `data:` URL, and its side in pixels.
    pub fn data_url(self, px: u32) -> Option<(String, u32)> {
        let pm = self.pixmap(px)?;
        let png = bicraft_env::encode::base64(&pm.encode_png().ok()?);
        Some((format!("data:image/png;base64,{png}"), pm.width()))
    }

    /// Paints the logo centred in the largest square of `r`, on whole pixels.
    pub fn paint(self, p: &egui::Painter, r: Rect) {
        let ppp = p.ctx().pixels_per_point();
        let side = r.width().min(r.height()) * ppp;
        if !side.is_finite() || side < 1.0 || !r.min.is_finite() {
            return;
        }
        let side = side.round();
        let Some(tex) = self.texture(p.ctx(), side.min(WINDOW_PX as f32) as u32) else {
            return;
        };
        let min = (r.center().to_vec2() * ppp - vec2(side, side) * 0.5).round() / ppp;
        p.image(
            tex.id(),
            Rect::from_min_size(min.to_pos2(), vec2(side, side) / ppp),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }

    /// The logo's texture at `px` pixels, kept for the frames after.
    fn texture(self, ctx: &egui::Context, px: u32) -> Option<egui::TextureHandle> {
        let id = Id::unique(("bicraft-logo", self, px));
        if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
            return Some(t);
        }
        let pm = self.pixmap(px)?;
        let img =
            egui::ColorImage::from_rgba_premultiplied([pm.width() as usize, pm.height() as usize], pm.data());
        let t = ctx.load_texture(
            format!("bicraft-logo-{}-{px}", self.name()),
            img,
            egui::TextureOptions::LINEAR,
        );
        ctx.data_mut(|d| d.insert_temp(id, t.clone()));
        Some(t)
    }
}

/// `from` made smaller, `px` pixels square: each pixel is the mean of those it covers.
fn shrink(from: &Pixmap, px: u32) -> Option<Pixmap> {
    // the pixels a new one covers along a side, with the share of each
    let covered = |i: u32, side: u32| -> Vec<(u32, f32)> {
        let step = side as f32 / px as f32;
        let (a, b) = (i as f32 * step, (i + 1) as f32 * step);
        (a as u32..(b.ceil() as u32).min(side))
            .map(|s| (s, (b.min(s as f32 + 1.0) - a.max(s as f32)).max(0.0) / step))
            .collect()
    };
    let columns: Vec<_> = (0..px).map(|x| covered(x, from.width())).collect();
    let mut to = Pixmap::new(px, px)?;
    let mut out = to.pixels_mut().iter_mut();
    for y in 0..px {
        let rows = covered(y, from.height());
        for column in &columns {
            let mut sum = [0.0f32; 4];
            for (sy, h) in &rows {
                for (sx, w) in column {
                    let Some(c) = from.pixel(*sx, *sy) else { continue };
                    for (s, v) in sum.iter_mut().zip([c.red(), c.green(), c.blue(), c.alpha()]) {
                        *s += f32::from(v) * w * h;
                    }
                }
            }
            let [r, g, b, a] = sum.map(|v| v.round() as u8);
            // (premultiplied: no channel above the alpha)
            if let (Some(p), Some(c)) = (
                out.next(),
                PremultipliedColorU8::from_rgba(r.min(a), g.min(a), b.min(a), a),
            ) {
                *p = c;
            }
        }
    }
    Some(to)
}

fn current_id() -> Id {
    Id::unique("bicraft-logo-chosen")
}

/// The style drawn in `ctx`'s window.
pub fn current(ctx: &egui::Context) -> Logo {
    ctx.data(|d| d.get_temp(current_id())).unwrap_or_default()
}

/// Draws `logo` in `ctx`'s window from now on.
pub fn choose(ctx: &egui::Context, logo: Logo) {
    ctx.data_mut(|d| d.insert_temp(current_id(), logo));
}

/// The size to give a window's icon at. On Windows, winit sets the title bar's icon alone
/// (16 points), which the system scales badly: it gets its exact size.
pub(crate) fn window_px(ctx: &egui::Context) -> u32 {
    if cfg!(windows) {
        let scale = ctx.native_pixels_per_point().unwrap_or(1.0).clamp(1.0, 8.0);
        return (16.0 * scale).round() as u32;
    }
    WINDOW_PX
}

/// Gives `ctx`'s window its icon while the app runs.
pub(crate) fn set_window_icon(ctx: &egui::Context, logo: Logo, px: u32) {
    if let Some(icon) = logo.window_icon(px) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Icon(Some(Arc::new(icon))));
    }
}

/// A choice's size, and its picture's.
const TILE: egui::Vec2 = vec2(104.0, 84.0);
const PICTURE: f32 = 48.0;

/// The styles as pictures over their names, one chosen: a group of radio buttons, which Tab and
/// the arrow keys go through. Gives the chosen one's response, and the style picked.
pub fn picker(ui: &mut Ui, label: &str, chosen: Logo, l: Lang) -> (Option<Response>, Option<Logo>) {
    let mut picked = None;
    let mut on = None;
    let group = ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for logo in Logo::ALL {
            let r = choice(ui, logo, logo == chosen, l);
            if r.clicked() && logo != chosen {
                picked = Some(logo);
            }
            if logo == chosen {
                on = Some(r);
            }
        }
    });
    ui.ctx().accesskit_node_builder(group.response.id, |n| {
        n.set_role(egui::accesskit::Role::RadioGroup);
        n.set_label(label);
    });
    (on, picked)
}

fn choice(ui: &mut Ui, logo: Logo, on: bool, l: Lang) -> Response {
    let t = Tokens::get(ui.ctx());
    let (rect, r) = ui.allocate_exact_size(TILE, Sense::click());
    let label = logo.label(l);
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, label));
    let p = ui.painter();
    if on {
        p.rect_filled(rect, 6.0, t.selected);
    } else if r.hovered() {
        p.rect_filled(rect, 6.0, t.hover);
    }
    // the chosen one has a frame and its name in semibold; the focused one the focus ring
    if r.has_focus() || on {
        let colour = if r.has_focus() { t.focus } else { t.ring };
        p.rect_stroke(rect, 6.0, Stroke::new(2.0, colour), egui::StrokeKind::Inside);
    }
    logo.paint(
        p,
        Rect::from_center_size(
            pos2(rect.center().x, rect.min.y + 8.0 + PICTURE * 0.5),
            vec2(PICTURE, PICTURE),
        ),
    );
    let font = if on { theme::bold(12.0) } else { theme::font(12.0) };
    let mut name = egui::text::LayoutJob::simple_singleline(label.to_owned(), font, t.text);
    name.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 8.0);
    let name = p.layout_job(name);
    p.galley(
        pos2(
            rect.center().x - name.size().x * 0.5,
            rect.max.y - 5.0 - name.size().y,
        ),
        name,
        t.text,
    );
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every style has both pictures, each its own; at 24 pixels and less the plainer one is
    /// drawn (the main logo then has no amber frame along its edge).
    #[test]
    fn every_style_is_drawn_at_every_size() {
        for (i, a) in Logo::ALL.iter().enumerate() {
            for px in [8, 16, 24, 25, 48, 100, WINDOW_PX] {
                let pm = a.pixmap(px).unwrap();
                assert_eq!((pm.width(), pm.height()), (px, px), "{a:?}");
                assert!(pm.pixels().iter().any(|p| p.alpha() == 255), "{a:?} at {px}");
                for b in &Logo::ALL[..i] {
                    assert!(
                        px == 1 || b.pixmap(px).unwrap().data() != pm.data(),
                        "{a:?}, {b:?} at {px}"
                    );
                }
            }
        }
        let amber = |px: u32| {
            let pm = Logo::Modern.pixmap(px).unwrap();
            (0..px / 8).any(|x| {
                pm.pixel(x, px / 2)
                    .is_some_and(|c| c.red() > 160 && c.blue() < 120)
            })
        };
        assert!(!amber(16) && !amber(24) && amber(25) && amber(48));
    }

    #[test]
    fn shrinking_keeps_the_mean() {
        let mut from = Pixmap::new(6, 6).unwrap();
        for (i, p) in from.pixels_mut().iter_mut().enumerate() {
            let v = if (i / 6 + i % 6) % 2 == 0 { 200 } else { 0 };
            *p = PremultipliedColorU8::from_rgba(v, 0, 0, 200).unwrap();
        }
        // three by three: every new pixel covers two black and two red ones
        for p in shrink(&from, 3).unwrap().pixels() {
            assert_eq!((p.red(), p.green(), p.alpha()), (100, 0, 200));
        }
    }

    /// The pages the viewer serves hold the main logo as their icon at three sizes, the plainer
    /// drawing for the smallest, and page.html its drawing beside its name.
    /// `BICRAFT_BLESS=1` writes the icons again.
    #[test]
    fn the_pages_have_the_main_logo() {
        let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let decode = |line: &str| {
            let b64 = line.split_once("base64,")?.1.split_once('"')?.0;
            Pixmap::decode_png(&bicraft_env::encode::unbase64(b64)?).ok()
        };
        for page in ["page.html", "webui/app.html"] {
            let path = here.join("../view/src").join(page);
            let text = std::fs::read_to_string(&path).unwrap();
            let wanted: Vec<String> = [16, 32, 256]
                .iter()
                .map(|px| {
                    let (url, side) = Logo::Modern.data_url(*px).unwrap();
                    format!(r#"<link rel="icon" type="image/png" sizes="{side}x{side}" href="{url}">"#)
                })
                .collect();
            let icon = |l: &&str| l.starts_with(r#"<link rel="icon""#);
            if bicraft_env::var_os("BICRAFT_BLESS").is_some() {
                let first = text.lines().position(|l| icon(&l)).unwrap();
                let mut lines: Vec<&str> = text.lines().filter(|l| !icon(l)).collect();
                lines.splice(first..first, wanted.iter().map(String::as_str));
                std::fs::write(&path, lines.join("\n") + "\n").unwrap();
                continue;
            }
            let have: Vec<&str> = text.lines().filter(icon).collect();
            assert_eq!(have.len(), wanted.len(), "{page}");
            for (a, b) in have.iter().zip(&wanted) {
                assert_eq!(a.split("href").next(), b.split("href").next(), "{page}");
                let (a, b) = (decode(a).unwrap(), decode(b).unwrap());
                assert_eq!((a.width(), a.height()), (b.width(), b.height()), "{page}");
                // (a processor may round a channel the other way)
                let near = a.data().iter().zip(b.data()).all(|(a, b)| a.abs_diff(*b) <= 2);
                assert!(near, "{page}: BICRAFT_BLESS=1 writes its icons again");
            }
        }
        let small = std::fs::read_to_string(here.join("../../assets/logo/bicraft-icon-small.svg")).unwrap();
        let page = std::fs::read_to_string(here.join("../view/src/page.html")).unwrap();
        let shapes = small.lines().filter(|l| l.starts_with("<rect"));
        assert_eq!(shapes.clone().count(), 4);
        for shape in shapes {
            assert!(page.contains(shape), "page.html: {shape}");
        }
    }
}
