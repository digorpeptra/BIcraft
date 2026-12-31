//! What a server gives each call: the time its commands have together and the disk its workspace
//! may take (`docs/server/server-mode.md`, "Caps"). Both are set on the calling thread around a command
//! ([`Session::within_limits`]); the work asks for the time where it already asks whether its
//! caller left ([`Session::is_cancelled`]), and the file writers ask for both before they put
//! anything in place (`bicraft_env::deadline`, `bicraft_env::quota`).
//!
//! Role: cap command (server)

use std::cell::Cell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use bicraft_env::{deadline, quota};
use bicraft_scan::pool::{self, Stop};
use serde_json::{Value, json};

use crate::{Effect, Session, Source};

/// The longest a server lets a call run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TimeLimits {
    pub(crate) command: Duration,
    /// A call that reads the sources: a refresh waits for them.
    pub(crate) refresh: Duration,
}

/// The commands whose time is the refresh's.
const REFRESHES: &[&str] = &["model.refresh", "model.refresh_schema"];

thread_local! {
    /// The limit of the call on this thread, for its message.
    static GIVEN: Cell<Option<(Duration, bool)>> = const { Cell::new(None) };
}

/// The limits of one call, until dropped.
pub(crate) struct Within {
    /// `Some`: this is the outermost command of the call, and what was there before it.
    outer: Option<(deadline::Guard, Option<(Duration, bool)>)>,
    /// What cancels the call stops all its work (dropped after the time, which was set within it).
    _stops: deadline::Guard,
    _room: quota::Guard,
}

impl Drop for Within {
    fn drop(&mut self) {
        if let Some((_, before)) = &self.outer {
            GIVEN.with(|g| g.set(*before));
        }
    }
}

/// What a call stopped by its time, or cancelled, says; `None` while it has some left.
pub(crate) fn out_of_time(id: &str) -> Option<String> {
    if deadline::cancelled() {
        // (the text every front end knows)
        return Some(match REFRESHES.contains(&id) {
            true => format!("nothing was refreshed: {}", crate::CANCELLED),
            false => crate::CANCELLED.into(),
        });
    }
    let (limit, refresh) = GIVEN.with(Cell::get).filter(|_| deadline::passed())?;
    let flag = if refresh {
        "--max-refresh-time"
    } else {
        "--max-command-time"
    };
    let time = match limit.as_secs() {
        0 => format!("{} ms", limit.as_millis()),
        s => format!("{s} s"),
    };
    Some(format!(
        "`{id}` was stopped: the call took longer than the {time} this server gives (bicraft-cli serve \
         {flag}); nothing it was making was kept"
    ))
}

/// Stops a command between two pieces of its work once its time is over.
pub(crate) fn still_time() -> Result<(), String> {
    deadline::check().map_err(|e| e.to_string())
}

/// Before the first of several files is written, each in its place at once: they are all written from here, or
/// none when the command is to stop.
pub(crate) fn all_of_it() -> Result<deadline::Guard, String> {
    still_time()?;
    Ok(deadline::unhurried())
}

/// `make`, whose loops end once the command's time is over or it is cancelled: what it made so far is dropped.
/// It is to change nothing but what it gives.
pub(crate) fn stoppable<T>(make: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let ends = deadline::here();
    pool::stoppable(Stop::when(move || ends.passed()), make)
        .unwrap_or_else(|pool::Stopped| Err(still_time().err().unwrap_or_else(|| crate::CANCELLED.into())))
}

/// Whether `result` stands once the time is over. What a command had finished does; what a reading
/// command answers may lack what there was no time for.
pub(crate) fn in_time(id: &str, params: &Value, result: Result<Value, String>) -> Result<Value, String> {
    let partial = result.is_err()
        || crate::find_command(id).is_some_and(|c| match c.server.effect {
            Effect::ReadOnly { unless } => !unless.iter().any(|p| params.get(p).is_some()),
            _ => false,
        });
    match out_of_time(id).filter(|_| partial) {
        // (what the command says of it, where it does)
        Some(why) => Err(result
            .err()
            .filter(|e| deadline::cancelled() && e.contains(crate::CANCELLED))
            .unwrap_or(why)),
        None => result,
    }
}

/// Says in a command's `warnings` that the workspace it wrote to is nearly full.
pub(crate) fn tell_storage(result: &mut Result<Value, String>) {
    let Some(warning) = quota::take_written().and_then(|u| u.warning()) else {
        return;
    };
    if let Ok(Value::Object(o)) = result {
        match o.entry("warnings").or_insert_with(|| json!([])) {
            Value::Array(list) => list.push(json!(warning)),
            other => *other = json!([warning]),
        }
    }
}

/// The time of the commands on this thread does not count for the guard's lifetime: what follows
/// one that is done.
pub(crate) fn unhurried() -> deadline::Guard {
    deadline::unhurried()
}

impl Session {
    /// The limits of a call that runs `ids`, in force until dropped: the time counts from the
    /// outermost command of the call.
    pub(crate) fn within_limits<'i>(&self, ids: impl IntoIterator<Item = &'i str>) -> Within {
        let config = self.server_config();
        let (mut refresh, mut save) = (false, false);
        for id in ids {
            refresh |= REFRESHES.contains(&id);
            save |= id == "file.save";
        }
        // (what is past being cancelled stays so)
        let stops = match deadline::is_placed() {
            true => deadline::unhurried(),
            false => deadline::stop_with(self.cancel_flags()),
        };
        let limits = config.and_then(crate::ServerConfig::time_limits);
        let outer = limits
            .filter(|_| deadline::until().is_none() && !deadline::is_placed())
            .map(|l| {
                let limit = if refresh { l.refresh } else { l.command };
                let before = GIVEN.with(|g| g.replace(Some((limit, refresh))));
                (deadline::set(Instant::now().checked_add(limit)), before)
            });
        let quota = config.and_then(crate::ServerConfig::quota);
        // only a save: any other command could go on writing beside the open file's own
        let own = if save && quota.is_some() {
            self.own_files()
        } else {
            Vec::new()
        };
        Within {
            outer,
            _stops: stops,
            _room: quota::enter(quota.cloned(), own),
        }
    }

    /// The files a save of the open one writes.
    fn own_files(&self) -> Vec<PathBuf> {
        match &self.source {
            Some(Source::Package { path, .. } | Source::Bim { path }) => std::iter::once(path.clone())
                .chain(crate::save::backup_path(path))
                .collect(),
            Some(Source::Project { path, project }) => std::iter::once(path)
                .chain(&project.semantic_model)
                .chain(&project.report)
                .cloned()
                .collect(),
            None => Vec::new(),
        }
    }
}
