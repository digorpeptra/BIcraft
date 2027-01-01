//! A read whose thread does not come back (G879): the time of a call and a caller who left are looked at by the threads
//! that work for it, and one that waits for another looks at neither. Some time after its own is over, the server answers for it, on
//! the thread that watches the connection, and says in its log which command holds a place.
//!
//! Role: cap command (server)
//!
//! Only for what changes nothing: an edit may still be done after the answer, which would then be false. The thread goes on, and
//! keeps the session's place it has, until what it waits for ends.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::reqlog::{LogFormat, LogSink, log_event};
use super::{State, rpc_result};
use crate::tools;

/// How long a call may run past its time: it looks at the clock between two pieces of its work.
const GRACE: Duration = Duration::from_secs(30);
/// The time of a query that says none (`dax.evaluate`).
const QUERY: Duration = Duration::from_secs(30);

pub(super) struct Overdue {
    limit: Duration,
    /// When the work began, or began again elsewhere.
    since: Mutex<Option<Instant>>,
    /// The whole answer, as the connection is to get it.
    answer: Vec<u8>,
    what: String,
    log: (LogFormat, Option<LogSink>),
}

impl Overdue {
    /// For tool call `name` with `args` on workspace `id`, a read, answered as `rid`, over `sse` or in one reply.
    pub(super) fn of(state: &State, id: &str, rid: &Value, name: &str, args: &Value, sse: bool) -> Self {
        let given = state.config.max_command_time;
        let limit = if tools::runs_query(name, args) {
            let asked = tools::single_command(name, args).and_then(|(_, p)| p.get("timeout_ms")?.as_u64());
            asked.map_or(QUERY, Duration::from_millis).min(given)
        } else {
            given
        };
        // (the registry's own text, never the client's)
        let named = tools::single_command(name, args);
        let command = named
            .and_then(|(id, _)| bicraft_engine::COMMANDS.iter().find(|c| c.id == id))
            .map_or("a command", |c| c.id);
        let why = format!(
            "`{command}` was stopped: it did not end within its time, and what it waits for is not known; ask again"
        );
        let text = rpc_result(rid, tools::ToolResult::error(why).into_value()).to_string();
        let mut answer = Vec::new();
        if sse {
            answer = bicraft_http::sse_event(None, &text);
        } else {
            let headers = [("Cache-Control", "no-store")];
            let status = bicraft_http::Status::Ok;
            // (into memory: it cannot fail)
            let _ = bicraft_http::write_response(
                &mut answer,
                status,
                "application/json",
                &headers,
                text.as_bytes(),
            );
        }
        Self {
            limit: limit.saturating_add(GRACE),
            since: Mutex::new(None),
            answer,
            what: format!("workspace {id}: `{command}`"),
            log: (state.config.log_format, state.config.log_sink.clone()),
        }
    }

    /// The work begins, or begins again on another session.
    pub(super) fn begins(&self) {
        *self.since.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
    }

    /// The answer to give in its place, once it is overdue.
    pub(super) fn answer(&self) -> Option<&[u8]> {
        let since = *self.since.lock().unwrap_or_else(PoisonError::into_inner);
        since
            .is_some_and(|t| t.elapsed() >= self.limit)
            .then_some(&self.answer)
    }

    /// Says that it was answered for.
    pub(super) fn tell(&self) {
        let (format, sink) = &self.log;
        let message = format!(
            "{} did not end {} s after it began and was answered for: its thread still holds its place on the session",
            self.what,
            self.limit.as_secs()
        );
        log_event(*format, sink.as_ref(), "warn", "overdue", &message);
    }

    #[cfg(test)]
    pub(super) fn for_tests(limit: Duration, answer: &[u8], log: LogSink) -> Self {
        Self {
            limit,
            since: Mutex::new(None),
            answer: answer.to_vec(),
            what: "a question".into(),
            log: (LogFormat::Text, Some(log)),
        }
    }
}
