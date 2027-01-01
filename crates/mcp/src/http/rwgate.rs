//! The lock of a workspace's session (`docs/dev/web-deployment.md`, "Concurrency"): read-only tool
//! calls run side by side under its read side (at most `--max-concurrent-reads` at once), every
//! other call runs alone under its write side.
//!
//! The policy lives in a small gate (a mutex and a condition variable), not in the platform's
//! read-write lock, whose fairness is unspecified: it **prefers writers**. A writer that waits
//! stops new readers from entering, so the running reads drain and the writer goes next; a
//! stream of reads can never starve an edit. The data itself sits in a `std::sync::RwLock` that
//! the gate only ever lets in compatibly (readers together, or one writer), so it never blocks
//! for long.
//!
//! Reads wait **in line**, in the order they came, those of a caller who has fewer reads running
//! first: whoever sends many requests waits behind the others, not before them, and one caller's slow
//! reads never take every place (one is left to the others). A read is refused
//! at once when the line is full ([`Refused::Full`]), and leaves it when its caller is gone
//! ([`Caller`]).
//!
//! A command that waits behind long reads would hold everybody up: the reads that came before it run
//! on, those that come after wait for it. Once it has waited for [`PATIENCE`], the reads that may
//! run elsewhere are told so ([`SessionLock::held_back`]), and those running that said they would give
//! way ([`SessionLock::read_unless`]) are asked to.
//!
//! A blocking [`SessionLock::read`] or [`SessionLock::write`] counts itself in a caller's gauge
//! while it waits at the gate (`bicraft_tool_calls_queued`): under the gate's mutex, after a writer
//! has announced itself, so a count seen means the call is in the queue the policy orders.

use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant};

/// Who asks for a read.
#[derive(Clone, Default)]
pub(super) struct Caller {
    /// The caller among the others (a hash of its identity's key); 0: not known, whoever asks.
    pub(super) who: u64,
    /// Raised when the caller closed its connection.
    pub(super) gone: Option<Arc<AtomicBool>>,
}

impl Caller {
    /// The caller with identity key `key`; `gone` is raised when it closes its connection.
    /// Without authentication the key names nobody (empty, or `local`).
    pub(super) fn named(key: &str, gone: Option<Arc<AtomicBool>>) -> Self {
        let mut h = std::hash::DefaultHasher::new();
        key.hash(&mut h);
        let known = !matches!(key, "" | "local");
        Caller {
            who: if known { h.finish().max(1) } else { 0 },
            gone,
        }
    }

    pub(super) fn is_gone(&self) -> bool {
        self.gone.as_ref().is_some_and(|g| g.load(Ordering::SeqCst))
    }
}

thread_local! {
    /// The caller of the request this thread serves.
    static CALLER: RefCell<Caller> = RefCell::new(Caller::default());
}

/// Names the caller of the reads this thread asks for from now on (one request a thread).
pub(super) fn set_caller(c: Caller) {
    CALLER.with(|x| *x.borrow_mut() = c);
}

/// The caller of the request this thread serves.
pub(super) fn caller() -> Caller {
    CALLER.with(|x| x.borrow().clone())
}

/// Why a wait at the gate ended without access.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refused {
    /// As many reads wait as may.
    Full,
    /// The wait was over.
    Late,
    /// The caller is gone.
    Gone,
    /// What the read was told to look at ended its wait ([`SessionLock::read_unless`]).
    Stopped,
}

/// Longest wait between two looks at whether the caller is gone, or its wait is to stop.
const LOOK: Duration = Duration::from_millis(100);

/// How long a command waits for the reads running before those that can are asked to give way.
pub(super) const PATIENCE: Duration = Duration::from_millis(250);

/// Raised when a command waits for the read that carries it.
pub(super) type GiveWay = Arc<AtomicBool>;

/// A read running.
struct Reading {
    ticket: u64,
    who: u64,
    gives_way: Option<GiveWay>,
}

#[derive(Default)]
struct Gate {
    reading: Vec<Reading>,
    writer: bool,
    writers_waiting: usize,
    /// When each command that waits came ([`SessionLock::write_until`]).
    commands: Vec<Instant>,
    /// The reads waiting, as they came: (ticket, caller).
    line: Vec<(u64, u64)>,
    ticket: u64,
}

impl Gate {
    fn idle(&self) -> bool {
        !self.writer && self.reading.is_empty()
    }

    /// Whether a command has waited for the reads running longer than [`PATIENCE`].
    fn held_back(&self) -> bool {
        !self.writer && self.commands.iter().any(|since| since.elapsed() >= PATIENCE)
    }

    /// Asks the reads that said they would to give way to the command that waits.
    fn ask_to_give_way(&self) {
        if self.held_back() {
            for flag in self.reading.iter().filter_map(|r| r.gives_way.as_ref()) {
                flag.store(true, Ordering::SeqCst);
            }
        }
    }

    /// Whether a read may enter now, and the one of `ticket` is the next.
    fn next_is(&self, ticket: u64, max: usize) -> bool {
        let running = |who: u64| self.reading.iter().filter(|r| r.who == who).count();
        // one place is left to the others
        let share = max.saturating_sub(1).max(1);
        !self.writer
            && self.writers_waiting == 0
            && self.reading.len() < max
            && self
                .line
                .iter()
                .filter(|(_, who)| *who == 0 || running(*who) < share)
                .min_by_key(|(t, who)| (running(*who), *t))
                .is_some_and(|(t, _)| *t == ticket)
    }

    fn leave_line(&mut self, ticket: u64) {
        self.line.retain(|(t, _)| *t != ticket);
    }
}

pub(super) struct SessionLock<T> {
    gate: Mutex<Gate>,
    changed: Condvar,
    /// [`Gate::held_back`] as last seen by whoever waits, at most [`LOOK`] ago.
    held_back: AtomicBool,
    data: RwLock<T>,
    max_readers: usize,
    max_waiting: usize,
}

/// Shared access; the read slot is released when dropped (fields drop in order: the data
/// guard, then the slot).
pub(super) struct ReadGuard<'a, T> {
    guard: RwLockReadGuard<'a, T>,
    _slot: Slot<'a, T>,
}

/// Exclusive access; released when dropped.
pub(super) struct WriteGuard<'a, T> {
    guard: RwLockWriteGuard<'a, T>,
    _slot: Slot<'a, T>,
}

/// A place taken in the gate: a read's, by its ticket, or the writer's (`None`).
struct Slot<'a, T> {
    lock: &'a SessionLock<T>,
    read: Option<u64>,
}

impl<T> SessionLock<T> {
    /// A lock letting at most `max_readers` (at least one) readers in at once, `max_waiting` more
    /// waiting in line.
    pub(super) fn new(value: T, max_readers: usize, max_waiting: usize) -> Self {
        Self {
            gate: Mutex::new(Gate::default()),
            changed: Condvar::new(),
            held_back: AtomicBool::new(false),
            data: RwLock::new(value),
            max_readers: max_readers.max(1),
            max_waiting,
        }
    }

    fn gate(&self) -> std::sync::MutexGuard<'_, Gate> {
        self.gate.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits on the gate until `ready`, at most `wait` (`None`: no limit), or until `caller` is gone or
    /// `stop` says so.
    /// While it waits it counts itself in `queued` (raised and lowered under the gate's mutex).
    #[allow(clippy::too_many_arguments)]
    fn wait_for(
        &self,
        mut g: std::sync::MutexGuard<'_, Gate>,
        wait: Option<Duration>,
        queued: Option<&AtomicUsize>,
        caller: Option<&Caller>,
        stop: Option<&dyn Fn() -> bool>,
        ready: impl Fn(&Gate) -> bool,
        enter: impl FnOnce(&mut Gate),
        give_up: impl FnOnce(&mut Gate),
    ) -> Result<(), Refused> {
        let watched = caller.filter(|c| c.gone.is_some());
        let deadline = wait.and_then(|w| Instant::now().checked_add(w));
        let queued = queued.filter(|_| !ready(&g));
        if let Some(q) = queued {
            q.fetch_add(1, Ordering::SeqCst);
        }
        while !ready(&g) {
            self.held_back.store(g.held_back(), Ordering::SeqCst);
            g.ask_to_give_way();
            let left = deadline.map(|d| d.saturating_duration_since(Instant::now()));
            let refused = if watched.is_some_and(Caller::is_gone) {
                Some(Refused::Gone)
            } else if stop.is_some_and(|stop| stop()) {
                Some(Refused::Stopped)
            } else if left.is_some_and(|l| l.is_zero()) {
                Some(Refused::Late)
            } else {
                None
            };
            if let Some(why) = refused {
                give_up(&mut g);
                self.held_back.store(g.held_back(), Ordering::SeqCst);
                if let Some(q) = queued {
                    q.fetch_sub(1, Ordering::SeqCst);
                }
                drop(g);
                self.changed.notify_all();
                return Err(why);
            }
            let look = (watched.is_some() || stop.is_some()).then_some(LOOK);
            g = match left.into_iter().chain(look).min() {
                None => self.changed.wait(g).unwrap_or_else(PoisonError::into_inner),
                Some(l) => {
                    self.changed
                        .wait_timeout(g, l)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
            };
        }
        enter(&mut g);
        self.held_back.store(g.held_back(), Ordering::SeqCst);
        if let Some(q) = queued {
            q.fetch_sub(1, Ordering::SeqCst);
        }
        drop(g);
        // the next in line may enter too
        self.changed.notify_all();
        Ok(())
    }

    /// Shared access, waiting as long as it takes; counted in `queued` while it waits.
    pub(super) fn read(&self, queued: Option<&AtomicUsize>) -> ReadGuard<'_, T> {
        // neither a time limit nor a caller to watch: never refused
        let who = caller().who;
        let ticket = self.line_up(who, None, queued, None, None, None);
        self.reading(ticket.unwrap_or_default())
    }

    /// [`SessionLock::read`], given up (`None`) once `stop` says so; `gives_way` is raised while it runs when a command
    /// waits for it.
    pub(super) fn read_until(
        &self,
        queued: Option<&AtomicUsize>,
        stop: &dyn Fn() -> bool,
        gives_way: Option<GiveWay>,
    ) -> Option<ReadGuard<'_, T>> {
        let who = caller().who;
        let ticket = self
            .line_up(who, None, queued, None, Some(stop), gives_way)
            .ok()?;
        Some(self.reading(ticket))
    }

    /// Whether a command waits for the reads running, and has for long: a read that can do without
    /// this session had better not wait behind it. (Takes no lock: a read in line asks.)
    pub(super) fn held_back(&self) -> bool {
        self.held_back.load(Ordering::SeqCst)
    }

    /// Waits in line until the read of `who` may run, and counts it as running, under the ticket given
    /// back.
    fn line_up(
        &self,
        who: u64,
        wait: Option<Duration>,
        queued: Option<&AtomicUsize>,
        caller: Option<&Caller>,
        stop: Option<&dyn Fn() -> bool>,
        gives_way: Option<GiveWay>,
    ) -> Result<u64, Refused> {
        let max = self.max_readers;
        let mut g = self.gate();
        let ticket = g.ticket;
        g.ticket = ticket.wrapping_add(1);
        g.line.push((ticket, who));
        self.wait_for(
            g,
            wait,
            queued,
            caller,
            stop,
            |g| g.next_is(ticket, max),
            |g| {
                g.leave_line(ticket);
                g.reading.push(Reading {
                    ticket,
                    who,
                    gives_way,
                });
            },
            |g| g.leave_line(ticket),
        )
        .map(|()| ticket)
    }

    /// The access of the read counted as running under `ticket`.
    fn reading(&self, ticket: u64) -> ReadGuard<'_, T> {
        ReadGuard {
            guard: self.data.read().unwrap_or_else(PoisonError::into_inner),
            _slot: Slot {
                lock: self,
                read: Some(ticket),
            },
        }
    }

    /// Exclusive access for a command, waiting as long as it takes, given up (`None`) once `stop` says
    /// so; counted in `queued` while it waits. It does not wait long for the reads that can give way.
    pub(super) fn write_until(
        &self,
        queued: Option<&AtomicUsize>,
        stop: &dyn Fn() -> bool,
    ) -> Option<WriteGuard<'_, T>> {
        self.write_command(None, queued, stop)
    }

    /// [`SessionLock::write_until`], waiting at most `wait`.
    pub(super) fn write_command(
        &self,
        wait: Option<Duration>,
        queued: Option<&AtomicUsize>,
        stop: &dyn Fn() -> bool,
    ) -> Option<WriteGuard<'_, T>> {
        let since = Instant::now();
        let mut g = self.gate();
        g.writers_waiting = g.writers_waiting.saturating_add(1);
        g.commands.push(since);
        let leaves = |g: &mut Gate| {
            g.writers_waiting = g.writers_waiting.saturating_sub(1);
            if let Some(i) = g.commands.iter().position(|c| *c == since) {
                g.commands.swap_remove(i);
            }
        };
        let entered = self.wait_for(
            g,
            wait,
            queued,
            None,
            Some(stop),
            Gate::idle,
            |g| {
                leaves(g);
                g.writer = true;
            },
            leaves,
        );
        entered.ok().map(|()| WriteGuard {
            guard: self.data.write().unwrap_or_else(PoisonError::into_inner),
            _slot: Slot {
                lock: self,
                read: None,
            },
        })
    }

    /// Exclusive access, waiting as long as it takes; counted in `queued` while it waits.
    #[cfg(test)]
    pub(super) fn write(&self, queued: Option<&AtomicUsize>) -> WriteGuard<'_, T> {
        let mut g = self.gate();
        g.writers_waiting = g.writers_waiting.saturating_add(1);
        let _ = self.wait_for(
            g,
            None,
            queued,
            None,
            None,
            Gate::idle,
            |g| {
                g.writers_waiting = g.writers_waiting.saturating_sub(1);
                g.writer = true;
            },
            |g| g.writers_waiting = g.writers_waiting.saturating_sub(1),
        );
        WriteGuard {
            guard: self.data.write().unwrap_or_else(PoisonError::into_inner),
            _slot: Slot {
                lock: self,
                read: None,
            },
        }
    }

    /// Shared access for the request's caller ([`set_caller`]): waits in line while a writer runs or
    /// waits, or the reads are at their cap; refused at once when it would wait and the line is full.
    /// Counted in `queued` while it waits.
    pub(super) fn read_within(
        &self,
        wait: Option<Duration>,
        queued: Option<&AtomicUsize>,
    ) -> Result<ReadGuard<'_, T>, Refused> {
        self.read_while(wait, queued, None, None)
    }

    /// [`SessionLock::read_within`], leaving the line ([`Refused::Stopped`]) once `stop` says so,
    /// looked at while the read waits. `gives_way` is raised while it runs when a command waits for it.
    pub(super) fn read_unless(
        &self,
        wait: Option<Duration>,
        queued: Option<&AtomicUsize>,
        stop: &dyn Fn() -> bool,
        gives_way: Option<GiveWay>,
    ) -> Result<ReadGuard<'_, T>, Refused> {
        self.read_while(wait, queued, Some(stop), gives_way)
    }

    fn read_while(
        &self,
        wait: Option<Duration>,
        queued: Option<&AtomicUsize>,
        stop: Option<&dyn Fn() -> bool>,
        gives_way: Option<GiveWay>,
    ) -> Result<ReadGuard<'_, T>, Refused> {
        let c = caller();
        let full = {
            let g = self.gate();
            let free = !g.writer
                && g.writers_waiting == 0
                && g.line.is_empty()
                && g.reading.len() < self.max_readers;
            !free && g.line.len() >= self.max_waiting
        };
        if full {
            return Err(Refused::Full);
        }
        let ticket = self.line_up(c.who, wait, queued, Some(&c), stop, gives_way)?;
        Ok(self.reading(ticket))
    }

    /// Exclusive access: announces itself (new readers wait), then waits for the running ones.
    pub(super) fn write_within(&self, wait: Option<Duration>) -> Option<WriteGuard<'_, T>> {
        let mut g = self.gate();
        g.writers_waiting = g.writers_waiting.saturating_add(1);
        let entered = self.wait_for(
            g,
            wait,
            None,
            None,
            None,
            Gate::idle,
            |g| {
                g.writers_waiting = g.writers_waiting.saturating_sub(1);
                g.writer = true;
            },
            |g| g.writers_waiting = g.writers_waiting.saturating_sub(1),
        );
        entered.ok().map(|()| WriteGuard {
            guard: self.data.write().unwrap_or_else(PoisonError::into_inner),
            _slot: Slot {
                lock: self,
                read: None,
            },
        })
    }

    /// Exclusive access only if nobody holds or waits for the lock now.
    pub(super) fn try_write(&self) -> Option<WriteGuard<'_, T>> {
        let mut g = self.gate();
        if !g.idle() || g.writers_waiting > 0 || !g.line.is_empty() {
            return None;
        }
        g.writer = true;
        drop(g);
        Some(WriteGuard {
            guard: self.data.write().unwrap_or_else(PoisonError::into_inner),
            _slot: Slot {
                lock: self,
                read: None,
            },
        })
    }

    /// Nobody holds or waits for the lock.
    pub(super) fn is_free(&self) -> bool {
        let g = self.gate();
        g.idle() && g.writers_waiting == 0 && g.line.is_empty()
    }

    /// Readers in now.
    #[cfg(test)]
    pub(super) fn readers(&self) -> usize {
        self.gate().reading.len()
    }
}

impl<T> Drop for Slot<'_, T> {
    fn drop(&mut self) {
        let mut g = self.lock.gate();
        match self.read {
            None => g.writer = false,
            Some(ticket) => {
                if let Some(i) = g.reading.iter().position(|r| r.ticket == ticket) {
                    g.reading.swap_remove(i);
                }
            }
        }
        drop(g);
        self.lock.changed.notify_all();
    }
}

impl<T> Deref for ReadGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.guard
    }
}

impl<T> Deref for WriteGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.guard
    }
}

impl<T> DerefMut for WriteGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.guard
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readers_share_up_to_the_cap_and_a_writer_waits_for_them() {
        let l = SessionLock::new(0u32, 2, 64);
        let a = l.read_within(None, None).unwrap();
        let b = l.read_within(None, None).unwrap();
        assert_eq!(l.readers(), 2);
        assert!(
            l.read_within(Some(Duration::from_millis(20)), None).is_err(),
            "at the cap"
        );
        assert!(
            l.write_within(Some(Duration::from_millis(20))).is_none(),
            "readers hold it"
        );
        drop((a, b));
        let mut w = l.write_within(Some(Duration::from_millis(20))).unwrap();
        *w = 7;
        assert!(
            l.read_within(Some(Duration::from_millis(20)), None).is_err(),
            "the writer holds it"
        );
        drop(w);
        assert_eq!(*l.read_within(None, None).unwrap(), 7);
        assert!(l.is_free());
    }

    /// A waiting writer stops new readers: under a stream of reads it still gets in.
    #[test]
    fn a_waiting_writer_is_not_starved() {
        let l = Arc::new(SessionLock::new(0u64, 4, 64));
        let first = l.read_within(None, None).unwrap();
        let done = Arc::new(AtomicUsize::new(0));
        std::thread::scope(|sc| {
            let (l2, d2) = (Arc::clone(&l), Arc::clone(&done));
            sc.spawn(move || {
                let mut w = l2.write_within(None).unwrap();
                *w += 1;
                d2.store(1, Ordering::SeqCst);
            });
            // the writer announces itself, then no new reader gets in
            while l.gate().writers_waiting == 0 {
                std::thread::yield_now();
            }
            assert!(l.read_within(Some(Duration::from_millis(30)), None).is_err());
            drop(first);
        });
        assert_eq!(done.load(Ordering::SeqCst), 1);
        assert_eq!(*l.read_within(None, None).unwrap(), 1);
    }

    /// The queued gauge counts a call only while it waits at the gate, and a writer it counts has
    /// announced itself (a read that comes after waits behind it).
    #[test]
    fn the_queued_gauge_counts_calls_waiting_at_the_gate() {
        let l = SessionLock::new((), 4, 64);
        let queued = AtomicUsize::new(0);
        let first = l.read(Some(&queued));
        assert_eq!(queued.load(Ordering::SeqCst), 0, "a read that got in at once");
        std::thread::scope(|sc| {
            let writer = sc.spawn(|| drop(l.write(Some(&queued))));
            while queued.load(Ordering::SeqCst) == 0 {
                std::thread::yield_now();
            }
            assert!(
                l.gate().writers_waiting > 0,
                "a counted writer has announced itself"
            );
            let reader = sc.spawn(|| drop(l.read(Some(&queued))));
            while queued.load(Ordering::SeqCst) < 2 {
                std::thread::yield_now();
            }
            assert!(!writer.is_finished() && !reader.is_finished());
            drop(first);
        });
        assert_eq!(queued.load(Ordering::SeqCst), 0, "nobody waits any more");
    }

    /// A command that waits asks the reads that can to give way, and them alone; whoever comes is told
    /// not to wait behind it, until it has run or its caller has left.
    #[test]
    fn a_command_does_not_wait_for_the_reads_that_can_give_way() {
        let l = SessionLock::new((), 4, 64);
        let flag = GiveWay::default();
        let left = AtomicBool::new(false);
        let gives = l.read_unless(None, None, &|| false, Some(Arc::clone(&flag)));
        std::thread::scope(|sc| {
            let command = sc.spawn(|| l.write_until(None, &|| false).is_some());
            while !flag.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
            assert!(l.held_back() && !command.is_finished());
            // one in line leaves it as soon as it is told
            assert_eq!(
                l.read_unless(None, None, &|| l.held_back(), None).err(),
                Some(Refused::Stopped)
            );
            drop(gives);
            assert!(command.join().unwrap());
        });
        assert!(!l.held_back() && l.is_free());
        // behind a read that cannot, a command waits until its caller leaves
        let stays = l.read(None);
        std::thread::scope(|sc| {
            let command = sc.spawn(|| l.write_until(None, &|| left.load(Ordering::SeqCst)).is_none());
            while !l.held_back() {
                std::thread::yield_now();
            }
            left.store(true, Ordering::SeqCst);
            assert!(command.join().unwrap());
        });
        assert!(!l.held_back());
        drop(stays);
        assert!(l.is_free());
    }

    #[test]
    fn a_timed_out_writer_lets_readers_in_again() {
        let l = SessionLock::new((), 1, 64);
        let r = l.read_within(None, None).unwrap();
        assert!(l.write_within(Some(Duration::from_millis(10))).is_none());
        drop(r);
        assert!(l.read_within(Some(Duration::from_millis(10)), None).is_ok());
        assert!(l.try_write().is_some());
    }

    /// Runs `read` as a request of caller `who` on a thread of its own.
    fn asks<'a>(
        sc: &'a std::thread::Scope<'a, '_>,
        l: &'a SessionLock<()>,
        who: u64,
        read: impl FnOnce(Result<ReadGuard<'a, ()>, Refused>) + Send + 'a,
    ) {
        let before = l.gate().line.len();
        sc.spawn(move || {
            let gone = Some(Arc::new(AtomicBool::new(who == GONE)));
            set_caller(Caller { who, gone });
            read(l.read_within(None, None));
        });
        while who != GONE && l.gate().line.len() == before {
            std::thread::yield_now();
        }
    }

    const GONE: u64 = 99;

    /// One caller's reads leave a place to the others, and none when nobody can tell the callers apart.
    #[test]
    fn one_callers_slow_reads_never_take_every_place() {
        let l = SessionLock::new((), 3, 64);
        let soon = Some(Duration::from_millis(20));
        set_caller(Caller::named("ana", None));
        let slow = (l.read(None), l.read(None));
        assert_eq!(l.read_within(soon, None).err(), Some(Refused::Late));
        set_caller(Caller::named("bob", None));
        drop((l.read_within(None, None).unwrap(), slow));
        set_caller(Caller::named("local", None));
        let _all = (l.read(None), l.read(None), l.read_within(soon, None).unwrap());
    }

    /// Reads enter in the order they came, those of a caller who has some running after the others'.
    #[test]
    fn whoever_asks_for_many_reads_waits_behind_the_others() {
        let l = SessionLock::new((), 3, 64);
        let order = Mutex::new(Vec::new());
        set_caller(Caller { who: 1, gone: None });
        let running = l.read(None);
        set_caller(Caller::default());
        let (somebody, others) = (l.read(None), l.read(None));
        std::thread::scope(|sc| {
            // the caller asks for two more before the others come
            for who in [1, 1, 2, 3] {
                let order = &order;
                asks(sc, &l, who, move |r| {
                    order.lock().unwrap().push(who);
                    drop(r);
                });
            }
            // one place opens, for each in turn
            drop(somebody);
            while order.lock().unwrap().len() < 4 {
                std::thread::yield_now();
            }
        });
        drop((running, others));
        assert_eq!(order.into_inner().unwrap(), [2, 3, 1, 1]);
        assert!(l.is_free());
    }

    /// A read told to look at something else while it waits (a refresh that starts) keeps its place in
    /// the line until then, and leaves it at once after.
    #[test]
    fn a_read_told_to_stop_leaves_the_line_and_keeps_its_place_until_then() {
        let l = SessionLock::new((), 1, 64);
        let stop = AtomicBool::new(false);
        let held = l.write(None);
        std::thread::scope(|sc| {
            let waits = sc.spawn(|| {
                l.read_unless(None, None, &|| stop.load(Ordering::SeqCst), None)
                    .err()
            });
            while l.gate().line.is_empty() {
                std::thread::yield_now();
            }
            let place = l.gate().line.clone();
            std::thread::sleep(LOOK * 3);
            assert_eq!(l.gate().line, place, "it never went back to the end");
            stop.store(true, Ordering::SeqCst);
            assert_eq!(waits.join().unwrap(), Some(Refused::Stopped));
        });
        drop(held);
        assert!(l.is_free());
        assert!(l.read_unless(None, None, &|| false, None).is_ok());
    }

    #[test]
    fn a_full_line_refuses_at_once_and_a_caller_gone_leaves_it() {
        let l = SessionLock::new((), 1, 1);
        let held = l.read(None);
        std::thread::scope(|sc| {
            // gone while it waits: its place is free again
            asks(sc, &l, GONE, |r| assert_eq!(r.err(), Some(Refused::Gone)));
        });
        std::thread::scope(|sc| {
            asks(sc, &l, 2, |r| assert!(r.is_ok()));
            assert_eq!(l.read_within(None, None).err(), Some(Refused::Full));
            drop(held);
        });
        assert!(l.is_free());
        // nobody may wait: a read that need not is still let in
        let l = SessionLock::new((), 1, 0);
        let held = l.read_within(None, None).unwrap();
        assert_eq!(l.read_within(None, None).err(), Some(Refused::Full));
        drop(held);
    }
}
