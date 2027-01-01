//! The reader's view of a BIcraft Map (docs/formats/chart-pack.md "Map"), over the drawn page: the
//! wheel, two fingers or a trackpad's pinch bring the place under them nearer or farther, a drag
//! moves the map where it moves no visual (Reading view, focus mode), and the map's buttons are
//! widgets: nearer, farther and back to the whole. A map with the focus (`crate::visual_focus`, or
//! one of its buttons) takes + and -, 0 for the whole, and Shift with the arrows. At its nearest and
//! its farthest the wheel is the page's again. Each plan of the world moves as it is drawn: a globe turns. The view is the app's ([`App::scroll`], under
//! [`bicraft_render::hits::map_keys`]), drawn by the renderer, never in the file. The twin of the
//! packaged visual's `map_moves.ts`.
//! Role: navigate map-visual (ui)

use bicraft_render::chart_pack::map_plan::{Plan, Pose};
use bicraft_render::hits::{HitAction, MAX_HITS, map_keys};
use egui::{Id, Key, Modifiers, Pos2, Rect, Sense, Ui, Vec2};
use serde_json::Value;

use crate::App;
use crate::gantt_ui::focus_ring;

/// How much nearer a button or a key brings the map.
const STEP: f64 = 1.6;
/// The wheel's pixels that bring it twice nearer.
const WHEEL: f32 = 200.0;
/// The unit of a view's centre ([`bicraft_render::chart_pack::map::UNIT`]).
const UNIT: f64 = bicraft_render::chart_pack::map::UNIT;

/// A map of the page, as its `map_view` region gives it.
#[derive(Debug, Clone, PartialEq)]
struct Map {
    visual: String,
    /// The map and its buttons, in report pixels.
    area: Rect,
    buttons: Vec<(&'static str, Rect)>,
    /// Its centre in the world's square, in [`UNIT`]s, and the world's side in report pixels.
    x: f64,
    y: f64,
    side: f64,
    least: f64,
    most: f64,
    plan: Plan,
}

impl Map {
    fn pose(&self) -> Pose {
        Pose::of(self.plan, self.x, self.y, self.side)
    }

    fn at(&self, p: Pose) -> Map {
        Map {
            x: p.x * UNIT,
            y: p.y * UNIT,
            side: p.side,
            ..self.clone()
        }
    }

    /// The same with the world `side` pixels wide, the place at `at` (report pixels) where it is.
    fn zoomed(&self, side: f64, at: Pos2) -> Map {
        let side = side.max(self.least).min(self.most).floor();
        let d = at - self.area.center();
        self.at(self.pose().zoomed(side, d.x.into(), d.y.into()))
    }

    /// The same after the place at `at` was pulled by `by` report pixels, the map following the
    /// pointer.
    fn moved(&self, at: Pos2, by: Vec2) -> Map {
        let d = at - self.area.center();
        let (from, by) = ((d.x.into(), d.y.into()), (by.x.into(), by.y.into()));
        self.at(self.pose().moved(from, by))
    }

    /// Keeps the view as the app's.
    fn hold(&self, app: &mut App) {
        // round the world, and not past its poles
        let p = self.pose().held(self.area.height().into());
        for (key, v) in map_keys(&self.visual)
            .into_iter()
            .zip([p.x * UNIT, p.y * UNIT, self.side])
        {
            app.scroll.insert(key, v.round() as usize);
        }
    }
}

fn rect(v: Option<&Value>, from: Vec2) -> Option<Rect> {
    let l = v?.as_array()?;
    let n = |i: usize| l.get(i).and_then(Value::as_f64).map(|x| x as f32);
    Some(Rect::from_min_size(
        Pos2::new(n(0)?, n(1)?) + from,
        Vec2::new(n(2)?, n(3)?),
    ))
}

/// The maps of the page shown, at the reader's view: the image can still show an older one.
fn maps(app: &App) -> Vec<Map> {
    let Some((_, Ok(img))) = app.shown.as_ref() else {
        return Vec::new();
    };
    img.hits
        .iter()
        .take(MAX_HITS)
        .filter_map(|h| {
            let HitAction::Menu(m) = &h.action else {
                return None;
            };
            if m.get("kind").and_then(Value::as_str) != Some("map_view") {
                return None;
            }
            let own = rect(m.get("area"), Vec2::ZERO)?;
            // the region is at the map's corner on the page, the rest in the visual's pixels
            let (x, y, ..) = h.shape.bounds();
            let from = Pos2::new(x, y) - own.min;
            let n = |k: &str| m.get(k).and_then(Value::as_f64).filter(|v| v.is_finite());
            let held: Vec<f64> = map_keys(&h.visual)
                .iter()
                .filter_map(|k| app.scroll.get(k).map(|v| *v as f64))
                .collect();
            let (x, y, side) = match held.as_slice() {
                [x, y, side] => (*x, *y, *side),
                _ => (n("x")?, n("y")?, n("side")?),
            };
            Some(Map {
                visual: h.visual.clone(),
                area: own.translate(from),
                buttons: ["in", "out", "whole"]
                    .into_iter()
                    .filter_map(|a| Some((a, rect(m.pointer(&format!("/buttons/{a}")), from)?)))
                    .collect(),
                x,
                y,
                side: side.max(1.0),
                least: n("least")?.max(1.0),
                most: n("most")?.max(1.0),
                plan: Plan::of(m.get("plan").and_then(Value::as_str).unwrap_or("")),
            })
        })
        .take(50)
        .collect()
}

/// Takes the map of `visual` back to the view that fits its data.
fn whole(app: &mut App, visual: &str) {
    for key in map_keys(visual) {
        app.scroll.remove(&key);
    }
}

fn act(app: &mut App, map: &Map, name: &str) {
    match name {
        "whole" => whole(app, &map.visual),
        "in" => map.zoomed(map.side * STEP, map.area.center()).hold(app),
        _ => map.zoomed(map.side / STEP, map.area.center()).hold(app),
    }
}

fn button_id(ui: &Ui, visual: &str, name: &str) -> Id {
    ui.scope_id().with(("bicraft-map-button", visual, name))
}

/// What the keys pressed do to `map`, which has the focus; `plain`: the arrows without Shift too.
fn keys(app: &mut App, ui: &Ui, map: &Map, plain: bool) {
    let pressed = |k: Key| {
        ui.ctx()
            .input_mut(|i| i.consume_key(Modifiers::NONE, k) || i.consume_key(Modifiers::SHIFT, k))
    };
    let arrow = |k: Key| {
        ui.ctx()
            .input_mut(|i| i.consume_key(Modifiers::SHIFT, k) || (plain && i.consume_key(Modifiers::NONE, k)))
    };
    if pressed(Key::Plus) || pressed(Key::Equals) {
        act(app, map, "in");
    } else if pressed(Key::Minus) {
        act(app, map, "out");
    } else if pressed(Key::Num0) {
        act(app, map, "whole");
    } else {
        let (w, h) = (map.area.width() / 5.0, map.area.height() / 5.0);
        for (k, by) in [
            (Key::ArrowLeft, Vec2::new(w, 0.0)),
            (Key::ArrowRight, Vec2::new(-w, 0.0)),
            (Key::ArrowUp, Vec2::new(0.0, h)),
            (Key::ArrowDown, Vec2::new(0.0, -h)),
        ] {
            if arrow(k) {
                map.moved(map.area.center(), by).hold(app);
                return;
            }
        }
        return;
    }
    ui.ctx().request_repaint();
}

/// Moves the maps of the page (`page_rect` on screen at `zoom`). Returns whether the pointer is on a
/// button or moves a map.
pub fn controls(app: &mut App, ui: &Ui, page_rect: Rect, zoom: f32) -> bool {
    let all = maps(app);
    if all.is_empty() {
        return false;
    }
    let to_screen = |r: Rect| Rect::from_min_size(page_rect.min + r.min.to_vec2() * zoom, r.size() * zoom);
    let to_page = |p: Pos2| ((p - page_rect.min) / zoom.max(1e-3)).to_pos2();
    let focused = crate::visual_focus::focused(app, ui.ctx());
    let mut on = false;
    for map in &all {
        let names = [
            ("in", app.lang.t("Zoom in", "Zoom avant")),
            ("out", app.lang.t("Zoom out", "Zoom arrière")),
            (
                "whole",
                app.lang.t("Back to the whole map", "Revenir à la carte entière"),
            ),
        ];
        let mut own_focus = false;
        for (name, r) in &map.buttons {
            let label = names.iter().find(|(n, _)| n == name).map_or("", |(_, l)| *l);
            let (id, screen) = (button_id(ui, &map.visual, name), to_screen(*r));
            let resp = ui.interact(screen, id, Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
            if resp.has_focus() {
                own_focus = true;
                focus_ring(ui, screen);
                let filter = egui::EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    ..Default::default()
                };
                ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
            }
            if resp.clicked() {
                act(app, map, name);
                if *name == "whole" && resp.has_focus() {
                    // the button goes: the keyboard goes on from the next one
                    ui.memory_mut(|m| m.request_focus(button_id(ui, &map.visual, "in")));
                }
                ui.ctx().request_repaint();
            }
            if resp.on_hover_text(label).hovered() {
                on = true;
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        }
        if own_focus || focused.as_deref() == Some(map.visual.as_str()) {
            keys(app, ui, map, own_focus);
        }
        on |= pointer(app, ui, map, to_screen(map.area), &to_page, zoom, on);
    }
    on
}

/// The wheel, a pinch and a drag over `map`, `screen` its place. Returns whether it moves.
fn pointer(
    app: &mut App,
    ui: &Ui,
    map: &Map,
    screen: Rect,
    to_page: &dyn Fn(Pos2) -> Pos2,
    zoom: f32,
    on_button: bool,
) -> bool {
    let id = ui.scope_id().with(("bicraft-map-drag", &map.visual));
    let over = ui.rect_contains_pointer(screen);
    let (pos, pressed, down, fingers, pinch) = ui.input(|i| {
        (
            i.pointer.latest_pos(),
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            i.multi_touch(),
            i.zoom_delta(),
        )
    });
    if let (true, Some(at)) = (over, pos) {
        let by = match &fingers {
            Some(t) => t.zoom_delta,
            // (the wheel with Ctrl is the page's zoom while it is edited)
            None if pinch != 1.0 => 1.0,
            None => {
                let d = ui.input(|i| i.smooth_scroll_delta().y);
                2f32.powf(d / WHEEL)
            }
        };
        if by != 1.0 && by.is_finite() {
            let next = map.zoomed(map.side * f64::from(by), to_page(at));
            // at its end the map lets the page scroll
            if next.side != map.side {
                if fingers.is_some() {
                    crate::phone::take(app);
                }
                next.hold(app);
                ui.ctx().input_mut(|i| i.smooth_scroll_delta.y = 0.0);
                ui.ctx().request_repaint();
            }
        }
    }
    if !crate::focus::active(app) && crate::canvas::editable(app) {
        return false;
    }
    if pressed
        && over
        && !on_button
        && let Some(p) = pos
    {
        ui.data_mut(|d| d.insert_temp(id, (map.clone(), p)));
    }
    let Some((from, origin)) = ui.data(|d| d.get_temp::<(Map, Pos2)>(id)) else {
        return false;
    };
    if !down || fingers.is_some() {
        ui.data_mut(|d| d.remove::<(Map, Pos2)>(id));
        return false;
    }
    if !ui.input(|i| i.pointer.is_decidedly_dragging()) {
        return false;
    }
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    let by = (pos.unwrap_or(origin) - origin) / zoom.max(1e-3);
    let to = from.moved(to_page(origin), by);
    crate::phone::take(app);
    if (to.x, to.y) != (map.x, map.y) {
        to.hold(app);
        ui.ctx().request_repaint();
    }
    true
}
