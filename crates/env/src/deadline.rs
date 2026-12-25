//! The time a command has: a server sets it around what it runs for a caller, and the work asks
//! here whether it is over. It belongs to the thread; a worker is handed [`until`]. Nothing is put
//! in the place of a file once it has passed ([`crate::files`], [`crate::changes`]), so what is
//! stopped leaves the files as they were.
//!
//! Role: cap command (server)

use std::cell::Cell;
use std::io;
use std::time::{Duration, Instant};

thread_local! {
    static UNTIL: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Puts back the time it replaced when dropped.
#[derive(Debug)]
pub struct Guard(Option<Instant>);

impl Drop for Guard {
    fn drop(&mut self) {
        UNTIL.with(|u| u.set(self.0));
    }
}

/// The work of this thread ends at `at` for the guard's lifetime (`None`: whenever it is done).
pub fn set(at: Option<Instant>) -> Guard {
    Guard(UNTIL.with(|u| u.replace(at)))
}

/// When the work of this thread is to end.
pub fn until() -> Option<Instant> {
    UNTIL.with(Cell::get)
}

/// Whether that time has come.
pub fn passed() -> bool {
    until().is_some_and(|at| Instant::now() >= at)
}

/// The time left, a moment at least (`None`: as long as it takes).
pub fn left() -> Option<Duration> {
    let left = until()?.saturating_duration_since(Instant::now());
    Some(left.max(Duration::from_millis(1)))
}

/// An error once the time has come, before a file is replaced.
pub fn check() -> io::Result<()> {
    if passed() {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "the time this server gives a command is over",
        ));
    }
    Ok(())
}
