//! The Layout mode of one of BIcraft's visuals (docs/formats/visual-zones.md): its title, its
//! legend, its chart, the room of its axes and its notice show as outlines on the page, moved and
//! resized by the mouse, a finger or the keyboard, snapping to one another and to the visual. The
//! Format pane shows the numbers as they change; one gesture is one `visual.format`, so one undo
//! step. The mode is the window's own; where the zones stand is the renderer's
//! (`bicraft_render::zones`).
//!
//! Role: edit visual (ui)

use bicraft_render::zones::Zones;
use egui::{
    CornerRadius, CursorIcon, EventFilter, Id, Key, Modifiers, Pos2, Rect, Sense, Stroke, StrokeKind, Ui,
    Vec2, pos2, vec2,
};
use serde_json::{Value, json};

use crate::App;
use crate::canvas::Handle;
use crate::i18n::Lang;
use crate::icons::Icon;
use crate::ribbon::VisualSel;
use crate::theme::Tokens;

/// How near an edge the pointer takes its handle, and a finger (points on the screen).
const GRIP: f32 = 7.0;
const FINGER: f32 = 20.0;
/// How near an edge snaps to another (points on the screen).
const SNAP: f32 = 6.0;
/// The least side of a zone, in percent of the visual.
pub(crate) const LEAST: f32 = 3.0;
/// What an arrow moves, and with Shift (percent of the visual).
const STEP: f32 = 1.0;
const STRIDE: f32 = 5.0;

/// A zone the mode shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    Chart,
    Beside,
    Under,
    Notice,
    Legend,
    Title,
}

impl Part {
    pub fn label(self, l: Lang) -> &'static str {
        match self {
            Part::Chart => l.t("Chart zone", "Zone du graphique"),
            Part::Beside => l.t("Names beside the chart", "Noms à côté du graphique"),
            Part::Under => l.t("Names under the chart", "Noms sous le graphique"),
            Part::Notice => l.t("Notice zone", "Zone de l'avis"),
            Part::Legend => l.t("Legend zone", "Zone de la légende"),
            Part::Title => l.t("Title zone", "Zone du titre"),
        }
    }

    /// The format object that keeps it.
    fn object(self) -> &'static str {
        match self {
            Part::Chart => "idChartZone",
            Part::Beside | Part::Under => "idAxesZone",
            Part::Notice => "idNoticeZone",
            Part::Legend => "idLegendZone",
            Part::Title => "idTitleZone",
        }
    }

    /// The settings that go back to automatic with it.
    fn keys(self) -> &'static [&'static str] {
        match self {
            Part::Chart => &["x", "y", "width", "height"],
            Part::Beside => &["beside"],
            Part::Under => &["under"],
            Part::Notice => &["side", "size"],
            Part::Legend | Part::Title => &["side", "size", "x", "y", "width", "height", "over"],
        }
    }
}

/// A gesture: the zone in percent of the visual, as it was and as it is, by its handle (none: moved).
#[derive(Debug, Clone, PartialEq)]
struct Drag {
    part: Part,
    handle: Option<Handle>,
    start: Pos2,
    from: Rect,
    now: Rect,
    /// The lines it snapped to, in percent: down the visual, else across it.
    guides: Vec<(bool, f32)>,
}

/// What a gesture or a key gives a zone: its settings, and where it stands then.
type Change = (Part, Vec<(&'static str, Value)>, Rect);

/// The mode's state.
#[derive(Default)]
pub struct ZonesUi {
    /// The visual laid out by hand.
    of: Option<VisualSel>,
    /// Where its zones stand, for the snapshot they were read from.
    told: Option<(u64, String, Zones)>,
    drag: Option<Drag>,
}

/// Whether the mode is on.
pub fn on(app: &App) -> bool {
    app.zones.of.is_some()
}

/// Whether the selected visual can be laid out by hand, else why.
pub fn state(app: &App) -> Result<VisualSel, String> {
    let l = app.lang;
    crate::ribbon::state(app, "visual.format")?;
    let sel = app.cmd.visual.clone().ok_or_else(|| {
        l.t("Select a visual first.", "Sélectionnez d'abord un visuel.")
            .to_string()
    })?;
    let ours = crate::rich::snap_visual(app, &sel.page, &sel.visual).is_some_and(|v| {
        ["spec", "chart_pack", "bicraft_visual"]
            .iter()
            .any(|k| v.get(*k).is_some_and(Value::is_object))
    });
    if ours {
        Ok(sel)
    } else {
        Err(l
            .t(
                "Power BI places the zones of its own visuals: the Format pane has the legend's position, the title and the plot area.",
                "Power BI place lui-même les zones de ses visuels : le volet Format donne la position de la légende, le titre et la zone de traçage.",
            )
            .to_string())
    }
}

/// Turns the mode on for the selected visual, or off.
pub fn toggle(app: &mut App) {
    if on(app) {
        leave(app);
        return;
    }
    match state(app) {
        Ok(sel) => {
            app.zones = ZonesUi {
                of: Some(sel),
                ..ZonesUi::default()
            };
            app.canvas.gesture = None;
        }
        Err(why) => app.status = why,
    }
}

/// Escape: drops the gesture, else ends the mode; whether the mode took it.
pub fn escape(app: &mut App) -> bool {
    if !on(app) {
        return false;
    }
    if app.zones.drag.is_some() {
        drop_shown(app);
    } else {
        leave(app);
    }
    true
}

fn leave(app: &mut App) {
    drop_shown(app);
    app.zones = ZonesUi::default();
}

/// The mode's switch, in the ribbon and in the Format pane.
pub fn switch(app: &mut App, ui: &mut Ui, big: bool) {
    let l = app.lang;
    let st = state(app);
    let is_on = on(app);
    let label = l.t("Lay out by hand", "Disposer à la main");
    let r = if big {
        crate::widgets::toggle_button(ui, Icon::Move, label, st.is_ok() || is_on, is_on, true)
    } else {
        crate::widgets::small_button(ui, Icon::Move, label, st.is_ok() || is_on, is_on)
    };
    crate::widgets::switches(&r, is_on);
    let tip = match st {
        Ok(_) => l
            .t(
                "Show the zones of the visual (title, legend, chart, axes) and move them on the page",
                "Afficher les zones du visuel (titre, légende, graphique, axes) et les déplacer sur la page",
            )
            .to_string(),
        Err(why) => why,
    };
    if r.on_hover_text(tip).clicked() {
        toggle(app);
    }
}

/// Where the zones of the visual laid out stand on the page, read once per snapshot.
fn told(app: &mut App) -> Option<Zones> {
    let sel = app.zones.of.clone()?;
    let loaded = app.loaded.as_ref()?;
    if let Some((seq, name, z)) = &app.zones.told
        && *seq == loaded.seq
        && *name == sel.visual
    {
        return Some(z.clone());
    }
    let page = bicraft_render::find_page(&loaded.snap, &sel.page)?;
    let opts = bicraft_render::RenderOptions {
        // (the drawing itself is not used)
        scale: 0.1,
        raw: true,
        badges: false,
        zones_of: vec![sel.visual.clone()],
        ..Default::default()
    };
    let fonts = crate::pages::font_book();
    let img = bicraft_render::render_page(&loaded.snap, page, &*loaded.assets, &fonts, &opts).ok()?;
    let z = img.zones.into_iter().next()?;
    app.zones.told = Some((loaded.seq, sel.visual, z.clone()));
    Some(z)
}

/// The zones shown, each in percent of the visual, from the bottom one to the top one.
fn parts(z: &Zones) -> Vec<(Part, Rect)> {
    let [vx, vy, vw, vh] = z.whole;
    let pc = |b: [f64; 4]| {
        let x = |n: f64| ((n - vx) / vw.max(1.0) * 100.0) as f32;
        let y = |n: f64| ((n - vy) / vh.max(1.0) * 100.0) as f32;
        Rect::from_min_max(pos2(x(b[0]), y(b[1])), pos2(x(b[0] + b[2]), y(b[1] + b[3])))
    };
    let mut out = Vec::new();
    if let Some((c, a)) = z.chart.zip(z.around) {
        out.push((Part::Chart, pc(c)));
        let beside = if z.turned {
            [c[0] + c[2], c[1], a[0] + a[2] - c[0] - c[2], c[3]]
        } else {
            [a[0], c[1], c[0] - a[0], c[3]]
        };
        if beside[2] > 12.0 {
            out.push((Part::Beside, pc(beside)));
        }
        let under = [c[0], c[1] + c[3], c[2], a[1] + a[3] - c[1] - c[3]];
        if under[3] > 12.0 {
            out.push((Part::Under, pc(under)));
        }
    }
    for (part, b) in [
        (Part::Notice, z.notice),
        (Part::Legend, z.legend),
        (Part::Title, z.title),
    ] {
        if let Some(b) = b {
            out.push((part, pc(b)));
        }
    }
    out
}

/// The handles a zone has: every one for those placed freely, the edge beside the chart for the others.
fn has(part: Part, h: Option<Handle>, turned: bool) -> bool {
    match part {
        Part::Chart | Part::Legend | Part::Title => true,
        Part::Beside => h == Some(if turned { Handle::W } else { Handle::E }),
        Part::Under => h == Some(Handle::N),
        Part::Notice => h.is_none(),
    }
}

/// `from` moved by `d` percent by its handle, inside the visual.
pub(crate) fn moved(from: Rect, h: Option<Handle>, d: Vec2) -> Rect {
    let Some(h) = h else {
        let x = d.x.max(-from.min.x).min(100.0 - from.max.x);
        let y = d.y.max(-from.min.y).min(100.0 - from.max.y);
        return from.translate(vec2(x, y));
    };
    let mut r = from;
    if matches!(h, Handle::W | Handle::NW | Handle::SW) {
        r.min.x = (r.min.x + d.x).min(r.max.x - LEAST).max(0.0);
    }
    if matches!(h, Handle::E | Handle::NE | Handle::SE) {
        r.max.x = (r.max.x + d.x).max(r.min.x + LEAST).min(100.0);
    }
    if matches!(h, Handle::N | Handle::NW | Handle::NE) {
        r.min.y = (r.min.y + d.y).min(r.max.y - LEAST).max(0.0);
    }
    if matches!(h, Handle::S | Handle::SW | Handle::SE) {
        r.max.y = (r.max.y + d.y).max(r.min.y + LEAST).min(100.0);
    }
    r
}

/// How far the edges `mine` are from the nearest of `lines` within `near`, and that line.
fn nearest(mine: &[f32], lines: &[f32], near: f32) -> Option<(f32, f32)> {
    mine.iter()
        .flat_map(|m| lines.iter().map(move |l| (l - m, *l)))
        .filter(|(d, _)| d.abs() <= near)
        .min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
}

/// [`moved`], its edges brought to those of the visual, its middle and the `others` when they are near
/// (`near`: how near, across and down).
pub(crate) fn snapped(
    from: Rect,
    h: Option<Handle>,
    d: Vec2,
    others: &[Rect],
    near: Vec2,
) -> (Rect, Vec<(bool, f32)>) {
    let r = moved(from, h, d);
    let mut across = vec![0.0, 50.0, 100.0];
    let mut down = across.clone();
    for o in others {
        across.extend([o.min.x, o.max.x]);
        down.extend([o.min.y, o.max.y]);
    }
    let edges = |lo: f32, hi: f32, first: bool, last: bool| match (h.is_none(), first, last) {
        (true, ..) => vec![lo, (lo + hi) / 2.0, hi],
        (_, true, _) => vec![lo],
        (_, _, true) => vec![hi],
        _ => Vec::new(),
    };
    let is = |l: &[Handle]| h.is_some_and(|h| l.contains(&h));
    let x = nearest(
        &edges(
            r.min.x,
            r.max.x,
            is(&[Handle::W, Handle::NW, Handle::SW]),
            is(&[Handle::E, Handle::NE, Handle::SE]),
        ),
        &across,
        near.x,
    );
    let y = nearest(
        &edges(
            r.min.y,
            r.max.y,
            is(&[Handle::N, Handle::NW, Handle::NE]),
            is(&[Handle::S, Handle::SW, Handle::SE]),
        ),
        &down,
        near.y,
    );
    let by = d + vec2(x.map_or(0.0, |x| x.0), y.map_or(0.0, |y| y.0));
    let guides = x
        .map(|x| (true, x.1))
        .into_iter()
        .chain(y.map(|y| (false, y.1)))
        .collect();
    (moved(from, h, by), guides)
}

/// A number of the Format pane: a tenth of a percent.
fn tenth(n: f32) -> f64 {
    (f64::from(n) * 10.0).round() / 10.0
}

/// The settings that put `part` where `now` is, given by handle `h` from `from`: `side` the one it stands
/// at (`top`…, empty when it is placed freely or by itself nowhere).
pub(crate) fn edits(
    part: Part,
    h: Option<Handle>,
    side: &str,
    now: Rect,
    turned: bool,
) -> Vec<(&'static str, Value)> {
    let x = if turned { 100.0 - now.max.x } else { now.min.x };
    let place = || {
        vec![
            ("x", json!(tenth(x))),
            ("y", json!(tenth(now.min.y))),
            ("width", json!(tenth(now.width()))),
            ("height", json!(tenth(now.height()))),
        ]
    };
    match part {
        Part::Chart => place(),
        Part::Beside => {
            let edge = if turned { 100.0 - now.min.x } else { now.max.x };
            vec![("beside", json!(tenth(edge))), ("unit", json!("percent"))]
        }
        Part::Under => vec![
            ("under", json!(tenth(100.0 - now.min.y))),
            ("unit", json!("percent")),
        ],
        Part::Notice => vec![(
            "side",
            json!(if now.center().y < 50.0 { "top" } else { "bottom" }),
        )],
        Part::Legend | Part::Title => {
            // the edge beside the drawing: the size of its band, at the same side
            let size = match (side, h) {
                ("left", Some(Handle::E)) => Some(now.max.x),
                ("right", Some(Handle::W)) => Some(100.0 - now.min.x),
                ("top", Some(Handle::S)) => Some(now.max.y),
                ("bottom", Some(Handle::N)) => Some(100.0 - now.min.y),
                _ => None,
            };
            if let Some(n) = size {
                return vec![
                    ("side", json!(side)),
                    ("size", json!(tenth(n).max(1.0))),
                    ("unit", json!("percent")),
                ];
            }
            let mut out = vec![("side", json!("free"))];
            out.extend(place());
            out
        }
    }
}

/// The side a zone is drawn at: the one its edges touch most.
fn side_of(r: Rect) -> &'static str {
    if r.width() >= r.height() * 1.5 || r.width() > 80.0 {
        if r.center().y < 50.0 { "top" } else { "bottom" }
    } else if r.center().x < 50.0 {
        "left"
    } else {
        "right"
    }
}

/// The key the Format pane keeps a value under until the report has it.
fn pane_key(part: Part, key: &str) -> String {
    format!("{}.{key}", part.object())
}

/// Shows in the Format pane what the gesture gives.
fn show(app: &mut App, part: Part, l: &[(&'static str, Value)]) {
    for (k, v) in l {
        app.panes.format.pending.insert(pane_key(part, k), v.clone());
    }
}

/// Takes back what a gesture that is left showed there.
fn drop_shown(app: &mut App) {
    if let Some(d) = app.zones.drag.take() {
        for k in d.part.keys().iter().chain(&["unit"]) {
            app.panes.format.pending.remove(&pane_key(d.part, k));
        }
    }
}

/// Writes the settings `l` of `part`, one `visual.format`.
pub(crate) fn write(app: &mut App, part: Part, l: &[(&'static str, Value)]) {
    let Some(sel) = app.zones.of.clone() else {
        return;
    };
    let objects: Vec<Value> = l
        .iter()
        .map(|(k, v)| json!({"object": part.object(), "property": k, "value": v}))
        .collect();
    if crate::format_pane::send_tracked(app, &sel, "visual.format", json!({"objects": objects})) {
        show(app, part, l);
    }
}

/// A zone's place in words.
fn place_text(part: Part, r: Rect, l: Lang) -> String {
    crate::tr!(
        l,
        "{zone}: {x} % across, {y} % down, {w} % × {h} %",
        "{zone} : {x} % à l'horizontale, {y} % à la verticale, {w} % × {h} %",
        zone = part.label(l),
        x = r.min.x.round(),
        y = r.min.y.round(),
        w = r.width().round(),
        h = r.height().round()
    )
}

/// What could not be as it was set, in words; none when all is.
pub fn lost_text(z: &Zones, l: Lang) -> Option<String> {
    let none = z.lost.contains(&bicraft_render::zones::NO_LEGEND).then(|| {
        l.t(
            "The legend zone has no effect here: no legend is drawn. Names at the ends of the lines or beside the parts stand for it, or it is switched off.",
            "La zone de la légende est sans effet ici : aucune légende n'est dessinée. Les noms au bout des lignes ou à côté des parts en tiennent lieu, ou elle est désactivée.",
        )
        .to_string()
    });
    let names: Vec<&str> = z
        .lost
        .iter()
        .filter(|p| **p != bicraft_render::zones::NO_LEGEND)
        .map(|p| match *p {
            "legend" => l.t("the legend", "la légende"),
            "axes" => l.t("the room of the axes", "la place des axes"),
            "title" => l.t("the title", "le titre"),
            _ => l.t("the chart", "le graphique"),
        })
        .collect();
    let small = (!names.is_empty()).then(|| {
        crate::tr!(
            l,
            "Not enough room to keep as set: {parts}",
            "Pas assez de place pour garder tel quel : {parts}",
            parts = names.join(", ")
        )
    });
    let said: Vec<String> = small.into_iter().chain(none).collect();
    (!said.is_empty()).then(|| said.join(". "))
}

/// What the Format pane says of the zones of visual `sel` when one is set.
pub fn pane_note(app: &mut App, ui: &mut Ui, sel: &VisualSel, v: &Value) {
    let set = v.get("identity").and_then(Value::as_object).is_some_and(|i| {
        i.keys()
            .any(|k| bicraft_render::identity::ZONES.contains(&k.as_str()))
    });
    if !set {
        return;
    }
    let was = app.zones.of.replace(sel.clone());
    let z = told(app);
    app.zones.of = was;
    if let Some(text) = z.and_then(|z| lost_text(&z, app.lang)) {
        let t = Tokens::of(app.prefs.theme);
        ui.label(egui::RichText::new(format!("⚠ {text}")).color(t.text));
        ui.add_space(4.0);
    }
}

/// Draws the zones over the visual laid out (`page_rect` on screen at `zoom`) and moves them. Whether the
/// mode is on.
pub fn controls(app: &mut App, ui: &Ui, page_rect: Rect, zoom: f32) -> bool {
    let Some(sel) = app.zones.of.clone() else {
        return false;
    };
    // another visual selected takes the mode, none or one that is not ours ends it
    match state(app) {
        Ok(now) if now == sel => {}
        Ok(now) => {
            drop_shown(app);
            app.zones = ZonesUi {
                of: Some(now),
                ..ZonesUi::default()
            };
        }
        Err(_) => {
            leave(app);
            return false;
        }
    }
    let Some(z) = told(app) else { return true };
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let at = |n: f64| n as f32 * zoom;
    let whole = Rect::from_min_size(
        page_rect.min + vec2(at(z.whole[0]), at(z.whole[1])),
        vec2(at(z.whole[2]).max(1.0), at(z.whole[3]).max(1.0)),
    );
    let screen = |r: Rect| {
        let p = |q: Pos2| whole.min + vec2(q.x / 100.0 * whole.width(), q.y / 100.0 * whole.height());
        Rect::from_min_max(p(r.min), p(r.max))
    };
    let list = parts(&z);
    let painter = ui.painter().with_clip_rect(page_rect.expand(8.0));
    let touched = ui.input(|i| i.any_touches());
    let grip = if touched { FINGER } else { GRIP };
    let mut act: Option<Change> = None;
    for (part, r) in &list {
        let (part, r) = (*part, *r);
        let id = Id::unique(("bicraft-zone", &sel.visual, part));
        let here = screen(r);
        let resp = ui.interact(here.expand(grip / 2.0), id, Sense::click_and_drag());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, place_text(part, r, l)));
        let handle_at = |p: Pos2| {
            Handle::ALL
                .into_iter()
                .filter(|h| has(part, Some(*h), z.turned))
                .map(|h| (h, edge_distance(h, here, p)))
                .filter(|(_, d)| *d <= grip)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(h, _)| h)
        };
        if resp.drag_started_by(egui::PointerButton::Primary)
            && let Some(p) = ui.input(|i| i.pointer.press_origin())
        {
            let handle = handle_at(p);
            if has(part, handle, z.turned) {
                app.zones.drag = Some(Drag {
                    part,
                    handle,
                    start: p,
                    from: r,
                    now: r,
                    guides: Vec::new(),
                });
            }
            resp.request_focus();
        }
        if resp.clicked() {
            resp.request_focus();
        }
        if let Some(p) = resp.hover_pos()
            && app.zones.drag.is_none()
        {
            ui.ctx().set_cursor_icon(match handle_at(p) {
                Some(h) => h.cursor(),
                None if has(part, None, z.turned) => CursorIcon::Grab,
                None => CursorIcon::Default,
            });
        }
        if let Some(mut d) = app.zones.drag.clone().filter(|d| d.part == part)
            && (resp.dragged() || resp.drag_stopped())
        {
            if let Some(p) = resp.interact_pointer_pos() {
                let by = (p - d.start) / vec2(whole.width(), whole.height()) * 100.0;
                let others: Vec<Rect> = list.iter().filter(|(o, _)| *o != part).map(|x| x.1).collect();
                let near = if ui.input(|i| i.modifiers.alt) {
                    Vec2::ZERO
                } else {
                    vec2(SNAP / whole.width(), SNAP / whole.height()) * 100.0
                };
                (d.now, d.guides) = snapped(d.from, d.handle, by, &others, near);
            }
            let e = edits(part, d.handle, side_of(d.from), d.now, z.turned);
            app.status = place_text(part, d.now, l);
            if resp.drag_stopped() {
                app.zones.drag = None;
                if d.now != d.from {
                    act = Some((part, e, d.now));
                }
            } else {
                show(app, part, &e);
                app.zones.drag = Some(d);
            }
            ui.ctx().request_repaint();
        }
        let focus = resp.has_focus();
        if focus && let Some(x) = keyed(ui, id, part, r, &z) {
            act = Some(x);
        }
        let now = app
            .zones
            .drag
            .as_ref()
            .filter(|d| d.part == part)
            .map_or(r, |d| d.now);
        let shown = screen(now);
        let names = matches!(part, Part::Beside | Part::Under | Part::Notice);
        let color = if names { t.guide } else { t.ring };
        let live = focus || resp.hovered() || now != r;
        let width = if live { 2.0 } else { 1.0 };
        let corners = [
            shown.left_top(),
            shown.right_top(),
            shown.right_bottom(),
            shown.left_bottom(),
            shown.left_top(),
        ];
        painter.extend(egui::Shape::dashed_line(
            &corners,
            Stroke::new(width, color),
            5.0,
            3.0,
        ));
        if live {
            let veil = egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 28);
            painter.rect_filled(shown, CornerRadius::ZERO, veil);
            for h in Handle::ALL.into_iter().filter(|h| has(part, Some(*h), z.turned)) {
                let b = Rect::from_center_size(h.pos(shown), Vec2::splat(7.0));
                painter.rect_filled(b, CornerRadius::same(1), t.handle_fill);
                painter.rect_stroke(
                    b,
                    CornerRadius::same(1),
                    Stroke::new(1.0, t.handle_stroke),
                    StrokeKind::Inside,
                );
            }
        }
        if focus {
            crate::gantt_ui::focus_ring(ui, shown);
        }
        // its name, over its own corner
        let font = egui::FontId::proportional(11.0);
        let g = painter.layout_no_wrap(part.label(l).to_string(), font, t.handle_stroke);
        // (that of the names would stand on them)
        if live || (!names && g.size().x + 8.0 <= shown.width()) {
            let tag = Rect::from_min_size(shown.min, g.size() + vec2(8.0, 2.0));
            painter.rect_filled(tag, CornerRadius::ZERO, t.handle_fill);
            painter.galley(tag.min + vec2(4.0, 1.0), g, t.handle_stroke);
        }
        if let Some(d) = app.zones.drag.as_ref().filter(|d| d.part == part) {
            for (down, n) in &d.guides {
                let line = if *down {
                    Rect::from_min_max(pos2(*n, 0.0), pos2(*n, 100.0))
                } else {
                    Rect::from_min_max(pos2(0.0, *n), pos2(100.0, *n))
                };
                let b = screen(line);
                painter.extend(egui::Shape::dashed_line(
                    &[b.min, b.max],
                    Stroke::new(1.0, t.guide),
                    4.0,
                    3.0,
                ));
            }
        }
    }
    if let Some((part, e, r)) = act {
        write(app, part, &e);
        app.status = place_text(part, r, l);
        crate::keyboard::say(ui, &app.status.clone());
    }
    true
}

/// How far `p` is from handle `h` of `r`: from the whole edge for a side, from the point for a corner.
fn edge_distance(h: Handle, r: Rect, p: Pos2) -> f32 {
    let (a, b) = match h {
        Handle::N => (r.left_top(), r.right_top()),
        Handle::S => (r.left_bottom(), r.right_bottom()),
        Handle::W => (r.left_top(), r.left_bottom()),
        Handle::E => (r.right_top(), r.right_bottom()),
        // (a corner before the edges it ends)
        _ => return (h.pos(r).distance(p) - 2.0).max(0.0) * 0.8,
    };
    let near = pos2(p.x.max(a.x).min(b.x), p.y.max(a.y).min(b.y));
    near.distance(p)
}

/// What the keys pressed do to the zone with the focus: the arrows move it, with Shift by more, with Ctrl
/// and Shift its size; Delete gives it back its own place.
fn keyed(ui: &Ui, id: Id, part: Part, r: Rect, z: &Zones) -> Option<Change> {
    let filter = EventFilter {
        horizontal_arrows: true,
        vertical_arrows: true,
        escape: true,
        ..Default::default()
    };
    ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
    let press = |m: Modifiers, k: Key| ui.input_mut(|i| i.consume_key(m, k));
    if press(Modifiers::NONE, Key::Delete) || press(Modifiers::NONE, Key::Backspace) {
        let e = part.keys().iter().map(|k| (*k, Value::Null)).collect();
        return Some((part, e, r));
    }
    let (mut by, mut size) = (Vec2::ZERO, Vec2::ZERO);
    for (k, v) in [
        (Key::ArrowLeft, vec2(-1.0, 0.0)),
        (Key::ArrowRight, vec2(1.0, 0.0)),
        (Key::ArrowUp, vec2(0.0, -1.0)),
        (Key::ArrowDown, vec2(0.0, 1.0)),
    ] {
        if press(Modifiers::COMMAND | Modifiers::SHIFT, k) {
            size += v * STEP;
        } else if press(Modifiers::SHIFT, k) {
            by += v * STRIDE;
        } else if press(Modifiers::NONE, k) {
            by += v * STEP;
        }
    }
    let d = by + size;
    if d == Vec2::ZERO {
        return None;
    }
    let h = match part {
        Part::Beside => Some(if z.turned { Handle::W } else { Handle::E }),
        Part::Under => Some(Handle::N),
        _ => (size != Vec2::ZERO).then_some(Handle::SE),
    };
    // (the notice goes from one side to the other)
    let d = if part == Part::Notice {
        vec2(0.0, d.y * 100.0)
    } else {
        d
    };
    let now = moved(r, h, d);
    (now != r).then(|| (part, edits(part, h, side_of(r), now, z.turned), now))
}
