//! The report shown, in words, for a reading view whose window gives screen readers no
//! accessibility tree: the browser's, where eframe drops the one egui builds. The browser shell
//! (`apps/bicraft-web`) keeps a visually hidden HTML copy of this outline beside the canvas:
//! the page's name, its visuals in keyboard order with their names, alt texts, texts and values,
//! and the window's message in a live region (docs/dev/interface.md, "Screen readers in the browser"). It says what the
//! page draws and no more, and what a reader can do there in words too ([`Operable`]: the page
//! tabs, the items of a slicer, a visual's data points and levels; [`Entry`]: a range, a date or a
//! text to type), which the shell gives back to [`operate`]: nothing once the reader's access has
//! ended. Long lists are read [`MAX_ROWS`] at a time, on to their end ([`Places`]).
//! Role: describe report accessibility

use std::collections::HashMap;
use std::sync::Arc;

use bicraft_render::FontBook;
use bicraft_render::hits::HitAction;
use bicraft_render::words::{Choice, TextTable, Window, text_tables};
use serde_json::{Value, json};

use crate::App;
use crate::app::Popup;
use crate::i18n::Lang;

/// Most visuals described on a page, and most rows, items or data points of each one at a time.
const MAX_VISUALS: usize = 200;
const MAX_ROWS: usize = 50;
/// Most characters of a text box, and of a text typed.
const MAX_TEXT: usize = 5_000;
const MAX_TYPED: usize = 1_000;

/// The page shown, in words.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outline {
    /// The language of the app's words (`en`, `fr`).
    pub lang: &'static str,
    /// "Report page: Overview", or the sentence that the access has ended.
    pub title: String,
    /// The page tabs, when the view shows them and there is more than one page.
    pub pages: Vec<Operable>,
    /// What the page tabs are called.
    pub pages_label: &'static str,
    /// What a visual's data points are called.
    pub points_label: &'static str,
    pub visuals: Vec<Described>,
    /// What the live region says: the window's error, or that the access has ended.
    pub message: String,
}

/// Something the reader can do from the words: a control with a name, whether it is on, and the
/// reader action it sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Operable {
    /// Names the control from one outline to the next, so the focus finds it again.
    pub key: String,
    pub label: String,
    pub on: bool,
    pub action: Value,
}

/// Item `c` of slicer `visual`: its choice, and of an item with others under it, what opens or closes it.
fn slicer_item(l: Lang, page: &str, visual: &str, c: Choice) -> Vec<Operable> {
    let Some(n) = c.node else {
        return vec![Operable {
            key: format!("item/{visual}/{}", c.value),
            label: c.label,
            on: c.on,
            action: json!({"action": "slicer_toggle", "page": page, "visual": visual,
                           "value": c.value, "ctrl": true}),
        }];
    };
    let path = json!(n.path);
    let mut action =
        json!({"action": "slicer_toggle", "page": page, "visual": visual, "path": path, "ctrl": true});
    if let Some(o) = action.as_object_mut() {
        o.extend(n.told());
    }
    let arrow = n.open.map(|open| Operable {
        key: format!("open/{visual}/{path}"),
        label: crate::slicer_items::arrow_words(l, open, &c.label),
        on: open,
        action: json!({"action": "slicer_open", "page": page, "visual": visual, "path": path, "open": !open}),
    });
    let item = Operable {
        key: format!("item/{visual}/{path}"),
        label: c.label,
        on: c.on,
        action,
    };
    std::iter::once(item).chain(arrow).collect()
}

/// One visual, in words.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Described {
    /// Its accessible name (its title and its type).
    pub label: String,
    pub alt: Option<String>,
    /// A text box's text.
    pub text: Option<String>,
    pub values: Option<TextTable>,
    /// A slicer's items (in place of its `values`), and whether only one can be picked.
    pub items: Vec<Operable>,
    pub single: bool,
    /// "The first 50 of 1,200 rows", when `values` or `items` was cut.
    pub cut: Option<String>,
    /// The way to the rows or items after those given, and before them.
    pub more: Vec<Operable>,
    /// Its data points, on when they are selected; which ones they are when there are more, and
    /// the way to the others.
    pub points: Vec<Operable>,
    pub points_cut: Option<String>,
    pub points_more: Vec<Operable>,
    /// Its levels: drill up, down, expand, drill through.
    pub levels: Vec<Operable>,
    /// What a slicer takes typed.
    pub entry: Option<Entry>,
}

/// A slicer whose filter is typed: a range, dates, a relative date or a text.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub key: String,
    pub fields: Vec<Field>,
    pub apply: &'static str,
    pub clear: Operable,
    /// The popup a click on the drawing opens.
    spec: Value,
}

// (the spec's numbers come from a JSON text: none is NaN)
impl Eq for Entry {}

/// One box of an [`Entry`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub key: String,
    pub label: &'static str,
    pub kind: FieldKind,
    /// What it holds now.
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldKind {
    Number,
    /// `YYYY-MM-DD`.
    Date,
    Text,
    /// One of these: each value and its words.
    Choice(Vec<(&'static str, &'static str)>),
}

impl Entry {
    /// The reader action that applies what was typed, a text per field, in their order.
    pub fn action(&self, typed: &[String]) -> Value {
        let mut p = Popup::new(self.spec.clone(), egui::Pos2::ZERO);
        let at = |i: usize| -> String {
            let t = typed.get(i).map(String::as_str).unwrap_or_default();
            t.chars().take(MAX_TYPED).collect()
        };
        match kind_of(&self.spec) {
            "range" => {
                (p.from, p.to) = (at(0), at(1));
                p.range_action()
            }
            "relative" => {
                (p.range, p.duration, p.period) = (at(0), at(1), at(2));
                p.relative_action()
            }
            // checked against the parameter's ends and steps where it is applied ([`operate`])
            "slider" => p.action(SET_VALUE, json!({"text": at(0)})),
            _ => p.action("slicer_text", json!({"text": at(0)})),
        }
    }
}

/// Where the reader of the words read on to: the first row (or item) and the first data point
/// given of each visual, by its name. View state of the window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Places {
    rows: HashMap<String, usize>,
    points: HashMap<String, usize>,
}

/// The action of a control that reads on, which [`operate`] keeps for itself.
const READ_ON: &str = "words_read_on";
/// The action that gives a parameter's slider the value typed, kept for itself too.
const SET_VALUE: &str = "words_set_value";

/// What an outline is made from: made again only when one of these changes.
#[derive(Clone)]
struct Source {
    snap: Option<Arc<Value>>,
    page: usize,
    lang: Lang,
    ended: bool,
    reading: bool,
    message: Option<String>,
    /// The drawing its data points and slicers are read from: its snapshot, its page and the
    /// windows of rows in it, and where its visuals are scrolled to.
    drawn: Option<(u64, usize, u64, u64)>,
    /// The visuals whose rows past the snapshot's were refused.
    refused: usize,
    places: Places,
    /// The home of a phone.
    home: Option<(Vec<crate::phone_home::Report>, String, Vec<crate::prefs::Recent>)>,
}

impl Source {
    fn of(app: &App) -> Source {
        Source {
            snap: app.loaded.as_ref().map(|l| Arc::clone(&l.snap)),
            page: app.active_page(),
            lang: app.lang,
            ended: app.ended,
            reading: app.chrome.reading(),
            message: message(app),
            drawn: app.shown.as_ref().map(|(k, _)| (k.seq, k.page, k.rows, k.scroll)),
            refused: app.rows.refusals(),
            places: app.words.clone(),
            home: crate::phone_home::state(app),
        }
    }

    fn same(&self, o: &Source) -> bool {
        let snap = match (&self.snap, &o.snap) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        snap && self.page == o.page
            && self.lang == o.lang
            && self.ended == o.ended
            && self.reading == o.reading
            && self.message == o.message
            && self.drawn == o.drawn
            && self.refused == o.refused
            && self.places == o.places
            && self.home == o.home
    }
}

/// The window's message: what the loop of the pages says ([`crate::play`]), else what went wrong, else what became of
/// a frame's last export.
fn message(app: &App) -> Option<String> {
    let said = || crate::reading::frame_said(app).map(str::to_string);
    crate::play::message(app)
        .or_else(|| app.error.clone())
        .or_else(said)
}

/// Follows the window: gives its outline each time it changes.
#[derive(Default)]
pub struct Follower {
    last: Option<Source>,
    fonts: Option<FontBook>,
}

impl Follower {
    /// The outline of what the window shows, when it is not the one given last.
    pub fn changed(&mut self, app: &App) -> Option<Outline> {
        let now = Source::of(app);
        if self.last.as_ref().is_some_and(|l| l.same(&now)) {
            return None;
        }
        self.last = Some(now);
        let fonts = self
            .fonts
            .get_or_insert_with(|| crate::pages::font_book_with(app.faces.shared()));
        Some(outline(app, fonts))
    }
}

/// The page shown in a reading view (`crate::reading`), in words; empty in the editing app.
pub fn outline(app: &App, fonts: &FontBook) -> Outline {
    let l = app.lang;
    let mut out = Outline {
        lang: l.t("en", "fr"),
        pages_label: l.t("Report pages", "Pages du rapport"),
        points_label: l.t("Data points", "Points de données"),
        ..Outline::default()
    };
    if app.ended {
        let (title, what) = crate::reading::ended_words(l);
        out.title = title.to_string();
        out.message = format!("{title}. {what}");
        return out;
    }
    if !app.chrome.reading() {
        return out;
    }
    out.message = message(app).unwrap_or_default();
    if crate::phone_home::outline(app, &mut out) {
        return out;
    }
    let Some(loaded) = &app.loaded else {
        return out;
    };
    out.title = crate::visual_focus::page_label(app);
    let page = app.active_page();
    // a window that takes no click (following someone's view) offers none
    let acts = !app.shell.view_only;
    let tabs = !matches!(app.chrome, crate::reading::Chrome::Report { tabs: false, .. });
    let listed = crate::page_tabs::tab_pages(&loaded.snap);
    let shown_page = listed.get(page).map(|p| p.name.clone()).unwrap_or_default();
    if acts && tabs {
        out.pages = listed
            .iter()
            .enumerate()
            .filter(|(i, p)| !p.hidden || *i == page)
            .map(|(i, p)| Operable {
                key: format!("page/{}", p.name),
                label: p.label.clone(),
                on: i == page,
                action: json!({"action": "page", "page": p.name}),
            })
            .collect();
        if out.pages.len() < 2 {
            out.pages.clear();
        }
        out.pages.extend(crate::phone_home::way(app));
    }
    let windows: HashMap<String, Window> = app
        .words
        .rows
        .iter()
        .filter(|(v, from)| holds(&loaded.snap, page, v, **from))
        .map(|(v, from)| {
            let w = Window {
                from: *from,
                data: app.rows.window_with(v, *from),
            };
            (v.clone(), w)
        })
        .collect();
    let mut tables = text_tables(&loaded.snap, page, fonts, None, MAX_ROWS, &windows);
    let (_, stops) = crate::visual_focus::order_drawn(app).unwrap_or_default();
    for s in stops.into_iter().take(MAX_VISUALS) {
        let v = visual(&loaded.snap, page, &s.name);
        let mut values = tables.remove(&s.name);
        let choices = values.as_mut().and_then(|t| t.choices.take()).filter(|_| acts);
        let single = choices.as_ref().is_some_and(|c| c.single);
        let a_slicer = choices.is_some();
        let items: Vec<Operable> = choices
            .into_iter()
            .flat_map(|c| c.items)
            .flat_map(|c| slicer_item(l, &shown_page, &s.name, c))
            .collect();
        let mut d = Described {
            label: s.label,
            alt: match (s.alt, s.note) {
                (Some(alt), Some(note)) => Some(format!("{alt}. {note}")),
                (alt, note) => alt.or(note),
            },
            text: v.and_then(text_of),
            single,
            ..Described::default()
        };
        if let Some(t) = &values {
            let reach = if v.is_some_and(|v| by_rows(v) && bicraft_render::further::further(v).is_some()) {
                t.total
            } else {
                // a chart's rows past the snapshot's are read by category, not by row
                v.and_then(|v| v.pointer("/data/rows")?.as_array())
                    .map_or(0, Vec::len)
                    .min(t.total)
            };
            d.cut = match app.rows.refused(&s.name) {
                Some(why) if t.from > 0 && t.rows.is_empty() => Some(crate::tr!(
                    l,
                    "The rows could not be read: {why}",
                    "Les lignes n'ont pas pu être lues : {why}",
                    why
                )),
                _ => cut(l, t),
            };
            if acts {
                d.more = read_on(l, "rows", &s.name, t.from, reach);
            }
        }
        if acts && drawn(app, page) {
            let kept = crate::point_keys::targets(app, &s.name);
            let mut by_row = Vec::new();
            // a row of a table is one data point, whichever of its cells is used
            let all: &[crate::point_keys::Target] =
                if v.and_then(|v| v.get("type")).and_then(Value::as_str) == Some("tableEx") {
                    by_row.extend_from_slice(&kept);
                    one_a_row(&mut by_row);
                    &by_row
                } else {
                    &kept
                };
            let selected = v
                .and_then(|v| v.pointer("/interaction/selected/points")?.as_array())
                .map(Vec::as_slice)
                .unwrap_or_default();
            let from = place(&app.words.points, &s.name, all.len());
            let given = all.iter().enumerate().skip(from).take(MAX_ROWS);
            d.points = given.map(|(i, t)| point(l, &s.name, i, t, selected)).collect();
            if all.len() > MAX_ROWS {
                d.points_cut = Some(crate::tr!(
                    l,
                    "Data points {first} to {last} of {count}",
                    "Points de données {first} à {last} sur {count}",
                    first = from.saturating_add(1),
                    last = from.saturating_add(d.points.len()),
                    count = all.len()
                ));
            }
            d.points_more = read_on(l, "points", &s.name, from, all.len());
            // what the drawing has scrolled out of view (a list read by rows has its own way, `more`)
            if !v.is_some_and(by_rows) {
                let ways = crate::visual_scroll::ways(app, &s.name).into_iter();
                d.points_more
                    .extend(ways.map(|(key, label, further, to)| Operable {
                        key: format!("scroll/{key}/{further}"),
                        label,
                        on: false,
                        action: json!({"action": READ_ON, "what": "scroll", "visual": key, "from": to}),
                    }));
            }
            d.entry = entry(app, l, &s.name);
        }
        if acts {
            let rows = if drawn(app, page) {
                crate::drill::rows_worded(app, &s.name)
            } else {
                Vec::new()
            };
            d.levels = crate::drill::worded(app, &s.name)
                .into_iter()
                .chain(rows.into_iter().take(MAX_ROWS))
                .map(|(name, label, action)| Operable {
                    key: format!("level/{}/{name}", s.name),
                    label,
                    on: false,
                    action,
                })
                .collect();
        }
        d.values = values.filter(|_| !a_slicer);
        d.items = items;
        out.visuals.push(d);
    }
    out
}

/// Visual `name` of page `page`.
fn visual<'a>(snap: &'a Value, page: usize, name: &str) -> Option<&'a Value> {
    snap.pointer(&format!("/report/pages/{page}/visuals"))?
        .as_array()?
        .iter()
        .find(|v| v.get("name").and_then(Value::as_str) == Some(name))
}

/// Whether the result of visual `name` still has row `from`: a filter can have left fewer.
fn holds(snap: &Value, page: usize, name: &str, from: usize) -> bool {
    let Some(d) = visual(snap, page, name).and_then(|v| v.get("data")) else {
        return false;
    };
    let given = d.get("rows").and_then(Value::as_array).map_or(0, Vec::len);
    match d.get("total_rows").and_then(Value::as_u64) {
        Some(n) => usize::try_from(n).is_ok_and(|n| from < n.max(given)),
        None => from < given || d.get("total_rows_over").is_some_and(|n| !n.is_null()),
    }
}

/// Whether the drawing in the window is of page `page` (another page's names other visuals).
fn drawn(app: &App, page: usize) -> bool {
    app.shown.as_ref().is_some_and(|(k, _)| k.page == page)
}

/// Whether visual `v` reads its result further row by row (`crate::visual_rows`).
fn by_rows(v: &Value) -> bool {
    matches!(
        v.get("type").and_then(Value::as_str),
        Some("slicer" | "listSlicer" | "advancedSlicerVisual" | "tableEx" | "multiRowCard")
    )
}

/// Which rows of `t` are given, when it holds more; that they are being read, when none is yet.
fn cut(l: Lang, t: &TextTable) -> Option<String> {
    let shown = t.rows.len();
    let first = t.from.saturating_add(1);
    let last = t.from.saturating_add(shown);
    if t.from > 0 && shown == 0 {
        return Some(l.t("Reading the rows…", "Lecture des lignes…").to_string());
    }
    (t.from > 0 || t.total > shown).then(|| match (t.from, t.more) {
        (0, true) => crate::tr!(l, "The first {shown} rows", "Les {shown} premières lignes", shown),
        (0, false) => crate::tr!(
            l,
            "The first {shown} of {total} rows",
            "Les {shown} premières lignes sur {total}",
            shown,
            total = t.total
        ),
        (_, true) => crate::tr!(
            l,
            "Rows {first} to {last}",
            "Lignes {first} à {last}",
            first,
            last
        ),
        (_, false) => crate::tr!(
            l,
            "Rows {first} to {last} of {total}",
            "Lignes {first} à {last} sur {total}",
            first,
            last,
            total = t.total
        ),
    })
}

/// The first of `n` things given of visual `name`: where the reader read on to, while it is still
/// there.
fn place(places: &HashMap<String, usize>, name: &str, n: usize) -> usize {
    places.get(name).copied().filter(|from| *from < n).unwrap_or(0)
}

/// The controls that go to the next and the previous rows or data points (`what`) of visual
/// `name`, given from place `from` among `n`.
fn read_on(l: Lang, what: &str, name: &str, from: usize, n: usize) -> Vec<Operable> {
    let to = |way: &str, label: String, from: usize| Operable {
        key: format!("{way}/{what}/{name}"),
        label,
        on: false,
        action: json!({"action": READ_ON, "what": what, "visual": name, "from": from}),
    };
    let mut out = Vec::new();
    let next = from.saturating_add(MAX_ROWS);
    if next < n {
        let label = crate::tr!(
            l,
            "Next {n}",
            "{n} suivants",
            n = MAX_ROWS.min(n.saturating_sub(next))
        );
        out.push(to("next", label, next));
    }
    if from > 0 {
        let label = crate::tr!(l, "Previous {n}", "{n} précédents", n = MAX_ROWS.min(from));
        out.push(to("previous", label, from.saturating_sub(MAX_ROWS)));
    }
    out
}

/// Keeps one target for each data point of `all`, without the value of the cell it was on.
fn one_a_row(all: &mut Vec<crate::point_keys::Target>) {
    let mut seen = std::collections::HashSet::new();
    all.retain_mut(|t| {
        if t.action.get("measure").is_some()
            && let Some(a) = std::sync::Arc::make_mut(&mut t.action).as_object_mut()
        {
            a.remove("measure");
        }
        seen.insert(t.action.to_string())
    });
}

/// Data point `t` of visual `name`, its `i`-th; `selected`: the points selected there.
fn point(l: Lang, name: &str, i: usize, t: &crate::point_keys::Target, selected: &[Value]) -> Operable {
    let (label, action) = crate::point_keys::worded(t);
    let cells = |p: &Value| p.as_array().cloned().unwrap_or_default();
    let here = action.get("point").map(cells).unwrap_or_default();
    let same = |a: &Value, b: &Value| {
        a.get("c") == b.get("c")
            && match (a.get("v"), b.get("v")) {
                (Some(x), Some(y)) => x == y || (x.is_number() && x.as_f64() == y.as_f64()),
                _ => false,
            }
    };
    let on = selected
        .iter()
        .map(cells)
        .any(|p| !p.is_empty() && p.len() == here.len() && p.iter().all(|x| here.iter().any(|y| same(x, y))));
    let what = |k: &str| action.get(k).map(Value::to_string).unwrap_or_default();
    Operable {
        key: if action.get("point").is_some() {
            format!("point/{name}/{}/{}", what("point"), what("measure"))
        } else {
            // a mark of events
            format!("event/{name}/{label}")
        },
        label: if label.is_empty() {
            crate::tr!(
                l,
                "Data point {n}",
                "Point de données {n}",
                n = i.saturating_add(1)
            )
        } else {
            label
        },
        on,
        action,
    }
}

fn kind_of(spec: &Value) -> &str {
    spec.get("kind").and_then(Value::as_str).unwrap_or_default()
}

/// What slicer `name` takes typed, from the popup a click on its drawing opens.
fn entry(app: &App, l: Lang, name: &str) -> Option<Entry> {
    let (_, Ok(img)) = app.shown.as_ref()? else {
        return None;
    };
    let spec = img.hits.iter().find_map(|h| match &h.action {
        HitAction::Popup(s)
            if h.visual == name && matches!(kind_of(s), "range" | "relative" | "text" | "slider") =>
        {
            Some(s.clone())
        }
        _ => None,
    })?;
    let p = Popup::new(spec, egui::Pos2::ZERO);
    let field = |id: &str, label, kind, value: &str| Field {
        key: format!("field/{name}/{id}"),
        label,
        kind,
        value: value.to_string(),
    };
    let fields = match kind_of(&p.spec) {
        "range" => {
            let date = p.spec.get("is_date").and_then(Value::as_bool) == Some(true);
            let kind = if date { FieldKind::Date } else { FieldKind::Number };
            vec![
                field("from", l.t("From", "De##start of a range"), kind.clone(), &p.from),
                field("to", l.t("To", "À##end of a range"), kind, &p.to),
            ]
        }
        "slider" => {
            let now = p.spec.get("value").filter(|v| !v.is_null());
            vec![field(
                "value",
                l.t("Value", "Valeur"),
                FieldKind::Number,
                &now.map(Value::to_string).unwrap_or_default(),
            )]
        }
        "relative" => {
            let ranges = crate::app::RANGES.iter().map(|r| (*r, range(l, r))).collect();
            let periods = crate::app::PERIODS.iter().map(|p| (*p, period(l, p))).collect();
            vec![
                field(
                    "range",
                    l.t("Before or after today", "Avant ou après aujourd'hui"),
                    FieldKind::Choice(ranges),
                    &p.range,
                ),
                field(
                    "duration",
                    l.t("How many", "Combien"),
                    FieldKind::Number,
                    &p.duration,
                ),
                field(
                    "period",
                    l.t("Unit of time", "Unité de temps"),
                    FieldKind::Choice(periods),
                    &p.period,
                ),
            ]
        }
        _ => vec![field(
            "text",
            l.t("Text to find", "Texte à rechercher"),
            FieldKind::Text,
            &p.text,
        )],
    };
    let clear = match kind_of(&p.spec) {
        "text" => p.action("slicer_text", json!({"text": ""})),
        _ => p.action("slicer_clear", json!({})),
    };
    Some(Entry {
        key: format!("apply/{name}"),
        fields,
        apply: l.t("Apply", "Appliquer"),
        clear: Operable {
            key: format!("clear/{name}"),
            label: l.t("Clear", "Effacer").to_string(),
            on: false,
            action: clear,
        },
        spec: p.spec,
    })
}

/// A relative date's period in words.
///
/// Told by the relative date slicer's box (`app.rs`) and by the words of the report.
pub(crate) fn period(l: Lang, p: &str) -> &str {
    match p {
        "days" => l.t("days", "jours"),
        "weeks" => l.t("weeks", "semaines"),
        "calendar weeks" => l.t("calendar weeks", "semaines calendaires"),
        "months" => l.t("months", "mois"),
        "calendar months" => l.t("calendar months", "mois calendaires"),
        "years" => l.t("years", "années"),
        "calendar years" => l.t("calendar years", "années calendaires"),
        _ => p,
    }
}

/// The words of a relative date's side of today.
pub(crate) fn range(l: Lang, r: &str) -> &str {
    match r {
        "last" => l.t("Last", "Dernier"),
        "next" => l.t("Next", "Suivant"),
        "this" => l.t("This", "Ce"),
        _ => r,
    }
}

/// The reader used a control of the words ([`Operable::action`]): the same as a click on what it
/// stands for. One that reads on moves the words only, and the visual's rows with them: those past
/// the snapshot's are read as when it is scrolled there (`crate::visual_rows`).
pub fn operate(app: &mut App, action: Value) {
    if app.ended || !app.chrome.reading() || crate::phone_home::operate(app, &action) {
        return;
    }
    let text = |k: &str| {
        action
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    if text("action") == SET_VALUE {
        crate::value_slider::set(app, &text("visual"), &text("text"));
        return;
    }
    if text("action") != READ_ON {
        app.interact(action);
        return;
    }
    let from = action.get("from").and_then(Value::as_u64).unwrap_or(0);
    let from = usize::try_from(from).unwrap_or(0);
    let visual = text("visual");
    if text("what") == "scroll" {
        app.words.points.remove(&visual);
        app.scroll.insert(visual, from);
        return;
    }
    if text("what") == "points" {
        app.words.points.insert(visual, from);
        return;
    }
    let page = app.active_page();
    let scrolls = app
        .loaded
        .as_ref()
        .and_then(|l| self::visual(&l.snap, page, &visual))
        .is_some_and(by_rows);
    if scrolls {
        app.scroll.insert(visual.clone(), from);
    }
    app.words.rows.insert(visual, from);
}

/// A text box's text, a line per paragraph.
fn text_of(v: &Value) -> Option<String> {
    let lines: Vec<String> = v
        .pointer("/text/paragraphs")?
        .as_array()?
        .iter()
        .map(|p| {
            p.get("runs")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|r| r.get("text").and_then(Value::as_str))
                .collect()
        })
        .collect();
    let text: String = lines.join("\n").chars().take(MAX_TEXT).collect();
    (!text.trim().is_empty()).then_some(text)
}
