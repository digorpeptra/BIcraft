//! The Power Query editor's live preview (G120, BIcraft's own): while the step's formula is typed,
//! the rows it gives, before Apply formula. Once the text is unchanged for [`DEBOUNCE_MS`], the
//! query with that formula is made (`query.edit_step`, which changes nothing) and its first rows are
//! read (`query.preview`). The rows shown stay until the new ones arrive; a formula that does not
//! parse or fails says why under the bar, over the rows of the last one that worked.
//!
//! A query that reads a connector is not run as it is typed: each pause would ask a database or a
//! service, some of which bill each question. The line under the bar says so.
//! Role: evaluate step m-expression (live)

use egui::{RichText, Ui};
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::{Then, clip};
use crate::i18n::Lang;
use crate::pq_editor::{self, Editor, Step};
use crate::theme::Tokens;

/// How long the formula stays unchanged before its rows are read.
pub const DEBOUNCE_MS: u64 = 400;

/// The live preview's state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Live {
    /// The formula typed and not applied, with its query and step; `None`: the bar holds the
    /// step's own formula.
    seen: Option<(usize, String, String)>,
    /// When `seen` last changed (UI time, ms); `None`: nothing waits to be read.
    since: Option<u64>,
    /// The number of the last question; an answer to an older one is dropped.
    asked: u64,
    /// The tag of the command being run, stopped when the formula changes.
    call: Option<u64>,
    /// The preview pane shows the rows of the formula typed, not of the step.
    pub shown: bool,
    /// The formula reads a connector: its rows wait for Apply formula.
    pub held: bool,
    /// Why the formula typed has no rows.
    pub problem: Option<String>,
}

/// The formula typed and not applied, when the window can preview it.
fn typed(e: &Editor) -> Option<(usize, String, String)> {
    // the recorded diagnostics are of what the user runs, not of what is being typed
    if e.busy || e.advanced.is_some() || e.recording.running {
        return None;
    }
    let (qi, step) = (e.selected?, e.step.as_ref()?);
    let rows = e.queries.get(qi)?.steps.as_ref()?;
    let row = rows.iter().find(|r| &r.name == step)?;
    (row.expression != e.formula).then(|| (qi, step.clone(), e.formula.clone()))
}

/// The live preview for this frame: a change of the formula stops what is being read and restarts
/// the wait; once it is over, the query with the formula is asked for.
pub fn tick(app: &mut App, ctx: &egui::Context) {
    let now = (ctx.input(|i| i.time).max(0.0) * 1000.0) as u64;
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let at = typed(e);
    if at != e.live.seen {
        e.live.since = at.is_some().then_some(now);
        e.live.asked = e.live.asked.wrapping_add(1);
        let running = e.live.call.take();
        if at.is_none() {
            e.live.problem = None;
            e.live.held = false;
        }
        e.live.seen = at;
        if let Some(tag) = running {
            app.cancel_call(tag);
        }
    }
    let Some(e) = app.cmd.pq.as_mut() else { return };
    // the step's own formula again, typed or put back by Format while the window was busy: its own
    // rows (kept, so nothing is evaluated)
    if e.live.seen.is_none() && !e.busy && e.advanced.is_none() && std::mem::take(&mut e.live.shown) {
        pq_editor::read_preview(app);
    }
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let Some(since) = e.live.since else { return };
    let waited = now.saturating_sub(since);
    if waited < DEBOUNCE_MS {
        ctx.request_repaint_after(std::time::Duration::from_millis(DEBOUNCE_MS - waited));
        return;
    }
    e.live.since = None;
    let Some((qi, step, formula)) = e.live.seen.clone() else {
        return;
    };
    let Some(q) = e.queries.get(qi) else { return };
    let params = json!({"expression": q.draft, "step": step, "formula": formula});
    let n = e.live.asked;
    ask(app, pq_editor::EDIT_STEP, params, Step::LiveText(n));
}

/// Runs a command of the live preview, remembered so that a newer formula stops it.
fn ask(app: &mut App, id: &'static str, params: Value, then: Step) {
    let sent = app.run(Call { id, params }, Then::Pq(then));
    let tag = app.last_tag();
    if let Some(e) = app.cmd.pq.as_mut() {
        e.live.call = sent.then_some(tag);
    }
}

/// The query with the formula typed (question `n`): its rows are read, unless it reads a connector.
pub fn text_answer(app: &mut App, n: u64, r: Result<Value, String>) {
    let l = app.lang;
    let Some(e) = app.cmd.pq.as_mut() else { return };
    if e.live.asked != n {
        return;
    }
    e.live.call = None;
    let v = match r {
        Ok(v) => v,
        Err(err) => {
            e.live.held = false;
            e.live.problem = Some(clip(&crate::engine_words::said(l, &err), 400));
            return;
        }
    };
    let connects = v
        .get("connectors")
        .and_then(Value::as_array)
        .is_some_and(|c| !c.is_empty());
    e.live.held = connects;
    if connects {
        e.live.problem = None;
        return;
    }
    let Some((qi, step, _)) = e.live.seen.clone() else {
        return;
    };
    let Some(params) = pq_editor::live_params(e, qi, &step, &v) else {
        return;
    };
    ask(app, pq_editor::PREVIEW, params, Step::LiveRows(n));
}

/// The rows of the formula typed (question `n`), or why it has none.
pub fn rows_answer(app: &mut App, n: u64, r: Result<Value, String>) {
    let l = app.lang;
    let Some(e) = app.cmd.pq.as_mut() else { return };
    if e.live.asked != n {
        return;
    }
    e.live.call = None;
    let failed = match &r {
        Ok(v) => v
            .pointer("/error/message")
            .and_then(Value::as_str)
            .map(str::to_string),
        Err(err) => Some(err.clone()),
    };
    match failed {
        // the rows shown stay
        Some(why) => e.live.problem = Some(clip(&crate::engine_words::said(l, &why), 400)),
        None => {
            e.live.problem = None;
            e.live.shown = true;
            pq_editor::show_preview(e, r, l);
        }
    }
}

/// Why the commands on the preview's columns are greyed while it shows a formula not applied.
pub fn not_applied(l: Lang) -> &'static str {
    l.t("Apply the formula first.", "Appliquez d'abord la formule.")
}

/// The line under the formula bar: what is wrong with the formula typed, or whose rows are shown.
pub fn line(ui: &mut Ui, e: &Editor, l: Lang, t: &Tokens) {
    let (text, color) = if let Some(p) = &e.live.problem {
        (format!("⚠ {p}"), t.warn)
    } else if e.live.held {
        let text = l.t(
            "This query reads a connector: apply the formula to see its rows.",
            "Cette requête lit un connecteur : appliquez la formule pour voir ses lignes.",
        );
        (text.to_string(), t.text_dim)
    } else if e.live.shown {
        let text = l.t(
            "These rows are those of the formula as typed, not applied yet.",
            "Ces lignes sont celles de la formule en cours de saisie, pas encore appliquée.",
        );
        (text.to_string(), t.text_dim)
    } else {
        return;
    };
    let r = ui.label(RichText::new(&text).color(color));
    crate::keyboard::live_region(ui.ctx(), r.id, &text);
}
