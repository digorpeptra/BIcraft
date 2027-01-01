//! Query diagnostics over a session (the Power Query editor's Tools › Start diagnostics and Stop
//! diagnostics, docs/dev/mcp.md "Power Query editor"): between the two, every evaluation of a query
//! the editor or an agent asks for (`query.preview`, `query.profile`, `query.step_diff`,
//! `query.expand_columns`, `query.export`, `query.column_from_examples`…) is recorded with
//! BIcraft's own time, its rows or its error, the steps read from kept tables and the requests
//! sent to its sources. So is every query a refresh of the model runs, one record for each partition
//! read, and every table read when a page asks for its rows.
//!
//! - `query.start_diagnostics` starts a recording (an earlier one is dropped);
//! - `query.stop_diagnostics` stops it and returns it;
//! - `query.diagnostics` returns it, running or stopped.
//!
//! Recording changes no evaluation: the same steps are read from kept tables, the same rows from
//! the sources. `query.diagnose` evaluates one step afresh and answers by itself: it is not
//! recorded, nor are the tables a refresh keeps as they are. The recording belongs to the session, like the Performance
//! analyzer's (`perf.rs`): no revision, no undo step, and on a server for editors only.
//!
//! Role: log m-expression session

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use bicraft_data::SourceOptions;
use bicraft_data::m::StepReport;
use bicraft_data::m::folding::RequestLog;
use serde_json::{Value, json};

use crate::Session;
use crate::params::allow;

/// Evaluations kept; older ones are dropped (and counted) beyond it.
const MAX_EVENTS: usize = 2_000;
/// Requests kept over the whole recording; those past it are only counted.
const MAX_REQUESTS: usize = 20_000;

#[derive(Debug, Default)]
struct Inner {
    recording: bool,
    started: Option<Instant>,
    /// How long the recording ran, once stopped, in milliseconds.
    ran_ms: Option<u64>,
    events: Vec<Value>,
    seq: u64,
    dropped: u64,
    requests: usize,
}

/// The session's recording (interior mutability: queries are evaluated from `&Session`, and by the
/// threads of a refresh). Clones share it.
#[derive(Debug, Default, Clone)]
pub(crate) struct Diagnostics(Arc<Mutex<Inner>>);

/// Why a query is evaluated, as a record says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum For {
    /// The editor, or an agent, asked for its rows.
    Preview,
    /// A refresh of the model.
    Refresh,
    /// A page asked for the rows of a table not read yet.
    Page,
}

impl For {
    fn word(self) -> &'static str {
        match self {
            For::Preview => "preview",
            For::Refresh => "refresh",
            For::Page => "page",
        }
    }
}

/// An evaluation being recorded.
pub(crate) struct Running {
    /// Where its requests are written (`SourceOptions::requests`).
    pub(crate) log: RequestLog,
    at_ms: u64,
    started: Instant,
}

fn ms(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

impl Diagnostics {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// An evaluation starts: what records it, when a recording runs.
    pub(crate) fn begin(&self) -> Option<Running> {
        let g = self.lock();
        let since = g.started.filter(|_| g.recording)?;
        Some(Running {
            log: RequestLog::default(),
            at_ms: ms(since),
            started: Instant::now(),
        })
    }

    /// Runs `load`, the query of `partition` of `table`, recorded when a recording runs: its requests are
    /// written in the options it is given.
    pub(crate) fn load<T, E: std::fmt::Display>(
        &self,
        why: For,
        (table, partition): (&str, Option<&str>),
        opts: &SourceOptions,
        rows: impl FnOnce(&T) -> usize,
        load: impl FnOnce(&SourceOptions) -> Result<T, E>,
    ) -> Result<T, E> {
        let Some(run) = self.begin() else {
            return load(opts);
        };
        let recorded = SourceOptions {
            requests: Some(run.log.clone()),
            ..opts.clone()
        };
        let out = load(&recorded);
        let result = out.as_ref().map(rows).map_err(ToString::to_string);
        self.end(
            &run,
            why,
            (table, partition),
            None,
            result,
            &StepReport::default(),
        );
        out
    }

    /// The evaluation `run` of query `name` (a table's `partition`, when it has several) at `step` ended with this
    /// many rows, or an error.
    pub(crate) fn end(
        &self,
        run: &Running,
        why: For,
        (name, partition): (&str, Option<&str>),
        step: Option<&str>,
        result: Result<usize, String>,
        report: &StepReport,
    ) {
        let elapsed = ms(run.started);
        let (requests, total) = run.log.take();
        let mut g = self.lock();
        // stopped, or started anew, meanwhile: not of this recording
        if !g.recording || g.started.is_none_or(|s| s > run.started) {
            return;
        }
        let room = MAX_REQUESTS.saturating_sub(g.requests);
        let requests: Vec<Value> = requests
            .iter()
            .take(room)
            .map(crate::query_diagnose::request_json)
            .collect();
        g.requests = g.requests.saturating_add(requests.len());
        let seq = g.seq;
        g.seq = g.seq.saturating_add(1);
        let (rows, error) = match result {
            Ok(n) => (json!(n), Value::Null),
            Err(e) => (Value::Null, json!(e)),
        };
        g.events.push(json!({
            "seq": seq,
            "at_ms": run.at_ms,
            "for": why.word(),
            "query": name,
            "partition": partition,
            "step": step,
            "elapsed_ms": elapsed,
            "rows": rows,
            "error": error,
            "kept_steps": report.kept,
            "evaluated_steps": report.evaluated,
            "requests": requests,
            "requests_total": total,
        }));
        if g.events.len() > MAX_EVENTS {
            let extra = g.events.len() - MAX_EVENTS;
            g.events.drain(..extra);
            g.dropped = g.dropped.saturating_add(extra as u64);
        }
    }
}

fn recording_json(g: &Inner) -> Value {
    json!({
        "recording": g.recording,
        "elapsed_ms": g.ran_ms.or_else(|| g.started.map(ms)),
        "evaluations": g.events,
        "dropped": g.dropped,
        "measured_by": "BIcraft",
    })
}

/// `query.start_diagnostics {}`.
pub(crate) fn start(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &[])?;
    let mut g = s.query_diagnostics.lock();
    *g = Inner {
        recording: true,
        started: Some(Instant::now()),
        ..Inner::default()
    };
    Ok(recording_json(&g))
}

/// `query.stop_diagnostics {}`.
pub(crate) fn stop(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &[])?;
    let mut g = s.query_diagnostics.lock();
    if !g.recording {
        return Err("no query diagnostics are recorded: start them first (query.start_diagnostics)".into());
    }
    g.recording = false;
    g.ran_ms = g.started.map(ms);
    Ok(recording_json(&g))
}

/// `query.diagnostics {}`.
pub(crate) fn results(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &[])?;
    Ok(recording_json(&s.query_diagnostics.lock()))
}

#[cfg(test)]
#[path = "query_diagnostics_tests.rs"]
mod tests;
