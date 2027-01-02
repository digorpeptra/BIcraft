//! The report on a phone, and in any window as narrow as one (docs/dev/browser-app.md, "On a phone"): under
//! [`NARROW`] points nothing is drawn on anything else, and a finger reaches everything.
//!
//! Role: navigate report page (ui)
//!
//! - **One bar** ([`bar`]) in place of the title row and of the reader's toolbar: the page's and the report's
//!   names, the Bookmarks (the pages, the filters and what is shared are under the thumb,
//!   [`crate::phone_foot`]), the page as on a computer or for phones, Fit width once it was brought
//!   nearer, and one menu, which has all the rest: the exports, the theme, Download, who the reader is and Sign out. The editor's title
//!   row and status bar keep what they have room for, and end with the same menu ([`more`]).
//! - **The page** ([`page`]) opens on its phone layout when it has one ([`crate::mobile::loaded`]), else
//!   laid out again in one column ([`crate::recompose`]); a tap on a visual opens it over the whole screen
//!   ([`crate::phone_visual`]). The page as on a computer is fitted to the width. Two fingers bring it nearer, a finger moves it, two quick taps bring it near and
//!   back; a swipe turns the page while the whole width is in sight.
//! - **Sheets** over the whole width: the filters ([`crate::phone_sheet`]), the Bookmarks pane
//!   ([`crate::panes`]), and the values
//!   of a slicer whose items are drawn smaller than a thumb ([`tapped`]).
//!
//! **A phone on its side** ([`Frame::Lying`]: a screen for fingers lower than [`LOW`]) lacks height: the bar
//! holds the page tabs and the messages too, nothing else is around the page, which is the computer's,
//! fitted to the screen. Turned while the report is open, the page stays where it was read ([`begin`]) and
//! as near as the reader brought it.
//!
//! Any other window is drawn as if this module were not there. All of it is view state of the window, never
//! in the file.

use egui::{Pos2, Rect, RichText, Ui, Vec2, pos2, vec2};
use serde_json::{Value, json};

use crate::App;
use crate::app::{Popup, clip};
use crate::icons::Icon;
use crate::keyboard::Section;
use crate::panes::Pane;
use crate::theme::{self, Brightness, Tokens};
use crate::widgets;

/// A window narrower than this (points) is laid out as a phone's.
pub const NARROW: f32 = 600.0;
/// A screen for fingers lower than this is a phone on its side.
pub const LOW: f32 = 480.0;
/// The least side of what a finger touches.
pub const THUMB: f32 = 44.0;
/// Height of the bar and of the page tabs.
pub const BAR_H: f32 = 48.0;
/// Height of the line at the foot that says the page and what happens.
const LINE_H: f32 = 24.0;
/// The nearest the page comes (points per report pixel).
const NEAREST: f32 = 4.0;
/// The longest side of the page brought nearer (points): it is one image.
const LONGEST: f32 = 6000.0;
/// Two taps closer in time (seconds) and place (points) than this are one gesture.
const TWICE: (f64, f32) = (0.35, 36.0);
/// The least way sideways (points) that turns the page.
const SWIPE: f32 = 60.0;
/// A page let go of glides on for about this long (seconds): its speed falls to a third in that time.
const GLIDE: f32 = 0.325;
/// The speeds (points a second) a page glides at: slower it stays, faster it goes no faster.
const SPEEDS: (f32, f32) = (30.0, 8000.0);
/// A finger that rested this long (seconds) before it left threw nothing.
const RESTED: f64 = 0.08;
/// Most values of a slicer in its sheet.
const MAX_VALUES: usize = 1000;

/// What the window keeps of the reader's fingers and choices.
#[derive(Default)]
pub struct PhoneUi {
    /// The reader chose the page of the computer over its phone layout.
    pub(crate) computer: bool,
    /// How near two fingers or two taps brought the page (points per report pixel); `None`: as it opens.
    pub(crate) zoom: Option<f32>,
    /// The zoom the page has without them, as it was drawn last.
    rest: f32,
    /// Where the page has to be scrolled to, and where it is.
    go: Option<Vec2>,
    at: Vec2,
    /// What was drawn last: the page, whether its phone layout, and in how much room.
    pub(crate) of: Option<(usize, bool, Vec2)>,
    /// The part of the page above and before what is in sight, of the computer's page and of the phone's.
    pub(crate) read: [Vec2; 2],
    /// The room or the layout changed: the page goes back to where it was read.
    turned: bool,
    finger: Finger,
    /// How fast the page glides on after the finger that let it go (points a second).
    glide: Vec2,
    /// The finger down stopped a page that glided: it means nothing else.
    stopped: bool,
    /// The snapshot the open sheet of a slicer lists the values of.
    listed: Option<u64>,
    /// The fonts its values are worded with, once one was opened.
    pub(crate) fonts: Option<bicraft_render::FontBook>,
    /// The page made sharp piece by piece.
    pub(crate) tiles: crate::phone_tiles::Tiles,
    /// The visual over the whole screen.
    pub(crate) open: crate::phone_visual::Open,
    /// The reports of the server.
    pub(crate) home: crate::phone_home::Home,
    /// What the page lets its reader choose, and the sheets.
    pub(crate) filters: crate::phone_filters::PhoneFilters,
}

impl PhoneUi {
    /// Whether what is under the finger follows it already: items that scroll, a map.
    pub(crate) fn taken(&self) -> bool {
        self.finger.taken
    }

    /// Another report is shown: from its top, or where it was read.
    pub(crate) fn settle(&mut self, place: Option<crate::phone_home::Place>) {
        self.go = None;
        self.turned = false;
        // (a room of no size: the page goes back to its place in the one it is drawn in)
        self.of = place.map(|p| (p.page, false, Vec2::ZERO));
        self.zoom = place.and_then(|p| p.zoom);
        self.read = place.map(|p| p.read).unwrap_or_default();
    }
}

/// The press in progress on the page.
#[derive(Default)]
struct Finger {
    /// Where it went down, on the page itself.
    from: Option<Pos2>,
    /// It is a finger, not a mouse.
    touch: bool,
    /// It scrolls the items of a visual, or moves a map: it is not the page's.
    taken: bool,
    /// It moved the page: nothing under it takes it any more.
    moved: bool,
    /// How fast it went, and when, the last time it moved the page.
    speed: (Vec2, f64),
    /// A second finger came: what is left of the gesture turns no page.
    two: bool,
    /// How many fingers there are, and the place of the page (its own pixels) that was between them when
    /// they came: it stays there.
    between: Option<(usize, Vec2)>,
    /// The last tap: when and where.
    tap: Option<(f64, Pos2)>,
}

/// Whether the window is as narrow as a phone.
pub fn narrow(ctx: &egui::Context) -> bool {
    ctx.content_rect().width() < NARROW
}

/// How a reader's window is laid out as a phone's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frame {
    /// As narrow as a phone held upright, whatever the screen.
    Upright,
    /// A phone on its side.
    Lying,
}

/// The frame of a reading view; `None`: a window as any other.
pub fn frame(app: &App, ctx: &egui::Context) -> Option<Frame> {
    if !app.chrome.reading() {
        None
    } else if narrow(ctx) {
        Some(Frame::Upright)
    } else {
        (app.shell.touch && ctx.content_rect().height() < LOW).then_some(Frame::Lying)
    }
}

/// Whether a reading view is laid out as a phone's.
pub fn reads(app: &App, ctx: &egui::Context) -> bool {
    frame(app, ctx).is_some()
}

/// Gives the controls of `ui` the size of a thumb ([`widgets::thumb`]).
pub fn thumbs(ui: &mut Ui) {
    let s = ui.spacing_mut();
    s.interact_size = Vec2::splat(THUMB);
    s.icon_width = 20.0;
    s.icon_width_inner = 12.0;
    s.icon_spacing = 10.0;
    s.button_padding = vec2(12.0, 6.0);
}

impl App {
    /// The status bar's zoom: it takes the place of what the fingers left.
    pub(crate) fn zoom_to(&mut self, z: crate::app::ViewZoom) {
        self.view_zoom = Some(z);
        self.phone.zoom = None;
    }
}

// ----- the bar and its menu -----

/// The reader's bar: the name, the panes, Fit width and the menu.
pub fn bar(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let lying = frame(app, ui.ctx()) == Some(Frame::Lying);
    let r = egui::Panel::top("bicraft-phone-bar")
        .exact_size(BAR_H)
        .frame(
            egui::Frame::NONE
                .fill(t.chrome)
                .inner_margin(egui::Margin::symmetric(4, 0)),
        )
        .show(ui, |ui| {
            thumbs(ui);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                more(app, ui);
                if app.tab == crate::app::Tab::Report && app.report_loaded() {
                    let fitted = app.phone.zoom.is_none();
                    if !lying && crate::mobile::offered(app) {
                        // the page of the computer is one touch away, and this one from it
                        let on = !app.phone.computer;
                        let label = l.t("Mobile layout", "Disposition mobile");
                        let r = widgets::icon_toggle(ui, Icon::Mobile, label, true, on);
                        widgets::switches(&r, on);
                        if r.clicked() {
                            app.phone.computer = on;
                            app.phone.zoom = None;
                        }
                    }
                    let label = l.t("Fit width", "Ajuster à la largeur");
                    // (upright there is room for it only when it does something)
                    if lying || !fitted {
                        let r = widgets::icon_toggle(ui, Icon::FitWidth, label, true, fitted);
                        widgets::switches(&r, fitted);
                        if r.clicked() {
                            app.phone.zoom = None;
                        }
                    }
                    if lying && crate::phone_home::offered(app, ui.ctx()) {
                        let label = l.t("Reports", "Rapports");
                        if widgets::icon_toggle(ui, Icon::Home, label, true, false).clicked() {
                            crate::phone_home::open(app, ui.ctx());
                        }
                    }
                    pane_button(app, ui, Pane::Bookmarks, Icon::Pin, l.t("Bookmarks", "Signets"));
                    // (upright they are at the foot, under the thumb)
                    if !crate::phone_foot::holds(app, ui.ctx()) && crate::phone_foot::filters(app) {
                        let label = l.t("Filters", "Filtres");
                        let on = crate::phone_sheet::shown(app) == Some(crate::phone_sheet::What::Filters);
                        let r = widgets::icon_toggle(ui, Icon::Filter, label, true, on);
                        widgets::switches(&r, on);
                        if r.clicked() {
                            crate::phone_sheet::toggle(app, crate::phone_sheet::What::Filters);
                        }
                    }
                }
                if lying && app.report_loaded() && app.tab == crate::app::Tab::Report {
                    one_line(app, ui);
                } else {
                    name(app, ui);
                }
            });
        });
    crate::keyboard::section(app, ui, Section::Ribbon, r.response.rect);
}

/// What the foot of an upright phone has, in the room the bar of a lying one leaves (from its right):
/// what happens, then the page tabs from the left.
fn one_line(app: &mut App, ui: &mut Ui) {
    happens(app, ui);
    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
        crate::reading::tabs(app, ui, BAR_H);
    });
}

/// What happens, in the bar of a phone on its side (from its right).
pub(crate) fn happens(app: &mut App, ui: &mut Ui) {
    if app.lost() {
        app.connection_pill(ui);
    }
    if app.pages.as_ref().is_some_and(crate::pages::Pages::busy) || app.faces.pending() {
        ui.add(egui::Spinner::new().size(14.0));
    }
    crate::stop_ui::button(app, ui);
    // the message takes a part of the room only while there is one: the page never moves for it
    let room = ui.available_width() * if app.status.is_empty() { 0.0 } else { 0.4 };
    app.message(ui, room);
}

/// The button that opens or closes the sheet of `pane`.
fn pane_button(app: &mut App, ui: &mut Ui, pane: Pane, icon: Icon, label: &str) {
    let on = crate::panes::shown(app, pane);
    let r = widgets::icon_toggle(ui, icon, label, true, on);
    widgets::switches(&r, on);
    if r.clicked() {
        if on {
            crate::panes::close_pane(app, pane);
        } else {
            crate::panes::open_pane(app, pane);
        }
    }
}

/// The document's name in the room left, from the left, cut where it ends.
pub(crate) fn name(app: &App, ui: &mut Ui) {
    let room = ui.available_width() - 8.0;
    if room < 40.0 {
        return;
    }
    let (name, _) = app.header();
    let t = Tokens::of(app.prefs.theme);
    ui.allocate_ui_with_layout(
        vec2(room, ui.available_height()),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_width(room);
            ui.add_space(8.0);
            // the page read, whose tabs a phone has no room for, under the report's name
            let page = app
                .page_names()
                .get(app.active_page())
                .filter(|_| crate::phone_foot::holds(app, ui.ctx()))
                .map(|p| p.1.clone());
            let Some(page) = page else {
                let text = RichText::new(name).font(theme::font(14.0)).color(t.text);
                ui.add(egui::Label::new(text).truncate());
                return;
            };
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.spacing_mut().interact_size.y = 0.0;
                ui.add_space(6.0);
                let text = RichText::new(page).font(theme::bold(15.0)).color(t.text);
                ui.add(egui::Label::new(text).truncate());
                let text = RichText::new(name).font(theme::font(12.0)).color(t.text_dim);
                ui.add(egui::Label::new(text).truncate());
            });
        },
    );
}

/// The menu of what has no room, under its button.
pub fn more(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let label = l.t("More", "Plus");
    let open = egui::Popup::is_any_open(ui.ctx());
    let r = widgets::icon_toggle(ui, Icon::More, label, true, false);
    if open {
        // the list it opens is under it, whole
        ui.ctx().request_repaint();
    }
    egui::Popup::menu(&r)
        .id(r.id.with("more"))
        // the theme and the page's own choices are menus of settings too
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            thumbs(ui);
            let room = ui.ctx().content_rect();
            ui.set_width((room.width() - 40.0).min(300.0));
            let h = (room.height() - BAR_H - 24.0).max(80.0);
            egui::ScrollArea::vertical()
                .id_salt("bicraft-phone-menu")
                .max_height(h)
                .min_scrolled_height(h)
                .show(ui, |ui| {
                    ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        if items(app, ui) {
                            ui.close();
                        }
                    });
                });
        });
}

/// An entry of the menu; true when it is chosen.
fn entry(ui: &mut Ui, icon: Icon, label: &str, st: &Result<(), String>, on: bool) -> bool {
    let r = widgets::small_button(ui, icon, label, st.is_ok(), on);
    if on {
        widgets::switches(&r, on);
    }
    match st {
        Ok(()) => r.clicked(),
        Err(why) => {
            r.on_hover_text(why);
            false
        }
    }
}

/// A line of the menu that only says something.
fn line(ui: &mut Ui, text: String) {
    let t = Tokens::get(ui.ctx());
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        ui.add_space(10.0);
        ui.add(egui::Label::new(RichText::new(text).font(theme::font(12.0)).color(t.text_dim)).truncate());
    });
}

/// The menu's entries; true when one that ends the visit was chosen.
fn items(app: &mut App, ui: &mut Ui) -> bool {
    let l = app.lang;
    let mut done = false;
    if app.chrome == crate::reading::Chrome::Full {
        line(ui, app.header().0);
        let search = l.t("Search commands", "Rechercher une commande");
        if entry(ui, Icon::Search, search, &Ok(()), false) {
            crate::palette::toggle(app);
            done = true;
        }
        if entry(ui, Icon::Settings, l.t("Settings", "Paramètres"), &Ok(()), false) {
            crate::options_dialog::open(app, crate::options_dialog::Page::start(app.has_doc()));
            done = true;
        }
        ui.separator();
    } else if !crate::phone_home::shown(app, ui.ctx()) {
        done |= crate::reading::menu(app, ui);
        ui.separator();
    }
    for (b, label) in crate::title_row::themes(l) {
        let icon = if b == Brightness::Light {
            Icon::Sun
        } else {
            Icon::Moon
        };
        if entry(ui, icon, label, &Ok(()), app.prefs.theme == b) {
            app.set_theme(b);
        }
    }
    ui.separator();
    if !crate::phone_home::shown(app, ui.ctx()) {
        crate::title_row::saved_file(app, ui);
    }
    app.account(ui);
    done
}

/// The line at the foot of a reading view, while there is something to say: what happens, and a connection
/// that is lost.
pub fn status(app: &mut App, ui: &mut Ui) {
    let t = Tokens::of(app.prefs.theme);
    // what can be stopped is stopped with a thumb
    let stops = app.oldest_call(crate::stop_ui::LONG).is_some();
    // the tabs over it say the page: it is there while something happens
    if !stops && !app.lost() && app.status.is_empty() && !crate::last_state::says(app) {
        crate::reading::said(app, ui);
        return;
    }
    let r = egui::Panel::bottom("bicraft-status")
        .exact_size(if stops { THUMB } else { LINE_H })
        .frame(
            egui::Frame::NONE
                .fill(t.chrome)
                .inner_margin(egui::Margin::symmetric(12, 0)),
        )
        .show(ui, |ui| {
            if stops {
                thumbs(ui);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if app.lost() {
                    app.connection_pill(ui);
                }
                if app.pages.as_ref().is_some_and(crate::pages::Pages::busy) || app.faces.pending() {
                    ui.add(egui::Spinner::new().size(14.0));
                }
                crate::stop_ui::button(app, ui);
                crate::last_state::status(app, ui);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    app.message(ui, ui.available_width().max(0.0));
                });
            });
        });
    crate::keyboard::section(app, ui, Section::Status, r.response.rect);
}

// ----- the page -----

/// Whether the page is placed here ([`page`]) rather than as in any other window.
pub fn places(app: &App, ctx: &egui::Context) -> bool {
    !crate::focus::active(app) && !app.playing() && reads(app, ctx)
}

/// Before page `page` is drawn in a room of `room`: another one is seen as it opens, from its top; the same
/// one in another room (the phone turned, the browser's bar or the keyboard come or gone), or in its other
/// layout, where it was read and as near as it was brought.
pub fn begin(app: &mut App, page: usize, phone: bool, room: Vec2) {
    let was = app.phone.of.replace((page, phone, room));
    if was != app.phone.of {
        app.phone.glide = Vec2::ZERO;
    }
    if was.is_none_or(|w| w.0 != page) {
        app.phone.zoom = None;
        app.phone.read = [Vec2::ZERO; 2];
        app.phone.go = Some(Vec2::ZERO);
        app.phone.finger.tap = None;
    } else if was != app.phone.of {
        app.phone.go = None;
        app.phone.turned = true;
    }
}

/// The page, `size` report pixels, in the room left: fitted to the width (to the screen of a phone on its
/// side), or as near as the fingers
/// brought it; `draw` draws it at a zoom.
pub fn page(app: &mut App, ui: &mut Ui, size: Vec2, draw: impl FnOnce(&mut App, &mut Ui, f32)) {
    let view = ui.available_size();
    let wide = view.x / size.x.max(1.0);
    app.phone.rest = match frame(app, ui.ctx()) {
        Some(Frame::Lying) => wide.min(view.y / size.y.max(1.0)),
        _ => wide,
    }
    .clamp(0.05, 8.0);
    // (nearer than it opens, or as it opens)
    app.phone.zoom = app.phone.zoom.filter(|z| *z > app.phone.rest * 1.01);
    let zoom = app.phone.zoom.unwrap_or(app.phone.rest).min(most(size));
    let layout = usize::from(crate::mobile::drawn(app));
    if std::mem::take(&mut app.phone.turned) {
        app.phone.go = app.phone.read.get(layout).map(|part| *part * size * zoom);
    }
    let pad = padding(app, view, size * zoom);
    if crate::mobile::drawn(app) {
        // the page's own ground goes on under a short one
        let all = ui.available_rect_before_wrap();
        ui.painter()
            .rect_filled(all, 0.0, crate::phone_visual::ground(app).0);
    }
    let to = app.phone.go.take().unwrap_or(app.phone.at);
    app.phone.at = within(to, size * zoom, view);
    let wheel = ui.input(|i| i.smooth_scroll_delta()) != Vec2::ZERO;
    // (its edges are the screen's: no figure is dimmed there)
    ui.spacing_mut().scroll.fade.strength = 0.0;
    let area = egui::ScrollArea::both()
        .id_salt("bicraft-page-read")
        .auto_shrink([false, false])
        .scroll_source(egui::containers::scroll_area::ScrollSource::MOUSE_WHEEL)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .scroll_offset(app.phone.at);
    let out = area.show(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        ui.add_space(pad.y);
        ui.horizontal(|ui| {
            ui.add_space(pad.x);
            draw(app, ui, zoom);
        });
    });
    // (the area rounds its place at each frame, and the page would creep: only the wheel moves it)
    if wheel {
        app.phone.at = out.state.clamped_offset();
    }
    // along a side that is whole in sight nothing was read further
    let drawn = size * zoom;
    let at = app.phone.at;
    if let Some(read) = app.phone.read.get_mut(layout) {
        if drawn.x > view.x + 1.0 {
            read.x = at.x / drawn.x;
        }
        if drawn.y > view.y + 1.0 {
            read.y = at.y / drawn.y;
        }
    }
}

/// What a window that showed a picture of the page while it was loading asks before the picture goes
/// (docs/dev/browser-app.md, "The first page on a phone").
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Opened {
    /// The page is not drawn yet.
    NotYet,
    /// It is drawn: how far from the window's top it starts, and whether what is in sight is sharp.
    Drawn { top: f32, sharp: bool },
    /// The window shows something else: a message, no report, the page of a computer on an upright phone.
    Other,
}

/// Where the opening of the report is.
pub fn opened(app: &App, ctx: &egui::Context) -> Opened {
    if app.ended || app.error.is_some() {
        return Opened::Other;
    }
    let Some(l) = &app.loaded else {
        return Opened::NotYet;
    };
    let page = app.active_page();
    let over = crate::phone_sheet::shown(app).is_some() || app.popup.is_some();
    let frame = frame(app, ctx);
    if over || frame.is_none() || !app.report_loaded() || app.page_names().is_empty() {
        return Opened::Other;
    }
    let drawn = app
        .shown
        .as_ref()
        .is_some_and(|(k, _)| k.seq == l.seq && k.page == page);
    match app.placed.filter(|_| drawn) {
        Some(_) if frame == Some(Frame::Upright) && !crate::mobile::drawn(app) => Opened::Other,
        // (a phone on its side shows the computer's page, whole)
        Some(p) => Opened::Drawn {
            top: p.rect.min.y + app.phone.at.y,
            sharp: crate::phone_tiles::sharp(app, ctx.pixels_per_point()),
        },
        None => Opened::NotYet,
    }
}

/// Puts the page where its reader had scrolled the picture of it: `y` points down.
pub fn read_from(app: &mut App, y: f32) {
    app.phone.go = Some(vec2(0.0, y.max(0.0)));
}

/// The nearest a page of `size` report pixels comes.
fn most(size: Vec2) -> f32 {
    NEAREST.min(LONGEST / size.max_elem().max(1.0)).max(0.05)
}

/// The scroll `to`, kept on what is drawn of `drawn` points in a view of `view`.
fn within(to: Vec2, drawn: Vec2, view: Vec2) -> Vec2 {
    to.max(Vec2::ZERO).min((drawn - view).max(Vec2::ZERO))
}

/// A visual takes the finger down on the page: its items or its map follow it.
pub(crate) fn take(app: &mut App) {
    app.phone.finger.taken = true;
}

/// Whether the finger down moves the page already.
pub(crate) fn moves(app: &App) -> bool {
    app.phone.finger.moved
}

/// What the fingers do to the page in `view` (points), `size` report pixels, whose place was `resp`.
pub fn fingers(app: &mut App, ui: &Ui, resp: &egui::Response, view: Rect, size: Vec2) {
    if !places(app, ui.ctx()) {
        return;
    }
    let Some(placed) = app.placed else { return };
    let (two, pressed, down, touch, at, delta, time, speed) = ui.input(|i| {
        (
            i.multi_touch(),
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            i.any_touches(),
            i.pointer.latest_pos(),
            i.pointer.delta(),
            i.time,
            i.pointer.velocity(),
        )
    });
    if pressed {
        app.phone.stopped = app.phone.glide != Vec2::ZERO;
        app.phone.glide = Vec2::ZERO;
        let from = at.filter(|p| view.contains(*p) && ui.ctx().layer_id_at(*p) == Some(ui.layer_id()));
        app.phone.finger = Finger {
            from,
            touch,
            tap: app.phone.finger.tap,
            ..Finger::default()
        };
    }
    let begun = app.phone.finger.from.is_some();
    if let Some(t) = two {
        app.phone.finger.two = true;
        if begun && !app.phone.finger.taken {
            let zoom = placed.zoom * t.zoom_delta;
            let on = match app.phone.finger.between {
                Some((n, on)) if n == t.num_touches => on,
                _ => (t.center_pos - t.translation_delta - placed.rect.min) / placed.zoom.max(1e-3),
            };
            app.phone.finger.between = Some((t.num_touches, on));
            bring(app, view, size, zoom, on, t.center_pos);
            ui.ctx().request_repaint();
        }
        return;
    }
    let f = &mut app.phone.finger;
    if f.two && down && !f.moved {
        // one of two fingers is left: the page follows it from where it is now
        f.from = at;
        f.moved = true;
        return;
    }
    if begun && down && !f.taken && resp.dragged_by(egui::PointerButton::Primary) {
        let start = !f.moved && ui.input(|i| i.pointer.is_decidedly_dragging());
        let by = if start {
            at.zip(f.from).map_or(delta, |(p, from)| p - from)
        } else if f.moved {
            delta
        } else {
            Vec2::ZERO
        };
        f.moved |= start;
        if by != Vec2::ZERO {
            f.speed = (speed, time);
            let to = view.min + padding(app, view.size(), size * placed.zoom) - placed.rect.min - by;
            app.phone.go = Some(to);
            ui.ctx().request_repaint();
        }
    }
    let ended = begun && ui.input(|i| i.pointer.primary_released());
    if ended {
        let f = std::mem::take(&mut app.phone.finger);
        app.phone.finger.tap = f.tap;
        let way = at.zip(f.from).map_or(Vec2::ZERO, |(p, from)| p - from);
        let whole = size.x * placed.zoom <= view.width() + 1.0;
        let sideways = way.x.abs() >= SWIPE && way.x.abs() > 1.8 * way.y.abs();
        if f.touch && !f.taken && !f.two && whole && sideways {
            turn(app, way.x < 0.0);
            return;
        }
        let still = app.shell.less_motion.as_ref().is_none_or(|less| less());
        if f.moved && f.touch && !f.taken && !f.two && !still && time - f.speed.1 < RESTED {
            app.phone.glide = f.speed.0;
        }
        if resp.clicked()
            && !app.phone.stopped
            && let Some(p) = at
            && !answers(app, p)
        {
            let twice = f
                .tap
                .is_some_and(|(then, q)| time - then < TWICE.0 && p.distance(q) < TWICE.1);
            app.phone.finger.tap = (!twice).then_some((time, p));
            if twice {
                let near = if app.phone.zoom.is_some() {
                    app.phone.rest
                } else if app.phone.rest < 0.5 {
                    1.0
                } else {
                    app.phone.rest * 2.0
                };
                let on = (p - placed.rect.min) / placed.zoom.max(1e-3);
                bring(app, view, size, near, on, p);
                ui.ctx().request_repaint();
            }
        }
    }
    if !down {
        app.phone.finger.taken = false;
        glide(app, ui, view.size(), size * placed.zoom);
    }
}

/// The page, `drawn` points large in a view of `view`, goes on by itself after the finger that threw it,
/// slower and slower, to its edge at most.
fn glide(app: &mut App, ui: &Ui, view: Vec2, drawn: Vec2) {
    let v = app.phone.glide;
    if v == Vec2::ZERO {
        return;
    }
    if !v.is_finite() || v.length() < SPEEDS.0 || app.phone.finger.from.is_some() {
        app.phone.glide = Vec2::ZERO;
        return;
    }
    let v = v * (SPEEDS.1 / v.length()).min(1.0);
    let dt = ui.input(|i| i.stable_dt).min(0.1);
    let slower = (-dt / GLIDE).exp();
    // (the way made at a speed that falls all along the frame: the same whatever their rate)
    let to = within(app.phone.at - v * GLIDE * (1.0 - slower), drawn, view);
    let on = |to: f32, at: f32, v: f32| if (to - at).abs() < 0.01 { 0.0 } else { v * slower };
    app.phone.glide = vec2(on(to.x, app.phone.at.x, v.x), on(to.y, app.phone.at.y, v.y));
    app.phone.go = Some(to);
    ui.ctx().request_repaint();
}

/// Whether the finger that taps only stopped the page.
pub(crate) fn stopped(app: &App) -> bool {
    app.phone.stopped
}

/// Where the reader of a phone tapped the page last, on nothing that answers: what a mouse shows over the
/// visual it rests on stands there.
pub(crate) fn tapped_at(app: &App, ctx: &egui::Context) -> Option<Pos2> {
    app.phone.finger.tap.map(|t| t.1).filter(|_| reads(app, ctx))
}

/// Where a page drawn `drawn` points large starts in a view of `view`: centred while it fits, one for a
/// phone from the top.
fn padding(app: &App, view: Vec2, drawn: Vec2) -> Vec2 {
    let pad = ((view - drawn) / 2.0).max(Vec2::ZERO);
    if crate::mobile::drawn(app) {
        vec2(pad.x, 0.0)
    } else {
        pad
    }
}

/// Draws the page at `zoom`, its place `on` (its own pixels) going under `now` (a screen point).
fn bring(app: &mut App, view: Rect, size: Vec2, zoom: f32, on: Vec2, now: Pos2) {
    if !zoom.is_finite() {
        return;
    }
    let rest = app.phone.rest;
    let zoom = zoom.min(most(size)).max(rest);
    app.phone.zoom = (zoom > rest * 1.01).then_some(zoom);
    let corner = now - on * zoom;
    app.phone.go = Some(view.min + padding(app, view.size(), size * zoom) - corner);
}

/// Whether a tap at `p` does something at once that a second one would do again: an item of a slicer,
/// a button, a list to open.
fn answers(app: &App, p: Pos2) -> bool {
    use bicraft_render::hits::HitAction;
    app.popup.is_some()
        || app.hit_at_screen(p).is_some_and(|h| match &h.action {
            HitAction::Send { action, .. } => !matches!(
                action.get("action").and_then(Value::as_str),
                Some("select" | "clear_selection")
            ),
            HitAction::Popup(_) => true,
            _ => false,
        })
}

/// Turns to the next page a reader sees, or to the one before.
fn turn(app: &mut App, next: bool) {
    let names = app.page_names();
    let now = app.active_page();
    let seen = |(i, p): (usize, &(String, String, bool))| (!p.2).then(|| (i, p.0.clone()));
    let mut all = names.iter().enumerate().filter_map(seen);
    let to = if next {
        all.find(|(i, _)| *i > now)
    } else {
        all.take_while(|(i, _)| *i < now).last()
    };
    if let Some((_, page)) = to {
        app.interact(json!({"action": "page", "page": page}));
    }
}

// ----- a slicer's sheet -----

/// A tap at `p`: on a slicer whose items are drawn smaller than a thumb it opens its values in a sheet,
/// and is spent (true).
pub fn tapped(app: &mut App, ctx: &egui::Context, p: Pos2) -> bool {
    use bicraft_render::hits::HitAction;
    if !reads(app, ctx) {
        return false;
    }
    let Some(placed) = app.placed else { return false };
    let Some(hit) = app.hit_at_screen(p) else {
        return false;
    };
    let page = format!("/report/pages/{}", app.active_page());
    let snap = app.loaded.as_ref().map(|l| l.snap.clone());
    let kind = snap.as_ref().and_then(|s| {
        s.pointer(&format!("{page}/visuals"))?
            .as_array()?
            .iter()
            .find(|v| v.get("name").and_then(Value::as_str) == Some(hit.visual.as_str()))?
            .get("type")?
            .as_str()
            .map(str::to_string)
    });
    if !matches!(
        kind.as_deref(),
        Some("slicer" | "listSlicer" | "advancedSlicerVisual" | "textSlicer")
    ) {
        return false;
    }
    let (_, _, w, h) = hit.shape.bounds();
    let large = w.min(h) * placed.zoom >= THUMB;
    if large && matches!(hit.action, HitAction::Send { .. }) {
        return false;
    }
    // what the slicer opens itself: a list, a range, dates, a text
    let own = app.shown.as_ref().and_then(|(_, img)| {
        img.as_ref().ok()?.hits.iter().find_map(|h| match &h.action {
            HitAction::Popup(s) if h.visual == hit.visual => Some(s.clone()),
            _ => None,
        })
    });
    let Some(spec) = own.or_else(|| values(app, &hit.visual)) else {
        return false;
    };
    app.phone.listed = app.loaded.as_ref().map(|l| l.seq);
    app.popup = Some(Popup::new(spec, p));
    true
}

/// The values of slicer `visual` as its list's popup has them; `None`: not a slicer of values.
fn values(app: &mut App, visual: &str) -> Option<Value> {
    let page = app.active_page();
    let faces = app.faces.shared();
    let fonts = app
        .phone
        .fonts
        .get_or_insert_with(|| crate::pages::font_book_with(faces));
    let l = app.loaded.as_ref()?;
    let v = l
        .snap
        .pointer(&format!("/report/pages/{page}/visuals"))?
        .as_array()?
        .iter()
        .find(|v| v.get("name").and_then(Value::as_str) == Some(visual))?;
    let (choices, more) = bicraft_render::words::slicer_items(&l.snap, v, fonts, None, MAX_VALUES)?;
    let items: Vec<Value> = choices
        .items
        .iter()
        .map(|c| json!({"label": c.label, "value": c.value, "on": c.on}))
        .collect();
    let name = l.snap.pointer(&format!("/report/pages/{page}/name"))?;
    Some(json!({
        "kind": "dropdown", "page": name, "visual": visual, "single": choices.single,
        "listed": true, "cut": more, "items": items,
    }))
}

/// Keeps the open sheet of a list slicer up to date with the snapshot shown.
pub(crate) fn listed(app: &mut App) {
    let seq = app.loaded.as_ref().map(|l| l.seq);
    let visual = app
        .popup
        .as_ref()
        .filter(|p| p.spec.get("listed").is_some())
        .and_then(|p| p.spec.get("visual")?.as_str().map(str::to_string));
    let Some(visual) = visual.filter(|_| app.phone.listed != seq) else {
        return;
    };
    app.phone.listed = seq;
    match (values(app, &visual), &mut app.popup) {
        (Some(spec), Some(p)) => p.spec = spec,
        // the slicer is gone
        _ => app.popup = None,
    }
}

/// The title of a slicer's sheet, with Clear and Close: what they do.
pub(crate) fn sheet_title(ui: &mut Ui, l: crate::i18n::Lang, name: &str) -> (bool, bool) {
    let (mut clear, mut close) = (false, false);
    let row = vec2(ui.available_width(), THUMB);
    ui.allocate_ui_with_layout(row, egui::Layout::right_to_left(egui::Align::Center), |ui| {
        close = widgets::icon_toggle(ui, Icon::Close, l.t("Close", "Fermer"), true, false).clicked();
        clear = ui.button(l.t("Clear", "Effacer")).clicked();
        let t = Tokens::get(ui.ctx());
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            let text = RichText::new(clip(name, 80))
                .font(theme::bold(14.0))
                .color(t.text);
            ui.add(egui::Label::new(text).truncate());
        });
    });
    (clear, close)
}

/// Where a sheet of the window stands: at its foot, over its whole width.
pub(crate) fn sheet(ctx: &egui::Context) -> egui::Area {
    let room = ctx.content_rect();
    egui::Area::new(egui::Id::unique("bicraft-popup"))
        .order(egui::Order::Foreground)
        .pivot(egui::Align2::LEFT_BOTTOM)
        .fixed_pos(pos2(room.min.x, room.max.y))
}
