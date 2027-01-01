//! The DAX query view's tabs as part of the open file, and its Format query and Cancel
//! (`dax.queries`, `dax.set_queries`, `dax.format`, `dax.cancel`; docs/formats/dax-queries.md).
//!
//! `file.open` reads a PBIP project's `DAXQueries` folder into [`State`]; the app hands its tabs
//! back with `dax.set_queries` (an unsaved change of its own, not a model edit, no undo step);
//! `file.save` writes them into the project, and `file.save_as` / `project.new` into the new
//! project. A PBIX or PBIT keeps them for the session only: no public description of where a
//! package holds them (docs/gaps.md G81).
//!
//! `dax.cancel` stops the `dax.evaluate` runs of the session that started before it: each run
//! notes the session's cancel epoch when it starts ([`Running`]), `dax.cancel` moves the epoch on,
//! and the evaluator, which checks [`Session::is_cancelled`] where it checks its time budget, then
//! fails with [`crate::CANCELLED`]. `dax.cancel` is read-only, so a server runs it beside the
//! evaluation it stops (`shared.rs`).

use bicraft_model::NameCase;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use bicraft_pbip::{DaxQueries, DaxQuery};
use serde_json::{Value, json};

use crate::params::{allow, opt_str, str_param};
use crate::{Session, Source};

/// The open file's DAX query tabs.
#[derive(Debug, Default, Clone)]
pub(crate) struct State {
    pub queries: DaxQueries,
    /// Changed since the file was opened or saved.
    pub dirty: bool,
    /// Changes with every `file.open` (the app reloads its tabs when it moves).
    pub generation: u64,
    /// Why the file's queries could not be read (they are then left as they are on disk until
    /// the app sets new ones).
    pub error: Option<String>,
}

/// The session's cancel epoch and how many evaluations run.
#[derive(Debug, Default)]
pub(crate) struct Cancel {
    epoch: Arc<AtomicU64>,
    running: AtomicUsize,
}

static GENERATION: AtomicU64 = AtomicU64::new(0);

fn next_generation() -> u64 {
    GENERATION.fetch_add(1, Ordering::Relaxed).wrapping_add(1)
}

/// Where the tabs of `view` are saved: `project` (the open file is a PBIP project, or a new model that
/// a save makes one), else `session` (a PBIX, PBIT or model.bim keeps them for the session, and so does a
/// report over a published model for the TMDL scripts).
fn saved_in(s: &Session, view: View) -> &'static str {
    match &s.source {
        Some(Source::Project { project, .. }) if view == View::Tmdl => {
            if bicraft_pbip::keeps_tmdl_scripts(project) {
                "project"
            } else {
                "session"
            }
        }
        Some(Source::Project { .. }) | None => "project",
        _ => "session",
    }
}

/// Which view's tabs: the DAX query view's or the TMDL view's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum View {
    Dax,
    Tmdl,
}

impl View {
    const ALL: [View; 2] = [View::Dax, View::Tmdl];

    fn state(self, s: &Session) -> &State {
        match self {
            View::Dax => &s.dax_queries,
            View::Tmdl => &s.tmdl_scripts,
        }
    }

    fn state_mut(self, s: &mut Session) -> &mut State {
        match self {
            View::Dax => &mut s.dax_queries,
            View::Tmdl => &mut s.tmdl_scripts,
        }
    }

    fn read(self, project: &bicraft_pbip::Project) -> Result<Option<DaxQueries>, bicraft_pbip::Error> {
        match self {
            View::Dax => bicraft_pbip::read_dax_queries(project),
            View::Tmdl => bicraft_pbip::read_tmdl_scripts(project),
        }
    }

    fn write(self, project: &bicraft_pbip::Project, tabs: &DaxQueries) -> Result<(), bicraft_pbip::Error> {
        match self {
            View::Dax => bicraft_pbip::write_dax_queries(project, tabs),
            View::Tmdl => bicraft_pbip::write_tmdl_scripts(project, tabs),
        }
    }

    /// `DAX queries`, `TMDL scripts`, for messages.
    fn what(self) -> &'static str {
        match self {
            View::Dax => "DAX queries",
            View::Tmdl => "TMDL scripts",
        }
    }

    fn folder(self) -> &'static str {
        match self {
            View::Dax => bicraft_pbip::DAX_QUERIES,
            View::Tmdl => bicraft_pbip::TMDL_SCRIPTS,
        }
    }
}

/// The tabs `file.open` puts in the session: the project's DAX queries and TMDL scripts.
pub(crate) fn at_open(s: &mut Session) {
    for view in View::ALL {
        let (queries, error) = match &s.source {
            Some(Source::Project { project, .. }) => match view.read(project) {
                Ok(q) => (q.unwrap_or_default(), None),
                Err(e) => (DaxQueries::default(), Some(e.to_string())),
            },
            _ => (DaxQueries::default(), None),
        };
        *view.state_mut(s) = State {
            queries,
            dirty: false,
            generation: next_generation(),
            error,
        };
    }
}

/// The tabs of the session and of a file another program changed, put together ([`merged`]).
pub(crate) struct Merged {
    states: [(View, State); 2],
    /// The file's are others than those the session read or saved last.
    pub(crate) changed: bool,
}

/// The tabs of the file as `fresh` read it, or the session's where they are not saved and the file's did
/// not change (`file.take_changes`); `Err` when both changed.
pub(crate) fn merged(
    s: &Session,
    fresh: &Session,
    keeps: crate::history_merge::Mine<'_>,
) -> Result<Merged, String> {
    // a PBIX or a model.bim holds no tabs: they are the session's
    let in_file = matches!(s.source, Some(Source::Project { .. }));
    let read = s.disk.as_ref().map(|d| &d.tabs);
    let mut changed = false;
    let mut of = |view: View, i: usize| {
        let (mine, theirs) = (view.state(s), view.state(fresh));
        if !in_file {
            return Ok((view, mine.clone()));
        }
        let same = read.and_then(|t| t.get(i)?.as_ref()).unwrap_or(&mine.queries) == &theirs.queries;
        changed |= !same;
        if same || mine.queries == theirs.queries {
            let mut kept = mine.clone();
            kept.dirty &= mine.queries != theirs.queries;
            return Ok((view, kept));
        }
        let tabs = match view {
            View::Dax => "DAX query tabs",
            View::Tmdl => "TMDL script tabs",
        };
        match keeps(tabs) {
            Some(true) if mine.dirty => Ok((view, mine.clone())),
            None if mine.dirty => Err(format!("both changed the {tabs}")),
            _ => Ok((view, theirs.clone())),
        }
    };
    let states = [of(View::Dax, 0)?, of(View::Tmdl, 1)?];
    Ok(Merged { states, changed })
}

/// Gives the session the tabs `m`.
pub(crate) fn put(s: &mut Session, m: Merged) {
    for (view, state) in m.states {
        *view.state_mut(s) = state;
    }
}

/// `model.new`: no queries.
pub(crate) fn reset(s: &mut Session) {
    at_open(s);
}

/// What the snapshot says of `view`'s tabs: `{generation, tabs: [{name, text}], default_tab,
/// saved_in}`.
pub(crate) fn snapshot_of(s: &Session, view: View) -> Value {
    let st = view.state(s);
    json!({
        "generation": st.generation,
        "tabs": st.queries.tabs.iter().map(|t| json!({"name": t.name, "text": t.text})).collect::<Vec<_>>(),
        "default_tab": st.queries.default_tab,
        "saved_in": saved_in(s, view),
    })
}

/// The DAX query tabs in the snapshot.
pub(crate) fn snapshot(s: &Session) -> Value {
    snapshot_of(s, View::Dax)
}

/// The DAX queries or the TMDL scripts have changes a save writes (`dirty.queries` of the
/// snapshot).
pub(crate) fn unsaved(s: &Session) -> bool {
    View::ALL
        .iter()
        .any(|&v| v.state(s).dirty && saved_in(s, v) == "project")
}

impl Session {
    /// Whether the DAX query or TMDL script tabs hold text the open file does not: the ones changed
    /// since it was opened or saved, and every one of a file that cannot keep them. A server shows
    /// a reader the saved file, so not these (`crates/mcp`, "Read views").
    pub fn unsaved_tabs(&self) -> bool {
        View::ALL.iter().any(|&v| {
            let st = v.state(self);
            st.dirty && (saved_in(self, v) == "project" || !st.queries.tabs.is_empty())
        })
    }

    /// Whether closing the session would lose something: edits of the model or the report, or the text of a tab.
    pub fn holds_unsaved(&self) -> bool {
        self.dirty || self.report_dirty || self.unsaved_tabs()
    }

    /// Takes the unsaved tabs of `old`, a session of the same file before it was replaced.
    pub fn take_tabs(&mut self, old: &Session) {
        for view in View::ALL {
            let theirs = view.state(old);
            if theirs.dirty {
                *view.state_mut(self) = State {
                    generation: next_generation(),
                    ..theirs.clone()
                };
            }
        }
    }
}

fn listing(s: &Session, view: View, p: &Value) -> Result<Value, String> {
    allow(p, &[])?;
    let mut out = snapshot_of(s, view);
    if let Some(o) = out.as_object_mut() {
        o.insert("dirty".into(), json!(view.state(s).dirty));
        o.insert("error".into(), json!(view.state(s).error));
    }
    Ok(out)
}

/// `dax.queries {}`.
pub(crate) fn dax_queries(s: &Session, p: &Value) -> Result<Value, String> {
    listing(s, View::Dax, p)
}

/// `tmdl.scripts {}`.
pub(crate) fn tmdl_scripts(s: &Session, p: &Value) -> Result<Value, String> {
    listing(s, View::Tmdl, p)
}

/// The tabs of `dax.set_queries` and `tmdl.set_scripts`, checked.
fn parse_tabs(p: &Value) -> Result<DaxQueries, String> {
    let Some(list) = p.get("tabs").and_then(Value::as_array) else {
        return Err("`tabs` is required: a list of {name, text}".into());
    };
    if list.len() > bicraft_pbip::MAX_QUERY_TABS {
        return Err(format!("at most {} tabs", bicraft_pbip::MAX_QUERY_TABS));
    }
    let mut tabs: Vec<DaxQuery> = Vec::with_capacity(list.len());
    let mut total = 0usize;
    for t in list {
        allow(t, &["name", "text"]).map_err(|e| format!("a tab: {e}"))?;
        let name = str_param(t, "name").map_err(|e| format!("a tab: {e}"))?;
        let text = match t.get("text") {
            None | Some(Value::Null) => "",
            Some(Value::String(s)) => s.as_str(),
            Some(_) => return Err(format!("tab `{name}`: `text` must be a string")),
        };
        bicraft_pbip::check_query_name(name).map_err(|why| format!("tab `{name}`: {why}"))?;
        if let Some(o) = tabs.iter().find(|o| bicraft_pbip::same_tab(&o.name, name)) {
            return Err(format!(
                "two tabs are named `{name}` (the other is `{}`): they would be one file on Windows or macOS",
                o.name
            ));
        }
        total = total.saturating_add(text.len());
        if u64::try_from(text.len()).unwrap_or(u64::MAX) > bicraft_pbip::MAX_QUERY_BYTES {
            return Err(format!(
                "tab `{name}` is longer than {} bytes",
                bicraft_pbip::MAX_QUERY_BYTES
            ));
        }
        if total > 64 * 1024 * 1024 {
            return Err("the tabs hold more than 64 MiB of text".into());
        }
        tabs.push(DaxQuery {
            name: name.to_string(),
            text: text.to_string(),
        });
    }
    let default_tab = match opt_str(p, "default_tab")? {
        None => None,
        Some(d) => match tabs.iter().find(|t| t.name.same_name(d)) {
            Some(t) => Some(t.name.clone()),
            None => return Err(format!("`default_tab`: no tab is named `{d}`")),
        },
    };
    Ok(DaxQueries { tabs, default_tab })
}

fn set_tabs(s: &mut Session, view: View, p: &Value) -> Result<Value, String> {
    allow(p, &["tabs", "default_tab"])?;
    let queries = parse_tabs(p)?;
    let st = view.state_mut(s);
    let changed = queries != st.queries;
    if changed {
        st.queries = queries;
        st.dirty = true;
        st.error = None;
    }
    let (tabs, dirty) = (st.queries.tabs.len(), st.dirty);
    Ok(json!({
        "tabs": tabs,
        "changed": changed,
        "dirty": dirty,
        "saved_in": saved_in(s, view),
    }))
}

/// `dax.set_queries {tabs: [{name, text}], default_tab?}`.
pub(crate) fn dax_set_queries(s: &mut Session, p: &Value) -> Result<Value, String> {
    set_tabs(s, View::Dax, p)
}

/// `tmdl.set_scripts {tabs: [{name, text}], default_tab?}`.
pub(crate) fn tmdl_set_scripts(s: &mut Session, p: &Value) -> Result<Value, String> {
    set_tabs(s, View::Tmdl, p)
}

/// `file.save`: writes the DAX queries and TMDL scripts that changed and are not written yet. Returns a
/// warning for a file that cannot hold them.
pub(crate) fn save(s: &mut Session) -> Result<Vec<String>, String> {
    let mut warnings = Vec::new();
    for view in View::ALL {
        if !view.state(s).dirty {
            continue;
        }
        match &s.source {
            Some(Source::Project { project, .. }) if saved_in(s, view) == "project" => {
                view.write(project, &view.state(s).queries)
                    .map_err(|e| format!("the {} could not be saved: {e}", view.what()))?;
                view.state_mut(s).dirty = false;
            }
            _ if view.state(s).queries.tabs.is_empty() => {}
            Some(Source::Project { .. }) => warnings.push(format!(
                "the {} tabs are kept for this session only: they are saved in the folder of a semantic \
                 model, and this project has a report alone",
                view.what()
            )),
            _ => warnings.push(format!(
                "the {} tabs are kept for this session only: BIcraft saves them in a PBIP project's {} \
                 folder, not in this kind of file (save as .pbip to keep them)",
                view.what(),
                view.folder()
            )),
        }
    }
    Ok(warnings)
}

/// After `file.save_as` or `project.new` made a new project the open file: its DAX queries and
/// TMDL scripts are written into it. A failure is a warning (the project is saved).
pub(crate) fn into_new_project(s: &mut Session) -> Vec<String> {
    let mut warnings = Vec::new();
    for view in View::ALL {
        let Some(Source::Project { project, .. }) = &s.source else {
            return warnings;
        };
        if view.state(s).queries.tabs.is_empty() {
            view.state_mut(s).dirty = false;
            continue;
        }
        if saved_in(s, view) != "project" {
            view.state_mut(s).dirty = true;
            continue;
        }
        match view.write(project, &view.state(s).queries) {
            Ok(()) => view.state_mut(s).dirty = false,
            Err(e) => warnings.push(format!(
                "the project was saved, but its {} could not be: {e}",
                view.what()
            )),
        }
    }
    warnings
}

/// `dax.format {query, max_width?, indent?}`.
pub(crate) fn dax_format(_s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["query", "max_width", "indent", "style"])?;
    let query = str_param(p, "query")?;
    let style = match p.get("style") {
        None | Some(Value::Null) => bicraft_dax::format::Style::Query,
        Some(Value::String(s)) if s == "query" => bicraft_dax::format::Style::Query,
        Some(Value::String(s)) if s == "formula" => bicraft_dax::format::Style::Formula,
        Some(_) => return Err("`style` must be `query` or `formula`".into()),
    };
    let count = |k: &str, default: usize, min: u64, max: u64| -> Result<usize, String> {
        match p.get(k) {
            None | Some(Value::Null) => Ok(default),
            Some(v) => match v.as_u64() {
                Some(n) if (min..=max).contains(&n) => Ok(usize::try_from(n).unwrap_or(default)),
                _ => Err(format!("`{k}` must be an integer from {min} to {max}")),
            },
        }
    };
    let opts = bicraft_dax::FormatOptions {
        max_width: count("max_width", 100, 20, 1000)?,
        indent: count("indent", 4, 0, 16)?,
        style,
    };
    let out = bicraft_dax::format_dax(query, &opts)?;
    Ok(json!({"changed": out != query, "query": out}))
}

/// A `dax.evaluate` run: counted, and stopped by a `dax.cancel` made after it started.
pub(crate) struct Running<'a> {
    cancel: &'a Cancel,
    _scope: crate::call_scope::Guard,
}

impl<'a> Running<'a> {
    pub(crate) fn start(s: &'a Session) -> Self {
        let cancel = &s.dax_cancel;
        cancel.running.fetch_add(1, Ordering::SeqCst);
        let epoch = cancel.epoch.load(Ordering::SeqCst);
        Running {
            cancel,
            _scope: crate::call_scope::dax_epoch(epoch),
        }
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.cancel.running.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Session {
    /// The run's `dax.evaluate` started before the last `dax.cancel`.
    pub(crate) fn dax_cancelled(&self) -> bool {
        crate::call_scope::dax_epoch_now().is_some_and(|e| e != self.dax_cancel.epoch.load(Ordering::SeqCst))
    }
}

impl Cancel {
    /// Moves with every `dax.cancel` ([`Session::dax_cancelled`]).
    pub(crate) fn epoch(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.epoch)
    }
}

/// `dax.cancel {}`.
pub(crate) fn dax_cancel(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &[])?;
    let running = s.dax_cancel.running.load(Ordering::SeqCst);
    s.dax_cancel.epoch.fetch_add(1, Ordering::SeqCst);
    Ok(json!({"running": running}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_queries_checks_its_tabs() {
        let mut s = Session::new();
        for bad in [
            json!({}),
            json!({"tabs": 1}),
            json!({"tabs": [{"name": "a/b"}]}),
            json!({"tabs": [{"name": "a"}, {"name": "A"}]}),
            json!({"tabs": [{"name": "a", "text": 3}]}),
            json!({"tabs": [{"name": "a", "x": 1}]}),
            json!({"tabs": [{"name": "a"}], "default_tab": "b"}),
        ] {
            assert!(dax_set_queries(&mut s, &bad).is_err(), "{bad}");
        }
        assert!(!s.dax_queries.dirty);
        let ok = json!({"tabs": [{"name": "Query 1", "text": "EVALUATE {1}"}], "default_tab": "query 1"});
        let r = dax_set_queries(&mut s, &ok).unwrap();
        assert_eq!(r["changed"], true);
        assert_eq!(s.dax_queries.queries.default_tab.as_deref(), Some("Query 1"));
        assert!(unsaved(&s));
        let again = dax_set_queries(&mut s, &ok).unwrap();
        assert_eq!(again["changed"], false);
        let q = dax_queries(&s, &json!({})).unwrap();
        assert_eq!(q["tabs"][0]["text"], "EVALUATE {1}");
        assert_eq!(q["saved_in"], "project");
    }

    #[test]
    fn cancel_stops_only_runs_started_before_it() {
        let s = Session::new();
        assert!(!s.dax_cancelled());
        {
            let _run = Running::start(&s);
            assert!(!s.dax_cancelled());
            assert_eq!(dax_cancel(&s, &json!({})).unwrap()["running"], 1);
            assert!(s.dax_cancelled());
            assert!(s.is_cancelled());
        }
        assert!(!s.dax_cancelled());
        let _run = Running::start(&s);
        assert!(!s.dax_cancelled());
        assert!(dax_cancel(&s, &json!({"x": 1})).is_err());
    }

    #[test]
    fn format_takes_its_options() {
        let s = Session::new();
        let r = dax_format(&s, &json!({"query": "evaluate {1,2}"})).unwrap();
        assert_eq!(r["query"], "evaluate\n    {1, 2}");
        assert_eq!(r["changed"], true);
        assert!(dax_format(&s, &json!({"query": "x", "indent": 99})).is_err());
        assert!(dax_format(&s, &json!({"query": "EVALUATE ("})).is_err());
        let r = dax_format(&s, &json!({"query": "evaluate\n  {1, 2}", "indent": 2})).unwrap();
        assert_eq!(r["changed"], false);
    }
}
