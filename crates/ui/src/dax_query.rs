//! The DAX query view (Power BI Desktop's DAX query view, as Microsoft Learn's "DAX query view"
//! page describes it): query tabs along the bottom (add, rename, duplicate, close), the DAX editor
//! with the formula bar's colours, Run (the button, Ctrl+Enter or F5) through `dax.evaluate`, the
//! results grid with its row count and the errors inline, and "Update model" lenses on each
//! `DEFINE MEASURE` (add a new measure or overwrite the model's) plus "Update model with changes"
//! for them all, through `dax.apply_define` (one undo step).
//!
//! Format query (`dax.format`) lays the tab's text out; Cancel (`dax.cancel`) stops the running
//! query; the text is checked a moment after typing stops (`dax.validate_query`), the first error
//! underlined and told under the editor, as the formula bar does.
//!
//! Cut, Copy, Paste, Comment, Uncomment, Find and replace, the command palette button, the Data
//! pane and its quick queries are in
//! [`crate::dax_query_tools`].
//!
//! The tabs, their text and their last results are view state, kept per document
//! ([`crate::ribbon::DocUi`]). The tabs and their text are also the open file's: they are loaded
//! from the snapshot's `dax_queries` when a file opens, and handed back with `dax.set_queries` a
//! moment after they change and before every save, which writes them into a PBIP project.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use egui::text::CCursor;
use egui::{CornerRadius, Galley, Id, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::answer::{self, Grid};
use crate::app::{Tab as View, Then};
use crate::dax_query_tools::Pad;
use crate::dax_text::{self, Class};
use crate::i18n::Lang;
use crate::icons::{self, Icon};
use crate::theme::{self, Tokens};
use crate::widgets;

/// Run.
pub const RUN: &str = "dax.evaluate";
/// Update model (a lens, or every DEFINE MEASURE).
pub const APPLY: &str = "dax.apply_define";
/// Format query.
pub const FORMAT: &str = "dax.format";
/// Cancel.
pub const CANCEL: &str = crate::source::CANCEL;
/// The live check.
pub const CHECK: &str = "dax.validate_query";
/// Hands the tabs to the session (saved with the file).
pub const SET: &str = "dax.set_queries";
/// The Define quick queries' text (a table's measures, a measure with its references).
pub const DEFINE: &str = "dax.define_query";
/// How long the text stays unchanged before it is checked.
const CHECK_AFTER: f64 = 0.35;
/// How long the tabs stay unchanged before they go to the session.
const SYNC_AFTER: f64 = 1.5;
/// Most query tabs of one document.
pub const MAX_TABS: usize = 64;
/// Longest tab name, in characters.
const MAX_NAME: usize = 100;
/// Height of the tab strip and of the tool bar.
const TABS_H: f32 = 32.0;
const BAR_H: f32 = 40.0;

/// What an answer is for: the tab (by id) that ran or applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Run(u64),
    Apply(u64),
    /// `dax.validate_query` of tab `.0` at text hash `.1`.
    Check(u64, u64),
    /// `dax.format` of tab `.0` at text hash `.1`.
    Format(u64, u64),
    Cancel,
    Sync,
    /// `dax.define_query`: its query goes to a new tab, run.
    Define,
}

/// One EVALUATE's result.
#[derive(Debug, Clone)]
pub struct Res {
    /// `None` for an answer without columns and rows.
    pub grid: Option<Grid>,
    pub row_count: usize,
    pub truncated: bool,
    /// `past_currency`: its columns that hold an amount past the largest one.
    pub past: Value,
}

/// The last Run of a tab.
#[derive(Debug, Clone)]
pub enum Outcome {
    Rows {
        results: Vec<Res>,
        elapsed_ms: Option<f64>,
        /// The query detail, when it was asked for ([`crate::query_detail`]).
        detail: Option<Value>,
    },
    Error(String),
}

/// The answer of the last Update model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub ok: bool,
    pub text: String,
}

/// One query tab.
#[derive(Debug, Clone)]
pub struct QueryTab {
    pub id: u64,
    pub name: String,
    pub text: String,
    /// `None` until it runs.
    pub outcome: Option<Outcome>,
    pub running: bool,
    /// The result shown, when the query has several EVALUATEs.
    pub shown: usize,
    /// The query detail is shown instead of the result.
    pub show_detail: bool,
    pub note: Option<Note>,
    /// The diagnostics of the last check of the text.
    pub diagnostics: Vec<crate::formula::Diag>,
    /// The blocks folded (view state).
    pub folding: crate::folding::Folding,
    /// The text hash checked (or being checked), and the hash and time of the last change seen.
    checked: Option<u64>,
    seen: Option<u64>,
    changed_at: f64,
}

/// A hash of a text.
pub(crate) fn hash_of(s: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// The view's state for one document.
#[derive(Debug, Clone, Default)]
pub struct QueryView {
    pub tabs: Vec<QueryTab>,
    pub active: usize,
    next: u64,
    /// The tab being renamed and the name typed.
    pub renaming: Option<(u64, String)>,
    /// Give the editor the focus on the next frame.
    pub focus: bool,
    /// The editor's coloured layout and the key it was built for.
    job: Option<crate::laid_text::LaidText>,
    /// The find and replace row, when open.
    pub find: Option<crate::dax_query_tools::Find>,
    /// Query detail: Run also asks for where the query spends its time (`detail: true`).
    pub detail: bool,
    /// The Data pane beside the editor.
    pub data: crate::dax_query_tools::DataPane,
    /// A character the editor scrolls into view on the next frame (a find match).
    pub reveal: Option<usize>,
    /// The editor's selection (tab id, characters) as last seen while it had the keyboard, or
    /// as a tool left it: egui drops it when the editor loses the keyboard.
    pub sel: Option<(u64, std::ops::Range<usize>)>,
    /// A Paste waiting for the clipboard (tab id, the read's slot).
    pub paste: Option<(u64, crate::canvas::ClipSlot)>,
    /// The snapshot's `dax_queries.generation` the tabs were loaded from.
    loaded: Option<u64>,
    /// The hash of the tabs the session has, and the hash and time of the last change seen.
    synced: Option<u64>,
    seen: Option<u64>,
    changed_at: f64,
}

impl QueryView {
    /// Makes a first tab when there is none and keeps `active` on a tab.
    pub fn ensure(&mut self, l: Lang) {
        if self.tabs.is_empty() {
            self.add(l, String::new());
        }
        self.active = self.active.min(self.tabs.len().saturating_sub(1));
    }

    /// The tab shown (a first one is made on demand).
    pub fn current(&mut self, l: Lang) -> Option<&mut QueryTab> {
        self.ensure(l);
        self.tabs.get_mut(self.active)
    }

    /// The tab shown, if any.
    pub fn active_tab(&self) -> Option<&QueryTab> {
        self.tabs.get(self.active)
    }

    /// A new tab `Query N` (the first free N) with `text`, shown; none past [`MAX_TABS`].
    pub fn add(&mut self, l: Lang, text: String) -> bool {
        if self.tabs.len() >= MAX_TABS {
            return false;
        }
        let prefix = l.t("Query", "Requête");
        let name = (1..=MAX_TABS + 1)
            .map(|n| format!("{prefix} {n}"))
            .find(|n| !self.tabs.iter().any(|t| t.name.eq_ignore_ascii_case(n)))
            .unwrap_or_else(|| prefix.to_string());
        self.next = self.next.wrapping_add(1);
        self.tabs.push(QueryTab {
            id: self.next,
            name,
            text,
            outcome: None,
            running: false,
            shown: 0,
            show_detail: false,
            note: None,
            diagnostics: Vec::new(),
            folding: crate::folding::Folding::default(),
            checked: None,
            seen: None,
            changed_at: f64::NEG_INFINITY,
        });
        self.active = self.tabs.len() - 1;
        self.focus = true;
        true
    }

    /// Closes the tab `id`; the last one closed leaves a new empty tab.
    pub fn close(&mut self, id: u64, l: Lang) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        self.tabs.remove(i);
        if self.active > i || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        if self.tabs.is_empty() {
            self.add(l, String::new());
        }
    }

    /// A copy of tab `id` after it (its text, not its results).
    pub fn duplicate(&mut self, id: u64, l: Lang) {
        let Some(text) = self.tabs.iter().find(|t| t.id == id).map(|t| t.text.clone()) else {
            return;
        };
        self.add(l, text);
    }

    /// Renames tab `id` (a blank name or one another tab has is refused).
    pub fn rename(&mut self, id: u64, name: &str) -> bool {
        let name: String = name.trim().chars().take(MAX_NAME).collect();
        if name.is_empty()
            || self
                .tabs
                .iter()
                .any(|t| t.id != id && t.name.eq_ignore_ascii_case(&name))
        {
            return false;
        }
        match self.tabs.iter_mut().find(|t| t.id == id) {
            Some(t) => {
                t.name = name;
                true
            }
            None => false,
        }
    }

    fn by_id(&mut self, id: u64) -> Option<&mut QueryTab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    /// The hash of the tabs as the session keeps them (names, texts, the tab shown).
    pub fn tabs_hash(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for t in &self.tabs {
            t.name.hash(&mut h);
            t.text.hash(&mut h);
        }
        self.active_tab().map(|t| t.name.as_str()).hash(&mut h);
        h.finish()
    }

    /// `dax.set_queries`'s parameters for the tabs.
    pub fn set_params(&self) -> Value {
        json!({
            "tabs": self.tabs.iter().map(|t| json!({"name": t.name, "text": t.text})).collect::<Vec<_>>(),
            "default_tab": self.active_tab().map(|t| t.name.clone()),
        })
    }

    /// Replaces the tabs with the file's (`dax_queries` of a snapshot): its tabs, the default one
    /// shown; an empty first tab when it has none.
    pub fn load(&mut self, dq: &Value, l: Lang) {
        self.tabs.clear();
        self.renaming = None;
        self.job = None;
        for t in dq
            .get("tabs")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(MAX_TABS)
        {
            let Some(name) = t.get("name").and_then(Value::as_str) else {
                continue;
            };
            let text = t.get("text").and_then(Value::as_str).unwrap_or("");
            if self.add(l, text.to_string())
                && let Some(last) = self.tabs.last_mut()
            {
                last.name = name.chars().take(MAX_NAME).collect();
            }
        }
        self.ensure(l);
        let default = dq.get("default_tab").and_then(Value::as_str);
        self.active = default
            .and_then(|d| self.tabs.iter().position(|t| t.name.eq_ignore_ascii_case(d)))
            .unwrap_or(0);
        self.loaded = dq.get("generation").and_then(Value::as_u64);
        let h = self.tabs_hash();
        self.synced = Some(h);
        self.seen = Some(h);
    }
}

/// Loads the file's tabs when the snapshot comes from a newly opened file.
pub fn adopt(app: &mut App) {
    let Some(dq) = app
        .loaded
        .as_ref()
        .and_then(|x| x.snap.get("dax_queries").cloned())
    else {
        return;
    };
    let generation = dq.get("generation").and_then(Value::as_u64);
    if generation.is_none() || app.cmd.dax_query.loaded == generation {
        return;
    }
    app.cmd.dax_query.load(&dq, app.lang);
}

/// Hands the tabs to the session when they differ from what it has (before a save, and a moment
/// after they change).
pub fn flush(app: &mut App) {
    adopt(app);
    let v = &app.cmd.dax_query;
    if v.loaded.is_none() || v.tabs.is_empty() || crate::ribbon::state(app, SET).is_err() {
        return;
    }
    let h = v.tabs_hash();
    if v.synced == Some(h) {
        return;
    }
    let params = v.set_params();
    app.cmd.dax_query.synced = Some(h);
    app.run(Call { id: SET, params }, Then::DaxQuery(Step::Sync));
}

/// The timed work of the view: the tabs to the session [`SYNC_AFTER`] after they change, the
/// shown tab's text checked [`CHECK_AFTER`] after it changes.
fn tick(app: &mut App, now: f64, ctx: &egui::Context) {
    let v = &mut app.cmd.dax_query;
    let h = v.tabs_hash();
    if v.seen != Some(h) {
        v.seen = Some(h);
        v.changed_at = now;
    }
    if v.synced != Some(h) {
        let wait = SYNC_AFTER - (now - v.changed_at);
        if wait > 0.0 {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait.min(2.0)));
        } else {
            flush(app);
        }
    }
    let check_ok = crate::ribbon::state(app, CHECK).is_ok();
    let active = app.cmd.dax_query.active;
    let Some(tab) = app.cmd.dax_query.tabs.get_mut(active) else {
        return;
    };
    let th = hash_of(&tab.text);
    if tab.seen != Some(th) {
        tab.seen = Some(th);
        tab.changed_at = now;
    }
    if tab.checked == Some(th) {
        return;
    }
    if tab.text.trim().is_empty() || !check_ok {
        tab.checked = Some(th);
        tab.diagnostics.clear();
        return;
    }
    let wait = CHECK_AFTER - (now - tab.changed_at);
    if wait > 0.0 {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait.min(1.0)));
        return;
    }
    tab.checked = Some(th);
    let (id, query) = (tab.id, tab.text.clone());
    app.run(
        Call {
            id: CHECK,
            params: json!({"query": query}),
        },
        Then::DaxQuery(Step::Check(id, th)),
    );
}

/// Format query of the tab shown.
pub fn format(app: &mut App) {
    let l = app.lang;
    let Some(tab) = app.cmd.dax_query.current(l) else {
        return;
    };
    if tab.text.trim().is_empty() {
        app.status = l
            .t("Write a DAX query first.", "Écrivez d'abord une requête DAX.")
            .to_string();
        return;
    }
    let (id, query) = (tab.id, tab.text.clone());
    let h = hash_of(&query);
    app.run(
        Call {
            id: FORMAT,
            params: json!({"query": query}),
        },
        Then::DaxQuery(Step::Format(id, h)),
    );
}

/// Cancel: stops the running query of the tab shown, on this computer or on a server, where `dax.cancel`
/// would wait behind it and could stop another person's. A query sent some other way is stopped by the
/// command.
pub fn cancel(app: &mut App) {
    let own = app
        .cmd
        .dax_query
        .active_tab()
        .and_then(|t| app.call_for(&Then::DaxQuery(Step::Run(t.id))));
    if let Some(tag) = own {
        app.cancel_call(tag);
        return;
    }
    app.run(
        Call {
            id: CANCEL,
            params: json!({}),
        },
        Then::DaxQuery(Step::Cancel),
    );
}

/// A `MEASURE Table[Name] =` or a `FUNCTION Name =` of the query's DEFINE block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lens {
    /// The measure's table (empty for a function).
    pub table: String,
    pub name: String,
    /// Byte offset of `MEASURE` or `FUNCTION`.
    pub at: usize,
    /// The model has a measure (a function) of that name.
    pub exists: bool,
    /// A `DEFINE FUNCTION` (a user-defined function), not a measure.
    pub function: bool,
}

/// The measures `text` defines (between DEFINE and the first EVALUATE), each with whether the
/// model in `snap` has one of that name. The engine's parser decides what is applied; this only
/// places the lenses.
pub fn lenses(text: &str, snap: Option<&Value>) -> Vec<Lens> {
    let toks = dax_text::lex(text);
    let word = |i: usize, w: &str| {
        toks.get(i).is_some_and(|t| {
            t.class == Class::Keyword
                && text
                    .get(t.range.clone())
                    .is_some_and(|s| s.eq_ignore_ascii_case(w))
        })
    };
    let Some(start) = (0..toks.len()).find(|i| word(*i, "DEFINE")) else {
        return Vec::new();
    };
    let model: Vec<String> = snap
        .and_then(|s| s.pointer("/model/tables"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|t| t.get("measures").and_then(Value::as_array))
        .flatten()
        .filter_map(|m| m.get("name").and_then(Value::as_str))
        .map(str::to_lowercase)
        .collect();
    let functions: Vec<String> = snap
        .and_then(|s| s.pointer("/model/functions"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| f.get("name").and_then(Value::as_str))
        .map(str::to_lowercase)
        .collect();
    let mut out = Vec::new();
    let mut i = start + 1;
    while i < toks.len() && !word(i, "EVALUATE") {
        if word(i, "FUNCTION")
            && let (Some(n), Some(eq)) = (toks.get(i + 1), toks.get(i + 2))
            && n.class == Class::Plain
            && text.get(eq.range.clone()) == Some("=")
        {
            let name = text.get(n.range.clone()).unwrap_or("").to_string();
            if !name.is_empty() && out.len() < 10_000 {
                out.push(Lens {
                    table: String::new(),
                    exists: functions.contains(&name.to_lowercase()),
                    name,
                    at: toks.get(i).map_or(0, |t| t.range.start),
                    function: true,
                });
            }
            i += 3;
            continue;
        }
        if word(i, "MEASURE")
            && let (Some(t), Some(c), Some(eq)) = (toks.get(i + 1), toks.get(i + 2), toks.get(i + 3))
            && t.class == Class::Table
            && c.class == Class::Column
            && text.get(eq.range.clone()) == Some("=")
        {
            let table = dax_text::unquote_table(text.get(t.range.clone()).unwrap_or(""));
            let raw = text.get(c.range.clone()).unwrap_or("");
            let name = raw
                .strip_prefix('[')
                .and_then(|r| r.strip_suffix(']'))
                .unwrap_or(raw)
                .replace("]]", "]");
            if !name.is_empty() && out.len() < 10_000 {
                let exists = model.contains(&name.to_lowercase());
                let at = toks.get(i).map_or(0, |t| t.range.start);
                out.push(Lens {
                    table,
                    name,
                    at,
                    exists,
                    function: false,
                });
            }
            i += 4;
            continue;
        }
        i += 1;
    }
    out
}

/// What a lens says: `Update model: Add new measure` or `… Overwrite measure` (`… function`
/// for a `DEFINE FUNCTION`).
pub fn lens_text(lens: &Lens, l: Lang) -> &'static str {
    match (lens.function, lens.exists) {
        (false, true) => l.t(
            "Update model: Overwrite measure",
            "Mettre à jour le modèle : remplacer la mesure",
        ),
        (false, false) => l.t(
            "Update model: Add new measure",
            "Mettre à jour le modèle : ajouter la mesure",
        ),
        (true, true) => l.t(
            "Update model: Overwrite function",
            "Mettre à jour le modèle : remplacer la fonction",
        ),
        (true, false) => l.t(
            "Update model: Add new function",
            "Mettre à jour le modèle : ajouter la fonction",
        ),
    }
}

/// A lens's accessible label: its text and the measure or function.
pub fn lens_label(lens: &Lens, l: Lang) -> String {
    format!("{} {}", lens_text(lens, l), lens.name)
}

/// The view's tool bar button for every lens.
pub fn apply_all_text(l: Lang) -> &'static str {
    l.t(
        "Update model with changes",
        "Mettre à jour le modèle avec les modifications",
    )
}

/// Run DAX query and Update model with changes, from the ribbon or the palette without a
/// query: open the view and act on its tab.
pub fn intercept(app: &mut App, id: &str, params: &Value) -> bool {
    if id == SET && params.get("tabs").is_none() {
        // the palette's Keep DAX query tabs: the view's tabs now
        app.cmd.dax_query.synced = None;
        flush(app);
        return true;
    }
    if id == DEFINE {
        // the Define quick queries: the query in a new tab of the view, run
        app.show_tab(View::Query);
        adopt(app);
        if params.get("table").is_none() && params.get("measure").is_none() {
            app.status = app
                .lang
                .t(
                    "Right-click a table or a measure in the Data pane to define its measures.",
                    "Cliquez avec le bouton droit sur une table ou une mesure du volet Données pour définir ses mesures.",
                )
                .to_string();
        } else {
            crate::dax_query_tools::define(app, params.clone());
        }
        return true;
    }
    if !matches!(id, RUN | APPLY | FORMAT) || params.get("query").is_some() {
        return false;
    }
    app.show_tab(View::Query);
    adopt(app);
    // the palette's form: Query detail on for this Run and the next ones
    if id == RUN && params.get("detail").and_then(Value::as_bool) == Some(true) {
        app.cmd.dax_query.detail = true;
    }
    match id {
        RUN => run(app),
        FORMAT => format(app),
        _ => apply(app, None),
    }
    true
}

/// Runs the tab shown (nothing for an empty query, with a word in the status bar).
pub fn run(app: &mut App) {
    let l = app.lang;
    let Some(tab) = app.cmd.dax_query.current(l) else {
        return;
    };
    if tab.text.trim().is_empty() {
        app.status = l
            .t("Write a DAX query first.", "Écrivez d'abord une requête DAX.")
            .to_string();
        return;
    }
    let (id, query) = (tab.id, tab.text.clone());
    tab.running = true;
    tab.note = None;
    let params = if app.cmd.dax_query.detail {
        json!({"query": query, "detail": true})
    } else {
        json!({"query": query})
    };
    let sent = app.run(Call { id: RUN, params }, Then::DaxQuery(Step::Run(id)));
    if !sent && let Some(t) = app.cmd.dax_query.by_id(id) {
        t.running = false;
    }
}

/// Update model for the measure or function `only` (`(name, is a function)`; every DEFINE MEASURE and
/// DEFINE FUNCTION when `None`) of the tab shown.
pub fn apply(app: &mut App, only: Option<(&str, bool)>) {
    let l = app.lang;
    let snap = app.loaded.as_ref().map(|x| x.snap.clone());
    let Some(tab) = app.cmd.dax_query.current(l) else {
        return;
    };
    if lenses(&tab.text, snap.as_deref()).is_empty() {
        app.status = l
            .t(
                "The query defines no measure or function (DEFINE MEASURE Table[Name] = …, DEFINE FUNCTION Name = …).",
                "La requête ne définit aucune mesure ni fonction (DEFINE MEASURE Table[Nom] = …, DEFINE FUNCTION Nom = …).",
            )
            .to_string();
        return;
    }
    let (id, query) = (tab.id, tab.text.clone());
    tab.note = None;
    let mut params = json!({"query": query});
    if let Some((name, function)) = only {
        params[if function { "functions" } else { "measures" }] = json!([name]);
    }
    app.run(Call { id: APPLY, params }, Then::DaxQuery(Step::Apply(id)));
}

/// The answer of a Run or an Update model, to its tab.
pub fn answer(app: &mut App, step: Step, r: Result<Value, String>) {
    let l = app.lang;
    match step {
        Step::Run(id) => {
            let Some(t) = app.cmd.dax_query.by_id(id) else {
                return;
            };
            t.running = false;
            t.shown = 0;
            let r = match r {
                Err(e) if e.contains(CANCELLED) => Err(l
                    .t("The query was cancelled.", "La requête a été annulée.")
                    .to_string()),
                r => r,
            };
            t.outcome = Some(match r {
                Ok(v) => Outcome::Rows {
                    results: v
                        .get("results")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .map(result)
                        .collect(),
                    elapsed_ms: v.get("elapsed_ms").and_then(Value::as_f64),
                    detail: v.get("detail").cloned(),
                },
                Err(e) => Outcome::Error(crate::app::clip(&e, 2000)),
            });
        }
        Step::Apply(id) => {
            let note = match r {
                Ok(v) => Note {
                    ok: true,
                    text: applied_text(&v, l),
                },
                Err(e) => Note {
                    ok: false,
                    text: crate::app::clip(&e, 2000),
                },
            };
            if note.ok {
                app.status = note.text.clone();
            }
            if let Some(t) = app.cmd.dax_query.by_id(id) {
                t.note = Some(note);
            }
        }
        Step::Check(id, h) => {
            let Some(t) = app.cmd.dax_query.by_id(id) else {
                return;
            };
            if hash_of(&t.text) != h {
                return;
            }
            let Ok(v) = r else { return };
            t.diagnostics = diagnostics(&v, l);
            app.cmd.dax_query.job = None;
        }
        Step::Format(id, h) => {
            let Some(t) = app.cmd.dax_query.by_id(id) else {
                return;
            };
            match r {
                Ok(v) => {
                    // a text typed meanwhile wins
                    if hash_of(&t.text) == h
                        && let Some(q) = v.get("query").and_then(Value::as_str)
                    {
                        if q != t.text {
                            t.text = q.to_string();
                        }
                        app.status = l.t("Query formatted.", "Requête mise en forme.").to_string();
                    }
                }
                Err(e) => {
                    t.note = Some(Note {
                        ok: false,
                        text: crate::app::clip(&e, 2000),
                    });
                }
            }
        }
        Step::Cancel => {
            if let Err(e) = r {
                app.status = crate::app::clip(&e, 400);
            }
        }
        Step::Sync => {
            if let Err(e) = r {
                // sent again after the next change
                app.cmd.dax_query.synced = None;
                app.status = crate::app::clip(&e, 400);
            }
        }
        Step::Define => match r.map(|v| v.get("query").and_then(Value::as_str).map(str::to_string)) {
            Ok(Some(q)) => crate::dax_query_tools::quick(app, q),
            Ok(None) => {}
            Err(e) => app.status = crate::app::clip(&e, 400),
        },
    }
}

/// The engine's text of a cancelled evaluation (`bicraft_engine::CANCELLED`; the UI does not
/// link the engine).
pub const CANCELLED: &str = "cancelled by the client";

/// `dax.validate_query`'s diagnostics (the first 50).
fn diagnostics(v: &Value, l: Lang) -> Vec<crate::formula::Diag> {
    v.get("diagnostics")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(50)
        .map(|d| {
            let n = |p: &str| d.pointer(p).and_then(Value::as_u64).unwrap_or(0);
            let start = usize::try_from(n("/span/start")).unwrap_or(0);
            let end = usize::try_from(n("/span/end")).unwrap_or(0);
            crate::formula::Diag {
                message: crate::engine_words::said(
                    l,
                    d.get("message").and_then(Value::as_str).unwrap_or_default(),
                )
                .into_owned(),
                span: start..end.max(start),
                line: n("/line"),
                column: n("/column"),
                error: d.get("severity").and_then(Value::as_str) != Some("warning"),
            }
        })
        .collect()
}

/// The first error's bytes (underlined), when they are in `text`.
pub fn underline(diags: &[crate::formula::Diag], text: &str) -> Option<std::ops::Range<usize>> {
    let d = diags.iter().find(|d| d.error)?;
    let end = d.span.end.min(text.len());
    let start = d.span.start.min(end);
    // an empty span (at the end of the text): the character before it
    let start = if start == end {
        text.get(..end)
            .and_then(|s| s.char_indices().last())
            .map_or(start, |(i, _)| i)
    } else {
        start
    };
    (start < end && text.is_char_boundary(start) && text.is_char_boundary(end)).then_some(start..end)
}

/// One `dax.evaluate` result as a grid (`{columns, rows, row_count, truncated}`).
fn result(v: &Value) -> Res {
    let grid = answer::Answer::new(v).grids.into_iter().next();
    let rows = grid.as_ref().map_or(0, |g| g.rows.len());
    Res {
        row_count: v
            .get("row_count")
            .and_then(Value::as_u64)
            .map_or(rows, |n| usize::try_from(n).unwrap_or(usize::MAX)),
        truncated: v.get("truncated").and_then(Value::as_bool).unwrap_or(false),
        past: json!({"past_currency": v.get("past_currency")}),
        grid,
    }
}

/// `2 measures added, 1 overwritten` in the window's language.
fn applied_text(v: &Value, l: Lang) -> String {
    let n = |k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0);
    let (added, updated, unchanged) = (n("added"), n("updated"), n("unchanged"));
    // the functions added, counted apart from the measures
    let functions = v
        .get("changes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|c| c.get("function").is_some() && c.get("action").and_then(Value::as_str) == Some("added"))
        .count();
    let functions = u64::try_from(functions).unwrap_or(u64::MAX);
    let added = added.saturating_sub(functions);
    let mut parts = Vec::new();
    if functions > 0 {
        parts.push(crate::trn!(
            l,
            functions,
            ["{n} function added", "{n} functions added"],
            ["{n} fonction ajoutée", "{n} fonctions ajoutées"]
        ));
    }
    if added > 0 {
        parts.push(crate::trn!(
            l,
            added,
            ["{n} measure added", "{n} measures added"],
            ["{n} mesure ajoutée", "{n} mesures ajoutées"]
        ));
    }
    if updated > 0 {
        parts.push(crate::trn!(
            l,
            updated,
            ["{n} overwritten", "{n} overwritten"],
            ["{n} remplacée", "{n} remplacées"]
        ));
    }
    if unchanged > 0 {
        parts.push(crate::tr!(
            l,
            "{unchanged} already in the model",
            "{unchanged} déjà dans le modèle",
            unchanged
        ));
    }
    if parts.is_empty() {
        return l.t("Nothing to update.", "Rien à mettre à jour.").to_string();
    }
    let mut s = parts.join(", ");
    s.push('.');
    crate::tr!(l, "Model updated: {s}", "Modèle mis à jour : {s}", s)
}

/// The editor's id for tab `tab_id`.
pub fn editor_id(tab_id: u64) -> Id {
    Id::unique(("bicraft-dax-query-editor", tab_id))
}

/// The view's keys, even while the editor has the focus: Ctrl+Enter and F5 run the tab shown,
/// Ctrl+/ comments or uncomments the selected lines, Ctrl+F opens find, Ctrl+H find and
/// replace.
pub fn keys(app: &mut App, ui: &Ui) -> bool {
    use egui::{Key, Modifiers};
    if app.tab != View::Query || app.form.is_some() || app.palette.is_some() || app.confirm.is_some() {
        return false;
    }
    let (go, comment, find, replace) = ui.input_mut(|i| {
        (
            i.consume_key(Modifiers::COMMAND, Key::Enter) || i.consume_key(Modifiers::NONE, Key::F5),
            // with Shift held too (egui matches logically), as AZERTY types `/`
            i.consume_key(Modifiers::COMMAND, Key::Slash),
            i.consume_key(Modifiers::COMMAND, Key::F),
            i.consume_key(Modifiers::COMMAND, Key::H),
        )
    });
    if go {
        run(app);
    }
    if comment {
        crate::dax_query_tools::comment(app, Pad::Dax, crate::dax_query_tools::Comments::Toggle);
    }
    if find || replace {
        crate::dax_query_tools::open_find(app, Pad::Dax, replace);
    }
    go || comment || find || replace
}

// --- drawing --------------------------------------------------------------------------------

/// What a click asked for (done after drawing).
enum Act {
    None,
    Run,
    Apply(Option<(String, bool)>),
    Format,
    Cancel,
    DataPane,
    /// A Data pane field dropped at character `.0`: its reference `.1` inserted there.
    Drop(usize, String),
}

/// Height of the find row.
const FIND_H: f32 = 34.0;
/// Width of the Data pane, and the narrowest view that shows it.
const PANE_W: f32 = 250.0;
const PANE_MIN_VIEW: f32 = 640.0;

/// The view: the tool bar, the find row, the editor with its lenses, the results, the Data pane,
/// the tab strip.
pub fn show(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let snap = app.loaded.as_ref().map(|x| x.snap.clone());
    adopt(app);
    app.cmd.dax_query.ensure(l);
    let now = ui.input(|i| i.time);
    tick(app, now, ui.ctx());
    crate::dax_query_tools::poll_paste(app, Pad::Dax);
    let rect = ui.max_rect();
    let bar = Rect::from_min_size(rect.min, vec2(rect.width(), BAR_H));
    let strip = Rect::from_min_max(pos2(rect.min.x, rect.max.y - TABS_H), rect.max);
    let middle = Rect::from_min_max(pos2(rect.min.x, bar.max.y), pos2(rect.max.x, strip.min.y));
    let pane_w = if !app.cmd.dax_query.data.hidden && middle.width() >= PANE_MIN_VIEW {
        PANE_W
    } else {
        0.0
    };
    let body = Rect::from_min_max(middle.min, pos2(middle.max.x - pane_w, middle.max.y));
    let find_h = if app.cmd.dax_query.find.is_some() {
        FIND_H
    } else {
        0.0
    };
    let editor_h = ((body.height() - find_h) * 0.45).clamp(80.0, 520.0);
    let editor = Rect::from_min_size(
        body.min + vec2(12.0, 8.0 + find_h),
        vec2((body.width() - 24.0).max(40.0), editor_h),
    );
    let results = Rect::from_min_max(
        pos2(body.min.x + 12.0, editor.max.y + 10.0),
        pos2(body.max.x - 12.0, (body.max.y - 4.0).max(editor.max.y + 10.0)),
    );
    let lens_list = app
        .cmd
        .dax_query
        .active_tab()
        .map(|q| lenses(&q.text, snap.as_deref()))
        .unwrap_or_default();
    let mut act = Act::None;
    ui.painter().rect_filled(bar, CornerRadius::ZERO, t.chrome);
    ui.painter()
        .hline(bar.x_range(), bar.max.y - 0.5, Stroke::new(1.0, t.separator));
    let mut bui = ui.new_child(egui::UiBuilder::new().max_rect(bar.shrink2(vec2(12.0, 6.0))));
    tool_bar(app, &mut bui, lens_list.len(), &mut act);
    if find_h > 0.0 {
        let row = Rect::from_min_size(
            body.min + vec2(12.0, 4.0),
            vec2((body.width() - 24.0).max(40.0), find_h - 4.0),
        );
        let mut fui = ui.new_child(egui::UiBuilder::new().max_rect(row));
        crate::dax_query_tools::find_row(app, &mut fui, Pad::Dax);
    }
    if pane_w > 0.0 {
        let pane = Rect::from_min_max(pos2(body.max.x, middle.min.y), middle.max);
        ui.painter().rect_filled(pane, CornerRadius::ZERO, t.chrome);
        ui.painter()
            .vline(pane.min.x + 0.5, pane.y_range(), Stroke::new(1.0, t.separator));
        let mut pui = ui.new_child(egui::UiBuilder::new().max_rect(pane.shrink2(vec2(10.0, 8.0))));
        crate::dax_query_tools::data_pane(app, &mut pui, snap.as_deref());
    }
    let mut eui = ui.new_child(egui::UiBuilder::new().max_rect(editor));
    editor_ui(app, &mut eui, editor, &lens_list, &mut act);
    let mut rui = ui.new_child(egui::UiBuilder::new().max_rect(results));
    results_ui(app, &mut rui, results);
    ui.painter().rect_filled(strip, CornerRadius::ZERO, t.chrome);
    ui.painter()
        .hline(strip.x_range(), strip.min.y + 0.5, Stroke::new(1.0, t.separator));
    let mut sui = ui.new_child(egui::UiBuilder::new().max_rect(strip.shrink2(vec2(8.0, 2.0))));
    tab_strip(app, &mut sui);
    match act {
        Act::None => {}
        Act::Run => run(app),
        Act::Apply(only) => apply(app, only.as_ref().map(|(n, f)| (n.as_str(), *f))),
        Act::Format => format(app),
        Act::Cancel => cancel(app),
        Act::DataPane => {
            let d = &mut app.cmd.dax_query.data;
            d.hidden = !d.hidden;
        }
        Act::Drop(c, text) => {
            if let Some(id) = app.cmd.dax_query.active_tab().map(|q| q.id) {
                app.cmd.dax_query.sel = Some((id, c..c));
                crate::dax_query_tools::insert(app, &text);
            }
        }
    }
}

/// Run, Update model with changes, and the running mark.
fn tool_bar(app: &mut App, ui: &mut Ui, lenses: usize, act: &mut Act) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let run_ok = crate::ribbon::state(app, RUN);
    let apply_ok = crate::ribbon::state(app, APPLY);
    let empty = app
        .cmd
        .dax_query
        .active_tab()
        .is_none_or(|q| q.text.trim().is_empty());
    let running = app.cmd.dax_query.active_tab().is_some_and(|q| q.running);
    widgets::strip(ui, "bicraft-dax-query-tools", |ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let why = match &run_ok {
            Err(e) => e.clone(),
            Ok(()) => l
                .t("Write a DAX query first", "Écrivez d'abord une requête DAX")
                .to_string(),
        };
        let r = widgets::primary(ui, l.t("Run", "Exécuter"), run_ok.is_ok() && !empty, &why);
        if r.on_hover_text(crate::chord_label::label(
            l.t(
                "Run the query (Ctrl+Enter, F5)",
                "Exécuter la requête (Ctrl+Entrée, F5)",
            ),
            ui.ctx().os(),
        ))
        .clicked()
        {
            *act = Act::Run;
        }
        let label = format!("{} ({lenses})", apply_all_text(l));
        let enabled = apply_ok.is_ok() && lenses > 0;
        let tip = match &apply_ok {
            Err(e) => e.clone(),
            Ok(()) if lenses == 0 => l
                .t(
                    "Define measures or functions in the query first (DEFINE MEASURE Table[Name] = …)",
                    "Définissez d'abord des mesures ou des fonctions dans la requête (DEFINE MEASURE Table[Nom] = …)",
                )
                .to_string(),
            Ok(()) => l
                .t(
                    "Add or overwrite every measure the query defines, in one step",
                    "Ajouter ou remplacer chaque mesure définie par la requête, en une étape",
                )
                .to_string(),
        };
        let r = widgets::small_button(ui, Icon::Measure, &label, enabled, false);
        if r.on_hover_text(tip).clicked() && enabled {
            *act = Act::Apply(None);
        }
        let format_ok = crate::ribbon::state(app, FORMAT);
        let enabled = format_ok.is_ok() && !empty;
        let r = widgets::small_button(ui, Icon::Format, l.t("Format", "Mettre en forme"), enabled, false);
        let tip = match &format_ok {
            Err(e) => e.clone(),
            Ok(()) if empty => l.t("The query is empty.", "La requête est vide.").to_string(),
            Ok(()) => l
                .t(
                    "Lay the query out: one clause per line, long calls broken (comments kept)",
                    "Mettre la requête en page : une clause par ligne, les appels longs coupés (commentaires gardés)",
                )
                .to_string(),
        };
        if r.on_hover_text(tip).clicked() && enabled {
            *act = Act::Format;
        }
        crate::dax_query_tools::edit_buttons(app, ui, Pad::Dax);
        let shown = !app.cmd.dax_query.data.hidden;
        let r = widgets::small_button(ui, Icon::Table, l.t("Data pane", "Volet Données"), true, shown);
        widgets::switches(&r, shown);
        let tip = l.t(
            "Show or hide the model's tables, columns and measures",
            "Afficher ou masquer les tables, colonnes et mesures du modèle",
        );
        if r.on_hover_text(tip).clicked() {
            *act = Act::DataPane;
        }
        if running {
            let cancel_state = crate::ribbon::state(app, CANCEL);
            let cancel_ok = cancel_state.is_ok();
            let r = widgets::small_button(ui, Icon::Close, l.t("Cancel", "Annuler"), cancel_ok, false);
            let r = crate::panes::reason(r, l, &cancel_state);
            if r.on_hover_text(l.t("Stop the running query", "Arrêter la requête en cours"))
                .clicked()
                && cancel_ok
            {
                *act = Act::Cancel;
            }
            ui.spinner();
            ui.label(RichText::new(l.t("Running…", "Exécution…")).color(t.text_dim));
        }
    });
}

/// The editor of the tab shown, its colours from the formula bar's, a lens on its own line above
/// each DEFINE MEASURE (at the line's right end when the line has no blank to make room), and
/// the Data pane's fields dropped where they are released.
fn editor_ui(app: &mut App, ui: &mut Ui, rect: Rect, lens_list: &[Lens], act: &mut Act) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let ctx = ui.ctx().clone();
    let apply_ok = crate::ribbon::state(app, APPLY).is_ok();
    let known = crate::formula::functions(app);
    let snap = app.loaded.as_ref().map(|x| x.snap.clone());
    let v = &mut app.cmd.dax_query;
    let Some(tab_id) = v.active_tab().map(|q| q.id) else {
        return;
    };
    let id = editor_id(tab_id);
    // a click elsewhere (a Data pane row, a tool bar button) takes the focus in its own frame:
    // the editor takes it back on the next one
    let clicking = ctx.input(|i| i.pointer.any_pressed() || i.pointer.any_released());
    if v.focus && clicking {
        ctx.request_repaint();
    } else if v.focus {
        ctx.memory_mut(|m| m.request_focus(id));
        v.focus = false;
        // the selection a tool left, or the one the editor had before it lost the keyboard
        if let Some((_, r)) = v.sel.clone().filter(|(t, _)| *t == tab_id) {
            crate::dax_query_tools::select(&ctx, id, r);
        }
    }
    let focused = ctx.memory(|m| m.has_focus(id));
    let dark = t.dark;
    let QueryView {
        tabs,
        active,
        job,
        find,
        reveal,
        sel,
        ..
    } = v;
    let find = find.clone();
    let reveal = reveal.take();
    let Some(tab) = tabs.get_mut(*active) else {
        return;
    };
    // the first error of the last check, while the text is the one checked
    let under = if tab.checked == Some(hash_of(&tab.text)) {
        underline(&tab.diagnostics, &tab.text)
    } else {
        None
    };
    let checked = tab.checked;
    let folding = &mut tab.folding;
    folding.follow(&tab.text);
    if let Some(c) = reveal {
        folding.show(&tab.text, dax_text::byte_of_char(&tab.text, c));
    }
    if focused
        && let Some(r) = egui::text_edit::TextEditState::load(&ctx, id).and_then(|s| s.cursor.char_range())
    {
        let at = dax_text::byte_of_char(&tab.text, r.primary.index.0);
        if let Some(to) = folding.keys(ui, &tab.text, at) {
            let c = dax_text::char_of_byte(&tab.text, to);
            crate::dax_query_tools::select(&ctx, id, c..c);
        }
    }
    let left = match folding.regions().is_empty() {
        true => 0.0,
        false => crate::folding::GUTTER,
    };
    let folding = std::cell::RefCell::new(std::mem::take(&mut tab.folding));
    let mut fold: Option<usize> = None;
    let mut cursor: Option<usize> = None;
    let mut layouter = |ui: &Ui, buf: &dyn egui::TextBuffer, wrap: f32| -> Arc<Galley> {
        let s = buf.as_str();
        let under = under
            .clone()
            .filter(|u| u.end <= s.len() && checked == Some(hash_of(s)));
        let mut hs = std::collections::hash_map::DefaultHasher::new();
        s.hash(&mut hs);
        wrap.to_bits().hash(&mut hs);
        dark.hash(&mut hs);
        under.hash(&mut hs);
        find.hash(&mut hs);
        let hidden = crate::folding::hidden_in(&folding, s);
        hidden.hash(&mut hs);
        let key = hs.finish();
        crate::laid_text::layout(ui, job, key, || {
            let t = Tokens::get(ui.ctx());
            let marks = crate::dax_query_tools::marks(find.as_ref(), s, &t);
            let mut j = crate::formula::job_marked(s, &t, under, wrap, &marks);
            // room above each DEFINE MEASURE line for its lens
            let lifts: Vec<std::ops::Range<usize>> = lenses(s, None)
                .iter()
                .filter_map(|x| crate::dax_query_tools::lift_range(s, x.at))
                .collect();
            let tall =
                ui.fonts_mut(|f| f.row_height(&crate::formula::mono())) + crate::dax_query_tools::LENS_GAP;
            crate::dax_query_tools::lift(&mut j, &lifts, tall);
            crate::folding::hide(&mut j, &hidden);
            j
        })
    };
    let inner = rect.shrink(1.0);
    let mut out = None;
    egui::Frame::NONE
        .fill(t.field_bg)
        .stroke(Stroke::new(1.0, if focused { t.ring } else { t.border }))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(egui::Margin::same(6))
        .show(ui, |ui| {
            ui.set_min_size(rect.size() - vec2(14.0, 14.0));
            egui::ScrollArea::both()
                .id_salt(("bicraft-dax-query-scroll", tab_id))
                .max_height(rect.height() - 14.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let margin = egui::Margin {
                        left: left as i8,
                        ..egui::Margin::ZERO
                    };
                    let o = egui::Frame::NONE.inner_margin(margin).show(ui, |ui| {
                        crate::text_box::TextEdit::multiline(&mut tab.text)
                        .id(id)
                        .font(crate::formula::mono())
                        .code_editor()
                        .frame(egui::Frame::NONE)
                        .desired_width(f32::INFINITY)
                        .desired_rows(8)
                        // a click under the last line is in the box too
                        .min_size(vec2(0.0, rect.height() - 14.0))
                        .hint_text(l.t(
                            "Write a DAX query: EVALUATE and a table expression, DEFINE MEASURE blocks before it",
                            "Écrivez une requête DAX : EVALUATE et une expression de table, les blocs DEFINE MEASURE avant",
                        ))
                        .layouter(&mut layouter)
                        .show(ui)
                    });
                    let o = o.inner;
                    o.response.response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::TextInput, true, l.t("DAX query", "Requête DAX"))
                    });
                    fold = crate::folding::gutter(ui, id, &folding, &tab.text, &o.galley, o.galley_pos, l);
                    cursor = o.cursor_range.map(|r| r.primary.index.0);
                    if focused && let Some(r) = o.cursor_range {
                        let (a, b) = (r.secondary.index.0, r.primary.index.0);
                        *sel = Some((tab_id, a.min(b)..a.max(b)));
                    }
                    if let Some(c) = reveal {
                        let at = o.galley.pos_from_cursor(CCursor::new(c));
                        ui.scroll_to_rect(at.translate(o.galley_pos.to_vec2()).expand(8.0), None);
                    }
                    let look = crate::dax_help::Lookup {
                        text: &tab.text,
                        snap: snap.as_deref(),
                        known: &known.0,
                    };
                    crate::dax_help::editor_ui(&o, &look, focused, id, &t, l);
                    // a Data pane field dragged in: a caret where it would land, and dropped,
                    // its reference inserted there
                    let resp = &o.response.response;
                    let at_pointer = |p: egui::Pos2| crate::caret::cursor_at(&o.galley, p - o.galley_pos);
                    if resp
                        .dnd_hover_payload::<crate::dax_query_tools::FieldDrag>()
                        .is_some()
                        && let Some(p) = ctx.pointer_hover_pos()
                    {
                        let r = o
                            .galley
                            .pos_from_cursor(at_pointer(p))
                            .translate(o.galley_pos.to_vec2());
                        ui.painter()
                            .vline(r.min.x, r.y_range(), Stroke::new(2.0, t.ring));
                    }
                    if let Some(drag) = resp.dnd_release_payload::<crate::dax_query_tools::FieldDrag>()
                        && let Some(p) = ctx.pointer_interact_pos()
                    {
                        *act = Act::Drop(at_pointer(p).index.0, drag.0.clone());
                    }
                    out = Some((o.galley_pos, o.galley.clone()));
                });
        });
    tab.folding = folding.into_inner();
    let Some((at, galley)) = out else { return };
    // the cursor does not stay in what is folded away, and unfolds what it goes into
    let inside = cursor.map(|c| dax_text::byte_of_char(&tab.text, c));
    if let Some(head) = fold {
        tab.folding.toggle(head);
        if let Some(to) = inside.and_then(|b| tab.folding.out_of(&tab.text, b)) {
            let c = dax_text::char_of_byte(&tab.text, to);
            crate::dax_query_tools::select(&ctx, id, c..c);
        }
        ctx.request_repaint();
    } else if let Some(b) = inside
        && tab.folding.show(&tab.text, b)
    {
        ctx.request_repaint();
    }
    let text = tab.text.clone();
    let font = theme::font(11.0);
    for lens in lens_list {
        if tab.folding.out_of(&text, lens.at).is_some() {
            continue;
        }
        let ci = dax_text::char_of_byte(&text, lens.at);
        let row = galley.pos_from_cursor(CCursor::new(ci));
        let y = at.y + row.center().y;
        if y < inner.min.y + 10.0 || y > inner.max.y - 10.0 {
            continue;
        }
        let label = lens_text(lens, l);
        let w = ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), font.clone(), t.text).size().x) + 30.0;
        let r = if crate::dax_query_tools::lift_range(&text, lens.at).is_some() {
            // on its own line above the measure, from MEASURE's column
            let gap = crate::dax_query_tools::LENS_GAP;
            Rect::from_min_size(pos2(at.x + row.min.x, at.y + row.min.y + 1.0), vec2(w, gap - 3.0))
        } else {
            let lh = (row.height() - 1.0).clamp(12.0, 20.0);
            Rect::from_min_size(pos2(inner.max.x - w - 16.0, y - lh / 2.0), vec2(w, lh))
        };
        if r.min.y < inner.min.y - 2.0 {
            continue;
        }
        let sense = if apply_ok { Sense::click() } else { Sense::hover() };
        let resp = ui.interact(
            r,
            Id::unique(("bicraft-dax-lens", tab_id, lens.name.as_str())),
            sense,
        );
        let p = ui.painter().with_clip_rect(inner);
        let fill = if resp.hovered() && apply_ok {
            t.hover
        } else {
            t.card
        };
        p.rect_filled(r, CornerRadius::same(7), fill);
        p.rect_stroke(
            r,
            CornerRadius::same(7),
            Stroke::new(1.0, t.border),
            egui::StrokeKind::Inside,
        );
        let ink = if apply_ok { t.text } else { t.disabled };
        icons::paint(
            &p,
            Rect::from_center_size(pos2(r.min.x + 13.0, r.center().y), vec2(12.0, 12.0)),
            Icon::Measure,
            ink,
            !apply_ok,
        );
        p.text(
            pos2(r.min.x + 23.0, r.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            font.clone(),
            ink,
        );
        let full = lens_label(lens, l);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, apply_ok, &full));
        let tip = if lens.function {
            format!("{label} {}", lens.name)
        } else {
            format!("{label} {}[{}]", lens.table, lens.name)
        };
        if resp.on_hover_text(tip).clicked() && apply_ok {
            *act = Act::Apply(Some((lens.name.clone(), lens.function)));
        }
    }
}

/// The last Update model's answer, then the results of the last Run: the result picked (when
/// there are several), its row count and the grid, or the error.
fn results_ui(app: &mut App, ui: &mut Ui, rect: Rect) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    // view state like the Data pane: Run then asks for the query detail too (above the results,
    // where it stays in view whatever the tool bar's width in the language)
    let on = app.cmd.dax_query.detail;
    let r = widgets::small_button(
        ui,
        Icon::Analytics,
        l.t("Query detail", "Détail de la requête"),
        true,
        on,
    );
    widgets::switches(&r, on);
    let tip = l.t(
        "Also measure where the query spends its time: the column-store requests and the rest of the evaluation",
        "Mesurer aussi où la requête passe son temps : les requêtes au stockage en colonnes et le reste de son évaluation",
    );
    if r.on_hover_text(tip).clicked() {
        app.cmd.dax_query.detail = !on;
    }
    ui.add_space(4.0);
    // rows nobody allowed yet: the way to them, not the engine's refusal
    let refused = app.cmd.dax_query.active_tab().and_then(|x| match &x.outcome {
        Some(Outcome::Error(e)) => Some(e.clone()),
        _ => None,
    });
    if let Some(way) = refused.and_then(|e| crate::data_age::unread(app, &e)) {
        crate::data_age::unread_note(app, ui, way);
        return;
    }
    let v = &mut app.cmd.dax_query;
    let Some(tab) = v.tabs.get_mut(v.active) else {
        return;
    };
    let tab_id = tab.id;
    // the check's first error, unless a Run or an Update model already tells one
    let told = matches!(tab.outcome, Some(Outcome::Error(_))) || tab.note.as_ref().is_some_and(|n| !n.ok);
    if !told
        && tab.checked == Some(hash_of(&tab.text))
        && let Some(d) = tab.diagnostics.iter().find(|d| d.error)
    {
        let text = crate::tr!(
            l,
            "Line {line}, column {column}: {message}",
            "Ligne {line}, colonne {column} : {message}",
            line = d.line,
            column = d.column,
            message = d.message
        );
        status_line(ui, &t, false, &text, l);
        ui.add_space(6.0);
    }
    if let Some(n) = &tab.note {
        status_line(ui, &t, n.ok, &n.text, l);
        ui.add_space(6.0);
    }
    let Some(outcome) = tab.outcome.as_mut() else {
        if !tab.running {
            ui.label(
                RichText::new(crate::chord_label::label(
                    l.t(
                        "Run the query to see its results here (Ctrl+Enter or F5).",
                        "Exécutez la requête pour voir ses résultats ici (Ctrl+Entrée ou F5).",
                    ),
                    ui.ctx().os(),
                ))
                .color(t.text_dim),
            );
        }
        return;
    };
    let (results, elapsed, detail) = match outcome {
        Outcome::Error(e) => {
            status_line(ui, &t, false, e, l);
            return;
        }
        Outcome::Rows {
            results,
            elapsed_ms,
            detail,
        } => (results, *elapsed_ms, detail.as_ref()),
    };
    // Results or Query detail, when the run returned a detail
    if let Some(d) = detail {
        ui.horizontal(|ui| {
            if ui
                .selectable_label(!tab.show_detail, l.t("Results", "Résultats"))
                .clicked()
            {
                tab.show_detail = false;
            }
            if ui
                .selectable_label(tab.show_detail, l.t("Time and requests", "Temps et requêtes"))
                .clicked()
            {
                tab.show_detail = true;
            }
        });
        if tab.show_detail {
            crate::query_detail::show(ui, &t, l, d, ("dax-query", tab_id));
            return;
        }
    }
    if results.is_empty() {
        ui.label(
            RichText::new(l.t(
                "The query returned no table.",
                "La requête n'a renvoyé aucune table.",
            ))
            .color(t.text_dim),
        );
        return;
    }
    if results.len() > 1 {
        ui.horizontal(|ui| {
            for k in 0..results.len() {
                let name = crate::tr!(l, "Result {k}", "Résultat {k}", k = k + 1);
                if ui.selectable_label(tab.shown == k, name).clicked() {
                    tab.shown = k;
                }
            }
        });
    }
    let k = tab.shown.min(results.len() - 1);
    let Some(res) = results.get_mut(k) else { return };
    let shown = res.grid.as_ref().map_or(0, |g| g.rows.len());
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
        icons::paint(ui.painter(), r, Icon::Table, t.text_dim, false);
        ui.label(RichText::new(row_summary(res.row_count, res.truncated, shown, l)).color(t.text));
        if let Some(ms) = elapsed.filter(|m| m.is_finite()) {
            ui.label(RichText::new(format!("· {ms:.0} ms")).color(t.text_dim));
        }
    });
    crate::past_currency::show(ui, crate::past_currency::said(&res.past, l).as_deref(), t.text);
    ui.add_space(2.0);
    let max_h = (rect.max.y - ui.cursor().min.y - 32.0).max(answer::ROW_H * 4.0);
    match res.grid.as_mut() {
        Some(g) => answer::grid(ui, g, Id::unique(("bicraft-dax-grid", tab_id, k)), max_h, &t, l),
        None => {
            ui.label(RichText::new(l.t("(no columns)", "(aucune colonne)")).color(t.text_faint));
        }
    }
}

/// `12 rows` (with how many are shown when the result was cut).
pub fn row_summary(rows: usize, truncated: bool, shown: usize, l: Lang) -> String {
    let mut s = answer::rows_text(rows, l);
    if truncated {
        let k = answer::count(shown, l);
        s.push_str(&crate::tr!(
            l,
            ", the first {k} shown",
            ", les {k} premières affichées",
            k
        ));
    }
    s
}

/// A message with its icon and its word (an error is never told by colour alone).
fn status_line(ui: &mut Ui, t: &Tokens, ok: bool, text: &str, l: Lang) {
    egui::Frame::NONE
        .fill(if ok { t.card } else { t.err_soft })
        .stroke(Stroke::new(1.0, if ok { t.card_border } else { t.err_soft }))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                let (icon, ink, word, color) = if ok {
                    (Icon::Check, t.ok, l.t("Done", "Terminé"), t.text)
                } else {
                    (Icon::Warning, t.err, l.t("Error", "Erreur"), t.err_text)
                };
                let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                icons::paint(ui.painter(), r, icon, ink, false);
                ui.label(RichText::new(word).font(theme::bold(13.0)).color(color));
                ui.add(egui::Label::new(RichText::new(text).color(color)).wrap());
            });
        });
}

/// What the tab strip asked for (done after drawing).
#[derive(Default)]
struct StripAct {
    select: Option<usize>,
    close: Option<u64>,
    duplicate: Option<u64>,
    /// Start renaming, or the name being typed.
    renaming: Option<(u64, String)>,
    commit: Option<(u64, String)>,
    cancel: bool,
    add: bool,
}

/// The query tabs: a click shows one, a double click or its menu renames it, its menu duplicates
/// or closes it, × closes it, + adds one.
fn tab_strip(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let mut a = StripAct::default();
    let v = &app.cmd.dax_query;
    egui::ScrollArea::horizontal()
        .id_salt("bicraft-dax-tabs")
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (i, q) in v.tabs.iter().enumerate() {
                    if let Some((rid, name)) = &v.renaming
                        && *rid == q.id
                    {
                        let mut name = name.clone();
                        let r = ui.add(crate::text_box::TextEdit::singleline(&mut name).desired_width(140.0));
                        let r = r.on_hover_text(l.t(
                            "Enter to rename, Esc to cancel",
                            "Entrée pour renommer, Échap pour annuler",
                        ));
                        r.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::Role::TextInput,
                                true,
                                l.t("Query name", "Nom de la requête"),
                            )
                        });
                        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            a.cancel = true;
                        } else if r.lost_focus() {
                            a.commit = Some((q.id, name));
                        } else {
                            if !r.has_focus() {
                                r.request_focus();
                            }
                            a.renaming = Some((q.id, name));
                        }
                        continue;
                    }
                    let r = widgets::tab(ui, &crate::app::clip(&q.name, 40), i == v.active, false);
                    if r.double_clicked() {
                        a.renaming = Some((q.id, q.name.clone()));
                    } else if r.clicked() {
                        a.select = Some(i);
                    }
                    crate::keyboard::context_menu(&r, |ui| {
                        if ui.button(l.t("Rename", "Renommer")).clicked() {
                            a.renaming = Some((q.id, q.name.clone()));
                            ui.close();
                        }
                        if ui.button(l.t("Duplicate", "Dupliquer")).clicked() {
                            a.duplicate = Some(q.id);
                            ui.close();
                        }
                        if ui.button(l.t("Close", "Fermer")).clicked() {
                            a.close = Some(q.id);
                            ui.close();
                        }
                    });
                    let (cr, cresp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                    if cresp.hovered() {
                        ui.painter().rect_filled(cr, CornerRadius::same(4), t.hover);
                    }
                    icons::paint(ui.painter(), cr.shrink(4.0), Icon::Close, t.text_dim, false);
                    let tip = crate::tr!(l, "Close {name}", "Fermer {name}", name = q.name);
                    cresp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &tip));
                    if cresp.on_hover_text(tip.clone()).clicked() {
                        a.close = Some(q.id);
                    }
                    ui.add_space(8.0);
                }
                let full = v.tabs.len() >= MAX_TABS;
                let sense = if full { Sense::hover() } else { Sense::click() };
                let (pr, presp) = ui.allocate_exact_size(vec2(24.0, 22.0), sense);
                if presp.hovered() && !full {
                    ui.painter().rect_filled(pr, CornerRadius::same(4), t.hover);
                }
                icons::paint(ui.painter(), pr.shrink(5.0), Icon::Plus, t.text, full);
                let tip = l.t("New query", "Nouvelle requête");
                presp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, !full, tip));
                if presp.on_hover_text(tip).clicked() && !full {
                    a.add = true;
                }
            });
        });
    let v = &mut app.cmd.dax_query;
    if let Some((id, name)) = a.commit {
        v.renaming = None;
        if !v.rename(id, &name) {
            app.status = l
                .t(
                    "A query tab needs a name that no other tab has.",
                    "Un onglet de requête a besoin d'un nom qu'aucun autre onglet n'a.",
                )
                .to_string();
        }
    } else if a.cancel {
        v.renaming = None;
    } else if a.renaming.is_some() {
        v.renaming = a.renaming;
    }
    let v = &mut app.cmd.dax_query;
    if let Some(i) = a.select {
        v.active = i;
        v.focus = true;
    }
    if let Some(id) = a.duplicate {
        v.duplicate(id, l);
    }
    if let Some(id) = a.close {
        v.close(id, l);
    }
    if a.add {
        v.add(l, String::new());
    }
}
