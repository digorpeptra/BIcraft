//! One visual over a phone's whole screen (docs/dev/browser-app.md, "On a phone"): focus mode in the phone's
//! frames ([`crate::phone`]). A touch opens it, a finger slid along it reads each value in large, the
//! arrow, a swipe or the browser's back closes it.
//!
//! Role: display visual (ui)
//!
//! - **State.** The visual open is focus mode's (`view.interact` `focus`, `show_table`): what the page
//!   shows of it is the engine's, and turning the phone keeps it. Only what the finger reads is here.
//! - **Upright**: the bar, the value over the drawing, the drill icons under it. **On its side** the
//!   value stands beside the drawing, which takes the rest.
//! - **The value** ([`Read`]) is what the visual's tooltip says there, never computed again; beside a
//!   measure and the same one of an earlier period, the change is of the two figures shown.
//! - It moves only while it opens ([`OPENS`]), and not at all where the system asks for less motion.

use bicraft_render::PageImage;
use bicraft_render::hits::Hit;
use bicraft_render::hover::Plot;
use egui::{Color32, Context, Pos2, Rect, Response, RichText, Ui, Vec2, pos2, vec2};
use serde_json::{Value, json};

use crate::App;
use crate::app::Tab;
use crate::icons::Icon;
use crate::keyboard::Section;
use crate::phone::{BAR_H, Frame, THUMB};
use crate::ribbon::VisualSel;
use crate::theme::{self, Tokens};
use crate::widgets;

/// How large a report pixel is drawn (points): a 10-point text is then 16 points high.
const ZOOM: f32 = 1.2;
/// Height of the value over the drawing, and its width beside it.
const VALUE_H: f32 = 104.0;
const VALUE_W: f32 = 196.0;
/// How long the visual takes to open (seconds).
const OPENS: f64 = 0.16;
/// A swipe that closes starts this near the edge (points), and goes this far.
const EDGE: f32 = 28.0;
const AWAY: f32 = 70.0;
/// The other values said under the first one.
const OTHERS: usize = 4;

/// What the finger reads of a visual: the words of its tooltip there.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Read {
    /// The category, and the series when the mark is of one.
    pub head: String,
    pub name: String,
    pub value: String,
    /// The other values there.
    pub others: Vec<(String, String)>,
    /// Which category of a plot it is.
    pub(crate) stop: Option<usize>,
    /// Else the mark it is (x, y, width, height in report pixels).
    pub(crate) mark: Option<(f32, f32, f32, f32)>,
}

/// The visual over the screen.
#[derive(Default)]
pub struct Open {
    /// Which one: its page and name.
    of: Option<(String, String)>,
    pub(crate) read: Option<Read>,
    /// The room its drawing has (report pixels).
    room: Option<(f64, f64)>,
    /// The colour it stood on, and the title written over it.
    ground: Option<Color32>,
    title: Option<String>,
    /// Where it stood on the page, and when it was opened.
    from: Option<Rect>,
    since: Option<f64>,
    /// Where the finger went down, when that can close it.
    swipe: Option<Pos2>,
    /// The browser holds a step back for it.
    held: bool,
    /// Back closed it: it goes with the next answer.
    closing: bool,
}

impl Open {
    /// Whether it is still opening.
    #[cfg(test)]
    pub(crate) fn moves(&self) -> bool {
        self.from.is_some() && self.since.is_some()
    }
}

/// The browser's back button ([`crate::shell::Shell::back`]).
pub struct Back {
    /// Something is open that Back closes, or no more.
    pub hold: Box<dyn Fn(bool)>,
    /// Back was pressed since the last call.
    pub pressed: Box<dyn Fn() -> bool>,
}

/// Whether a visual is over the whole screen of a phone.
pub fn shown(app: &App, ctx: &Context) -> bool {
    app.tab == Tab::Report
        && app.backstage.is_none()
        && !app.playing()
        && crate::phone::reads(app, ctx)
        && crate::focus::active(app)
        && !crate::phone_home::shown(app, ctx)
}

/// The room of the drawing, when a visual is over the screen.
pub(crate) fn room(app: &App) -> Option<(f64, f64)> {
    app.phone.open.room
}

/// Types a tap leaves alone: the phone has their values in a sheet, or they do something themselves.
fn opens(v: &Value) -> bool {
    let ty = v.get("type").and_then(Value::as_str).unwrap_or("");
    let bound = v
        .get("fields")
        .and_then(Value::as_array)
        .is_some_and(|f| !f.is_empty());
    bound
        && !v.pointer("/interaction/button").is_some_and(Value::is_object)
        && !matches!(
            ty,
            "slicer"
                | "listSlicer"
                | "advancedSlicerVisual"
                | "textSlicer"
                | "bicraftListSlicer"
                | "textbox"
                | "actionButton"
                | "shape"
                | "basicShape"
                | "image"
        )
}

/// A tap at `p` on the page laid out for a phone opens the visual there; false when it is no such page, or
/// nothing that opens.
pub fn tapped(app: &mut App, ctx: &Context, p: Pos2) -> bool {
    if !crate::mobile::drawn(app) || !crate::phone::reads(app, ctx) {
        return false;
    }
    let Some(placed) = app.placed else { return false };
    let at = ((p - placed.rect.min) / placed.zoom.max(1e-3)).to_pos2();
    let Some((page, _, items)) = crate::canvas::page_items(app) else {
        return false;
    };
    let Some((name, rect)) = crate::canvas::hit(&items, at).map(|i| (i.name.clone(), i.rect)) else {
        return false;
    };
    if !crate::focus::visual_of(app, &name).is_some_and(opens) {
        return false;
    }
    app.phone.open.from = Some(Rect::from_min_size(
        placed.rect.min + rect.min.to_vec2() * placed.zoom,
        rect.size() * placed.zoom,
    ));
    crate::focus::enter(app, &page, &name, false);
    true
}

/// Enter on the visual the keyboard is on opens it.
pub fn keys(app: &mut App, ui: &Ui) {
    let Some(name) = crate::visual_focus::focused(app, ui.ctx()) else {
        return;
    };
    if !crate::focus::visual_of(app, &name).is_some_and(opens)
        || !ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
    {
        return;
    }
    if let Some(page) = app.page_names().get(app.active_page()).map(|p| p.0.clone()) {
        crate::focus::enter(app, &page, &name, false);
    }
}

/// Closes the visual: the page again, where it was read.
pub fn close(app: &mut App) {
    crate::focus::exit(app);
    app.cmd.visual = None;
}

/// Each frame, before the window is drawn: the visual opened or closed since, and the browser's back.
pub fn follow(app: &mut App, ctx: &Context) {
    swiped(app, ctx);
    let on = shown(app, ctx);
    let now = crate::focus::current(app)
        .filter(|_| on)
        .map(|f| (f.page, f.visual));
    if now != app.phone.open.of {
        let held = app.phone.open.held;
        let from = app.phone.open.from.take();
        app.phone.open = Open {
            from,
            since: now.is_some().then(|| ctx.input(|i| i.time)),
            ground: now.as_ref().and_then(|(_, name)| stood_on(app, name)),
            title: now
                .as_ref()
                .and_then(|(_, name)| crate::mobile::title_over(app, name)),
            of: now,
            held,
            ..Open::default()
        };
    }
    let free = app.popup.is_none() && !app.keyboard.in_dialog() && !egui::Popup::is_any_open(ctx);
    if on && free && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        crate::focus_table::leave(app, ctx);
        close(app);
    }
    if !on {
        app.phone.open.room = None;
    }
    // (a sheet is over the page as a visual is)
    let sheet = crate::phone_sheet::shown(app).is_some();
    let home = crate::phone_home::holds(app, ctx);
    let Some(back) = &app.shell.back else { return };
    let pressed = (back.pressed)();
    if pressed {
        app.phone.open.held = false;
    }
    if pressed && sheet {
        crate::phone_sheet::close(app);
        return;
    }
    let shown = on;
    if pressed && !shown && home {
        crate::phone_home::back(app, ctx);
        return;
    }
    let on = on || sheet || home;
    if pressed && shown {
        app.phone.open.closing = true;
        close(app);
    } else if app.phone.open.held != on && !(on && app.phone.open.closing) {
        (back.hold)(on);
        app.phone.open.held = on;
    }
}

/// The colour the page draws under visual `name`.
fn stood_on(app: &mut App, name: &str) -> Option<Color32> {
    let faces = app.faces.shared();
    let page = app.active_page();
    let fonts = app
        .phone
        .fonts
        .get_or_insert_with(|| crate::pages::font_book_with(faces));
    let l = app.loaded.as_ref()?;
    let c = crate::recompose::ground_of(&l.snap, page, name, l.assets.as_ref(), fonts)?;
    Color32::from_hex(&c).ok()
}

// ----- around the drawing -----

/// The colours of the report behind the visual, and of a text on them.
pub(crate) fn ground(app: &App) -> (Color32, Color32) {
    let hex = |v: Option<&Value>| Color32::from_hex(v?.as_str()?).ok();
    let snap = app.loaded.as_ref().map(|l| &l.snap);
    let page = app.active_page();
    let visual = app.phone.open.of.as_ref().and_then(|(_, v)| {
        let b = crate::focus::visual_of(app, v)?.pointer("/format/background")?;
        let clear = b.get("transparency").and_then(Value::as_f64).unwrap_or(0.0) > 5.0;
        (b.get("show").and_then(Value::as_bool) == Some(true) && !clear).then_some(b.get("color"))?
    });
    let at = |p: &str| snap.and_then(|s| s.pointer(p));
    let bg = if app.prefs.report_contrast {
        Color32::BLACK
    } else {
        hex(visual)
            .or(app.phone.open.ground)
            .or_else(|| hex(at(&format!("/report/pages/{page}/background"))))
            .or_else(|| hex(at("/report/theme/background")))
            .unwrap_or(Color32::WHITE)
    };
    let own = hex(at("/report/theme/foreground")).unwrap_or(Color32::BLACK);
    let text = [own, Color32::BLACK, Color32::WHITE]
        .into_iter()
        .find(|c| theme::contrast(*c, bg) >= 7.0)
        .or_else(|| {
            [Color32::BLACK, Color32::WHITE]
                .into_iter()
                .max_by(|a, b| theme::contrast(*a, bg).total_cmp(&theme::contrast(*b, bg)))
        })
        .unwrap_or(Color32::BLACK);
    (bg, text)
}

/// The title of the visual open.
fn title(app: &App) -> String {
    if let Some(t) = &app.phone.open.title {
        return t.clone();
    }
    let Some((_, name)) = &app.phone.open.of else {
        return String::new();
    };
    let Some(v) = crate::focus::visual_of(app, name) else {
        return String::new();
    };
    ["title", "auto_title"]
        .iter()
        .filter_map(|k| v.get(*k).and_then(Value::as_str))
        .find(|t| !t.trim().is_empty())
        .map(str::to_string)
        .or_else(|| {
            let ty = v.get("type").and_then(Value::as_str)?;
            Some(crate::panes::type_label(ty, app.lang).unwrap_or(ty).to_string())
        })
        .unwrap_or_default()
}

/// The bar over the visual, in place of the reader's: back, its title, its data as a table and its menu.
pub fn bar(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let table = crate::focus::current(app).is_some_and(|f| f.table);
    let of = app.phone.open.of.clone();
    let r = egui::Panel::top("bicraft-phone-visual")
        .exact_size(BAR_H)
        .frame(
            egui::Frame::NONE
                .fill(t.chrome)
                .inner_margin(egui::Margin::symmetric(4, 0)),
        )
        .show(ui, |ui| {
            crate::phone::thumbs(ui);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let label = l.t("Back to report", "Retour au rapport");
                if widgets::icon_toggle(ui, Icon::Back, label, true, false).clicked() {
                    close(app);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let Some((page, visual)) = of else { return };
                    let sel = VisualSel {
                        page: page.clone(),
                        visual: visual.clone(),
                    };
                    crate::menus::more_options(app, ui, l, &sel);
                    if !is_table(app, &visual) {
                        let label = l.t("Show as a table", "Afficher sous forme de tableau");
                        let r = widgets::icon_toggle(ui, Icon::Table, label, true, table);
                        widgets::switches(&r, table);
                        if r.clicked() {
                            app.interact(json!({"action": "show_table", "page": page, "visual": visual,
                                                "on": !table}));
                        }
                    }
                    // (no line at the foot: the drawing keeps its place whatever is said)
                    crate::phone::happens(app, ui);
                    let room = ui.available_width() - 8.0;
                    let words = RichText::new(title(app)).font(theme::bold(16.0)).color(t.text);
                    ui.allocate_ui_with_layout(
                        vec2(room.max(0.0), ui.available_height()),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_min_width(room.max(0.0));
                            ui.add_space(4.0);
                            ui.add(egui::Label::new(words).truncate());
                        },
                    );
                });
            });
        });
    crate::keyboard::section(app, ui, Section::Ribbon, r.response.rect);
}

/// Whether visual `name` is itself a table of figures, or a figure alone: nothing to read along it.
fn is_table(app: &App, name: &str) -> bool {
    let ty = crate::focus::visual_of(app, name)
        .and_then(|v| v.get("type"))
        .and_then(Value::as_str);
    matches!(
        ty,
        Some("tableEx" | "pivotTable" | "bicraftMatrix" | "multiRowCard")
    )
}

/// What stands around the drawing: the value over it (beside it, on a phone on its side) and the drill
/// icons under it. Leaves the drawing's room in `ui`.
pub fn around(app: &mut App, ui: &mut Ui) {
    let lying = crate::phone::frame(app, ui.ctx()) == Some(Frame::Lying);
    let Some((_, visual)) = app.phone.open.of.clone() else {
        return;
    };
    let (bg, _) = ground(app);
    ui.painter().rect_filled(ui.available_rect_before_wrap(), 0.0, bg);
    let frame = egui::Frame::NONE
        .fill(bg)
        .inner_margin(egui::Margin::symmetric(16, 6));
    let read = read_or_first(app);
    if let Some(read) = read {
        if lying {
            egui::Panel::left("bicraft-phone-value")
                .exact_size(VALUE_W)
                .resizable(false)
                .show_separator_line(false)
                .frame(frame)
                .show(ui, |ui| value(app, ui, &read, OTHERS));
        } else {
            egui::Panel::top("bicraft-phone-value")
                .exact_size(VALUE_H)
                .show_separator_line(false)
                .frame(frame)
                .show(ui, |ui| value(app, ui, &read, 1));
        }
    }
    let drills = crate::focus::visual_of(app, &visual)
        .and_then(|v| v.get("drill"))
        .is_some_and(Value::is_object);
    if drills && !crate::menus::header_hidden(app) {
        let t = Tokens::of(app.prefs.theme);
        egui::Panel::bottom("bicraft-phone-drill")
            .exact_size(THUMB + 4.0)
            .show_separator_line(false)
            .frame(egui::Frame::NONE.fill(t.chrome))
            .show(ui, |ui| crate::drill::thumbs(app, ui, &visual));
    }
    let size = ui.available_size();
    app.phone.open.room = Some((
        f64::from((size.x / ZOOM).floor().max(40.0)),
        f64::from((size.y / ZOOM).floor().max(40.0)),
    ));
}

/// The value read, in large, with what else is there.
fn value(app: &App, ui: &mut Ui, read: &Read, others: usize) {
    let (_, color) = ground(app);
    ui.spacing_mut().item_spacing.y = 1.0;
    // a visual read from the right has its value there
    let rtl = app.phone.open.of.as_ref().is_some_and(|(_, v)| app.reads_rtl(v));
    let side = if rtl { egui::Align::Max } else { egui::Align::Min };
    ui.with_layout(egui::Layout::top_down(side), |ui| {
        value_lines(ui, read, others, color, change(app, read));
    });
}

fn value_lines(ui: &mut Ui, read: &Read, others: usize, color: Color32, change: Option<String>) {
    // (the narrow spaces of a number are as wide as a letter in the window's faces)
    let plain = |t: &str| t.replace(['\u{202f}', '\u{a0}'], " ");
    let line = |ui: &mut Ui, text: String, size: f32| {
        let text = plain(&text);
        let words = egui::Label::new(RichText::new(text).font(theme::font(size)).color(color));
        // (beside the drawing there is room for a second line, and no figure is cut)
        ui.add(if others > 1 {
            words.wrap()
        } else {
            words.truncate()
        })
    };
    let head = [read.head.as_str(), read.name.as_str()]
        .into_iter()
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    line(ui, head.clone(), 16.0);
    let large = egui::FontId::new(40.0, crate::fonts::light());
    ui.add(egui::Label::new(RichText::new(plain(&read.value)).font(large).color(color)).truncate());
    let mut said = format!("{head}: {}", read.value);
    let n = others.max(1);
    for (k, (name, v)) in read.others.iter().take(n).enumerate() {
        let text = match change.as_ref().filter(|_| k == 0) {
            Some(c) if others > 1 => {
                said.push_str(&format!(". {c}"));
                line(ui, c.clone(), 16.0);
                format!("{name}\n{v}")
            }
            Some(c) => format!("{c} · {v} {name}"),
            // (a line of its own: a figure is not broken in two)
            None if others > 1 => format!("{name}\n{v}"),
            None => format!("{v} {name}"),
        };
        said.push_str(&format!(". {text}"));
        line(ui, text, 16.0);
    }
    crate::keyboard::say(ui, &said);
}

/// The change from the second value to the first, when the second is the same measure of an earlier
/// period: its expression asks the first one at another time. Both are the visual's own figures.
fn change(app: &App, read: &Read) -> Option<String> {
    let (other, _) = read.others.first()?;
    let at = read.stop?;
    let snap = &app.loaded.as_ref()?.snap;
    let name = |label: &str, v: &Value| -> Option<String> {
        let f = v.get("fields")?.as_array()?.iter().find(|f| {
            ["label", "display_name", "name"]
                .iter()
                .any(|k| f.get(*k).and_then(Value::as_str) == Some(label))
        })?;
        (f.get("kind")?.as_str()? == "measure").then(|| f.get("name")?.as_str().map(str::to_string))?
    };
    let v = crate::focus::visual_of(app, &app.phone.open.of.as_ref()?.1)?;
    let (now, then) = (name(&read.name, v)?, name(other, v)?);
    let tables = snap.pointer("/model/tables")?.as_array()?;
    let expression = tables
        .iter()
        .filter_map(|t| t.get("measures")?.as_array())
        .flatten()
        .find(|m| m.get("name").and_then(Value::as_str) == Some(then.as_str()))?
        .get("expression")?
        .as_str()?
        .to_ascii_uppercase();
    let earlier = [
        "SAMEPERIODLASTYEAR",
        "DATEADD",
        "PARALLELPERIOD",
        "PREVIOUSYEAR",
        "PREVIOUSQUARTER",
        "PREVIOUSMONTH",
        "PREVIOUSDAY",
    ]
    .iter()
    .any(|f| expression.contains(f));
    if !earlier || !expression.contains(&format!("[{}]", now.to_ascii_uppercase())) {
        return None;
    }
    let columns = v.pointer("/data/columns")?.as_array()?;
    let place = |label: &str| {
        columns
            .iter()
            .position(|c| c.get("name").and_then(Value::as_str) == Some(label))
    };
    let rows = v.pointer("/data/rows")?.as_array()?;
    let row = rows.get(at)?.as_array()?;
    let of = |label: &str, field: &str| row.get(place(label).or_else(|| place(field))?)?.as_f64();
    let (a, b) = (of(&read.name, &now)?, of(other, &then)?);
    let part = (a - b) / b.abs();
    if !part.is_finite() {
        return None;
    }
    let loc = bicraft_locale::Locale::get(app.lang.tag());
    let words = bicraft_locale::display::percent(part.abs(), 1, 1, loc);
    // the arrow says the way without a colour
    Some(format!("{} {words}", if part < 0.0 { "▼" } else { "▲" }))
}

// ----- what a finger reads -----

/// Whether the categories of a visual of type `ty` go down (bars), across (columns), or neither.
fn along(ty: &str) -> Option<bool> {
    let t = ty.to_ascii_lowercase();
    if t.contains("barchart") || t == "funnel" || t == "bicraftbullet" || t == "bicraftdumbbell" {
        Some(true)
    } else if t.contains("column")
        || t.contains("waterfall")
        || t.contains("ribbon")
        || t.contains("histogram")
    {
        Some(false)
    } else {
        None
    }
}

/// The tooltip `rows` of a mark, `head` over them, as a value: the rows of `columns` say where it is.
fn read_rows(head: Option<&str>, rows: &[(String, String)], columns: &[&str]) -> Option<Read> {
    let most = rows.len().saturating_sub(1);
    let named = rows
        .iter()
        .take(most)
        .take_while(|(k, _)| columns.contains(&k.as_str()))
        .count();
    // (a name for this visual only is not its column's: the places come first all the same)
    let (place, values) = rows.split_at(named.max(columns.len()).min(most));
    // words are no figure to say in large
    if !values.first()?.1.chars().any(char::is_numeric) {
        return None;
    }
    let (name, value) = values.first()?.clone();
    let head = head
        .into_iter()
        .chain(place.iter().map(|(_, v)| v.as_str()))
        .collect::<Vec<_>>()
        .join(" · ");
    Some(Read {
        head,
        name,
        value,
        others: values.iter().skip(1).cloned().collect(),
        stop: None,
        mark: None,
    })
}

fn plots<'a>(img: &'a PageImage, visual: &'a str) -> impl Iterator<Item = &'a Plot> {
    img.plots
        .iter()
        .filter(move |p| p.visual == visual && !p.stops.is_empty())
}

fn at_stop(p: &Plot, k: usize) -> Option<Read> {
    let s = p.stops.get(k)?;
    let mut r = read_rows(s.head.as_deref(), &s.rows, &[])?;
    r.stop = Some(k);
    Some(r)
}

/// The names of the columns that say where a mark of `v` is.
fn place_columns(v: &Value) -> Vec<&str> {
    v.pointer("/data/columns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|c| c.get("kind").and_then(Value::as_str) == Some("column"))
        .filter(|c| {
            let role = c.get("role").and_then(Value::as_str).unwrap_or("");
            !["Tooltips", "Rows", "SmallMultiples"].contains(&role)
        })
        .filter_map(|c| c.get("name")?.as_str())
        .collect()
}

fn of_mark(h: &Hit, v: &Value) -> Option<Read> {
    let mut r = read_rows(h.tip_head.as_deref(), &h.tip, &place_columns(v))?;
    r.mark = Some(h.shape.bounds());
    Some(r)
}

fn marks<'a>(img: &'a PageImage, visual: &'a str) -> impl Iterator<Item = &'a Hit> {
    img.hits
        .iter()
        .filter(move |h| h.visual == visual && !h.tip.is_empty() && h.cell.is_none())
}

/// What visual `v` (`name`) says at `at` (report pixels), wherever the finger is along it.
pub(crate) fn read_at(img: &PageImage, name: &str, v: &Value, at: Pos2) -> Option<Read> {
    let far = |p: &Plot| {
        let (x, y, w, h) = p.area;
        let r = Rect::from_min_size(pos2(x, y), vec2(w, h));
        r.distance_to_pos(at)
    };
    if let Some(p) = plots(img, name).min_by(|a, b| far(a).total_cmp(&far(b))) {
        return at_stop(p, p.nearest(at.x)?);
    }
    let down = along(v.get("type").and_then(Value::as_str).unwrap_or(""));
    let far = |h: &Hit| {
        let (x, y, w, hh) = h.shape.bounds();
        let gap = |p: f32, from: f32, size: f32| (from - p).max(p - from - size).max(0.0);
        let first = match down {
            Some(true) => gap(at.y, y, hh),
            Some(false) => gap(at.x, x, w),
            None => 0.0,
        };
        (first, h.shape.distance(at.x, at.y))
    };
    let h = marks(img, name).min_by(|a, b| {
        let (a, b) = (far(a), far(b));
        a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
    })?;
    of_mark(h, v)
}

/// What is read before a finger comes: the last value of a line, the first mark of the others.
fn read_or_first(app: &App) -> Option<Read> {
    if app.phone.open.read.is_some() {
        return app.phone.open.read.clone();
    }
    let (_, name) = app.phone.open.of.as_ref()?;
    let v = crate::focus::visual_of(app, name)?;
    if is_table(app, name) || !reads(v) {
        return None;
    }
    // (its own drawing, not the page's that stands in for it)
    let (key, img) = app.shown.as_ref()?;
    let img = img
        .as_ref()
        .ok()
        .filter(|_| key.view == crate::focus::view_key(app).unwrap_or(0));
    let Some(img) = img else {
        // the room of the value is kept from the first frame on
        return reads(v).then(Read::default);
    };
    if let Some(p) = plots(img, name).next() {
        // (the last where every line that ends there has one)
        let most = p.stops.iter().map(|s| s.rows.len()).max()?;
        return at_stop(p, p.stops.iter().rposition(|s| s.rows.len() == most)?);
    }
    let h = marks(img, name).next()?;
    of_mark(h, v)
}

/// Whether a visual has marks to read.
fn reads(v: &Value) -> bool {
    let ty = v.get("type").and_then(Value::as_str).unwrap_or("");
    let kinds: Vec<&str> = v
        .pointer("/data/columns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| c.get("kind")?.as_str())
        .collect();
    !matches!(ty, "card" | "cardVisual" | "kpi" | "gauge" | "bicraftCard")
        && kinds.contains(&"column")
        && kinds.iter().any(|k| *k != "column")
}

/// The finger on the visual drawn at `rect`: slid along it, it reads; from the edge, it closes.
pub fn finger(app: &mut App, ui: &Ui, resp: &Response, rect: Rect, zoom: f32) {
    if !shown(app, ui.ctx()) {
        return;
    }
    let Some((_, name)) = app.phone.open.of.clone() else {
        return;
    };
    let (down, at, moved) = ui.input(|i| {
        (
            i.pointer.primary_down(),
            i.pointer.latest_pos(),
            i.pointer.delta() != Vec2::ZERO,
        )
    });
    let on = resp.is_pointer_button_down_on() || (resp.hovered() && moved);
    let taken = app.phone.taken() || app.phone.open.swipe.is_some();
    if on
        && !taken
        && let Some(p) = at
        && let Some((_, Ok(img))) = &app.shown
        && let Some(v) = crate::focus::visual_of(app, &name)
        && !is_table(app, &name)
    {
        let read = read_at(img, &name, v, ((p - rect.min) / zoom.max(1e-3)).to_pos2());
        if read.is_some() && read != app.phone.open.read {
            app.phone.open.read = read;
            // the value over the drawing is already laid out: it is said at the next frame
            ui.ctx().request_repaint();
        }
    }
    if !down {
        app.phone.open.swipe = None;
    }
    // where it reads stays marked, the finger gone or not
    if let Some((x, y, w, h)) = app.phone.open.read.as_ref().and_then(|r| r.mark) {
        let at = Rect::from_min_size(rect.min + vec2(x, y) * zoom, vec2(w, h) * zoom).expand(2.0);
        let line = egui::Stroke::new(1.5, ground(app).1);
        ui.painter()
            .rect_stroke(at, egui::CornerRadius::same(3), line, egui::StrokeKind::Outside);
    }
    if !on
        && let Some(k) = app.phone.open.read.as_ref().and_then(|r| r.stop)
        && let Some((_, Ok(img))) = &app.shown
        && let Some(p) = plots(img, &name).next()
        && let Some(s) = p.stops.get(k)
    {
        crate::data_tip::guide(ui, rect, zoom, Some((p, s)));
    }
}

/// A swipe from the edge the page came from closes the visual, wherever on the screen it is.
fn swiped(app: &mut App, ctx: &Context) {
    if !shown(app, ctx) {
        return;
    }
    let room = ctx.content_rect();
    let (pressed, released, at) = ctx.input(|i| {
        (
            i.pointer.primary_pressed() && i.any_touches(),
            i.pointer.primary_released(),
            i.pointer.latest_pos(),
        )
    });
    let Some(p) = at else { return };
    if pressed {
        app.phone.open.swipe = (p.x - room.min.x <= EDGE && p.y > room.min.y + BAR_H).then_some(p);
    }
    if released && let Some(from) = app.phone.open.swipe.take() {
        let by = p - from;
        if by.x >= AWAY && by.x > 1.5 * by.y.abs() {
            close(app);
        }
    }
}

// ----- the drawing -----

/// The visual, `size` report pixels, in the room [`around`] left; it unfolds from its place on the page.
pub fn page(app: &mut App, ui: &mut Ui, draw: impl FnOnce(&mut App, &mut Ui, f32)) {
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    let all = ui.available_rect_before_wrap();
    let since = app.phone.open.since;
    let still = app.shell.less_motion.as_ref().is_none_or(|less| less());
    let now = ui.input(|i| i.time);
    let part = since.map_or(1.0, |t| ((now - t) / OPENS).clamp(0.0, 1.0)) as f32;
    if let Some(from) = app.phone.open.from.filter(|_| part < 1.0 && !still) {
        let eased = 1.0 - (1.0 - part).powi(3);
        let clip = Rect::from_min_max(from.min.lerp(all.min, eased), from.max.lerp(all.max, eased));
        ui.set_clip_rect(ui.clip_rect().intersect(clip));
        ui.ctx().request_repaint();
    } else {
        app.phone.open.since = None;
        app.phone.open.from = None;
    }
    ui.allocate_ui_with_layout(all.size(), egui::Layout::top_down(egui::Align::Min), |ui| {
        draw(app, ui, ZOOM);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_is_read_as_its_place_then_its_figure() {
        let rows = |r: &[(&str, &str)]| -> Vec<(String, String)> {
            r.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
        };
        // a column renamed in the visual, with a legend
        let tip = rows(&[
            ("When", "Jan"),
            ("Fund", "Mail"),
            ("Amount", "€4"),
            ("Goal", "€5"),
        ]);
        let r = read_rows(None, &tip, &["Month", "Fund"]).unwrap();
        assert_eq!(
            (r.head.as_str(), r.name.as_str(), r.value.as_str()),
            ("Jan · Mail", "Amount", "€4")
        );
        assert_eq!(r.others, [("Goal".to_string(), "€5".to_string())]);
        // words are no figure
        let tip = rows(&[("Project", "Portal"), ("Status", "On track")]);
        assert_eq!(read_rows(None, &tip, &["Project"]), None);
        assert_eq!(read_rows(Some("Jan"), &[], &[]), None);
    }
}
