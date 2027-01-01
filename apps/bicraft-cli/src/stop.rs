//! What Ctrl+C, or what else asks the program to stop, does to a command: the first one ends its work as a
//! cancellation does, which leaves no temporary file and no half of a file; a second one, or a command that does not
//! end, ends the program.
//!
//! Role: cap command (cli)

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The exit code of a program Ctrl+C stopped.
pub(crate) const STOPPED: u8 = 130;

/// The most a command that reads or writes files is waited for: one stops within half a second of millions of rows.
const LEAVING: Duration = Duration::from_secs(3);

/// The commands that may take long over files, which `dispatch` runs under [`run`]. Those that serve have handlers of their own.
const STOPPABLE: &[&str] = &[
    "convert",
    "export-pdf",
    "import",
    "merge",
    "new-project",
    "redact",
    "refresh",
    "render",
    "run",
    "test",
    "vpax",
];

/// The command `name` run by `command`, which ends early once the program is asked to stop.
pub(crate) fn run<E>(name: &str, command: impl FnOnce() -> Result<u8, E>) -> Result<u8, E> {
    if !STOPPABLE.contains(&name) {
        return command();
    }
    let stop = asked_to_stop(LEAVING);
    let _stops = bicraft_engine::cancel_with(Arc::clone(&stop));
    let done = command();
    if done.is_err() && stop.load(Ordering::SeqCst) {
        errln!("bicraft: stopped before its end: no file was left half written");
        return Ok(STOPPED);
    }
    done
}

/// Raised once the program is asked to stop: it then ends by itself. A second request ends it at once, as does `leaving`
/// when it does not.
pub(crate) fn asked_to_stop(leaving: Duration) -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let raised = Arc::clone(&stop);
    let handler = move || {
        if raised.swap(true, Ordering::SeqCst) {
            std::process::exit(STOPPED.into());
        }
        let end = move || {
            std::thread::sleep(leaving);
            std::process::exit(STOPPED.into());
        };
        if std::thread::Builder::new().spawn(end).is_err() {
            std::process::exit(STOPPED.into());
        }
    };
    if let Err(e) = ctrlc::set_handler(handler) {
        errln!("bicraft: warning: no signal handler ({e}): stopped, it ends at once and keeps nothing");
    }
    stop
}
