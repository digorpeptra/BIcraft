//! A report that turns its pages by itself (docs/dev/interface.md, "Pages that turn by themselves"), for a
//! screen on a wall: the report alone, full screen where the system lets it, its pages one after the
//! other in a loop. Started from the View tab or the reading view, with Ctrl+Shift+F, by the address
//! (`?play=20s`, [`from_query`]), `bicraft --play` or `bicraft-cli view --play`.
//! Role: navigate page (ui)
//!
//! View state of the window: the pages are turned in the snapshot the window holds, which has every
//! page's figures, so a turn asks nothing of the session or the server, and goes on while a server is
//! out of reach. The session learns the page when the reader takes over (a pause, the end).
//!
//! - A page is left once its figures were on screen for the time chosen, and once the next one has its
//!   own; the next one is drawn ahead ([`crate::pages::Pages::prepare`]).
//! - A click, a key or a touch pauses; a minute without anything, or Space, goes on. The arrows turn the
//!   page, Escape ends.
//! - Only pages a reader is shown are turned to: never a hidden, a tooltip or a drillthrough page,
//!   whatever the address says.
//! - Nothing moves from one page to the next: the picture is replaced, whether or not the system asks
//!   for less motion.

use std::ops::RangeInclusive;
use std::time::Duration;

use egui::{Align2, Context, Event, Id, Key, Modifiers, RichText, Ui, vec2};
use serde_json::{Value, json};

use crate::App;
use crate::app::{Tab, ViewZoom, clip};
use crate::i18n::Lang;
use crate::icons::Icon;
use crate::keyboard::Section;
use crate::reading::Chrome;
use crate::source::{Loaded, Origin};
use crate::theme::{self, Tokens};
use crate::widgets::{self, Why as _};

/// How long a page may stay, in seconds.
pub const SECS: RangeInclusive<u32> = 5..=3600;
/// How long it stays when nobody chose.
pub const DEFAULT_SECS: u32 = 20;
/// The times offered.
const OFFERED: [u32; 11] = [5, 10, 15, 20, 30, 60, 120, 300, 600, 1800, 3600];
/// The loop goes on by itself after so long without anything from the reader, in seconds.
const RESUMES: f64 = 60.0;
/// The most a page is waited for whose figures do not come, in seconds: one that never has them does
/// not stop the others for days.
const PATIENCE: f64 = 300.0;
/// The most the next page is waited for past the time of the one shown, in seconds.
const NEXT_PATIENCE: f64 = 60.0;
/// The most the figures shown stay while newer ones are computed, in seconds.
const HELD: f64 = 60.0;
/// How long the pointer and the Pause button show after the pointer moved, in seconds.
const POINTER: f64 = 3.0;
/// Most pages left out kept in the preferences, of all reports.
const MAX_LEFT_OUT: usize = 500;
/// Most pages named by an address.
const MAX_NAMED: usize = 200;

/// What the reader chose, kept with their preferences and never in the report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub secs: u32,
    /// The pages left out, each by [`page_key`]: neither a report's name nor a page's is kept.
    pub left_out: Vec<String>,
}

impl Default for Choice {
    fn default() -> Self {
        Choice {
            secs: DEFAULT_SECS,
            left_out: Vec::new(),
        }
    }
}

impl Choice {
    pub fn from_json(v: Option<&Value>) -> Choice {
        let get = |k: &str| v.and_then(|v| v.get(k));
        let secs = get("secs")
            .and_then(Value::as_u64)
            .and_then(|s| u32::try_from(s).ok());
        let pages = get("left_out").and_then(Value::as_array).into_iter().flatten();
        Choice {
            secs: secs.map_or(DEFAULT_SECS, within),
            left_out: pages
                .filter_map(Value::as_str)
                .filter(|k| k.len() == 16 && k.bytes().all(|b| b.is_ascii_hexdigit()))
                .take(MAX_LEFT_OUT)
                .map(str::to_string)
                .collect(),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({"secs": self.secs, "left_out": self.left_out})
    }

    /// Page `key` is left out, or no longer; the ones left out longest ago go first.
    fn set(&mut self, key: String, shown: bool) {
        self.left_out.retain(|k| *k != key);
        if !shown {
            self.left_out.push(key);
            let over = self.left_out.len().saturating_sub(MAX_LEFT_OUT);
            self.left_out.drain(..over);
        }
    }
}

fn within(secs: u32) -> u32 {
    secs.clamp(*SECS.start(), *SECS.end())
}

/// What an address or a command line asks; what it does not say is the reader's choice.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asked {
    pub secs: Option<u32>,
    /// The pages, by name or display name; none: those of the reader's choice.
    pub pages: Vec<String>,
}

/// A time written `20s`, `2m`, `1h` or `20` (seconds), brought within [`SECS`]; `None`: not one.
pub fn duration(text: &str) -> Option<u32> {
    let text = text.trim();
    let (number, unit) = match text.char_indices().last()? {
        (at, 's') => (text.get(..at)?, 1),
        (at, 'm') => (text.get(..at)?, 60),
        (at, 'h') => (text.get(..at)?, 3600),
        _ => (text, 1),
    };
    let n: u32 = number.parse().ok()?;
    Some(within(n.saturating_mul(unit)))
}

/// What the app's address asks: `play=20s` (a time as [`duration`] reads it, else the reader's own),
/// `pages=Overview,Sales` (names or display names, percent-decoded after the commas are read). `None`
/// without `play`, or with `play=0`.
pub fn from_query(query: &str) -> Option<Asked> {
    let q = query.strip_prefix('?').unwrap_or(query);
    let mut on = false;
    let mut asked = Asked::default();
    for kv in q.split('&').take(64) {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        match k {
            "play" => {
                on = !matches!(v, "0" | "false");
                asked.secs = duration(v);
            }
            "pages" => {
                asked.pages = v
                    .split(',')
                    .take(MAX_NAMED)
                    .filter_map(crate::reading::percent_decode)
                    .map(|p| p.trim().to_string())
                    .filter(|p| !p.is_empty() && p.chars().count() <= 200)
                    .collect();
            }
            _ => {}
        }
    }
    on.then_some(asked)
}

/// The window's full screen, for a shell egui does not do it in (the browser).
pub struct FullScreen {
    /// Asks for it, or gives it back. A browser grants it to a click or a key only.
    pub set: Box<dyn Fn(bool)>,
    pub on: Box<dyn Fn() -> bool>,
}

/// Keeps the screen on, or lets the system turn it off again.
pub type KeepAwake = Box<dyn Fn(bool)>;

/// The loop of the window.
#[derive(Default)]
pub struct Play {
    /// Asked before the report was there; begins with it.
    pub asked: Option<Asked>,
    /// Asked to end from outside a frame (the control channel).
    pub ends: bool,
    on: Option<Playing>,
}

/// A page of the loop.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Stop {
    /// Its place in the report.
    index: usize,
    name: String,
    label: String,
}

struct Playing {
    /// The document it plays: another one shown ends it.
    origin: Option<Origin>,
    asked: Asked,
    secs: f64,
    /// The pages turned to, and the snapshot they were read from.
    stops: Vec<Stop>,
    read: Option<u64>,
    /// The page shown and its place among the stops.
    page: String,
    at: usize,
    /// When it came, and since when its figures are on screen.
    came: f64,
    seen: Option<f64>,
    /// The snapshot and the page last drawn as they are.
    drawn: Option<(u64, usize)>,
    /// The snapshot, the page and the scale last drawn ahead.
    ahead: Option<(u64, usize, u32)>,
    /// A newer snapshot whose figures for the page shown are still to come, and since when.
    held: Option<(Loaded, Option<f64>)>,
    /// Paused: when the reader last did something.
    paused: Option<f64>,
    /// The page the session shows, as its last snapshot says.
    session: Option<String>,
    /// The page the session was told of, until it shows it.
    told: Option<String>,
    /// When the reader last did anything, a move of the pointer included.
    moved: f64,
    /// The reader filtered, sorted or selected since the report showed its own state.
    touched: bool,
    /// The bar's button gets the keyboard's focus: the one that had it is gone.
    refocus: bool,
    /// The connection was lost, which was said.
    lost: bool,
    turns: u64,
    /// What the window goes back to.
    back: Chrome,
    zoom: Option<ViewZoom>,
    full: Full,
}

/// The full screen this loop asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Full {
    /// The window already was, or cannot be.
    NotOurs,
    Asked,
    On,
}

impl App {
    /// Whether the pages turn by themselves, paused or not.
    pub fn playing(&self) -> bool {
        self.play.on.is_some()
    }
}

/// Whether the loop turns the pages now.
fn turning(app: &App) -> bool {
    app.play.on.as_ref().is_some_and(|p| p.paused.is_none())
}

/// Whether the pages turn under a pointer nobody moves: it then points at nothing, and no tooltip nor button of
/// a visual stays over the page.
pub fn unattended(app: &App, ctx: &Context) -> bool {
    let now = ctx.input(|i| i.time);
    let p = app.play.on.as_ref().filter(|p| p.paused.is_none());
    p.is_some_and(|p| now >= p.moved + POINTER)
}

/// The page `name` of the open report, as the preferences keep it.
fn page_key(app: &App, name: &str) -> String {
    let report = crate::data_age::report(app);
    let text = format!("{}\0{name}", report.as_str().unwrap_or_default());
    format!("{:016x}", bicraft_env::files::fnv(text.as_bytes()))
}

/// The pages a reader is shown: not the hidden ones, nor those of a tooltip or a drillthrough.
fn shown_pages(app: &App) -> Vec<Stop> {
    let Some(l) = &app.loaded else { return Vec::new() };
    let pages = crate::page_tabs::tab_pages(&l.snap).into_iter().enumerate();
    pages
        .filter(|(_, p)| !p.hidden && p.kind == "report")
        .map(|(index, p)| Stop {
            index,
            name: p.name,
            label: p.label,
        })
        .collect()
}

/// The pages to turn: those asked for by name, else those the reader did not leave out; all of them when
/// that leaves none.
fn stops(app: &App, asked: &Asked) -> Vec<Stop> {
    let all = shown_pages(app);
    let named = |s: &&Stop| {
        let is = |n: &String| *n == s.name || n.to_lowercase() == s.label.to_lowercase();
        asked.pages.iter().any(is)
    };
    let left_out = &app.prefs.play.left_out;
    let chosen = |s: &&Stop| !left_out.contains(&page_key(app, &s.name));
    let picked: Vec<Stop> = match asked.pages.is_empty() {
        true => all.iter().filter(chosen).cloned().collect(),
        false => all.iter().filter(named).cloned().collect(),
    };
    if picked.is_empty() { all } else { picked }
}

/// Why the pages cannot turn.
pub fn state(app: &App) -> Result<(), &'static str> {
    if shown_pages(app).is_empty() {
        return Err(app.lang.t(
            "Open a report with pages first.",
            "Ouvrez d'abord un rapport avec des pages.",
        ));
    }
    Ok(())
}

/// Starts the loop on the page shown (or the one the address named), when it is one of the loop's.
pub fn start(app: &mut App, ctx: &Context, asked: Asked) {
    let stops = stops(app, &asked);
    if stops.is_empty() || app.playing() {
        return;
    }
    let wanted = app.start_page.take();
    let shown = app.page_names().into_iter().nth(app.active_page()).map(|p| p.0);
    let place = |name: &Option<String>| {
        let name = name.as_ref()?;
        let same = |s: &Stop| s.name == *name || s.label.eq_ignore_ascii_case(name);
        stops.iter().position(same)
    };
    let at = place(&wanted).or_else(|| place(&shown)).unwrap_or(0);
    let Some(first) = stops.get(at).cloned() else {
        return;
    };
    let now = ctx.input(|i| i.time);
    let was_full = is_full(app, ctx).unwrap_or(false);
    let secs = asked.secs.unwrap_or(app.prefs.play.secs);
    app.play.on = Some(Playing {
        origin: app.origin.clone(),
        secs: f64::from(within(secs)),
        asked,
        read: app.loaded.as_ref().map(|l| l.seq),
        stops,
        page: String::new(),
        at,
        came: now,
        seen: None,
        drawn: None,
        ahead: None,
        held: None,
        paused: None,
        session: shown,
        told: None,
        moved: now,
        touched: false,
        refocus: false,
        lost: false,
        turns: 0,
        back: app.chrome,
        zoom: app.view_zoom,
        full: if was_full { Full::NotOurs } else { Full::Asked },
    });
    app.show_tab(Tab::Report);
    app.backstage = None;
    app.palette = None;
    app.form = None;
    app.cmd.visual = None;
    app.chrome = Chrome::Report {
        tabs: false,
        fixed: matches!(app.chrome, Chrome::Report { fixed: true, .. }),
    };
    app.view_zoom = Some(ViewZoom::FitPage);
    clear_page(app);
    show(app, &first.name);
    // the button that started it is gone: no control has the keyboard
    if let Some(id) = ctx.memory(|m| m.focused()) {
        ctx.memory_mut(|m| m.surrender_focus(id));
    }
    if !was_full {
        set_full(app, ctx, true);
    }
    if let Some(awake) = &app.shell.keep_awake {
        awake(true);
    }
    app.status = app
        .lang
        .t(
            "The pages turn by themselves: Space pauses, Escape ends",
            "Les pages défilent toutes seules : Espace met en pause, Échap arrête",
        )
        .to_string();
    ctx.request_repaint();
}

/// Ends the loop: the window goes back to what it was, on the page shown.
pub fn stop(app: &mut App, ctx: &Context) {
    let_in(app);
    tell(app);
    let Some(p) = app.play.on.take() else { return };
    app.chrome = match p.back {
        Chrome::Full if !crate::reading::may_edit(app) => Chrome::Viewer,
        back => back,
    };
    app.view_zoom = p.zoom;
    if p.full != Full::NotOurs {
        set_full(app, ctx, false);
    }
    if let Some(awake) = &app.shell.keep_awake {
        awake(false);
    }
    app.status.clear();
    ctx.request_repaint();
}

fn is_full(app: &App, ctx: &Context) -> Option<bool> {
    match &app.shell.full_screen {
        Some(f) => Some((f.on)()),
        None => ctx.input(|i| i.viewport().fullscreen),
    }
}

fn set_full(app: &App, ctx: &Context, on: bool) {
    match &app.shell.full_screen {
        Some(f) => (f.set)(on),
        None => ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on)),
    }
}

/// Focus mode, the spotlight and an open list are the reader's before: the pages turn whole.
fn clear_page(app: &mut App) {
    app.popup = None;
    if app.shell.view_only {
        return;
    }
    if crate::focus::active(app) {
        crate::focus::exit(app);
    }
    if crate::focus::spotlight(app).is_some() {
        crate::focus::end_spotlight(app);
    }
}

/// Shows page `name` in the window alone.
fn show(app: &mut App, name: &str) {
    if let Some(l) = &mut app.loaded {
        crate::follow::show(l, Value::from(name));
    }
    if let Some(p) = &mut app.play.on {
        p.page = name.to_string();
    }
}

/// Turns to stop `at`.
fn turn(app: &mut App, ctx: &Context, at: usize) {
    let now = ctx.input(|i| i.time);
    let Some(p) = &mut app.play.on else { return };
    let Some(to) = p.stops.get(at).map(|s| s.name.clone()) else {
        return;
    };
    (p.at, p.came, p.seen) = (at, now, None);
    p.turns = p.turns.saturating_add(1);
    let paused = p.paused.is_some();
    app.popup = None;
    // the page's name is then what a screen reader hears
    app.status.clear();
    show(app, &to);
    if paused {
        tell(app);
    }
    ctx.request_repaint();
}

/// The stop `by` places after the one shown, round the loop.
fn beside(p: &Playing, back: bool) -> usize {
    let n = p.stops.len().max(1);
    let step = if back { n.saturating_sub(1) } else { 1 };
    p.at.saturating_add(step) % n
}

/// Tells the session of the page shown: the reader's clicks and exports are then about it.
fn tell(app: &mut App) {
    let offline = app.out_of_reach();
    let Some(p) = &mut app.play.on else { return };
    let page = p.page.clone();
    if page.is_empty() || offline || p.session.as_ref() == Some(&page) || p.told.as_ref() == Some(&page) {
        return;
    }
    p.told = Some(page.clone());
    app.interact(json!({"action": "page", "page": page}));
}

/// An action goes to the session: the page it shows after is its own, unless it was told of one.
pub fn sent(app: &mut App, action: &Value) {
    if let Some(p) = &mut app.play.on {
        match action.get("action").and_then(Value::as_str) {
            Some("page" | "back") => {}
            Some("reset") => p.touched = false,
            _ => p.touched = true,
        }
    }
    if let Some(p) = app.play.on.as_mut().filter(|p| p.told.is_some()) {
        let page = action.get("action").and_then(Value::as_str) == Some("page");
        p.told = action
            .get("page")
            .and_then(Value::as_str)
            .filter(|_| page)
            .map(str::to_string);
    }
}

/// Before snapshot `l` is shown: the page on screen stays, while the report has it, and the session's own is
/// noted.
pub fn keep(app: &mut App, l: &mut Loaded) {
    let origin = &app.origin;
    let Some(p) = app.play.on.as_mut().filter(|p| p.origin == *origin) else {
        return;
    };
    p.session = l
        .snap
        .pointer(crate::follow::ACTIVE)
        .and_then(Value::as_str)
        .map(str::to_string);
    if p.told.is_some() && p.told == p.session {
        p.told = None;
    }
    let page = match (p.paused, &p.told) {
        (None, _) => &p.page,
        (Some(_), Some(told)) => told,
        (Some(_), None) => return,
    };
    let page = page.clone();
    if crate::follow::has(&l.snap, &page) {
        crate::follow::show(l, Value::from(page));
    }
}

/// Snapshot `l`, to be shown now; `None` when it waits: a report read again comes first without its figures, and
/// the page on screen would empty itself until they are computed.
pub fn hold(app: &mut App, l: Loaded) -> Option<Loaded> {
    let shown = app.active_page();
    let full = turning(app) && has_figures(app, shown);
    let origin = &app.origin;
    let Some(p) = app.play.on.as_mut().filter(|p| p.origin == *origin) else {
        return Some(l);
    };
    let since = p.held.take().and_then(|(_, since)| since);
    if full && waits(&l, &p.page) {
        p.held = Some((l, since));
        return None;
    }
    Some(l)
}

/// Whether page `name` of `l` waits for figures.
fn waits(l: &Loaded, name: &str) -> bool {
    let pages = l.snap.pointer("/report/pages").and_then(Value::as_array);
    let is = |x: &&Value| x.get("name").and_then(Value::as_str) == Some(name);
    pages
        .and_then(|a| a.iter().find(is))
        .is_some_and(crate::control::page_waits)
}

/// Shows the snapshot that waits, when there is one, on the page shown.
fn let_in(app: &mut App) {
    let Some(p) = &mut app.play.on else { return };
    if let Some((mut l, _)) = p.held.take() {
        if crate::follow::has(&l.snap, &p.page) {
            crate::follow::show(&mut l, Value::from(p.page.clone()));
        }
        app.loaded = Some(l);
    }
}

/// The snapshot that waits is shown once it has the figures of the page shown, or has waited long enough.
fn follow_held(app: &mut App, ctx: &Context) {
    let now = ctx.input(|i| i.time);
    let Some(p) = &mut app.play.on else { return };
    let Some((l, since)) = &mut p.held else { return };
    let left = *since.get_or_insert(now) + HELD - now;
    // (the pages went on turning: this one may have its figures there)
    if left > 0.0 && waits(l, &p.page) {
        wake(ctx, left);
    } else {
        let_in(app);
    }
}

/// Whether page `index` has the figures of all its visuals, or the reason why one has none.
fn has_figures(app: &App, index: usize) -> bool {
    // paused queries wait for the reader, who is not there
    if crate::optimize_ui::paused(app) {
        return true;
    }
    app.loaded.as_ref().is_some_and(|l| {
        let page = l.snap.pointer(&format!("/report/pages/{index}"));
        page.is_none_or(|p| !crate::control::page_waits(p))
    })
}

/// What the reader does with the keyboard and the pointer.
enum Act {
    End,
    Pause,
    Resume,
    Turn { back: bool },
}

fn act(app: &App, ctx: &Context, p: &Playing) -> (Option<Act>, bool) {
    let none = Modifiers::NONE;
    let press = |k| ctx.input_mut(|i| i.consume_key(none, k));
    let paused = p.paused.is_some();
    let (touched, moved) = ctx.input(|i| {
        let pressed = |e: &Event| {
            matches!(
                e,
                Event::Key {
                    pressed: true,
                    repeat: false,
                    ..
                } | Event::PointerButton { pressed: true, .. }
                    | Event::Touch {
                        phase: egui::TouchPhase::Start,
                        ..
                    }
                    | Event::MouseWheel { .. }
                    | Event::Text(_)
            )
        };
        let moves = |e: &Event| matches!(e, Event::PointerMoved(_) | Event::Touch { .. });
        (i.events.iter().any(pressed), i.events.iter().any(moves))
    });
    // a menu or a dialog the reader opened has the keys
    let menu = app.popup.is_some() || app.keyboard.in_dialog() || egui::Popup::is_any_open(ctx);
    let free = ctx.memory(|m| m.focused().is_none());
    let act = if paused && (menu || !free) {
        // (Escape leaves what has the focus first, but for the bar's own buttons)
        let on_bar = on_button(ctx, true);
        (on_bar && !menu && press(Key::Escape)).then_some(Act::End)
    } else if press(Key::Escape) {
        Some(Act::End)
    } else if press(Key::ArrowRight) || press(Key::PageDown) {
        Some(Act::Turn { back: false })
    } else if press(Key::ArrowLeft) || press(Key::PageUp) {
        Some(Act::Turn { back: true })
    } else if press(Key::Space) {
        Some(if paused { Act::Resume } else { Act::Pause })
    } else if !paused && (press(Key::Enter) || touched) {
        Some(Act::Pause)
    } else {
        None
    };
    (act, touched || moved)
}

fn paused_words(l: Lang) -> &'static str {
    l.t(
        "Paused: Space goes on, Escape ends",
        "En pause : Espace reprend, Échap arrête",
    )
}

/// What the browser's words of the page say of the loop: paused, or the connection lost, with the name of the page
/// they would otherwise say alone.
pub fn message(app: &App) -> Option<String> {
    let p = app.play.on.as_ref()?;
    if app.out_of_reach() {
        let lost = app.lang.t("Connection lost", "Connexion perdue");
        return Some(format!("{lost}. {}", crate::visual_focus::page_label(app)));
    }
    p.paused.map(|_| paused_words(app.lang).to_string())
}

fn pause(app: &mut App, ctx: &Context) {
    let now = ctx.input(|i| i.time);
    let focused = on_button(ctx, false);
    let_in(app);
    if let Some(p) = &mut app.play.on {
        p.paused = Some(now);
        p.refocus = focused;
    }
    tell(app);
    app.status = paused_words(app.lang).to_string();
    ctx.request_repaint();
}

fn resume(app: &mut App, ctx: &Context) {
    let now = ctx.input(|i| i.time);
    let focused = on_button(ctx, true);
    clear_page(app);
    app.status.clear();
    let shown = app.page_names().into_iter().nth(app.active_page()).map(|p| p.0);
    let Some(p) = &mut app.play.on else { return };
    (p.paused, p.told, p.came, p.seen, p.refocus) = (None, None, now, None, focused);
    // a page outside the loop (a drillthrough's) is left for the one it was opened from
    match p.stops.iter().position(|s| Some(&s.name) == shown.as_ref()) {
        Some(at) => (p.at, p.page) = (at, shown.unwrap_or_default()),
        None => {
            let at = p.at;
            turn(app, ctx, at);
        }
    }
    ctx.request_repaint();
}

/// The first thing of a frame: starts what was asked, follows the keys and the clicks, and turns the page
/// when its time is over. True while the loop is on.
pub fn frame(app: &mut App, ctx: &Context) -> bool {
    let chord = Modifiers::COMMAND | Modifiers::SHIFT;
    if !app.playing() {
        app.play.ends = false;
        let key = !app.keyboard.in_dialog() && ctx.input_mut(|i| i.consume_key(chord, Key::F));
        if app.report_loaded() && state(app).is_ok() {
            match app.play.asked.take() {
                Some(asked) => start(app, ctx, asked),
                None if key => start(app, ctx, Asked::default()),
                None => {}
            }
        }
        return app.playing();
    }
    let other = app.play.on.as_ref().is_some_and(|p| p.origin != app.origin);
    let full = is_full(app, ctx);
    if let Some(p) = &mut app.play.on {
        match full {
            Some(true) if p.full == Full::Asked => p.full = Full::On,
            // left by the system's own way (a browser takes Escape for itself)
            Some(false) if p.full == Full::On => app.play.ends = true,
            _ => {}
        }
    }
    if other || app.ended || std::mem::take(&mut app.play.ends) {
        stop(app, ctx);
        return false;
    }
    // the page a new view of the server opens on is the loop's
    app.start_page = None;
    follow_held(app, ctx);
    follow_report(app, ctx);
    let now = ctx.input(|i| i.time);
    let Some(p) = &app.play.on else { return false };
    let (act, moved) = act(app, ctx, p);
    if let Some(p) = app.play.on.as_mut().filter(|_| moved) {
        p.moved = now;
        p.paused = p.paused.map(|_| now);
    }
    match act {
        Some(Act::End) => {
            stop(app, ctx);
            return false;
        }
        Some(Act::Pause) => pause(app, ctx),
        Some(Act::Resume) => resume(app, ctx),
        Some(Act::Turn { back }) => {
            if let Some(at) = app.play.on.as_ref().map(|p| beside(p, back)) {
                turn(app, ctx, at);
            }
        }
        None => pass(app, ctx, now),
    }
    say_connection(app);
    true
}

/// Reads the loop's pages again in a new snapshot; a page that went is left for the one now in its place.
fn follow_report(app: &mut App, ctx: &Context) {
    let seq = app.loaded.as_ref().map(|l| l.seq);
    let Some(p) = &app.play.on else { return };
    if seq.is_none() || p.read == seq {
        return;
    }
    let stops = stops(app, &p.asked);
    let shown = app.page_names().into_iter().nth(app.active_page()).map(|p| p.0);
    let Some(p) = &mut app.play.on else { return };
    p.read = seq;
    if stops.is_empty() {
        // a file half written, or without a page for now: the loop waits for it
        return;
    }
    if p.paused.is_some() {
        // the reader may have gone to another page
        p.page = shown.unwrap_or_default();
    }
    let place = stops.iter().position(|s| s.name == p.page);
    p.stops = stops;
    match place {
        Some(at) => p.at = at,
        None if p.paused.is_none() => {
            let at = p.at.min(p.stops.len().saturating_sub(1));
            turn(app, ctx, at);
        }
        None => {}
    }
}

/// A minute after the last thing its reader did, the report has its own filters, sorts and selections
/// again: the next person sees what its author made, under the same roles.
fn give_back(app: &mut App, ctx: &Context, now: f64) {
    let Some(p) = app.play.on.as_ref().filter(|p| p.touched) else {
        return;
    };
    let left = p.moved + RESUMES - now;
    if left > 0.0 {
        wake(ctx, left);
    } else if !app.out_of_reach() {
        app.interact(json!({"action": "reset", "keep_roles": true}));
    }
}

/// Nothing was asked: the time goes by.
fn pass(app: &mut App, ctx: &Context, now: f64) {
    give_back(app, ctx, now);
    let Some(p) = &app.play.on else { return };
    if let Some(since) = p.paused {
        let left = since + RESUMES - now;
        if left > 0.0 {
            wake(ctx, left);
        } else if app.keyboard.in_dialog() && left > -1.0 {
            // the dialog left open is closed as its reader would
            ctx.input_mut(|i| {
                i.events.push(Event::Key {
                    key: Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                });
            });
            wake(ctx, 0.1);
        } else {
            resume(app, ctx);
        }
        return;
    }
    let seq = app.loaded.as_ref().map(|l| l.seq);
    let page = app.active_page();
    let drawn = p.drawn.is_some_and(|(s, i)| Some(s) == seq && i == page);
    let seen = p
        .seen
        .or_else(|| (drawn && has_figures(app, page)).then_some(now));
    let until = seen.map_or(p.came + PATIENCE.max(p.secs), |s| s + p.secs);
    let next = beside(p, false);
    let ready = p.stops.get(next).is_none_or(|s| has_figures(app, s.index));
    let alone = p.stops.len() < 2;
    if let Some(p) = &mut app.play.on {
        p.seen = seen;
    }
    if now < until {
        wake(ctx, until - now);
    } else if alone {
        // one page: it stays, and its figures go on coming
    } else if ready || now >= until + NEXT_PATIENCE {
        turn(app, ctx, next);
    } else {
        wake(ctx, until + NEXT_PATIENCE - now);
    }
}

fn wake(ctx: &Context, secs: f64) {
    ctx.request_repaint_after(Duration::from_secs_f64(secs.clamp(0.0, 3600.0)));
}

/// Says once that the connection is lost, for a screen reader; the bar shows it.
fn say_connection(app: &mut App) {
    let lost = app.out_of_reach();
    let Some(p) = &mut app.play.on else { return };
    if p.lost != lost {
        p.lost = lost;
        app.status = match lost {
            true => app.lang.t("Connection lost", "Connexion perdue").to_string(),
            false => String::new(),
        };
    }
}

/// The page to draw ahead, once the one shown is drawn: its place, when it has its figures.
pub fn next_page(app: &App) -> Option<usize> {
    let p = app.play.on.as_ref().filter(|p| p.paused.is_none())?;
    let next = p.stops.get(beside(p, false))?.index;
    (p.stops.len() > 1 && has_figures(app, next)).then_some(next)
}

/// Page `page` of snapshot `seq` is on screen as it is, at `scale`; true when the next one, `next`, is to be
/// drawn ahead.
pub fn drawn(
    app: &mut App,
    ctx: &Context,
    (seq, page, scale): (u64, usize, u32),
    next: Option<usize>,
) -> bool {
    let Some(p) = &mut app.play.on else { return false };
    if p.drawn != Some((seq, page)) {
        p.drawn = Some((seq, page));
        // the time of the page starts now, not at the next frame somebody asks for
        ctx.request_repaint();
    }
    next.is_some_and(|n| p.ahead != Some((seq, n, scale)))
}

/// Page `page` of snapshot `seq` was asked to be drawn ahead at `scale`.
pub fn asked_ahead(app: &mut App, seq: u64, page: usize, scale: u32) {
    if let Some(p) = &mut app.play.on {
        p.ahead = Some((seq, page, scale));
    }
}

/// The bar's button: Pause, or Continue in its place. Two controls: the press that pauses is not a click on
/// what stands there after.
fn main_button(paused: bool) -> Id {
    Id::unique(("bicraft-play-button", paused))
}

fn on_button(ctx: &Context, paused: bool) -> bool {
    ctx.memory(|m| m.has_focus(main_button(paused)))
}

/// A button of the bar: its icon, its name in words. True when it was used.
fn button(ui: &mut Ui, id: Id, icon: Icon, name: &str) -> bool {
    let t = Tokens::get(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(28.0, 28.0), egui::Sense::hover());
    let r = ui.interact(rect, id, egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    if r.hovered() || r.has_focus() {
        ui.painter()
            .rect_filled(rect, egui::CornerRadius::same(4), t.hover);
    }
    crate::icons::paint(ui.painter(), rect.shrink(5.0), icon, t.text, false);
    r.on_hover_text(name).clicked()
}

/// The bar over the foot of the page: paused, or the connection lost; while the pages turn, a Pause button
/// that shows when the pointer moves or the keyboard reaches it.
pub fn bar(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let now = ctx.input(|i| i.time);
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let lost = connection(app, &ctx, now);
    let Some(p) = &app.play.on else { return };
    let paused = p.paused.is_some();
    let focused = on_button(&ctx, paused);
    let left = p.moved + POINTER - now;
    if !paused && left > 0.0 {
        wake(&ctx, left);
    } else if !paused && !focused {
        ctx.set_cursor_icon(egui::CursorIcon::None);
    }
    let shown = paused || focused || left > 0.0 || lost.is_some();
    let place = crate::tr!(
        l,
        "{page}, {i} of {n}",
        "{page}, {i} sur {n}",
        page = clip(p.stops.get(p.at).map_or("", |s| &s.label), 60),
        i = p.at.saturating_add(1),
        n = p.stops.len()
    );
    // (the browser says the page's name itself: `crate::outline`)
    if !app.caps().reserved_keys {
        let name = crate::visual_focus::page_label(app);
        let at = egui::Rect::from_min_size(ui.max_rect().min, vec2(1.0, 1.0));
        let r = ui.interact(at, Id::unique("bicraft-play-page"), egui::Sense::hover());
        crate::keyboard::live_region(&ctx, r.id, &name);
    }
    let refocus = std::mem::take(match &mut app.play.on {
        Some(p) => &mut p.refocus,
        None => return,
    });
    let id = |what: &str| Id::unique("bicraft-play-bar").with(what);
    let mut act = None;
    let r = egui::Area::new(Id::unique("bicraft-play-bar"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -12.0))
        .show(&ctx, |ui| {
            if !shown {
                ui.set_opacity(0.0);
            }
            egui::Frame::NONE
                .fill(t.card)
                .stroke(egui::Stroke::new(1.0, t.card_border))
                .corner_radius(egui::CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(10, 4))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let text = |s: &str| RichText::new(s).font(theme::font(12.0)).color(t.text);
                        if let Some(why) = &lost {
                            let (at, _) = ui.allocate_exact_size(vec2(14.0, 14.0), egui::Sense::hover());
                            crate::icons::paint(ui.painter(), at, Icon::Warning, t.text, false);
                            ui.label(text(why));
                        }
                        if paused {
                            ui.label(text(l.t("Paused", "En pause")).strong());
                            ui.label(text(&place));
                            if button(
                                ui,
                                id("back"),
                                Icon::ChevronLeft,
                                l.t("Previous page", "Page précédente"),
                            ) {
                                act = Some(Act::Turn { back: true });
                            }
                        }
                        let (icon, name) = match paused {
                            true => (Icon::Play, l.t("Continue", "Continuer")),
                            false => (Icon::Pause, l.t("Pause", "Mettre en pause")),
                        };
                        if refocus {
                            ui.memory_mut(|m| m.request_focus(main_button(paused)));
                        }
                        if button(ui, main_button(paused), icon, name) {
                            act = Some(if paused { Act::Resume } else { Act::Pause });
                        }
                        if paused {
                            if button(
                                ui,
                                id("next"),
                                Icon::ChevronRight,
                                l.t("Next page", "Page suivante"),
                            ) {
                                act = Some(Act::Turn { back: false });
                            }
                            if button(ui, id("end"), Icon::Close, l.t("End", "Arrêter")) {
                                act = Some(Act::End);
                            }
                        }
                    });
                });
        });
    crate::keyboard::section(app, ui, Section::Status, r.response.rect);
    match act {
        Some(Act::End) => stop(app, &ctx),
        // (a click pauses before the button hears of it)
        Some(Act::Pause) if turning(app) => pause(app, &ctx),
        Some(Act::Resume) => resume(app, &ctx),
        Some(Act::Turn { back }) => {
            if let Some(at) = app.play.on.as_ref().map(|p| beside(p, back)) {
                turn(app, &ctx, at);
            }
        }
        _ => {}
    }
}

/// What the bar says of the connection while the server is out of reach.
fn connection(app: &mut App, ctx: &Context, now: f64) -> Option<String> {
    if !app.playing() || !app.out_of_reach() {
        return None;
    }
    let l = app.lang;
    Some(match app.asks_again_in(now) {
        Some(n) => {
            wake(ctx, 0.5);
            crate::tr!(
                l,
                "Connection lost: trying again in {n} s",
                "Connexion perdue : nouvel essai dans {n} s",
                n
            )
        }
        None => l
            .t(
                "Connection lost: trying again…",
                "Connexion perdue : nouvel essai…",
            )
            .to_string(),
    })
}

/// Play pages and its options, as a row of the View tab's Reading group or of the reading view's toolbar.
pub fn controls(app: &mut App, ui: &mut Ui, small: bool) {
    let l = app.lang;
    let can = state(app);
    let name = l.t("Play pages", "Défilement des pages");
    let r = match small {
        true => widgets::icon_toggle(ui, Icon::Play, name, can.is_ok(), false),
        false => widgets::small_button(ui, Icon::Play, name, can.is_ok(), false),
    };
    let keys = crate::chord_label::keys("Ctrl+Shift+F", l, app.os);
    let tip = crate::tr!(
        l,
        "Full screen, the pages one after the other in a loop, for a screen on a wall ({keys})",
        "Plein écran, les pages l'une après l'autre en boucle, pour un écran mural ({keys})",
        keys
    );
    let r = match can {
        Ok(()) => r.on_hover_text(tip),
        Err(why) => r.why(false, why),
    };
    if r.clicked() && can.is_ok() {
        app.play.asked = Some(Asked::default());
        ui.ctx().request_repaint();
    }
    let what = l.t(
        "Pages to play and time of each",
        "Pages à faire défiler et durée de chacune",
    );
    let r = widgets::icon_toggle(ui, Icon::ChevronDown, what, can.is_ok(), false)
        .why(can.is_ok(), can.err().unwrap_or_default());
    if can.is_ok() {
        egui::Popup::menu(&r)
            // several settings in one visit
            .id(r.id.with("options"))
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| options(app, ui));
    }
}

/// "20 s", "2 min", "1 h".
fn time(l: Lang, secs: u32) -> String {
    match secs {
        s if s % 3600 == 0 => crate::tr!(l, "{n} h", "{n} h", n = s / 3600),
        s if s >= 60 && s % 60 == 0 => crate::tr!(l, "{n} min", "{n} min", n = s / 60),
        s => crate::tr!(l, "{n} s", "{n} s", n = s),
    }
}

/// The time of each page and the pages, kept with the reader's preferences as they are chosen.
fn options(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let mut choice = app.prefs.play.clone();
    ui.set_max_width(280.0);
    ui.label(l.t("Each page stays", "Chaque page reste"));
    // (a list would close this menu as it opens)
    ui.horizontal_wrapped(|ui| {
        for s in OFFERED {
            ui.selectable_value(&mut choice.secs, s, time(l, s));
        }
    });
    ui.separator();
    ui.label(l.t("Pages", "Pages"));
    let pages: Vec<(Stop, String)> = shown_pages(app)
        .into_iter()
        .map(|p| {
            let key = page_key(app, &p.name);
            (p, key)
        })
        .collect();
    let left = |c: &Choice| pages.iter().filter(|(_, k)| !c.left_out.contains(k)).count();
    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
        for (page, key) in &pages {
            let mut on = !choice.left_out.contains(key);
            // (one page at least)
            let last = on && left(&choice) < 2;
            let r = ui.add_enabled(!last, egui::Checkbox::new(&mut on, clip(&page.label, 60)));
            let r = r.why_disabled(l.t("One page at least", "Une page au moins"));
            if r.changed() {
                choice.set(key.clone(), on);
            }
        }
    });
    if choice != app.prefs.play {
        app.prefs.play = choice;
        app.save_prefs();
    }
}

/// `ui.set {"play": …}`: true or `{seconds?, pages?}` starts, false ends.
pub fn set(app: &mut App, v: &Value) -> Result<(), String> {
    const WHAT: &str = "`play` is true, false or {seconds: 5 to 3600, pages: [names or display names]}";
    let asked = match v {
        Value::Bool(false) => {
            app.play.asked = None;
            app.play.ends = app.playing();
            return Ok(());
        }
        Value::Bool(true) => Asked::default(),
        Value::Object(o) if o.keys().all(|k| k == "seconds" || k == "pages") => {
            let secs = match o.get("seconds") {
                None => None,
                Some(s) => Some(
                    s.as_u64()
                        .and_then(|s| u32::try_from(s).ok())
                        .filter(|s| SECS.contains(s))
                        .ok_or(WHAT)?,
                ),
            };
            let names = match o.get("pages") {
                None => Vec::new(),
                Some(p) => p.as_array().ok_or(WHAT)?.iter().take(MAX_NAMED).collect(),
            };
            let pages = names
                .into_iter()
                .map(|n| n.as_str().map(str::to_string).ok_or(WHAT))
                .collect::<Result<_, _>>()?;
            Asked { secs, pages }
        }
        _ => return Err(WHAT.into()),
    };
    state(app)?;
    if app.playing() {
        return Err("the pages turn already (`play: false` ends it)".into());
    }
    app.play.asked = Some(asked);
    Ok(())
}

/// What `ui.inspect` says of the loop; null without one.
pub fn inspect(app: &App) -> Value {
    app.play.on.as_ref().map_or(Value::Null, |p| {
        json!({
            "seconds": p.secs,
            "pages": p.stops.iter().map(|s| &s.name).collect::<Vec<_>>(),
            "paused": p.paused.is_some(),
            "turns": p.turns,
            "connected": !p.lost,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_asks_for_a_time_and_pages() {
        assert_eq!(from_query("?page=a"), None);
        assert_eq!(from_query("?play=0"), None);
        assert_eq!(from_query("?play"), Some(Asked::default()));
        let secs = |v: &str| from_query(&format!("embed=1&play={v}")).unwrap().secs;
        assert_eq!(["20s", "45", "2m", "1h"].map(secs), [20, 45, 120, 3600].map(Some));
        // out of the bounds: the nearest; not a time: the reader's own
        assert_eq!(["1s", "9h", "99999999h"].map(secs), [5, 3600, 3600].map(Some));
        assert_eq!(["fast", "", "é", "-5s"].map(secs), [None; 4]);
        // a comma of a name is written %2C
        let pages = from_query("play=20s&pages=Sales%2C+net,Caf%C3%A9,,%E9")
            .unwrap()
            .pages;
        assert_eq!(pages, ["Sales, net", "Café"]);
    }

    #[test]
    fn a_damaged_choice_is_the_usual_one_and_the_list_is_bounded() {
        assert_eq!(Choice::from_json(None), Choice::default());
        let odd = json!({"secs": 1, "left_out": ["C:/x/Sales.pbip", 3, "0123456789abcdef"]});
        let c = Choice::from_json(Some(&odd));
        assert_eq!((c.secs, c.left_out.len()), (*SECS.start(), 1));
        let mut c = Choice::default();
        for i in 0..MAX_LEFT_OUT + 10 {
            c.set(format!("{i:016x}"), false);
        }
        assert_eq!(c.left_out.len(), MAX_LEFT_OUT);
        assert_eq!(Choice::from_json(Some(&c.to_json())), c);
    }
}
