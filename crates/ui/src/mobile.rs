//! The mobile layout view (docs/dev/interface.md, "Mobile layout"), as Power BI Desktop's View ›
//! Mobile layout: the page's phone canvas, portrait, 324 points wide and 3600 high with a grid of
//! 18 × 20 cells, as Power BI Desktop 2.159.1231.0 draws it (docs/gaps.md G72), and the
//! **Page visuals** pane in the Data pane's place, listing the page's visuals with their
//! appearance (shown or hidden) and whether they are on the phone canvas.
//!
//! - A visual dragged from the pane onto the phone canvas, or double-clicked there, is placed on
//!   it (`visual.mobile`), snapped to the grid, on top of the others.
//! - On the phone canvas the gestures are the report canvas's (`crate::canvas`): click and
//!   Ctrl+click select, a drag moves, the eight handles resize (Shift keeps the ratio), the
//!   arrows nudge, snapped to the other visuals' edges and, with View › Snap to grid on, to the
//!   18 × 20 grid as Desktop 2.160.1151.0 snaps its phone canvas (Alt: free);
//!   each is one `visual.mobile`, one undo step.
//! - Delete, the X at the selected visual's top right or its menu's Remove from mobile layout
//!   takes it off the phone canvas (`visual.mobile {layout: null}`); the visual stays on the
//!   page.
//! - Copy, paste and duplicate (`visual.copy`, `visual.paste` / `visual.duplicate {mobile: true}`)
//!   make a new visual of the page that goes on the phone canvas too; Auto-create and Remove all
//!   (`visual.mobile_auto`, `visual.mobile_remove_all`) lay out or empty it. Cut and group stay
//!   the desktop canvas's.
//! - The Format pane formats the selected visual for the phone only (`visual.mobile_format`):
//!   its values are the phone's (`visual.props {layout: "mobile"}`), and Clear mobile formatting
//!   puts it back to the visual's own.
//!
//! The phone canvas is drawn as focus mode draws its page ([`crate::focus`]): a derived snapshot,
//! the page 324 wide with only the visuals placed on it, at their phone positions and with their
//! phone format (`visuals[].mobile`, docs/dev/interface.md, "Mobile layout data"), which the renderer draws as any page
//! and the canvas's helpers read while it is drawn.
//!
//! **Narrow windows** (in the reading views, and with View › Phone layout when narrow, a preference,
//! in the editor): a page with a mobile layout is read on its phone canvas when the report area is
//! narrower than [`NARROW`] points,
//! as the Power BI mobile apps show it in portrait (Microsoft Learn, "Mobile-optimized Power BI
//! reports overview"). Nothing can be edited there.
//!
//! Every edit is an engine command; the view, its mode and the pane are pure view state.

use std::sync::Arc;

use bicraft_render::phone_page;
use egui::{
    Align2, CornerRadius, DragAndDrop, Id, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};
use serde_json::{Map, Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::{Tab as View, Then, clip};
use crate::canvas;
use crate::i18n::Lang;
use crate::icons::{self, Icon};
use crate::ribbon;
use crate::source::Loaded;
use crate::theme::{self, Tokens};
use crate::widgets::{self, Why};

/// The phone canvas's width (points): Power BI Desktop 2.159.1231.0's, 324 ([`bicraft_render::phone`]).
pub const PHONE_W: f32 = bicraft_render::phone::WIDTH as f32;
/// The phone canvas's height while it is edited: Desktop's, 3600 (more when visuals go further).
pub const EDIT_H: f32 = bicraft_render::phone::HEIGHT as f32;
/// The phone canvas's grid: Desktop's cells, 18 wide by 20 high.
pub const GRID: egui::Vec2 = egui::Vec2::new(
    bicraft_render::phone::GRID_X as f32,
    bicraft_render::phone::GRID_Y as f32,
);
/// A portrait phone screen (points): the least height of the phone layout read in a narrow
/// window, and the height the zoom fits while editing. BIcraft's choice (Desktop's visible
/// height is its window's).
pub const PHONE_H: f32 = phone_page::LEAST_H as f32;
/// Room left under the lowest visual while editing, to drop the next one.
const EDIT_ROOM: f32 = 160.0;
/// Under this width (points) of the report area, a page with a mobile layout is read on its
/// phone canvas when the preference is on.
pub const NARROW: f32 = crate::phone::NARROW;
/// Most visuals of a page considered.
const MAX_VISUALS: usize = 2000;
/// Height of a row of the Page visuals pane.
const ROW_H: f32 = 26.0;
/// The render cache's view keys of the phone canvas (never 0, the page, nor odd, focus mode).
const VIEW_EDIT: u64 = 2;
const VIEW_READ: u64 = 4;
const VIEW_AGAIN: u64 = 6;

/// The commands the mobile layout view runs (the coverage test reads it).
pub const COMMANDS: &[&str] = &[
    "visual.mobile",
    "visual.mobile_format",
    "visual.mobile_auto",
    "visual.mobile_remove_all",
];

/// The view's state, kept by the window.
#[derive(Default)]
pub struct MobileUi {
    /// View › Mobile layout is on.
    pub on: bool,
    /// The derived snapshot last built: (snapshot seq, page, editing, with a row of pills) and the snapshot.
    built: Option<((u64, usize, bool, bool), Loaded)>,
    /// The phone canvas drawn this frame (its render view key), else `None`.
    pub(crate) drawn: Option<u64>,
    /// The visual just placed on the phone canvas and selected, until a snapshot holds it there.
    placing: Option<String>,
    /// What Ctrl+X took off the phone canvas, until something else is copied: pasting it puts it back.
    pub(crate) cut: Option<Cut>,
}

/// Visuals cut from the phone canvas of a page, and where each was.
#[derive(Debug, Clone, Default)]
pub(crate) struct Cut {
    page: String,
    /// The rows of the `visual.mobile` that puts them back.
    rows: Vec<Value>,
}

impl MobileUi {
    /// What was built of snapshot `old` is that of `new`, whose page is the same ([`crate::same_page`]).
    pub(crate) fn renumber(&mut self, old: u64, new: u64) {
        if let Some((key, built)) = self.built.as_mut().filter(|(k, _)| k.0 == old) {
            (key.0, built.seq) = (new, new);
        }
    }

    /// Lets go of the snapshot last built (a document closed).
    pub(crate) fn forget(&mut self) {
        self.built = None;
    }
}

/// Whether visual `visual` was just placed on the phone canvas (selected, its snapshot to come).
pub fn placing(app: &App, visual: &str) -> bool {
    drawn(app) && app.mobile.placing.as_deref() == Some(visual)
}

/// A visual dragged from the Page visuals pane: its name and its desktop size.
#[derive(Debug, Clone, PartialEq)]
pub struct Drag {
    pub visual: String,
    pub label: String,
    pub size: (f32, f32),
}

/// Whether the phone canvas is the one being edited (View › Mobile layout on the Report view,
/// with a session that may change the report).
pub fn editing(app: &App) -> bool {
    app.mobile.on
        && app.tab == View::Report
        && !crate::focus::active(app)
        && ribbon::state(app, "visual.mobile").is_ok()
}

/// Whether the page drawn now is the phone canvas.
pub fn drawn(app: &App) -> bool {
    app.mobile.drawn.is_some()
}

/// The snapshot of the phone canvas last drawn.
pub(crate) fn drawn_of(app: &App) -> Option<&Value> {
    app.mobile.built.as_ref().map(|(_, l)| l.snap.as_ref())
}

/// The title written over visual `name` on the phone canvas last drawn.
pub(crate) fn title_over(app: &App, name: &str) -> Option<String> {
    let (key, l) = app.mobile.built.as_ref()?;
    let all = l
        .snap
        .pointer(&format!("/report/pages/{}/visuals", key.1))?
        .as_array()?;
    let v = all
        .iter()
        .find(|v| v.get("name").and_then(Value::as_str) == Some(name))?;
    v.get(crate::recompose::TITLE)?.as_str().map(str::to_string)
}

/// The visuals of the phone canvas drawn now, in the order they are read.
pub(crate) fn names(app: &App) -> Option<Vec<&str>> {
    app.mobile.drawn?;
    let (key, l) = app.mobile.built.as_ref()?;
    let all = l
        .snap
        .pointer(&format!("/report/pages/{}/visuals", key.1))?
        .as_array()?;
    let mut all: Vec<&Value> = all.iter().take(MAX_VISUALS).collect();
    let at = |v: &Value| (num(v, "y").unwrap_or(0.0), num(v, "x").unwrap_or(0.0));
    if app.mobile.drawn != Some(VIEW_AGAIN) {
        let tab = |v: &Value| v.get("tab_order").and_then(Value::as_i64).filter(|t| *t >= 0);
        all.sort_by(|a, b| {
            let (ta, tb) = (tab(a), tab(b));
            let (a, b) = (at(a), at(b));
            tb.is_some()
                .cmp(&ta.is_some())
                .then(ta.cmp(&tb))
                .then(a.0.total_cmp(&b.0))
                .then(a.1.total_cmp(&b.1))
        });
    }
    Some(all.into_iter().filter_map(|v| v.get("name")?.as_str()).collect())
}

/// The page of the phone canvas drawn now.
fn page_drawn(app: &App) -> Option<&Value> {
    app.mobile.drawn?;
    let (key, l) = app.mobile.built.as_ref()?;
    l.snap.pointer(&format!("/report/pages/{}", key.1))
}

/// Where the middle of the row of pills is on the page drawn (report pixels), when it has one.
pub(crate) fn pills_at(app: &App) -> Option<f64> {
    page_drawn(app)?.get(crate::recompose::PILLS)?.as_f64()
}

/// Whether the page drawn is read from right to left.
pub(crate) fn reads_rtl(app: &App) -> bool {
    let all = page_drawn(app).and_then(|p| p.get("visuals")?.as_array());
    all.into_iter()
        .flatten()
        .take(MAX_VISUALS)
        .any(|v| v.get("rtl").and_then(Value::as_bool) == Some(true))
}

/// The view key of the phone canvas drawn now (render cache).
pub fn view_key(app: &App) -> Option<u64> {
    app.mobile.drawn
}

/// Whether the page shown is drawn for a phone, its own layout or [`crate::recompose`]'s, or was before
/// the reader chose the page of the computer.
pub fn offered(app: &App) -> bool {
    app.mobile.drawn.is_some() || app.phone.computer
}

/// The phone canvas to draw in a report area `width` points wide: the derived snapshot, or
/// `None` (the page itself). Sets what [`drawn`] answers.
pub fn loaded(app: &mut App, width: f32) -> Option<Loaded> {
    app.mobile.drawn = None;
    let l = app.loaded.as_ref()?;
    let page = app.active_page();
    let edit = editing(app);
    // a reader has it by itself, unless they chose the page of the computer (crate::phone)
    let wanted = if app.chrome.reading() {
        !app.phone.computer
    } else {
        app.prefs.mobile_narrow
    };
    let narrow = wanted && width < NARROW;
    let own = app.mobile.on || (narrow && phone_page::has_layout(&l.snap, page));
    // a page without a mobile layout is laid out again for its reader
    let again = !own && narrow && app.chrome.reading() && !app.playing();
    if !(own || again) || crate::focus::active(app) {
        return None;
    }
    // (a reader's filters are pills on it, and its slicers with them where the page is laid out again)
    let pills = app.chrome.reading() && !app.phone.filters.choices.is_empty();
    let slicers = crate::phone_filters::slicers(app);
    let key = (l.seq, page, edit, pills);
    let faces = app.faces.shared();
    let built = match &app.mobile.built {
        Some((k, b)) if *k == key => Some(b.clone()),
        _ => if app.chrome.reading() {
            let fonts = app
                .phone
                .fonts
                .get_or_insert_with(|| crate::pages::font_book_with(faces));
            phone_page::for_reader(&l.snap, page, l.assets.as_ref(), fonts, own, &slicers, pills)
        } else {
            snapshot(&l.snap, page, edit)
        }
        .map(|s| Loaded {
            snap: Arc::new(s),
            assets: Arc::clone(&l.assets),
            seq: l.seq,
        }),
    };
    match &built {
        Some(b) => app.mobile.built = Some((key, b.clone())),
        None => app.mobile.built = None,
    }
    if built.is_some() {
        app.mobile.drawn = Some(match (edit, again) {
            (true, _) => VIEW_EDIT,
            (_, true) => VIEW_AGAIN,
            _ => VIEW_READ,
        });
    }
    built
}

fn num(v: &Value, k: &str) -> Option<f64> {
    v.get(k).and_then(Value::as_f64).filter(|x| x.is_finite())
}

/// `snap` with page `page` as its phone canvas while it is edited ([`phone_page::authored`]): at least
/// [`EDIT_H`] high, with room to drop more; as it is read otherwise.
pub fn snapshot(snap: &Value, page: usize, editing: bool) -> Option<Value> {
    if editing {
        phone_page::authored(snap, page, f64::from(EDIT_H), f64::from(EDIT_ROOM))
    } else {
        phone_page::read(snap, page)
    }
}

/// The zoom of the phone canvas in a report area of `avail` points.
pub fn zoom(app: &App, avail: egui::Vec2) -> f32 {
    if editing(app) || app.mobile.on {
        ((avail.y - 48.0).max(100.0) / PHONE_H)
            .min((avail.x - 48.0).max(100.0) / PHONE_W)
            .clamp(0.5, 2.0)
    } else {
        // a narrow window reads it as a phone does: the full width
        ((avail.x - 16.0).max(50.0) / PHONE_W).clamp(0.3, 4.0)
    }
}

/// The phone's outline around the canvas `rect` (screen points).
pub fn bezel(ui: &Ui, rect: Rect) {
    let t = Tokens::get(ui.ctx());
    ui.painter().rect_stroke(
        rect.expand(6.0),
        CornerRadius::same(14),
        Stroke::new(2.0, t.border),
        StrokeKind::Outside,
    );
}

// ----- the View ribbon -----

/// The View tab's Mobile layout button and, in the mobile layout, the Phone layout when narrow
/// preference.
pub fn view_group(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let on = app.mobile.on;
    let label = l.t("Mobile layout", "Disposition mobile");
    let r = widgets::toggle_button(ui, Icon::Mobile, label, true, on, true).on_hover_text(l.t(
        "Lay out the page for phones: drag visuals from the Page visuals pane onto the phone canvas",
        "Disposer la page pour les téléphones : glissez les visuels du volet Visuels de la page sur le canevas du téléphone",
    ));
    if r.clicked() {
        toggle(app);
    }
    if !on {
        return;
    }
    let narrow = app.prefs.mobile_narrow;
    let label = l.t("Phone layout when narrow", "Disposition mobile si étroit");
    let r = widgets::toggle_button(ui, Icon::Eye, label, true, narrow, true).on_hover_text(l.t(
        "A page with a mobile layout is read on its phone canvas when the window is narrow",
        "Une page dotée d'une disposition mobile se lit sur son canevas de téléphone quand la fenêtre est étroite",
    ));
    if r.clicked() {
        app.prefs.mobile_narrow = !narrow;
        app.save_prefs();
    }
}

/// Runs `id` (`visual.mobile_auto` or `visual.mobile_remove_all`) on the page shown, one undo
/// step; the selection is cleared.
pub fn run_page(app: &mut App, id: &'static str) {
    if let Err(why) = ribbon::state(app, id) {
        app.status = crate::tr!(app.lang, "Unavailable: {why}", "Indisponible : {why}", why);
        return;
    }
    let Some(page) = app.page_names().get(app.active_page()).map(|p| p.0.clone()) else {
        return;
    };
    canvas::select(app, &page, &[]);
    app.run(
        Call {
            id,
            params: json!({"page": page}),
        },
        Then::Nothing,
    );
}

/// Ctrl+X on the phone canvas: the selection is copied and taken off the phone; the page keeps it.
pub fn cut(app: &mut App) {
    let sel = canvas::selection(app);
    let Some(page) = app.cmd.visual.as_ref().map(|v| v.page.clone()) else {
        // (says to select one)
        canvas::copy(app);
        return;
    };
    let rows: Vec<Value> = sel
        .iter()
        .filter_map(|name| {
            let m = snap_entry(app, &page, name)?.get("mobile")?.clone();
            let mut row = Map::new();
            row.insert("visual".into(), json!(name));
            for k in ["x", "y", "width", "height"] {
                row.insert(k.into(), m.get(k)?.clone());
            }
            Some(Value::Object(row))
        })
        .collect();
    if let Err(why) = ribbon::state(app, "visual.mobile") {
        app.status = why;
        return;
    }
    canvas::copy(app);
    remove_selection(app);
    app.mobile.cut = Some(Cut { page, rows });
}

/// Pastes `clip` where it was cut from: the visuals the page still has go back on its phone canvas,
/// without a copy of them. False when `clip` is not what was cut there last.
pub(crate) fn put_back(app: &mut App, page: &str, clip: &Value) -> bool {
    let Some(cut) = app.mobile.cut.clone().filter(|c| c.page == page) else {
        return false;
    };
    let names: Vec<String> = cut
        .rows
        .iter()
        .filter_map(|r| r.get("visual")?.as_str().map(str::to_string))
        .collect();
    let copied = clip.get("visuals").and_then(Value::as_array);
    let same = clip.pointer("/page/name").and_then(Value::as_str) == Some(page)
        && copied.is_some_and(|l| {
            l.len() == names.len()
                && l.iter().all(|v| {
                    names
                        .iter()
                        .any(|n| v.get("name").and_then(Value::as_str) == Some(n))
                })
        });
    // still on the page, and off its phone canvas
    let off = names
        .iter()
        .all(|n| snap_entry(app, page, n).is_some_and(|v| v.get("mobile").is_none_or(Value::is_null)));
    if !same || !off || names.is_empty() {
        return false;
    }
    app.mobile.cut = None;
    app.mobile.placing = names.first().cloned();
    canvas::select(app, page, &names);
    send(app, json!({"page": page, "visuals": cut.rows}));
    true
}

/// The status text of Ctrl+G on the phone canvas.
pub fn no_group_text(l: Lang) -> &'static str {
    l.t(
        "Groups are the desktop layout's: on the phone canvas every visual stands alone",
        "Les groupes appartiennent à la disposition de bureau : sur le canevas du téléphone, chaque visuel est seul",
    )
}

/// View › Mobile layout: on or off (the Report view shows it).
pub fn toggle(app: &mut App) {
    app.mobile.on = !app.mobile.on;
    app.canvas.gesture = None;
    app.panes.format.own = None;
    app.panes.format.asked = None;
    if app.mobile.on && app.tab != View::Report {
        app.show_tab(View::Report);
    }
}

// ----- the phone canvas's input -----

/// The phone canvas's input while editing, in the report canvas's place
/// (`crate::menus::on_page`): drops from the Page visuals pane, the canvas's gestures, its
/// menu and the selected visual's X.
pub fn on_phone(app: &mut App, ui: &Ui, resp: &Response, rect: Rect, zoom: f32) {
    // a placed visual is on the phone canvas once its snapshot comes (or another is selected)
    if let Some(v) = app.mobile.placing.clone()
        && (app.cmd.visual.as_ref().is_none_or(|s| s.visual != v)
            || canvas::page_items(app).is_some_and(|(_, _, items)| items.iter().any(|i| i.name == v)))
    {
        app.mobile.placing = None;
    }
    drop_target(app, ui, resp, rect, zoom);
    canvas::pointer(app, ui, resp, rect, zoom);
    canvas::paint(app, ui, rect, zoom);
    crate::keyboard::context_menu(resp, |ui| {
        ui.set_min_width(200.0);
        menu(app, ui);
    });
    remove_button(app, ui, rect, zoom);
}

/// The selected visual's menu on the phone canvas.
fn menu(app: &mut App, ui: &mut Ui) {
    // a table's or matrix's Copy value and Copy selection, as on the report canvas (G190)
    if let Some(v) = app.cmd.visual.as_ref().map(|s| s.visual.clone()) {
        crate::menus::copy_items(app, ui, &v);
    }
    let l = app.lang;
    let has = app.cmd.visual.is_some();
    if ui
        .add_enabled(
            has,
            egui::Button::new(l.t("Remove from mobile layout", "Retirer de la disposition mobile")),
        )
        .why(
            has,
            l.t("Select a visual first.", "Sélectionnez d'abord un visuel."),
        )
        .clicked()
    {
        remove_selection(app);
        ui.close();
    }
    let formatted = has
        && app.cmd.visual.as_ref().is_some_and(|s| {
            snap_entry(app, &s.page, &s.visual)
                .and_then(|v| v.pointer("/mobile/formatted").and_then(Value::as_bool))
                == Some(true)
        });
    if ui
        .add_enabled(
            formatted,
            egui::Button::new(l.t("Clear mobile formatting", "Effacer la mise en forme mobile")),
        )
        .why(
            formatted,
            l.t(
                "No mobile formatting to clear.",
                "Aucune mise en forme mobile à effacer.",
            ),
        )
        .clicked()
    {
        clear_formatting(app);
        ui.close();
    }
    ui.separator();
    // the clipboard: a copy stays on its page, pasted or duplicated onto the phone canvas too
    let clip = app.canvas.clip.is_some() || app.shell.read_clipboard.is_some();
    let select_first = l.t("select a visual first", "sélectionnez d'abord un visuel");
    let copy_first = crate::chord_label::label(
        l.t(
            "copy visuals first (Ctrl+C)",
            "copiez d'abord des visuels (Ctrl+C)",
        ),
        ui.ctx().os(),
    );
    for (id, label, need) in [
        (
            "visual.mobile",
            l.t("Cut", "Couper"),
            (!has).then_some(select_first),
        ),
        (
            "visual.copy",
            l.t("Copy", "Copier"),
            (!has).then_some(select_first),
        ),
        (
            "visual.paste",
            l.t("Paste", "Coller"),
            (!clip).then_some(copy_first.as_str()),
        ),
        (
            "visual.duplicate",
            l.t("Duplicate", "Dupliquer"),
            (!has).then_some(select_first),
        ),
    ] {
        let st = match need {
            Some(why) => Err(why.to_string()),
            None => ribbon::state(app, id),
        };
        if crate::menus::item(ui, label, &st, l) {
            match id {
                "visual.mobile" => cut(app),
                "visual.copy" => canvas::copy(app),
                "visual.paste" => canvas::paste_command(app),
                _ => canvas::duplicate(app),
            }
            ui.close();
        }
    }
    ui.separator();
    for id in ["visual.mobile_auto", "visual.mobile_remove_all"] {
        let Some(label) = crate::registry::find(id).map(|c| c.text(l)) else {
            continue;
        };
        let st = ribbon::state(app, id);
        if crate::menus::item(ui, label, &st, l) {
            run_page(app, id);
            ui.close();
        }
    }
}

/// The X at the selected visual's top right: removes it from the phone canvas.
fn remove_button(app: &mut App, ui: &Ui, rect: Rect, zoom: f32) {
    let Some(sel) = app.cmd.visual.clone() else { return };
    if !app.cmd.more.is_empty() || app.canvas.gesture.is_some() {
        return;
    }
    let Some(r) = crate::menus::visual_rect(app, &sel) else {
        return;
    };
    let s = Rect::from_min_size(rect.min + r.min.to_vec2() * zoom, r.size() * zoom);
    let l = app.lang;
    let at = pos2(s.right() - 22.0, s.top() + 2.0);
    let mut clicked = false;
    egui::Area::new(Id::unique("bicraft-mobile-remove"))
        .fixed_pos(at)
        .order(egui::Order::Foreground)
        .show(ui.ctx(), |ui| {
            // on the app's own surface, so the X reads on any page colour in either theme
            let t = Tokens::get(ui.ctx());
            egui::Frame::new()
                .fill(t.card)
                .corner_radius(CornerRadius::same(4))
                .show(ui, |ui| {
                    let tip = l.t("Remove from mobile layout", "Retirer de la disposition mobile");
                    clicked = widgets::icon_toggle(ui, Icon::Close, tip, true, false).clicked();
                });
        });
    if clicked {
        remove_selection(app);
    }
}

/// The page's snapshot entry of visual `visual` (the real snapshot, with its `mobile`).
fn snap_entry(app: &App, page: &str, visual: &str) -> Option<Value> {
    let snap = &app.loaded.as_ref()?.snap;
    snap.pointer("/report/pages")?
        .as_array()?
        .iter()
        .find(|p| p.get("name").and_then(Value::as_str) == Some(page))?
        .get("visuals")?
        .as_array()?
        .iter()
        .take(MAX_VISUALS)
        .find(|v| v.get("name").and_then(Value::as_str) == Some(visual))
        .cloned()
}

/// Runs `visual.mobile` with `params` as they are (the canvas's edits carry every value: no
/// form).
pub fn send(app: &mut App, params: Value) {
    app.run(
        Call {
            id: "visual.mobile",
            params,
        },
        Then::Nothing,
    );
}

/// Takes the selected visuals off the phone canvas (one `visual.mobile`).
pub fn remove_selection(app: &mut App) {
    let sel = canvas::selection(app);
    let Some(page) = app.cmd.visual.as_ref().map(|v| v.page.clone()) else {
        return;
    };
    if let Err(why) = ribbon::state(app, "visual.mobile") {
        app.status = why;
        return;
    }
    let rows: Vec<Value> = sel.iter().map(|v| json!({"visual": v, "layout": null})).collect();
    canvas::select(app, &page, &[]);
    send(app, json!({"page": page, "visuals": rows}));
}

/// Clears the selected visual's mobile formatting (`visual.mobile_format {clear: true}`).
pub fn clear_formatting(app: &mut App) {
    let Some(sel) = app.cmd.visual.clone() else { return };
    crate::format_pane::send_tracked(app, &sel, "visual.mobile_format", json!({"clear": true}));
}

/// The phone canvas's keys while editing (in [`crate::canvas::keys`]' place): Delete takes the
/// selection off it, Ctrl+A selects what is on it, the arrows nudge (Shift: 10 points).
pub fn keys(app: &mut App, ui: &Ui) {
    if app.canvas.gesture.is_some() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.canvas.gesture = None;
    }
    let focused = ui.ctx().memory(|m| m.focused().is_some());
    if focused || app.form.is_some() || app.palette.is_some() || app.confirm.is_some() {
        return;
    }
    // Ctrl+D duplicates onto the phone canvas too; Ctrl+G groups the desktop layout only
    if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::D)) {
        canvas::duplicate(app);
    }
    if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::G)) {
        app.status = no_group_text(app.lang).to_string();
    }
    if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::A))
        && let Some(page) = app.page_names().get(app.active_page()).map(|p| p.0.clone())
    {
        let names: Vec<String> = rows(app, app.lang)
            .0
            .into_iter()
            .filter(|r| r.placed && !r.hidden)
            .map(|r| r.name)
            .collect();
        canvas::select(app, &page, &names);
    }
    if app.cmd.visual.is_none() || app.canvas.gesture.is_some() {
        return;
    }
    if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Delete)) {
        remove_selection(app);
        return;
    }
    let mut d = egui::Vec2::ZERO;
    for (key, v) in [
        (egui::Key::ArrowLeft, vec2(-1.0, 0.0)),
        (egui::Key::ArrowRight, vec2(1.0, 0.0)),
        (egui::Key::ArrowUp, vec2(0.0, -1.0)),
        (egui::Key::ArrowDown, vec2(0.0, 1.0)),
    ] {
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, key)) {
            d += v * canvas::NUDGE_BIG;
        }
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key)) {
            d += v * canvas::NUDGE;
        }
    }
    if d != egui::Vec2::ZERO {
        nudge(app, d);
    }
}

/// Moves the selection on the phone canvas by `d` points (kept on it): one `visual.mobile`.
fn nudge(app: &mut App, d: egui::Vec2) {
    let Some(snap) = app.loaded.as_ref().map(|l| l.snap.clone()) else {
        return;
    };
    let page = app.active_page();
    let sel = canvas::selection(app);
    let Some(page_name) = app.cmd.visual.as_ref().map(|v| v.page.clone()) else {
        return;
    };
    let rows: Vec<Value> = snap
        .pointer(&format!("/report/pages/{page}/visuals"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_VISUALS)
        .filter(|v| {
            v.get("name")
                .and_then(Value::as_str)
                .is_some_and(|n| sel.iter().any(|s| s == n))
        })
        .filter_map(|v| {
            let m = v.get("mobile")?;
            let (x, y, w) = (num(m, "x")? as f32, num(m, "y")? as f32, num(m, "width")? as f32);
            let nx = (x + d.x).max(0.0).min((PHONE_W - w).max(0.0));
            let ny = (y + d.y).max(0.0);
            ((nx, ny) != (x, y)).then(|| json!({"visual": v.get("name"), "x": nx, "y": ny}))
        })
        .collect();
    if !rows.is_empty() {
        send(app, json!({"page": page_name, "visuals": rows}));
    }
}

// ----- drops from the Page visuals pane -----

/// Where a visual of desktop size `size` lands on the phone canvas when dropped at report point
/// `at` (its top-left corner): as wide as the phone at most, its ratio kept, on Desktop's
/// 18 × 20 grid ([`bicraft_render::phone::snap_rect`], the engine's `snap: true`).
pub fn drop_rect(at: Pos2, size: (f32, f32)) -> Rect {
    let (w0, h0) = (size.0.max(canvas::MIN_SIZE), size.1.max(canvas::MIN_SIZE));
    let w = w0.min(PHONE_W);
    let h = (h0 * w / w0).max(canvas::MIN_SIZE);
    let (x, y, w, h) =
        bicraft_render::phone::snap_rect(f64::from(at.x), f64::from(at.y), f64::from(w), f64::from(h));
    Rect::from_min_size(pos2(x as f32, y as f32), vec2(w as f32, h as f32))
}

/// The Page visuals pane's drag over the phone canvas: a ghost where it goes, placed on release.
fn drop_target(app: &mut App, ui: &Ui, resp: &Response, rect: Rect, zoom: f32) {
    let Some(d) = DragAndDrop::payload::<Drag>(ui.ctx()).map(|d| (*d).clone()) else {
        return;
    };
    if !resp.contains_pointer() || zoom <= 0.0 {
        return;
    }
    let Some(pos) = ui.input(|i| i.pointer.hover_pos().or(i.pointer.interact_pos())) else {
        return;
    };
    let at = pos2((pos.x - rect.min.x) / zoom, (pos.y - rect.min.y) / zoom);
    let r = drop_rect(at, d.size);
    let t = Tokens::of(app.prefs.theme);
    let s = Rect::from_min_size(rect.min + r.min.to_vec2() * zoom, r.size() * zoom);
    ui.painter().rect_stroke(
        s,
        CornerRadius::same(2),
        Stroke::new(1.5, t.ring),
        StrokeKind::Middle,
    );
    if ui.input(|i| i.pointer.any_released()) && DragAndDrop::take_payload::<Drag>(ui.ctx()).is_some() {
        place(app, &d.visual, r);
    }
}

/// Places visual `visual` of the page shown on the phone canvas at `r` (`visual.mobile`), and
/// selects it.
fn place(app: &mut App, visual: &str, r: Rect) {
    if let Err(why) = ribbon::state(app, "visual.mobile") {
        app.status = crate::tr!(app.lang, "Unavailable: {why}", "Indisponible : {why}", why);
        return;
    }
    let Some(page) = app.page_names().get(app.active_page()).map(|p| p.0.clone()) else {
        return;
    };
    canvas::select(app, &page, &[visual.to_string()]);
    app.mobile.placing = Some(visual.to_string());
    send(
        app,
        json!({"page": page, "visual": visual, "x": r.min.x, "y": r.min.y,
               "width": r.width(), "height": r.height()}),
    );
}

// ----- the Page visuals pane -----

/// One row of the Page visuals pane.
struct Row {
    name: String,
    label: String,
    hidden: bool,
    placed: bool,
    size: (f32, f32),
}

/// The page's visuals (no groups), front to back, and the bottom of the phone layout.
fn rows(app: &App, l: Lang) -> (Vec<Row>, f32) {
    let Some(snap) = app.loaded.as_ref().map(|l| l.snap.clone()) else {
        return (Vec::new(), 0.0);
    };
    let mut list: Vec<(f64, Row)> = Vec::new();
    let mut bottom: f32 = 0.0;
    for v in snap
        .pointer(&format!("/report/pages/{}/visuals", app.active_page()))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_VISUALS)
    {
        let Some(ty) = v.get("type").and_then(Value::as_str) else {
            continue;
        };
        let Some(name) = v.get("name").and_then(Value::as_str) else {
            continue;
        };
        let m = v.get("mobile").filter(|m| m.is_object());
        if let Some(m) = m
            && let (Some(y), Some(h)) = (num(m, "y"), num(m, "height"))
        {
            bottom = bottom.max((y + h) as f32);
        }
        let label = v
            .get("title")
            .and_then(Value::as_str)
            .filter(|t| !t.trim().is_empty())
            .map(str::to_string)
            .or_else(|| crate::panes::type_label(ty, l).map(str::to_string))
            .unwrap_or_else(|| ty.to_string());
        list.push((
            num(v, "z").unwrap_or(0.0),
            Row {
                name: name.to_string(),
                label,
                hidden: v.get("hidden").and_then(Value::as_bool) == Some(true),
                placed: m.is_some(),
                size: (
                    num(v, "width").unwrap_or(300.0) as f32,
                    num(v, "height").unwrap_or(200.0) as f32,
                ),
            },
        ));
    }
    list.sort_by(|a, b| b.0.total_cmp(&a.0));
    (list.into_iter().map(|(_, r)| r).collect(), bottom)
}

/// The Page visuals pane (the Data pane's place while the mobile layout is edited).
pub fn pane(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    if crate::panes::title_row(
        ui,
        l.t("Page visuals", "Visuels de la page"),
        l.t(
            "Collapse the Page visuals pane",
            "Réduire le volet Visuels de la page",
        ),
    ) {
        app.prefs.panes.data = false;
        app.save_prefs();
        return;
    }
    ui.label(
        egui::RichText::new(l.t(
            "Drag a visual onto the phone canvas, or double-click it.",
            "Glissez un visuel sur le canevas du téléphone, ou double-cliquez dessus.",
        ))
        .color(t.text_dim),
    );
    ui.add_space(6.0);
    let can = ribbon::state(app, "visual.mobile");
    let (list, bottom) = rows(app, l);
    if list.is_empty() {
        ui.label(
            egui::RichText::new(l.t("This page has no visuals.", "Cette page n'a aucun visuel."))
                .color(t.text_dim),
        );
        return;
    }
    let sel = canvas::selection(app);
    let mut add: Option<(String, (f32, f32))> = None;
    let mut pick: Option<String> = None;
    egui::ScrollArea::vertical()
        .id_salt("bicraft-page-visuals")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for r in &list {
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
                let sense = if can.is_ok() {
                    Sense::click_and_drag()
                } else {
                    Sense::click()
                };
                let resp = ui.interact(rect, Id::unique(("bicraft-page-visual", &r.name)), sense);
                let on = sel.contains(&r.name);
                let p = ui.painter();
                if on {
                    p.rect_filled(rect, CornerRadius::same(4), t.accent_soft);
                } else if resp.hovered() {
                    p.rect_filled(rect, CornerRadius::same(4), t.hover);
                }
                let ink = if r.hidden { t.text_dim } else { t.text };
                // the appearance: an eye (shown) or a struck eye (hidden), with its word
                let eye = Rect::from_center_size(pos2(rect.min.x + 12.0, rect.center().y), vec2(16.0, 16.0));
                icons::paint(
                    p,
                    eye,
                    if r.hidden { Icon::EyeOff } else { Icon::Eye },
                    ink,
                    false,
                );
                // placed on the phone canvas: a check and a word, not colour alone
                let state = if r.placed {
                    l.t("On phone", "Sur mobile")
                } else {
                    ""
                };
                // the name, cut to leave room for the state
                let state_w = if r.placed {
                    p.layout_no_wrap(state.to_string(), theme::font(11.0), t.text_dim)
                        .size()
                        .x
                        + 30.0
                } else {
                    8.0
                };
                let room = (rect.width() - 26.0 - state_w).max(20.0);
                let mut chars = r.label.chars().count().min(60);
                let mut shown = clip(&r.label, chars);
                while chars > 4 && p.layout_no_wrap(shown.clone(), theme::font(13.0), ink).size().x > room {
                    chars -= 2;
                    shown = clip(&r.label, chars);
                }
                p.text(
                    pos2(rect.min.x + 26.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    shown,
                    theme::font(13.0),
                    ink,
                );
                if r.placed {
                    let c =
                        Rect::from_center_size(pos2(rect.max.x - 10.0, rect.center().y), vec2(14.0, 14.0));
                    icons::paint(p, c, Icon::Check, t.text_dim, false);
                    p.text(
                        pos2(rect.max.x - 20.0, rect.center().y),
                        Align2::RIGHT_CENTER,
                        state,
                        theme::font(11.0),
                        t.text_dim,
                    );
                }
                let appearance = if r.hidden {
                    l.t("hidden", "masqué")
                } else {
                    l.t("shown", "affiché")
                };
                let a11y = if r.placed {
                    format!("{} ({appearance}, {state})", r.label)
                } else {
                    format!("{} ({appearance})", r.label)
                };
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, &a11y));
                if resp.drag_started() && can.is_ok() {
                    DragAndDrop::set_payload(
                        ui.ctx(),
                        Drag {
                            visual: r.name.clone(),
                            label: r.label.clone(),
                            size: r.size,
                        },
                    );
                }
                if resp.double_clicked() && can.is_ok() && !r.placed {
                    add = Some((r.name.clone(), r.size));
                } else if resp.clicked() && r.placed {
                    pick = Some(r.name.clone());
                }
                if let Err(why) = &can {
                    resp.on_hover_text(crate::tr!(l, "Read-only: {why}", "Lecture seule : {why}", why));
                }
            }
        });
    // the dragged visual's name follows the pointer
    if let Some(d) = DragAndDrop::payload::<Drag>(ui.ctx())
        && let Some(pos) = ui.ctx().input(|i| i.pointer.hover_pos())
    {
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            Id::unique("bicraft-mobile-drag-chip"),
        ));
        let galley = painter.layout_no_wrap(clip(&d.label, 40), theme::font(12.0), t.text);
        let r = Rect::from_min_size(pos + vec2(12.0, 10.0), galley.size() + vec2(16.0, 8.0));
        painter.rect_filled(r, CornerRadius::same(4), t.card);
        painter.rect_stroke(
            r,
            CornerRadius::same(4),
            Stroke::new(1.0, t.ring),
            StrokeKind::Inside,
        );
        painter.galley(r.min + vec2(8.0, 4.0), galley, t.text);
    }
    let page = app.page_names().get(app.active_page()).map(|p| p.0.clone());
    if let (Some((name, size)), Some(_)) = (add, &page) {
        // a double click puts it under what is on the phone canvas already
        let y = if bottom > 0.0 { bottom + GRID.y } else { 0.0 };
        place(app, &name, drop_rect(pos2(0.0, y), size));
    }
    if let (Some(name), Some(page)) = (pick, page) {
        canvas::select(app, &page, &[name]);
    }
}

/// A visual's snapshot entry `v` as the phone layout draws it (its phone format and title), or
/// `None` when it is not on the phone canvas.
pub fn phone_entry(v: &Value) -> Option<Value> {
    let m = v.get("mobile").filter(|m| m.is_object())?;
    let mut e = v.clone();
    let o = e.as_object_mut()?;
    for k in ["format", "title"] {
        if let Some(x) = m.get(k) {
            o.insert(k.into(), x.clone());
        }
    }
    Some(e)
}

/// The mobile Format pane's note: what the Format pane edits now, and Clear mobile formatting
/// when the selected visual has some.
pub fn format_note(app: &mut App, ui: &mut Ui, formatted: bool) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    ui.label(
        egui::RichText::new(l.t(
            "Mobile layout: these settings apply to the phone only.",
            "Disposition mobile : ces réglages ne s'appliquent qu'au téléphone.",
        ))
        .color(t.text_dim),
    );
    if formatted
        && ui
            .link(l.t("Clear mobile formatting", "Effacer la mise en forme mobile"))
            .clicked()
    {
        clear_formatting(app);
    }
    ui.add_space(4.0);
}

/// The Format pane's edit `(id, params)` as the phone layout takes it: `visual.mobile_format`
/// with the same settings (titles, axes and tooltips folded in), or `None` for an edit the
/// mobile layout has no place for.
pub fn format_edit(id: &str, params: &Value) -> Option<Value> {
    let o = params.as_object()?;
    let mut out = Map::new();
    match id {
        "visual.format" | "visual.mobile_format" => {
            out.extend(o.clone());
        }
        // one series item (`target`…) goes in the series list
        "visual.series" if o.contains_key("target") => {
            let mut item = o.clone();
            for k in ["page", "visual"] {
                item.shift_remove(k);
            }
            out.insert("series".into(), json!([item]));
        }
        "visual.series" => out.extend(o.clone()),
        // the fx dialog's rule, one of the list
        "visual.conditional" if o.contains_key("conditional") => out.extend(o.clone()),
        "visual.conditional" => {
            let mut item = o.clone();
            for k in ["page", "visual"] {
                item.shift_remove(k);
            }
            out.insert("conditional".into(), json!([item]));
        }
        "visual.set_title" => {
            out.insert("title".into(), o.get("title").cloned().unwrap_or(Value::Null));
        }
        "visual.tooltip_page" => {
            out.insert(
                "tooltip_page".into(),
                o.get("tooltip_page").cloned().unwrap_or(Value::Null),
            );
        }
        "visual.axis" => {
            let axis = o.get("axis")?.as_str()?.to_string();
            let mut body = o.clone();
            body.shift_remove("axis");
            let clear = body.shift_remove("clear").and_then(|c| c.as_bool()) == Some(true);
            let spec = if clear { Value::Null } else { Value::Object(body) };
            out.insert("axes".into(), json!({ axis: spec }));
        }
        _ => return None,
    }
    for k in ["page", "visual"] {
        out.shift_remove(k);
    }
    Some(Value::Object(out))
}
