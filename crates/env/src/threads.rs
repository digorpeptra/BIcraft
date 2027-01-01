//! Threads nobody waits for, let go without a race with their end.
//!
//! Role: schedule thread
//!
//! Dropping a [`JoinHandle`] detaches its thread (`pthread_detach`). In the GNU C library before 2.43 that
//! call may read the thread's record after the thread ended and its stack was unmapped, a segmentation
//! fault (<https://sourceware.org/bugzilla/show_bug.cgi?id=19951>, docs/dev/architecture.md).
//! The threads started here end after their handle was dropped, so the two never meet; a handle kept is to
//! be joined, also once its thread is finished ([`join_ended`]).
//!
//! And how many threads work together, for every reader, writer and scan ([`processors`]).

use std::convert::Infallible;
use std::io;
use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::{Builder, JoinHandle, Scope};

use crate::seams::Around;

/// The most threads one piece of work is shared by, whatever is asked for.
const MOST: usize = 256;

/// The processors BIcraft may keep at work: `BICRAFT_SCAN_THREADS`, else those the system gives this process, once for all.
/// Everything that shares its work out asks this, never the system itself (`tests/processors.rs`).
pub fn processors() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| {
        let asked = crate::var("BICRAFT_SCAN_THREADS").ok();
        told(asked.as_deref()).unwrap_or_else(|| {
            let given = std::thread::available_parallelism();
            given.map_or(1, std::num::NonZero::get).min(MOST)
        })
    })
}

/// The number of threads the variable's text asks for; `None` when it is none.
fn told(text: Option<&str>) -> Option<usize> {
    let asked = text?.trim().parse::<usize>().ok()?;
    (asked >= 1).then(|| asked.min(MOST))
}

/// Keeps a thread from ending, by a panic too, until its handle was dropped.
struct LetGo(Receiver<Infallible>);

impl Drop for LetGo {
    fn drop(&mut self) {
        // nothing is ever sent: this ends when the sender is dropped, after the handle
        let _ = self.0.recv();
    }
}

fn gate() -> (Sender<Infallible>, LetGo) {
    let (held, dropped) = channel();
    (held, LetGo(dropped))
}

/// Starts `work` on a thread of its own that nobody waits for; an error when no thread can be started.
pub fn let_go<T>(thread: Builder, work: impl FnOnce() -> T + Send + 'static) -> io::Result<()> {
    let (held, end) = gate();
    let around = Around::here();
    let handle = thread.spawn(move || {
        let _end = end;
        drop(around.run(work));
    })?;
    drop(handle);
    drop(held);
    Ok(())
}

/// [`let_go`] in `scope`, whose end waits for the thread.
pub fn let_go_in<'scope, T>(
    scope: &'scope Scope<'scope, '_>,
    thread: Builder,
    work: impl FnOnce() -> T + Send + 'scope,
) -> io::Result<()> {
    let (held, end) = gate();
    let around = Around::here();
    let handle = thread.spawn_scoped(scope, move || {
        let _end = end;
        drop(around.run(work));
    })?;
    drop(handle);
    drop(held);
    Ok(())
}

/// Joins the threads of `handles` whose work is over and takes them out: a thread that says it is finished
/// may still be ending, so its handle is not to be dropped.
pub fn join_ended<T>(handles: &mut Vec<JoinHandle<T>>) {
    for ended in handles.extract_if(.., |h| h.is_finished()) {
        // (what it panicked with was said when it did)
        let _ = ended.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    /// Waits until `done`; false when it never comes.
    fn comes(done: impl Fn() -> bool) -> bool {
        let begun = Instant::now();
        while !done() {
            if begun.elapsed() > Duration::from_secs(20) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        true
    }

    /// The thread is held at its end, its work over or panicked, as long as its handle lives.
    #[test]
    fn a_thread_ends_after_its_handle_is_dropped() {
        for panics in [false, true] {
            let worked = std::sync::Arc::new(AtomicUsize::new(0));
            let seen = std::sync::Arc::clone(&worked);
            let (held, end) = gate();
            let handle = std::thread::spawn(move || {
                let _end = end;
                seen.fetch_add(1, Ordering::SeqCst);
                assert!(!panics, "a panic of the test's own");
            });
            assert!(comes(|| worked.load(Ordering::SeqCst) == 1));
            std::thread::sleep(Duration::from_millis(50));
            assert!(!handle.is_finished(), "panics: {panics}");
            drop(held);
            assert!(comes(|| handle.is_finished()));
            assert_eq!(handle.join().is_err(), panics);
        }
    }

    #[test]
    fn a_number_of_threads_is_taken_as_asked() {
        assert_eq!(told(Some(" 3 ")), Some(3));
        assert_eq!(told(Some("100000")), Some(MOST));
        for none in [None, Some(""), Some("0"), Some("-1"), Some("two")] {
            assert_eq!(told(none), None, "{none:?}");
        }
        assert!((1..=MOST).contains(&processors()));
    }

    #[test]
    fn threads_let_go_do_their_work() {
        let worked = AtomicUsize::new(0);
        let (tx, rx) = channel();
        std::thread::scope(|scope| {
            for _ in 0..200 {
                let tx = tx.clone();
                let_go(Builder::new(), move || tx.send(())).unwrap();
                let_go_in(scope, Builder::new(), || worked.fetch_add(1, Ordering::SeqCst)).unwrap();
            }
        });
        drop(tx);
        assert_eq!((rx.iter().count(), worked.load(Ordering::SeqCst)), (200, 200));
    }

    #[test]
    fn only_the_ended_are_joined() {
        let (held, wait) = channel::<()>();
        let mut handles = vec![
            std::thread::spawn(|| ()),
            std::thread::spawn(move || {
                let _ = wait.recv();
            }),
            std::thread::spawn(|| ()),
        ];
        assert!(comes(|| handles.iter().filter(|h| h.is_finished()).count() == 2));
        join_ended(&mut handles);
        assert_eq!(handles.len(), 1);
        drop(held);
        assert!(handles.pop().unwrap().join().is_ok());
    }
}
