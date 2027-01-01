//! The TMDL view (Power BI Desktop's TMDL view, as Microsoft Learn's "Work with TMDL view in
//! Power BI Desktop" page describes it): script tabs along the bottom (add, rename, duplicate,
//! close), a code editor, Script model and the Data pane's or the Model explorer's Script TMDL
//! (`tmdl.script`: the script fills the tab shown when it is empty, else a new tab), and Apply
//! (`tmdl.apply`: the script's `createOrReplace`, one undo step). A failed Apply says why with
//! the script's line and column, and Go to puts the cursor there; nothing is applied then.
//! The tool bar also has the DAX query view's editing tools (Cut, Copy, Paste, Comment and
//! Ctrl+/, Uncomment, Find and replace with Ctrl+F and Ctrl+H, the command palette;
//! [`crate::dax_query_tools::edit_buttons`]), and Format (`tmdl.format`: the tab's script laid out
//! anew by the TMDL writer, as Script writes one; a script that does not parse gets its error and
//! Go to, as Apply's).
//!
//! Problems (`tmdl.check`, run a moment after typing stops): the script's syntax errors, unknown
//! `ref`s and DAX diagnostics, each with its line and column (a click puts the cursor there; the
//! first error underlined in the editor). Preview (`tmdl.check` too): what Apply would change,
//! each object with the lines it loses (`-`) and gains (`+`) against the model. The editor colours
//! the script ([`crate::tmdl_text`]) with the theme's syntax tokens.
//!
//! The tabs are kept per document ([`crate::ribbon::DocUi`]) and handed to the session a moment
//! after they change (`tmdl.set_scripts`), so a save writes them into a PBIP project's
//! `TMDLScripts` folder; a project's saved tabs come back when it opens (`tmdl_scripts` of the
//! snapshot).

use std::hash::{Hash, Hasher};

use egui::text::{CCursor, CCursorRange};
use egui::{CornerRadius, Id, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::{Tab as View, Then};
use crate::i18n::Lang;
use crate::icons::{self, Icon};
use crate::theme::{self, Tokens};
use crate::widgets::{self, Why};

/// Script TMDL (the model, or the objects picked).
pub const SCRIPT: &str = "tmdl.script";
/// Apply.
pub const APPLY: &str = "tmdl.apply";
/// Format.
pub const FORMAT: &str = "tmdl.format";
/// Problems and Preview.
pub const CHECK: &str = "tmdl.check";
/// The tabs to the session (what a save writes).
pub const SET: &str = "tmdl.set_scripts";
/// How long the text stays unchanged before it is checked, and the tabs before they are handed
/// to the session.
const CHECK_AFTER: f64 = 0.5;
const SYNC_AFTER: f64 = 1.5;
/// Height of the Problems and Preview pane.
const PANE_H: f32 = 190.0;
/// Most problems listed, and lines a preview diffs.
const MAX_PROBLEMS: usize = 200;
const MAX_DIFF_LINES: usize = 2000;
/// Most script tabs of one document.
pub const MAX_TABS: usize = 64;
/// Longest tab name, in characters.
const MAX_NAME: usize = 100;
/// Height of the tab strip and of the tool bar.
const TABS_H: f32 = 32.0;
const BAR_H: f32 = 40.0;
/// Height of the find row.
const FIND_H: f32 = 34.0;

/// What an answer is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// A script of model objects, for the tab shown when it is empty, else a new one.
    Script,
    /// A script of model objects, for the clipboard.
    Copy,
    /// Apply of the tab (by id).
    Apply(u64),
    /// Format of the tab (by id) whose text had this hash.
    Format(u64, u64),
    /// `tmdl.check` of the tab (by id) whose text had this hash.
    Check(u64, u64),
    /// The same after an Apply was refused: does the script need a higher compatibility level?
    Refused(u64, u64),
    /// The tabs handed to the session.
    Sync,
}

/// The Problems or the Preview pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Problems,
    Preview,
}

/// A problem of the script (`tmdl.check`): an error or a warning, where it is (from 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub error: bool,
    pub line: usize,
    pub column: usize,
    pub message: String,
}

/// What Apply would do to one object (`tmdl.check`'s `changes`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// The TMDL object type (`measure`, `kpi`, …).
    pub kind: String,
    pub name: String,
    pub table: Option<String>,
    /// `added`, `replaced`, `renamed` or `removed`.
    pub action: String,
    /// Replaced by the same definition.
    pub unchanged: bool,
    /// The old name of a renamed object.
    pub from: Option<String>,
    /// The object as the model has it, and as Apply would leave it.
    pub before: Option<String>,
    pub after: Option<String>,
}

/// The last check of a tab's text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Checked {
    pub problems: Vec<Problem>,
    pub changes: Vec<Change>,
    /// Apply would succeed without `force`.
    pub applies: bool,
    /// The compatibility level the script needs, when it is above the model's.
    pub upgrade: Option<Upgrade>,
}

/// `tmdl.check`'s `compatibility`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upgrade {
    pub from: u64,
    pub to: u64,
    /// The objects that need it, and where the first one is in the script.
    pub objects: Vec<String>,
    pub at: (usize, usize),
}

/// The answer of the last Apply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub ok: bool,
    pub text: String,
    /// Where the error is in the script (line, column, from 1).
    pub at: Option<(usize, usize)>,
}

/// One script tab.
#[derive(Debug, Clone)]
pub struct ScriptTab {
    pub id: u64,
    pub name: String,
    pub text: String,
    /// The revision whose objects the text was scripted from (`None`: it was typed, or read from a file).
    pub read: Option<u64>,
    pub applying: bool,
    pub note: Option<Note>,
    /// The last `tmdl.check` of the text, and the text hash it was for.
    pub check: Option<(u64, Checked)>,
    /// The text hash being checked (or checked), and the hash and time of the last change seen.
    checking: Option<u64>,
    seen: Option<u64>,
    changed_at: f64,
}

impl ScriptTab {
    /// The last check, while the text is the one checked.
    pub fn current_check(&self) -> Option<&Checked> {
        self.check
            .as_ref()
            .filter(|(h, _)| *h == crate::dax_query::hash_of(&self.text))
            .map(|(_, c)| c)
    }
}

/// The view's state for one document.
#[derive(Debug, Clone, Default)]
pub struct TmdlView {
    pub tabs: Vec<ScriptTab>,
    pub active: usize,
    next: u64,
    /// The tab being renamed and the name typed.
    pub renaming: Option<(u64, String)>,
    /// Give the editor the focus on the next frame.
    pub focus: bool,
    /// Put the editor's cursor at this character on the next frame.
    goto: Option<usize>,
    /// The find and replace row, when open ([`crate::dax_query_tools`], shared with the DAX
    /// query view).
    pub find: Option<crate::dax_query_tools::Find>,
    /// A character the editor scrolls into view on the next frame (a find match).
    pub reveal: Option<usize>,
    /// The editor's selection (tab id, characters) as last seen while it had the keyboard, or
    /// as a tool left it.
    pub sel: Option<(u64, std::ops::Range<usize>)>,
    /// A Paste waiting for the clipboard (tab id, the read's slot).
    pub paste: Option<(u64, crate::canvas::ClipSlot)>,
    /// The Problems or Preview pane shown.
    pub pane: Option<Pane>,
    /// The model's tree at the right: closed, its own view state, the object clicked last.
    pub tree_hidden: bool,
    pub tree: Tree,
    /// The snapshot's `tmdl_scripts.generation` the tabs were loaded from (`None`: not yet; the
    /// tabs are then not handed to the session).
    pub loaded: Option<u64>,
    /// The tabs hash the session has, and the hash and time of the last change seen.
    synced: Option<u64>,
    seen: Option<u64>,
    changed_at: f64,
    /// The editor's coloured text, by the hash of what it was laid out from.
    job: Option<crate::laid_text::LaidText>,
}

/// The view's tree of the model ([`crate::model_explorer`]), on its Model tab at first.
#[derive(Debug, Clone)]
pub struct Tree {
    pub explorer: crate::model_explorer::Explorer,
    sel: Option<crate::model_view::Sel>,
}

impl Default for Tree {
    fn default() -> Tree {
        let mut explorer = crate::model_explorer::Explorer::default();
        explorer.tab = crate::model_explorer::Tab::Model;
        Tree { explorer, sel: None }
    }
}

impl TmdlView {
    /// Makes a first tab when there is none and keeps `active` on a tab.
    pub fn ensure(&mut self, l: Lang) {
        if self.tabs.is_empty() {
            self.add(l, String::new());
        }
        self.active = self.active.min(self.tabs.len().saturating_sub(1));
    }

    /// The tab shown, if any.
    pub fn active_tab(&self) -> Option<&ScriptTab> {
        self.tabs.get(self.active)
    }

    /// A new tab `Script N` (the first free N) with `text`, shown; none past [`MAX_TABS`].
    pub fn add(&mut self, l: Lang, text: String) -> bool {
        if self.tabs.len() >= MAX_TABS {
            return false;
        }
        let prefix = l.t("Script", "Script");
        let name = (1..=MAX_TABS + 1)
            .map(|n| format!("{prefix} {n}"))
            .find(|n| !self.tabs.iter().any(|t| t.name.eq_ignore_ascii_case(n)))
            .unwrap_or_else(|| prefix.to_string());
        self.next = self.next.wrapping_add(1);
        self.tabs.push(ScriptTab {
            id: self.next,
            name,
            text,
            read: None,
            applying: false,
            note: None,
            check: None,
            checking: None,
            seen: None,
            changed_at: 0.0,
        });
        self.active = self.tabs.len() - 1;
        self.focus = true;
        true
    }

    /// A hash of the tabs' names and texts and of the tab shown.
    pub fn tabs_hash(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for t in &self.tabs {
            t.name.hash(&mut h);
            t.text.hash(&mut h);
        }
        self.active_tab().map(|t| t.name.as_str()).hash(&mut h);
        h.finish()
    }

    /// `tmdl.set_scripts`'s parameters for the tabs.
    pub fn set_params(&self) -> Value {
        json!({
            "tabs": self.tabs.iter().map(|t| json!({"name": t.name, "text": t.text})).collect::<Vec<_>>(),
            "default_tab": self.active_tab().map(|t| t.name.clone()),
        })
    }

    /// Replaces the tabs with the file's (`tmdl_scripts` of a snapshot), the default one shown;
    /// an empty first tab when it has none.
    pub fn load(&mut self, ts: &Value, l: Lang) {
        self.tabs.clear();
        self.renaming = None;
        self.job = None;
        for t in ts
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
        let default = ts.get("default_tab").and_then(Value::as_str);
        self.active = default
            .and_then(|d| self.tabs.iter().position(|t| t.name.eq_ignore_ascii_case(d)))
            .unwrap_or(0);
        self.loaded = ts.get("generation").and_then(Value::as_u64);
        let h = self.tabs_hash();
        self.synced = Some(h);
        self.seen = Some(h);
    }

    /// A script: in the tab shown when its text is blank, else in a new tab (Desktop's rule).
    pub fn put(&mut self, l: Lang, text: String) -> bool {
        self.ensure(l);
        match self.tabs.get_mut(self.active) {
            Some(t) if t.text.trim().is_empty() => {
                t.text = text;
                t.note = None;
                self.focus = true;
                true
            }
            _ => self.add(l, text),
        }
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

    /// Closes every tab at the right of tab `id`.
    pub fn close_right(&mut self, id: u64) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        self.tabs.truncate(i.saturating_add(1));
        self.active = self.active.min(i);
    }

    /// A copy of tab `id` after the others (its text, not its answer).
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

    fn by_id(&mut self, id: u64) -> Option<&mut ScriptTab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }
}

/// `line L, column C` in an error (the first one), from 1.
pub fn position(e: &str) -> Option<(usize, usize)> {
    let at = e.find("line ")?;
    let rest = e.get(at + 5..)?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let line = digits.parse().ok()?;
    let col = rest
        .get(digits.len()..)
        .and_then(|r| r.strip_prefix(", column "))
        .map(|r| r.chars().take_while(char::is_ascii_digit).collect::<String>())
        .and_then(|d| d.parse().ok())
        .unwrap_or(1);
    Some((line, col))
}

/// The character index of `line`:`col` (from 1) in `text`, clamped to the text.
pub fn char_at(text: &str, line: usize, col: usize) -> usize {
    let mut chars = 0usize;
    for (i, l) in text.split('\n').enumerate() {
        let n = l.chars().count();
        if i + 1 == line {
            return chars + col.saturating_sub(1).min(n);
        }
        chars += n + 1;
    }
    text.chars().count()
}

/// Loads the file's tabs when the snapshot comes from a newly opened file.
pub fn adopt(app: &mut App) {
    let Some(ts) = app
        .loaded
        .as_ref()
        .and_then(|x| x.snap.get("tmdl_scripts").cloned())
    else {
        return;
    };
    let generation = ts.get("generation").and_then(Value::as_u64);
    if generation.is_none() || app.cmd.tmdl.loaded == generation {
        return;
    }
    app.cmd.tmdl.load(&ts, app.lang);
}

/// Hands the tabs to the session when they differ from what it has (before a save, and a moment
/// after they change).
pub fn flush(app: &mut App) {
    adopt(app);
    let v = &app.cmd.tmdl;
    if v.loaded.is_none() || v.tabs.is_empty() || crate::ribbon::state(app, SET).is_err() {
        return;
    }
    let h = v.tabs_hash();
    if v.synced == Some(h) {
        return;
    }
    let params = v.set_params();
    app.cmd.tmdl.synced = Some(h);
    app.run(Call { id: SET, params }, Then::Tmdl(Step::Sync));
}

/// The timed work of the view: the tabs to the session [`SYNC_AFTER`] after they change, the
/// shown tab's text checked [`CHECK_AFTER`] after it changes.
fn tick(app: &mut App, now: f64, ctx: &egui::Context) {
    let v = &mut app.cmd.tmdl;
    let h = v.tabs_hash();
    if v.seen != Some(h) {
        v.seen = Some(h);
        v.changed_at = now;
    }
    if v.loaded.is_some() && v.synced != Some(h) {
        let wait = SYNC_AFTER - (now - v.changed_at);
        if wait > 0.0 {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait.min(2.0)));
        } else {
            flush(app);
        }
    }
    let check_ok = crate::ribbon::state(app, CHECK).is_ok();
    let v = &mut app.cmd.tmdl;
    let Some(tab) = v.tabs.get_mut(v.active) else {
        return;
    };
    let th = crate::dax_query::hash_of(&tab.text);
    if tab.seen != Some(th) {
        tab.seen = Some(th);
        tab.changed_at = now;
    }
    if tab.checking == Some(th) {
        return;
    }
    if tab.text.trim().is_empty() || !check_ok {
        tab.checking = Some(th);
        tab.check = Some((th, Checked::default()));
        return;
    }
    let wait = CHECK_AFTER - (now - tab.changed_at);
    if wait > 0.0 {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait.min(1.0)));
        return;
    }
    check_now(app);
}

/// Checks the tab shown now (`tmdl.check`), unless its text was checked already.
fn check_now(app: &mut App) {
    let v = &mut app.cmd.tmdl;
    let Some(tab) = v.tabs.get_mut(v.active) else {
        return;
    };
    let th = crate::dax_query::hash_of(&tab.text);
    if tab.checking == Some(th) || tab.text.trim().is_empty() {
        return;
    }
    tab.checking = Some(th);
    let (id, script) = (tab.id, tab.text.clone());
    let sent = app.run(
        Call {
            id: CHECK,
            params: json!({"script": script}),
        },
        Then::Tmdl(Step::Check(id, th)),
    );
    if !sent && let Some(t) = app.cmd.tmdl.by_id(id) {
        t.checking = None;
    }
}

/// Preview: the pane showing what Apply would change, the tab shown checked now when its text
/// was not.
pub fn preview(app: &mut App) {
    let l = app.lang;
    app.cmd.tmdl.ensure(l);
    if app.cmd.tmdl.active_tab().is_none_or(|t| t.text.trim().is_empty()) {
        app.status = l
            .t(
                "Script objects or write a TMDL script first.",
                "Scriptez d'abord des objets ou écrivez un script TMDL.",
            )
            .to_string();
        return;
    }
    app.cmd.tmdl.pane = Some(Pane::Preview);
    check_now(app);
}

/// `tmdl.check`'s answer as a [`Checked`].
fn checked_of(v: &Value, l: Lang) -> Checked {
    let s = |o: &Value, k: &str| o.get(k).and_then(Value::as_str).map(str::to_string);
    let n = |o: &Value, k: &str| {
        o.get(k)
            .and_then(Value::as_u64)
            .and_then(|x| usize::try_from(x).ok())
            .unwrap_or(1)
    };
    let list = |k: &str| v.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
    Checked {
        problems: list("problems")
            .iter()
            .take(MAX_PROBLEMS)
            .map(|p| Problem {
                error: p.get("severity").and_then(Value::as_str) != Some("warning"),
                line: n(p, "line"),
                column: n(p, "column"),
                message: match (s(p, "object"), s(p, "message")) {
                    (Some(o), Some(m)) => format!("{o}: {}", crate::engine_words::said(l, &m)),
                    (_, m) => crate::engine_words::said(l, &m.unwrap_or_default()).into_owned(),
                },
            })
            .collect(),
        changes: list("changes")
            .iter()
            .map(|c| Change {
                kind: s(c, "kind").unwrap_or_default(),
                name: s(c, "name").unwrap_or_default(),
                table: s(c, "table"),
                action: s(c, "action").unwrap_or_default(),
                unchanged: c.get("unchanged").and_then(Value::as_bool) == Some(true),
                from: s(c, "from"),
                before: s(c, "before"),
                after: s(c, "after"),
            })
            .collect(),
        applies: v.get("applies").and_then(Value::as_bool).unwrap_or(false),
        upgrade: v.get("compatibility").map(|c| {
            let objects = c.get("objects").and_then(Value::as_array);
            let first = objects.and_then(|o| o.first()).cloned().unwrap_or_default();
            Upgrade {
                from: c.get("current").and_then(Value::as_u64).unwrap_or(0),
                to: c.get("required").and_then(Value::as_u64).unwrap_or(0),
                objects: objects
                    .into_iter()
                    .flatten()
                    .take(MAX_PROBLEMS)
                    .filter_map(|o| Some(format!("{} ({})", s(o, "object")?, o.get("level")?)))
                    .collect(),
                at: (n(&first, "line"), n(&first, "column")),
            }
        }),
    }
}

/// Script TMDL and Apply, from the ribbon, the palette and the menus: Script fills the view (the
/// whole model without objects), Apply without a script applies the tab shown; Preview without a
/// script previews it; Keep TMDL script tabs without tabs hands the view's tabs over.
pub fn intercept(app: &mut App, id: &str, params: &Value) -> bool {
    match id {
        SET if params.get("tabs").is_none() => {
            app.cmd.tmdl.synced = None;
            flush(app);
            true
        }
        CHECK if params.get("script").is_none() => {
            app.show_tab(View::Tmdl);
            adopt(app);
            preview(app);
            true
        }
        SCRIPT => {
            app.show_tab(View::Tmdl);
            adopt(app);
            app.run(
                Call {
                    id: SCRIPT,
                    params: params.clone(),
                },
                Then::Tmdl(Step::Script),
            );
            true
        }
        APPLY if params.get("script").is_none() => {
            app.show_tab(View::Tmdl);
            adopt(app);
            apply(app);
            true
        }
        FORMAT if params.get("script").is_none() => {
            app.show_tab(View::Tmdl);
            adopt(app);
            format(app);
            true
        }
        _ => false,
    }
}

/// Copy TMDL script: the script of the objects `params` names goes to the clipboard.
pub fn copy_script(app: &mut App, params: Value) {
    match crate::ribbon::state(app, SCRIPT) {
        Ok(()) => {
            app.run(Call { id: SCRIPT, params }, Then::Tmdl(Step::Copy));
        }
        Err(why) => app.status = crate::app::clip(&why, 300),
    }
}

/// Applies the tab shown (nothing for an empty script, with a word in the status bar).
pub fn apply(app: &mut App) {
    let l = app.lang;
    app.cmd.tmdl.ensure(l);
    let v = &mut app.cmd.tmdl;
    let Some(tab) = v.tabs.get_mut(v.active) else {
        return;
    };
    if tab.text.trim().is_empty() {
        app.status = l
            .t(
                "Script objects or write a TMDL script first.",
                "Scriptez d'abord des objets ou écrivez un script TMDL.",
            )
            .to_string();
        return;
    }
    let (id, script) = (tab.id, tab.text.clone());
    apply_script(app, id, script, false);
}

/// Applies `script`, the text of tab `id`; without `upgrade`, one that needs a higher
/// compatibility level is refused, and [`answer`] then asks.
pub fn apply_script(app: &mut App, id: u64, script: String, upgrade: bool) {
    let mut params = json!({"script": script, "upgrade": upgrade});
    if let Some(tab) = app.cmd.tmdl.by_id(id) {
        tab.applying = true;
        tab.note = None;
        if let Some(read) = tab.read {
            params[crate::actions::READ_REVISION] = json!(read);
        }
    }
    let sent = app.run(Call { id: APPLY, params }, Then::Tmdl(Step::Apply(id)));
    if !sent && let Some(t) = app.cmd.tmdl.by_id(id) {
        t.applying = false;
    }
}

/// Format: the tab shown laid out anew (`tmdl.format`); nothing for an empty script.
pub fn format(app: &mut App) {
    let l = app.lang;
    app.cmd.tmdl.ensure(l);
    let v = &mut app.cmd.tmdl;
    let Some(tab) = v.tabs.get_mut(v.active) else {
        return;
    };
    if tab.text.trim().is_empty() {
        app.status = l
            .t(
                "Script objects or write a TMDL script first.",
                "Scriptez d'abord des objets ou écrivez un script TMDL.",
            )
            .to_string();
        return;
    }
    let (id, script) = (tab.id, tab.text.clone());
    let h = crate::dax_query::hash_of(&script);
    app.run(
        Call {
            id: FORMAT,
            params: json!({"script": script}),
        },
        Then::Tmdl(Step::Format(id, h)),
    );
}

/// The answer of a Script, an Apply or a Format.
pub fn answer(app: &mut App, step: Step, r: Result<Value, String>) {
    let l = app.lang;
    match step {
        Step::Sync => {
            if let Err(e) = r {
                // sent again after the next change
                app.cmd.tmdl.synced = None;
                app.status = crate::app::clip(&crate::engine_words::said(l, &e), 400);
            }
        }
        Step::Check(id, h) | Step::Refused(id, h) => {
            let Some(t) = app.cmd.tmdl.by_id(id) else {
                return;
            };
            if matches!(step, Step::Refused(..))
                && crate::dax_query::hash_of(&t.text) == h
                && let Ok(v) = &r
                && let Some(u) = checked_of(v, l).upgrade
            {
                let (from, to) = (u.from, u.to);
                t.note = Some(Note {
                    ok: false,
                    text: crate::tr!(
                        l,
                        "Nothing was applied: the script needs compatibility level {to}, the model has {from}.",
                        "Rien n'a été appliqué : le script demande le niveau de compatibilité {to}, le modèle a {from}.",
                        to,
                        from
                    ),
                    at: Some(u.at),
                });
                app.confirm = Some(crate::app::Confirm::TmdlUpgrade {
                    tab: id,
                    script: t.text.clone(),
                    from,
                    to,
                    objects: u.objects,
                });
            }
            let Some(t) = app.cmd.tmdl.by_id(id) else {
                return;
            };
            match r {
                Ok(v) => t.check = Some((h, checked_of(&v, l))),
                Err(e) => {
                    t.check = Some((
                        h,
                        Checked {
                            problems: vec![Problem {
                                error: true,
                                line: 1,
                                column: 1,
                                message: crate::app::clip(&crate::engine_words::said(l, &e), 400),
                            }],
                            ..Checked::default()
                        },
                    ));
                }
            }
        }
        Step::Copy => match r {
            Ok(v) => {
                app.copy_out = v.get("script").and_then(Value::as_str).map(str::to_string);
                app.status = l.t("Script copied.", "Script copié.").to_string();
            }
            Err(e) => app.status = crate::app::clip(&crate::engine_words::said(l, &e), 300),
        },
        Step::Script => match r {
            Ok(v) => {
                adopt(app);
                let read = app.shared_revision();
                let text = v.get("script").and_then(Value::as_str).unwrap_or("").to_string();
                if !app.cmd.tmdl.put(l, text) {
                    app.status = l
                        .t("Close a script tab first.", "Fermez d'abord un onglet de script.")
                        .to_string();
                } else if let Some(tab) = app.cmd.tmdl.tabs.get_mut(app.cmd.tmdl.active) {
                    tab.read = read;
                }
            }
            Err(e) => app.status = crate::app::clip(&crate::engine_words::said(l, &e), 300),
        },
        Step::Format(id, h) => {
            let Some(t) = app.cmd.tmdl.by_id(id) else {
                return;
            };
            match r {
                Ok(v) => {
                    // a text typed meanwhile wins
                    if crate::dax_query::hash_of(&t.text) == h
                        && let Some(text) = v.get("script").and_then(Value::as_str)
                    {
                        if text != t.text {
                            t.text = text.to_string();
                        }
                        t.note = None;
                        app.status = l.t("Script formatted.", "Script mis en forme.").to_string();
                    }
                }
                Err(e) => {
                    t.note = Some(Note {
                        ok: false,
                        at: position(&e),
                        text: crate::app::clip(&crate::engine_words::said(l, &e), 2000),
                    });
                }
            }
        }
        Step::Apply(id) => {
            let note = match r {
                Ok(v) => Note {
                    ok: true,
                    text: applied_text(&v, l),
                    at: None,
                },
                Err(e) => Note {
                    ok: false,
                    at: position(&e),
                    text: crate::app::clip(&crate::engine_words::said(l, &e), 2000),
                },
            };
            let ok = note.ok;
            if ok {
                app.status = note.text.clone();
            }
            let Some(t) = app.cmd.tmdl.by_id(id) else {
                return;
            };
            t.applying = false;
            t.note = Some(note);
            let (h, script) = (crate::dax_query::hash_of(&t.text), t.text.clone());
            if ok {
                // the model changed: what the tabs' scripts would do is checked again
                for t in &mut app.cmd.tmdl.tabs {
                    t.checking = None;
                    t.check = None;
                }
            } else {
                // the problems as they are now, and the question when only the level is missing
                t.checking = Some(h);
                app.run(
                    Call {
                        id: CHECK,
                        params: json!({"script": script}),
                    },
                    Then::Tmdl(Step::Refused(id, h)),
                );
            }
        }
    }
}

/// `Applied: 1 added, 2 replaced.` in the window's language, with the warnings' count.
fn applied_text(v: &Value, l: Lang) -> String {
    let list = v.get("applied").and_then(Value::as_array);
    let count = |a: &str| {
        list.into_iter()
            .flatten()
            .filter(|x| x.get("action").and_then(Value::as_str) == Some(a))
            .count()
    };
    let (added, replaced) = (count("added"), count("replaced"));
    let removed = v.get("removed").and_then(Value::as_array).map_or(0, Vec::len);
    let warnings = v.get("warnings").and_then(Value::as_array).map_or(0, Vec::len);
    let mut s = crate::tr!(
        l,
        "Script applied: {added} added, {replaced} replaced.",
        "Script appliqué : {added} ajouté(s), {replaced} remplacé(s).",
        added,
        replaced
    );
    if removed > 0 {
        s.push_str(&crate::trn!(
            l,
            removed,
            [" {n} object removed.", " {n} objects removed."],
            [" {n} objet supprimé.", " {n} objets supprimés."]
        ));
    }
    if warnings > 0 {
        s.push_str(&crate::trn!(
            l,
            warnings,
            [" {n} DAX warning.", " {n} DAX warnings."],
            [" {n} avertissement DAX.", " {n} avertissements DAX."]
        ));
    }
    s
}

/// Ctrl+Enter applies the tab shown, in the view, even while the editor has the focus.
pub fn keys(app: &mut App, ui: &Ui) -> bool {
    if app.tab != View::Tmdl || app.form.is_some() || app.palette.is_some() || app.confirm.is_some() {
        return false;
    }
    use crate::dax_query_tools::{Comments, Pad};
    use egui::{Key, Modifiers};
    let (hit, comment, find, replace) = ui.input_mut(|i| {
        (
            i.consume_key(Modifiers::COMMAND, Key::Enter),
            // with Shift held too (egui matches logically), as AZERTY types `/`
            i.consume_key(Modifiers::COMMAND, Key::Slash),
            i.consume_key(Modifiers::COMMAND, Key::F),
            i.consume_key(Modifiers::COMMAND, Key::H),
        )
    });
    if hit {
        apply(app);
    }
    if comment {
        crate::dax_query_tools::comment(app, Pad::Tmdl, Comments::Toggle);
    }
    if find || replace {
        crate::dax_query_tools::open_find(app, Pad::Tmdl, replace);
    }
    hit || comment || find || replace
}

// --- drawing --------------------------------------------------------------------------------

/// What a click asked for (done after drawing).
enum Act {
    None,
    Apply,
    ScriptModel,
    Copy,
    Format,
    Preview,
    Problems,
    Tree,
}

/// Width of the model's tree, and the narrowest view that shows it.
const TREE_W: f32 = 260.0;
const TREE_MIN_VIEW: f32 = 760.0;

/// The view: the tool bar, the editor, the last Apply's answer, the tab strip.
pub fn show(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    adopt(app);
    app.cmd.tmdl.ensure(l);
    let now = ui.input(|i| i.time);
    tick(app, now, ui.ctx());
    crate::dax_query_tools::poll_paste(app, crate::dax_query_tools::Pad::Tmdl);
    let find_h = if app.cmd.tmdl.find.is_some() { FIND_H } else { 0.0 };
    let whole = ui.max_rect();
    let bar = Rect::from_min_size(whole.min, vec2(whole.width(), BAR_H));
    let tree_w = if !app.cmd.tmdl.tree_hidden && whole.width() >= TREE_MIN_VIEW {
        TREE_W
    } else {
        0.0
    };
    // what the tree leaves
    let rect = Rect::from_min_max(whole.min, pos2(whole.max.x - tree_w, whole.max.y));
    let strip = Rect::from_min_max(pos2(rect.min.x, rect.max.y - TABS_H), rect.max);
    let pane_h = if app.cmd.tmdl.pane.is_some() {
        PANE_H.min((rect.height() * 0.45).max(60.0))
    } else {
        0.0
    };
    let pane = Rect::from_min_max(
        pos2(rect.min.x, strip.min.y - pane_h),
        pos2(rect.max.x, strip.min.y),
    );
    let note_h = if app.cmd.tmdl.active_tab().is_some_and(|q| q.note.is_some()) {
        64.0
    } else {
        0.0
    };
    let editor = Rect::from_min_max(
        pos2(rect.min.x + 12.0, bar.max.y + 8.0 + find_h),
        pos2(
            (rect.max.x - 12.0).max(rect.min.x + 52.0),
            (pane.min.y - 8.0 - note_h).max(bar.max.y + 48.0 + find_h),
        ),
    );
    let mut act = Act::None;
    ui.painter().rect_filled(bar, CornerRadius::ZERO, t.chrome);
    ui.painter()
        .hline(bar.x_range(), bar.max.y - 0.5, Stroke::new(1.0, t.separator));
    let mut bui = ui.new_child(egui::UiBuilder::new().max_rect(bar.shrink2(vec2(12.0, 6.0))));
    tool_bar(app, &mut bui, &mut act);
    if find_h > 0.0 {
        let row = Rect::from_min_size(
            pos2(rect.min.x + 12.0, bar.max.y + 4.0),
            vec2((rect.width() - 24.0).max(40.0), find_h - 4.0),
        );
        let mut fui = ui.new_child(egui::UiBuilder::new().max_rect(row));
        crate::dax_query_tools::find_row(app, &mut fui, crate::dax_query_tools::Pad::Tmdl);
    }
    let mut eui = ui.new_child(egui::UiBuilder::new().max_rect(editor));
    editor_ui(app, &mut eui, editor);
    if note_h > 0.0 {
        let r = Rect::from_min_max(
            pos2(editor.min.x, editor.max.y + 6.0),
            pos2(editor.max.x, pane.min.y - 4.0),
        );
        let mut nui = ui.new_child(egui::UiBuilder::new().max_rect(r));
        note_ui(app, &mut nui);
    }
    if pane_h > 0.0 {
        ui.painter().rect_filled(pane, CornerRadius::ZERO, t.chrome);
        ui.painter()
            .hline(pane.x_range(), pane.min.y + 0.5, Stroke::new(1.0, t.separator));
        let mut pui = ui.new_child(egui::UiBuilder::new().max_rect(pane.shrink2(vec2(12.0, 4.0))));
        pane_ui(app, &mut pui);
    }
    ui.painter().rect_filled(strip, CornerRadius::ZERO, t.chrome);
    ui.painter()
        .hline(strip.x_range(), strip.min.y + 0.5, Stroke::new(1.0, t.separator));
    let mut sui = ui.new_child(egui::UiBuilder::new().max_rect(strip.shrink2(vec2(8.0, 2.0))));
    tab_strip(app, &mut sui);
    if tree_w > 0.0 {
        let r = Rect::from_min_max(pos2(rect.max.x, bar.max.y), whole.max);
        ui.painter().rect_filled(r, CornerRadius::ZERO, t.chrome);
        ui.painter()
            .vline(r.min.x + 0.5, r.y_range(), Stroke::new(1.0, t.separator));
        let mut tui = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(vec2(10.0, 8.0))));
        tree_ui(app, &mut tui);
        crate::keyboard::pane(app, ui, crate::keyboard::Region::Data, r);
    }
    match act {
        Act::None => {}
        Act::Tree => app.cmd.tmdl.tree_hidden = !app.cmd.tmdl.tree_hidden,
        Act::Preview => preview(app),
        Act::Problems => {
            let v = &mut app.cmd.tmdl;
            v.pane = if v.pane == Some(Pane::Problems) {
                None
            } else {
                Some(Pane::Problems)
            };
        }
        Act::Apply => apply(app),
        Act::Format => format(app),
        Act::ScriptModel => crate::ribbon::invoke(app, SCRIPT, json!({})),
        Act::Copy => {
            if let Some(q) = app.cmd.tmdl.active_tab() {
                ui.ctx().copy_text(q.text.clone());
                app.status = l.t("Script copied.", "Script copié.").to_string();
            }
        }
    }
}

/// The model's tree: its menus script an object into a tab or onto the clipboard, and run the
/// Model view's commands on it.
fn tree_ui(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let Some(snap) = app.loaded.as_ref().map(|x| x.snap.clone()) else {
        return;
    };
    let Some(model) = snap.get("model").filter(|m| m.is_object()) else {
        ui.label(l.t("This file has no model.", "Ce fichier n'a pas de modèle."));
        return;
    };
    let states = crate::menus::model_states(app);
    let editable = crate::ribbon::state(app, "diagram.move").is_ok();
    let mut out = crate::model_explorer::Out::default();
    let tree = &mut app.cmd.tmdl.tree;
    let cx = crate::model_explorer::Cx {
        model,
        sel: tree.sel.as_ref(),
        picked: &[],
        states: &states,
        editable,
        l,
        layout: None,
    };
    tree.explorer.ui(ui, &cx, &mut out);
    if let Some(sel) = out.sel {
        tree.sel = sel;
    }
    app.explorer_run(out.run);
    app.explorer_form(out.form, out.picked);
    if let Some(x) = out.extra {
        crate::object_menus::run_extra(app, x);
    }
}

/// Apply, Script model, Copy, Format, and the applying mark.
fn tool_bar(app: &mut App, ui: &mut Ui, act: &mut Act) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let apply_ok = crate::ribbon::state(app, APPLY);
    let script_ok = crate::ribbon::state(app, SCRIPT);
    let format_ok = crate::ribbon::state(app, FORMAT);
    let check_ok = crate::ribbon::state(app, CHECK);
    let pane = app.cmd.tmdl.pane;
    let problems = app
        .cmd
        .tmdl
        .active_tab()
        .and_then(ScriptTab::current_check)
        .map_or(0, |c| c.problems.len());
    let empty = app.cmd.tmdl.active_tab().is_none_or(|q| q.text.trim().is_empty());
    let applying = app.cmd.tmdl.active_tab().is_some_and(|q| q.applying);
    widgets::strip(ui, "bicraft-tmdl-tools", |ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let why = match &apply_ok {
            Err(e) => e.clone(),
            Ok(()) => l
                .t(
                    "Script objects or write a TMDL script first",
                    "Scriptez d'abord des objets ou écrivez un script TMDL",
                )
                .to_string(),
        };
        let r = widgets::primary(ui, l.t("Apply", "Appliquer"), apply_ok.is_ok() && !empty, &why);
        if r.on_hover_text(crate::chord_label::label(
            l.t(
                "Create or replace the script's objects in the model, in one step (Ctrl+Enter)",
                "Créer ou remplacer les objets du script dans le modèle, en une étape (Ctrl+Entrée)",
            ),
            ui.ctx().os(),
        ))
        .clicked()
        {
            *act = Act::Apply;
        }
        let r = widgets::small_button(
            ui,
            Icon::File,
            l.t("Script model", "Scripter le modèle"),
            script_ok.is_ok(),
            false,
        );
        let tip = match &script_ok {
            Err(e) => e.clone(),
            Ok(()) => l
                .t(
                    "The whole semantic model as a TMDL script",
                    "Tout le modèle sémantique en script TMDL",
                )
                .to_string(),
        };
        if r.on_hover_text(tip).clicked() && script_ok.is_ok() {
            *act = Act::ScriptModel;
        }
        let empty_why = l.t(
            "Script objects or write a TMDL script first.",
            "Scriptez d'abord des objets ou écrivez un script TMDL.",
        );
        let r = widgets::small_button(ui, Icon::Copy, l.t("Copy", "Copier"), !empty, false);
        if r.on_hover_text(if empty {
            empty_why
        } else {
            l.t("Copy the script", "Copier le script")
        })
        .clicked()
            && !empty
        {
            *act = Act::Copy;
        }
        let can = format_ok.is_ok() && !empty;
        let r = widgets::small_button(ui, Icon::Format, l.t("Format", "Mettre en forme"), can, false);
        let tip = match &format_ok {
            Err(e) => e.clone(),
            Ok(()) if empty => empty_why.to_string(),
            Ok(()) => l
                .t(
                    "Lay the script out anew, as Script TMDL writes one",
                    "Remettre le script en forme, comme Scripter TMDL l'écrit",
                )
                .to_string(),
        };
        if r.on_hover_text(tip).clicked() && can {
            *act = Act::Format;
        }
        let can = check_ok.is_ok() && !empty;
        let r = widgets::small_button(
            ui,
            Icon::Compare,
            l.t("Preview", "Aperçu"),
            can,
            pane == Some(Pane::Preview),
        );
        widgets::switches(&r, pane == Some(Pane::Preview));
        let tip = match &check_ok {
            Err(e) => e.clone(),
            Ok(()) if empty => empty_why.to_string(),
            Ok(()) => l
                .t(
                    "What Apply would change in the model, object by object",
                    "Ce qu'Appliquer changerait dans le modèle, objet par objet",
                )
                .to_string(),
        };
        if r.on_hover_text(tip).clicked() && can {
            *act = Act::Preview;
        }
        let label = crate::tr!(l, "Problems ({problems})", "Problèmes ({problems})", problems);
        let icon = if problems > 0 { Icon::Warning } else { Icon::Check };
        let r = widgets::small_button(ui, icon, &label, true, pane == Some(Pane::Problems));
        widgets::switches(&r, pane == Some(Pane::Problems));
        if r.on_hover_text(l.t(
            "Show or hide the script's problems",
            "Afficher ou masquer les problèmes du script",
        ))
        .clicked()
        {
            *act = Act::Problems;
        }
        crate::dax_query_tools::edit_buttons(app, ui, crate::dax_query_tools::Pad::Tmdl);
        let shown = !app.cmd.tmdl.tree_hidden;
        let r = widgets::small_button(ui, Icon::Model, l.t("Model tree", "Arbre du modèle"), true, shown);
        widgets::switches(&r, shown);
        if r.on_hover_text(l.t(
            "Show or hide the model's objects",
            "Afficher ou masquer les objets du modèle",
        ))
        .clicked()
        {
            *act = Act::Tree;
        }
        if applying {
            ui.spinner();
            ui.label(RichText::new(l.t("Applying…", "Application…")).color(t.text_dim));
        }
    });
}

/// The editor of the tab shown, in the code font.
/// The editor's id for tab `tab_id`.
pub fn editor_id(tab_id: u64) -> Id {
    Id::unique(("bicraft-tmdl-editor", tab_id))
}

/// The script in the code font with the TMDL colours ([`crate::tmdl_text`]), the first error
/// underlined and the find row's matches marked.
fn tmdl_job(
    text: &str,
    t: &Tokens,
    under: Option<std::ops::Range<usize>>,
    wrap: f32,
    marks: &[crate::formula::Mark],
) -> egui::text::LayoutJob {
    crate::formula::job_pieces(text, crate::tmdl_text::pieces(text), t, under, wrap, marks)
}

/// The bytes the first error of `check` underlines in `text`: from its line and column to the
/// end of the word there (one character at least).
fn first_error(text: &str, check: Option<&Checked>) -> Option<std::ops::Range<usize>> {
    let p = check?.problems.iter().find(|p| p.error)?;
    let start = crate::dax_text::byte_of_char(text, char_at(text, p.line, p.column));
    let rest = text.get(start..)?;
    let mut len = rest
        .char_indices()
        .find(|(_, c)| c.is_whitespace())
        .map_or(rest.len(), |(i, _)| i);
    if len == 0 {
        len = rest.chars().next().map_or(0, char::len_utf8);
    }
    (len > 0).then(|| start..start + len)
}

/// The editor of the tab shown, in the code font; the find row's matches marked.
fn editor_ui(app: &mut App, ui: &mut Ui, rect: Rect) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let ctx = ui.ctx().clone();
    let known = crate::formula::functions(app);
    let snap = app.loaded.as_ref().map(|x| x.snap.clone());
    let v = &mut app.cmd.tmdl;
    let Some(tab_id) = v.active_tab().map(|q| q.id) else {
        return;
    };
    let id = editor_id(tab_id);
    // a click elsewhere (a tool bar button) takes the focus in its own frame: the editor takes it
    // back on the next one, with the selection a tool left or the one it had
    let clicking = ctx.input(|i| i.pointer.any_pressed() || i.pointer.any_released());
    if v.focus && clicking {
        ctx.request_repaint();
    } else if v.focus {
        ctx.memory_mut(|m| m.request_focus(id));
        v.focus = false;
        if let Some((_, r)) = v.sel.clone().filter(|(t, _)| *t == tab_id) {
            crate::dax_query_tools::select(&ctx, id, r);
        }
    }
    let goto = v.goto.take();
    let reveal = v.reveal.take();
    let focused = ctx.memory(|m| m.has_focus(id));
    let find = v.find.clone().filter(|f| !f.needle.is_empty());
    let dark = t.dark;
    let TmdlView {
        tabs,
        active,
        sel,
        job,
        ..
    } = v;
    let Some(tab) = tabs.get_mut(*active) else {
        return;
    };
    // the first error of the last check, while the text is the one checked
    let checked_hash = tab.check.as_ref().map(|(h, _)| *h);
    let under = first_error(&tab.text, tab.current_check());
    egui::Frame::NONE
        .fill(t.field_bg)
        .stroke(Stroke::new(1.0, if focused { t.ring } else { t.border }))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(egui::Margin::same(6))
        .show(ui, |ui| {
            ui.set_min_size(rect.size() - vec2(14.0, 14.0));
            egui::ScrollArea::both()
                .id_salt(("bicraft-tmdl-scroll", tab_id))
                .max_height(rect.height() - 14.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // the coloured text, laid out again only when the text, the width, the theme,
                    // the underline or the find changes
                    let mut layouter = |ui: &Ui, buf: &dyn egui::TextBuffer, wrap: f32| {
                        let s = buf.as_str();
                        let sh = crate::dax_query::hash_of(s);
                        let under = under.clone().filter(|u| u.end <= s.len() && checked_hash == Some(sh));
                        let mut hs = std::collections::hash_map::DefaultHasher::new();
                        sh.hash(&mut hs);
                        wrap.to_bits().hash(&mut hs);
                        dark.hash(&mut hs);
                        under.hash(&mut hs);
                        find.hash(&mut hs);
                        let key = hs.finish();
                        crate::laid_text::layout(ui, job, key, || {
                            let tk = Tokens::get(ui.ctx());
                            let marks = crate::dax_query_tools::marks(find.as_ref(), s, &tk);
                            tmdl_job(s, &tk, under, wrap, &marks)
                        })
                    };
                    let o = crate::text_box::TextEdit::multiline(&mut tab.text)
                        .id(id)
                        .font(crate::formula::mono())
                        .code_editor()
                        .frame(egui::Frame::NONE)
                        .desired_width(f32::INFINITY)
                        .desired_rows(12)
                        .hint_text(l.t(
                            "Script TMDL from the Data pane or the Model explorer, or write createOrReplace and the objects under it",
                            "Scriptez du TMDL depuis le volet Données ou l'Explorateur de modèle, ou écrivez createOrReplace et les objets dessous",
                        ))
                        .layouter(&mut layouter)
                        .show(ui);
                    o.response.response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::TextInput, true, l.t("TMDL script", "Script TMDL"))
                    });
                    if focused && let Some(r) = o.cursor_range {
                        let (a, b) = (r.secondary.index.0, r.primary.index.0);
                        *sel = Some((tab_id, a.min(b)..a.max(b)));
                    }
                    let look = crate::dax_help::Lookup {
                        text: &tab.text,
                        snap: snap.as_deref(),
                        known: &known.0,
                    };
                    crate::dax_help::editor_ui(&o, &look, focused, id, &t, l);
                    if let Some(c) = goto {
                        let mut st = o.state.clone();
                        st.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(c))));
                        st.store(ui.ctx(), id);
                        *sel = Some((tab_id, c..c));
                    }
                    if let Some(c) = reveal {
                        let at = o.galley.pos_from_cursor(CCursor::new(c));
                        ui.scroll_to_rect(at.translate(o.galley_pos.to_vec2()).expand(8.0), None);
                    }
                });
        });
}

/// The last Apply's answer: done, or the error with Go to its line and column.
fn note_ui(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let v = &mut app.cmd.tmdl;
    let Some(tab) = v.tabs.get(v.active) else {
        return;
    };
    let Some(note) = tab.note.clone() else {
        return;
    };
    let mut go = None;
    egui::Frame::NONE
        .fill(if note.ok { t.card } else { t.err_soft })
        .stroke(Stroke::new(1.0, if note.ok { t.card_border } else { t.err_soft }))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                let (icon, ink, word, color) = if note.ok {
                    (Icon::Check, t.ok, l.t("Done", "Terminé"), t.text)
                } else {
                    (Icon::Warning, t.err, l.t("Error", "Erreur"), t.err_text)
                };
                let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                icons::paint(ui.painter(), r, icon, ink, false);
                ui.label(RichText::new(word).font(theme::bold(13.0)).color(color));
                if let Some((line, col)) = note.at {
                    let label = crate::tr!(
                        l,
                        "Go to line {line}, column {col}",
                        "Aller à la ligne {line}, colonne {col}",
                        line,
                        col
                    );
                    if ui.link(RichText::new(label).color(color)).clicked() {
                        go = Some((line, col));
                    }
                }
                ui.add(egui::Label::new(RichText::new(&note.text).color(color)).wrap());
            });
        });
    if let Some((line, col)) = go {
        v.goto = Some(char_at(&tab.text, line, col));
        v.focus = true;
    }
}

/// One line of a preview: kept (` `), lost (`-`) or gained (`+`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffSign {
    Same,
    Removed,
    Added,
}

/// The lines `before` loses and `after` gains, in order (a longest common subsequence of the
/// lines; past [`MAX_DIFF_LINES`] lines on either side, every line of `before` lost and every
/// line of `after` gained).
pub fn diff_lines<'a>(before: &'a str, after: &'a str) -> Vec<(DiffSign, &'a str)> {
    let a: Vec<&str> = before.lines().collect();
    let b: Vec<&str> = after.lines().collect();
    if a.len() > MAX_DIFF_LINES || b.len() > MAX_DIFF_LINES {
        let mut out: Vec<(DiffSign, &str)> = a.iter().map(|l| (DiffSign::Removed, *l)).collect();
        out.extend(b.iter().map(|l| (DiffSign::Added, *l)));
        return out;
    }
    // lengths of the common subsequences of the suffixes
    let w = b.len() + 1;
    let mut table = vec![0u32; (a.len() + 1) * w];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            let v = if a.get(i) == b.get(j) {
                table
                    .get((i + 1) * w + j + 1)
                    .copied()
                    .unwrap_or(0)
                    .saturating_add(1)
            } else {
                let down = table.get((i + 1) * w + j).copied().unwrap_or(0);
                let right = table.get(i * w + j + 1).copied().unwrap_or(0);
                down.max(right)
            };
            if let Some(slot) = table.get_mut(i * w + j) {
                *slot = v;
            }
        }
    }
    let at = |i: usize, j: usize| table.get(i * w + j).copied().unwrap_or(0);
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::with_capacity(a.len().max(b.len()));
    while i < a.len() || j < b.len() {
        match (a.get(i), b.get(j)) {
            (Some(x), Some(y)) if x == y => {
                out.push((DiffSign::Same, *x));
                i += 1;
                j += 1;
            }
            (Some(x), Some(_)) if at(i + 1, j) >= at(i, j + 1) => {
                out.push((DiffSign::Removed, *x));
                i += 1;
            }
            (_, Some(y)) => {
                out.push((DiffSign::Added, *y));
                j += 1;
            }
            (Some(x), None) => {
                out.push((DiffSign::Removed, *x));
                i += 1;
            }
            (None, None) => break,
        }
    }
    out
}

/// A change's title: `Added measure Sales[Total]`, `Renamed table Orders (was Sales)`.
pub fn change_title(c: &Change, l: Lang) -> String {
    let name = match &c.table {
        Some(t) if c.kind != "table" && !c.name.is_empty() => format!("{t}[{}]", c.name),
        Some(t) if c.name.is_empty() => t.clone(),
        _ => c.name.clone(),
    };
    let kind = &c.kind;
    let mut s = match c.action.as_str() {
        "added" => crate::tr!(l, "Added {kind} {name}", "Ajouté {kind} {name}", kind, name),
        "renamed" => crate::tr!(l, "Renamed {kind} {name}", "Renommé {kind} {name}", kind, name),
        "removed" => crate::tr!(l, "Removed {kind} {name}", "Supprimé {kind} {name}", kind, name),
        _ if c.unchanged => crate::tr!(l, "Unchanged {kind} {name}", "Inchangé {kind} {name}", kind, name),
        _ => crate::tr!(l, "Replaced {kind} {name}", "Remplacé {kind} {name}", kind, name),
    };
    if let Some(from) = &c.from {
        s.push_str(&crate::tr!(l, " (was {from})", " (avant : {from})", from));
    }
    s
}

/// `Added 1, changed 2, removed 1, unchanged 3.`: what the preview's changes come to.
pub fn change_summary(changes: &[Change], l: Lang) -> String {
    let count = |f: &dyn Fn(&Change) -> bool| changes.iter().filter(|c| f(c)).count();
    let (added, removed) = (count(&|c| c.action == "added"), count(&|c| c.action == "removed"));
    let unchanged = count(&|c| c.unchanged);
    let changed = changes.len() - added - removed - unchanged;
    crate::tr!(
        l,
        "Added {added}, changed {changed}, removed {removed}, unchanged {unchanged}.",
        "Ajoutés : {added}, modifiés : {changed}, supprimés : {removed}, inchangés : {unchanged}.",
        added,
        changed,
        removed,
        unchanged
    )
}

/// The Problems or the Preview pane of the tab shown: its header (the two panes and Close),
/// then the problems (a click goes to the line) or the changes with their lines.
fn pane_ui(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let v = &mut app.cmd.tmdl;
    let Some(pane) = v.pane else { return };
    let Some(tab) = v.tabs.get(v.active) else {
        return;
    };
    let check = tab.current_check().cloned();
    let pending = check.is_none() && !tab.text.trim().is_empty();
    let count = check.as_ref().map_or(0, |c| c.problems.len());
    let mut go = None;
    let mut show = Some(pane);
    ui.horizontal(|ui| {
        let label = crate::tr!(l, "Problems ({count})", "Problèmes ({count})", count);
        if widgets::tab(ui, &label, pane == Pane::Problems, false).clicked() {
            show = Some(Pane::Problems);
        }
        if widgets::tab(ui, l.t("Preview", "Aperçu"), pane == Pane::Preview, false).clicked() {
            show = Some(Pane::Preview);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (cr, cresp) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::click());
            if cresp.hovered() {
                ui.painter().rect_filled(cr, CornerRadius::same(4), t.hover);
            }
            icons::paint(ui.painter(), cr.shrink(5.0), Icon::Close, t.text_dim, false);
            let tip = l.t("Close the pane", "Fermer le volet");
            cresp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
            if cresp.on_hover_text(tip).clicked() {
                show = None;
            }
        });
    });
    egui::ScrollArea::vertical()
        .id_salt(("bicraft-tmdl-pane", tab.id, pane == Pane::Preview))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if pending {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(l.t("Checking…", "Vérification…")).color(t.text_dim));
                });
                return;
            }
            let Some(c) = check else {
                ui.label(RichText::new(l.t("Nothing to check.", "Rien à vérifier.")).color(t.text_dim));
                return;
            };
            match pane {
                Pane::Problems => {
                    if c.problems.is_empty() {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                            icons::paint(ui.painter(), r, Icon::Check, t.ok, false);
                            ui.label(
                                RichText::new(l.t("No problems found.", "Aucun problème détecté."))
                                    .color(t.text),
                            );
                        });
                    }
                    for p in &c.problems {
                        let (icon, ink, word) = if p.error {
                            (Icon::Warning, t.err, l.t("Error", "Erreur"))
                        } else {
                            (Icon::Info, t.warn, l.t("Warning", "Avertissement"))
                        };
                        let at = crate::tr!(
                            l,
                            "Line {line}, column {column}",
                            "Ligne {line}, colonne {column}",
                            line = p.line,
                            column = p.column
                        );
                        let row = ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                            icons::paint(ui.painter(), r, icon, ink, false);
                            ui.label(RichText::new(word).font(theme::bold(12.0)).color(t.text));
                            ui.label(RichText::new(&at).color(t.text_dim));
                            ui.add(egui::Label::new(RichText::new(&p.message).color(t.text)).truncate());
                        });
                        let full = format!("{word}: {at}: {}", p.message);
                        let r = ui.interact(
                            row.response.rect,
                            ui.scope_id().with((
                                "bicraft-tmdl-problem",
                                tab.id,
                                p.line,
                                p.column,
                                &p.message,
                            )),
                            Sense::click(),
                        );
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &full));
                        if r.hovered() {
                            ui.painter().rect_stroke(
                                row.response.rect.expand(1.0),
                                CornerRadius::same(3),
                                Stroke::new(1.0, t.border),
                                egui::StrokeKind::Outside,
                            );
                        }
                        if r.on_hover_text(&full).clicked() {
                            go = Some((p.line, p.column));
                        }
                    }
                }
                Pane::Preview => {
                    if !c.applies {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                            icons::paint(ui.painter(), r, Icon::Warning, t.err, false);
                            ui.label(
                                RichText::new(l.t(
                                    "Apply would fail: see Problems.",
                                    "Appliquer échouerait : voir Problèmes.",
                                ))
                                .color(t.err_text),
                            );
                        });
                    }
                    if let Some(u) = &c.upgrade {
                        let (from, to) = (u.from, u.to);
                        ui.label(
                            RichText::new(crate::tr!(
                                l,
                                "Apply will ask to raise the compatibility level from {from} to {to}.",
                                "Appliquer demandera de passer le niveau de compatibilité de {from} à {to}.",
                                from,
                                to
                            ))
                            .color(t.text),
                        );
                    }
                    if !c.changes.is_empty() {
                        ui.label(RichText::new(change_summary(&c.changes, l)).color(t.text_dim));
                    } else if c.applies {
                        ui.label(RichText::new(l.t("No change.", "Aucune modification.")).color(t.text_dim));
                    }
                    for ch in &c.changes {
                        ui.label(
                            RichText::new(change_title(ch, l))
                                .font(theme::bold(12.0))
                                .color(t.text),
                        );
                        if ch.unchanged {
                            continue;
                        }
                        let before = ch.before.as_deref().unwrap_or("");
                        let after = ch.after.as_deref().unwrap_or("");
                        for (sign, line) in diff_lines(before, after) {
                            let (mark, color) = match sign {
                                DiffSign::Same => ("  ", t.text_dim),
                                DiffSign::Removed => ("- ", t.err_text),
                                DiffSign::Added => ("+ ", t.text),
                            };
                            let text = format!("{mark}{line}");
                            let mut rt = RichText::new(text).font(crate::formula::mono()).color(color);
                            if sign == DiffSign::Removed {
                                rt = rt.strikethrough();
                            }
                            ui.label(rt);
                        }
                        ui.add_space(6.0);
                    }
                }
            }
        });
    let v = &mut app.cmd.tmdl;
    v.pane = show;
    if let Some((line, col)) = go
        && let Some(tab) = v.tabs.get(v.active)
    {
        v.goto = Some(char_at(&tab.text, line, col));
        v.focus = true;
    }
}

/// What the tab strip asked for (done after drawing).
#[derive(Default)]
struct StripAct {
    select: Option<usize>,
    close: Option<u64>,
    /// Close to the right: every tab after this one.
    close_right: Option<u64>,
    duplicate: Option<u64>,
    /// Start renaming, or the name being typed.
    renaming: Option<(u64, String)>,
    commit: Option<(u64, String)>,
    cancel: bool,
    add: bool,
}

/// The script tabs: a click shows one, a double click or its menu renames it, its menu
/// duplicates or closes it, × closes it, + adds one.
fn tab_strip(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let mut a = StripAct::default();
    let v = &app.cmd.tmdl;
    egui::ScrollArea::horizontal()
        .id_salt("bicraft-tmdl-tabs")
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
                                l.t("Script name", "Nom du script"),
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
                        let after = i.saturating_add(1) < v.tabs.len();
                        let r = ui.add_enabled(
                            after,
                            egui::Button::new(l.t("Close to the right", "Fermer les onglets à droite")),
                        );
                        let r = r.why_disabled(l.t("This is the last script.", "C'est le dernier script."));
                        if r.clicked() {
                            a.close_right = Some(q.id);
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
                let tip = l.t("New script", "Nouveau script");
                presp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, !full, tip));
                if presp.on_hover_text(tip).clicked() && !full {
                    a.add = true;
                }
            });
        });
    let v = &mut app.cmd.tmdl;
    if let Some((id, name)) = a.commit {
        v.renaming = None;
        if !v.rename(id, &name) {
            app.status = l
                .t(
                    "A script tab needs a name that no other tab has.",
                    "Un onglet de script a besoin d'un nom qu'aucun autre onglet n'a.",
                )
                .to_string();
        }
    } else if a.cancel {
        v.renaming = None;
    } else if a.renaming.is_some() {
        v.renaming = a.renaming;
    }
    let v = &mut app.cmd.tmdl;
    if let Some(i) = a.select {
        v.active = i;
        v.focus = true;
    }
    if let Some(id) = a.duplicate {
        v.duplicate(id, l);
    }
    if let Some(id) = a.close_right {
        v.close_right(id);
    }
    if let Some(id) = a.close {
        v.close(id, l);
    }
    if a.add {
        v.add(l, String::new());
    }
}
