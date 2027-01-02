//! The sheets of a phone (docs/dev/browser-app.md, "On a phone"): they come from its foot, half its height or whole,
//! pulled by their handle, and hold the page's filters, the list of its pages, or what a reader may take away.
//!
//! Role: edit filter page (ui)
//!
//! - **Pulled.** The strip with the handle and the title follows the finger; let go, the sheet goes to half or
//!   whole, or away when it was thrown or left low ([`Place`]). The cross, Escape, the browser's back and a
//!   tap beside it close it too. It does not move by itself where the system asks for less motion.
//! - **The filters** ([`filters`]): each choice in the form of what it chooses: a period as Month, Quarter,
//!   Year or Free, names as a search and pills with the chosen ones first, a few values as switches, numbers as
//!   a slider. What is touched is staged ([`crate::phone_filters`]); the button says the page's first figure
//!   with it, and the page takes it when the button is touched.

use std::collections::BTreeMap;

use bicraft_render::slicer_levels::Node;
use bicraft_render::words::Levels;
use egui::{Align2, Color32, CornerRadius, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Value, json};

use crate::App;
use crate::i18n::Lang;
use crate::icons::{self, Icon};
use crate::phone::THUMB;
use crate::phone_choices::{self, Choice, Grain, Item, Kind, Of, Pick};
use crate::phone_filters::{self, Figure, Found, Look};
use crate::theme::{self, Tokens};
use crate::widgets::{self, Why};

/// Height of the strip one pulls, and of the foot with the buttons.
const HEAD: f32 = 60.0;
const FOOT: f32 = 72.0;
/// Room at the sides.
const SIDE: f32 = 16.0;
/// What stays of the page over a whole sheet.
const ABOVE: f32 = 28.0;
/// The widest a sheet is (a phone on its side).
const WIDEST: f32 = 560.0;
/// The share of the screen a sheet opens to.
const HALF: f32 = 0.56;
/// How fast a throw is (points a second).
const THROW: f32 = 700.0;
/// Most pills of a list at first, and more at each touch of the button after them.
const PILLS: usize = 24;
/// The most periods offered.
const MOST_PERIODS: usize = 60;
/// A list longer than this has a search.
const SEARCHED: usize = 8;

/// What a sheet holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    Filters,
    Pages,
    Share,
}

/// Where a sheet rests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Half,
    Whole,
    /// Going away.
    Gone,
}

/// The sheet over the page.
pub struct Sheet {
    pub what: What,
    /// The page it was opened on: another one closes it.
    pub(crate) page: usize,
    /// What is chosen in it and not on the page yet.
    pub(crate) picks: BTreeMap<Of, Pick>,
    pub(crate) figure: Figure,
    pub(crate) found: Option<Found>,
    /// The search of each list, how many pills it shows, the length of each period, the days typed.
    search: BTreeMap<Of, String>,
    /// The items open in each list of several levels (their paths).
    opened: BTreeMap<Of, Vec<Value>>,
    shown: BTreeMap<Of, usize>,
    grains: BTreeMap<Of, Grain>,
    days: BTreeMap<Of, [String; 2]>,
    /// The choice to bring in sight.
    to: Option<Of>,
    pub(crate) place: Place,
    /// How high it stands now (points), and while the strip is pulled.
    pub(crate) high: f32,
    pulled: bool,
    /// The height its content needs, once it was laid out.
    needs: Option<f32>,
    fresh: bool,
}

impl Sheet {
    fn new(what: What, page: usize, to: Option<Of>) -> Sheet {
        Sheet {
            what,
            page,
            picks: BTreeMap::new(),
            figure: Figure::default(),
            found: None,
            search: BTreeMap::new(),
            opened: BTreeMap::new(),
            shown: BTreeMap::new(),
            grains: BTreeMap::new(),
            days: BTreeMap::new(),
            to,
            place: Place::Half,
            high: 0.0,
            pulled: false,
            needs: None,
            fresh: true,
        }
    }

    /// How high it stands in `place` on a screen `room` high.
    fn rests(&self, place: Place, room: f32) -> f32 {
        let whole = (room - ABOVE).max(HEAD);
        // (a phone on its side has no half)
        let half = if room < crate::phone::LOW {
            whole
        } else {
            room * HALF
        };
        let most = match place {
            Place::Gone => return 0.0,
            Place::Half => half,
            Place::Whole => whole,
        };
        self.needs.map_or(most, |n| n.min(most)).max(HEAD)
    }
}

/// Opens the filters, at `to` when one is named.
pub fn open_filters(app: &mut App, to: Option<Of>) {
    phone_filters::read_values(app);
    open(app, What::Filters, to);
}

/// Opens sheet `what`, or closes it when it is the one open.
pub fn toggle(app: &mut App, what: What) {
    if shown(app) == Some(what) {
        close(app);
    } else if what == What::Filters {
        open_filters(app, None);
    } else {
        open(app, what, None);
    }
}

fn open(app: &mut App, what: What, to: Option<Of>) {
    app.popup = None;
    // (a pane over the page goes)
    crate::panes::close_pane(app, crate::panes::Pane::Filters);
    let page = app.active_page();
    app.phone.filters.sheet = Some(Sheet::new(what, page, to));
}

/// The sheet open, one going away left out.
pub fn shown(app: &App) -> Option<What> {
    let s = app.phone.filters.sheet.as_ref()?;
    (s.place != Place::Gone).then_some(s.what)
}

/// Closes the sheet: what was staged is left.
pub fn close(app: &mut App) {
    if let Some(s) = app.phone.filters.sheet.as_mut() {
        s.place = Place::Gone;
    }
}

/// What a sheet asks for once it is drawn.
#[derive(Default)]
struct Done {
    close: bool,
    send: Option<Vec<Value>>,
    page: Option<String>,
    pane: bool,
    share: Option<crate::reading::Share>,
}

/// The sheet, over everything else of the window.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut sheet) = app.phone.filters.sheet.take() else {
        return;
    };
    let room = ctx.content_rect();
    // egui's popups and the window's dialogs take the keys first
    let free = !app.keyboard.in_dialog() && !egui::Popup::is_any_open(ctx);
    if free && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        sheet.place = Place::Gone;
    }
    moves(app, ctx, &mut sheet, room.height());
    if sheet.place == Place::Gone && sheet.high < 1.0 {
        ctx.request_repaint();
        return;
    }
    let mut done = Done::default();
    let rest = sheet.rests(Place::Half, room.height()).max(sheet.high);
    let w = room.width().min(WIDEST);
    let top = room.max.y - sheet.high;
    let rect = Rect::from_min_size(pos2(room.center().x - w / 2.0, top), vec2(w, rest));
    let t = Tokens::get(ctx);
    let title = match sheet.what {
        What::Filters => app.lang.t("Filters", "Filtres"),
        What::Pages => app.lang.t("Pages", "Pages"),
        What::Share => app.lang.t("Share", "Partager"),
    };
    egui::Area::new(egui::Id::unique("bicraft-phone-sheet"))
        .order(egui::Order::Foreground)
        .fixed_pos(room.min)
        .constrain(false)
        .show(ctx, |ui| {
            ui.set_clip_rect(room);
            // the page behind takes no touch: one beside the sheet closes it
            ui.allocate_exact_size(room.size(), Sense::hover());
            let beside = ui.input(|i| {
                let at = i.pointer.interact_pos().filter(|_| i.pointer.primary_clicked());
                at.is_some_and(|p| !rect.contains(p))
            });
            let share = (sheet.high / room.height().max(1.0)).clamp(0.0, 1.0);
            let shade = Color32::from_black_alpha(((share * 2.0).min(1.0) * 110.0) as u8);
            ui.painter().rect_filled(room, 0.0, shade);
            if beside && !sheet.fresh {
                done.close = true;
            }
            let round = CornerRadius {
                nw: 18,
                ne: 18,
                sw: 0,
                se: 0,
            };
            ui.painter().rect(
                rect,
                round,
                t.card,
                Stroke::new(1.0, t.card_border),
                StrokeKind::Inside,
            );
            let mut ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .accessibility_role(egui::accesskit::Role::Dialog)
                    .accessibility_label(title),
            );
            ui.set_clip_rect(rect.intersect(room));
            crate::phone::thumbs(&mut ui);
            head(app, &mut ui, &mut sheet, rect, title, &mut done);
            let body = rect.with_min_y(rect.min.y + HEAD);
            match sheet.what {
                What::Filters => filters(app, &mut ui, &mut sheet, body, &mut done),
                What::Pages => pages(app, &mut ui, &mut sheet, body, &mut done),
                What::Share => share_items(app, &mut ui, &mut sheet, body, &mut done),
            }
        });
    sheet.fresh = false;
    if done.close {
        sheet.place = Place::Gone;
    }
    app.phone.filters.sheet = Some(sheet);
    if let Some(all) = done.send {
        close(app);
        phone_filters::send(app, all);
    }
    if let Some(page) = done.page {
        close(app);
        app.interact(json!({"action": "page", "page": page}));
    }
    if let Some(what) = done.share {
        close(app);
        crate::reading::share(app, what);
    }
    if done.pane {
        app.phone.filters.sheet = None;
        crate::panes::open_pane(app, crate::panes::Pane::Filters);
    }
}

/// Brings the sheet to where it rests, unless a finger holds it.
fn moves(app: &App, ctx: &egui::Context, s: &mut Sheet, room: f32) {
    if s.pulled {
        return;
    }
    let to = s.rests(s.place, room);
    let still = app.shell.less_motion.as_ref().is_none_or(|less| less());
    let left = to - s.high;
    if still || left.abs() < 1.0 {
        s.high = to;
        return;
    }
    let dt = ctx.input(|i| i.stable_dt).clamp(0.0, 0.05);
    s.high += left * (1.0 - (-18.0 * dt).exp());
    ctx.request_repaint();
}

/// The strip with the handle, the title and the cross.
fn head(app: &App, ui: &mut Ui, s: &mut Sheet, rect: Rect, title: &str, done: &mut Done) {
    let l = app.lang;
    let t = Tokens::get(ui.ctx());
    let strip = Rect::from_min_size(rect.min, vec2(rect.width(), HEAD));
    let cross = Rect::from_center_size(
        pos2(
            strip.max.x - SIDE - THUMB / 2.0 + 8.0,
            strip.max.y - THUMB / 2.0 - 4.0,
        ),
        vec2(THUMB, THUMB),
    );
    let grip = Rect::from_center_size(pos2(strip.center().x, strip.min.y + 9.0), vec2(40.0, 4.0));
    ui.painter().rect_filled(grip, 2.0, t.border);
    let hold = ui.interact(
        strip.with_max_x(cross.min.x),
        ui.scope_id().with("strip"),
        Sense::click_and_drag(),
    );
    // (from the keyboard, the strip opens the sheet whole and back)
    let whole = s.place == Place::Whole;
    hold.widget_info(|| {
        let what = l.t("Whole height", "Toute la hauteur");
        egui::WidgetInfo::selected(egui::Role::Button, true, whole, what)
    });
    if hold.has_focus() {
        ui.painter().rect_stroke(
            grip.expand(5.0),
            4.0,
            Stroke::new(2.0, t.focus),
            StrokeKind::Outside,
        );
    }
    let room = ui.ctx().content_rect().height();
    if hold.clicked() {
        s.place = if whole { Place::Half } else { Place::Whole };
    }
    if hold.drag_started() {
        s.pulled = true;
    }
    if hold.dragged() {
        s.high = (s.high - hold.drag_delta().y).clamp(0.0, s.rests(Place::Whole, room));
        ui.ctx().request_repaint();
    }
    if hold.drag_stopped() || (s.pulled && !ui.input(|i| i.pointer.any_down())) {
        s.pulled = false;
        let speed = ui.input(|i| i.pointer.velocity().y);
        let (half, all) = (s.rests(Place::Half, room), s.rests(Place::Whole, room));
        s.place = if speed > THROW || s.high < half * 0.6 {
            // (thrown down from the top it stops half-way)
            if s.high > half + 40.0 {
                Place::Half
            } else {
                Place::Gone
            }
        } else if speed < -THROW || s.high > (half + all) / 2.0 {
            Place::Whole
        } else {
            Place::Half
        };
        ui.ctx().request_repaint();
    }
    ui.painter().text(
        pos2(strip.min.x + SIDE, cross.center().y),
        Align2::LEFT_CENTER,
        title,
        theme::bold(20.0),
        t.text,
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(cross), |ui| {
        done.close |= widgets::icon_toggle(ui, Icon::Close, l.t("Close", "Fermer"), true, false).clicked();
    });
}

/// What scrolls in a sheet, over the foot: its content's height is what the sheet needs.
fn scrolled(ui: &mut Ui, s: &mut Sheet, body: Rect, foot: f32, add: impl FnOnce(&mut Ui, &mut Sheet)) {
    let sight = ui.ctx().content_rect().max.y;
    // (what is under the screen's edge while the sheet moves is not in sight)
    let view = body.with_max_y((body.max.y.min(sight) - foot).max(body.min.y));
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(view));
    inner.set_clip_rect(view.intersect(ui.clip_rect()));
    let out = egui::ScrollArea::vertical()
        .id_salt(("bicraft-phone-sheet-body", s.what as u8))
        .auto_shrink([false, false])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(&mut inner, |ui| {
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(SIDE as i8, 0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    add(ui, s);
                });
        });
    let needs = out.content_size.y + HEAD + foot + 8.0;
    if s.needs.is_none_or(|n| (n - needs).abs() > 0.5) {
        s.needs = Some(needs);
        ui.ctx().request_repaint();
    }
}

// ----- the pages and what goes away -----

/// One line of a sheet; true when it is touched.
fn row(ui: &mut Ui, icon: Icon, label: &str, on: bool) -> bool {
    let t = Tokens::get(ui.ctx());
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, label));
    let p = ui.painter();
    let round = CornerRadius::same(10);
    let fill = if on {
        t.selected
    } else if r.is_pointer_button_down_on() {
        t.pressed
    } else if r.hovered() {
        t.hover
    } else {
        Color32::TRANSPARENT
    };
    p.rect_filled(rect, round, fill);
    if r.has_focus() {
        p.rect_stroke(rect, round, Stroke::new(2.0, t.focus), StrokeKind::Inside);
    }
    let at = Rect::from_center_size(pos2(rect.min.x + 24.0, rect.center().y), vec2(22.0, 22.0));
    icons::paint(p, at, icon, t.text, false);
    let end = if on { 40.0 } else { 12.0 };
    let font = if on { theme::bold(16.0) } else { theme::font(16.0) };
    let mut job = egui::text::LayoutJob::simple_singleline(label.to_string(), font, t.text);
    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.width() - 48.0 - end).max(20.0));
    let text = ui.fonts_mut(|f| f.layout_job(job));
    let p = ui.painter();
    p.galley(
        pos2(rect.min.x + 48.0, rect.center().y - text.size().y / 2.0),
        text,
        t.text,
    );
    if on {
        // (colour alone would not say it)
        let c = pos2(rect.max.x - 22.0, rect.center().y);
        icons::paint(
            p,
            Rect::from_center_size(c, vec2(18.0, 18.0)),
            Icon::Check,
            t.text,
            false,
        );
    }
    r.clicked()
}

/// The pages a reader sees: a touch goes there.
fn pages(app: &App, ui: &mut Ui, s: &mut Sheet, body: Rect, done: &mut Done) {
    let Some(snap) = app.loaded.as_ref().map(|l| &l.snap) else {
        return;
    };
    let active = app.active_page();
    let all = crate::page_tabs::tab_pages(snap);
    scrolled(ui, s, body, 0.0, |ui, _| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for (i, p) in all.iter().enumerate().filter(|(i, p)| !p.hidden || *i == active) {
            if row(ui, Icon::Page, &p.label, i == active) {
                match i == active {
                    true => done.close = true,
                    false => done.page = Some(p.name.clone()),
                }
            }
        }
        ui.add_space(12.0);
    });
}

fn share_items(app: &App, ui: &mut Ui, s: &mut Sheet, body: Rect, done: &mut Done) {
    let all = crate::reading::shared(app);
    scrolled(ui, s, body, 0.0, |ui, _| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for (what, icon, label) in all {
            if row(ui, icon, label, false) {
                done.share = Some(what);
            }
        }
        ui.add_space(12.0);
    });
}

// ----- the filters -----

fn filters(app: &mut App, ui: &mut Ui, s: &mut Sheet, body: Rect, done: &mut Done) {
    let l = app.lang;
    let choices = std::mem::take(&mut app.phone.filters.choices);
    let pane = crate::panes::filters_offered(app);
    scrolled(ui, s, body, FOOT, |ui, s| {
        if choices.is_empty() {
            let t = Tokens::get(ui.ctx());
            let text = l.t("No filter on this page", "Aucun filtre sur cette page");
            ui.label(RichText::new(text).font(theme::font(16.0)).color(t.text_dim));
        }
        for c in &choices {
            let before = ui.cursor().min;
            ui.push_id(&c.of, |ui| choice(app, ui, s, c));
            if s.to.as_ref() == Some(&c.of) && !ui.is_sizing_pass() {
                let at = Rect::from_min_max(before, pos2(ui.max_rect().max.x, ui.cursor().min.y));
                ui.scroll_to_rect_animation(at, Some(egui::Align::Min), egui::style::ScrollAnimation::none());
                // (once more when its height is known)
                if s.needs.is_some() {
                    s.to = None;
                }
            }
            ui.add_space(14.0);
        }
        if pane {
            let label = l.t("All the conditions", "Toutes les conditions");
            done.pane = row(ui, Icon::Filter, label, false);
        }
        ui.add_space(8.0);
    });
    app.phone.filters.choices = choices;
    foot(app, ui, s, body, done);
}

/// Clear, and the button that says the page's first figure under what is chosen.
fn foot(app: &mut App, ui: &mut Ui, s: &mut Sheet, body: Rect, done: &mut Done) {
    let l = app.lang;
    let t = Tokens::get(ui.ctx());
    let actions = phone_filters::staged(app, &s.picks);
    let ctx = ui.ctx().clone();
    let said = phone_filters::foretold(app, &ctx, &mut s.figure, &actions);
    let all = &app.phone.filters.choices;
    let pick = |c: &Choice| s.picks.get(&c.of).unwrap_or(&c.now).clone();
    let any = all.iter().any(|c| c.clears() && pick(c) != Pick::All);
    let bottom = body.max.y.min(ctx.content_rect().max.y);
    let strip = Rect::from_min_max(pos2(body.min.x, bottom - FOOT), pos2(body.max.x, bottom));
    ui.painter().rect_filled(strip, 0.0, t.card);
    ui.painter()
        .hline(strip.x_range(), strip.min.y, Stroke::new(1.0, t.separator));
    let inner = strip.shrink2(vec2(SIDE, 10.0));
    let clear = l.t("Clear", "Effacer");
    let nothing = l.t("Nothing is chosen", "Rien n'est choisi");
    let w = (phone_filters::pill_width(ui, clear, false) + 12.0).min(inner.width() * 0.45);
    let (a, b) = inner.split_left_right_at_x(inner.min.x + w);
    if button(ui, a, "clear", clear, (any, false), nothing) {
        for c in all.iter().filter(|c| c.clears()) {
            s.picks.insert(c.of.clone(), Pick::All);
        }
        s.days.clear();
    }
    let label = match &said {
        Some(Ok(figure)) => crate::tr!(l, "See {figure}", "Voir {figure}", figure),
        _ => l.t("See the page", "Voir la page").to_string(),
    };
    let b = b.with_min_x(b.min.x + 10.0);
    if button(ui, b, "see", &label, (true, true), "") {
        if actions.is_empty() {
            done.close = true;
        } else {
            done.send = Some(actions);
        }
    }
    match &said {
        None if app.loaded.is_some() && s.figure.waits() => {
            let r = Rect::from_center_size(pos2(b.max.x - 24.0, b.center().y), vec2(18.0, 18.0));
            egui::Spinner::new().color(t.accent_text).paint_at(ui, r);
        }
        _ => {
            // a screen reader is told the figure once it is there, the focus left where it is
            let id = ui.scope_id().with("said");
            ui.interact(Rect::from_min_size(b.min, vec2(1.0, 1.0)), id, Sense::hover());
            crate::keyboard::live_region(&ctx, id, if matches!(said, Some(Ok(_))) { &label } else { "" });
        }
    }
}

/// A button of the foot; `(enabled, main)`, and `why` it is not enabled.
fn button(ui: &mut Ui, at: Rect, id: &str, label: &str, (enabled, main): (bool, bool), why: &str) -> bool {
    let t = Tokens::get(ui.ctx());
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let r = ui.interact(at, ui.scope_id().with(id), sense);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    let r = r.why(enabled, why);
    let round = CornerRadius::same(12);
    let down = r.is_pointer_button_down_on();
    let (fill, ink) = match (main, enabled) {
        (true, _) if down => (t.accent_pressed, t.accent_text),
        (true, _) => (t.accent, t.accent_text),
        (false, false) => (Color32::TRANSPARENT, t.text_faint),
        (false, true) if down => (t.pressed, t.text),
        (false, true) => (Color32::TRANSPARENT, t.text),
    };
    ui.painter().rect_filled(at, round, fill);
    if r.has_focus() {
        ui.painter()
            .rect_stroke(at, round, Stroke::new(2.0, t.focus), StrokeKind::Inside);
    }
    let font = if main {
        theme::bold(17.0)
    } else {
        theme::font(16.0)
    };
    ui.painter().with_clip_rect(at.intersect(ui.clip_rect())).text(
        at.center(),
        Align2::CENTER_CENTER,
        label,
        font,
        ink,
    );
    enabled && r.clicked()
}

/// One choice: its name, then what fits its kind.
fn choice(app: &mut App, ui: &mut Ui, s: &mut Sheet, c: &Choice) {
    let l = app.lang;
    let t = Tokens::get(ui.ctx());
    let pick = s.picks.get(&c.of).unwrap_or(&c.now).clone();
    ui.spacing_mut().item_spacing = vec2(8.0, 2.0);
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        if c.locked {
            let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
            icons::paint(ui.painter(), r, Icon::Lock, t.text_dim, false);
        }
        let name = RichText::new(crate::app::clip(&c.name, 60))
            .font(theme::bold(14.0))
            .color(t.text_dim);
        ui.add(egui::Label::new(name).truncate());
    });
    let said = |pick: &Pick| match c.short(pick, l) {
        Some(t) => t,
        None => l.t("All", "Tout").to_string(),
    };
    if c.locked {
        // (its author let nobody change it)
        ui.label(RichText::new(said(&pick)).font(theme::font(16.0)).color(t.text));
        return;
    }
    let new = match &c.kind {
        Kind::List { items, .. } if phone_filters::switches(&c.kind) => {
            let mut new = None;
            for i in items {
                let on = pick == Pick::All || c.on(&pick, &i.value);
                if switch_row(ui, &i.label, on) {
                    new = Some(c.touched(&pick, &i.value, true));
                }
            }
            new
        }
        Kind::List { .. } => names(app, ui, s, c, &pick),
        Kind::Levels { items, .. } => levels(ui, l, s, c, items, &pick),
        Kind::Range { ends, sets } => {
            let now = match pick {
                Pick::Numbers(a, b) => (a, b),
                _ => (None, None),
            };
            let whole = c.written.1.eq_ignore_ascii_case("int64");
            slider(ui, l, (*ends, *sets), now, whole, &|x| c.label(&json!(x), l)).map(|(a, b)| numbers(a, b))
        }
        Kind::Period { ends, sets } => period(ui, l, s, c, (*ends, *sets), &pick),
        Kind::Relative => {
            let mut new = None;
            ui.horizontal_wrapped(|ui| {
                for i in 0..phone_choices::RELATIVE.len() {
                    let on = pick == Pick::Relative(i);
                    if pill(ui, phone_choices::relative_words(i, l), on) {
                        new = Some(if on { Pick::All } else { Pick::Relative(i) });
                    }
                }
            });
            new
        }
        Kind::Slide { items, rests } => {
            let at = match &pick {
                Pick::Values { list, .. } => list.first().and_then(|x| {
                    items
                        .iter()
                        .position(|i| crate::filters_pane::same_value(&i.value, x))
                }),
                _ => None,
            };
            let to = slide(ui, l, items, at.unwrap_or(*rests));
            to.and_then(|i| items.get(i)).map(|i| Pick::Values {
                list: vec![i.value.clone()],
                not: false,
            })
        }
        Kind::Text => {
            let mut text = match &pick {
                Pick::Text(t) => t.clone(),
                _ => String::new(),
            };
            let name = l.t("Text to find", "Texte à rechercher");
            let edit = crate::text_box::TextEdit::singleline(&mut text)
                .char_limit(1000)
                .font(theme::font(16.0))
                .hint_text(RichText::new(name).font(theme::font(16.0)).color(t.text_faint))
                .desired_width(ui.available_width())
                .min_size(vec2(THUMB, THUMB));
            let r = ui.add(edit);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
            r.changed().then(|| match text.is_empty() {
                true => Pick::All,
                false => Pick::Text(text),
            })
        }
        Kind::Said => {
            let mut new = None;
            if pick == Pick::All {
                ui.label(RichText::new(said(&pick)).font(theme::font(16.0)).color(t.text));
            } else {
                ui.horizontal_wrapped(|ui| {
                    if pill_marked(ui, &said(&pick), true, Some(Icon::Close)) {
                        new = Some(Pick::All);
                    }
                });
            }
            new
        }
    };
    if let Some(p) = new {
        s.picks.insert(c.of.clone(), p);
        ui.ctx().request_repaint();
    }
}

fn numbers(a: Option<f64>, b: Option<f64>) -> Pick {
    match (a, b) {
        (None, None) => Pick::All,
        _ => Pick::Numbers(a, b),
    }
}

fn days(a: Option<i64>, b: Option<i64>) -> Pick {
    match (a, b) {
        (None, None) => Pick::All,
        _ => Pick::Days(a, b),
    }
}

/// A pill in a line of them; true when it is touched.
fn pill(ui: &mut Ui, text: &str, on: bool) -> bool {
    pill_marked(ui, text, on, None)
}

fn pill_marked(ui: &mut Ui, text: &str, on: bool, mark: Option<Icon>) -> bool {
    let text = crate::app::clip(text, 40);
    let w = phone_filters::pill_width(ui, &text, mark.is_some()).min(ui.max_rect().width());
    let (at, r) = ui.allocate_exact_size(vec2(w, THUMB), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, &text));
    phone_filters::paint_pill(ui, at, &text, &Look { on, mark }, r.has_focus());
    r.clicked()
}

/// A value on its own line, with a switch at its end; true when it is touched.
fn switch_row(ui: &mut Ui, label: &str, on: bool) -> bool {
    let t = Tokens::get(ui.ctx());
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), THUMB), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, label));
    let p = ui.painter();
    if r.has_focus() {
        p.rect_stroke(rect, 8.0, Stroke::new(2.0, t.focus), StrokeKind::Outside);
    }
    let track = Rect::from_center_size(pos2(rect.max.x - 25.0, rect.center().y), vec2(50.0, 30.0));
    let round = CornerRadius::same(15);
    p.rect_filled(track, round, if on { t.accent } else { t.field_bg });
    let line = if on { t.ring } else { t.border };
    p.rect_stroke(track, round, Stroke::new(1.0, line), StrokeKind::Inside);
    let x = if on {
        track.max.x - 15.0
    } else {
        track.min.x + 15.0
    };
    p.circle_filled(
        pos2(x, track.center().y),
        10.0,
        if on { t.accent_text } else { t.text_dim },
    );
    let text = theme::font(16.0);
    let mut job = egui::text::LayoutJob::simple_singleline(label.to_string(), text, t.text);
    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.width() - 64.0).max(20.0));
    let g = ui.fonts_mut(|f| f.layout_job(job));
    ui.painter()
        .galley(pos2(rect.min.x, rect.center().y - g.size().y / 2.0), g, t.text);
    r.clicked()
}

/// The items of a slicer of several fields: a search when there are many, and under each item open those of the
/// next level, a row each: its arrow at the start, the rest of the row ticks it.
fn levels(ui: &mut Ui, l: Lang, s: &mut Sheet, c: &Choice, items: &Levels, pick: &Pick) -> Option<Pick> {
    let (paths, not) = c.level_paths(pick);
    let tops = items.items(Some(&[]), paths, not).len();
    let opened = s.opened.entry(c.of.clone()).or_insert_with(|| {
        // the items above a choice are open when the sheet is: what is ticked is seen
        let mut above: Vec<Value> = Vec::new();
        for p in paths.iter().filter_map(Value::as_array) {
            for k in 1..p.len() {
                let up = Value::from(p.get(..k).unwrap_or_default().to_vec());
                if !above.contains(&up) && above.len() < PILLS {
                    above.push(up);
                }
            }
        }
        // (a list of one item says nothing closed)
        if tops == 1 {
            let only = items.items(Some(&[]), paths, not);
            above.extend(only.into_iter().map(|(n, _)| Value::from(n.path)));
        }
        above
    });
    let mut text = String::new();
    let every = items.items(None, paths, not);
    if every.len() > SEARCHED {
        let find = s.search.entry(c.of.clone()).or_default();
        let hint = crate::tr!(l, "Search {name}", "Rechercher {name}", name = c.name);
        let edit = crate::text_box::TextEdit::singleline(find)
            .char_limit(200)
            .font(theme::font(16.0))
            .hint_text(
                RichText::new(hint.clone())
                    .font(theme::font(16.0))
                    .color(Tokens::get(ui.ctx()).text_faint),
            )
            .desired_width(ui.available_width())
            .min_size(vec2(THUMB, THUMB));
        ui.add(edit)
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &hint));
        text = bicraft_env::letters::searched(find.trim());
        ui.add_space(4.0);
    }
    let rows: Vec<(Node, String)> = if text.is_empty() {
        items.items(Some(opened), paths, not)
    } else {
        // those whose name holds the text, each under the items above it
        let mut keep = vec![false; every.len()];
        let mut above: Vec<usize> = Vec::new();
        for (i, (n, label)) in every.iter().enumerate() {
            above.truncate(n.path.len().saturating_sub(1));
            above.push(i);
            if bicraft_env::letters::searched(label).contains(&text) {
                for a in &above {
                    if let Some(k) = keep.get_mut(*a) {
                        *k = true;
                    }
                }
            }
        }
        let kept = every.into_iter().zip(keep).filter(|(_, k)| *k);
        kept.map(|(r, _)| r).collect()
    };
    let most = s.shown.get(&c.of).copied().unwrap_or(PILLS);
    let all = rows.len();
    let mut new = None;
    let mut turn: Option<Value> = None;
    for (n, label) in rows.into_iter().take(most) {
        // (a search shows its finds whatever is open: no arrow then)
        let open = n.open.filter(|_| text.is_empty());
        match level_row(ui, l, &label, (n.path.len(), open), n.state, items.single) {
            Some(Touch::Arrow) => turn = Some(Value::from(n.path)),
            Some(Touch::Item) => new = Some(c.level_touched(pick, &n)),
            None => {}
        }
    }
    if let Some(path) = turn {
        match opened.iter().position(|p| *p == path) {
            Some(i) => {
                opened.remove(i);
            }
            None => opened.push(path),
        }
    }
    let say = |ui: &mut Ui, text: &str| {
        let dim = Tokens::get(ui.ctx()).text_dim;
        ui.label(RichText::new(text).font(theme::font(14.0)).color(dim));
    };
    if all > most {
        let n = all - most;
        if pill(ui, &crate::tr!(l, "{n} more", "{n} de plus", n), false) {
            s.shown.insert(c.of.clone(), most.saturating_add(2 * PILLS));
        }
    } else if all == 0 {
        say(
            ui,
            l.t(
                "No value matches the search.",
                "Aucune valeur ne correspond à la recherche.",
            ),
        );
    }
    if items.more {
        say(
            ui,
            l.t(
                "Only the first values are listed.",
                "Seules les premières valeurs sont listées.",
            ),
        );
    }
    new
}

/// What was touched in a row of [`levels`].
enum Touch {
    Arrow,
    Item,
}

/// Item `label` at `level` (from 1; `Some(open)`: it has items under it) on its own line: its arrow at the start, a
/// box at the end (`state`: 1 ticked, 2 in part).
fn level_row(
    ui: &mut Ui,
    l: Lang,
    label: &str,
    (level, open): (usize, Option<bool>),
    state: u8,
    single: bool,
) -> Option<Touch> {
    let t = Tokens::get(ui.ctx());
    let mut touch = None;
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), THUMB), Sense::hover());
    let start = row.min.x + 20.0 * level.saturating_sub(1).min(4) as f32;
    let id = ui.next_auto_id();
    ui.skip_ahead_auto_ids(1);
    let split = start + THUMB;
    if let Some(open) = open {
        let at = Rect::from_min_max(pos2(start, row.min.y), pos2(split, row.max.y));
        let r = ui.interact(at, id.with("arrow"), Sense::click());
        let name = crate::slicer_items::arrow_words(l, open, label);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
        if r.has_focus() {
            ui.painter()
                .rect_stroke(at, 8.0, Stroke::new(2.0, t.focus), StrokeKind::Inside);
        }
        crate::slicer_dropdown::arrow(ui.painter(), at, open, false, Stroke::new(1.5, t.text_dim));
        if r.clicked() {
            touch = Some(Touch::Arrow);
        }
    }
    let at = Rect::from_min_max(pos2(split, row.min.y), row.max);
    let r = ui.interact(at, id.with("item"), Sense::click());
    let role = if single {
        egui::Role::RadioButton
    } else {
        egui::Role::CheckBox
    };
    r.widget_info(|| match state {
        // (ticked in part: neither on nor off)
        2 => egui::WidgetInfo::labeled(role, true, label),
        _ => egui::WidgetInfo::selected(role, true, state == 1, label),
    });
    if r.has_focus() {
        ui.painter()
            .rect_stroke(at, 8.0, Stroke::new(2.0, t.focus), StrokeKind::Inside);
    }
    let tick = Rect::from_center_size(pos2(row.max.x - 16.0, row.center().y), vec2(24.0, 24.0));
    let round = CornerRadius::same(if single { 12 } else { 6 });
    let on = state == 1;
    let p = ui.painter();
    p.rect_filled(tick, round, if on { t.accent } else { t.field_bg });
    let line = if on { t.ring } else { t.border };
    p.rect_stroke(tick, round, Stroke::new(1.0, line), StrokeKind::Inside);
    if on {
        icons::paint(p, tick.shrink(4.0), Icon::Check, t.accent_text, false);
    } else if state == 2 {
        let bar = Rect::from_center_size(tick.center(), vec2(12.0, 3.0));
        p.rect_filled(bar, 1.0, t.text);
    }
    let mut job = egui::text::LayoutJob::simple_singleline(label.to_string(), theme::font(16.0), t.text);
    job.wrap = egui::text::TextWrapping::truncate_at_width((at.width() - 40.0).max(20.0));
    let g = ui.fonts_mut(|f| f.layout_job(job));
    ui.painter()
        .galley(pos2(at.min.x + 2.0, row.center().y - g.size().y / 2.0), g, t.text);
    if r.clicked() {
        touch = Some(Touch::Item);
    }
    touch
}

/// A list of names: a search when it is long, the chosen ones first.
fn names(app: &mut App, ui: &mut Ui, s: &mut Sheet, c: &Choice, pick: &Pick) -> Option<Pick> {
    let l = app.lang;
    let Kind::List {
        items,
        more,
        single,
        always,
    } = &c.kind
    else {
        return None;
    };
    // (a page that follows a file runs no command: the values it has are all it shows)
    let more = &(*more && phone_filters::searches(app, c));
    let mut text = String::new();
    if items.len() > SEARCHED || *more {
        let find = s.search.entry(c.of.clone()).or_default();
        let hint = crate::tr!(l, "Search {name}", "Rechercher {name}", name = c.name);
        let edit = crate::text_box::TextEdit::singleline(find)
            .char_limit(200)
            .font(theme::font(16.0))
            .hint_text(
                RichText::new(hint.clone())
                    .font(theme::font(16.0))
                    .color(Tokens::get(ui.ctx()).text_faint),
            )
            .desired_width(ui.available_width())
            .min_size(vec2(THUMB, THUMB));
        ui.add(edit)
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &hint));
        text = bicraft_env::letters::searched(find.trim());
        ui.add_space(4.0);
    }
    // what is held here, and what the engine finds past it
    let mut hits: Vec<&Item> = items
        .iter()
        .filter(|i| text.is_empty() || bicraft_env::letters::searched(&i.label).contains(&text))
        .collect();
    if *more && !text.is_empty() {
        phone_filters::search(app, &mut s.found, c, &text);
    }
    let found = s.found.as_ref().and_then(|f| f.items(&c.of, &text));
    let waits = *more && !text.is_empty() && found.is_none();
    for i in found.unwrap_or(&[]) {
        if !hits
            .iter()
            .any(|h| crate::filters_pane::same_value(&h.value, &i.value))
        {
            hits.push(i);
        }
    }
    let on = |v: &Value| c.on(pick, v);
    // the chosen ones first, as they were when the sheet was opened, so that none moves under the finger
    let first = |v: &Value| c.on(&c.now, v);
    // (one chosen that is not among the values held is there all the same)
    let far: Vec<Item> = match pick {
        Pick::Values { list, not: false } => list
            .iter()
            .filter(|v| !hits.iter().any(|h| crate::filters_pane::same_value(&h.value, v)))
            .take(PILLS)
            .map(|v| Item {
                label: c.label(v, l),
                value: v.clone(),
            })
            .collect(),
        _ => Vec::new(),
    };
    let not = matches!(pick, Pick::Values { not: true, .. });
    if !not {
        hits.sort_by_key(|i| !first(&i.value));
    }
    let most = s.shown.get(&c.of).copied().unwrap_or(PILLS);
    let all = hits.len();
    let mut new = None;
    let mut further = false;
    ui.horizontal_wrapped(|ui| {
        for i in far.iter().chain(hits.into_iter().take(most)) {
            let is = on(&i.value);
            let mark = (is && !(*single && *always)).then_some(Icon::Close);
            if pill_marked(ui, &i.label, is, mark) {
                new = Some(c.touched(pick, &i.value, false));
            }
        }
        if all > most {
            let n = all - most;
            further = pill(ui, &crate::tr!(l, "{n} more", "{n} de plus", n), false);
        }
    });
    let t = Tokens::get(ui.ctx());
    let say = |ui: &mut Ui, text: &str| {
        ui.label(RichText::new(text).font(theme::font(14.0)).color(t.text_dim));
    };
    if waits {
        say(
            ui,
            l.t("Searching every value…", "Recherche parmi toutes les valeurs…"),
        );
    } else if all == 0 && far.is_empty() {
        say(
            ui,
            l.t(
                "No value matches the search.",
                "Aucune valeur ne correspond à la recherche.",
            ),
        );
    } else if *more && text.is_empty() {
        say(
            ui,
            l.t(
                "Only the first values are listed: search for the others.",
                "Seules les premières valeurs sont listées : cherchez les autres.",
            ),
        );
    }
    if further {
        s.shown.insert(c.of.clone(), most.saturating_add(2 * PILLS));
    }
    new
}

/// A period: how long it is, then which one.
fn period(
    ui: &mut Ui,
    l: Lang,
    s: &mut Sheet,
    c: &Choice,
    (ends, sets): ((i64, i64), (bool, bool)),
    pick: &Pick,
) -> Option<Pick> {
    let now = match pick {
        Pick::Days(a, b) => (*a, *b),
        _ => (None, None),
    };
    // (an end the slicer does not set is the column's own)
    let same = |p: (i64, i64)| {
        (!sets.0 || now.0 == Some(p.0)) && (!sets.1 || now.1 == Some(p.1)) && now != (None, None)
    };
    let grain = s.grains.get(&c.of).copied().unwrap_or_else(|| match now {
        (None, None) if ends.1.saturating_sub(ends.0) > 400 => Grain::Year,
        (None, None) => Grain::Month,
        (Some(a), Some(b)) => Grain::of(a, b).unwrap_or(Grain::Free),
        _ => Grain::Free,
    });
    if let Some(g) = segments(ui, l, grain) {
        s.grains.insert(c.of.clone(), g);
    }
    ui.add_space(4.0);
    if grain == Grain::Free {
        return free(ui, l, s, c, (ends, sets), now);
    }
    let mut new = None;
    let most = s.shown.get(&c.of).copied().unwrap_or(PILLS / 2);
    let all = grain.periods(ends, MOST_PERIODS);
    ui.horizontal_wrapped(|ui| {
        for p in all.iter().take(most) {
            let on = same(*p);
            if pill(ui, &phone_choices::period_words(grain, p.0, l), on) {
                new = Some(match on {
                    true => Pick::All,
                    false => days(sets.0.then_some(p.0), sets.1.then_some(p.1)),
                });
            }
        }
        if all.len() > most {
            let n = all.len() - most;
            if pill(ui, &crate::tr!(l, "{n} more", "{n} de plus", n), false) {
                s.shown.insert(c.of.clone(), most.saturating_add(PILLS));
            }
        }
    });
    if new.is_some() {
        s.days.remove(&c.of);
    }
    new
}

/// The first and the last day, slid or typed.
fn free(
    ui: &mut Ui,
    l: Lang,
    s: &mut Sheet,
    c: &Choice,
    (ends, sets): ((i64, i64), (bool, bool)),
    now: (Option<i64>, Option<i64>),
) -> Option<Pick> {
    let of = |x: Option<f64>| x.map(|x| x as i64);
    let words = |x: f64| {
        c.short(&Pick::Days(Some(x as i64), Some(x as i64)), l)
            .unwrap_or_default()
    };
    let slid = slider(
        ui,
        l,
        ((ends.0 as f64, ends.1 as f64), sets),
        (now.0.map(|x| x as f64), now.1.map(|x| x as f64)),
        true,
        &words,
    );
    if let Some((a, b)) = slid {
        s.days.remove(&c.of);
        return Some(days(of(a), of(b)));
    }
    let text = |d: Option<i64>| d.map(phone_choices::iso).unwrap_or_default();
    let typed = s
        .days
        .entry(c.of.clone())
        .or_insert_with(|| [text(now.0), text(now.1)]);
    let mut changed = false;
    ui.horizontal(|ui| {
        let w = (ui.available_width() - 8.0) / 2.0;
        let names = [
            l.t("From", "De##start of a range"),
            l.t("To", "À##end of a range"),
        ];
        for ((name, t), on) in names.into_iter().zip(typed.iter_mut()).zip([sets.0, sets.1]) {
            if !on {
                continue;
            }
            let edit = crate::text_box::TextEdit::singleline(t)
                .char_limit(10)
                .font(theme::font(16.0))
                .hint_text("YYYY-MM-DD")
                .desired_width(w)
                .min_size(vec2(THUMB, THUMB));
            let r = ui.add_sized(vec2(w, THUMB), edit);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
            changed |= r.changed();
        }
    });
    let [a, b] = [typed.first()?, typed.get(1)?].map(|t| (t.trim().is_empty(), phone_choices::day(t)));
    // (a day half typed is no day yet)
    let whole = (a.0 || a.1.is_some()) && (b.0 || b.1.is_some());
    let ordered = !matches!((a.1, b.1), (Some(a), Some(b)) if a > b);
    (changed && whole && ordered).then(|| days(a.1, b.1))
}

/// Month, Quarter, Year or Free in one strip; the one touched.
fn segments(ui: &mut Ui, l: Lang, now: Grain) -> Option<Grain> {
    let t = Tokens::get(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), THUMB + 4.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(10), t.selected);
    let w = rect.width() / Grain::ALL.len() as f32;
    let mut new = None;
    for (i, g) in Grain::ALL.into_iter().enumerate() {
        let at = Rect::from_min_size(
            pos2(rect.min.x + i as f32 * w, rect.min.y),
            vec2(w, rect.height()),
        );
        let on = g == now;
        let label = g.words(l);
        let r = ui.interact(at, ui.scope_id().with(("grain", i)), Sense::click());
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, label));
        let cell = at.shrink(3.0);
        let round = CornerRadius::same(8);
        if on {
            ui.painter().rect_filled(cell, round, t.card);
            ui.painter()
                .rect_stroke(cell, round, Stroke::new(1.0, t.border), StrokeKind::Inside);
        }
        if r.has_focus() {
            ui.painter()
                .rect_stroke(cell, round, Stroke::new(2.0, t.focus), StrokeKind::Inside);
        }
        let font = if on { theme::bold(14.0) } else { theme::font(14.0) };
        ui.painter().with_clip_rect(cell.intersect(ui.clip_rect())).text(
            at.center(),
            Align2::CENTER_CENTER,
            label,
            font,
            t.text,
        );
        if r.clicked() && !on {
            new = Some(g);
        }
    }
    new
}

/// The step a slider goes by over `span`: at least two hundred of them, or whole ones.
fn step(span: f64, whole: bool) -> f64 {
    let s = 10f64.powf((span / 200.0).log10().floor());
    if !s.is_finite() || s <= 0.0 {
        1.0
    } else if whole {
        s.max(1.0)
    } else {
        s
    }
}

/// `x` on the steps of a slider from `ends.0` to `ends.1`; an end is itself.
fn snapped(x: f64, ends: (f64, f64), by: f64) -> f64 {
    let n = (x / by).round() * by;
    // (0.30000000000000004 is written 0.3)
    let digits = (-by.log10().floor()).clamp(0.0, 12.0) as usize;
    let n = format!("{n:.digits$}").parse().unwrap_or(n);
    if (x - ends.0).abs() < by / 2.0 {
        ends.0
    } else if (x - ends.1).abs() < by / 2.0 {
        ends.1
    } else {
        n.clamp(ends.0, ends.1)
    }
}

type Slid = (Option<f64>, Option<f64>);

/// One of `items` (numbers, in order), now the one at `at`: a line with a handle, and a step to the one before
/// or after; the place touched.
fn slide(ui: &mut Ui, l: Lang, items: &[Item], at: usize) -> Option<usize> {
    let num = |i: &Item| i.value.as_f64().filter(|x| x.is_finite());
    let near = |x: f64| {
        let far = |i: &Item| num(i).map_or(f64::INFINITY, |v| (v - x).abs());
        let all = items.iter().enumerate();
        all.min_by(|a, b| far(a.1).total_cmp(&far(b.1))).map(|(i, _)| i)
    };
    let (first, last, now) = (num(items.first()?)?, num(items.last()?)?, num(items.get(at)?)?);
    let words = |x: f64| {
        near(x)
            .and_then(|i| items.get(i))
            .map(|i| i.label.clone())
            .unwrap_or_default()
    };
    let slid = slider(
        ui,
        l,
        ((first, last), (false, true)),
        (None, Some(now)),
        false,
        &words,
    );
    let keys = !ui.input(|i| i.pointer.any_down() || i.pointer.any_released());
    let mut to = slid.and_then(|(_, b)| {
        let x = b.unwrap_or(last);
        // (a step of the keyboard shorter than the next value's goes to it all the same)
        near(x).map(|i| match i == at && keys {
            true if x > now => at.saturating_add(1).min(items.len() - 1),
            true if x < now => at.saturating_sub(1),
            _ => i,
        })
    });
    ui.horizontal(|ui| {
        if pill(ui, l.t("Previous value", "Valeur précédente"), false) {
            to = Some(at.saturating_sub(1));
        }
        if pill(ui, l.t("Next value", "Valeur suivante"), false) {
            to = Some(at.saturating_add(1).min(items.len() - 1));
        }
    });
    to.filter(|i| *i != at)
}

/// A line with a handle for each end of what is kept (`sets`: which ones there are); what is kept once one
/// was moved. A handle at its end keeps everything on that side.
fn slider(
    ui: &mut Ui,
    l: Lang,
    (ends, sets): ((f64, f64), (bool, bool)),
    now: Slid,
    whole: bool,
    words: &dyn Fn(f64) -> String,
) -> Option<Slid> {
    let t = Tokens::get(ui.ctx());
    let span = ends.1 - ends.0;
    if !span.is_finite() || span <= 0.0 {
        ui.label(RichText::new(words(ends.0)).font(theme::font(16.0)).color(t.text));
        return None;
    }
    let by = step(span, whole);
    let (a, b) = (
        now.0.unwrap_or(ends.0).clamp(ends.0, ends.1),
        now.1.unwrap_or(ends.1).clamp(ends.0, ends.1),
    );
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    let p = ui.painter();
    p.text(
        line.left_center(),
        Align2::LEFT_CENTER,
        words(a),
        theme::font(16.0),
        t.text,
    );
    p.text(
        line.right_center(),
        Align2::RIGHT_CENTER,
        words(b),
        theme::font(16.0),
        t.text,
    );
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), THUMB), Sense::hover());
    let (left, right) = (rect.min.x + 14.0, rect.max.x - 14.0);
    let x_of = |v: f64| left + ((v - ends.0) / span) as f32 * (right - left);
    let v_of = |x: f32| {
        let part = f64::from((x - left) / (right - left).max(1.0)).clamp(0.0, 1.0);
        snapped(ends.0 + part * span, ends, by)
    };
    let mid = rect.center().y;
    let track = |x0: f32, x1: f32| Rect::from_min_max(pos2(x0, mid - 3.0), pos2(x1, mid + 3.0));
    ui.painter().rect_filled(track(left, right), 3.0, t.border);
    ui.painter().rect_filled(track(x_of(a), x_of(b)), 3.0, t.accent);
    let mut new: Option<(f64, f64)> = None;
    // the handle that can still go somewhere is over the other
    let mut order = [(false, a), (true, b)];
    if a > ends.0 + span / 2.0 {
        order.reverse();
    }
    for (last, v) in order {
        if !(if last { sets.1 } else { sets.0 }) {
            continue;
        }
        let at = Rect::from_center_size(pos2(x_of(v), mid), vec2(THUMB, THUMB));
        let r = ui.interact(at, ui.scope_id().with(("end", last)), Sense::click_and_drag());
        let name = if last {
            l.t("To", "À##end of a range")
        } else {
            l.t("From", "De##start of a range")
        };
        r.widget_info(|| {
            let mut info = egui::WidgetInfo::slider(true, v, name);
            info.current_text_value = Some(words(v));
            info
        });
        let mut to = None;
        if r.dragged()
            && let Some(p) = r.interact_pointer_pos()
        {
            to = Some(v_of(p.x));
        }
        if r.has_focus() {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    r.id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        ..Default::default()
                    },
                );
            });
            let turn = ui.input_mut(|i| {
                let mut key = |k| i.consume_key(egui::Modifiers::NONE, k);
                f64::from(u8::from(key(egui::Key::ArrowRight)))
                    - f64::from(u8::from(key(egui::Key::ArrowLeft)))
            });
            if turn != 0.0 {
                to = Some(snapped(v + turn * by.max(span / 100.0), ends, by));
            }
        }
        if let Some(x) = to {
            new = Some(if last { (a, x.max(a)) } else { (x.min(b), b) });
        }
        let p = ui.painter();
        p.circle(
            at.center(),
            13.0,
            t.card,
            Stroke::new(2.0, if r.has_focus() { t.focus } else { t.ring }),
        );
        p.circle_filled(at.center(), 5.0, t.accent);
    }
    // a touch on the line brings the nearest handle there (each handle is a control, the line is not)
    if new.is_none()
        && ui.rect_contains_pointer(rect)
        && let Some(p) = ui.input(|i| i.pointer.interact_pos().filter(|_| i.pointer.primary_clicked()))
    {
        let x = v_of(p.x);
        let first = sets.0 && (!sets.1 || (x - a).abs() <= (x - b).abs());
        new = Some(if first { (x.min(b), b) } else { (a, x.max(a)) });
    }
    let (a, b) = new.filter(|n| *n != (a, b))?;
    Some((
        (sets.0 && a > ends.0).then_some(a),
        (sets.1 && b < ends.1).then_some(b),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slider_goes_by_round_steps_and_reaches_its_ends() {
        let ends = (0.374, 12.914);
        let by = step(ends.1 - ends.0, false);
        assert_eq!(snapped(0.376, ends, by), 0.374);
        assert_eq!(snapped(12.912, ends, by), 12.914);
        assert_eq!(
            snapped(5.0349, ends, by).to_string().len(),
            4,
            "two decimals: {by}"
        );
        assert_eq!(step(10.0, true), 1.0);
        assert_eq!(snapped(1234.0, (0.0, 90_000.0), step(90_000.0, true)), 1200.0);
        for odd in [f64::NAN, 0.0, f64::INFINITY] {
            assert!(step(odd, false) > 0.0);
        }
    }
}
