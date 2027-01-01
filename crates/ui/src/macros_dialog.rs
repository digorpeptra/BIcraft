//! The Macros window (docs/macros.md), from the View tab's Macros group and the command palette:
//! Record notes what one does until Stop, wherever one goes meanwhile (the status bar says so and
//! has its own Stop); the window lists the user's macros and those given with BIcraft, shows the
//! steps of one in sentences, lets each be left out, moved, removed or run on something else (the
//! selected visual, each table of the page…), asks its questions with the fields of the open
//! model, says what it would change (`macro.check`) and plays it in one undo step (`macro.run`).
//! Everything is a command of the engine: the window holds what is typed, nothing more.
//!
//! Role: edit command (ui)

use std::collections::{BTreeMap, BTreeSet};

use egui::{RichText, Ui};
use serde_json::{Map, Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::{Then, clip};
use crate::i18n::Lang;
use crate::shell::{Picked, UploadSlot};
use crate::theme::{self, Tokens};
use crate::widgets::{self, Why};

pub const RECORD: &str = "macro.record";
pub const STOP: &str = "macro.stop";
pub const LIST: &str = "macro.list";
/// The largest macro file, as the engine reads them.
const MAX_FILE_BYTES: usize = 1 << 20;
/// Most fields a question's list offers.
const MAX_CHOICES: usize = 2_000;

/// What an answer is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Record,
    Stop,
    List,
    Show,
    Edit,
    Save,
    Remove,
    Check,
    Run,
}

/// The open window.
#[derive(Debug, Default)]
pub struct Dialog {
    /// The macros' lines, once read.
    macros: Option<Vec<Value>>,
    unread: Vec<Value>,
    folder: String,
    /// The macro shown (`macro.get`'s answer).
    shown: Option<Value>,
    /// It is not kept as it is: a recording, or a changed copy of a given one.
    unsaved: bool,
    /// The name typed for it.
    name: String,
    /// The answers typed, by question.
    values: BTreeMap<String, String>,
    /// The steps left out, from 1.
    without: BTreeSet<u64>,
    /// The name patterns being typed, by step.
    patterns: BTreeMap<u64, String>,
    /// The step whose values are shown, and what is typed for them.
    open_step: Option<u64>,
    typed: BTreeMap<String, String>,
    /// What the preview said.
    check: Option<Value>,
    problem: Option<String>,
    said: String,
    /// Removing the macro shown was asked once: the button asks again.
    removing: bool,
    pending: Option<UploadSlot>,
}

fn text<'v>(v: &'v Value, k: &str) -> &'v str {
    v.get(k).and_then(Value::as_str).unwrap_or_default()
}

fn list<'v>(v: &'v Value, k: &str) -> &'v [Value] {
    v.get(k)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

/// The buttons without their values: the recording, and the window.
pub fn intercept(app: &mut App, id: &str, params: &Value) -> bool {
    let bare = params.as_object().is_none_or(Map::is_empty);
    match id {
        RECORD => {
            app.run(call(RECORD, json!({})), Then::Macros(Step::Record));
        }
        STOP => {
            app.run(call(STOP, params.clone()), Then::Macros(Step::Stop));
        }
        LIST => open(app),
        "macro.get" | "macro.check" | "macro.run" | "macro.save" | "macro.edit" | "macro.remove" if bare => {
            open(app);
        }
        _ => return false,
    }
    true
}

const fn call(id: &'static str, params: Value) -> Call {
    Call { id, params }
}

/// Opens the window and reads the macros.
pub fn open(app: &mut App) {
    if app.cmd.macros.is_none() {
        app.cmd.macros = Some(Dialog::default());
    }
    app.run(call(LIST, json!({})), Then::Macros(Step::List));
}

/// The ribbon's toggle: Record macro, or Stop recording while it is on.
pub fn record_button(app: &mut App, ui: &mut Ui) {
    let on = app.cmd.recording;
    let id = if on { STOP } else { RECORD };
    let Some(c) = crate::registry::find(id) else {
        return;
    };
    let st = crate::ribbon::state(app, id).and(if app.has_doc() {
        Ok(())
    } else {
        Err(app
            .lang
            .t("open a file first", "ouvrez d'abord un fichier")
            .to_string())
    });
    let r = widgets::toggle_button(ui, c.icon(), c.text(app.lang), st.is_ok(), on, true);
    let tipped = crate::key_tips::button(app, ui, RECORD, &r);
    let tip = c.tooltip(
        app.lang,
        &st,
        app.caps().reserved_keys,
        ui.ctx().os(),
        app.prefs.developer,
    );
    if (r.on_hover_text(tip).clicked() || tipped) && st.is_ok() {
        intercept(app, id, &json!({}));
    }
}

/// The status bar while a macro is recorded: the word, and Stop.
pub fn status(app: &mut App, ui: &mut Ui) {
    if !app.cmd.recording {
        return;
    }
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    ui.label(
        RichText::new(l.t("● Recording a macro", "● Enregistrement d'une macro"))
            .font(theme::bold(12.0))
            .color(t.err),
    );
    if ui
        .small_button(l.t("Stop recording", "Arrêter l'enregistrement"))
        .clicked()
    {
        intercept(app, STOP, &json!({}));
    }
}

/// Keeps an answer.
pub fn answer(app: &mut App, step: Step, r: Result<Value, String>) {
    let l = app.lang;
    match (step, &r) {
        (Step::Record, Ok(_)) => {
            app.cmd.recording = true;
            app.cmd.macros = None;
            app.status = l
                .t(
                    "Recording: what you do from now on becomes the steps of a macro.",
                    "Enregistrement : ce que vous faites maintenant devient les étapes d'une macro.",
                )
                .into();
            return;
        }
        (Step::Stop, Ok(v)) => {
            app.cmd.recording = false;
            open(app);
            let steps = list(v, "steps").len();
            let left = list(v, "left_out").len();
            app.status = crate::tr!(
                l,
                "Recording stopped: {steps} step(s), {left} command(s) left out.",
                "Enregistrement arrêté : {steps} étape(s), {left} commande(s) laissée(s) de côté.",
                steps,
                left
            );
        }
        (Step::Record | Step::Stop, Err(e)) => {
            app.error = Some(format!("✕ {}", clip(e, 400)));
            return;
        }
        (Step::Run, Ok(v)) => {
            let n = v.get("ran").and_then(Value::as_u64).unwrap_or(0);
            app.status = crate::tr!(
                l,
                "Macro {name} played: {n} change(s), one Undo takes them all back.",
                "Macro {name} jouée : {n} modification(s), un seul Annuler les reprend toutes.",
                name = text(v, "name"),
                n
            );
            app.cmd.macros = None;
            return;
        }
        _ => {}
    }
    let recording = &mut app.cmd.recording;
    let Some(d) = app.cmd.macros.as_mut() else {
        return;
    };
    let v = match r {
        Ok(v) => v,
        Err(e) => {
            d.problem = Some(clip(&e, 600));
            d.said.clear();
            return;
        }
    };
    d.problem = None;
    match step {
        Step::List => {
            *recording = v.get("recording").is_some_and(Value::is_object);
            d.macros = Some(list(&v, "macros").to_vec());
            d.unread = list(&v, "unread").to_vec();
            d.folder = text(&v, "folder").to_string();
        }
        Step::Stop => {
            let saved = v.get("saved") == Some(&json!(true));
            d.show(v, !saved);
            if !saved {
                d.name.clear();
            }
        }
        Step::Show => d.show(v, false),
        Step::Edit => {
            let (unsaved, name) = (d.unsaved, std::mem::take(&mut d.name));
            let values = std::mem::take(&mut d.values);
            let open = d.open_step;
            d.show(v, unsaved);
            d.open_step = open;
            d.name = name;
            // what was typed stays, for the questions there still are
            for (id, x) in values {
                if let Some(old) = d.values.get_mut(&id) {
                    *old = x;
                }
            }
        }
        Step::Save => {
            d.said = crate::tr!(
                l,
                "{name} is kept.",
                "{name} est gardée.",
                name = text(&v, "name")
            );
            d.show(v, false);
            app.run(call(LIST, json!({})), Then::Macros(Step::List));
        }
        Step::Remove => {
            d.said = crate::tr!(
                l,
                "{name} is deleted.",
                "{name} est supprimée.",
                name = text(&v, "removed")
            );
            d.shown = None;
            d.removing = false;
            app.run(call(LIST, json!({})), Then::Macros(Step::List));
        }
        Step::Check => d.check = Some(v),
        Step::Record | Step::Run => {}
    }
}

impl Dialog {
    fn show(&mut self, v: Value, unsaved: bool) {
        self.name = text(&v, "name").to_string();
        self.values = list(&v, "ask")
            .iter()
            .map(|a| {
                let here = a.get("fits") == Some(&json!(true));
                let x = match a.get("default") {
                    Some(Value::String(s)) if here => s.clone(),
                    Some(Value::Number(n)) => n.to_string(),
                    _ => String::new(),
                };
                (text(a, "id").to_string(), x)
            })
            .collect();
        self.without.clear();
        self.patterns.clear();
        self.typed.clear();
        self.open_step = None;
        self.check = None;
        self.removing = false;
        self.unsaved = unsaved;
        self.shown = Some(v);
    }

    fn given(&self) -> bool {
        let name = self.shown.as_ref().map_or("", |s| text(s, "name"));
        let line = self.macros.iter().flatten().find(|m| text(m, "name") == name);
        line.is_some_and(|m| m.get("given") == Some(&json!(true)))
    }

    /// The parameters that name the macro shown: itself while it is not kept.
    fn which(&self) -> Map<String, Value> {
        let mut o = Map::new();
        if let Some(s) = &self.shown {
            if self.unsaved {
                o.insert("macro".into(), s.get("macro").cloned().unwrap_or(Value::Null));
            } else {
                o.insert("name".into(), json!(text(s, "name")));
            }
        }
        o
    }

    /// `macro.check`'s and `macro.run`'s parameters.
    pub fn play(&self, page: Option<&str>, visuals: &[String]) -> Value {
        let mut o = self.which();
        if let Some(p) = page {
            o.insert("page".into(), json!(p));
        }
        if !visuals.is_empty() {
            o.insert("visuals".into(), json!(visuals));
        }
        let asks = self.shown.as_ref().map(|s| list(s, "ask")).unwrap_or_default();
        let mut values = Map::new();
        for a in asks {
            let id = text(a, "id");
            let Some(x) = self.values.get(id).filter(|x| !x.trim().is_empty()) else {
                continue;
            };
            let v = match text(a, "kind") {
                "number" => x
                    .trim()
                    .replace(',', ".")
                    .parse::<f64>()
                    .map_or_else(|_| json!(x), |n| json!(n)),
                _ => json!(x),
            };
            values.insert(id.to_string(), v);
        }
        if !values.is_empty() {
            o.insert("values".into(), Value::Object(values));
        }
        if !self.without.is_empty() {
            o.insert("without".into(), json!(self.without));
        }
        Value::Object(o)
    }

    /// A question no answer is given to.
    fn unanswered(&self) -> bool {
        self.values.values().any(|x| x.trim().is_empty())
    }
}

/// The name and the description of a macro of the list: those given with BIcraft in the app's language.
fn words(m: &Value, l: Lang) -> (&str, &str) {
    let given = m.get("given") == Some(&json!(true));
    match text(m, "name") {
        "One look for tables" if given => (
            l.t("One look for tables", "Un seul style pour les tables"),
            l.t(
                "Gives every table of the page the same title, background and border",
                "Donne à chaque table de la page le même titre, le même fond et la même bordure",
            ),
        ),
        "Five measures" if given => (
            l.t("Five measures", "Cinq mesures"),
            l.t(
                "Adds a total, an average, a share, a total since January and a change on last year for one column",
                "Ajoute pour une colonne un total, une moyenne, une part, un total depuis janvier et l'évolution sur un an",
            ),
        ),
        "House pages" if given => (
            l.t("House pages", "Pages de la maison"),
            l.t(
                "Sets the report's colours and adds a cover and a page of notes",
                "Règle les couleurs du rapport et ajoute une couverture et une page de notes",
            ),
        ),
        name => (name, text(m, "description")),
    }
}

/// What a step is run on, in words.
fn target_words(t: Option<&Value>, l: Lang) -> String {
    let Some(t) = t.filter(|t| t.is_object()) else {
        return l.t("what was recorded", "ce qui a été enregistré").into();
    };
    let named = |k: &str| match text(t, k) {
        "" => "*".to_string(),
        s => s.to_string(),
    };
    let all = text(t, "page") == "all";
    match text(t, "object") {
        "visual" => match text(t, "which") {
            "selected" => l.t("the selected visual", "le visuel sélectionné").into(),
            "each_selected" => l.t("each selected visual", "chaque visuel sélectionné").into(),
            _ => each_visual(text(t, "type"), all, l),
        },
        "page" if text(t, "which") == "current" => l.t("this page", "cette page").into(),
        "page" => l.t("each page", "chaque page").into(),
        "table" => {
            crate::tr!(
                l,
                "each table named {name}",
                "chaque table nommée {name}",
                name = named("name")
            )
        }
        "measure" => crate::tr!(
            l,
            "each measure named {name}, tables {table}",
            "chaque mesure nommée {name}, tables {table}",
            name = named("name"),
            table = named("table")
        ),
        _ => crate::tr!(
            l,
            "each column named {name}, tables {table}",
            "chaque colonne nommée {name}, tables {table}",
            name = named("name"),
            table = named("table")
        ),
    }
}

/// Each visual, of type `kind` when it has one, of the page or of the report.
fn each_visual(kind: &str, all: bool, l: Lang) -> String {
    if kind.is_empty() {
        return if all {
            l.t("each visual of the report", "chaque visuel du rapport")
                .into()
        } else {
            l.t("each visual of this page", "chaque visuel de cette page")
                .into()
        };
    }
    let kind = crate::panes::type_label(kind, l).unwrap_or(kind);
    if all {
        crate::tr!(
            l,
            "each visual of the report: {kind}",
            "chaque visuel du rapport : {kind}",
            kind
        )
    } else {
        crate::tr!(
            l,
            "each visual of this page: {kind}",
            "chaque visuel de cette page : {kind}",
            kind
        )
    }
}

/// A step in a sentence: what it does, and with which values.
fn sentence(s: &Value, l: Lang) -> String {
    let id = text(s, "command");
    let what = crate::registry::find(id).map_or(text(s, "label"), |c| c.text(l));
    let details: Vec<String> = list(s, "details")
        .iter()
        .map(|d| {
            let name = crate::form_labels::label(id, &text(d, "name").replace(' ', "_"), l);
            crate::tr!(
                l,
                "{name}: {value}",
                "{name} : {value}",
                name,
                value = text(d, "value")
            )
        })
        .collect();
    if details.is_empty() {
        what.to_string()
    } else {
        format!("{what} ({})", details.join(", "))
    }
}

/// What the buttons of one frame ask for.
#[derive(Default)]
struct Acts {
    calls: Vec<(Call, Step)>,
    close: bool,
    upload: bool,
}

/// Draws the open window.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.cmd.macros.take() else {
        return;
    };
    let l = app.lang;
    let mut open = true;
    let mut acts = Acts::default();
    egui::Window::new(l.t("Macros", "Macros"))
        .id(egui::Id::unique("bicraft-macros"))
        .collapsible(false)
        .resizable(true)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            widgets::dialog_width(ui, 780.0);
            widgets::dialog_body(ui, "bicraft-macros-body", |ui| body(app, ui, &mut d, &mut acts));
            footer(app, ui, &mut d, &mut acts);
        });
    if acts.upload {
        upload(app, &mut d);
    }
    taken(app, &mut d, &mut acts);
    let closed = !open || acts.close || crate::keyboard::escape(ctx);
    app.cmd.macros = (!closed).then_some(d);
    for (c, step) in acts.calls {
        app.run(c, Then::Macros(step));
    }
}

fn upload(app: &App, d: &mut Dialog) {
    let l = app.lang;
    if d.pending.is_some() {
        return;
    }
    if let Some(up) = &app.shell.upload {
        let slot: UploadSlot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let title = l.t("Add a macro file", "Ajouter un fichier de macro");
        up(l, title, &["json"], MAX_FILE_BYTES, slot.clone());
        d.pending = Some(slot);
    }
}

/// Takes a file the user picked: the engine checks it whole before it is kept.
fn taken(app: &App, d: &mut Dialog, acts: &mut Acts) {
    let Some(got) = d.pending.as_ref().and_then(|s| s.borrow_mut().take()) else {
        return;
    };
    d.pending = None;
    let l = app.lang;
    match got {
        Picked::Cancelled => {}
        Picked::Failed(e) => d.problem = Some(e),
        Picked::File { name, bytes } => match serde_json::from_slice::<Value>(&bytes) {
            Ok(m) if bytes.len() <= MAX_FILE_BYTES => {
                acts.calls
                    .push((call("macro.save", json!({"macro": m})), Step::Save));
            }
            _ => {
                d.problem = Some(crate::tr!(
                    l,
                    "{name} is not a macro.",
                    "{name} n'est pas une macro.",
                    name
                ));
            }
        },
    }
}

fn body(app: &mut App, ui: &mut Ui, d: &mut Dialog, acts: &mut Acts) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    ui.label(
        RichText::new(l.t(
            "A macro plays again what you recorded, on this report or another one, in one Undo step.",
            "Une macro rejoue ce que vous avez enregistré, sur ce rapport ou un autre, en une seule étape d'annulation.",
        ))
        .color(t.text_dim),
    );
    ui.add_space(4.0);
    let Some(macros) = &d.macros else {
        ui.label(RichText::new(l.t("Reading the macros…", "Lecture des macros…")).color(t.text_dim));
        return;
    };
    widgets::part(ui, l.t("Your macros", "Vos macros"), |ui| {
        for m in macros {
            let name = text(m, "name");
            let on = !d.unsaved && d.shown.as_ref().is_some_and(|s| text(s, "name") == name);
            let steps = m.get("steps").and_then(Value::as_u64).unwrap_or(0);
            ui.horizontal(|ui| {
                let (said, what) = words(m, l);
                if ui.selectable_label(on, said).clicked() {
                    acts.calls
                        .push((call("macro.get", json!({"name": name})), Step::Show));
                }
                let mut note = crate::tr!(l, "{steps} step(s)", "{steps} étape(s)", steps);
                if m.get("given") == Some(&json!(true)) {
                    note.push_str(l.t(", given with BIcraft", ", fournie avec BIcraft"));
                }
                ui.label(RichText::new(note).small().color(t.text_dim));
                if !what.is_empty() {
                    ui.label(RichText::new(clip(what, 100)).small().color(t.text_dim));
                }
            });
        }
        for u in &d.unread {
            let (file, why) = (text(u, "file"), text(u, "error"));
            ui.label(
                RichText::new(crate::tr!(
                    l,
                    "⚠ {file} is not read: {why}",
                    "⚠ {file} n'est pas lu : {why}",
                    file,
                    why
                ))
                .small()
                .color(t.warn),
            );
        }
        if !d.folder.is_empty() {
            let folder = &d.folder;
            ui.label(
                RichText::new(crate::tr!(l, "Kept in {folder}", "Gardées dans {folder}", folder))
                    .small()
                    .color(t.text_dim),
            );
        }
    });
    let Some(shown) = d.shown.clone() else {
        return;
    };
    ui.separator();
    name_row(ui, d, &shown, l, acts);
    questions(app, ui, d, &shown);
    steps(app, ui, d, &shown, acts);
    left_out(ui, &shown, l, &t);
    if let Some(c) = &d.check {
        told(ui, c, l, &t);
    }
}

fn name_row(ui: &mut Ui, d: &mut Dialog, shown: &Value, l: Lang, acts: &mut Acts) {
    let given = d.given();
    ui.horizontal(|ui| {
        let label = ui.label(l.t("Name", "Nom"));
        ui.add(crate::text_box::TextEdit::singleline(&mut d.name).desired_width(280.0))
            .labelled_by(label.id);
        let name = d.name.trim().to_string();
        if d.unsaved || given {
            let ready = !name.is_empty() && !list(shown, "steps").is_empty();
            let why = l.t("give the macro a name", "donnez un nom à la macro");
            let b = ui
                .add_enabled(
                    ready,
                    egui::Button::new(l.t("Keep this macro", "Garder cette macro")),
                )
                .why(ready, why);
            if b.clicked() {
                let p = json!({"macro": shown.get("macro"), "name": name});
                acts.calls.push((call("macro.save", p), Step::Save));
            }
        } else {
            let ready = !name.is_empty() && name != text(shown, "name");
            let why = l.t("type another name", "saisissez un autre nom");
            let b = ui
                .add_enabled(ready, egui::Button::new(l.t("Rename", "Renommer")))
                .why(ready, why);
            if b.clicked() {
                let p = json!({"name": text(shown, "name"), "new_name": name});
                acts.calls.push((call("macro.edit", p), Step::Save));
            }
            let word = if d.removing {
                l.t("Delete it for good", "Supprimer définitivement")
            } else {
                l.t("Delete", "Supprimer")
            };
            if ui.button(word).clicked() {
                if d.removing {
                    let p = json!({"name": text(shown, "name")});
                    acts.calls.push((call("macro.remove", p), Step::Remove));
                }
                d.removing = !d.removing;
            }
        }
    });
}

/// The names a question can take in the open model.
fn choices(app: &App, kind: &str) -> Vec<(String, String)> {
    let Some(snap) = app.loaded.as_ref().map(|x| &x.snap) else {
        return Vec::new();
    };
    match kind {
        "table" => crate::perspective_dialog::tables(app)
            .into_iter()
            .map(|t| (t.name.clone(), t.name))
            .collect(),
        "hierarchy" => {
            let all = |v: &Value, k: &str| v.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
            let tables = snap
                .pointer("/model")
                .map(|m| all(m, "tables"))
                .unwrap_or_default();
            let of = tables.iter().flat_map(|t| {
                let table = text(t, "name").to_string();
                all(t, "hierarchies").into_iter().filter_map(move |h| {
                    let h = h.as_str()?;
                    let quoted = table.replace('\'', "''");
                    Some((
                        format!("'{quoted}'[{}]", h.replace(']', "]]")),
                        format!("{table} › {h}"),
                    ))
                })
            });
            of.take(MAX_CHOICES).collect()
        }
        "column" | "measure" => crate::conditional_dialog::field_choices(snap)
            .into_iter()
            .filter(|f| f.measure == (kind == "measure"))
            .take(MAX_CHOICES)
            .map(|f| (f.text, f.label))
            .collect(),
        _ => Vec::new(),
    }
}

fn questions(app: &App, ui: &mut Ui, d: &mut Dialog, shown: &Value) {
    let asks = list(shown, "ask");
    if asks.is_empty() {
        return;
    }
    let l = app.lang;
    ui.add_space(4.0);
    widgets::part(ui, l.t("What it asks", "Ce qu'elle demande"), |ui| {
        for a in asks {
            let (id, kind) = (text(a, "id"), text(a, "kind"));
            let was = a.get("default").map_or_else(String::new, |v| match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            });
            let label = match kind {
                _ if !text(a, "label").is_empty() => text(a, "label").to_string(),
                "table" => crate::tr!(l, "Table in place of {was}", "Table à la place de {was}", was),
                "column" => {
                    crate::tr!(l, "Column in place of {was}", "Colonne à la place de {was}", was)
                }
                "measure" => {
                    crate::tr!(l, "Measure in place of {was}", "Mesure à la place de {was}", was)
                }
                "hierarchy" => crate::tr!(
                    l,
                    "Hierarchy in place of {was}",
                    "Hiérarchie à la place de {was}",
                    was
                ),
                _ => crate::tr!(l, "Value in place of {was}", "Valeur à la place de {was}", was),
            };
            let value = d.values.entry(id.to_string()).or_default();
            ui.horizontal(|ui| {
                let r = ui.add_sized([260.0, 20.0], egui::Label::new(label.as_str()).truncate());
                let of = choices(app, kind);
                if of.is_empty() {
                    ui.add(crate::text_box::TextEdit::singleline(value).desired_width(300.0))
                        .labelled_by(r.id);
                    return;
                }
                let said = if value.is_empty() {
                    l.t("Choose…", "Choisir…").to_string()
                } else {
                    of.iter()
                        .find(|(v, _)| v == value)
                        .map_or_else(|| value.clone(), |(_, s)| s.clone())
                };
                egui::ComboBox::from_id_salt(("bicraft-macro-ask", id))
                    .selected_text(widgets::choice(ui, &said, 280.0))
                    .width(300.0)
                    .show_ui(ui, |ui| {
                        for (v, s) in &of {
                            ui.selectable_value(value, v.clone(), s);
                        }
                    })
                    .response
                    .labelled_by(r.id);
            });
        }
    });
}

/// `macro.edit` of the macro shown.
fn edit(d: &Dialog, change: Value) -> (Call, Step) {
    let mut o = d.which();
    // a given macro is changed as a copy, kept under a name later
    if d.given() && !d.unsaved {
        o.clear();
        let m = d.shown.as_ref().and_then(|s| s.get("macro")).cloned();
        o.insert("macro".into(), m.unwrap_or(Value::Null));
    }
    if let Value::Object(c) = change {
        o.extend(c);
    }
    (call("macro.edit", Value::Object(o)), Step::Edit)
}

fn steps(app: &App, ui: &mut Ui, d: &mut Dialog, shown: &Value, acts: &mut Acts) {
    let l = app.lang;
    let all = list(shown, "steps");
    ui.add_space(4.0);
    let mut asked = None;
    widgets::part(ui, l.t("Steps", "Étapes"), |ui| {
        if all.is_empty() {
            ui.label(l.t(
                "Nothing a macro can hold was done while recording.",
                "Rien de ce qu'une macro peut contenir n'a été fait pendant l'enregistrement.",
            ));
        }
        for (i, s) in (1u64..).zip(all) {
            let words = sentence(s, l);
            let about = crate::tr!(l, "Step {i}", "Étape {i}", i);
            ui.horizontal(|ui| {
                let mut on = !d.without.contains(&i);
                if ui
                    .checkbox(&mut on, format!("{i}. {}", clip(&words, 110)))
                    .on_hover_text(&words)
                    .changed()
                {
                    if on {
                        d.without.remove(&i);
                    } else {
                        d.without.insert(i);
                    }
                    d.check = None;
                }
            });
            ui.horizontal(|ui| {
                ui.add_space(24.0);
                if let Some(t) = target(ui, d, s, i, l) {
                    asked = Some(json!({"step": i, "target": t}));
                }
                let mut small = |sign: &str, name: &str, ready: bool| {
                    let name = format!("{about}: {name}");
                    let r = ui
                        .add_enabled(ready, egui::Button::new(sign))
                        .on_hover_text(&name);
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ready, &name));
                    r.why(ready, l.t("already at the end", "déjà au bout")).clicked()
                };
                if small("↑", l.t("Move up", "Monter"), i > 1) {
                    asked = Some(json!({"step": i, "move_to": i.saturating_sub(1)}));
                }
                let last = u64::try_from(all.len()).unwrap_or(u64::MAX);
                if small("↓", l.t("Move down", "Descendre"), i < last) {
                    asked = Some(json!({"step": i, "move_to": i.saturating_add(1)}));
                }
                if small("×", l.t("Remove this step", "Retirer cette étape"), true) {
                    asked = Some(json!({"step": i, "remove": true}));
                }
                let open = d.open_step == Some(i);
                let name = crate::tr!(l, "Values of step {i}", "Valeurs de l'étape {i}", i);
                let r = ui.selectable_label(open, l.t("Values", "Valeurs"));
                r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, &name));
                if r.clicked() {
                    d.open_step = (!open).then_some(i);
                    d.typed.clear();
                }
            });
            if d.open_step == Some(i)
                && let Some(set) = values(ui, d, s, i, l)
            {
                asked = Some(json!({"step": i, "set": set}));
            }
        }
    });
    if let Some(change) = asked {
        let copy = d.given() && !d.unsaved;
        acts.calls.push(edit(d, change));
        d.unsaved |= copy;
    }
}

/// The values of step `i`, each to be changed: the change made, as `macro.edit`'s `set`.
fn values(ui: &mut Ui, d: &mut Dialog, s: &Value, i: u64, l: Lang) -> Option<Value> {
    let t = Tokens::get(ui.ctx());
    // (a text left by a click on the box of another value: both changes)
    let mut set = serde_json::Map::new();
    for v in list(s, "values") {
        let key = text(v, "name");
        let Some(now) = v.get("value") else {
            ui.horizontal(|ui| {
                ui.add_space(24.0);
                let words = crate::tr!(
                    l,
                    "{key}: too long to be changed here",
                    "{key} : trop long pour être changé ici",
                    key
                );
                ui.label(RichText::new(words).small().color(t.text_dim));
            });
            continue;
        };
        ui.horizontal(|ui| {
            ui.add_space(24.0);
            let shown = key.replace('_', " ");
            let label = ui.add_sized(
                [150.0, 20.0],
                egui::Label::new(&shown).truncate().halign(egui::Align::LEFT),
            );
            let name = crate::tr!(l, "{key}, step {i}", "{key}, étape {i}", key = shown, i);
            if let Value::Bool(on) = now {
                let mut on = *on;
                let r = ui.checkbox(&mut on, "");
                r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, &name));
                if r.changed() {
                    set.insert(key.into(), json!(on));
                }
                return;
            }
            let written = match now {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            let typed = d.typed.entry(key.to_string()).or_insert_with(|| written.clone());
            let r = ui
                .add(crate::text_box::TextEdit::singleline(typed).desired_width(360.0))
                .labelled_by(label.id);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &name));
            let changed = *typed != written;
            let new = match now {
                Value::String(_) => Some(json!(typed)),
                _ => serde_json::from_str::<Value>(typed).ok(),
            };
            if changed && new.is_none() {
                ui.label(RichText::new(l.t("⚠ not a value", "⚠ pas une valeur")).color(t.warn));
            }
            if r.lost_focus()
                && changed
                && let Some(new) = new
            {
                set.insert(key.into(), new);
            }
        });
    }
    if list(s, "values").iter().any(|v| v.to_string().contains("{{")) {
        ui.horizontal(|ui| {
            ui.add_space(24.0);
            let words = l.t(
                "What stands between {{ }} is answered when the macro is played.",
                "Ce qui est entre {{ }} reçoit sa réponse quand la macro est jouée.",
            );
            ui.label(RichText::new(words).small().color(t.text_dim));
        });
    }
    (!set.is_empty()).then_some(Value::Object(set))
}

/// What step `i` is run on: the list of what it can be, and the pattern of the names.
fn target(ui: &mut Ui, d: &mut Dialog, s: &Value, i: u64, l: Lang) -> Option<Value> {
    let of = list(s, "targets");
    let now = s.get("target").cloned().unwrap_or(Value::Null);
    if of.iter().filter(|t| !t["target"].is_null()).count() == 0 {
        return None;
    }
    let mut picked = now.clone();
    let label = crate::tr!(l, "Step {i}: run on", "Étape {i} : appliquer à", i);
    let r = egui::ComboBox::from_id_salt(("bicraft-macro-target", i))
        .selected_text(widgets::choice(ui, &target_words(Some(&now), l), 280.0))
        .width(300.0)
        .show_ui(ui, |ui| {
            for t in of {
                let t = t.get("target").cloned().unwrap_or(Value::Null);
                let words = target_words(Some(&t), l);
                ui.selectable_value(&mut picked, t, words);
            }
        })
        .response;
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &label));
    if picked != now {
        d.patterns.remove(&i);
        return Some(picked);
    }
    // the names may be any pattern
    let named = matches!(text(&now, "object"), "table" | "column" | "measure");
    if !named {
        return None;
    }
    let typed = d
        .patterns
        .entry(i)
        .or_insert_with(|| text(&now, "name").to_string());
    let label = crate::tr!(
        l,
        "Step {i}: names (* for any text)",
        "Étape {i} : noms (* pour tout texte)",
        i
    );
    let r = ui.add(crate::text_box::TextEdit::singleline(typed).desired_width(120.0));
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &label));
    let typed = typed.trim().to_string();
    if r.lost_focus() && !typed.is_empty() && typed != text(&now, "name") {
        let mut t = now;
        if let Some(o) = t.as_object_mut() {
            o.insert("name".into(), json!(typed));
        }
        return Some(t);
    }
    None
}

fn left_out(ui: &mut Ui, shown: &Value, l: Lang, t: &Tokens) {
    let out = list(shown, "left_out");
    if out.is_empty() {
        return;
    }
    widgets::part(
        ui,
        l.t(
            "Done while recording and not kept",
            "Fait pendant l'enregistrement et non gardé",
        ),
        |ui| {
            for x in out {
                let id = text(x, "command");
                let name = crate::registry::find(id).map_or(id, |c| c.text(l));
                let why = crate::engine_words::said(l, text(x, "why"));
                ui.label(
                    RichText::new(clip(&format!("{name}: {why}"), 300))
                        .small()
                        .color(t.text_dim),
                );
            }
        },
    );
}

/// What the preview said: what changes, and what does not apply.
fn told(ui: &mut Ui, c: &Value, l: Lang, t: &Tokens) {
    ui.add_space(4.0);
    widgets::part(ui, l.t("Preview", "Aperçu"), |ui| {
        let n = c.get("change_count").and_then(Value::as_u64).unwrap_or(0);
        let whole = c.get("applies") == Some(&json!(true));
        let line = if whole {
            crate::tr!(
                l,
                "✓ Every step applies: {n} object(s) change.",
                "✓ Chaque étape s'applique : {n} objet(s) changent.",
                n
            )
        } else {
            l.t(
                "⚠ Some steps do not apply here: leave them out or change what they are run on. Nothing is changed until all apply.",
                "⚠ Des étapes ne s'appliquent pas ici : retirez-les ou changez ce à quoi elles s'appliquent. Rien ne change tant que toutes ne s'appliquent pas.",
            )
            .to_string()
        };
        ui.label(RichText::new(line).color(if whole { t.text } else { t.warn }));
        for s in list(c, "steps") {
            let i = s.get("step").and_then(Value::as_u64).unwrap_or(0);
            let count = s.get("count").and_then(Value::as_u64).unwrap_or(0);
            let line = if let Some(e) = s.get("error").and_then(Value::as_str) {
                let why = crate::engine_words::said(l, e);
                crate::tr!(l, "✕ Step {i}: {why}", "✕ Étape {i} : {why}", i, why)
            } else if s.get("left_out").is_some() {
                crate::tr!(l, "– Step {i}: left out", "– Étape {i} : laissée de côté", i)
            } else if count == 0 {
                crate::tr!(
                    l,
                    "– Step {i}: nothing here matches",
                    "– Étape {i} : rien ne correspond ici",
                    i
                )
            } else {
                continue;
            };
            ui.label(RichText::new(clip(&line, 400)).color(t.text));
        }
        for x in list(c, "changes").iter().take(40) {
            let sign = match text(x, "change") {
                "added" => "+",
                "removed" => "−",
                _ => "~",
            };
            ui.label(
                RichText::new(clip(&format!("{sign} {}", text(x, "id")), 160))
                    .small()
                    .color(t.text_dim),
            );
        }
    });
}

fn footer(app: &App, ui: &mut Ui, d: &mut Dialog, acts: &mut Acts) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    if let Some(p) = &d.problem {
        ui.label(RichText::new(format!("⚠ {}", crate::engine_words::said(l, p))).color(t.warn));
    }
    // a polite live region: what was done to the list
    let r = ui.label(RichText::new(d.said.as_str()).color(t.text_dim));
    ui.ctx()
        .accesskit_node_builder(r.id, |n| n.set_live(egui::accesskit::Live::Polite));
    let any = d.shown.as_ref().is_some_and(|s| !list(s, "steps").is_empty());
    let ready = any && !d.unanswered();
    let why = if any {
        l.t("answer its questions first", "répondez d'abord à ses questions")
    } else {
        l.t("choose a macro first", "choisissez d'abord une macro")
    };
    let page = app
        .page_names()
        .get(app.active_page())
        .map(|(name, _, _)| name.clone());
    let visuals = crate::canvas::selection(app);
    let recording = app.cmd.recording;
    let run = widgets::Primary {
        label: l.t("Run", "Exécuter"),
        enabled: ready,
        why,
    };
    let f = widgets::dialog_footer(ui, Some(run), l.t("Close", "Fermer"), |ui| {
        let b = ui
            .add_enabled(any, egui::Button::new(l.t("Preview", "Aperçu")))
            .why(any, l.t("choose a macro first", "choisissez d'abord une macro"));
        if b.clicked() {
            acts.calls.push((
                call("macro.check", d.play(page.as_deref(), &visuals)),
                Step::Check,
            ));
        }
        let b = ui
            .add_enabled(
                !recording,
                egui::Button::new(l.t("Record a new macro", "Enregistrer une nouvelle macro")),
            )
            .why(
                !recording,
                l.t(
                    "a macro is being recorded",
                    "une macro est en cours d'enregistrement",
                ),
            );
        if b.clicked() {
            acts.calls.push((call(RECORD, json!({})), Step::Record));
        }
        if app.shell.upload.is_some() && ui.button(l.t("Add a file…", "Ajouter un fichier…")).clicked() {
            acts.upload = true;
        }
    });
    if f.ok() {
        acts.calls
            .push((call("macro.run", d.play(page.as_deref(), &visuals)), Step::Run));
    }
    acts.close |= f.cancel.clicked();
}
