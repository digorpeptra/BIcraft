//! A what-if parameter's single-value slider (docs/formats/parameters.md) as a widget over the
//! drawn page: the renderer draws the value box and the slider and marks the track with a hit
//! whose popup spec is `{kind: "slider", page, visual, values, value, label, text}`
//! (`bicraft_render::slicers`). Here the track is a labelled slider in the accessibility tree:
//! a drag, a click on the track, or ←/→ (↓/↑, Home, End) with the focus on it picks one of the
//! parameter's values, and the choice goes through `view.interact` `slicer_set` like a list
//! slicer's, so the parameter's `SELECTEDVALUE` measure follows. The value box is an input:
//! a click, or Enter or F2 with the focus on it, opens it for typing; Enter takes a value
//! between the parameter's ends on one of its steps (`view.interact` `slicer_set` again), Escape
//! leaves it. A value refused stays in the box with the reason in the status line.

use egui::{Rect, Sense, Ui, Vec2};
use serde_json::{Value, json};

use crate::App;
use bicraft_render::hits::HitAction;

/// At most this many sliders over a page, and values per slider.
const MAX_SLIDERS: usize = 50;
const MAX_VALUES: usize = 1000;

struct Slider {
    page: String,
    visual: String,
    /// In report pixels.
    rect: Rect,
    /// The smallest value is at the right (a slicer that reads from right to left).
    reversed: bool,
    values: Vec<Value>,
    /// The value shown now (index in `values`).
    at: usize,
    label: String,
    /// The value box, in report pixels, when the renderer gave it.
    value_box: Option<Rect>,
    /// The parameter's ends and the step between its values.
    min: Option<f64>,
    max: Option<f64>,
    step: Option<f64>,
}

/// Why a typed value is refused.
#[derive(Debug, PartialEq)]
enum Refused {
    NotANumber,
    OutOfRange(f64, f64),
    NotAStep(f64),
}

/// Relative tolerance of a typed value against a step (floating-point series such as 0.1 steps).
const STEP_TOLERANCE: f64 = 1e-6;

/// The value typed in the box of `s`, checked against its ends and its step: one of its values
/// when it is on one, else the number of the series it names (a series longer than the values
/// read). `12,5` reads as 12.5.
fn typed_value(s: &Slider, text: &str) -> Result<Value, Refused> {
    let t: String = text.trim().chars().filter(|c| !c.is_whitespace()).collect();
    let t = if t.contains('.') { t } else { t.replace(',', ".") };
    let x: f64 = t.parse().map_err(|_| Refused::NotANumber)?;
    if !x.is_finite() {
        return Err(Refused::NotANumber);
    }
    let lo = s.min.or_else(|| s.values.first().map(num)).unwrap_or(f64::NAN);
    let hi = s.max.or_else(|| s.values.last().map(num)).unwrap_or(f64::NAN);
    let tol = |scale: f64| STEP_TOLERANCE * scale.abs().max(1.0);
    if !(lo.is_finite() && hi.is_finite()) || x < lo - tol(lo) || x > hi + tol(hi) {
        return Err(Refused::OutOfRange(lo, hi));
    }
    let x = match s.step.filter(|d| d.is_finite() && *d > 0.0) {
        Some(d) => {
            let k = ((x - lo) / d).round();
            let snapped = lo + k * d;
            if (snapped - x).abs() > tol(d) {
                return Err(Refused::NotAStep(d));
            }
            snapped
        }
        None => x,
    };
    if let Some(v) = s.values.iter().find(|v| (num(v) - x).abs() <= tol(x)) {
        return Ok(v.clone());
    }
    let whole = s.values.iter().all(|v| v.is_i64() || v.is_u64());
    if whole
        && x.fract() == 0.0
        && let Ok(n) = format!("{x:.0}").parse::<i64>()
    {
        // a whole-number parameter: the value as the series holds it
        return Ok(json!(n));
    }
    Ok(json!(x))
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

fn sliders(app: &App) -> Vec<Slider> {
    let Some((_, Ok(img))) = app.shown.as_ref() else {
        return Vec::new();
    };
    img.hits
        .iter()
        .take(20_000)
        .filter_map(|h| {
            let HitAction::Popup(spec) = &h.action else {
                return None;
            };
            if spec.get("kind").and_then(Value::as_str) != Some("slider") {
                return None;
            }
            let values: Vec<Value> = spec
                .get("values")?
                .as_array()?
                .iter()
                .filter(|v| num(v).is_finite())
                .take(MAX_VALUES)
                .cloned()
                .collect();
            if values.is_empty() {
                return None;
            }
            let shown = spec.get("value").map_or(f64::NAN, num);
            let at = nearest(&values, shown).unwrap_or(0);
            let (x, y, w, hh) = h.shape.bounds();
            let f = |k: &str| spec.get(k).and_then(Value::as_f64).filter(|x| x.is_finite());
            let value_box = spec.get("box").and_then(Value::as_array).and_then(|b| {
                let n = |i: usize| b.get(i).and_then(Value::as_f64).filter(|x| x.is_finite());
                let (dx, dy, bw, bh) = (n(0)?, n(1)?, n(2)?, n(3)?);
                (bw > 0.0 && bh > 0.0).then(|| {
                    Rect::from_min_size(
                        egui::pos2(x + dx as f32, y + dy as f32),
                        Vec2::new(bw as f32, bh as f32),
                    )
                })
            });
            Some(Slider {
                page: spec.get("page")?.as_str()?.to_string(),
                visual: h.visual.clone(),
                rect: Rect::from_min_size(egui::pos2(x, y), Vec2::new(w, hh)),
                reversed: spec.get("reversed") == Some(&Value::Bool(true)),
                values,
                at,
                label: spec
                    .get("label")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                value_box,
                min: f("min"),
                max: f("max"),
                step: f("step"),
            })
        })
        .take(MAX_SLIDERS)
        .collect()
}

/// The index of the value nearest `x` (`values` sorted ascending).
fn nearest(values: &[Value], x: f64) -> Option<usize> {
    if !x.is_finite() {
        return None;
    }
    values
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (num(a) - x).abs().total_cmp(&(num(b) - x).abs()))
        .map(|(i, _)| i)
}

/// The value index under screen x `px` on a track spanning `track` (the renderer maps the values
/// linearly from the first to the last).
fn at_pointer(s: &Slider, track: Rect, px: f32) -> Option<usize> {
    let (lo, hi) = (num(s.values.first()?), num(s.values.last()?));
    let f = if track.width() > 0.0 {
        f64::from(((px - track.min.x) / track.width()).clamp(0.0, 1.0))
    } else {
        0.0
    };
    let f = if s.reversed { 1.0 - f } else { f };
    nearest(&s.values, lo + f * (hi - lo))
}

/// The sliders as widgets over the page; returns whether the pointer is on one (the page then
/// takes no click).
pub fn overlay(app: &mut App, ui: &Ui, page_rect: Rect, zoom: f32) -> bool {
    let l = app.lang;
    let to_screen = |r: Rect| Rect::from_min_size(page_rect.min + r.min.to_vec2() * zoom, r.size() * zoom);
    let mut on = false;
    // the value to select: (page, visual, value)
    let mut typed: Option<(String, String, Value)> = None;
    for s in sliders(app) {
        let screen = to_screen(s.rect);
        if !page_rect.intersects(screen) {
            continue;
        }
        let id = ui.scope_id().with(("bicraft-value-slider", &s.page, &s.visual));
        // (a finger takes a track a thumb high)
        let taken = if crate::drill::by_finger(app, ui.ctx()) {
            let more = (crate::phone::THUMB - screen.height()).max(0.0) / 2.0;
            screen.expand2(Vec2::new(0.0, more))
        } else {
            screen
        };
        let resp = ui.interact(taken, id, Sense::click_and_drag());
        if resp.is_pointer_button_down_on() {
            crate::phone::take(app);
        }
        let name = if s.label.is_empty() {
            l.t("Value", "Valeur").to_string()
        } else {
            s.label.clone()
        };
        let shown = s.values.get(s.at).map_or(f64::NAN, num);
        resp.widget_info(|| egui::WidgetInfo::slider(true, shown, &name));
        if resp.hovered() || resp.dragged() {
            on = true;
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        let tokens = crate::theme::Tokens::get(ui.ctx());
        if resp.has_focus() {
            ui.painter().rect_stroke(
                screen.expand(1.0),
                2.0,
                egui::Stroke::new(2.0, tokens.focus),
                egui::StrokeKind::Outside,
            );
        }
        // while dragging: a mark where the value would go, the value in a tip
        let pointer = resp
            .interact_pointer_pos()
            .or_else(|| ui.ctx().pointer_latest_pos());
        if resp.dragged()
            && let Some(p) = pointer
            && let Some(i) = at_pointer(&s, screen, p.x)
        {
            ui.data_mut(|d| d.insert_temp(id, i));
            let f = match (s.values.first(), s.values.last(), s.values.get(i)) {
                (Some(a), Some(b), Some(x)) if num(b) > num(a) => {
                    ((num(x) - num(a)) / (num(b) - num(a))) as f32
                }
                _ => 0.0,
            };
            let f = if f.is_finite() { f.clamp(0.0, 1.0) } else { 0.0 };
            let f = if s.reversed { 1.0 - f } else { f };
            let x = screen.min.x + f * screen.width();
            ui.painter().line_segment(
                [egui::pos2(x, screen.min.y), egui::pos2(x, screen.max.y)],
                egui::Stroke::new(2.0, tokens.focus),
            );
            if let Some(v) = s.values.get(i) {
                egui::Tooltip::always_open(
                    ui.ctx().clone(),
                    ui.layer_id(),
                    id.with("tip"),
                    egui::PopupAnchor::Pointer,
                )
                .show(|ui| ui.label(v.to_string()));
            }
        }
        let mut pick = None;
        if resp.drag_stopped() {
            pick = ui.data_mut(|d| d.remove_temp::<usize>(id));
        } else if resp.clicked()
            && let Some(p) = pointer
        {
            pick = at_pointer(&s, screen, p.x);
        } else if resp.has_focus() {
            let last = s.values.len().saturating_sub(1);
            let (less, more) = if s.reversed {
                (egui::Key::ArrowRight, egui::Key::ArrowLeft)
            } else {
                (egui::Key::ArrowLeft, egui::Key::ArrowRight)
            };
            ui.input(|i| {
                if i.key_pressed(less) || i.key_pressed(egui::Key::ArrowDown) {
                    pick = Some(s.at.saturating_sub(1));
                } else if i.key_pressed(more) || i.key_pressed(egui::Key::ArrowUp) {
                    pick = Some(s.at.saturating_add(1).min(last));
                } else if i.key_pressed(egui::Key::Home) {
                    pick = Some(0);
                } else if i.key_pressed(egui::Key::End) {
                    pick = Some(last);
                }
            });
        }
        if !resp.dragged() {
            let now = s.values.get(s.at).map(Value::to_string).unwrap_or_default();
            resp.on_hover_text(format!("{name}: {now}"));
        }
        if let Some(b) = s.value_box {
            let screen_box = to_screen(b);
            if page_rect.intersects(screen_box) {
                let shown = s.values.get(s.at).cloned().unwrap_or(Value::Null);
                let (got, hovered) = value_box(ui, &s, screen_box, zoom, &name, &shown, l);
                on |= hovered;
                match got {
                    Typed::Nothing => {}
                    Typed::Value(v) => typed = Some((s.page.clone(), s.visual.clone(), v)),
                    Typed::Refused(why) => app.status = why,
                }
            }
        }
        // the value shown is sent too: with nothing selected it is the default, and picking it
        // makes it the selection
        if let Some(i) = pick
            && let Some(v) = s.values.get(i)
        {
            typed = Some((s.page.clone(), s.visual.clone(), v.clone()));
        }
    }
    if let Some((page, visual, v)) = typed {
        app.popup = None;
        app.interact(json!({"action": "slicer_set", "page": page, "visual": visual, "values": [v]}));
    }
    on
}

/// Sets the slider of visual `visual` to the value typed as `text`, as its box does; a text refused leaves it as
/// it is and says why.
pub(crate) fn set(app: &mut App, visual: &str, text: &str) {
    let Some(s) = sliders(app).into_iter().find(|s| s.visual == visual) else {
        return;
    };
    match typed_value(&s, text) {
        Ok(v) => {
            app.interact(json!({"action": "slicer_set", "page": s.page, "visual": s.visual, "values": [v]}))
        }
        Err(why) => app.error = Some(refusal(&why, app.lang)),
    }
}

/// What the value box gave this frame.
enum Typed {
    Nothing,
    Value(Value),
    /// The reason a typed value is refused, for the status line.
    Refused(String),
}

/// The value box of `s` at `rect` as a text input over the drawn box: the drawn value shows
/// through until the box has the focus; Enter checks the text ([`typed_value`]), Escape or
/// leaving the box puts the shown value back.
fn value_box(
    ui: &Ui,
    s: &Slider,
    rect: Rect,
    zoom: f32,
    name: &str,
    shown: &Value,
    l: crate::i18n::Lang,
) -> (Typed, bool) {
    let tokens = crate::theme::Tokens::get(ui.ctx());
    let id = ui
        .scope_id()
        .with(("bicraft-value-slider-box", &s.page, &s.visual));
    let shown_text = match shown {
        Value::Null => String::new(),
        Value::String(t) => t.clone(),
        v => v.to_string(),
    };
    let focused = ui.memory(|m| m.has_focus(id));
    let mut text: String = if focused {
        ui.data(|d| d.get_temp::<String>(id.with("draft")))
            .unwrap_or_else(|| shown_text.clone())
    } else {
        shown_text.clone()
    };
    if focused {
        ui.painter().rect_filled(rect, 0.0, tokens.field_bg);
    }
    let font = egui::FontId::proportional((10.0 * zoom).clamp(6.0, 40.0));
    let edit = crate::text_box::TextEdit::singleline(&mut text)
        .id(id)
        .frame(egui::Frame::NONE)
        .font(font)
        .char_limit(40)
        .margin(Vec2::new(
            5.0 * zoom,
            (rect.height() - 12.0 * zoom).max(0.0) / 2.0,
        ))
        .text_color(if focused {
            tokens.text
        } else {
            egui::Color32::TRANSPARENT
        });
    let mut child = Ui::new(
        ui.ctx().clone(),
        id.with("ui"),
        egui::UiBuilder::new().layer_id(ui.layer_id()).max_rect(rect),
    );
    let resp = child.add_sized(rect.size(), edit);
    let hovered = resp.hovered();
    let label = crate::tr!(l, "{name}, value", "{name}, valeur", name);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &label));
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(1.0),
            0.0,
            egui::Stroke::new(2.0, tokens.focus),
            egui::StrokeKind::Outside,
        );
    }
    let (enter, escape) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
    if resp.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id.with("draft")));
        if !enter || escape {
            return (Typed::Nothing, hovered);
        }
        let got = match typed_value(s, &text) {
            Ok(v) => Typed::Value(v),
            Err(why) => {
                // the box keeps the text and the focus, with the reason in the status line
                ui.data_mut(|d| d.insert_temp(id.with("draft"), text));
                ui.memory_mut(|m| m.request_focus(id));
                Typed::Refused(refusal(&why, l))
            }
        };
        return (got, hovered);
    }
    if resp.has_focus() {
        ui.data_mut(|d| d.insert_temp(id.with("draft"), text));
    }
    (Typed::Nothing, hovered)
}

/// A refused value's reason, in the user's language.
fn refusal(why: &Refused, l: crate::i18n::Lang) -> String {
    let n = |x: f64| {
        if x.fract() == 0.0 {
            format!("{x:.0}")
        } else {
            x.to_string()
        }
    };
    match why {
        Refused::NotANumber => l.t("Type a number", "Tapez un nombre").to_string(),
        Refused::OutOfRange(lo, hi) => crate::tr!(
            l,
            "Type a value from {lo} to {hi}",
            "Tapez une valeur de {lo} à {hi}",
            lo = n(*lo),
            hi = n(*hi)
        ),
        Refused::NotAStep(d) => crate::tr!(
            l,
            "Type a value in steps of {step}",
            "Tapez une valeur par pas de {step}",
            step = n(*d)
        ),
    }
}
