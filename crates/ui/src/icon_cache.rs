//! The icons on screen, kept drawn from one frame to the next: a window shows a hundred and more
//! of them, each some ten shapes that [`crate::icons`] computed and egui cut into triangles again
//! at every frame. An icon that stays where it is gives the triangles of the frame before, the
//! very ones egui would make, so no pixel changes.
//! Role: cache icon

use std::collections::HashMap;
use std::sync::Arc;

use egui::epaint::{Mesh, Tessellator};
use egui::{Color32, Id, Painter, Pos2, Rect, Shape};

use crate::icons::Icon;

/// What is drawn.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum What {
    Icon(Icon),
    /// The gallery's picture of a type of visual.
    VisualType(Box<str>),
}

/// All that a drawing depends on: what, its corner, its side and the pixels per point (as bits),
/// its ink and whether it is disabled.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key {
    what: What,
    at: [u32; 4],
    ink: Color32,
    disabled: bool,
}

/// The icons drawn in this pass and in the one before.
#[derive(Clone, Default)]
struct Drawn {
    pass: u64,
    /// Each with the last pass that drew it.
    icons: HashMap<Key, (u64, Arc<[Shape]>)>,
}

impl Drawn {
    /// The first icon of a pass forgets those the pass before did not draw (a pane scrolled, a
    /// ribbon tab left).
    fn begin(&mut self, pass: u64) {
        if self.pass != pass {
            let before = self.pass;
            self.icons.retain(|_, (used, _)| *used == before);
            self.pass = pass;
        }
    }
}

/// Paints `what`, `size` points a side with its corner at `origin`: the shapes `draw` gives, or
/// what they gave in the frame before.
pub(crate) fn paint(
    painter: &Painter,
    what: What,
    origin: Pos2,
    size: f32,
    ink: Color32,
    disabled: bool,
    draw: impl FnOnce() -> Vec<Shape>,
) {
    if !painter.is_visible() {
        return;
    }
    // a fading painter tints the shapes themselves; a place out of the numbers is cut by no one
    if painter.opacity() < 1.0 || !origin.is_finite() {
        painter.extend(draw());
        return;
    }
    let ctx = painter.ctx();
    let ppp = ctx.pixels_per_point();
    let key = Key {
        what,
        at: [origin.x, origin.y, size, ppp].map(f32::to_bits),
        ink,
        disabled,
    };
    let pass = ctx.cumulative_pass_nr();
    let id = Id::unique("bicraft-drawn-icons");
    let known = ctx.data_mut(|d| {
        let drawn = d.get_temp_mut_or_default::<Drawn>(id);
        drawn.begin(pass);
        let (used, shapes) = drawn.icons.get_mut(&key)?;
        *used = pass;
        Some(Arc::clone(shapes))
    });
    let shapes = known.unwrap_or_else(|| {
        let options = ctx.options(|o| o.tessellation_options);
        let shapes: Arc<[Shape]> =
            cut(draw(), &mut Tessellator::new(ppp, options, [1, 1], Vec::new())).into();
        ctx.data_mut(|d| {
            let drawn = d.get_temp_mut_or_default::<Drawn>(id);
            drawn.icons.insert(key, (pass, Arc::clone(&shapes)));
        });
        shapes
    });
    painter.extend(shapes.iter().cloned());
}

/// `shapes` with those next to each other cut into triangles, in one mesh. A filled circle stays a
/// circle: egui may take it from the font texture, whose size changes.
fn cut(shapes: Vec<Shape>, tessellator: &mut Tessellator) -> Vec<Shape> {
    tessellator.set_clip_rect(Rect::EVERYTHING);
    let mut out = Vec::new();
    let mut mesh = Mesh::default();
    for s in shapes {
        let plain = match &s {
            Shape::Path(_) | Shape::Rect(_) | Shape::Mesh(_) | Shape::LineSegment { .. } => true,
            Shape::Circle(c) => c.fill == Color32::TRANSPARENT,
            _ => false,
        };
        if plain {
            tessellator.tessellate_shape(s, &mut mesh);
            continue;
        }
        if !mesh.is_empty() {
            out.push(Shape::mesh(std::mem::take(&mut mesh)));
        }
        out.push(s);
    }
    if !mesh.is_empty() {
        out.push(Shape::mesh(mesh));
    }
    out
}

#[cfg(test)]
mod tests {
    use egui::epaint::{ClippedPrimitive, Primitive, Vertex};
    use egui::{RawInput, vec2};

    use super::*;
    use crate::icons;

    const TYPES: [&str; 4] = ["card", "pieChart", "map", "noSuchType"];

    /// A frame of `ctx`, at `ppp` pixels a point, painted by `add`: its shapes.
    fn frame(ctx: &egui::Context, ppp: f32, add: impl Fn(&Painter)) -> Vec<egui::epaint::ClippedShape> {
        let mut input = RawInput::default();
        if let Some(v) = input.viewports.get_mut(&egui::ViewportId::ROOT) {
            v.native_pixels_per_point = Some(ppp);
        }
        let mut out = ctx.run_ui(input, |ui| add(ui.painter()));
        out.textures_delta.clear();
        out.shapes
    }

    fn triangles(prims: &[ClippedPrimitive]) -> Vec<Vertex> {
        let mut all = Vec::new();
        for p in prims {
            if let Primitive::Mesh(m) = &p.primitive {
                all.extend(m.indices.iter().map(|i| m.vertices[*i as usize]));
            }
        }
        all
    }

    /// Every icon and picture gives the GPU the triangles its plain shapes give, to the bit, on the
    /// frame that draws it first and on the next one.
    #[test]
    fn a_kept_icon_is_the_icon_drawn_afresh() {
        for ppp in [1.0, 1.5] {
            let ctx = egui::Context::default();
            for (k, disabled) in [(0, false), (1, true)] {
                let ink = Color32::from_rgb(0x24, 0x30 + k, 0x24);
                let at = |i: usize| {
                    let (x, y) = ((i % 20) as f32, (i / 20) as f32);
                    Rect::from_min_size(egui::pos2(3.3 + x * 30.1, 5.7 + y * 30.0), vec2(20.0, 20.0))
                };
                let kept = |p: &Painter| {
                    for (i, icon) in Icon::ALL.iter().enumerate() {
                        icons::paint(p, at(i), *icon, ink, disabled);
                    }
                    for (i, ty) in TYPES.iter().enumerate() {
                        icons::paint_visual_type(p, at(Icon::ALL.len() + i), ty, ink, disabled);
                    }
                };
                let afresh = |p: &Painter| {
                    for (i, icon) in Icon::ALL.iter().enumerate() {
                        icons::paint_afresh(p, at(i), *icon, ink, disabled);
                    }
                    for (i, ty) in TYPES.iter().enumerate() {
                        icons::paint_visual_type_afresh(p, at(Icon::ALL.len() + i), ty, ink, disabled);
                    }
                };
                let want = frame(&ctx, ppp, afresh);
                let want = triangles(&ctx.tessellate(want, ppp));
                assert!(want.len() > 10_000);
                for n in 0..2 {
                    let shapes = frame(&ctx, ppp, kept);
                    let got = triangles(&ctx.tessellate(shapes, ppp));
                    assert!(got == want, "{ppp} pixels a point, frame {n}: other triangles");
                }
            }
        }
    }

    fn kept(ctx: &egui::Context) -> usize {
        ctx.data_mut(|d| {
            d.get_temp_mut_or_default::<Drawn>(Id::unique("bicraft-drawn-icons"))
                .icons
                .len()
        })
    }

    /// An icon is drawn once for as long as it stays, and one that moves away or goes is forgotten.
    #[test]
    fn icons_are_kept_while_they_are_on_screen() {
        let ctx = egui::Context::default();
        let drawn = std::cell::Cell::new(0);
        let icon = |p: &Painter, x: f32| {
            paint(
                p,
                What::Icon(Icon::Home),
                Pos2::new(x, 0.0),
                20.0,
                Color32::RED,
                false,
                || {
                    drawn.set(drawn.get() + 1);
                    vec![Shape::rect_filled(
                        Rect::from_min_size(Pos2::new(x, 0.0), vec2(9.0, 9.0)),
                        0.0,
                        Color32::RED,
                    )]
                },
            );
        };
        for _ in 0..5 {
            frame(&ctx, 1.0, |p| icon(p, 0.0));
        }
        assert_eq!(drawn.get(), 1);
        for x in 1..50 {
            frame(&ctx, 1.0, |p| icon(p, x as f32));
            assert!(kept(&ctx) <= 2, "{} icons kept", kept(&ctx));
        }
        assert_eq!(drawn.get(), 50);
    }
}
