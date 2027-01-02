//! The home of a phone (docs/dev/browser-app.md, "The reports of a server"): the reports a server lets this reader
//! open, each with its name, when its data was read and a picture of its page, the pinned ones first, then the
//! last ones opened. A touch opens one in the page's own view; Reports, or the phone's back, comes back here.
//!
//! Role: navigate report (ui)
//!
//! - **The server says which** ([`Server`]; `crates/mcp/src/http/reports.rs`): the window lists what it is
//!   given and asks for nothing by a name of its own. Without that service, in a frame, for an editor and in any
//!   window that is no phone's, there is no home.
//! - **Reports** is at the foot of a phone held upright, in the bar of one on its side, when the server has more
//!   than one report for this reader, or when the list could not be read, which the home says ([`offered`]).
//! - **Back** ([`back`]) goes from the home to the report under it, and from a report opened here to the home,
//!   once: from there it leaves the page, as from an app's first screen.
//! - **Kept**: how far the home was scrolled, and of each report the place it was read at ([`Place`]). What the
//!   reader filtered in it is the server's to keep. The pins and the last ones opened are the window's
//!   preferences ([`crate::prefs`]).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use bicraft_locale::{Locale, calendar, datefmt};
use egui::{Color32, Context, CornerRadius, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use serde_json::{Value, json};

use crate::App;
use crate::icons::{self, Icon};
use crate::keyboard::Section;
use crate::phone::{BAR_H, THUMB};
use crate::prefs::Recent;
use crate::theme::{self, Tokens};
use crate::widgets;

/// A list longer than this has a search.
const SEARCHED: usize = 7;
/// Most reports listed.
const MAX_REPORTS: usize = 1_000;
/// Height of a card, the room around it, and its picture.
const CARD_H: f32 = 96.0;
const GAP: f32 = 10.0;
const SIDE: f32 = 14.0;
const PICTURE: Vec2 = vec2(124.0, 72.0);
/// Room of a heading over the first cards.
const TITLE_H: f32 = 36.0;
/// Room of the mark before a line of a card.
const MARK: f32 = 19.0;
/// The widest the list is, and the width from which it has two columns.
const WIDEST: f32 = 1040.0;
const TWO: f32 = 600.0;
/// Pictures asked for at the same time.
const AT_ONCE: usize = 3;
/// The largest side of a picture taken.
const MAX_SIDE: u32 = 2_048;
/// While the server looks at its reports the list is asked again after this long (seconds): the home open, and
/// closed.
const AGAIN: (f64, f64) = (0.25, 1.5);
/// What an outline's control sends the home ([`operate`]).
pub(crate) const ACTION: &str = "phone_home";

/// An answer to come.
pub type Slot<T> = Rc<RefCell<Option<T>>>;

/// Asks for the list; `true`: the names are enough.
pub type AskList = Box<dyn Fn(bool, Slot<Result<List, String>>)>;
/// Asks for the picture of that name (a PNG).
pub type AskPicture = Box<dyn Fn(&str, Slot<Option<Vec<u8>>>)>;

/// The address of the report of a name, `None` where there is none to give.
pub type Link = Box<dyn Fn(&str) -> Option<String>>;

/// What the page's server says of its reports ([`crate::shell::Shell::reports`]).
pub struct Server {
    pub list: AskList,
    pub picture: AskPicture,
    /// The report shown now, for the page's address: opened again, it shows the same one.
    pub address: Box<dyn Fn(&str)>,
    /// The whole address that opens that report on this server, without any token: whoever is given it
    /// signs in.
    pub link: Link,
}

/// The address of the report shown, to give to somebody ([`Server::link`]).
pub(crate) fn link(app: &App) -> Option<String> {
    let server = app.shell.reports.as_ref()?;
    (server.link)(app.phone.home.seen.as_deref()?)
}

/// One report of the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// What it is asked for by: its path in the workspace.
    pub id: String,
    pub name: String,
    pub folder: String,
    /// When its data was read (RFC 3339, UTC).
    pub refreshed: Option<String>,
    pub picture: Option<String>,
    /// The server has looked at it: what is not said will not be.
    pub known: bool,
}

/// The reports this reader may open.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct List {
    pub reports: Vec<Report>,
    /// The server is still looking at some.
    pub more: bool,
    /// There are more than it lists.
    pub truncated: bool,
}

impl List {
    /// The answer of `GET …/api/reports`.
    pub fn read(body: &[u8]) -> Result<List, String> {
        let v: Value = serde_json::from_slice(body).map_err(|e| e.to_string())?;
        let all = v
            .get("reports")
            .and_then(Value::as_array)
            .ok_or("no list of reports in the server's answer")?;
        let flag = |v: &Value, k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
        let report = |r: &Value| {
            let text = |k: &str| r.get(k).and_then(Value::as_str).map(str::to_string);
            let id = text("id").filter(|p| crate::remote::safe_relative(p))?;
            Some(Report {
                name: text("name")
                    .filter(|n| !n.trim().is_empty())
                    .unwrap_or(id.clone()),
                id,
                folder: text("folder").unwrap_or_default(),
                refreshed: text("refreshed"),
                picture: text("picture").filter(|p| p.bytes().all(|b| b.is_ascii_hexdigit())),
                known: flag(r, "known"),
            })
        };
        Ok(List {
            reports: all.iter().filter_map(report).take(MAX_REPORTS).collect(),
            more: flag(&v, "more"),
            truncated: flag(&v, "truncated"),
        })
    }
}

/// Where a report was read when another one was opened.
#[derive(Clone, Copy)]
pub(crate) struct Place {
    pub page: usize,
    pub read: [Vec2; 2],
    pub zoom: Option<f32>,
}

/// A picture asked for.
enum Picture {
    Asked(Slot<Option<Vec<u8>>>),
    There(egui::TextureHandle),
    None,
}

/// What the window keeps of the home.
#[derive(Default)]
pub struct Home {
    /// The window is one that has a home ([`serves`]), as of the last frame.
    here: bool,
    shown: bool,
    /// Back leaves the page from here.
    first: bool,
    /// The report shown was opened from here: Back comes here.
    went: bool,
    list: Option<List>,
    /// Why it could not be read the last time: what was read before stays.
    failed: Option<String>,
    asked: Option<Slot<Result<List, String>>>,
    /// When it is asked again.
    next: Option<f64>,
    pictures: HashMap<String, Picture>,
    search: String,
    /// How far the list is scrolled in which room, and the card at its top since it was scrolled there: it
    /// stays there when the phone is turned.
    at: f32,
    room: Vec2,
    top: Option<String>,
    /// The first card in sight, and the one to bring to the top.
    sight: Option<String>,
    bring: Option<String>,
    brought: bool,
    /// The report being opened, and why the last one did not.
    opening: Option<String>,
    refused: Option<String>,
    /// The report shown last, and where the others were read.
    seen: Option<String>,
    places: BTreeMap<String, Place>,
    /// The card that takes the keyboard's focus when it is drawn.
    focus: Option<String>,
}

/// Whether this window is one that has a home: a phone's, of a server's reader.
fn serves(app: &App, ctx: &Context) -> bool {
    app.shell.reports.is_some()
        && app.chrome == crate::reading::Chrome::Viewer
        && app.access.as_deref() == Some("reader")
        && app.tab == crate::app::Tab::Report
        && app.backstage.is_none()
        && !app.ended
        && !app.playing()
        && crate::phone::reads(app, ctx)
}

/// Whether the home is what the window shows.
pub fn shown(app: &App, ctx: &Context) -> bool {
    app.phone.home.shown && serves(app, ctx)
}

/// Whether the way to the home is offered.
pub fn offered(app: &App, ctx: &Context) -> bool {
    serves(app, ctx) && (app.phone.home.failed.is_some() || several(app))
}

fn several(app: &App) -> bool {
    app.phone.home.list.as_ref().is_some_and(|l| l.reports.len() > 1)
}

/// Whether a report is under the home.
fn over(app: &App) -> bool {
    app.report_loaded()
}

/// Shows the home.
pub fn open(app: &mut App, ctx: &Context) {
    // (from the keyboard, the focus goes with the reader)
    let keys = ctx.memory(|m| m.focused().is_some());
    let focus = keys.then(|| app.source_path());
    enter(app, focus);
}

fn enter(app: &mut App, focus: Option<String>) {
    crate::phone_sheet::close(app);
    app.popup = None;
    let h = &mut app.phone.home;
    (h.shown, h.first, h.refused) = (true, false, None);
    // what changed since is asked for, and what is known shows meanwhile
    h.next = Some(0.0);
    h.focus = focus;
}

fn close(app: &mut App) {
    if over(app) {
        app.phone.home.shown = false;
        app.phone.home.search.clear();
    }
}

/// Whether the browser's back is the home's to take.
pub(crate) fn holds(app: &App, ctx: &Context) -> bool {
    let h = &app.phone.home;
    serves(app, ctx) && over(app) && if h.shown { !h.first } else { h.went }
}

/// The browser's back, or Escape.
pub(crate) fn back(app: &mut App, ctx: &Context) {
    if app.phone.home.shown {
        close(app);
    } else {
        open(app, ctx);
        let h = &mut app.phone.home;
        (h.first, h.went) = (true, false);
    }
}

/// Opens report `id`.
fn choose(app: &mut App, id: &str) {
    if app.phone.home.opening.is_some() {
        return;
    }
    app.phone.home.refused = None;
    if over(app) && app.source_path() == id {
        app.phone.home.went = true;
        close(app);
        return;
    }
    app.phone.home.opening = Some(id.to_string());
    app.interact(json!({"action": "open_report", "report": id}));
}

/// The answer to an action: true when it refused the report being opened, which the home says.
pub(crate) fn answered(app: &mut App, r: &Result<Value, String>) -> bool {
    let h = &mut app.phone.home;
    match r {
        Err(why) if h.opening.is_some() => {
            h.opening = None;
            h.refused = Some(why.clone());
            // (what is listed is no longer what is there)
            h.next = Some(0.0);
            true
        }
        _ => false,
    }
}

/// Each frame, before the window is drawn: the list asked and read, the report that has come.
pub fn follow(app: &mut App, ctx: &Context) {
    app.phone.home.here = serves(app, ctx);
    if !app.phone.home.here {
        return;
    }
    let path = app.source_path();
    let report = over(app);
    if report && app.phone.home.seen.as_deref() != Some(path.as_str()) {
        arrived(app, &path);
    }
    let absent = |part: &str| {
        let snap = app.loaded.as_ref().map(|l| &l.snap);
        snap.is_some_and(|s| s.get(part).is_none_or(Value::is_null))
    };
    if absent("report") && absent("model") && !app.phone.home.shown {
        // nobody has opened a report on this server: the reader chooses one
        let h = &mut app.phone.home;
        (h.shown, h.first) = (true, true);
        h.next = Some(0.0);
    }
    let now = ctx.input(|i| i.time);
    let h = &mut app.phone.home;
    let answer = h.asked.as_ref().and_then(|s| s.borrow_mut().take());
    if let Some(r) = answer {
        h.asked = None;
        h.next = match &r {
            Ok(l) if l.more => Some(now + if h.shown { AGAIN.0 } else { AGAIN.1 }),
            _ => None,
        };
        h.failed = None;
        match r {
            Ok(l) => {
                let named = |p: &String| l.reports.iter().any(|r| r.picture.as_ref() == Some(p));
                h.pictures.retain(|p, _| named(p));
                h.list = Some(l);
            }
            Err(why) => h.failed = Some(why),
        }
    }
    let first = h.list.is_none() && h.failed.is_none() && h.next.is_none();
    if h.asked.is_none()
        && (first || h.next.is_some_and(|t| now >= t))
        && let Some(server) = &app.shell.reports
    {
        let slot = Slot::default();
        (server.list)(!h.shown, Rc::clone(&slot));
        h.asked = Some(slot);
        h.next = None;
    }
    if h.asked.is_some() || h.next.is_some() || h.opening.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

/// Report `path` is the one shown now.
fn arrived(app: &mut App, path: &str) {
    let of = app.phone.of.map(|o| o.0);
    let was = app.phone.home.seen.replace(path.to_string());
    if let (Some(was), Some(page)) = (&was, of) {
        let place = Place {
            page,
            read: app.phone.read,
            zoom: app.phone.zoom,
        };
        app.phone.home.places.insert(was.clone(), place);
    }
    app.phone.settle(app.phone.home.places.get(path).copied());
    if was.is_some() {
        app.popup = None;
        app.cmd.visual = None;
    }
    let chosen = was.is_some() || app.phone.home.opening.as_deref() == Some(path);
    if chosen && let Some(server) = &app.shell.reports {
        (server.address)(path);
    }
    let h = &mut app.phone.home;
    if h.opening.take_if(|id| id == path).is_some() {
        (h.shown, h.went) = (false, true);
        h.search.clear();
    }
    if let Some(ws) = app.shell.workspace.clone() {
        let now = app.now();
        app.prefs.add_ws_recent(&ws, path, now);
        app.save_prefs();
    }
}

// ----- the order -----

/// The reports under their headings.
struct Groups {
    pinned: Vec<Report>,
    last: Vec<Report>,
    others: Vec<Report>,
}

fn recent(app: &App, id: &str) -> Option<Recent> {
    let ws = app.shell.workspace.as_deref()?;
    let mut all = app.prefs.recent.iter();
    all.find(|r| r.ws.as_deref() == Some(ws) && r.path == id).cloned()
}

fn groups(app: &App, list: &List) -> Groups {
    let text = bicraft_env::letters::searched(app.phone.home.search.trim());
    let found = |r: &&Report| {
        text.is_empty()
            || bicraft_env::letters::searched(&r.name).contains(&text)
            || bicraft_env::letters::searched(&r.folder).contains(&text)
    };
    let mut out = Groups {
        pinned: Vec::new(),
        last: Vec::new(),
        others: Vec::new(),
    };
    let mut opened = Vec::new();
    for r in list.reports.iter().filter(found) {
        match recent(app, &r.id) {
            Some(x) if x.pinned => out.pinned.push(r.clone()),
            Some(x) if x.opened > 0 => opened.push((x.opened, r.clone())),
            _ => out.others.push(r.clone()),
        }
    }
    opened.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    out.last = opened.into_iter().map(|(_, r)| r).collect();
    out
}

fn pinned(app: &App, id: &str) -> bool {
    recent(app, id).is_some_and(|r| r.pinned)
}

fn pin(app: &mut App, id: &str) {
    let Some(ws) = app.shell.workspace.clone() else {
        return;
    };
    if recent(app, id).is_none() {
        // (never opened from here)
        app.prefs.add_ws_recent(&ws, id, 0);
    }
    if let Some(r) = recent(app, id) {
        app.prefs.toggle_pin(&r);
        app.save_prefs();
    }
}

// ----- its words -----

/// When the data of a report was read, in the reader's words and time: as the card has room for, after its
/// mark, and whole.
fn read_words(app: &App, iso: &str) -> Option<(String, String)> {
    let l = app.lang;
    let part = |r: std::ops::Range<usize>| iso.get(r)?.parse::<i64>().ok();
    let day = calendar::serial_of_valid(part(0..4)?, part(5..7)?, part(8..10)?)?;
    let utc = part(11..13)?.checked_mul(60)?.checked_add(part(14..16)?)?;
    let ms = day
        .checked_add(calendar::SERIAL_EPOCH)?
        .checked_mul(1_440)?
        .checked_add(utc)?
        .checked_mul(60_000)?;
    let offset = app.shell.local_offset.as_ref().and_then(|f| f(ms)).unwrap_or(0);
    let local = day
        .checked_mul(1_440)?
        .checked_add(utc)?
        .checked_add(i64::from(offset))?;
    let (day, minute) = (local.div_euclid(1_440), local.rem_euclid(1_440));
    let loc = Locale::get(&app.ui_tag);
    let at = datefmt::DateParts::from_serial(day as f64 + (minute as f64 + 0.01) / 1_440.0)?;
    let time = datefmt::format(&at, "t", loc);
    Some(match app.today_serial().map(|t| t.saturating_sub(day)) {
        Some(0) => (
            crate::tr!(l, "Today at {time}", "Aujourd'hui à {time}", time),
            crate::tr!(
                l,
                "Data read today at {time}",
                "Données lues aujourd'hui à {time}",
                time
            ),
        ),
        Some(1) => (
            crate::tr!(l, "Yesterday at {time}", "Hier à {time}", time),
            crate::tr!(
                l,
                "Data read yesterday at {time}",
                "Données lues hier à {time}",
                time
            ),
        ),
        _ => {
            let date = datefmt::format(&at, "d", loc);
            let whole = crate::tr!(l, "Data read on {date}", "Données lues le {date}", date);
            (date, whole)
        }
    })
}

/// What a line of a card says, as it is drawn after its mark and as it is read.
struct Line {
    mark: Icon,
    drawn: String,
    whole: String,
}

/// What a card says under its name: when the data was read, then whether it is the one open, or its folder.
fn lines(app: &App, r: &Report) -> Vec<Line> {
    let l = app.lang;
    let line = |mark, text: String| Line {
        mark,
        whole: text.clone(),
        drawn: text,
    };
    let read = r.refreshed.as_deref().and_then(|d| read_words(app, d));
    let read = read.map(|(drawn, whole)| Line {
        mark: Icon::Reload,
        drawn,
        whole,
    });
    let state = if app.phone.home.opening.as_deref() == Some(r.id.as_str()) {
        Some(line(
            Icon::ChevronRight,
            l.t("Opening…", "Ouverture…").to_string(),
        ))
    } else if over(app) && app.phone.home.seen.as_deref() == Some(r.id.as_str()) {
        Some(line(Icon::Check, l.t("Open now", "Ouvert").to_string()))
    } else {
        (!r.folder.is_empty()).then(|| line(Icon::Folder, r.folder.replace('/', " › ")))
    };
    read.into_iter().chain(state).collect()
}

fn pin_words(app: &App, r: &Report) -> String {
    let l = app.lang;
    if pinned(app, &r.id) {
        crate::tr!(l, "Unpin {name}", "Désépingler {name}", name = r.name)
    } else {
        crate::tr!(l, "Pin {name}", "Épingler {name}", name = r.name)
    }
}

/// What the home says in place of a list, or over it: the sentence, and why.
fn said(app: &App) -> Option<(&'static str, String)> {
    let l = app.lang;
    let h = &app.phone.home;
    if let Some(why) = &h.refused {
        let text = l.t(
            "This report cannot be opened",
            "Ce rapport ne peut pas être ouvert",
        );
        return Some((text, crate::app::clip(why, 200)));
    }
    if let Some(why) = &h.failed {
        let text = l.t(
            "The list of reports cannot be read",
            "La liste des rapports ne peut pas être lue",
        );
        return Some((text, crate::app::clip(why, 200)));
    }
    match h.list.as_ref()? {
        list if list.reports.is_empty() && !list.more => {
            let text = l.t(
                "No report for you here yet",
                "Aucun rapport pour vous ici pour l'instant",
            );
            let what = l.t(
                "Ask the owner of the server for access.",
                "Demandez l'accès au propriétaire du serveur.",
            );
            Some((text, what.to_string()))
        }
        _ => None,
    }
}

// ----- on the screen -----

/// The home, in place of the reader's window.
pub fn show(app: &mut App, ui: &mut Ui) {
    let free = app.popup.is_none() && !app.keyboard.in_dialog() && !egui::Popup::is_any_open(ui.ctx());
    if free && over(app) && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        close(app);
        ui.ctx().request_repaint();
    }
    bar(app, ui);
    let t = Tokens::of(app.prefs.theme);
    let r = egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(t.canvas))
        .show(ui, |ui| list(app, ui));
    crate::keyboard::section(app, ui, Section::Main, r.response.rect);
}

fn bar(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let r = egui::Panel::top("bicraft-phone-home-bar")
        .exact_size(BAR_H)
        .frame(
            egui::Frame::NONE
                .fill(t.chrome)
                .inner_margin(egui::Margin::symmetric(4, 0)),
        )
        .show(ui, |ui| {
            crate::phone::thumbs(ui);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if over(app) {
                    let label = l.t("Back to report", "Retour au rapport");
                    if widgets::icon_toggle(ui, Icon::Back, label, true, false).clicked() {
                        close(app);
                    }
                } else {
                    ui.add_space(SIDE - 4.0);
                }
                let (at, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
                icons::paint(ui.painter(), at, Icon::Logo, t.text, false);
                ui.add_space(4.0);
                let title = RichText::new(l.t("Reports", "Rapports"))
                    .font(theme::bold(18.0))
                    .color(t.text);
                ui.label(title);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    crate::phone::more(app, ui);
                });
            });
        });
    crate::keyboard::section(app, ui, Section::Ribbon, r.response.rect);
}

fn list(app: &mut App, ui: &mut Ui) {
    crate::phone::thumbs(ui);
    ui.spacing_mut().scroll.fade.strength = 0.0;
    let room = ui.available_size();
    let h = &mut app.phone.home;
    let turned = std::mem::replace(&mut h.room, room) != room;
    if turned {
        h.bring = h.top.clone();
    }
    h.sight = None;
    let area = egui::ScrollArea::vertical()
        .id_salt("bicraft-phone-home")
        .auto_shrink([false, false])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
    let out = area.show(ui, |ui| {
        let w = (ui.available_width() - 2.0 * SIDE).clamp(0.0, WIDEST);
        let left = (ui.available_width() - w) / 2.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(left);
            ui.vertical(|ui| {
                ui.set_width(w);
                ui.spacing_mut().item_spacing = vec2(GAP, 0.0);
                ui.add_space(SIDE);
                content(app, ui);
                ui.add_space(SIDE);
            });
        });
    });
    let at = out.state.clamped_offset().y;
    let h = &mut app.phone.home;
    let scrolled = (std::mem::replace(&mut h.at, at) - at).abs() > 0.5;
    if h.bring.take().is_some() || turned {
        h.brought = true;
        ui.ctx().request_repaint();
    } else if std::mem::take(&mut h.brought) {
        // (the list goes there in this frame, by itself)
    } else if scrolled {
        h.top = h.sight.take().filter(|_| at > 0.5);
    }
}

fn content(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    message(app, ui);
    let Some(list) = app.phone.home.list.clone() else {
        if app.phone.home.failed.is_none() {
            ui.vertical_centered(|ui| {
                ui.add_space(80.0);
                ui.add(egui::Spinner::new().size(28.0));
            });
        }
        return;
    };
    if list.reports.len() > SEARCHED {
        search(app, ui);
        ui.add_space(GAP);
    }
    let g = groups(app, &list);
    let none = g.pinned.is_empty() && g.last.is_empty() && g.others.is_empty();
    if none && !list.reports.is_empty() {
        let text = crate::tr!(
            l,
            "No report named {text}",
            "Aucun rapport nommé {text}",
            text = app.phone.home.search.trim()
        );
        ui.label(RichText::new(text).font(theme::font(16.0)).color(t.text_dim));
    }
    let titled = !(g.pinned.is_empty() && g.last.is_empty());
    let all = [
        (l.t("Pinned", "Épinglés"), g.pinned),
        (l.t("Last opened", "Derniers ouverts"), g.last),
        (l.t("Other reports", "Autres rapports"), g.others),
    ];
    for (title, reports) in all {
        if reports.is_empty() {
            continue;
        }
        if titled {
            let r = ui.label(RichText::new(title).font(theme::bold(14.0)).color(t.text_dim));
            ui.ctx().accesskit_node_builder(r.id, |n| {
                n.set_role(egui::accesskit::Role::Heading);
                n.set_label(title);
            });
            ui.add_space(6.0);
        }
        cards(app, ui, &reports);
        ui.add_space(GAP);
    }
    if list.more {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.add(egui::Spinner::new().size(16.0));
            let text = l.t("Looking at the reports…", "Lecture des rapports…");
            ui.label(RichText::new(text).font(theme::font(13.0)).color(t.text_dim));
        });
    }
    if list.truncated {
        let text = l.t(
            "This server has more reports than are listed here.",
            "Ce serveur a plus de rapports que cette liste n'en montre.",
        );
        ui.label(RichText::new(text).font(theme::font(13.0)).color(t.text_dim));
    }
}

/// What went wrong, with the way to try again.
fn message(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let words = said(app);
    // drawn even when empty, so that a screen reader knows the region before it speaks
    let id = ui.scope_id().with("said");
    ui.interact(
        Rect::from_min_size(ui.cursor().min, vec2(1.0, 1.0)),
        id,
        Sense::hover(),
    );
    let spoken = words.as_ref().map_or(String::new(), |(a, b)| format!("{a}. {b}"));
    crate::keyboard::live_region(ui.ctx(), id, &spoken);
    let Some((title, why)) = words else { return };
    egui::Frame::NONE
        .fill(t.card)
        .stroke(Stroke::new(1.0, t.card_border))
        .corner_radius(14)
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let (at, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                icons::paint(ui.painter(), at, Icon::Info, t.text, false);
                let text = RichText::new(title).font(theme::bold(16.0)).color(t.text);
                ui.add(egui::Label::new(text).wrap());
            });
            ui.add_space(4.0);
            let why = RichText::new(crate::engine_words::said(l, &why)).font(theme::font(14.0));
            ui.add(egui::Label::new(why.color(t.text_dim)).wrap());
            ui.add_space(10.0);
            let again = RichText::new(l.t("Try again", "Réessayer")).font(theme::bold(15.0));
            if ui.button(again).clicked() {
                let h = &mut app.phone.home;
                (h.refused, h.failed, h.next) = (None, None, Some(0.0));
            }
        });
    ui.add_space(SIDE);
}

fn search(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let hint = l.t("Search for a report", "Rechercher un rapport");
    let edit = crate::text_box::TextEdit::singleline(&mut app.phone.home.search)
        .char_limit(200)
        .font(theme::font(16.0))
        .hint_text(RichText::new(hint).font(theme::font(16.0)).color(t.text_faint))
        .desired_width(ui.available_width())
        .margin(egui::Margin {
            left: 40,
            right: 12,
            top: 11,
            bottom: 11,
        })
        .min_size(vec2(THUMB, THUMB));
    let r = ui.add(edit);
    let mark = Rect::from_center_size(pos2(r.rect.min.x + 22.0, r.rect.center().y), vec2(18.0, 18.0));
    icons::paint(ui.painter(), mark, Icon::Search, t.text_dim, false);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, hint));
}

fn cards(app: &mut App, ui: &mut Ui, reports: &[Report]) {
    let columns = if ui.ctx().content_rect().width() >= TWO {
        2
    } else {
        1
    };
    let w = (ui.available_width() - GAP * (columns as f32 - 1.0)) / columns as f32;
    for (n, row) in reports.chunks(columns).enumerate() {
        let (whole, _) = ui.allocate_exact_size(vec2(ui.available_width(), CARD_H), Sense::hover());
        let bring = app.phone.home.bring.as_deref();
        if row.iter().any(|r| Some(r.id.as_str()) == bring) {
            // (the first ones with their heading)
            let over = if n == 0 { TITLE_H } else { GAP };
            ui.scroll_to_rect_animation(
                whole.with_min_y(whole.min.y - over),
                Some(egui::Align::Min),
                egui::style::ScrollAnimation::none(),
            );
        }
        for (i, r) in row.iter().enumerate() {
            let min = pos2(whole.min.x + i as f32 * (w + GAP), whole.min.y);
            ui.push_id(&r.id, |ui| {
                card(app, ui, r, Rect::from_min_size(min, vec2(w, CARD_H)))
            });
        }
        ui.add_space(GAP);
    }
}

fn card(app: &mut App, ui: &mut Ui, r: &Report, at: Rect) {
    let t = Tokens::of(app.prefs.theme);
    let lines = lines(app, r);
    let here = over(app) && app.phone.home.seen.as_deref() == Some(r.id.as_str());
    let opening = app.phone.home.opening.as_deref() == Some(r.id.as_str());
    let (body, side) = at.split_left_right_at_x(at.max.x - THUMB - 4.0);
    let resp = ui.interact(body, ui.scope_id().with("open"), Sense::click());
    let words: Vec<&str> = std::iter::once(r.name.as_str())
        .chain(lines.iter().map(|l| l.whole.as_str()))
        .collect();
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, words.join(", ")));
    if app.phone.home.focus.as_deref() == Some(r.id.as_str()) {
        app.phone.home.focus = None;
        resp.request_focus();
    }
    if ui.clip_rect().min.y < at.center().y && app.phone.home.sight.is_none() {
        app.phone.home.sight = Some(r.id.clone());
    }
    let round = CornerRadius::same(14);
    let fill = if resp.is_pointer_button_down_on() {
        t.pressed
    } else if resp.hovered() {
        t.hover
    } else {
        t.card
    };
    let line = if here {
        Stroke::new(2.0, t.ring)
    } else {
        Stroke::new(1.0, t.card_border)
    };
    ui.painter().rect(at, round, fill, line, StrokeKind::Inside);
    if resp.has_focus() {
        resp.scroll_to_me(None);
        ui.painter().rect_stroke(
            body.shrink(3.0),
            11.0,
            Stroke::new(2.0, t.focus),
            StrokeKind::Inside,
        );
    }
    let thumb = Rect::from_center_size(pos2(at.min.x + 12.0 + PICTURE.x / 2.0, at.center().y), PICTURE);
    let sight = ui.is_rect_visible(at);
    picture(app, ui, r, thumb, sight);
    if opening {
        ui.painter().rect_filled(thumb, 8.0, t.card.gamma_multiply(0.8));
        egui::Spinner::new()
            .size(24.0)
            .paint_at(ui, Rect::from_center_size(thumb.center(), vec2(24.0, 24.0)));
    }
    let x = thumb.max.x + 12.0;
    let room = (body.max.x - x - 2.0).max(20.0);
    let text = |ui: &Ui, s: &str, font, ink, room: f32, rows| {
        let mut job = egui::text::LayoutJob::simple(s.to_string(), font, ink, room.max(20.0));
        job.wrap.max_rows = rows;
        ui.fonts_mut(|f| f.layout_job(job))
    };
    // (three lines at most stand under one another in a card with a name on two)
    let name = text(ui, &r.name, theme::bold(16.0), t.text, room, 2);
    let said: Vec<_> = lines
        .iter()
        .map(|l| {
            let g = text(ui, &l.drawn, theme::font(13.0), t.text_dim, room - MARK, 1);
            (l.mark, g)
        })
        .collect();
    let high = name.size().y + said.iter().map(|(_, g)| g.size().y + 2.0).sum::<f32>();
    let mut y = at.center().y - high / 2.0;
    let down = name.size().y;
    ui.painter().galley(pos2(x, y), name, t.text);
    y += down;
    for (mark, g) in said {
        y += 2.0;
        let h = g.size().y;
        let of = Rect::from_center_size(pos2(x + 7.0, y + h / 2.0), vec2(14.0, 14.0));
        icons::paint(ui.painter(), of, mark, t.text_dim, false);
        ui.painter().galley(pos2(x + MARK, y), g, t.text);
        y += h;
    }
    if pin_button(app, ui, r, side) {
        pin(app, &r.id);
    }
    if resp.clicked() {
        choose(app, &r.id);
    }
}

fn pin_button(app: &App, ui: &Ui, r: &Report, side: Rect) -> bool {
    let t = Tokens::of(app.prefs.theme);
    let at = Rect::from_center_size(side.center(), vec2(THUMB, THUMB));
    let on = pinned(app, &r.id);
    let resp = ui.interact(at, ui.scope_id().with("pin"), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, pin_words(app, r)));
    widgets::switches(&resp, on);
    let p = ui.painter();
    let cell = CornerRadius::same(10);
    let fill = if on {
        t.selected
    } else if resp.is_pointer_button_down_on() {
        t.pressed
    } else if resp.hovered() {
        t.hover
    } else {
        Color32::TRANSPARENT
    };
    p.rect_filled(at.shrink(4.0), cell, fill);
    if resp.has_focus() {
        p.rect_stroke(
            at.shrink(2.0),
            cell,
            Stroke::new(2.0, t.focus),
            StrokeKind::Inside,
        );
    }
    let ink = if on { t.text } else { t.text_dim };
    icons::paint(
        p,
        Rect::from_center_size(at.center(), vec2(20.0, 20.0)),
        Icon::Pin,
        ink,
        false,
    );
    resp.clicked()
}

/// The picture of a report, or its icon when it has none for this reader.
fn picture(app: &mut App, ui: &Ui, r: &Report, at: Rect, sight: bool) {
    let t = Tokens::of(app.prefs.theme);
    let round = CornerRadius::same(8);
    if sight && let Some(name) = &r.picture {
        fetch(app, ui.ctx(), name);
    }
    let there = r.picture.as_ref().and_then(|p| app.phone.home.pictures.get(p));
    let p = ui.painter();
    match there {
        Some(Picture::There(tex)) => {
            // the whole width, from the top
            let size = tex.resolution_vec2();
            let share = (at.height() / at.width() * size.x / size.y.max(1.0)).min(1.0);
            let high = at.width() * size.y / size.x.max(1.0) * share;
            let seen = Rect::from_center_size(at.center(), vec2(at.width(), high.min(at.height())));
            egui::Image::new(tex)
                .uv(Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, share)))
                .corner_radius(round)
                .paint_at(ui, seen);
            p.rect_stroke(seen, round, Stroke::new(1.0, t.card_border), StrokeKind::Inside);
        }
        other => {
            p.rect_filled(at, round, t.accent_soft);
            let waits = !r.known || matches!(other, Some(Picture::Asked(_)));
            let icon = Rect::from_center_size(at.center(), vec2(28.0, 28.0));
            icons::paint(
                p,
                icon,
                Icon::Chart,
                if waits { t.text_faint } else { t.text },
                false,
            );
        }
    }
}

/// Asks for picture `name`, or reads the one that has come.
fn fetch(app: &mut App, ctx: &Context, name: &str) {
    let h = &mut app.phone.home;
    match h.pictures.get(name) {
        None => {
            let asked = h.pictures.values().filter(|p| matches!(p, Picture::Asked(_)));
            if asked.count() < AT_ONCE
                && let Some(server) = &app.shell.reports
            {
                let slot = Slot::default();
                (server.picture)(name, Rc::clone(&slot));
                h.pictures.insert(name.to_string(), Picture::Asked(slot));
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        Some(Picture::Asked(slot)) => {
            let come = slot.borrow_mut().take();
            match come {
                Some(png) => {
                    let tex = png.and_then(|b| texture(ctx, name, &b));
                    let p = tex.map_or(Picture::None, Picture::There);
                    h.pictures.insert(name.to_string(), p);
                }
                None => ctx.request_repaint_after(std::time::Duration::from_millis(50)),
            }
        }
        Some(_) => {}
    }
}

fn texture(ctx: &Context, name: &str, png: &[u8]) -> Option<egui::TextureHandle> {
    let pm = tiny_skia::Pixmap::decode_png(png).ok()?;
    if pm.width() > MAX_SIDE || pm.height() > MAX_SIDE {
        return None;
    }
    let size = [pm.width() as usize, pm.height() as usize];
    let img = egui::ColorImage::from_rgba_premultiplied(size, pm.data());
    let options = egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
    Some(ctx.load_texture(format!("bicraft-report-{name}"), img, options))
}

// ----- in words -----

/// What the words of the home change with ([`crate::outline`]).
pub(crate) fn state(app: &App) -> Option<(Vec<Report>, String, Vec<Recent>)> {
    let h = &app.phone.home;
    let said = said(app).map(|(a, b)| format!("{a}. {b}")).unwrap_or_default();
    let more = format!("{} {} {:?} {said}", h.shown, h.search, h.opening);
    h.here.then(|| {
        (
            h.list.as_ref().map(|l| l.reports.clone()).unwrap_or_default(),
            more,
            app.prefs.recent.clone(),
        )
    })
}

/// The way to the home, for the words of a report.
pub(crate) fn way(app: &App) -> Option<crate::outline::Operable> {
    (several(app) && app.phone.home.here).then(|| crate::outline::Operable {
        key: "home".into(),
        label: app.lang.t("Reports", "Rapports").to_string(),
        on: false,
        action: json!({"action": ACTION, "do": "show"}),
    })
}

/// The home in words, when it is shown: its reports in their order, each opened and pinned from there.
pub(crate) fn outline(app: &App, out: &mut crate::outline::Outline) -> bool {
    use crate::outline::{Described, Operable};
    let l = app.lang;
    if !(app.phone.home.shown && app.phone.home.here) {
        return false;
    }
    out.title = l.t("Reports", "Rapports").to_string();
    if let Some((title, why)) = said(app) {
        out.message = format!("{title}. {}", crate::engine_words::said(l, &why));
    }
    if over(app) {
        out.pages = vec![Operable {
            key: "home/back".into(),
            label: l.t("Back to report", "Retour au rapport").to_string(),
            on: false,
            action: json!({"action": ACTION, "do": "back"}),
        }];
    }
    let Some(list) = &app.phone.home.list else {
        return true;
    };
    let g = groups(app, list);
    out.visuals = [g.pinned, g.last, g.others]
        .iter()
        .flatten()
        .map(|r| {
            let words: Vec<String> = lines(app, r).into_iter().map(|l| l.whole).collect();
            let on = pinned(app, &r.id);
            let does = |what: &str, label, on| Operable {
                key: format!("home/{what}/{}", r.id),
                label,
                on,
                action: json!({"action": ACTION, "do": what, "report": r.id}),
            };
            let open = crate::tr!(l, "Open {name}", "Ouvrir {name}", name = r.name);
            Described {
                label: r.name.clone(),
                text: (!words.is_empty()).then(|| words.join(". ")),
                levels: vec![does("open", open, false), does("pin", pin_words(app, r), on)],
                ..Described::default()
            }
        })
        .collect();
    true
}

/// Does what a control of [`outline`] or [`way`] says; false: it is none of the home's.
pub(crate) fn operate(app: &mut App, action: &Value) -> bool {
    if action.get("action").and_then(Value::as_str) != Some(ACTION) {
        return false;
    }
    let id = action.get("report").and_then(Value::as_str).unwrap_or_default();
    match action.get("do").and_then(Value::as_str) {
        Some("open") => choose(app, id),
        Some("pin") => pin(app, id),
        Some("back") => close(app),
        Some("show") => {
            let focus = Some(app.source_path());
            enter(app, focus);
        }
        _ => {}
    }
    true
}
