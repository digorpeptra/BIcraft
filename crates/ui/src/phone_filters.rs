//! A page's filters under the thumb (docs/dev/interface.md, "On a phone"): the row of pills under the page's first
//! figure, and what a reader stages in the sheet ([`crate::phone_sheet`]) before the page takes it.
//!
//! Role: filter report page (ui)
//!
//! - **Pills** ([`pills`]): what is in use first, its value in short and a cross that clears it, then what may
//!   be set. A finger slides the row sideways, a tap opens the sheet there.
//! - **Staged** ([`staged`]): the sheet changes nothing on the page. The page's first figure is asked of the
//!   engine as it would be (`visual.rows` `after`), and written on the button by what writes it on the page
//!   ([`bicraft_render::words::figure`]).
//! - **Sent** ([`send`]): one action after the answer to the one before, so that what applies them comes last.
//!
//! All of it is view state: the actions are those a click on the slicer or on the card sends.

use std::collections::{BTreeMap, VecDeque};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};

use egui::{Align2, Color32, CornerRadius, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::Then;
use crate::icons::{self, Icon};
use crate::phone::THUMB;
use crate::phone_choices::{self, Choice, Item, Kind, Of, Pick};
use crate::phone_sheet::Sheet;
use crate::theme::{self, Tokens};

/// Height of a pill drawn in the [`THUMB`] a finger has.
pub(crate) const PILL_H: f32 = 36.0;
/// Room before the first pill of the row, and between two.
const EDGE: f32 = 12.0;
const GAP: f32 = 8.0;
/// How long the choices rest before the figure is asked (seconds).
const REST: f64 = 0.12;
/// The most values one search brings.
const FOUND: usize = 200;

/// What the window keeps of the reader's filters on a phone.
#[derive(Default)]
pub struct PhoneFilters {
    /// What the page shown offers, in use first.
    pub(crate) choices: Vec<Choice>,
    /// What they were read from.
    of: Option<(u64, usize, usize, bool, String)>,
    /// The sheet over the page.
    pub(crate) sheet: Option<Sheet>,
    /// The actions still to send, and whether the last one sent has its answer to come.
    queue: VecDeque<Value>,
    waiting: bool,
    /// How far the row of pills is slid (points), and the finger on it: where it came, whether it slides.
    along: f32,
    finger: Option<(egui::Pos2, bool)>,
}

/// The page's first figure under what is staged.
#[derive(Debug, Default)]
pub struct Figure {
    /// What the figure was asked for last, and since when what is staged is what it is.
    asked: Option<u64>,
    now: Option<(u64, f64)>,
    /// The answer: what it was asked for, the figure or why there is none.
    said: Option<(u64, Result<String, String>)>,
}

impl Figure {
    /// Whether it is still to come.
    pub(crate) fn waits(&self) -> bool {
        self.now.map(|n| n.0) != self.said.as_ref().map(|s| s.0)
    }
}

/// The values a search brought: of what, the text searched, the values once they came.
pub struct Found {
    of: Of,
    text: String,
    items: Option<Vec<Item>>,
}

impl Found {
    /// The values found for `text` of `of`; `None`: they are to come.
    pub(crate) fn items(&self, of: &Of, text: &str) -> Option<&[Item]> {
        (self.of == *of && self.text == text)
            .then_some(self.items.as_deref())
            .flatten()
    }
}

/// Each frame, before the window is drawn: what the page shown offers.
pub fn follow(app: &mut App, ctx: &egui::Context) {
    let seen = app.tab == crate::app::Tab::Report && crate::phone::reads(app, ctx) && !app.playing();
    let Some(seq) = app.loaded.as_ref().map(|l| l.seq).filter(|_| seen) else {
        app.phone.filters.choices.clear();
        app.phone.filters.of = None;
        app.phone.filters.sheet = None;
        return;
    };
    let page = app.active_page();
    let values = app.filters.values.values();
    let read = values.fold(0usize, |n, v| {
        n.wrapping_mul(31)
            .wrapping_add(v.1.len())
            .wrapping_add(v.0 as usize)
    });
    let of = (seq, page, read, app.shell.view_only, app.lang.tag().to_string());
    if app.phone.filters.of.as_ref() != Some(&of) {
        let faces = app.faces.shared();
        let fonts = app
            .phone
            .fonts
            .take()
            .unwrap_or_else(|| crate::pages::font_book_with(faces));
        app.phone.filters.choices = phone_choices::of_page(app, page, &fonts);
        app.phone.fonts = Some(fonts);
        app.phone.filters.of = Some(of);
    }
    if app.phone.filters.sheet.as_ref().is_some_and(|s| s.page != page) {
        app.phone.filters.sheet = None;
    }
}

/// How many filters of the page are in use.
pub fn in_use(app: &App) -> usize {
    app.phone.filters.choices.iter().filter(|c| c.in_use()).count()
}

/// The slicers of the page that the pills stand for.
pub(crate) fn slicers(app: &App) -> Vec<String> {
    let all = app.phone.filters.choices.iter();
    all.filter_map(|c| match &c.of {
        Of::Slicer { visual, .. } => Some(visual.clone()),
        Of::Card { .. } => None,
    })
    .collect()
}

// ----- to the engine -----

/// The actions of what is picked in `picks`, and those that apply them.
pub(crate) fn staged(app: &App, picks: &BTreeMap<Of, Pick>) -> Vec<Value> {
    let all = app.phone.filters.choices.iter();
    let mut out: Vec<Value> = all
        .filter(|c| !c.locked)
        .filter_map(|c| {
            let pick = picks.get(&c.of).filter(|p| **p != c.now)?;
            c.action(pick)
        })
        .collect();
    out.extend(apply(app, &out));
    out
}

fn apply(app: &App, actions: &[Value]) -> Vec<Value> {
    let names = app.page_names();
    let page = names.get(app.active_page()).map_or("", |p| p.0.as_str());
    phone_choices::applied(app, page, actions)
}

/// Sends `actions`, each once the one before has its answer.
pub(crate) fn send(app: &mut App, actions: Vec<Value>) {
    app.phone.filters.queue = actions.into();
    app.phone.filters.waiting = false;
    next(app);
}

fn next(app: &mut App) {
    if app.phone.filters.waiting {
        return;
    }
    if let Some(a) = app.phone.filters.queue.pop_front() {
        app.phone.filters.waiting = true;
        app.interact(a);
    }
}

/// An action of the reader has its answer.
pub(crate) fn answered(app: &mut App) {
    app.phone.filters.waiting = false;
    next(app);
}

/// Takes the condition of `c` away.
fn clear(app: &mut App, c: &Choice) {
    if let Some(a) = c.action(&Pick::All) {
        let mut all = vec![a];
        all.extend(apply(app, &all));
        send(app, all);
    }
}

// ----- the figure of the button -----

/// The visual that shows the page's first figure, as the phone reads the page.
fn figure_visual(app: &App) -> Option<&Value> {
    let snap = &app.loaded.as_ref()?.snap;
    let page = snap.pointer(&format!("/report/pages/{}", app.active_page()))?;
    let all = page.get("visuals")?.as_array()?;
    let name = |v: &Value| v.get("name").and_then(Value::as_str).map(str::to_string);
    if let Some(names) = crate::mobile::names(app) {
        let mut own = names.iter().filter_map(|n| {
            all.iter()
                .find(|v| v.get("name").and_then(Value::as_str) == Some(n))
        });
        return own.find(|v| crate::recompose::says_figure(v));
    }
    let at = |v: &Value, k: &str| v.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    all.iter()
        .filter(|v| {
            name(v).is_some() && !crate::recompose::hidden(all, v) && crate::recompose::says_figure(v)
        })
        .min_by(|a, b| {
            at(a, "y")
                .total_cmp(&at(b, "y"))
                .then(at(a, "x").total_cmp(&at(b, "x")))
        })
}

/// The figure of visual `v`, in the words of the page.
fn figure(app: &mut App, v: &Value) -> Option<String> {
    let faces = app.faces.shared();
    let fonts = app
        .phone
        .fonts
        .get_or_insert_with(|| crate::pages::font_book_with(faces));
    let snap = &app.loaded.as_ref()?.snap;
    bicraft_render::words::figure(snap, v, fonts, None).map(|t| crate::app::clip(t.trim(), 20))
}

/// What a figure is asked for: the report and the reader's state as they are (a snapshot has a number of its own
/// each time it is sent, after a read too), the visual and the choices.
fn key(snap: &Value, visual: &str, actions: &[Value]) -> u64 {
    let mut h = DefaultHasher::new();
    let of = |p: &str| snap.pointer(p).and_then(Value::as_u64);
    (
        of("/revision"),
        of("/interaction/seq"),
        visual,
        actions.iter().map(Value::to_string).collect::<Vec<_>>(),
    )
        .hash(&mut h);
    h.finish()
}

/// What the page's first figure would be under `actions`: known, refused, or still to come (`None`). Asked once
/// the choices rest, one question at a time.
pub(crate) fn foretold(
    app: &mut App,
    ctx: &egui::Context,
    fig: &mut Figure,
    actions: &[Value],
) -> Option<Result<String, String>> {
    let v = figure_visual(app)?.clone();
    if actions.is_empty() {
        return figure(app, &v).map(Ok);
    }
    let name = v.get("name").and_then(Value::as_str)?.to_string();
    let now = ctx.input(|i| i.time);
    let key = key(&app.loaded.as_ref()?.snap, &name, actions);
    let since = match fig.now {
        Some((k, t)) if k == key => t,
        _ => {
            fig.now = Some((key, now));
            now
        }
    };
    if let Some((k, said)) = &fig.said
        && *k == key
    {
        return Some(said.clone());
    }
    if fig.asked.is_none() {
        if now - since < REST {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(REST));
            return None;
        }
        let page = app.page_names().get(app.active_page()).map(|p| p.0.clone())?;
        let bound = v.get("type").and_then(Value::as_str) == Some("textbox");
        let call = Call {
            id: crate::visual_rows::COMMAND,
            params: json!({"page": page, "visual": name, "limit": 1, "after": actions, "bound": bound}),
        };
        if app.run(call, Then::PhoneFigure(key)) {
            fig.asked = Some(key);
        }
    }
    None
}

/// The answer of [`foretold`]'s question.
pub(crate) fn figure_answer(app: &mut App, key: u64, r: Result<Value, String>) {
    let said = r.and_then(|mut a| {
        let mut v = figure_visual(app).cloned().ok_or("the page has changed")?;
        if let Some(o) = v.as_object_mut() {
            match a.get_mut("bound").map(Value::take) {
                Some(Value::Object(b)) => o.extend(b),
                _ => {
                    o.insert(
                        "data".into(),
                        a.get_mut("data").map(Value::take).unwrap_or_default(),
                    );
                }
            }
        }
        if v.get("preview_reason").is_some() {
            return Err("the figure is not computed".into());
        }
        figure(app, &v).ok_or_else(|| "the figure is not computed".to_string())
    });
    if let Some(s) = app.phone.filters.sheet.as_mut() {
        s.figure.asked = None;
        s.figure.said = Some((key, said));
    }
}

// ----- the values of a search -----

/// Asks for the values of the page's cards that are not read yet.
pub(crate) fn read_values(app: &mut App) {
    if crate::ribbon::state(app, "column.values").is_err() {
        return;
    }
    let page = app.active_page();
    let snap = app.loaded.as_ref().map(|l| l.snap.clone());
    let revision = snap
        .and_then(|s| s.get("revision").and_then(Value::as_u64))
        .unwrap_or(0);
    for (field, table, column) in phone_choices::unread(app, page, revision) {
        app.filters.asked.insert((field.clone(), revision));
        let call = Call {
            id: "column.values",
            params: json!({"table": table, "column": column}),
        };
        app.run(call, Then::FilterValues(field, revision));
    }
}

/// Whether the values of `c` past those held here can be searched.
pub(crate) fn searches(app: &App, c: &Choice) -> bool {
    match c.of {
        Of::Slicer { .. } => true,
        Of::Card { .. } => crate::ribbon::state(app, "column.values").is_ok(),
    }
}

/// Asks for the values of `c` that hold `text`, where only the first ones are here.
pub(crate) fn search(app: &mut App, found: &mut Option<Found>, c: &Choice, text: &str) {
    if found.as_ref().is_some_and(|f| f.of == c.of && f.text == text) {
        return;
    }
    let call = match &c.of {
        Of::Slicer { page, visual } => Call {
            id: crate::visual_rows::COMMAND,
            params: json!({"page": page, "visual": visual, "search": text, "limit": FOUND}),
        },
        Of::Card { field, .. } => {
            let name = field
                .rsplit_once('[')
                .and_then(|(t, c)| Some((t.trim_matches('\'').replace("''", "'"), c.strip_suffix(']')?)));
            let Some((table, column)) = name else { return };
            if crate::ribbon::state(app, "column.values").is_err() {
                return;
            }
            Call {
                id: "column.values",
                params: json!({"table": table, "column": column, "search": text, "limit": FOUND}),
            }
        }
    };
    if app.run(call, Then::PhoneValues(c.of.clone(), text.to_string())) {
        *found = Some(Found {
            of: c.of.clone(),
            text: text.to_string(),
            items: None,
        });
    }
}

/// The answer of [`search`]'s question.
pub(crate) fn values_answer(app: &mut App, of: &Of, text: &str, r: Result<Value, String>) {
    let l = app.lang;
    let Some(c) = app.phone.filters.choices.iter().find(|c| c.is_of(of)) else {
        return;
    };
    let mut seen: Vec<Value> = Vec::new();
    let answer = r.unwrap_or_default();
    let of_rows = answer.pointer("/data/rows").and_then(Value::as_array);
    let values = answer.get("values").and_then(Value::as_array);
    for v in values.into_iter().flatten().chain(
        of_rows
            .into_iter()
            .flatten()
            .filter_map(|r| r.as_array().and_then(|r| r.first())),
    ) {
        if !seen.contains(v) {
            seen.push(v.clone());
        }
    }
    let items = seen
        .into_iter()
        .map(|v| Item {
            label: c.label(&v, l),
            value: v,
        })
        .collect();
    if let Some(f) = app.phone.filters.sheet.as_mut().and_then(|s| s.found.as_mut())
        && f.of == *of
        && f.text == text
    {
        f.items = Some(items);
    }
}

// ----- the pills -----

/// How a pill looks.
pub(crate) struct Look {
    pub on: bool,
    /// What stands at its end.
    pub mark: Option<Icon>,
}

/// How wide a pill of `text` is.
pub(crate) fn pill_width(ui: &Ui, text: &str, mark: bool) -> f32 {
    let w = ui.fonts_mut(|f| {
        f.layout_no_wrap(text.to_string(), theme::font(14.0), Color32::WHITE)
            .size()
            .x
    });
    // (a mark is a target of its own)
    (w + 28.0).max(THUMB) + if mark { THUMB - 14.0 } else { 0.0 }
}

/// Paints a pill in `at`, [`THUMB`] high.
pub(crate) fn paint_pill(ui: &Ui, at: Rect, text: &str, look: &Look, focus: bool) {
    let t = Tokens::get(ui.ctx());
    let r = Rect::from_center_size(at.center(), vec2(at.width(), PILL_H));
    let round = CornerRadius::same(18);
    let (fill, ink) = if look.on {
        (t.accent, t.accent_text)
    } else {
        (t.card, t.text)
    };
    let p = ui.painter();
    p.rect_filled(r, round, fill);
    let line = if look.on { t.accent } else { t.border };
    p.rect_stroke(r, round, Stroke::new(1.0, line), StrokeKind::Inside);
    if focus {
        p.rect_stroke(
            r.expand(2.0),
            round,
            Stroke::new(2.0, t.focus),
            StrokeKind::Outside,
        );
    }
    let font = if look.on {
        theme::bold(14.0)
    } else {
        theme::font(14.0)
    };
    match look.mark {
        None => {
            p.text(r.center(), Align2::CENTER_CENTER, text, font, ink);
        }
        Some(icon) => {
            p.text(
                pos2(r.min.x + 14.0, r.center().y),
                Align2::LEFT_CENTER,
                text,
                font,
                ink,
            );
            let c = pos2(r.max.x - THUMB / 2.0 + 2.0, r.center().y);
            icons::paint(p, Rect::from_center_size(c, vec2(14.0, 14.0)), icon, ink, false);
        }
    }
}

/// The row of pills on the page drawn at `rect` and `zoom`, in the room [`crate::recompose`] left for it.
pub fn pills(app: &mut App, ui: &mut Ui, rect: Rect, zoom: f32) {
    let Some(y) = crate::mobile::pills_at(app) else {
        return;
    };
    let row = Rect::from_center_size(
        pos2(rect.center().x, rect.min.y + y as f32 * zoom),
        vec2(rect.width(), THUMB),
    );
    let clip = ui.clip_rect().intersect(row.expand2(vec2(0.0, 3.0)));
    if !clip.is_positive() {
        return;
    }
    let l = app.lang;
    let rtl = crate::mobile::reads_rtl(app);
    let choices = std::mem::take(&mut app.phone.filters.choices);
    let texts: Vec<(String, Option<Icon>)> = choices
        .iter()
        .map(|c| match c.pill(l) {
            None => (crate::app::clip(&c.name, 24), c.locked.then_some(Icon::Lock)),
            Some(said) if c.locked => (said, Some(Icon::Lock)),
            Some(said) => (said, c.clears().then_some(Icon::Close)),
        })
        .collect();
    let wide: Vec<f32> = texts
        .iter()
        .map(|(t, m)| pill_width(ui, t, m.is_some()))
        .collect();
    let all = wide.iter().sum::<f32>() + GAP * wide.len().saturating_sub(1) as f32 + 2.0 * EDGE;
    slide(app, ui, clip, (all - row.width()).max(0.0), rtl);
    let mut ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(row)
            .accessibility_role(egui::accesskit::Role::Group)
            .accessibility_label(l.t("Filters of the page", "Filtres de la page")),
    );
    ui.set_clip_rect(clip);
    let mut x = EDGE - app.phone.filters.along;
    let (mut open, mut gone) = (None, None);
    for ((c, (text, mark)), w) in choices.iter().zip(&texts).zip(&wide) {
        let left = if rtl { row.max.x - x - w } else { row.min.x + x };
        let at = Rect::from_min_size(pos2(left, row.min.y), vec2(*w, THUMB));
        let start = x;
        x += w + GAP;
        // (one out of sight is still there for the keyboard, which brings it back)
        let (body, cross) = match mark {
            Some(Icon::Close) => {
                let (a, b) = at.split_left_right_at_x(at.max.x - THUMB);
                (a, Some(b))
            }
            _ => (at, None),
        };
        let id = ui.scope_id().with(("pill", &c.of));
        let r = ui.interact(body, id, Sense::click());
        let used = c.in_use();
        r.widget_info(|| {
            // (a value that says its name already is not told it twice)
            let named = c.short(&c.now, l).as_ref() != Some(text);
            let name = if used && named {
                text.clone()
            } else if used {
                crate::tr!(
                    l,
                    "{name}: {value}",
                    "{name} : {value}",
                    name = c.name,
                    value = text
                )
            } else {
                c.name.clone()
            };
            egui::WidgetInfo::selected(egui::Role::Button, true, used, name)
        });
        let mut focus = r.has_focus();
        if r.clicked() {
            open = Some(c.of.clone());
        }
        if let Some(b) = cross {
            let r = ui.interact(b, id.with("clear"), Sense::click());
            let name = crate::tr!(l, "Clear {name}", "Effacer {name}", name = c.name);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
            focus |= r.has_focus();
            if r.clicked() {
                gone = Some(c.clone());
            }
        }
        if focus && !row.contains_rect(at) {
            app.phone.filters.along = (app.phone.filters.along + start - EDGE - (x - start) / 2.0)
                .clamp(0.0, (all - row.width()).max(0.0));
            ui.ctx().request_repaint();
        }
        if at.intersects(clip) {
            // (what is locked is said, and does not call for a touch)
            let look = Look {
                on: used && !c.locked,
                mark: *mark,
            };
            paint_pill(&ui, at, text, &look, focus);
        }
    }
    app.phone.filters.choices = choices;
    if let Some(c) = gone {
        clear(app, &c);
    } else if let Some(of) = open {
        crate::phone_sheet::open_filters(app, Some(of));
    }
}

/// The finger that slides the row: once it goes sideways the page leaves it.
fn slide(app: &mut App, ui: &Ui, row: Rect, most: f32, rtl: bool) {
    let (pressed, down, at, delta) = ui.input(|i| {
        (
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            i.pointer.latest_pos(),
            i.pointer.delta(),
        )
    });
    if pressed {
        app.phone.filters.finger = at
            .filter(|p| row.contains(*p) && ui.ctx().layer_id_at(*p) == Some(ui.layer_id()))
            .map(|p| (p, false));
    } else if !down {
        app.phone.filters.finger = None;
    }
    if let (Some((from, slides)), Some(p)) = (app.phone.filters.finger, at) {
        let way = p - from;
        let begins = !slides && !crate::phone::moves(app) && way.x.abs() > 6.0 && way.x.abs() > way.y.abs();
        if slides || begins {
            let by = if begins { way.x } else { delta.x };
            app.phone.filters.along += if rtl { by } else { -by };
            app.phone.filters.finger = Some((from, true));
            crate::phone::take(app);
            ui.ctx().request_repaint();
        }
    }
    app.phone.filters.along = app.phone.filters.along.clamp(0.0, most);
}

/// Whether the values of `kind` are few enough to be switches.
pub(crate) fn switches(kind: &Kind) -> bool {
    matches!(kind, Kind::List { items, more: false, single: false, .. } if items.len() <= 4)
}
