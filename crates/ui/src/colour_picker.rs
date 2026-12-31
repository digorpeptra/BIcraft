//! The colour box of the dialogs: a swatch that opens a square (saturation across, brightness up), a hue bar and the
//! red, green and blue values. egui's own picker gives its square and its bars no role and no name, and nothing
//! moves them from the keyboard; here each is a named slider, whose arrows change it (gap G1119).
//!
//! Role: edit colour (ui)

use egui::{
    Color32, DragValue, Key, Mesh, Popup, PopupCloseBehavior, Rect, Response, Role, Sense, Shape, Stroke,
    StrokeKind, Ui, Vec2, WidgetInfo,
    ecolor::{Hsva, HsvaGamma},
    lerp, pos2, remap_clamp, vec2,
};

use crate::i18n::Lang;
use crate::theme;

/// Side of the square, and length of the hue bar.
const SIDE: f32 = 180.0;
/// Height of the hue bar.
const BAR: f32 = 18.0;
/// Steps of the gradients (a multiple of 6 meets each pure hue).
const STEPS: u32 = 24;
/// What an arrow moves, and with Shift.
const STEP: f32 = 0.01;
const LEAP: f32 = 0.1;

fn colour(h: f32, s: f32, v: f32) -> Color32 {
    HsvaGamma { h, s, v, a: 1.0 }.into()
}

/// A swatch of `c` named `name` that opens the picker. `changed` when the colour did.
pub fn button(ui: &mut Ui, c: &mut Color32, name: &str, l: Lang) -> Response {
    let (rect, mut r) = ui.allocate_exact_size(ui.spacing().interact_size, Sense::click());
    let value = format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b());
    r.widget_info(|| {
        let mut info = WidgetInfo::labeled(Role::ColorWell, ui.is_enabled(), name);
        info.current_text_value = Some(value.clone());
        info
    });
    if ui.is_rect_visible(rect) {
        let v = ui.style().interact(&r);
        ui.painter().rect(rect, 3.0, *c, v.bg_stroke, StrokeKind::Inside);
        ring(ui, &r, rect);
    }
    let changed = Popup::menu(&r)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| picker(ui, c, l))
        .is_some_and(|x| x.inner);
    if changed {
        r.mark_changed();
    }
    r
}

/// The hue and the saturation of a colour that has none (a grey, black) are those it was reached by: kept beside
/// the colour while the picker is open.
fn picker(ui: &mut Ui, c: &mut Color32, l: Lang) -> bool {
    let id = ui.scope_id().with("hsv");
    let kept: Option<(Color32, [f32; 3])> = ui.data(|d| d.get_temp(id));
    let [mut h, mut s, mut v] = match kept {
        Some((of, hsv)) if of == *c => hsv,
        _ => {
            let x = HsvaGamma::from(Hsva::from(*c));
            [x.h, x.s, x.v]
        }
    };
    let before = *c;
    let moved = square(ui, h, &mut s, &mut v, l) | hue(ui, &mut h, l);
    if moved {
        *c = colour(h, s, v);
    }
    let mut rgb = [c.r(), c.g(), c.b()];
    let names = [l.t("Red", "Rouge"), l.t("Green", "Vert"), l.t("Blue", "Bleu")];
    ui.horizontal(|ui| {
        for (x, name) in rgb.iter_mut().zip(names) {
            let id = ui.label(name).id;
            ui.add(DragValue::new(x).speed(0.5)).labelled_by(id);
        }
    });
    let typed = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
    if typed != *c {
        *c = typed;
        ui.data_mut(|d| d.remove::<(Color32, [f32; 3])>(id));
    } else {
        ui.data_mut(|d| d.insert_temp(id, (*c, [h, s, v])));
    }
    *c != before
}

/// How far the arrows pressed move the control `r`: across, up.
fn arrows(ui: &Ui, r: &Response) -> Vec2 {
    if !r.has_focus() {
        return Vec2::ZERO;
    }
    let held = egui::EventFilter {
        horizontal_arrows: true,
        vertical_arrows: true,
        ..Default::default()
    };
    ui.memory_mut(|m| m.set_focus_lock_filter(r.id, held));
    ui.input(|i| {
        let n = |k| i.num_presses(k) as f32;
        let step = if i.modifiers.shift { LEAP } else { STEP };
        vec2(
            n(Key::ArrowRight) - n(Key::ArrowLeft),
            n(Key::ArrowUp) - n(Key::ArrowDown),
        ) * step
    })
}

fn percent(x: f32) -> f64 {
    f64::from((x * 100.0).round())
}

fn ring(ui: &Ui, r: &Response, at: Rect) {
    if r.has_focus() {
        let ring = Stroke::new(2.0, theme::Tokens::get(ui.ctx()).accent);
        ui.painter()
            .rect_stroke(at.expand(2.0), 2.0, ring, StrokeKind::Outside);
    }
}

/// `n` by `m` cells over `rect`, each corner of the colour `at` its place (0 to 1, up).
fn gradient(ui: &Ui, rect: Rect, n: u32, m: u32, at: impl Fn(f32, f32) -> Color32) {
    let mut mesh = Mesh::default();
    for j in 0..=m {
        for i in 0..=n {
            let (x, y) = (i as f32 / n as f32, j as f32 / m as f32);
            let p = pos2(
                lerp(rect.left()..=rect.right(), x),
                lerp(rect.bottom()..=rect.top(), y),
            );
            mesh.colored_vertex(p, at(x, y));
        }
    }
    let row = n.saturating_add(1);
    for j in 0..m {
        for i in 0..n {
            let a = j.saturating_mul(row).saturating_add(i);
            let b = a.saturating_add(row);
            mesh.add_triangle(a, a.saturating_add(1), b);
            mesh.add_triangle(a.saturating_add(1), b.saturating_add(1), b);
        }
    }
    ui.painter().add(Shape::mesh(mesh));
}

/// The ink that reads over `c`.
fn over(c: Color32) -> Color32 {
    match c.intensity() < 0.5 {
        true => Color32::WHITE,
        false => Color32::BLACK,
    }
}

/// The square: saturation across, brightness up. True when it moved.
fn square(ui: &mut Ui, h: f32, s: &mut f32, v: &mut f32, l: Lang) -> bool {
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(SIDE), Sense::click_and_drag());
    let was = (*s, *v);
    if let Some(p) = r.interact_pointer_pos() {
        *s = remap_clamp(p.x, rect.left()..=rect.right(), 0.0..=1.0);
        *v = remap_clamp(p.y, rect.bottom()..=rect.top(), 0.0..=1.0);
    }
    let by = arrows(ui, &r);
    *s = (*s + by.x).clamp(0.0, 1.0);
    *v = (*v + by.y).clamp(0.0, 1.0);
    let name = l.t("Saturation and brightness", "Saturation et luminosité");
    let (sat, bright) = (percent(*s), percent(*v));
    r.widget_info(|| {
        let mut info = WidgetInfo::slider(ui.is_enabled(), sat, name);
        info.current_text_value = Some(format!("{sat} %, {bright} %"));
        info
    });
    gradient(ui, rect, STEPS, STEPS, |x, y| colour(h, x, y));
    ring(ui, &r, rect);
    let at = pos2(
        lerp(rect.left()..=rect.right(), *s),
        lerp(rect.bottom()..=rect.top(), *v),
    );
    let c = colour(h, *s, *v);
    ui.painter().circle(at, 6.0, c, Stroke::new(2.0, over(c)));
    was != (*s, *v)
}

/// The bar of the hues. True when it moved.
fn hue(ui: &mut Ui, h: &mut f32, l: Lang) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(SIDE, BAR), Sense::click_and_drag());
    let was = *h;
    if let Some(p) = r.interact_pointer_pos() {
        *h = remap_clamp(p.x, rect.left()..=rect.right(), 0.0..=1.0);
    }
    let by = arrows(ui, &r);
    *h = (*h + by.x + by.y).clamp(0.0, 1.0);
    let degrees = f64::from((*h * 360.0).round());
    r.widget_info(|| WidgetInfo::slider(ui.is_enabled(), degrees, l.t("Hue", "Teinte")));
    gradient(ui, rect, STEPS, 1, |x, _| colour(x, 1.0, 1.0));
    ring(ui, &r, rect);
    let x = lerp(rect.left()..=rect.right(), *h);
    let mark = Rect::from_center_size(pos2(x, rect.center().y), vec2(5.0, BAR));
    let c = colour(*h, 1.0, 1.0);
    ui.painter()
        .rect(mark, 1.0, c, Stroke::new(1.5, over(c)), StrokeKind::Inside);
    was != *h
}
