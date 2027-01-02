//! An image of one's own as a fill and as a ground (docs/formats/visual-identity.md "An image of one's
//! own"): its tile, how it repeats (side by side, each row moved by half, mirrored so that the edges
//! meet, once), in its own colours or as a stencil in one colour. A layout says how the image is laid
//! ([`Pic`]); this draws it, and makes the picture of a whole page ([`mosaic`]). The TypeScript twin is
//! `crates/engine/src/visual_runtime/pictures.ts`, whose tiles are SVG patterns.
//!
//! Role: render visual png

use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};
use tiny_skia::{Path, Pixmap, PremultipliedColorU8, Transform};

use crate::canvas::{Canvas, Rgb};
use crate::identity::Identity;
use crate::imgs;
use crate::look::Look;
use crate::spec::r2;

/// The longer side of an image at 100 %, in pixels: a smaller one keeps its own size.
const WHOLE: f64 = 64.0;
/// The least and the largest side of a tile, in pixels.
const LEAST: f64 = 4.0;
const MOST: f64 = 2_000.0;
/// Most pixels of a cell drawn beforehand; a larger one is drawn smaller and stretched.
const MAX_CELL: f64 = 8_000_000.0;
/// The least side of what repeats in a PDF: small tiles are put together, so that readers have few edges
/// to join.
const PDF_CELL: f64 = 256.0;
/// Most pixels of the images and cells kept from one drawing to the next.
const MAX_KEPT: usize = 24_000_000;

/// An image a visual's identity names: what a layout needs to know of it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Known {
    /// Its asset in the snapshot (empty in a layout alone).
    pub id: String,
    pub w: f64,
    pub h: f64,
    /// It has no transparency: as a stencil its dark parts are drawn, else what is not transparent.
    pub opaque: bool,
}

impl Known {
    /// The images of an identity's `images`, `{name: {id?, w, h, opaque}}`.
    pub(crate) fn all(v: Option<&Value>) -> Map<String, Value> {
        let mut out = Map::new();
        for (name, x) in v.and_then(Value::as_object).into_iter().flatten().take(16) {
            let Some(k) = Known::of(x) else { continue };
            let mut o = json!({"w": k.w, "h": k.h, "opaque": k.opaque});
            if !k.id.is_empty() {
                o["id"] = json!(k.id);
            }
            out.insert(name.clone(), o);
        }
        out
    }

    pub(crate) fn of(x: &Value) -> Option<Known> {
        let side = |k: &str| x.get(k)?.as_f64().filter(|n| (1.0..=20_000.0).contains(n));
        Some(Known {
            id: x.get("id").and_then(Value::as_str).unwrap_or("").to_string(),
            w: side("w")?,
            h: side("h")?,
            opaque: x.get("opaque").and_then(Value::as_bool) == Some(true),
        })
    }
}

/// How an image is laid.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pic {
    pub name: String,
    pub image: Known,
    /// The drawing of an icon on the 24-unit grid, in place of an image (empty: none).
    pub art: Arc<str>,
    /// It is a small motif over the mark's own colour (`crate::motif`).
    pub motif: bool,
    /// The tile's size; of an image drawn once, the share of the size that fits, for both.
    pub w: f64,
    pub h: f64,
    /// `side`, `bricks`, `mirror`, `whole` or `cover`.
    pub repeat: String,
    pub gap: f64,
    /// The space between two rows.
    pub gap_y: f64,
    /// Degrees, clockwise.
    pub turn: f64,
    /// The colour of the stencil (empty: the image's own colours).
    pub ink: String,
    /// What is under it (empty: see-through).
    pub back: String,
    pub opacity: f64,
    /// The box it starts from, when it is not the shape's own.
    pub from: Option<[f64; 4]>,
}

fn whole(n: f64) -> f64 {
    (n + 0.5).floor()
}

/// The images that the marks or the ground of `k` ask for and its report does not hold: those of a visual copied to
/// another report by a program that leaves them behind (pictures.ts `missingImages`).
pub(crate) fn missing(k: &Look) -> Vec<String> {
    let Some(id) = &k.id else { return Vec::new() };
    let marks: &[&str] = if id.text("fills", "kind") == "image" {
        &["image1", "image2", "image3", "image4"]
    } else {
        &[]
    };
    let names = marks
        .iter()
        .map(|key| ("fills", *key))
        .chain([("ground", "image")]);
    let mut out: Vec<String> = Vec::new();
    for name in names.map(|(s, key)| id.text(s, key)) {
        if !name.is_empty() && id.get("images", name).is_none() && !out.iter().any(|n| n == name) {
            out.push(name.to_string());
        }
    }
    out
}

/// What is said of [`missing`].
pub(crate) const MISSING: &str = "Images not in this report: {0}";

impl Pic {
    fn once(&self) -> bool {
        matches!(self.repeat.as_str(), "whole" | "cover")
    }

    /// The image `name` as the settings of `section` lay it, over `back`, as a stencil in `ink` where they
    /// ask one; `None` for an image the report does not hold.
    pub(crate) fn of(id: &Identity, section: &str, name: &str, ink: &str, back: &str) -> Option<Pic> {
        let image = Known::of(id.get("images", name)?)?;
        let num = |key: &str| id.num(section, key);
        let repeat = match id.text(section, "imageRepeat") {
            "" => "side",
            r => r,
        };
        let points = id.text(section, "imageUnit") == "points";
        let gap = whole(num("imageGap").unwrap_or(0.0));
        let (w, h) = if matches!(repeat, "whole" | "cover") {
            // (points say the size of a tile: an image drawn once has the shape's)
            let share = num("imageSize").filter(|_| !points).unwrap_or(100.0) / 100.0;
            (r2(share), r2(share))
        } else {
            let k = match num("imageSize") {
                Some(n) if points => n * 4.0 / 3.0 / image.w,
                n => (WHOLE / image.w.max(image.h)).min(1.0) * n.unwrap_or(100.0) / 100.0,
            };
            let side = |n: f64| whole((n * k).clamp(LEAST, MOST));
            let (mut w, h) = (side(image.w), side(image.h));
            // half a tile is a whole number of pixels
            if repeat == "bricks" && (w + gap) % 2.0 != 0.0 {
                w += 1.0;
            }
            (w, h)
        };
        let gap = if matches!(repeat, "whole" | "cover") {
            0.0
        } else {
            gap
        };
        Some(Pic {
            name: name.to_string(),
            image,
            w,
            h,
            repeat: repeat.to_string(),
            gap,
            gap_y: gap,
            turn: num("imageTurn").unwrap_or(0.0),
            ink: if id.text(section, "imageInk") == "mark" {
                ink.to_string()
            } else {
                String::new()
            },
            back: back.to_string(),
            opacity: r2(num("imageOpacity").unwrap_or(100.0) / 100.0),
            ..Pic::default()
        })
    }

    /// The image `name` whole, once and in its own colours: an icon beside a value.
    pub(crate) fn icon(id: &Identity, name: &str) -> Option<Pic> {
        Some(Pic {
            name: name.to_string(),
            image: Known::of(id.get("images", name)?)?,
            w: 1.0,
            h: 1.0,
            repeat: "whole".into(),
            opacity: 1.0,
            ..Pic::default()
        })
    }

    /// The same drawn once over the whole of a small shape: a legend's swatch.
    pub(crate) fn sample(mut self) -> Pic {
        (self.w, self.h, self.gap, self.gap_y) = (1.0, 1.0, 0.0, 0.0);
        self.repeat = "cover".into();
        self.from = None;
        self
    }

    /// The golden tests' form.
    pub(crate) fn json(&self) -> Value {
        let mut o = json!({
            "name": self.name, "w": self.w, "h": self.h, "r": self.repeat, "g": self.gap, "a": self.turn,
            "ink": self.ink, "back": self.back, "o": self.opacity,
        });
        if self.gap_y != self.gap {
            o["gy"] = json!(self.gap_y);
        }
        if let Some(b) = self.from {
            o["from"] = json!(b);
        }
        o
    }

    /// Its cell in a shape whose box is `b` (left, top, width, height), and where the cell stands.
    fn laid(&self, b: [f64; 4]) -> Laid {
        let [x, y, bw, bh] = self.from.unwrap_or(b);
        let (iw, ih) = (self.image.w.max(1.0), self.image.h.max(1.0));
        if !self.once() {
            let (w, h) = (self.w + self.gap, self.h + self.gap_y);
            let (cw, ch) = match self.repeat.as_str() {
                "bricks" => (w, 2.0 * h),
                "mirror" => (2.0 * w, 2.0 * h),
                _ => (w, h),
            };
            return Laid {
                tile: (self.w, self.h),
                cell: (cw, ch),
                // from the foot, where most shapes stand; from the top of the visual or the page
                pivot: (x, if self.from.is_some() { y } else { y + bh }),
                corner: (0.0, 0.0),
            };
        }
        // turned, it still fills the shape, or still holds in it
        let (sin, cos) = self.turn.to_radians().sin_cos();
        let turned = |w: f64, h: f64| (w * cos.abs() + h * sin.abs(), w * sin.abs() + h * cos.abs());
        let fit = if self.repeat == "cover" {
            let (rw, rh) = turned(bw, bh);
            (rw / iw).max(rh / ih) * self.w.max(1.0)
        } else {
            let (rw, rh) = turned(iw, ih);
            (bw / rw).min(bh / rh) * self.w
        };
        let (w, h) = ((iw * fit).max(1.0), (ih * fit).max(1.0));
        // the cell holds the shape however it is turned: nothing is seen twice
        let (sw, sh) = if self.turn == 0.0 {
            (bw, bh)
        } else {
            (bw.hypot(bh), bw.hypot(bh))
        };
        let (cw, ch) = (w.max(sw), h.max(sh));
        Laid {
            tile: (w, h),
            cell: (cw, ch),
            pivot: (x + bw / 2.0, y + bh / 2.0),
            corner: (-cw / 2.0, -ch / 2.0),
        }
    }
}

/// Where a cell stands: turned about `pivot`, its corner at `corner` from it.
struct Laid {
    tile: (f64, f64),
    cell: (f64, f64),
    pivot: (f64, f64),
    corner: (f64, f64),
}

// ---------------------------------------------------------------------------------------------
// Pixels
// ---------------------------------------------------------------------------------------------

/// `img` at `w` × `h` pixels: each the mean of those it covers, or between the nearest when there are
/// fewer of them.
fn resized(img: &Pixmap, w: u32, h: u32) -> Option<Pixmap> {
    if (img.width(), img.height()) == (w, h) {
        return Some(img.clone());
    }
    // the pixels of the source one of the target takes, with their weights
    let shares = |from: u32, to: u32| -> Vec<Vec<(usize, f32)>> {
        let k = f64::from(from) / f64::from(to.max(1));
        let last = from.saturating_sub(1);
        (0..to)
            .map(|i| {
                if k <= 1.0 {
                    let c = ((f64::from(i) + 0.5) * k - 0.5).clamp(0.0, f64::from(last));
                    let t = (c - c.floor()) as f32;
                    let a = c.floor() as u32;
                    return vec![(a as usize, 1.0 - t), (a.saturating_add(1).min(last) as usize, t)];
                }
                let (a, b) = (f64::from(i) * k, f64::from(i + 1) * k);
                let ends = a.floor() as u32..(b.ceil() as u32).min(from);
                ends.map(|p| {
                    let on = (f64::from(p) + 1.0).min(b) - f64::from(p).max(a);
                    (p as usize, (on / k).max(0.0) as f32)
                })
                .collect()
            })
            .collect()
    };
    let (across, down) = (shares(img.width(), w), shares(img.height(), h));
    let (src, wide) = (img.pixels(), img.width() as usize);
    let mut rows: Vec<[f32; 4]> = Vec::with_capacity(img.height() as usize * w as usize);
    for line in src.chunks_exact(wide.max(1)) {
        rows.extend(across.iter().map(|l| {
            let mut sum = [0f32; 4];
            for (at, part) in l {
                if let Some(p) = line.get(*at) {
                    for (s, v) in sum.iter_mut().zip([p.red(), p.green(), p.blue(), p.alpha()]) {
                        *s += f32::from(v) * part;
                    }
                }
            }
            sum
        }));
    }
    let mut out = Pixmap::new(w, h)?;
    let lines = out.pixels_mut().chunks_exact_mut(w.max(1) as usize);
    for (line, l) in lines.zip(&down) {
        for (x, dst) in line.iter_mut().enumerate() {
            let mut sum = [0f32; 4];
            for (at, part) in l {
                if let Some(p) = rows.get(at * w as usize + x) {
                    for (s, v) in sum.iter_mut().zip(p) {
                        *s += v * part;
                    }
                }
            }
            let [r, g, b, a] = sum.map(|s| (s + 0.5).clamp(0.0, 255.0) as u8);
            *dst = PremultipliedColorU8::from_rgba(r.min(a), g.min(a), b.min(a), a).unwrap_or(*dst);
        }
    }
    Some(out)
}

/// `img` as a stencil in `ink`: what is not transparent, or, in an image without transparency, what is dark.
fn stencil(img: &mut Pixmap, ink: Rgb, opaque: bool) {
    for p in img.pixels_mut() {
        let part = if opaque {
            let c = p.demultiply();
            255.0 - 0.2126 * f32::from(c.red()) - 0.7152 * f32::from(c.green()) - 0.0722 * f32::from(c.blue())
        } else {
            f32::from(p.alpha())
        };
        let a = (part + 0.5).clamp(0.0, 255.0) as u8;
        let on = |c: u8| ((f32::from(c) * f32::from(a) / 255.0 + 0.5) as u8).min(a);
        *p = PremultipliedColorU8::from_rgba(on(ink.0), on(ink.1), on(ink.2), a).unwrap_or(*p);
    }
}

/// `img` seen at opacity `part`. The opacity is in the pixels, not in what paints them: tiny-skia forgets that
/// of a pattern on the softened edge of a shape, which then had specks as strong as the image.
fn faded(mut img: Pixmap, part: f64) -> Pixmap {
    if part < 1.0 {
        for p in img.pixels_mut() {
            let on = |c: u8| (f64::from(c) * part.max(0.0) + 0.5) as u8;
            let a = on(p.alpha());
            let c = [p.red(), p.green(), p.blue()].map(|c| on(c).min(a));
            *p = PremultipliedColorU8::from_rgba(c[0], c[1], c[2], a).unwrap_or(*p);
        }
    }
    img
}

/// Copies `tile` on `to` with its corner at (`x`, `y`), mirrored across or down when asked, coming in again
/// on the other side of the cell.
fn set(to: &mut Pixmap, tile: &Pixmap, (x, y): (u32, u32), (across, down): (bool, bool)) {
    let (w, h, tw, th) = (to.width(), to.height(), tile.width(), tile.height());
    let src = tile.pixels();
    let dst = to.pixels_mut();
    for j in 0..th {
        let sy = if down { th - 1 - j } else { j };
        let ty = (y + j) % h.max(1);
        for i in 0..tw {
            let sx = if across { tw - 1 - i } else { i };
            let tx = (x + i) % w.max(1);
            let (from, at) = (
                sy as usize * tw as usize + sx as usize,
                ty as usize * w as usize + tx as usize,
            );
            if let (Some(s), Some(d)) = (src.get(from), dst.get_mut(at)) {
                *d = *s;
            }
        }
    }
}

/// The icon `art` in `ink`, `w` by `h` pixels.
fn icon(art: &str, ink: Rgb, w: u32, h: u32) -> Option<Pixmap> {
    let mut out = Pixmap::new(w, h)?;
    let scale = w.min(h) as f32 / 24.0;
    let path = crate::value_icons::path_of(art, 0.0, 0.0, scale)?;
    let line = tiny_skia::Stroke {
        width: 2.0 * scale,
        line_cap: tiny_skia::LineCap::Round,
        line_join: tiny_skia::LineJoin::Round,
        ..tiny_skia::Stroke::default()
    };
    out.stroke_path(&path, &ink.paint_raw(1.0), &line, Transform::identity(), None);
    Some(out)
}

/// The cell of `p` laid as `l`, `s` device pixels for one, `times` over; of an image drawn once, with a
/// clear line around it. `img`: its image, when it is one.
fn cell(p: &Pic, l: &Laid, img: Option<&Pixmap>, s: f64, times: (u32, u32)) -> Option<Pixmap> {
    let at = |n: f64| whole((n * s).clamp(0.0, 8_192.0)) as u32;
    let px = |n: f64| at(n).max(1);
    let ink = Rgb::parse(&p.ink);
    let sized = |w: u32, h: u32| {
        if !p.art.is_empty() {
            return icon(&p.art, ink?, w, h);
        }
        let mut t = resized(img?, w, h)?;
        if let Some(ink) = ink {
            stencil(&mut t, ink, p.image.opaque);
        }
        Some(t)
    };
    let (cw, ch) = (px(l.cell.0), px(l.cell.1));
    if p.once() {
        let tile = sized(px(l.tile.0), px(l.tile.1))?;
        let mut out = Pixmap::new(cw + 2, ch + 2)?;
        let middle = |c: u32, t: u32| c.saturating_sub(t) / 2 + 1;
        let corner = (middle(cw, tile.width()), middle(ch, tile.height()));
        set(&mut out, &tile, corner, (false, false));
        return Some(out);
    }
    let mut one = Pixmap::new(cw, ch)?;
    let (stepx, stepy) = (p.w + p.gap, p.h + p.gap_y);
    let half = (whole(p.gap / 2.0), whole(p.gap_y / 2.0));
    let places: &[(f64, f64, bool, bool)] = &match p.repeat.as_str() {
        "bricks" => vec![(0.0, 0.0, false, false), (stepx / 2.0, stepy, false, false)],
        "mirror" => vec![
            (0.0, 0.0, false, false),
            (stepx, 0.0, true, false),
            (0.0, stepy, false, true),
            (stepx, stepy, true, true),
        ],
        _ => vec![(0.0, 0.0, false, false)],
    };
    for (x, y, across, down) in places {
        // each ends on the pixel the next one starts on, whatever the scale
        let (x, y) = (x + half.0, y + half.1);
        let (x0, y0) = (at(x), at(y));
        let end = |n: f64, cell: f64, side: u32| {
            if n > cell {
                side.saturating_add(at(n - cell))
            } else {
                at(n)
            }
        };
        let tile = sized(
            end(x + p.w, l.cell.0, cw).saturating_sub(x0).max(1),
            end(y + p.h, l.cell.1, ch).saturating_sub(y0).max(1),
        )?;
        set(&mut one, &tile, (x0, y0), (*across, *down));
    }
    if times == (1, 1) {
        return Some(one);
    }
    let mut out = Pixmap::new(cw.checked_mul(times.0)?, ch.checked_mul(times.1)?)?;
    for j in 0..times.1 {
        for i in 0..times.0 {
            set(&mut out, &one, (i * cw, j * ch), (false, false));
        }
    }
    Some(out)
}

/// What is kept from one drawing to the next, the last used at the end: 500 bars take one cell, and a
/// window draws the same images many times a second.
static KEPT: Mutex<Vec<(String, Arc<Pixmap>)>> = Mutex::new(Vec::new());

fn kept(key: &str, make: impl FnOnce() -> Option<Pixmap>) -> Option<Arc<Pixmap>> {
    let size = |p: &Pixmap| p.width() as usize * p.height() as usize;
    {
        let mut l = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = l.iter().position(|x| x.0 == key) {
            let x = l.remove(i);
            let p = Arc::clone(&x.1);
            l.push(x);
            return Some(p);
        }
    }
    let made = Arc::new(make()?);
    if size(&made) <= MAX_KEPT / 2 {
        let mut l = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        l.push((key.to_string(), Arc::clone(&made)));
        let mut all: usize = l.iter().map(|x| size(&x.1)).sum();
        while all > MAX_KEPT || l.len() > 600 {
            if l.is_empty() {
                break;
            }
            all -= size(&l.remove(0).1);
        }
    }
    Some(made)
}

// ---------------------------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------------------------

/// Fills `path` with `p` at opacity `alpha`: what is under it, then the image, from `assets`. Without its
/// image the shape is filled in `plain`.
pub(crate) fn draw(
    cv: &mut Canvas,
    path: &Path,
    p: &Pic,
    plain: Rgb,
    alpha: f32,
    assets: Option<&dyn crate::Assets>,
) {
    let source = || {
        let key = format!("image {}", p.image.id);
        kept(&key, || match imgs::decode(assets?.get(&p.image.id)?)? {
            imgs::Image::Raster(p) => Some(p),
            imgs::Image::Svg(_) => None,
        })
    };
    let b = path.bounds();
    let l = p.laid([b.left(), b.top(), b.width(), b.height()].map(f64::from));
    // on paper, the image's own pixels
    let sharp = if p.art.is_empty() {
        (p.image.w / l.tile.0.max(1.0)).clamp(1.0, 4.0)
    } else {
        4.0
    };
    let s = if cv.recording() {
        sharp.max(f64::from(cv.scale))
    } else {
        f64::from(cv.scale)
    };
    let times = |side: f64| {
        if cv.recording() && !p.once() {
            (PDF_CELL / side.max(1.0)).ceil().clamp(1.0, 64.0) as u32
        } else {
            1
        }
    };
    let times = (times(l.cell.0), times(l.cell.1));
    let area = l.cell.0 * l.cell.1 * f64::from(times.0) * f64::from(times.1);
    let s = s.min((MAX_CELL / area.max(1.0)).sqrt());
    let part = p.opacity * f64::from(alpha.clamp(0.0, 1.0));
    let key = format!(
        "{}{} {:?} {:?} {} {} {} {} {s} {times:?} {part}",
        p.image.id, p.art, l.tile, l.cell, p.repeat, p.gap, p.gap_y, p.ink
    );
    let made = kept(&key, || {
        let img = if p.art.is_empty() { Some(source()?) } else { None };
        cell(p, &l, img.as_deref(), s, times).map(|c| faded(c, part))
    });
    let Some(made) = made else {
        cv.fill_path(path, plain, alpha);
        return;
    };
    if let Some(back) = Rgb::parse(&p.back) {
        cv.fill_plain(path, back, alpha);
    }
    let clear = if p.once() { 2.0 } else { 0.0 };
    let (kx, ky) = (
        l.cell.0 * f64::from(times.0) / (f64::from(made.width()) - clear).max(1.0),
        l.cell.1 * f64::from(times.1) / (f64::from(made.height()) - clear).max(1.0),
    );
    let (mut x, mut y) = (l.pivot.0 as f32, l.pivot.1 as f32);
    let corner = (l.corner.0 - clear / 2.0 * kx, l.corner.1 - clear / 2.0 * ky);
    if p.turn == 0.0 {
        // on whole pixels an image keeps its edges
        (x, y) = cv.snapped(x + corner.0 as f32, y + corner.1 as f32);
        (x, y) = (x - corner.0 as f32, y - corner.1 as f32);
    }
    let place = Transform::from_translate(x, y)
        .pre_concat(Transform::from_rotate(p.turn as f32))
        .pre_translate(corner.0 as f32, corner.1 as f32)
        .pre_scale(kx as f32, ky as f32);
    cv.fill_picture(path, &made, place, !p.once(), 1.0);
}

/// An image as the report keeps it: a PNG, and what it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub opaque: bool,
    /// The size of the image it was made from.
    pub from: (u32, u32),
}

/// The longer side a report's image keeps at most: twice a tile of 256 px.
pub const MAX_TILE_SIDE: u32 = 512;
/// The longer side kept of the image of a ground, which may be drawn once over a whole visual.
pub const MAX_GROUND_SIDE: u32 = 1_600;

/// The pixels of an image file; an SVG is drawn once, its longer side `side` pixels long. Why one is not
/// drawn is said in words.
pub(crate) fn pixels(bytes: &[u8], side: u32) -> Result<Pixmap, String> {
    let img = imgs::decode(bytes).ok_or(
        "the image cannot be read: a PNG, JPEG, WebP or SVG of at most 16 million pixels is needed (an SVG \
         without script, with at most 64 elements one within another)",
    )?;
    match img {
        imgs::Image::Raster(p) => Ok(p),
        imgs::Image::Svg(_) => {
            let (w, h) = img.size();
            let k = side as f32 / w.max(h).max(1e-3);
            let px = |n: f32| (n * k).round().clamp(1.0, side as f32) as u32;
            img.pixmap(px(w), px(h))
                .ok_or_else(|| "the SVG is too heavy to draw".into())
        }
    }
}

/// `img` as a PNG, without its transparency when it has none; nothing else of its file is kept.
fn png_of(img: &Pixmap) -> Result<(Vec<u8>, bool), String> {
    let opaque = img.pixels().iter().all(|p| p.alpha() == 255);
    let mut data = Vec::with_capacity(img.pixels().len().saturating_mul(4));
    for p in img.pixels() {
        let c = p.demultiply();
        data.extend_from_slice(&[c.red(), c.green(), c.blue()]);
        if !opaque {
            data.push(c.alpha());
        }
    }
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, img.width(), img.height());
    e.set_color(if opaque {
        png::ColorType::Rgb
    } else {
        png::ColorType::Rgba
    });
    e.set_depth(png::BitDepth::Eight);
    e.set_compression(png::Compression::High);
    e.set_filter(png::Filter::Adaptive);
    let mut w = e.write_header().map_err(|e| e.to_string())?;
    w.write_image_data(&data).map_err(|e| e.to_string())?;
    w.finish().map_err(|e| e.to_string())?;
    Ok((out, opaque))
}

/// An image file brought down to what a tile needs, at most `most` bytes as a PNG.
pub fn tile(bytes: &[u8], most: usize) -> Result<Tile, String> {
    brought_down(bytes, most, MAX_TILE_SIDE)
}

/// An image file brought down to `largest` pixels on its longer side, and to at most `most` bytes as a PNG.
pub fn brought_down(bytes: &[u8], most: usize, largest: u32) -> Result<Tile, String> {
    let img = pixels(bytes, largest)?;
    let from = (img.width(), img.height());
    let longer = from.0.max(from.1).max(1);
    if longer / from.0.min(from.1).max(1) >= 50 {
        return Err(format!(
            "the image is {} by {} pixels: a side fifty times the other makes no tile",
            from.0, from.1
        ));
    }
    let mut side = longer.min(largest);
    loop {
        let px = |n: u32| {
            (f64::from(n) * f64::from(side) / f64::from(longer))
                .round()
                .max(1.0) as u32
        };
        let small = resized(&img, px(from.0), px(from.1)).ok_or("the image has no pixels")?;
        let (png, opaque) = png_of(&small).map_err(|e| format!("the image cannot be written: {e}"))?;
        if png.len() <= most || side <= 32 {
            return Ok(Tile {
                png,
                width: small.width(),
                height: small.height(),
                opaque,
                from,
            });
        }
        // a smaller one, by what is too much
        let k = (most as f64 / png.len() as f64).sqrt().clamp(0.5, 0.95);
        side = ((f64::from(side) * k) as u32).max(32);
    }
}

/// Whether a PNG has no transparency, by its header: those this module writes say it there.
pub fn png_opaque(png: &[u8]) -> bool {
    png.get(25).is_some_and(|c| *c == 2 || *c == 0)
}

/// The picture of a ground `w` by `h` covered with an image file: laid as `settings` say (`size`, `unit`,
/// `repeat`, `gap`, `turn`, `ink`: a colour, `opacity`), as a PNG see-through where the image is not.
pub fn mosaic(bytes: &[u8], settings: &Value, w: f64, h: f64) -> Result<Vec<u8>, String> {
    let img = pixels(bytes, 2_048)?;
    let opaque = img.pixels().iter().all(|p| p.alpha() == 255);
    let mut set = Map::new();
    for (key, x) in settings.as_object().into_iter().flatten() {
        let mut c = key.chars();
        let first = c.next().map(|c| c.to_ascii_uppercase()).unwrap_or_default();
        set.insert(format!("image{first}{}", c.as_str()), x.clone());
    }
    let ink = settings.get("ink").and_then(Value::as_str).unwrap_or("");
    let ink = Rgb::parse(ink).map(|_| ink).unwrap_or("");
    set.insert(
        "imageInk".into(),
        json!(if ink.is_empty() { "own" } else { "mark" }),
    );
    let known = json!({"id": "", "w": img.width(), "h": img.height(), "opaque": opaque});
    let id = Identity::of(Some(&json!({"ground": set, "images": {"ground": known}})))
        .ok_or("internal: no setting of an image")?;
    let mut p = Pic::of(&id, "ground", "ground", ink, "").ok_or("internal: no image")?;
    p.from = Some([0.0, 0.0, w, h]);
    page_of(&p, Some(&img), w, h)
}

/// The picture of a page `w` by `h` covered with `p`, see-through where it is not; `img`: its image, when it is
/// one.
pub(crate) fn page_of(p: &Pic, img: Option<&Pixmap>, w: f64, h: f64) -> Result<Vec<u8>, String> {
    let l = p.laid([0.0, 0.0, w, h]);
    // as sharp as the image is, twice the page at most
    let sharp = img.map_or(2.0, |i| {
        (f64::from(i.width()) / l.tile.0.max(1.0)).clamp(1.0, 2.0)
    });
    let s = sharp.min((MAX_CELL / (w * h).max(1.0)).sqrt());
    let mut cv = Canvas::new(w as f32, h as f32, s as f32).ok_or("the page is too large")?;
    let made = cell(p, &l, img, s, (1, 1)).ok_or("the image is too large to lay")?;
    let page = tiny_skia::Rect::from_xywh(0.0, 0.0, w as f32, h as f32)
        .map(tiny_skia::PathBuilder::from_rect)
        .ok_or("the page has no size")?;
    let clear = if p.once() { 2.0 } else { 0.0 };
    let (kx, ky) = (
        l.cell.0 / (f64::from(made.width()) - clear).max(1.0),
        l.cell.1 / (f64::from(made.height()) - clear).max(1.0),
    );
    let place = Transform::from_translate(l.pivot.0 as f32, l.pivot.1 as f32)
        .pre_concat(Transform::from_rotate(p.turn as f32))
        .pre_translate(
            (l.corner.0 - clear / 2.0 * kx) as f32,
            (l.corner.1 - clear / 2.0 * ky) as f32,
        )
        .pre_scale(kx as f32, ky as f32);
    cv.fill_picture(&page, &Arc::new(made), place, !p.once(), p.opacity as f32);
    png_of(&cv.pm)
        .map(|x| x.0)
        .map_err(|e| format!("the picture cannot be written: {e}"))
}

#[cfg(test)]
#[path = "pictures_tests.rs"]
mod tests;
