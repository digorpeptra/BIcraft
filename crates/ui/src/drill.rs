//! The reader's drill on the canvas, as Power BI Desktop offers it (docs/dev/interface.md, "The visual header, focus
//! mode and drill"): the visual header's drill icons on hover (drill up, drill
//! mode, go to the next level, expand all down one level), the right-click entries (Drill down,
//! Drill up, Show next level, Expand to next level, a matrix's Expand and Collapse, Drill
//! through), and report-page tooltips drawn small under the pointer. Every action is a
//! `view.interact` action sent like the other reader clicks; the rules are the engine's
//! (`crates/engine/src/interact_drill.rs`). A cross-report drillthrough
//! (`crates/engine/src/interact_cross.rs`) answers a handoff: the other report opens in its own
//! tab and gets `drillthrough_apply` once loaded; its Back opens the source report the same way.

use egui::{Color32, Pos2, Rect, Response, Sense, Stroke, TextureHandle, TextureOptions, Ui, Vec2};
use serde_json::{Value, json};

use crate::App;
use crate::i18n::Lang;
use crate::pages::Key;
use crate::theme::Tokens;
use crate::widgets::Why;

/// Side of a header icon, in screen points.
const ICON: f32 = 20.0;
/// How long the pointer rests on a point before its tooltip page is asked for (seconds).
const DWELL: f64 = 0.25;
/// Widest tooltip page drawn, in screen points.
const MAX_TIP_W: f32 = 480.0;

/// The canvas's drill view state.
#[derive(Default)]
pub struct DrillUi {
    /// The hit under the pointer at the last right click (the menu acts on it).
    pub menu_hit: Option<bicraft_render::hits::Hit>,
    /// The point the pointer rests on: (visual, point, since).
    hover: Option<(String, Mark, f64)>,
    /// The tooltip asked for: (visual, point and points).
    pub asked: Option<(String, Mark)>,
    /// The tooltip page drawn: (snapshot seq, page index) and its texture.
    pub(crate) tip_tex: Option<((u64, usize), TextureHandle, Vec2)>,
    fonts: Option<bicraft_render::FontBook>,
    /// A cross-report step waiting for the other report to load: its file name and the action
    /// it then gets.
    pub cross_wait: Option<(String, Value)>,
    /// The drill role chosen in the header of a visual with several (a matrix's Rows or
    /// Columns, Desktop's "Drill on"), by visual name: pure view state.
    pub role: std::collections::HashMap<String, String>,
}

/// Width of the header's "Drill on" button, in screen points.
const ROLE_W: f32 = 64.0;
/// Its width under a finger, with the room beside it.
const ROLE_THUMB_W: f32 = 76.0;

/// The drill role a visual's header and menu act on, and its icons' state: the role chosen
/// ("Drill on") among the snapshot's `drill.roles`, else the one `drill` describes. `None` for
/// the role when the visual has a single drill role (the actions then name none).
fn drill_on(app: &App, visual: &str, drill: &Value) -> (Option<String>, Value) {
    let roles = drill
        .get("roles")
        .and_then(Value::as_array)
        .filter(|r| r.len() > 1);
    let Some(roles) = roles else {
        return (None, drill.clone());
    };
    let current = drill.get("role").and_then(Value::as_str).unwrap_or("");
    let want = app.drill.role.get(visual).map_or(current, String::as_str);
    let entry = roles
        .iter()
        .find(|r| r.get("role").and_then(Value::as_str) == Some(want))
        .or_else(|| roles.first())
        .cloned()
        .unwrap_or(Value::Null);
    let role = entry.get("role").and_then(Value::as_str).map(str::to_string);
    (role, entry)
}

/// The header's "Drill on" button of a visual whose box is `screen`, left of the icons.
pub fn role_rect(screen: Rect) -> Rect {
    let left = icon_rects(screen)
        .iter()
        .map(|(_, r)| r.left())
        .fold(screen.right(), f32::min);
    Rect::from_min_size(
        egui::pos2(left - 2.0 - ROLE_W, screen.min.y + 2.0),
        egui::vec2(ROLE_W, ICON),
    )
}

/// The one point selected in a visual (its `interaction.selected`), for the header's drill down
/// on the selection.
fn one_selected(interaction: &Value) -> Option<Value> {
    match interaction
        .pointer("/selected/points")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
    {
        Some([one]) => Some(one.clone()),
        _ => None,
    }
}

/// One header icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Up,
    Mode,
    Next,
    Expand,
}

impl Icon {
    pub const ALL: [Icon; 4] = [Icon::Up, Icon::Mode, Icon::Next, Icon::Expand];

    /// The accessible label (Desktop's tooltips, in BIcraft's words).
    pub fn label(self, l: Lang, on: bool) -> &'static str {
        match self {
            Icon::Up => l.t("Drill up", "Remonter"),
            Icon::Mode if on => l.t(
                "Drill mode on (click a point to drill into it)",
                "Mode d'exploration activé (cliquez un point pour y descendre)",
            ),
            Icon::Mode => l.t("Turn drill mode on", "Activer le mode d'exploration"),
            Icon::Next => l.t("Go to the next level", "Aller au niveau suivant"),
            Icon::Expand => l.t("Expand all down one level", "Tout développer d'un niveau"),
        }
    }

    /// The drill-mode icon's label when one point of the visual is selected and drill mode is
    /// off: it then drills into that point (Desktop).
    pub fn label_selection(l: Lang) -> &'static str {
        l.t(
            "Drill down on the selected point",
            "Descendre dans le point sélectionné",
        )
    }

    fn action(self) -> &'static str {
        match self {
            Icon::Up => "drill_up",
            Icon::Mode => "drill_mode",
            Icon::Next => "drill_next",
            Icon::Expand => "drill_expand",
        }
    }
}

/// Why a drill action is greyed.
fn no_level(l: Lang) -> &'static str {
    l.t(
        "The visual has no level to go to.",
        "Le visuel n'a pas de niveau où aller.",
    )
}

/// A visual of the page shown: name, box in report pixels, its `drill` and `interaction`.
fn visuals(app: &App) -> Vec<(&str, Rect, &Value, &Value)> {
    let Some(l) = &app.loaded else { return Vec::new() };
    let Some(page) = l.snap.pointer(&format!("/report/pages/{}", app.active_page())) else {
        return Vec::new();
    };
    let n = |v: &Value, k: &str| v.get(k).and_then(Value::as_f64).filter(|x| x.is_finite());
    page.get("visuals")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(2000)
        .filter(|v| v.get("hidden").and_then(Value::as_bool) != Some(true))
        .filter_map(|v| {
            let r = Rect::from_min_size(
                egui::pos2(n(v, "x")? as f32, n(v, "y")? as f32),
                egui::vec2(n(v, "width")? as f32, n(v, "height")? as f32),
            );
            Some((
                v.get("name")?.as_str()?,
                r,
                v.get("drill").unwrap_or(&Value::Null),
                v.get("interaction").unwrap_or(&Value::Null),
            ))
        })
        .collect()
}

/// The `drill` and `interaction` of visual `visual` of the page shown, for what changes the app.
fn visual_of(app: &App, visual: &str) -> Option<(Value, Value)> {
    visuals(app)
        .into_iter()
        .find(|(n, ..)| *n == visual)
        .map(|(_, _, d, i)| (d.clone(), i.clone()))
}

fn page_name(app: &App) -> Option<String> {
    app.page_names().get(app.active_page()).map(|p| p.0.clone())
}

/// The Visual tab's Drill actions on the selected visual: its header's drill up, next level and
/// expand, greyed at the end of its hierarchy (or without one).
pub fn ribbon(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let Some(sel) = app.cmd.visual.clone() else { return };
    let drill = visuals(app)
        .into_iter()
        .find(|(n, ..)| *n == sel.visual)
        .map_or(Value::Null, |v| v.2.clone());
    let (role, drill) = drill_on(app, &sel.visual, &drill);
    let mut send = None;
    crate::widgets::rows(ui, |ui| {
        for (icon, step, label) in [
            (crate::icons::Icon::ChevronUp, "up", l.t("Drill up", "Remonter")),
            (
                crate::icons::Icon::ChevronDown,
                "next",
                l.t("Show next level", "Afficher le niveau suivant"),
            ),
            (
                crate::icons::Icon::Hierarchy,
                "expand",
                l.t("Expand to next level", "Développer au niveau suivant"),
            ),
        ] {
            let flag = format!("can_{step}");
            let on = drill.get(&flag).and_then(Value::as_bool) == Some(true);
            let r = crate::widgets::small_button(ui, icon, label, on, false);
            let r = r.on_hover_text(if on {
                label
            } else {
                l.t(
                    "The visual has no level to go to.",
                    "Le visuel n'a pas de niveau où aller.",
                )
            });
            if r.clicked() {
                send = Some(format!("drill_{step}"));
            }
        }
    });
    if let Some(action) = send {
        let mut a = json!({"action": action, "page": sel.page, "visual": sel.visual});
        if let Some(r) = role {
            a["role"] = json!(r);
        }
        app.interact(a);
    }
}

/// Where the header icons of a visual whose box is `screen` sit (right-aligned at its top).
pub fn icon_rects(screen: Rect) -> Vec<(Icon, Rect)> {
    let y = screen.min.y + 2.0;
    Icon::ALL
        .iter()
        .rev()
        .enumerate()
        .map(|(i, ic)| {
            let x = screen.max.x - 4.0 - (i as f32 + 1.0) * (ICON + 2.0);
            (*ic, Rect::from_min_size(egui::pos2(x, y), Vec2::splat(ICON)))
        })
        .collect()
}

/// Whether the header icons are those of a finger ([`thumb_rects`]).
pub(crate) fn by_finger(app: &App, ctx: &egui::Context) -> bool {
    app.shell.touch && crate::phone::reads(app, ctx)
}

/// The header of a visual whose box is `screen` for a finger: its icons and the "Drill on" button, each a
/// thumb high: under the visual where the page in sight (`view`) has room there, else along its foot (its
/// other header is at its top, [`crate::menus`]).
fn thumb_rects(screen: Rect, view: Rect) -> (Vec<(Icon, Rect)>, Rect) {
    let side = crate::phone::THUMB;
    let count = Icon::ALL.len() as f32;
    let wide = count * (side + 2.0) + ROLE_THUMB_W;
    let top = (screen.max.y + 2.0).min(view.max.y - side - 2.0).max(view.min.y);
    let right = screen.max.x.min(view.max.x).max(view.min.x + wide);
    let first = right - count * (side + 2.0);
    let icons = Icon::ALL
        .iter()
        .enumerate()
        .map(|(i, ic)| {
            let at = egui::pos2(first + i as f32 * (side + 2.0), top);
            (*ic, Rect::from_min_size(at, Vec2::splat(side)))
        })
        .collect();
    let role = Rect::from_min_size(
        egui::pos2(first - ROLE_THUMB_W, top),
        egui::vec2(ROLE_THUMB_W - 2.0, side),
    );
    (icons, role)
}

/// Draws one icon in `r`.
fn paint(ui: &Ui, ic: Icon, r: Rect, color: Color32) {
    let p = ui.painter();
    let s = Stroke::new(1.6, color);
    let c = r.center();
    let h = r.height() * 0.32;
    let arrow = |top: Pos2, bottom: Pos2, down: bool| {
        p.line_segment([top, bottom], s);
        let tip = if down { bottom } else { top };
        let k = if down { -1.0 } else { 1.0 };
        p.line_segment([tip, tip + Vec2::new(-h * 0.6, k * h * 0.6)], s);
        p.line_segment([tip, tip + Vec2::new(h * 0.6, k * h * 0.6)], s);
    };
    match ic {
        Icon::Up => arrow(c - Vec2::new(0.0, h), c + Vec2::new(0.0, h), false),
        Icon::Mode => {
            p.circle_stroke(c, h * 1.35, Stroke::new(1.2, color));
            arrow(c - Vec2::new(0.0, h * 0.8), c + Vec2::new(0.0, h * 0.8), true);
        }
        Icon::Next => {
            for dx in [-h * 0.55, h * 0.55] {
                arrow(c + Vec2::new(dx, -h), c + Vec2::new(dx, h), true);
            }
        }
        Icon::Expand => {
            // a fork: one stem splitting in two arrows
            let mid = c + Vec2::new(0.0, -h * 0.1);
            p.line_segment([c - Vec2::new(0.0, h), mid], s);
            for dx in [-h * 0.7, h * 0.7] {
                let end = c + Vec2::new(dx, h);
                p.line_segment([mid, end], s);
                p.line_segment([end, end + Vec2::new(0.0, -h * 0.55)], s);
                p.line_segment([end, end + Vec2::new(-dx.signum() * h * 0.55, 0.0)], s);
            }
        }
    }
}

/// The header icons of the visual under the pointer: drawn over the page and clickable, greyed
/// when the action cannot be done (drill up at the top level…). Returns whether the pointer is
/// on one (the page's own click is then not a page click).
pub fn header(app: &mut App, ui: &Ui, page_rect: Rect, zoom: f32) -> bool {
    // a reader's window of a report that hides the visual header (menus.rs)
    // nor while visuals are moved or resized (their old place)
    // nor over a phone's screen, whose icons are under the drawing ([`thumbs`])
    if crate::menus::header_hidden(app)
        || crate::canvas::moving(app)
        || crate::phone_visual::shown(app, ui.ctx())
    {
        return false;
    }
    // a finger rests nowhere: the icons stand by the visual tapped last (a page laid out for phones
    // opens it over the screen instead)
    let finger = by_finger(app, ui.ctx());
    if finger && crate::mobile::drawn(app) {
        return false;
    }
    let pointer = if finger {
        crate::phone::tapped_at(app, ui.ctx())
    } else {
        ui.ctx().pointer_hover_pos()
    };
    let Some(pointer) = pointer.filter(|p| page_rect.contains(*p)) else {
        return false;
    };
    let to_screen = |r: Rect| Rect::from_min_size(page_rect.min + r.min.to_vec2() * zoom, r.size() * zoom);
    // the topmost drillable visual under the pointer (the icons stay while the pointer is on them)
    let Some((name, screen, all, interaction)) = visuals(app)
        .into_iter()
        .filter(|(_, _, d, _)| d.is_object())
        .map(|(n, r, d, i)| (n, to_screen(r), d, i))
        .rfind(|(_, s, _, _)| s.expand(2.0).contains(pointer))
        .map(|(n, s, d, i)| (n.to_string(), s, d.clone(), i.clone()))
    else {
        return false;
    };
    let Some(page) = page_name(app) else { return false };
    let t = Tokens::of(app.prefs.theme);
    let l = app.lang;
    // a matrix with hierarchies on Rows and Columns: the icons act on the role chosen here
    let (role, drill) = drill_on(app, &name, &all);
    let flag = |k: &str| drill.get(k).and_then(Value::as_bool) == Some(true);
    let mut on_icon = false;
    let mut send = None;
    let (icons, role_at) = if finger {
        thumb_rects(screen, ui.clip_rect())
    } else {
        (icon_rects(screen), role_rect(screen))
    };
    if let Some(current) = &role {
        let r = role_at;
        let id = ui.scope_id().with(("bicraft-drill-role", &name));
        let resp = ui.interact(r, id, Sense::click());
        let shown = role_word(l, current);
        let label = crate::tr!(l, "Drill on: {shown}", "Explorer sur : {shown}", shown);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
        let bg = if resp.hovered() { t.hover } else { t.card };
        ui.painter().rect_filled(r, egui::CornerRadius::same(3), bg);
        ui.painter().rect_stroke(
            r,
            egui::CornerRadius::same(3),
            Stroke::new(1.0, t.border),
            egui::StrokeKind::Inside,
        );
        ui.painter().text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            shown,
            egui::FontId::proportional(if finger { 13.0 } else { 11.0 }),
            t.text,
        );
        if resp.hovered() {
            on_icon = true;
        }
        if resp.on_hover_text(&label).clicked() {
            // the next drill role of the visual
            let roles: Vec<String> = all
                .get("roles")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|x| x.get("role").and_then(Value::as_str).map(str::to_string))
                .collect();
            let at = roles.iter().position(|x| x == current).unwrap_or(0);
            if let Some(next) = roles.get((at + 1) % roles.len().max(1)) {
                app.drill.role.insert(name.clone(), next.clone());
            }
        }
    }
    // drill mode off and one point selected: the drill-mode icon drills into that point
    let selected = one_selected(&interaction).filter(|_| !flag("mode") && flag("can_down"));
    for (ic, r) in icons {
        let enabled = match ic {
            Icon::Up => flag("can_up"),
            Icon::Mode => true,
            // Desktop greys next level while expanded, expand after a skipped level
            Icon::Next => flag("can_next"),
            Icon::Expand => flag("can_expand"),
        };
        let mode_on = ic == Icon::Mode && flag("mode");
        let id = ui.scope_id().with(("bicraft-drill-icon", &name, ic.action()));
        let resp = ui.interact(r, id, if enabled { Sense::click() } else { Sense::hover() });
        let label = match ic {
            Icon::Mode if selected.is_some() => Icon::label_selection(l),
            _ => ic.label(l, mode_on),
        };
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
        let resp = resp.why(enabled, no_level(l));
        let bg = if mode_on {
            t.accent_soft
        } else if resp.hovered() && enabled {
            t.hover
        } else {
            t.card
        };
        ui.painter().rect_filled(r, egui::CornerRadius::same(3), bg);
        ui.painter().rect_stroke(
            r,
            egui::CornerRadius::same(3),
            Stroke::new(1.0, t.border),
            egui::StrokeKind::Inside,
        );
        let mark = if finger {
            Rect::from_center_size(r.center(), Vec2::splat(22.0))
        } else {
            r
        };
        paint(ui, ic, mark, if enabled { t.text } else { t.disabled });
        if resp.hovered() {
            on_icon = true;
        }
        let resp = resp.on_hover_text(label);
        if resp.clicked() {
            let mut a = json!({"action": ic.action(), "page": page, "visual": name});
            if ic == Icon::Mode && selected.is_some() {
                // the engine drills the visual's selected point (`drill_down` without `point`)
                a["action"] = json!("drill_down");
            }
            if let Some(r) = &role {
                a["role"] = json!(r);
            }
            send = Some(a);
        }
    }
    if let Some(a) = send {
        app.interact(a);
    }
    on_icon
}

/// The drill icons of visual `name`, as large as a thumb, in a row of their own: what the header's do.
pub(crate) fn thumbs(app: &mut App, ui: &mut Ui, name: &str) {
    let (Some((all, interaction)), Some(page)) = (visual_of(app, name), page_name(app)) else {
        return;
    };
    let t = Tokens::of(app.prefs.theme);
    let l = app.lang;
    let (role, drill) = drill_on(app, name, &all);
    let flag = |k: &str| drill.get(k).and_then(Value::as_bool) == Some(true);
    let selected = one_selected(&interaction).filter(|_| !flag("mode") && flag("can_down"));
    let mut send = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let wide = crate::phone::THUMB + 20.0;
        ui.add_space(((ui.available_width() - 4.0 * wide - 12.0) / 2.0).max(4.0));
        for ic in Icon::ALL {
            let enabled = match ic {
                Icon::Up => flag("can_up"),
                Icon::Mode => true,
                Icon::Next => flag("can_next"),
                Icon::Expand => flag("can_expand"),
            };
            let on = ic == Icon::Mode && flag("mode");
            let label = match ic {
                Icon::Mode if selected.is_some() => Icon::label_selection(l),
                _ => ic.label(l, on),
            };
            let sense = if enabled { Sense::click() } else { Sense::hover() };
            let (r, resp) = ui.allocate_exact_size(egui::vec2(wide, crate::phone::THUMB), sense);
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, label));
            let resp = resp.why(enabled, no_level(l));
            if on || resp.has_focus() || (enabled && resp.is_pointer_button_down_on()) {
                let bg = if on { t.accent_soft } else { t.hover };
                ui.painter().rect_filled(r, egui::CornerRadius::same(4), bg);
            }
            let mark = Rect::from_center_size(r.center(), Vec2::splat(22.0));
            paint(ui, ic, mark, if enabled { t.text } else { t.disabled });
            if resp.on_hover_text(label).clicked() {
                // the engine drills the visual's selected point (`drill_down` without `point`)
                let step = if ic == Icon::Mode && selected.is_some() {
                    "drill_down"
                } else {
                    ic.action()
                };
                let mut a = json!({"action": step, "page": page, "visual": name});
                if let Some(r) = &role {
                    a["role"] = json!(r);
                }
                send = Some(a);
            }
        }
    });
    if let Some(a) = send {
        app.interact(a);
    }
}

/// A drill role's name as the header shows it (Desktop's "Drill on" choices).
fn role_word(l: Lang, role: &str) -> &'static str {
    if role.eq_ignore_ascii_case("Columns") {
        l.t("Columns", "Colonnes")
    } else if role.eq_ignore_ascii_case("Rows") {
        l.t("Rows", "Lignes")
    } else {
        l.t("Axis", "Axe")
    }
}

/// The command that edits the report for a matrix's expand and collapse.
pub const EXPAND: &str = "visual.expand";
/// The command that saves an org chart node's collapse or expand in the report.
pub const TOGGLE_NODE: &str = "visual.toggle_node";

/// In the editing view, a matrix's expand and collapse (the row header's +/-, the right-click
/// Expand / Collapse entries, the header's Expand all down one level, Go to the next level and
/// Drill up) are edits of the report, saved with the file as Desktop saves them, and undone
/// like any edit: `visual.expand` instead of the reader's `view.interact`. So is a BIcraft Org
/// Chart node's collapse button (`tree_toggle`: `visual.toggle_node`, which saves `tree.toggled`
/// as the visual's TypeScript persists it in Desktop). A reader (or a session that may not edit
/// the report) keeps the reader's state. True when the action went to the edit command.
pub fn route(app: &mut App, action: &Value) -> bool {
    let Some(kind) = action.get("action").and_then(Value::as_str) else {
        return false;
    };
    let (Some(page), Some(visual)) = (
        action.get("page").and_then(Value::as_str),
        action.get("visual").and_then(Value::as_str),
    ) else {
        return false;
    };
    let drill = visuals(app)
        .into_iter()
        .find(|(n, ..)| *n == visual)
        .map(|(_, _, d, _)| d.clone())
        .unwrap_or(Value::Null);
    let matrix = drill.get("matrix").and_then(Value::as_bool) == Some(true);
    let mut p = json!({"page": page, "visual": visual});
    let mut id = EXPAND;
    match kind {
        "tree_toggle" => {
            p["id"] = action.get("id").cloned().unwrap_or(Value::Null);
            id = TOGGLE_NODE;
        }
        "matrix_expand" | "matrix_collapse" => {
            for k in ["path", "level", "all", "role"] {
                if let Some(x) = action.get(k).filter(|x| !x.is_null()) {
                    p[k] = x.clone();
                }
            }
            if kind == "matrix_collapse" {
                p["collapse"] = json!(true);
            }
        }
        "drill_expand" | "drill_next" | "drill_up" if matrix => {
            p["step"] = json!(match kind {
                "drill_expand" => "expand_all",
                "drill_next" => "next",
                _ => "up",
            });
            // the role the header chose ("Drill on"), else the one the snapshot describes
            if let Some(r) = action
                .get("role")
                .filter(|r| r.is_string())
                .or_else(|| drill.get("role").filter(|r| r.is_string()))
            {
                p["role"] = r.clone();
            }
        }
        _ => return false,
    }
    if app.reads_only() || crate::ribbon::state(app, id).is_err() {
        return false;
    }
    app.last_action = Some(action.clone());
    app.run(crate::actions::Call { id, params: p }, crate::app::Then::Nothing)
}

/// The action a click on `h` sends, copied.
fn copied(h: &bicraft_render::hits::Hit) -> Option<Value> {
    #[cfg(test)]
    crate::tests::HIT_WORK.with(|n| n.set(n.get() + 1));
    h.action_for(false)
}

/// A matrix row header's +/- button over the page drawn: (visual, hit rectangle in report pixels,
/// expanded, member path, the action it sends).
fn plus_minus(app: &App) -> Vec<(String, Rect, bool, Vec<Value>, Value)> {
    let Some((_, Ok(img))) = app.shown.as_ref() else {
        return Vec::new();
    };
    img.hits
        .iter()
        .take(20_000)
        .filter_map(|h| {
            // every hit of the page, each frame: only a +/- button's action is copied
            let bicraft_render::hits::HitAction::Send { action, .. } = &h.action else {
                return None;
            };
            let open = match action.get("action").and_then(Value::as_str)? {
                "matrix_collapse" => true,
                "matrix_expand" => false,
                _ => return None,
            };
            let a = copied(h)?;
            let path = a.get("path")?.as_array()?.clone();
            let (x, y, w, hh) = h.shape.bounds();
            let r = Rect::from_min_size(egui::pos2(x, y), Vec2::new(w, hh));
            Some((h.visual.clone(), r, open, path, a))
        })
        .take(500)
        .collect()
}

/// The +/- buttons of matrix `visual` in view, in words: a name, a label and the action of each.
pub(crate) fn rows_worded(app: &App, visual: &str) -> Vec<(String, String, Value)> {
    let l = app.lang;
    let mine = plus_minus(app).into_iter().filter(|(v, ..)| v == visual);
    mine.map(|(_, _, open, path, action)| {
        let name = format!("row/{}", Value::Array(path.clone()));
        (name, fold_words(l, open, &path), action)
    })
    .collect()
}

/// What a +/- button does, with the member it is of.
fn fold_words(l: Lang, open: bool, path: &[Value]) -> String {
    let words = path_words(l, path);
    if open {
        crate::tr!(l, "Collapse {words}", "Réduire {words}", words)
    } else {
        crate::tr!(l, "Expand {words}", "Développer {words}", words)
    }
}

/// A member path as the words of a +/- button's label (`North › Bikes`).
fn path_words(l: Lang, path: &[Value]) -> String {
    path.iter()
        .take(8)
        .map(|x| match x {
            Value::String(s) => crate::app::clip(s, 40),
            Value::Null => l.t("(Blank)", "(Vide)").to_string(),
            other => crate::app::clip(&other.to_string(), 40),
        })
        .collect::<Vec<_>>()
        .join(" › ")
}

/// The matrices' +/- buttons as widgets over the drawn page: each one labelled for the
/// accessibility tree ("Expand North", "Collapse North › Bikes") and clickable like the drawn
/// icon (the same action, [`route`]d). Returns whether the pointer is on one.
pub fn expand_buttons(app: &mut App, ui: &Ui, page_rect: Rect, zoom: f32) -> bool {
    let l = app.lang;
    let to_screen = |r: Rect| Rect::from_min_size(page_rect.min + r.min.to_vec2() * zoom, r.size() * zoom);
    let mut on = false;
    let mut send = None;
    for (visual, r, open, path, action) in plus_minus(app) {
        let screen = to_screen(r);
        if !page_rect.intersects(screen) {
            continue;
        }
        let words = path_words(l, &path);
        let label = fold_words(l, open, &path);
        let id = ui.scope_id().with(("bicraft-matrix-pm", &visual, &words));
        let resp = ui.interact(screen, id, Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
        if resp.hovered() {
            on = true;
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.on_hover_text(&label).clicked() {
            send = Some(action);
        }
    }
    if let Some(a) = send {
        app.popup = None;
        app.interact(a);
    }
    on
}

/// What a reader can do with visual `visual`'s levels from the report in words (`crate::outline`), as
/// its header and its menu offer it: each action's name, its words and the action. Drill down and
/// drill through act on the one point selected.
pub fn worded(app: &App, visual: &str) -> Vec<(String, String, Value)> {
    let l = app.lang;
    let mut out = Vec::new();
    let Some(page) = page_name(app) else { return out };
    let Some((all, interaction)) = visual_of(app, visual) else {
        return out;
    };
    let point = one_selected(&interaction);
    if all.is_object() {
        let (role, drill) = drill_on(app, visual, &all);
        let flag = |k: &str| drill.get(k).and_then(Value::as_bool) == Some(true);
        let mut add = |name: &str, label: &str, on: bool| {
            if on {
                let mut a = json!({"action": name, "page": page, "visual": visual});
                if let Some(r) = &role {
                    a["role"] = json!(r);
                }
                out.push((name.to_string(), label.to_string(), a));
            }
        };
        add("drill_up", Icon::Up.label(l, false), flag("can_up"));
        add(
            "drill_down",
            Icon::label_selection(l),
            point.is_some() && flag("can_down"),
        );
        add("drill_next", Icon::Next.label(l, false), flag("can_next"));
        add("drill_expand", Icon::Expand.label(l, false), flag("can_expand"));
    }
    if let Some(p) = &point {
        for t in drillthrough_targets(&interaction, p).into_iter().take(50) {
            let other = t.get("report").filter(|r| r.is_string());
            if t.get("cross_report").and_then(Value::as_bool) == Some(true) && other.is_none() {
                continue;
            }
            let target = t.get("page").cloned().unwrap_or(Value::Null);
            let label = t.get("label").and_then(Value::as_str).unwrap_or("");
            let mut a = json!({"action": "drillthrough", "page": page, "visual": visual,
                               "point": p, "target": target});
            if let Some(r) = other {
                a["report"] = r.clone();
            }
            let words = crate::tr!(
                l,
                "Drill through to {page}",
                "Extraire vers {page}",
                page = crate::app::clip(label, 60)
            );
            out.push((format!("drillthrough/{target}/{}", a["report"]), words, a));
        }
    }
    out
}

/// The pages a visual's `interaction` drills through to from point `p`: those one of whose fields
/// the point holds.
fn drillthrough_targets(interaction: &Value, p: &Value) -> Vec<Value> {
    let cs: Vec<u64> = p
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| e.get("c").and_then(Value::as_u64))
        .collect();
    interaction
        .get("drillthrough")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|t| {
            t.get("columns")
                .and_then(Value::as_array)
                .is_some_and(|c| c.iter().filter_map(Value::as_u64).any(|c| cs.contains(&c)))
        })
        .cloned()
        .collect()
}

/// The point of a hit (`select` hits), `None` for other regions and the mark of a measure alone.
fn point_of(hit: &bicraft_render::hits::Hit) -> Option<Value> {
    match &hit.action {
        bicraft_render::hits::HitAction::Send { action, .. }
            if action.get("action") == Some(&json!("select")) =>
        {
            action
                .get("point")
                .filter(|p| p.as_array().is_none_or(|p| !p.is_empty()))
                .cloned()
        }
        _ => None,
    }
}

/// A mark's point, and all its points when it stands for several (null: the one).
pub(crate) type Mark = (Value, Value);

/// The point and points a click on `hit` selects.
fn mark_of(hit: &bicraft_render::hits::Hit) -> Option<Mark> {
    let bicraft_render::hits::HitAction::Send { action, .. } = &hit.action else {
        return None;
    };
    Some((
        point_of(hit)?,
        action.get("points").cloned().unwrap_or(Value::Null),
    ))
}

/// The drill, matrix and drillthrough entries of the visual's right-click menu (above its
/// commands): what they do depends on the region right-clicked ([`DrillUi::menu_hit`]).
pub fn menu(app: &mut App, ui: &mut Ui, visual: &str) {
    let l = app.lang;
    let Some(page) = page_name(app) else { return };
    let Some((all, interaction)) = visual_of(app, visual) else {
        return;
    };
    // a matrix drills the role its header shows ("Drill on": Rows or Columns)
    let (role, drill) = if all.is_object() {
        drill_on(app, visual, &all)
    } else {
        (None, Value::Null)
    };
    let hit = app.drill.menu_hit.clone().filter(|h| h.visual == visual);
    let point = hit.as_ref().and_then(point_of);
    let row = hit.as_ref().and_then(|h| match &h.action {
        bicraft_render::hits::HitAction::Menu(m) if m.get("kind") == Some(&json!("matrix_row")) => {
            Some(m.clone())
        }
        _ => None,
    });
    let flag = |k: &str| drill.get(k).and_then(Value::as_bool) == Some(true);
    let base = json!({"page": page, "visual": visual});
    let with_role = |action: &str, extra: Value| {
        let mut a = base.clone();
        a["action"] = json!(action);
        if let (Some(o), Value::Object(e)) = (a.as_object_mut(), extra) {
            o.extend(e);
        }
        if let Some(r) = &role {
            a["role"] = json!(r);
        }
        a
    };
    let with = |action: &str, extra: Value| {
        let mut a = base.clone();
        a["action"] = json!(action);
        if let (Some(o), Value::Object(e)) = (a.as_object_mut(), extra) {
            o.extend(e);
        }
        a
    };
    let mut send: Option<Value> = None;
    let mut any = false;
    if drill.is_object() {
        any = true;
        let why = if flag("can_down") && point.is_none() {
            l.t(
                "Right-click a point of the visual.",
                "Faites un clic droit sur un point du visuel.",
            )
        } else {
            no_level(l)
        };
        let item = |ui: &mut Ui, text: &str, on: bool| {
            let why = if text == l.t("Drill down", "Descendre") {
                why
            } else {
                no_level(l)
            };
            ui.add_enabled(on, egui::Button::new(text)).why(on, why).clicked()
        };
        if item(
            ui,
            l.t("Drill down", "Descendre"),
            point.is_some() && flag("can_down"),
        ) && let Some(p) = &point
        {
            send = Some(with_role("drill_down", json!({"point": p})));
        }
        if item(ui, l.t("Drill up", "Remonter"), flag("can_up")) {
            send = Some(with_role("drill_up", json!({})));
        }
        if item(
            ui,
            l.t("Show next level", "Afficher le niveau suivant"),
            flag("can_next"),
        ) {
            send = Some(with_role("drill_next", json!({})));
        }
        if item(
            ui,
            l.t("Expand to next level", "Développer au niveau suivant"),
            flag("can_expand"),
        ) {
            send = Some(with_role("drill_expand", json!({})));
        }
    }
    if let Some(r) = &row {
        any = true;
        let path = r.get("path").cloned().unwrap_or(Value::Null);
        let depth = path.as_array().map_or(1, Vec::len).max(1);
        let level = json!(depth - 1);
        ui.separator();
        ui.menu_button(l.t("Expand", "Développer"), |ui| {
            if ui.button(l.t("Selection", "Sélection")).clicked() {
                send = Some(with("matrix_expand", json!({"path": path})));
                ui.close();
            }
            if ui.button(l.t("Entire level", "Niveau entier")).clicked() {
                send = Some(with("matrix_expand", json!({"level": level})));
                ui.close();
            }
            if ui.button(l.t("All", "Tout")).clicked() {
                send = Some(with("matrix_expand", json!({"all": true})));
                ui.close();
            }
        });
        ui.menu_button(l.t("Collapse", "Réduire"), |ui| {
            if ui.button(l.t("Selection", "Sélection")).clicked() {
                send = Some(with("matrix_collapse", json!({"path": path})));
                ui.close();
            }
            if ui.button(l.t("Entire level", "Niveau entier")).clicked() {
                send = Some(with("matrix_collapse", json!({"level": level})));
                ui.close();
            }
            if ui.button(l.t("All", "Tout")).clicked() {
                send = Some(with("matrix_collapse", json!({"all": true})));
                ui.close();
            }
        });
    }
    // drillthrough: the pages one of whose fields the point holds
    if let Some(p) = &point {
        let usable = drillthrough_targets(&interaction, p);
        if !usable.is_empty() {
            any = true;
            ui.separator();
            ui.menu_button(l.t("Drill through", "Extraire"), |ui| {
                for t in usable.iter().take(50) {
                    let label = t.get("label").and_then(Value::as_str).unwrap_or("");
                    let cross = t.get("cross_report").and_then(Value::as_bool) == Some(true);
                    // another report's page names its file; a page of this report set as a
                    // cross-report target is for other reports
                    let other = t.get("report").filter(|r| r.is_string());
                    let text = match t.get("report_label").and_then(Value::as_str) {
                        Some(file) if other.is_some() => format!("{} ({file})", crate::app::clip(label, 60)),
                        _ => crate::app::clip(label, 60),
                    };
                    let r = ui.add_enabled(!cross || other.is_some(), egui::Button::new(text));
                    if cross && other.is_none() {
                        r.why_disabled(l.t(
                            "This page is a cross-report drillthrough target: other reports drill through to it.",
                            "Cette page est une cible d'extraction entre rapports : d'autres rapports y mènent.",
                        ));
                    } else if r.clicked() {
                        let target = t.get("page").cloned().unwrap_or(Value::Null);
                        let mut extra = json!({"point": p, "target": target});
                        if let Some(rep) = other {
                            extra["report"] = rep.clone();
                        }
                        send = Some(with("drillthrough", extra));
                        ui.close();
                    }
                }
            });
        }
    }
    if any {
        ui.separator();
    }
    if let Some(a) = send {
        ui.close();
        app.interact(a);
    }
}

/// The file name a path or workspace path ends with, compared without case.
fn file_name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_lowercase()
}

/// A `view.interact` answer that leads to another report: a cross-report drillthrough's
/// handoff (`cross_report`) or a Back to the source report (`cross_back`). The other report
/// opens (its tab when it is already open: a file of the disk on the desktop, of the server's
/// workspace in the browser) and gets the action once its snapshot is there ([`cross_ready`]).
pub fn interacted(app: &mut App, v: &Value) {
    let (file, action) = if let Some(h) = v.get("cross_report").filter(|h| h.is_object()) {
        let mut a = json!({"action": "drillthrough_apply"});
        a["target"] = h.get("page").cloned().unwrap_or(Value::Null);
        for k in ["values", "point", "context", "source"] {
            a[k] = h.get(k).cloned().unwrap_or(Value::Null);
        }
        (h.get("report").and_then(Value::as_str), a)
    } else if let Some(b) = v.get("cross_back").filter(|b| b.is_object()) {
        let a = json!({"action": "page", "page": b.get("page").cloned().unwrap_or(Value::Null)});
        (b.get("report").and_then(Value::as_str), a)
    } else {
        return;
    };
    let Some(file) = file.filter(|f| !f.trim().is_empty()).map(str::to_string) else {
        return;
    };
    app.drill.cross_wait = Some((file_name(&file), action));
    match app.origin.clone() {
        Some(crate::source::Origin::Local { .. } | crate::source::Origin::New { .. }) | None => {
            app.open_path(std::path::Path::new(&file));
        }
        Some(_) => app.open_ws_file(&file),
    }
    cross_ready(app);
}

/// Sends the waiting cross-report step when the report shown is the one it waits for.
pub fn cross_ready(app: &mut App) {
    let Some((want, _)) = &app.drill.cross_wait else {
        return;
    };
    let here = app.loaded.as_ref().and_then(|l| {
        l.snap
            .pointer("/source/path")
            .and_then(Value::as_str)
            .map(file_name)
    });
    if here.as_deref() != Some(want.as_str()) {
        return;
    }
    if let Some((_, a)) = app.drill.cross_wait.take() {
        app.interact(a);
    }
}

/// Report-page tooltips: while the pointer rests on a point of a visual with a tooltip page,
/// asks the engine for that page under the point's context, then draws it small under the
/// pointer instead of the default tooltip. Returns whether the hovered point has a tooltip page
/// (the default tooltip is then not shown).
pub fn tooltip(app: &mut App, ui: &Ui, resp: &Response, hit: Option<&bicraft_render::hits::Hit>) -> bool {
    let now = ui.input(|i| i.time);
    let target = hit.and_then(|h| {
        let point = mark_of(h)?;
        let (_, _, _, ix) = visuals(app).into_iter().find(|(n, ..)| *n == h.visual)?;
        let page = ix.get("tooltip_page")?.as_str()?.to_string();
        Some((h.visual.clone(), point, page))
    });
    let Some((visual, point, tip_page)) = target else {
        app.drill.hover = None;
        if app.drill.asked.take().is_some()
            && let Some(page) = page_name(app)
        {
            app.interact(json!({"action": "tooltip", "page": page, "visual": "", "point": null}));
        }
        return false;
    };
    // the dwell: a new point restarts it
    let since = match &app.drill.hover {
        Some((v, p, t)) if *v == visual && *p == point => *t,
        _ => {
            app.drill.hover = Some((visual.clone(), point.clone(), now));
            now
        }
    };
    let asked = app
        .drill
        .asked
        .as_ref()
        .is_some_and(|(v, p)| *v == visual && *p == point);
    if !asked {
        if now - since >= DWELL || app.sync_rendering() {
            if let Some(page) = page_name(app) {
                let (one, all) = &point;
                let mut a = json!({"action": "tooltip", "page": page, "visual": visual, "point": one});
                if !all.is_null() {
                    a["points"] = all.clone();
                }
                app.interact(a);
                app.drill.asked = Some((visual.clone(), point.clone()));
            }
        } else {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(DWELL));
        }
        return true;
    }
    // the snapshot under the point's context has arrived: draw its tooltip page
    let Some(loaded) = app.loaded.clone() else {
        return true;
    };
    let shown = loaded.snap.pointer("/interaction/tooltip");
    let ready = shown.is_some_and(|t| {
        t.get("visual").and_then(Value::as_str) == Some(visual.as_str())
            && t.get("point") == Some(&point.0)
            && t.get("points").unwrap_or(&Value::Null) == &point.1
    });
    if !ready {
        return true;
    }
    let Some(index) = app.page_names().iter().position(|p| p.0 == tip_page) else {
        return true;
    };
    let key = (loaded.seq, index);
    if app.drill.tip_tex.as_ref().map(|t| t.0) != Some(key) {
        let pv = loaded.snap.pointer(&format!("/report/pages/{index}"));
        let dim = |k: &str, d: f64| {
            pv.and_then(|p| p.get(k))
                .and_then(Value::as_f64)
                .filter(|x| x.is_finite() && *x > 0.0)
                .unwrap_or(d)
        };
        let w = dim("width", 320.0) as f32;
        let scale = (MAX_TIP_W / w).min(1.0);
        let ppp = ui.ctx().pixels_per_point();
        let faces = app.faces.shared();
        let fonts = app
            .drill
            .fonts
            .get_or_insert_with(|| crate::pages::font_book_with(faces));
        let img = crate::pages::render(
            &loaded.snap,
            &loaded.assets,
            fonts,
            Key::new(loaded.seq, index, scale * ppp).with_contrast(app.prefs.report_contrast),
        );
        if let Ok(img) = img {
            let ci = egui::ColorImage::from_rgba_premultiplied(
                [img.width as usize, img.height as usize],
                &img.rgba,
            );
            let tex = ui
                .ctx()
                .load_texture("bicraft-tooltip-page", ci, TextureOptions::LINEAR);
            // the image's own size, so that it is not resampled (blurred) when shown
            let size = Vec2::new(img.width as f32, img.height as f32) / ppp.max(1e-3);
            app.drill.tip_tex = Some((key, tex, size));
        }
    }
    if let Some((_, tex, size)) = &app.drill.tip_tex {
        let (id, size) = (tex.id(), *size);
        let name = app.lang.t("Report page tooltip", "Info-bulle de page de rapport");
        let _ = resp.clone().on_hover_ui_at_pointer(|ui| {
            let r = ui.add(egui::Image::new((id, size)));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, name));
        });
    }
    true
}

/// Takes the snapshot of the hit under the pointer at a right click, for [`menu`].
pub fn remember_menu_hit(app: &mut App, hit: Option<bicraft_render::hits::Hit>) {
    app.drill.menu_hit = hit;
}

/// Whether the page shown has a tooltip page drawn (tests).
pub fn tooltip_drawn(app: &App) -> bool {
    app.drill.tip_tex.is_some()
}
