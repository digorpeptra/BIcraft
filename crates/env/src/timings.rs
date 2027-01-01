//! When each step of the app's start and of a file's opening happened: with
//! `BICRAFT_TIMINGS=FILE`, [`mark`] appends one line per step to FILE (docs/dev/checks.md, "Starting the app, and
//! timing it"). Off by default, and then a step costs one read of a static. A line names steps,
//! counts and visual types only, never a file, a field or a value.
//!
//! Role: log step time

use std::fs::File;
use std::io::Write as _;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// The file the steps are appended to, opened on the first one (`None`: off, or it cannot be
/// opened).
fn out() -> Option<&'static Mutex<File>> {
    static OUT: OnceLock<Option<Mutex<File>>> = OnceLock::new();
    OUT.get_or_init(|| {
        let path = crate::var_os("BICRAFT_TIMINGS").filter(|p| !p.is_empty())?;
        let file = File::options().create(true).append(true).open(path).ok()?;
        Some(Mutex::new(file))
    })
    .as_ref()
}

/// Whether the steps are written (to make a step's text only then).
pub fn on() -> bool {
    out().is_some()
}

/// Step `step` happened now: microseconds since 1970, the thread's name and the step, separated
/// by tabs.
pub fn mark(step: &str) {
    let Some(out) = out() else { return };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_micros());
    let thread = std::thread::current();
    let line = format!("{now}\t{}\t{step}\n", thread.name().unwrap_or("-"));
    let mut file = out.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // a trace that cannot be written never stops the app
    let _ = file.write_all(line.as_bytes());
}
