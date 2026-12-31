//! What several evaluations need at the same moment is made by one of them (`docs/server/web-deployment.md`,
//! "Concurrency on one workspace"): the first to ask makes it, the others wait for it.
//!
//! Role: cache column (server)
//!
//! - **Whose.** A [`Making`] belongs to the evaluations that read the same rows (the main state and its forks, or the
//!   states of one set of model roles): what the rows of one reader's role gave is in no other's reach.
//! - **While somebody holds it.** What was made stays listed weakly, for those who need it before it has come back to
//!   the state they start from; nothing is kept in memory for it.
//! - **Nobody waits in a ring.** Each kind has a level, and an evaluation that makes something waits only for kinds of a
//!   lower level than all it is making ([`Making::take`]): past that it makes its own.
//! - **A wait ends** when the thing is made, when its maker gave it up (one of those who wait then makes it), when
//!   the caller of the one who waits has left, or when the question served first lacks room: its maker may be waiting for
//!   what the one who waits holds, who goes on alone, is refused its own and gives it back.

use std::cell::Cell;
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use bicraft_mem::Pool;

/// Longest wait between two looks at whether the caller left.
const LOOK: Duration = Duration::from_millis(10);

/// Things listed at most before those nobody holds any more are taken off.
const MOST: usize = 4096;

thread_local! {
    /// The lowest level of what this thread is making.
    static HOLDS: Cell<u8> = const { Cell::new(u8::MAX) };
}

/// The things of one kind being made, or made and still held by somebody. `LEVEL`: whoever
/// makes one waits for things of the levels under it alone.
#[derive(Debug)]
pub(super) struct Making<K, T, const LEVEL: u8> {
    slots: Mutex<HashMap<K, Arc<Slot<T>>>>,
    /// How many were taken from the evaluation that made them.
    taken: AtomicU64,
    /// Tests: what was made, held as another evaluation would.
    #[cfg(test)]
    pub(super) kept: Mutex<Option<Vec<Arc<T>>>>,
}

#[derive(Debug)]
struct Slot<T> {
    now: Mutex<Now<T>>,
    ended: Condvar,
}

#[derive(Debug)]
struct Now<T> {
    step: Step<T>,
    /// Those who wait for it, and what they are given: held for them, as its maker may let it go first.
    waiting: usize,
    given: Option<Arc<T>>,
}

#[derive(Debug)]
enum Step<T> {
    Making,
    Made(Weak<T>),
    GivenUp,
}

/// What [`Making::take`] says.
#[derive(Debug)]
pub(super) enum Taken<'a, K: Eq + Hash + Clone, T, const LEVEL: u8> {
    /// The caller makes it, and hands it over with [`Mine::made`].
    Mine(Mine<'a, K, T, LEVEL>),
    /// Another evaluation made it.
    Made(Arc<T>),
    /// Another one is making it and the caller cannot wait: it makes its own, for itself.
    Alone,
    /// The caller of this evaluation left while it waited.
    Left,
}

/// Something the caller makes: given up when dropped without [`Mine::made`].
#[derive(Debug)]
pub(super) struct Mine<'a, K: Eq + Hash + Clone, T, const LEVEL: u8> {
    of: &'a Making<K, T, LEVEL>,
    key: K,
    slot: Arc<Slot<T>>,
    /// The lowest level held before it.
    above: u8,
}

impl<T> Slot<T> {
    fn now(&self) -> MutexGuard<'_, Now<T>> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Being made, or still held by somebody.
    fn live(&self) -> bool {
        match &self.now().step {
            Step::Making => true,
            Step::Made(w) => w.strong_count() > 0,
            Step::GivenUp => false,
        }
    }
}

impl<K, T, const LEVEL: u8> Default for Making<K, T, LEVEL> {
    fn default() -> Self {
        Making {
            slots: Mutex::default(),
            taken: AtomicU64::new(0),
            #[cfg(test)]
            kept: Mutex::default(),
        }
    }
}

impl<K: Eq + Hash + Clone, T, const LEVEL: u8> Making<K, T, LEVEL> {
    fn slots(&self) -> MutexGuard<'_, HashMap<K, Arc<Slot<T>>>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The making of `key`, the caller's when nobody makes it nor holds it, or the one another began.
    fn listed(&self, key: &K) -> Result<Mine<'_, K, T, LEVEL>, Arc<Slot<T>>> {
        let mut slots = self.slots();
        if slots.len() >= MOST {
            slots.retain(|_, s| s.live());
        }
        if let Some(s) = slots.get(key).filter(|s| s.live()) {
            return Err(Arc::clone(s));
        }
        let slot = Arc::new(Slot {
            now: Mutex::new(Now {
                step: Step::Making,
                waiting: 0,
                given: None,
            }),
            ended: Condvar::new(),
        });
        slots.insert(key.clone(), Arc::clone(&slot));
        drop(slots);
        // (of several held at once, [`Making::unmade`], the first let go gives the level back: nothing is taken after)
        let above = HOLDS.with(|h| h.replace(h.get().min(LEVEL)));
        Ok(Mine {
            above,
            of: self,
            key: key.clone(),
            slot,
        })
    }

    /// The caller's when nobody makes `key` nor holds it: waits for nobody, so that several may be taken at once.
    pub(super) fn unmade(&self, key: &K) -> Option<Mine<'_, K, T, LEVEL>> {
        self.listed(key).ok()
    }

    /// `key`, made by another evaluation or to be made by the caller. `left` says whether the caller's own caller has
    /// gone, which ends its wait; `pool`: where both reserve their memory.
    pub(super) fn take(&self, key: &K, pool: &Pool, left: &dyn Fn() -> bool) -> Taken<'_, K, T, LEVEL> {
        let gives_way = || !bicraft_mem::is_first() && pool.first_lacks_room();
        loop {
            let slot = match self.listed(key) {
                Ok(mine) => return Taken::Mine(mine),
                Err(slot) => slot,
            };
            let mut now = slot.now();
            if matches!(now.step, Step::Making) {
                if HOLDS.with(Cell::get) <= LEVEL {
                    return Taken::Alone;
                }
                now.waiting = now.waiting.saturating_add(1);
                let (mut gone, mut alone) = (false, false);
                while matches!(now.step, Step::Making) && !gone && !alone {
                    now = slot
                        .ended
                        .wait_timeout(now, LOOK)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                    gone = matches!(now.step, Step::Making) && left();
                    alone = matches!(now.step, Step::Making) && gives_way();
                }
                now.waiting = now.waiting.saturating_sub(1);
                let given = match now.waiting {
                    0 => now.given.take(),
                    _ => now.given.clone(),
                };
                if gone {
                    return Taken::Left;
                }
                if alone {
                    return Taken::Alone;
                }
                if let Some(made) = given {
                    self.taken.fetch_add(1, Ordering::Relaxed);
                    return Taken::Made(made);
                }
            } else if let Step::Made(w) = &now.step
                && let Some(made) = w.upgrade()
            {
                self.taken.fetch_add(1, Ordering::Relaxed);
                return Taken::Made(made);
            }
            // (given up, or let go since: one of those who waited makes it)
        }
    }

    /// Forgets everything: what is being made serves those who wait for it already.
    pub(super) fn clear(&self) {
        self.slots().clear();
    }

    /// Tests: how many wait for something now.
    #[cfg(test)]
    pub(super) fn waiting(&self) -> usize {
        self.slots().values().map(|s| s.now().waiting).sum()
    }

    /// Tests: how many were taken from the evaluation that made them.
    #[cfg(test)]
    pub(super) fn taken(&self) -> u64 {
        self.taken.load(Ordering::Relaxed)
    }
}

impl<K: Eq + Hash + Clone, T, const LEVEL: u8> Mine<'_, K, T, LEVEL> {
    /// Hands `made` to those who wait for it, and to those who need it while somebody holds it.
    pub(super) fn made(self, made: &Arc<T>) {
        #[cfg(test)]
        if let Some(kept) = self.of.kept.lock().unwrap().as_mut() {
            kept.push(Arc::clone(made));
        }
        let mut now = self.slot.now();
        now.step = Step::Made(Arc::downgrade(made));
        now.given = (now.waiting > 0).then(|| Arc::clone(made));
    }
}

impl<K: Eq + Hash + Clone, T, const LEVEL: u8> Drop for Mine<'_, K, T, LEVEL> {
    fn drop(&mut self) {
        HOLDS.with(|h| h.set(self.above.max(h.get())));
        let mut now = self.slot.now();
        let given_up = matches!(now.step, Step::Making);
        if given_up {
            now.step = Step::GivenUp;
        }
        drop(now);
        if given_up {
            let mut slots = self.of.slots();
            if slots.get(&self.key).is_some_and(|s| Arc::ptr_eq(s, &self.slot)) {
                slots.remove(&self.key);
            }
        }
        self.slot.ended.notify_all();
    }
}

#[cfg(test)]
#[path = "preview_making_tests.rs"]
mod tests;
