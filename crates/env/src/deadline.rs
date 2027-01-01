//! What ends a command before its work is done: the time a server gives it, and whoever asked for it
//! changing their mind. Both are set around what is run for a caller, and the work asks here whether it is
//! over. They belong to the thread; a worker is handed them ([`here`], [`enter`]). Nothing is put
//! in the place of a file once either has come ([`crate::files`], [`crate::changes`]), so what is
//! stopped leaves the files as they were.
//!
//! Role: cap command (server)

use std::cell::RefCell;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The error text of what stopped because its caller cancelled it.
pub const CANCELLED: &str = "cancelled by the client";

/// How long a wait that nothing wakes lasts at most before the flags are looked at again.
pub const LOOK_EVERY: Duration = Duration::from_millis(100);

/// What ends the work of a thread. A copy ends with it.
#[derive(Debug, Clone, Default)]
pub struct Ends {
    until: Option<Instant>,
    flags: Option<Arc<[Arc<AtomicBool>]>>,
    /// What was made is in its place ([`placed`]).
    placed: bool,
}

impl Ends {
    /// Whether whoever asked for the work cancelled it.
    pub fn cancelled(&self) -> bool {
        self.flags
            .iter()
            .flat_map(|l| l.iter())
            .any(|f| f.load(Ordering::Relaxed))
    }

    /// Whether the time has come, or the work was cancelled.
    pub fn passed(&self) -> bool {
        self.cancelled() || self.until.is_some_and(|at| Instant::now() >= at)
    }
}

impl PartialEq for Ends {
    fn eq(&self, other: &Self) -> bool {
        let flags = |e: &Ends| -> Vec<*const AtomicBool> {
            e.flags.iter().flat_map(|l| l.iter()).map(Arc::as_ptr).collect()
        };
        self.until == other.until && self.placed == other.placed && flags(self) == flags(other)
    }
}

thread_local! {
    static ENDS: RefCell<Ends> = const { RefCell::new(Ends { until: None, flags: None, placed: false }) };
}

/// Puts back what it replaced when dropped.
#[derive(Debug)]
pub struct Guard(Ends);

impl Drop for Guard {
    fn drop(&mut self) {
        ENDS.with(|e| std::mem::swap(&mut *e.borrow_mut(), &mut self.0));
    }
}

/// The work of this thread ends with `ends` for the guard's lifetime.
pub fn enter(ends: Ends) -> Guard {
    Guard(ENDS.with(|e| e.replace(ends)))
}

/// What ends the work of this thread, for a worker to [`enter`].
pub fn here() -> Ends {
    ENDS.with(|e| e.borrow().clone())
}

/// The work of this thread ends at `at` for the guard's lifetime (`None`: whenever it is done), or when it
/// is cancelled, as before.
pub fn set(at: Option<Instant>) -> Guard {
    enter(Ends { until: at, ..here() })
}

/// The work of this thread ends once one of `flags` is raised, for the guard's lifetime, and when it would
/// have.
pub fn stop_with(flags: Vec<Arc<AtomicBool>>) -> Guard {
    let mut ends = here();
    let mut all: Vec<_> = ends.flags.iter().flat_map(|l| l.iter()).cloned().collect();
    for f in flags {
        if !all.iter().any(|a| Arc::ptr_eq(a, &f)) {
            all.push(f);
        }
    }
    ends.flags = (!all.is_empty()).then(|| all.into());
    enter(ends)
}

fn finishing() -> Ends {
    Ends {
        placed: true,
        ..Ends::default()
    }
}

/// Nothing ends the work of this thread for the guard's lifetime: what has to be finished once begun.
pub fn unhurried() -> Guard {
    enter(finishing())
}

/// What the command makes has just been put in its place: nothing ends the rest of it, until the guard
/// around it is dropped. It is done, whatever is cancelled now.
pub fn placed() {
    drop(ENDS.with(|e| e.replace(finishing())));
}

/// How long whoever does work for the command elsewhere is waited for, once told that it ends.
pub const TELL_FOR: Duration = Duration::from_secs(1);

/// `tell`, run now within [`TELL_FOR`], whatever ends the work of this thread: for whoever goes on with it
/// elsewhere (a query on its server).
pub fn tell(tell: impl FnOnce()) {
    let _ends = enter(Ends {
        until: Instant::now().checked_add(TELL_FOR),
        ..finishing()
    });
    tell();
}

/// [`tell`] when the work of this thread is to end.
pub fn tell_stopped(told: impl FnOnce()) {
    if passed() {
        tell(told);
    }
}

/// [`tell_stopped`] once this is dropped.
pub struct TellStopped<F: FnMut()>(F);

impl<F: FnMut()> TellStopped<F> {
    pub fn new(tell: F) -> Self {
        Self(tell)
    }
}

impl<F: FnMut()> Drop for TellStopped<F> {
    fn drop(&mut self) {
        tell_stopped(&mut self.0);
    }
}

/// Whether the work is past what can be cancelled ([`unhurried`], [`placed`]).
pub fn is_placed() -> bool {
    ENDS.with(|e| e.borrow().placed)
}

/// When the work of this thread is to end.
pub fn until() -> Option<Instant> {
    ENDS.with(|e| e.borrow().until)
}

/// Whether anything may end the work of this thread before it is done.
pub fn may_end() -> bool {
    ENDS.with(|e| {
        let e = e.borrow();
        e.until.is_some() || e.flags.is_some()
    })
}

/// Whether that time has come, or the work was cancelled.
pub fn passed() -> bool {
    ENDS.with(|e| e.borrow().passed())
}

/// Whether the work was cancelled.
pub fn cancelled() -> bool {
    ENDS.with(|e| e.borrow().cancelled())
}

/// The time left, a moment at least (`None`: as long as it takes).
pub fn left() -> Option<Duration> {
    let left = until()?.saturating_duration_since(Instant::now());
    Some(left.max(Duration::from_millis(1)))
}

/// The longest that one wait may last ([`left`]): no more than [`LOOK_EVERY`] where the work may be cancelled.
/// Whoever waits asks [`check`], then waits again.
pub fn wait() -> Option<Duration> {
    let may_stop = ENDS.with(|e| e.borrow().flags.is_some());
    match (left(), may_stop) {
        (left, false) => left,
        (left, true) => Some(left.map_or(LOOK_EVERY, |l| l.min(LOOK_EVERY))),
    }
}

/// What `ask` answers, asked by a thread of its own (`thread`, its name) where this one's work may end before the answer
/// comes: nobody waits for it then, `ask` is told so by its argument (`false`), and what it answers still is given to `late`,
/// who undoes what it began elsewhere.
pub fn asked<T: Send + 'static>(
    thread: &str,
    ask: impl FnOnce(&dyn Fn() -> bool) -> T + Send + 'static,
    late: impl FnOnce(T) + Send + 'static,
) -> io::Result<T> {
    use std::sync::mpsc::{RecvTimeoutError, SendError, sync_channel};
    if !may_end() {
        return Ok(ask(&|| true));
    }
    check()?;
    // (given from hand to hand: an answer is either taken here or known not to be)
    let (give, answer) = sync_channel(0);
    let gone = Arc::new(AtomicBool::new(false));
    let left = Arc::clone(&gone);
    crate::threads::let_go(std::thread::Builder::new().name(thread.into()), move || {
        let first = ask(&|| !left.load(Ordering::Relaxed));
        if let Err(SendError(first)) = give.send(first) {
            late(first);
        }
    })?;
    loop {
        match answer.recv_timeout(LOOK_EVERY) {
            Ok(first) => return Ok(first),
            Err(RecvTimeoutError::Timeout) => {
                if let Err(e) = check() {
                    gone.store(true, Ordering::Relaxed);
                    return Err(e);
                }
            }
            Err(RecvTimeoutError::Disconnected) => return Err(io::Error::other("the request ended")),
        }
    }
}

/// Waits for `time`, or less when the work is to end.
pub fn sleep(time: Duration) {
    let begun = Instant::now();
    while let Some(rest) = time.checked_sub(begun.elapsed()).filter(|r| !r.is_zero()) {
        if passed() {
            return;
        }
        std::thread::sleep(wait().map_or(rest, |w| w.min(rest)));
    }
}

/// `work`, which waits for something that nothing interrupts (a connection, the lookup of a name): where the
/// command may be cancelled or has a time, on a thread that is left to its wait once it is over.
pub fn leaving<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> io::Result<T> {
    if ENDS.with(|e| e.borrow().flags.is_none()) && until().is_none() {
        return Ok(work());
    }
    let (tx, made) = std::sync::mpsc::sync_channel(1);
    let ends = here();
    crate::threads::let_go(
        std::thread::Builder::new().name("bicraft-wait".into()),
        move || {
            let _ends = enter(ends);
            // (nobody listens any more once it was cancelled)
            let _ = tx.send(work());
        },
    )?;
    loop {
        check()?;
        match made.recv_timeout(LOOK_EVERY) {
            Ok(made) => return Ok(made),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return Err(io::Error::other("the thread that waited has ended"));
            }
        }
    }
}

/// An error once the time has come or the work was cancelled, before a file is replaced.
pub fn check() -> io::Result<()> {
    // (not `Interrupted`, after which a write is tried again)
    if cancelled() {
        return Err(io::Error::other(CANCELLED));
    }
    if passed() {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "the time this server gives a command is over",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cancellation reaches a worker that was handed what ends the work, not what has to be finished; a
    /// time set inside keeps it, and the thread is as it was after.
    /// A name server that does not answer holds nobody past the time, though nobody can cancel.
    #[test]
    fn a_wait_nothing_interrupts_is_left_at_the_time() {
        let begun = Instant::now();
        let _ends = set(begun.checked_add(Duration::from_millis(50)));
        let waited = leaving(|| std::thread::sleep(Duration::from_secs(20)));
        assert_eq!(waited.unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert!(begun.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_cancellation_follows_the_work() {
        let flag = Arc::new(AtomicBool::new(false));
        {
            let _outer = stop_with(vec![Arc::clone(&flag)]);
            let _time = set(Instant::now().checked_add(Duration::from_secs(600)));
            let ends = here();
            assert!(!passed());
            flag.store(true, Ordering::SeqCst);
            let worker = std::thread::spawn(move || {
                let before = passed();
                let _ends = enter(ends);
                (before, cancelled(), check().map_err(|e| e.to_string()))
            });
            assert_eq!(worker.join().unwrap(), (false, true, Err(CANCELLED.to_string())));
            {
                let _done = unhurried();
                assert!(check().is_ok());
            }
            assert!(passed());
            let begun = Instant::now();
            sleep(Duration::from_secs(30));
            assert!(begun.elapsed() < Duration::from_secs(20));
        }
        assert!(!passed());
    }
}
