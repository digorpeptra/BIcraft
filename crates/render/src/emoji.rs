//! The letters drawn in colours of their own: emoji. Such a glyph is shapes laid one over the other, each of
//! one colour or a gradient, told by the font's `COLR` and `CPAL` tables
//! (<https://learn.microsoft.com/typography/opentype/spec/colr>, version 0 and version 1); skrifa reads them, and
//! they are painted here on a picture of their own, at the size of the text, which the page then takes as it is.
//! A font whose emoji are bitmaps is not one of them.
//! Role: draw visual text

use std::sync::Arc;

use skrifa::color::{Brush, ColorPainter, ColorStop, CompositeMode, Extend};
use skrifa::instance::LocationRef;
use skrifa::metrics::BoundingBox;
use skrifa::{FontRef, GlyphId, MetadataProvider as _};
use tiny_skia::{
    BlendMode, Color, FillRule, GradientStop, Mask, Paint, Path, Pixmap, PixmapPaint, Point, Rect, Shader,
    SpreadMode, Transform,
};

use crate::canvas::Rgb;

/// Most pixels a side of a picture.
const MAX_SIDE: f32 = 1024.0;
/// Most of a glyph's layers and clips open at once, and most pixels its shapes cover, one over the other (each
/// point of an outline counts for [`POINT`] of them): a font may ask for any number.
const MAX_OPEN: usize = 16;
const MAX_WORK: u64 = 1 << 29;
const POINT: u64 = 64;
/// The palette entry that stands for the colour of the text.
const TEXT_COLOUR: u16 = 0xFFFF;

/// A glyph painted in its colours.
#[derive(Debug, Clone)]
pub(crate) struct Picture {
    pub img: Arc<Pixmap>,
    /// Its left edge from the pen and its top from the baseline, in its own pixels (y down).
    pub at: (f32, f32),
    /// Its pixels per em.
    pub em: f32,
}

/// Whether `c` is drawn as an emoji when nothing after it says otherwise (Unicode's `Emoji_Presentation`, 17.0).
pub(crate) fn is_emoji(c: char) -> bool {
    matches!(u32::from(c),
        0x231A..=0x231B | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x25FD..=0x25FE | 0x2614..=0x2615
        | 0x2648..=0x2653 | 0x267F | 0x2693 | 0x26A1 | 0x26AA..=0x26AB | 0x26BD..=0x26BE
        | 0x26C4..=0x26C5 | 0x26CE | 0x26D4 | 0x26EA | 0x26F2..=0x26F3 | 0x26F5 | 0x26FA | 0x26FD
        | 0x2705 | 0x270A..=0x270B | 0x2728 | 0x274C | 0x274E | 0x2753..=0x2755 | 0x2757
        | 0x2795..=0x2797 | 0x27B0 | 0x27BF | 0x2B1B..=0x2B1C | 0x2B50 | 0x2B55 | 0x1F004 | 0x1F0CF
        | 0x1F18E | 0x1F191..=0x1F19A | 0x1F1E6..=0x1F1FF | 0x1F201 | 0x1F21A | 0x1F22F
        | 0x1F232..=0x1F236 | 0x1F238..=0x1F23A | 0x1F250..=0x1F251 | 0x1F300..=0x1F320
        | 0x1F32D..=0x1F335 | 0x1F337..=0x1F37C | 0x1F37E..=0x1F393 | 0x1F3A0..=0x1F3CA
        | 0x1F3CF..=0x1F3D3 | 0x1F3E0..=0x1F3F0 | 0x1F3F4 | 0x1F3F8..=0x1F43E | 0x1F440
        | 0x1F442..=0x1F4FC | 0x1F4FF..=0x1F53D | 0x1F54B..=0x1F54E | 0x1F550..=0x1F567 | 0x1F57A
        | 0x1F595..=0x1F596 | 0x1F5A4 | 0x1F5FB..=0x1F64F | 0x1F680..=0x1F6C5 | 0x1F6CC
        | 0x1F6D0..=0x1F6D2 | 0x1F6D5..=0x1F6D8 | 0x1F6DC..=0x1F6DF | 0x1F6EB..=0x1F6EC
        | 0x1F6F4..=0x1F6FC | 0x1F7E0..=0x1F7EB | 0x1F7F0 | 0x1F90C..=0x1F93A | 0x1F93C..=0x1F945
        | 0x1F947..=0x1F9FF | 0x1FA70..=0x1FA7C | 0x1FA80..=0x1FA8A | 0x1FA8E..=0x1FAC6 | 0x1FAC8
        | 0x1FACD..=0x1FADC | 0x1FADF..=0x1FAEA | 0x1FAEF..=0x1FAF8)
}

/// Whether `c`, written before `next`, is asked for as an emoji: by itself, by the selector of emoji, or by a
/// colour of skin.
pub(crate) fn asked(c: char, next: Option<char>) -> bool {
    match next {
        Some('\u{fe0e}') => false,
        Some('\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}') => true,
        _ => is_emoji(c),
    }
}

/// Whether `face` has colours for glyph `g`. May panic on a hostile face.
pub(crate) fn has(face: &FontRef<'_>, g: u16) -> bool {
    face.color_glyphs().get(GlyphId::from(g)).is_some() && !face.color_palettes().is_empty()
}

/// Glyph `g` of `face` at about `em` pixels per em; `wide` its advance, `up` and `down` the face's ascent and
/// descent (ems), for a glyph that does not say its box; `ink` the colour of the text. `None` without colours, or
/// for a glyph that cannot be read. May panic on a hostile face.
pub(crate) fn picture(
    face: &FontRef<'_>,
    g: u16,
    em: f32,
    (wide, up, down): (f32, f32, f32),
    ink: Rgb,
) -> Option<Picture> {
    let glyph = face.color_glyphs().get(GlyphId::from(g))?;
    let palettes = face.color_palettes();
    let palette = palettes.get(0)?;
    let upem = f32::from(skrifa::raw::TableProvider::head(face).ok()?.units_per_em().max(1));
    // the box in font units, y up
    let said = glyph.bounding_box(LocationRef::default(), skrifa::instance::Size::unscaled());
    let b = said.unwrap_or(BoundingBox {
        x_min: -0.1 * upem,
        y_min: -down.max(0.3) * upem,
        x_max: (wide + 0.1) * upem,
        y_max: up.max(1.0) * upem,
    });
    let side = (b.x_max - b.x_min).max(b.y_max - b.y_min);
    if !(em.is_finite() && em > 0.0 && side.is_finite() && side > 0.0) {
        return None;
    }
    let scale = (em / upem).min((MAX_SIDE - 2.0) / side);
    let (left, top) = ((b.x_min * scale).floor(), (-b.y_max * scale).floor());
    let size = |from: f32, to: f32| ((to * scale).ceil() - from).clamp(1.0, MAX_SIDE) as u32;
    let (w, h) = (size(left, b.x_max), size(top, -b.y_min));
    let mut drawing = Drawing {
        face,
        colours: palette
            .colors()
            .iter()
            .map(|c| [c.red, c.green, c.blue, c.alpha])
            .collect(),
        ink,
        transforms: vec![Transform::from_row(scale, 0.0, 0.0, -scale, -left, -top)],
        clips: Vec::new(),
        layers: vec![(Pixmap::new(w, h)?, CompositeMode::SrcOver)],
        work: 0,
        beyond: false,
    };
    glyph.paint(LocationRef::default(), &mut drawing).ok()?;
    if drawing.beyond {
        return None;
    }
    while drawing.layers.len() > 1 {
        drawing.close();
    }
    let (img, _) = drawing.layers.pop()?;
    Some(Picture {
        img: Arc::new(img),
        at: (left, top),
        em: scale * upem,
    })
}

/// What paints a glyph, told shape after shape.
struct Drawing<'f> {
    face: &'f FontRef<'f>,
    colours: Vec<[u8; 4]>,
    ink: Rgb,
    transforms: Vec<Transform>,
    /// What is drawn into, each within the one before.
    clips: Vec<Clip>,
    layers: Vec<(Pixmap, CompositeMode)>,
    /// The pixels covered so far ([`MAX_WORK`]).
    work: u64,
    /// It asked for more than is drawn.
    beyond: bool,
}

enum Clip {
    Everything,
    /// A shape of no area, which shows nothing.
    Nothing,
    Within(Mask),
}

impl Drawing<'_> {
    fn transform(&self) -> Transform {
        self.transforms.last().copied().unwrap_or_default()
    }

    /// Something more that covers this many pixels (`None`: all of them), and whether it is drawn.
    fn more(&mut self, covers: Option<u64>) -> bool {
        let all = || {
            self.layers
                .last()
                .map(|(p, _)| u64::from(p.width()) * u64::from(p.height()))
        };
        let covers = covers.or_else(all).unwrap_or(0);
        self.work = self.work.saturating_add(covers).saturating_add(POINT);
        self.beyond |= self.work > MAX_WORK
            || self.transforms.len() > 4 * MAX_OPEN
            || self.clips.len() > MAX_OPEN
            || self.layers.len() > MAX_OPEN;
        !self.beyond
    }

    /// The pixels the box of `shape` covers, and the work of reading it.
    fn cost(&self, shape: &Path) -> Option<u64> {
        let (on, _) = self.layers.last()?;
        let all = Rect::from_xywh(0.0, 0.0, on.width() as f32, on.height() as f32)?;
        let seen = shape.bounds().transform(self.transform())?.intersect(&all);
        let covers = seen.map_or(0.0, |r| r.width() * r.height());
        Some((covers as u64).saturating_add((shape.len() as u64).saturating_mul(POINT)))
    }

    fn colour(&self, entry: u16, alpha: f32) -> Color {
        let Rgb(r, g, b) = self.ink;
        let [r, g, b, a] = if entry == TEXT_COLOUR {
            [r, g, b, 255]
        } else {
            self.colours.get(usize::from(entry)).copied().unwrap_or([0; 4])
        };
        let alpha = if alpha.is_finite() {
            alpha.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let mut c = Color::from_rgba8(r, g, b, a);
        c.apply_opacity(alpha);
        c
    }

    fn outline(&self, glyph: GlyphId) -> Option<Path> {
        let g = u16::try_from(glyph.to_u32()).ok()?;
        crate::fonts::outline_of(self.face, g)
    }

    fn clip(&mut self, shape: Option<Path>) {
        if !self.more(None) {
            return;
        }
        let at = self.transform();
        let size = self.layers.last().map(|(p, _)| (p.width(), p.height()));
        let clip = match (self.clips.last(), shape) {
            (Some(Clip::Nothing), _) | (_, None) => None,
            (Some(Clip::Within(before)), Some(s)) => {
                let mut m = before.clone();
                m.intersect_path(&s, FillRule::Winding, true, at);
                Some(m)
            }
            (_, Some(s)) => size.and_then(|(w, h)| Mask::new(w, h)).map(|mut m| {
                m.fill_path(&s, FillRule::Winding, true, at);
                m
            }),
        };
        self.clips.push(clip.map_or(Clip::Nothing, Clip::Within));
    }

    /// Fills `shape` (the whole picture without one) with `brush`, whose own place in it is `brushed`.
    fn paint(&mut self, shape: Option<&Path>, brush: &Brush<'_>, brushed: Transform) {
        let covers = shape.and_then(|s| self.cost(s));
        if !self.more(covers) {
            return;
        }
        let clip = match self.clips.last() {
            Some(Clip::Nothing) => return,
            Some(Clip::Within(m)) => Some(m),
            Some(Clip::Everything) | None => None,
        };
        let Some(shader) = self.shader(brush, brushed) else {
            return;
        };
        let paint = Paint {
            shader,
            anti_alias: true,
            ..Paint::default()
        };
        let at = self.transforms.last().copied().unwrap_or_default();
        let Some((on, _)) = self.layers.last_mut() else {
            return;
        };
        match shape {
            Some(p) => on.fill_path(p, &paint, FillRule::Winding, at, clip),
            None => {
                if let Some(all) = Rect::from_xywh(0.0, 0.0, on.width() as f32, on.height() as f32) {
                    on.fill_rect(all, &paint, Transform::identity(), clip);
                }
            }
        }
    }

    fn shader(&self, brush: &Brush<'_>, at: Transform) -> Option<Shader<'static>> {
        let point = |p: skrifa::raw::types::Point<f32>| Point::from_xy(p.x, p.y);
        let stops = |s: &[ColorStop]| -> Vec<GradientStop> {
            s.iter()
                .map(|s| GradientStop::new(s.offset, self.colour(s.palette_index, s.alpha)))
                .collect()
        };
        // (a gradient of no length shows its last colour)
        let last = |s: &[ColorStop]| {
            s.last()
                .map(|s| Shader::SolidColor(self.colour(s.palette_index, s.alpha)))
        };
        match *brush {
            Brush::Solid { palette_index, alpha } => {
                Some(Shader::SolidColor(self.colour(palette_index, alpha)))
            }
            Brush::LinearGradient {
                p0,
                p1,
                color_stops,
                extend,
            } => tiny_skia::LinearGradient::new(point(p0), point(p1), stops(color_stops), spread(extend), at)
                .or_else(|| last(color_stops)),
            Brush::RadialGradient {
                c0,
                r0,
                c1,
                r1,
                color_stops,
                extend,
            } => {
                let (from, to) = (r0.max(0.0), r1.max(0.0));
                let stops = stops(color_stops);
                tiny_skia::RadialGradient::new(point(c0), from, point(c1), to, stops, spread(extend), at)
                    .or_else(|| last(color_stops))
            }
            Brush::SweepGradient {
                c0,
                start_angle,
                end_angle,
                color_stops,
                extend,
            } => tiny_skia::SweepGradient::new(
                point(c0),
                start_angle,
                end_angle,
                stops(color_stops),
                spread(extend),
                at,
            )
            .or_else(|| last(color_stops)),
        }
    }

    /// Lays the last layer over the one before.
    fn close(&mut self) {
        if self.layers.len() < 2 {
            return;
        }
        let Some((top, mode)) = self.layers.pop() else {
            return;
        };
        if let Some((on, _)) = self.layers.last_mut() {
            let paint = PixmapPaint {
                blend_mode: blend(mode),
                ..PixmapPaint::default()
            };
            on.draw_pixmap(0, 0, top.as_ref(), &paint, Transform::identity(), None);
        }
    }
}

impl ColorPainter for Drawing<'_> {
    fn push_transform(&mut self, t: skrifa::color::Transform) {
        let t = Transform::from_row(t.xx, t.yx, t.xy, t.yy, t.dx, t.dy);
        let t = self.transform().pre_concat(t);
        if self.more(Some(0)) {
            self.transforms.push(t);
        }
    }

    fn pop_transform(&mut self) {
        if self.transforms.len() > 1 {
            self.transforms.pop();
        }
    }

    fn push_clip_glyph(&mut self, glyph: GlyphId) {
        let shape = self.outline(glyph);
        self.clip(shape);
    }

    fn push_clip_box(&mut self, b: BoundingBox) {
        let shape = Rect::from_ltrb(b.x_min, b.y_min, b.x_max, b.y_max);
        // (the glyph's own box, around the whole of it: the picture has its size)
        if self.clips.is_empty() && self.transforms.len() == 1 && self.layers.len() == 1 {
            self.clips.push(Clip::Everything);
            return;
        }
        self.clip(shape.map(tiny_skia::PathBuilder::from_rect));
    }

    fn pop_clip(&mut self) {
        self.clips.pop();
    }

    fn fill(&mut self, brush: Brush<'_>) {
        self.paint(None, &brush, self.transform());
    }

    fn fill_glyph(&mut self, glyph: GlyphId, brushed: Option<skrifa::color::Transform>, brush: Brush<'_>) {
        let Some(shape) = self.outline(glyph) else { return };
        let brushed = brushed.map(|t| Transform::from_row(t.xx, t.yx, t.xy, t.yy, t.dx, t.dy));
        self.paint(Some(&shape), &brush, brushed.unwrap_or_default());
    }

    fn push_layer(&mut self, mode: CompositeMode) {
        if !self.more(None) {
            return;
        }
        let size = self.layers.last().map(|(p, _)| (p.width(), p.height()));
        match size.and_then(|(w, h)| Pixmap::new(w, h)) {
            Some(p) => self.layers.push((p, mode)),
            None => self.beyond = true,
        }
    }

    fn pop_layer(&mut self) {
        self.close();
    }
}

fn spread(e: Extend) -> SpreadMode {
    match e {
        Extend::Repeat => SpreadMode::Repeat,
        Extend::Reflect => SpreadMode::Reflect,
        _ => SpreadMode::Pad,
    }
}

fn blend(m: CompositeMode) -> BlendMode {
    match m {
        CompositeMode::Clear => BlendMode::Clear,
        CompositeMode::Src => BlendMode::Source,
        CompositeMode::Dest => BlendMode::Destination,
        CompositeMode::DestOver => BlendMode::DestinationOver,
        CompositeMode::SrcIn => BlendMode::SourceIn,
        CompositeMode::DestIn => BlendMode::DestinationIn,
        CompositeMode::SrcOut => BlendMode::SourceOut,
        CompositeMode::DestOut => BlendMode::DestinationOut,
        CompositeMode::SrcAtop => BlendMode::SourceAtop,
        CompositeMode::DestAtop => BlendMode::DestinationAtop,
        CompositeMode::Xor => BlendMode::Xor,
        CompositeMode::Plus => BlendMode::Plus,
        CompositeMode::Screen => BlendMode::Screen,
        CompositeMode::Overlay => BlendMode::Overlay,
        CompositeMode::Darken => BlendMode::Darken,
        CompositeMode::Lighten => BlendMode::Lighten,
        CompositeMode::ColorDodge => BlendMode::ColorDodge,
        CompositeMode::ColorBurn => BlendMode::ColorBurn,
        CompositeMode::HardLight => BlendMode::HardLight,
        CompositeMode::SoftLight => BlendMode::SoftLight,
        CompositeMode::Difference => BlendMode::Difference,
        CompositeMode::Exclusion => BlendMode::Exclusion,
        CompositeMode::Multiply => BlendMode::Multiply,
        CompositeMode::HslHue => BlendMode::Hue,
        CompositeMode::HslSaturation => BlendMode::Saturation,
        CompositeMode::HslColor => BlendMode::Color,
        CompositeMode::HslLuminosity => BlendMode::Luminosity,
        _ => BlendMode::SourceOver,
    }
}
