//! Recording a macro ([`crate::macro_file`]): while it is on, every command its author runs that a
//! macro may hold is noted with its parameters, whoever sent it (a button, the CLI, an agent).
//! What Undo takes back leaves the recording too, and so does a batch that failed. Stopping turns
//! the notes into steps to play elsewhere ([`Recording::finish`]):
//!
//! - a page, a visual or a bookmark made on the way becomes a name the next steps use;
//! - the same change made to several objects becomes one step on each of them (each table visual of
//!   this page, each table named `Fact*`);
//! - any other visual becomes the selected one, any other page the page shown;
//! - a table, a column or a measure of the model becomes a question, answered by default with what
//!   was recorded.
//!
//! Role: record command

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use bicraft_daxlang::Class;
use bicraft_model::SemanticModel;
use serde_json::{Map, Value, json};

use crate::command_ui::{Kind, Obj};
use crate::edit::{dax_column, dax_measure, parse_column_ref};
use crate::macro_file::{
    Ask, AskKind, MAX_ASKS, MAX_STEPS, Macro, Step, Target, Where, allowed, check_params, escape, given_by,
    has_key, key_of, together,
};
use crate::{Command, Session, call_scope, history, is_mutating};

/// Most commands kept while recording: what Undo takes back is dropped from them later.
const MAX_NOTED: usize = 1_000;
/// Most bytes of parameters kept.
const MAX_NOTED_BYTES: usize = 8 << 20;
/// Most commands listed as left out.
const MAX_LEFT_OUT: usize = 50;
/// Deepest parameters read for names.
const MAX_DEPTH: usize = 64;

/// A command noted.
#[derive(Debug, Clone)]
struct Note {
    command: &'static str,
    params: Map<String, Value>,
    /// The visuals it was run on, with their types, and the page by its name.
    visuals: Vec<(String, Option<String>)>,
    page: Option<String>,
    /// The pages, visuals and bookmarks it made.
    made: Vec<String>,
    /// Its undo step; `None`: it changed nothing, or its batch still runs.
    undo: Option<u64>,
    settled: bool,
    undone: bool,
}

/// What one author records.
#[derive(Debug, Clone, Default)]
pub(crate) struct Recording {
    notes: Vec<Note>,
    bytes: usize,
    /// Commands run and not kept, with why.
    left_out: Vec<(String, String)>,
    /// The names of the model when it began: what the recording makes itself is no question.
    tables: BTreeSet<String>,
    measures: BTreeSet<String>,
    columns: BTreeSet<(String, String)>,
    /// The last undo step seen.
    last: u64,
}

/// The recordings of a session, one for each of its editors.
#[derive(Debug, Default)]
pub(crate) struct Recordings(BTreeMap<Option<Arc<str>>, Recording>);

/// Where the recordings were: how many notes each has.
pub(crate) type Mark = Vec<(Option<Arc<str>>, usize)>;

impl Recordings {
    pub fn mark(&self) -> Mark {
        self.0.iter().map(|(k, r)| (k.clone(), r.notes.len())).collect()
    }

    pub fn back_to(&mut self, mark: &Mark) {
        for (k, n) in mark {
            if let Some(r) = self.0.get_mut(k) {
                r.notes.truncate(*n);
            }
        }
    }
}

/// `macro.record`: starts recording what the caller does.
pub(crate) fn start(s: &mut Session) -> Result<Value, String> {
    let me = call_scope::author_now();
    if s.recordings.0.contains_key(&me) {
        return Err("a macro is being recorded already: macro.stop ends it".into());
    }
    let mut r = Recording {
        last: history::step_numbers(s).0.last().copied().unwrap_or(0),
        ..Recording::default()
    };
    for t in s.model.iter().flat_map(|m| &m.tables) {
        r.tables.insert(t.name.to_lowercase());
        r.measures
            .extend(t.measures.iter().map(|x| x.name.to_lowercase()));
        r.columns.extend(
            t.columns
                .iter()
                .map(|c| (t.name.to_lowercase(), c.name.to_lowercase())),
        );
    }
    s.recordings.0.insert(me, r);
    Ok(json!({"recording": true}))
}

/// Ends the caller's recording.
pub(crate) fn take(s: &mut Session) -> Result<Recording, String> {
    settle(s);
    s.recordings
        .0
        .remove(&call_scope::author_now())
        .ok_or_else(|| "no macro is being recorded: macro.record starts one".into())
}

/// Goes on with a recording that could not be kept.
pub(crate) fn put_back(s: &mut Session, r: Recording) {
    s.recordings.0.insert(call_scope::author_now(), r);
}

/// What the caller records now: `null`, or how much of it there is.
pub(crate) fn state(s: &Session) -> Value {
    match s.recordings.0.get(&call_scope::author_now()) {
        None => Value::Null,
        Some(r) => json!({
            "steps": r.notes.iter().filter(|n| !n.undone).count(),
            "left_out": r.left_out.len(),
        }),
    }
}

/// What a command found before it ran, for [`after`].
pub(crate) struct Before(Vec<String>);

/// Before command `id` runs: `None` when nobody it is of records.
pub(crate) fn before(s: &Session, id: &str) -> Option<Before> {
    if s.recordings.0.is_empty() || !is_mutating(id) {
        return None;
    }
    s.recordings
        .0
        .contains_key(&call_scope::author_now())
        .then(|| Before(crate::macro_run::names(s.report.as_ref())))
}

/// Command `id` was done: notes it.
pub(crate) fn after(s: &mut Session, id: &str, params: &Value, before: Option<Before>) {
    let Some(Before(names)) = before else { return };
    if !id.starts_with("edit.") && !["view.", "macro."].iter().any(|p| id.starts_with(p)) {
        let made = crate::macro_run::made(&names, crate::macro_run::names(s.report.as_ref()));
        let noted = note(s, id, params, made);
        if let Some(r) = s.recordings.0.get_mut(&call_scope::author_now()) {
            r.keep(id, noted);
        }
    }
    if !history::in_batch(s) {
        settle(s);
    }
}

/// Gives the notes their undo steps, and marks those Undo took back.
pub(crate) fn settle(s: &mut Session) {
    if s.recordings.0.is_empty() {
        return;
    }
    let (undo, redo) = history::step_numbers(s);
    let newest = undo.last().copied().unwrap_or(0);
    let Some(r) = s.recordings.0.get_mut(&call_scope::author_now()) else {
        return;
    };
    let step = (newest > r.last).then_some(newest);
    r.last = r.last.max(newest);
    for n in &mut r.notes {
        if !n.settled {
            n.settled = true;
            n.undo = step;
        }
        if let Some(u) = n.undo {
            n.undone = redo.contains(&u) || (n.undone && !undo.contains(&u));
        }
    }
}

/// The note of a command done, or why a macro does not hold it.
fn note(s: &Session, id: &str, params: &Value, made: Vec<String>) -> Result<Note, String> {
    let (id, params) = as_data(s, id, params);
    let cmd = allowed(id)?;
    let params: Map<String, Value> = match params {
        Value::Object(o) => o
            .into_iter()
            // (what the author read before writing is no part of the edit)
            .filter(|(k, _)| k != "expected_expression")
            .collect(),
        _ => Map::new(),
    };
    check_params(cmd, &Value::Object(params.clone()))?;
    let text = |k: &str| params.get(k).and_then(Value::as_str);
    let report = s.report.as_ref();
    let page = report.zip(text("page")).and_then(|(r, p)| {
        let i = crate::report::page_index(r, p).ok()?;
        r.pages.get(i)
    });
    let mut visuals: Vec<(String, Option<String>)> = Vec::new();
    let several = params
        .get("visuals")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    for name in several.filter_map(Value::as_str).chain(text("visual")) {
        let v = page.and_then(|p| p.visuals.get(crate::report::visual_index(p, name).ok()?));
        let one = v.map_or((name.to_string(), None), |v| {
            (v.name.clone(), v.visual_type.clone())
        });
        if !visuals.contains(&one) {
            visuals.push(one);
        }
    }
    Ok(Note {
        command: cmd.id,
        page: page
            .map(|p| p.name.clone())
            .or_else(|| text("page").map(str::to_string)),
        params,
        visuals,
        made,
        undo: None,
        settled: false,
        undone: false,
    })
}

/// A theme read from a file is kept as the theme itself.
fn as_data<'c>(s: &Session, id: &'c str, params: &Value) -> (&'c str, Value) {
    if id != "theme.import" {
        return (id, params.clone());
    }
    let theme = crate::theme_edit::theme_get(s, &json!({}))
        .ok()
        .and_then(|t| t.pointer("/custom/theme").cloned())
        .filter(Value::is_object);
    match theme {
        Some(t) => ("theme.set", json!({"theme": t, "force": true})),
        None => (id, params.clone()),
    }
}

impl Recording {
    fn keep(&mut self, id: &str, noted: Result<Note, String>) {
        let full = "the recording is full";
        match noted {
            Ok(n) => {
                let size = serde_json::to_vec(&n.params).map_or(usize::MAX, |b| b.len());
                let bytes = self.bytes.saturating_add(size);
                if self.notes.len() >= MAX_NOTED || bytes > MAX_NOTED_BYTES {
                    self.leave(id, full.into());
                    return;
                }
                self.bytes = bytes;
                self.notes.push(n);
            }
            Err(why) => self.leave(id, why),
        }
    }

    fn leave(&mut self, id: &str, why: String) {
        if self.left_out.len() < MAX_LEFT_OUT && !self.left_out.iter().any(|(i, w)| i == id && *w == why) {
            self.left_out.push((id.to_string(), why));
        }
    }

    /// The commands run while recording that the macro does not hold.
    pub fn left_out(&self) -> Vec<Value> {
        self.left_out
            .iter()
            .map(|(id, why)| json!({"command": id, "why": why}))
            .collect()
    }

    /// The recording as a macro called `name`.
    pub fn finish(mut self, model: Option<&SemanticModel>, name: &str) -> (Macro, Vec<Value>) {
        let notes: Vec<Note> = std::mem::take(&mut self.notes)
            .into_iter()
            .filter(|n| !n.undone)
            .collect();
        let mut names = Names::default();
        let mut merged: Vec<Merged> = Vec::new();
        for n in notes {
            self.add(&mut merged, &mut names, n);
        }
        if merged.len() > MAX_STEPS {
            for m in merged.drain(MAX_STEPS..) {
                self.leave(m.command, format!("a macro holds at most {MAX_STEPS} steps"));
            }
        }
        let mut asks = Asks {
            of: &self,
            model,
            ids: &mut names,
            ask: Vec::new(),
        };
        let steps = merged.into_iter().map(|m| m.step(&mut asks)).collect();
        let ask = asks.ask;
        let m = Macro {
            name: name.to_string(),
            description: None,
            ask,
            steps,
        };
        (m, self.left_out())
    }

    /// Adds a note to the steps: the same change of another object joins the step there is.
    fn add(&self, merged: &mut Vec<Merged>, names: &mut Names, mut n: Note) {
        // only the last of the places a visual was dragged to
        if n.command == "visual.set_position"
            && let Some(last) = merged.last_mut()
            && last.command == n.command
            && last.params.keys().eq(n.params.keys())
            && ["page", "visual"]
                .iter()
                .all(|k| last.params.get(*k) == n.params.get(*k))
        {
            last.params = n.params;
            return;
        }
        let Ok(cmd) = allowed(n.command) else { return };
        let on = self.object(cmd, &n, names);
        let makes: Vec<String> = n.made.iter().map(|name| names.make(name, cmd)).collect();
        let shared: Map<String, Value> = match &on {
            Some(on) => {
                let own = on.keys(cmd);
                n.params
                    .iter()
                    .filter(|(k, _)| !own.contains(&k.as_str()))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect()
            }
            None => n.params.clone(),
        };
        if let Some(on) = &on
            && makes.is_empty()
            && !together(cmd)
        {
            for m in merged.iter_mut().rev() {
                // past a step on something else, the order may matter
                let Some(at) = m.on.as_mut().filter(|at| at.same_kind(on) && m.makes.is_empty()) else {
                    break;
                };
                if m.command == n.command && m.shared == shared && at.join(on) {
                    return;
                }
                if at.meets(on) {
                    break;
                }
            }
        }
        merged.push(Merged {
            command: n.command,
            params: std::mem::take(&mut n.params),
            shared,
            on,
            makes,
        });
    }

    /// The object of the report or of the model a note changes, when it was there before.
    fn object(&self, cmd: &Command, n: &Note, names: &Names) -> Option<On> {
        let made = |x: &str| names.made.contains_key(x);
        let page = n.page.clone().filter(|p| !made(p));
        if has_key(cmd, "page")
            && (has_key(cmd, "visual") || has_key(cmd, "visuals"))
            && !n.visuals.is_empty()
        {
            let page = page?;
            // a visual made on the way has its own name: only its page is another one
            if n.visuals.iter().any(|(v, _)| made(v)) {
                return n
                    .visuals
                    .iter()
                    .all(|(v, _)| made(v))
                    .then(|| On::Pages(vec![page]));
            }
            let of = n
                .visuals
                .iter()
                .map(|(v, t)| (page.clone(), v.clone(), t.clone()))
                .collect();
            return Some(On::Visuals(of));
        }
        if has_key(cmd, "page") {
            return Some(On::Pages(vec![page?]));
        }
        let text = |k: &str| n.params.get(k).and_then(Value::as_str);
        // an object made with a name of its own is the step's, its table is asked
        let table = |k: &str| text(k).filter(|t| self.tables.contains(&t.to_lowercase()));
        for (what, measures) in [(Obj::Column, false), (Obj::Measure, true)] {
            if let Some(k) = key_of(cmd, what)
                && let Some(name) = text(k)
            {
                let t = table("table")?;
                let known = if measures {
                    self.measures.contains(&name.to_lowercase())
                } else {
                    self.columns.contains(&(t.to_lowercase(), name.to_lowercase()))
                };
                return known.then(|| On::Fields(measures, vec![(t.to_string(), name.to_string())]));
            }
        }
        let k = key_of(cmd, Obj::Table)?;
        Some(On::Tables(vec![table(k)?.to_string()]))
    }
}

/// What a step changes.
#[derive(Debug, Clone, PartialEq)]
enum On {
    /// Page, visual, type.
    Visuals(Vec<(String, String, Option<String>)>),
    Pages(Vec<String>),
    Tables(Vec<String>),
    /// Measures or columns, by table and name.
    Fields(bool, Vec<(String, String)>),
}

fn add_new<T: PartialEq + Clone>(to: &mut Vec<T>, more: &[T]) -> bool {
    if more.iter().any(|x| to.contains(x)) {
        return false;
    }
    to.extend_from_slice(more);
    true
}

impl On {
    fn same_kind(&self, o: &On) -> bool {
        match (self, o) {
            (On::Fields(a, _), On::Fields(b, _)) => a == b,
            _ => std::mem::discriminant(self) == std::mem::discriminant(o),
        }
    }

    /// The objects of `o` too; `false` when one of them is there already.
    fn join(&mut self, o: &On) -> bool {
        match (self, o) {
            (On::Visuals(a), On::Visuals(b)) => add_new(a, b),
            (On::Pages(a), On::Pages(b)) | (On::Tables(a), On::Tables(b)) => add_new(a, b),
            (On::Fields(x, a), On::Fields(y, b)) if x == y => add_new(a, b),
            _ => false,
        }
    }

    fn meets(&self, o: &On) -> bool {
        let mut mine = self.clone();
        self.same_kind(o) && !mine.join(o)
    }

    /// The parameters that name it.
    fn keys(&self, cmd: &Command) -> Vec<&'static str> {
        given_by(cmd, &self.target())
    }

    /// The likely target: what the recorded objects have in common.
    fn target(&self) -> Target {
        match self {
            On::Visuals(v) if v.len() < 2 => Target::Selected,
            On::Visuals(v) => {
                let first = v.first();
                let of = first.and_then(|f| f.2.clone());
                if of.is_none() || v.iter().any(|x| x.2 != of) {
                    return Target::EachSelected;
                }
                let one_page = v.iter().all(|x| Some(&x.0) == first.map(|f| &f.0));
                Target::Visuals {
                    of,
                    on: if one_page {
                        Where::CurrentPage
                    } else {
                        Where::EveryPage
                    },
                }
            }
            On::Pages(p) if p.len() < 2 => Target::CurrentPage,
            On::Pages(_) => Target::EachPage,
            On::Tables(t) => Target::Tables {
                name: pattern(t.iter().map(String::as_str)),
            },
            On::Fields(measures, f) => Target::Fields {
                measures: *measures,
                table: pattern(f.iter().map(|x| x.0.as_str())),
                name: pattern(f.iter().map(|x| x.1.as_str())),
            },
        }
    }

    /// Whether a target says it better than a question would.
    fn targeted(&self) -> bool {
        match self {
            On::Visuals(_) | On::Pages(_) => true,
            On::Tables(t) => t.len() > 1,
            On::Fields(_, f) => f.len() > 1,
        }
    }
}

/// The names' common beginning and end, `*` for the rest; the name itself when they are one.
fn pattern<'a>(names: impl Iterator<Item = &'a str> + Clone) -> String {
    let mut all = names.map(|n| n.chars().collect::<Vec<char>>());
    let Some(first) = all.next() else {
        return "*".into();
    };
    let (mut start, mut end) = (first.len(), first.len());
    let mut shortest = first.len();
    let mut same = true;
    for n in all {
        same &= n == first;
        shortest = shortest.min(n.len());
        start = start.min(first.iter().zip(&n).take_while(|(a, b)| a == b).count());
        end = end.min(
            first
                .iter()
                .rev()
                .zip(n.iter().rev())
                .take_while(|(a, b)| a == b)
                .count(),
        );
    }
    if same {
        return first.into_iter().collect();
    }
    end = end.min(shortest.saturating_sub(start));
    // one letter in common is a chance, not a rule
    let keep = |n: usize| if n < 2 { 0 } else { n };
    let (start, end) = (keep(start), keep(end));
    let head: String = first.iter().take(start).collect();
    let tail: String = first.iter().skip(first.len().saturating_sub(end)).collect();
    format!("{head}*{tail}")
}

/// Steps with the objects they change put together.
#[derive(Debug)]
struct Merged {
    command: &'static str,
    /// The first note's.
    params: Map<String, Value>,
    /// Without what names the object.
    shared: Map<String, Value>,
    on: Option<On>,
    makes: Vec<String>,
}

impl Merged {
    fn step(self, asks: &mut Asks<'_, '_>) -> Step {
        let one = match &self.on {
            Some(On::Fields(measures, f)) if f.len() == 1 => f.first().map(|f| (*measures, f.clone())),
            _ => None,
        };
        let several = self
            .on
            .as_ref()
            .is_some_and(|on| on.targeted() && on.target().many());
        let on = self
            .on
            .filter(|on| on.targeted())
            // what a step makes has one name: it is run once
            .filter(|_| self.makes.is_empty() || !several);
        let cmd = allowed(self.command).ok();
        let (params, target, recorded) = match (on, cmd) {
            (Some(on), Some(cmd)) => {
                let mut target = on.target();
                if together(cmd) && target == Target::Selected {
                    target = Target::EachSelected;
                }
                let own = given_by(cmd, &target);
                let recorded = if several {
                    Map::new()
                } else {
                    self.params
                        .iter()
                        .filter(|(k, _)| own.contains(&k.as_str()))
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect()
                };
                (self.shared, Some(target), recorded)
            }
            _ => (self.params, None, Map::new()),
        };
        let mut out = Map::new();
        for (k, v) in params {
            let v = if one.is_some() && k == "table" {
                v
            } else {
                asks.general(cmd, &k, v)
            };
            out.insert(k, v);
        }
        // the one column or measure a step changes is one question, not two
        if let (Some((measures, (table, name))), Some(cmd)) = (one, cmd)
            && let Some(key) = key_of(cmd, if measures { Obj::Measure } else { Obj::Column })
        {
            let mut place = |form: &str| {
                if measures {
                    asks.measure(&name, form)
                } else {
                    asks.column(&table, &name, form)
                }
            };
            if let (Some(t), Some(n)) = (place(":table"), place(":name")) {
                out.insert("table".into(), json!(t));
                out.insert(key.into(), json!(n));
            }
        }
        Step {
            command: self.command.to_string(),
            params: out,
            target,
            recorded,
            makes: self.makes,
        }
    }
}

/// The names given to questions and to what steps make.
#[derive(Debug, Default)]
struct Names {
    used: BTreeSet<String>,
    /// The name in the recorded report → the name in the macro.
    made: BTreeMap<String, String>,
}

impl Names {
    fn fresh(&mut self, stem: &str) -> String {
        let mut id = String::new();
        for c in stem.chars().take(40) {
            if c.is_ascii_alphanumeric() {
                id.push(c.to_ascii_lowercase());
            } else if !id.ends_with('_') && !id.is_empty() {
                id.push('_');
            }
        }
        let id = id.trim_end_matches('_');
        let stem = if id.is_empty() || id == crate::macro_file::TARGET {
            "name"
        } else {
            id
        };
        let mut id = stem.to_string();
        let mut n = 1usize;
        while !self.used.insert(id.clone()) {
            n = n.saturating_add(1);
            id = format!("{stem}_{n}");
        }
        id
    }

    fn make(&mut self, name: &str, cmd: &Command) -> String {
        let stem = match cmd.id.split('.').next() {
            Some("page") => "page",
            Some("bookmark") => "bookmark",
            Some(s @ ("textbox" | "button" | "shape" | "icon" | "image")) => s,
            _ => "visual",
        };
        let id = self.fresh(&format!("new_{stem}"));
        self.made.insert(name.to_string(), id.clone());
        id
    }
}

/// Writes the parameters for any model: the names of this one become questions.
struct Asks<'r, 'n> {
    of: &'r Recording,
    model: Option<&'r SemanticModel>,
    ids: &'n mut Names,
    ask: Vec<Ask>,
}

impl Asks<'_, '_> {
    /// The place of a question about `default`; `None` when the macro asks enough already.
    fn place(&mut self, kind: AskKind, default: String, form: &str) -> Option<String> {
        let id = match self
            .ask
            .iter()
            .find(|a| a.kind == kind && a.default == Some(json!(default)))
        {
            Some(a) => a.id.clone(),
            None if self.ask.len() >= MAX_ASKS => return None,
            None => {
                let id = self.ids.fresh(&default);
                self.ask.push(Ask {
                    id: id.clone(),
                    kind,
                    label: None,
                    default: Some(json!(default)),
                });
                id
            }
        };
        Some(format!("{{{{{id}{form}}}}}"))
    }

    fn table(&mut self, name: &str, form: &str) -> Option<String> {
        if !self.of.tables.contains(&name.to_lowercase()) {
            return None;
        }
        let own = self
            .model
            .and_then(|m| m.table(name))
            .map_or(name, |t| t.name.as_str());
        self.place(AskKind::Table, own.to_string(), form)
    }

    fn column(&mut self, table: &str, name: &str, form: &str) -> Option<String> {
        if !self
            .of
            .columns
            .contains(&(table.to_lowercase(), name.to_lowercase()))
        {
            return None;
        }
        self.place(AskKind::Column, dax_column(table, name), form)
    }

    fn measure(&mut self, name: &str, form: &str) -> Option<String> {
        if !self.of.measures.contains(&name.to_lowercase()) {
            return None;
        }
        self.place(AskKind::Measure, dax_measure(name), form)
    }

    /// Parameter `key` of `cmd`, for any report.
    fn general(&mut self, cmd: Option<&Command>, key: &str, v: Value) -> Value {
        let kind = cmd
            .and_then(|c| c.form.iter().find(|p| p.name == key))
            .map(|p| p.kind);
        if let (Some(Kind::Name(what)), Value::String(s)) = (kind, &v) {
            let place = match what {
                Obj::Table => self.table(s, ""),
                Obj::Measure => self.measure(s, ":name"),
                _ => None,
            };
            if let Some(p) = place {
                return Value::String(p);
            }
        }
        // what a new object is called, a title or a description is a text, whatever it says
        let words = matches!(kind, Some(Kind::Text | Kind::Color | Kind::Enum(_)));
        self.walk(v, words, kind == Some(Kind::Dax), 0)
    }

    fn walk(&mut self, v: Value, words: bool, dax: bool, depth: usize) -> Value {
        if depth > MAX_DEPTH {
            return v;
        }
        let next = depth.saturating_add(1);
        match v {
            Value::String(s) => Value::String(self.text(&s, words, dax)),
            Value::Array(a) => a.into_iter().map(|x| self.walk(x, words, dax, next)).collect(),
            Value::Object(o) => {
                // `{table, column}`, `{table, name}`: a pair of names
                let pair = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_string);
                let (table, column) = (pair("table"), pair("column"));
                let place = table
                    .zip(column)
                    .and_then(|(t, c)| Some((self.column(&t, &c, ":table")?, self.column(&t, &c, ":name")?)));
                o.into_iter()
                    .map(|(k, v)| {
                        let v = match (&place, k.as_str()) {
                            (Some((t, _)), "table") => json!(t),
                            (Some((_, c)), "column") => json!(c),
                            _ => {
                                let dax = dax || k == "expression";
                                self.walk(v, words, dax, next)
                            }
                        };
                        (k, v)
                    })
                    .collect()
            }
            other => other,
        }
    }

    fn text(&mut self, s: &str, words: bool, dax: bool) -> String {
        if let Some(id) = self.ids.made.get(s) {
            return format!("{{{{{id}}}}}");
        }
        // `Sales[Amount]`, `Sum(Sales[Amount])`, `[Total]`: a field, wherever it stands
        let field = !words && s.len() < 1_000 && crate::refs::parse_field(s).is_ok();
        if dax || field { self.dax(s) } else { escape(s) }
    }

    /// DAX with the names of the model replaced by places.
    fn dax(&mut self, s: &str) -> String {
        let toks = bicraft_daxlang::lex(s);
        let word = |i: usize| toks.get(i).and_then(|t| Some((t, s.get(t.range.clone())?)));
        // a variable may have the name of a table
        let vars: BTreeSet<String> = (0..toks.len())
            .filter(|i| word(*i).is_some_and(|(_, w)| w.eq_ignore_ascii_case("var")))
            .filter_map(|i| word(i.saturating_add(1)).map(|(_, w)| w.to_lowercase()))
            .collect();
        let mut out = String::new();
        let (mut done, mut i) = (0usize, 0usize);
        while let Some((t, w)) = word(i) {
            let (mut end, mut place, mut used) = (t.range.end, None, 1usize);
            match t.class {
                Class::Table => {
                    let next = word(i.saturating_add(1)).filter(|(n, _)| n.class == Class::Column);
                    let whole =
                        next.and_then(|(n, _)| Some((n.range.end, s.get(t.range.start..n.range.end)?)));
                    if let Some((stop, whole)) = whole
                        && let Ok((table, name)) = parse_column_ref(whole)
                    {
                        place = self
                            .column(&table, &name, ":dax")
                            .or_else(|| self.measure(&name, ":dax"));
                        if place.is_some() {
                            (end, used) = (stop, 2);
                        }
                    }
                    if place.is_none() {
                        place = self.table(&bicraft_daxlang::unquote_table(w), ":dax");
                    }
                }
                Class::Column => {
                    if let Some(n) = w.strip_prefix('[').and_then(|x| x.strip_suffix(']')) {
                        place = self.measure(&n.replace("]]", "]"), ":dax");
                    }
                }
                Class::Plain if !vars.contains(&w.to_lowercase()) => place = self.table(w, ":dax"),
                _ => {}
            }
            if let Some(p) = place {
                out.push_str(&escape(s.get(done..t.range.start).unwrap_or_default()));
                out.push_str(&p);
                done = end;
            }
            i = i.saturating_add(used);
        }
        out.push_str(&escape(s.get(done..).unwrap_or_default()));
        out
    }
}
