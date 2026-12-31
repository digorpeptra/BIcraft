//! Keeps the screen on while the pages of a report turn by themselves
//! ([`bicraft_ui::shell::Shell::keep_awake`]; docs/dev/interface.md, "Pages that turn by themselves"), through what
//! each system offers for it: `SetThreadExecutionState` on Windows, an IOKit power assertion on macOS, the
//! `org.freedesktop.ScreenSaver` inhibition of the session bus on Linux (crate `keepawake`). Asked and given
//! back on a thread of its own: the Linux request waits for the session bus, and the Windows one lasts as long as
//! its thread.
//!
//! Role: run ui (cli)

use std::cell::RefCell;
use std::sync::mpsc::{Sender, channel};

/// What holds the screen on; dropped, the system may turn it off again.
type Held = Box<dyn std::any::Any>;

/// Asks the system; `None` when it has no way or refuses, and the screen then goes off as usual.
fn ask() -> Option<Held> {
    let held = keepawake::Builder::default()
        .display(true)
        .reason("Report pages shown one after the other")
        .app_name("BIcraft")
        .app_reverse_domain(crate::register::DESKTOP_ID)
        .create();
    held.ok().map(|h| Box::new(h) as Held)
}

/// The shell's service.
pub fn keep_awake() -> bicraft_ui::play::KeepAwake {
    keeping(ask)
}

/// [`keep_awake`] asking with `ask`, on the thread that holds what it gives.
fn keeping(ask: fn() -> Option<Held>) -> bicraft_ui::play::KeepAwake {
    let held: RefCell<Option<Sender<()>>> = RefCell::new(None);
    Box::new(move |on| {
        let mut held = held.borrow_mut();
        if !on {
            // the thread waits on the other end: it ends, and gives the screen back
            *held = None;
        } else if held.is_none() {
            let (end, ended) = channel::<()>();
            let thread = std::thread::Builder::new().name("bicraft-awake".into());
            let started = bicraft_env::threads::let_go(thread, move || {
                let asked = ask();
                let _ = ended.recv();
                drop(asked);
            });
            *held = started.is_ok().then_some(end);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    static HELD: AtomicUsize = AtomicUsize::new(0);

    struct Counted;

    impl Drop for Counted {
        fn drop(&mut self) {
            HELD.fetch_sub(1, Ordering::SeqCst);
        }
    }

    fn becomes(n: usize) {
        let start = Instant::now();
        while HELD.load(Ordering::SeqCst) != n {
            assert!(start.elapsed() < Duration::from_secs(20), "never {n}");
            std::thread::yield_now();
        }
    }

    #[test]
    fn the_screen_is_held_once_and_given_back() {
        let keep = keeping(|| {
            HELD.fetch_add(1, Ordering::SeqCst);
            Some(Box::new(Counted))
        });
        keep(true);
        keep(true);
        becomes(1);
        keep(false);
        becomes(0);
        keep(true);
        becomes(1);
        // the window closes while the pages turn
        drop(keep);
        becomes(0);
    }
}
