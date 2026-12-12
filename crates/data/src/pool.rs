//! Idle database connections kept for the next query (BIcraft's own design), shared by the
//! MySQL and SQL Server connectors of one session: a DirectQuery visual runs several
//! evaluations (the table's columns, whether a dimension's key is unique, whether the grouping
//! folds, the grouped query), and each opened a connection of its own, paying TCP, TLS and the
//! sign-in every time. A [`Pool`] keeps a few idle connections, each under the key of what it
//! signed in with and every setting that stays with it, and hands one back to the next source
//! of the same key.
//!
//! Only a connection that says it waits for a statement ([`Pooled::is_idle`]: its last answer
//! read to its end, without an error, outside a transaction) goes back, and it is kept at most
//! [`MAX_AGE`]. Before reuse it must answer a liveness check ([`Pooled::ping`]) within
//! [`CHECK_TIMEOUT`], not the connection's command timeout (up to minutes), so a server that
//! stopped answering without closing the socket costs a visual seconds; the command timeout is
//! restored after the check. One that does not answer in time (the server closed it, or went
//! silent) is dropped and the next one tried, else the caller opens a new one. Nothing of the
//! key is kept but a hash, keyed per pool.
//!
//! Role: cache connector

use std::hash::{BuildHasher, Hash};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::connect::ConnectError;

/// Most idle connections a pool keeps.
const MAX_IDLE: usize = 4;
/// Longest a connection stays idle in a pool.
pub const MAX_AGE: Duration = Duration::from_secs(60);
/// Longest the liveness check of an idle connection waits for the server (a read or a write):
/// a round trip of a few bytes, which a server that answers at all, even across the world or
/// under load, sends back well within it.
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(5);

/// A connection a [`Pool`] can keep.
pub trait Pooled: Send {
    /// Whether the connection waits for a statement: its last answer read to the end, without
    /// an error, outside a transaction.
    fn is_idle(&self) -> bool;
    /// Checks that an idle connection still answers.
    fn ping(&mut self) -> Result<(), ConnectError>;
    /// Bounds how long a read or a write on the connection waits: `Some` for the liveness
    /// check, `None` back to the connection's command timeout.
    fn bound_wait(&mut self, bound: Option<Duration>) -> Result<(), ConnectError>;
}

/// Idle connections shared by the connectors of one session; cloning shares them.
pub struct Pool<C>(Arc<Inner<C>>);

struct Inner<C> {
    /// Hashes the keys; its random seed is the pool's own.
    hasher: std::collections::hash_map::RandomState,
    idle: Mutex<Vec<Idle<C>>>,
    /// How long the liveness check waits.
    check: Duration,
}

struct Idle<C> {
    key: u64,
    conn: C,
    since: Instant,
}

impl<C> Clone for Pool<C> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<C> Default for Pool<C> {
    fn default() -> Self {
        Self::with_check_timeout(CHECK_TIMEOUT)
    }
}

impl<C> std::fmt::Debug for Pool<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Pool({} idle)", self.idle_count())
    }
}

impl<C> Pool<C> {
    /// A pool whose liveness check waits at most `check` ([`CHECK_TIMEOUT`] by default; tests
    /// shorten it).
    pub fn with_check_timeout(check: Duration) -> Self {
        Self(Arc::new(Inner {
            hasher: std::collections::hash_map::RandomState::new(),
            idle: Mutex::new(Vec::new()),
            check,
        }))
    }

    fn idle(&self) -> MutexGuard<'_, Vec<Idle<C>>> {
        match self.0.idle.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        }
    }

    /// How many connections wait in the pool.
    pub fn idle_count(&self) -> usize {
        self.idle().len()
    }

    /// The key of a connection opened with `parts`: what it signed in with and every setting
    /// that stays with it.
    pub fn key(&self, parts: &impl Hash) -> u64 {
        self.0.hasher.hash_one(parts)
    }
}

impl<C: Pooled> Pool<C> {
    /// An idle connection of `key` that still answers, if any.
    pub fn take(&self, key: u64) -> Option<C> {
        loop {
            let (found, expired) = {
                let mut idle = self.idle();
                let (expired, kept): (Vec<Idle<C>>, Vec<Idle<C>>) = std::mem::take(&mut *idle)
                    .into_iter()
                    .partition(|i| i.since.elapsed() > MAX_AGE);
                *idle = kept;
                let found = idle
                    .iter()
                    .rposition(|i| i.key == key)
                    .map(|at| idle.swap_remove(at));
                (found, expired)
            };
            // dropped (and told goodbye) outside the lock
            drop(expired);
            let mut conn = found?.conn;
            // a failed check leaves the short bound: the goodbye of its drop waits no longer
            let alive = conn
                .bound_wait(Some(self.0.check))
                .and_then(|()| conn.ping())
                .and_then(|()| conn.bound_wait(None));
            if alive.is_ok() && conn.is_idle() {
                return Some(conn);
            }
        }
    }

    /// [`Pool::put`] of a source's connection when it is dropped: when it has a key (`None`:
    /// one that does not go back, a native query's) and the thread is not panicking.
    pub fn give_back(&self, key: Option<u64>, conn: Option<C>) {
        if let (Some(conn), Some(key)) = (conn, key)
            && !std::thread::panicking()
        {
            self.put(key, conn);
        }
    }

    /// Keeps `conn` for the next source of `key` when it waits for a statement; else drops it.
    pub fn put(&self, key: u64, conn: C) {
        if !conn.is_idle() {
            return;
        }
        let evicted = {
            let mut idle = self.idle();
            idle.push(Idle {
                key,
                conn,
                since: Instant::now(),
            });
            // the oldest go first
            let over = idle.len().saturating_sub(MAX_IDLE);
            idle.drain(..over).collect::<Vec<_>>()
        };
        drop(evicted);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connect::ConnectErrorKind;

    struct Fake {
        id: u32,
        idle: bool,
        alive: bool,
        /// The bound in force, and the one the last ping ran under.
        bound: Option<Duration>,
        pinged_within: Option<Duration>,
    }

    impl Pooled for Fake {
        fn is_idle(&self) -> bool {
            self.idle
        }

        fn ping(&mut self) -> Result<(), ConnectError> {
            self.pinged_within = self.bound;
            if self.alive {
                Ok(())
            } else {
                Err(ConnectError::new(ConnectErrorKind::Network, "closed"))
            }
        }

        fn bound_wait(&mut self, bound: Option<Duration>) -> Result<(), ConnectError> {
            self.bound = bound;
            Ok(())
        }
    }

    #[test]
    fn keys_liveness_and_the_cap() {
        let pool = Pool::with_check_timeout(Duration::from_millis(250));
        let fake = |id, idle, alive| Fake {
            id,
            idle,
            alive,
            bound: None,
            pinged_within: None,
        };
        let (a, b) = (pool.key(&("srv", "alice", "pw")), pool.key(&("srv", "bob", "pw")));
        assert_ne!(a, b);
        assert_ne!(a, Pool::<Fake>::default().key(&("srv", "alice", "pw")));
        pool.put(a, fake(1, false, true));
        assert_eq!(pool.idle_count(), 0);
        pool.put(a, fake(2, true, true));
        assert!(pool.take(b).is_none());
        // checked within the pool's bound, handed over with the command timeout back
        let two = pool.take(a);
        assert_eq!(two.as_ref().map(|c| c.id), Some(2));
        assert_eq!(
            two.as_ref().and_then(|c| c.pinged_within),
            Some(Duration::from_millis(250))
        );
        assert_eq!(two.and_then(|c| c.bound), None);
        // a dead connection is dropped and the next one of the key handed over
        pool.put(a, fake(3, true, true));
        pool.put(a, fake(4, true, false));
        assert_eq!(pool.take(a).map(|c| c.id), Some(3));
        assert_eq!(pool.idle_count(), 0);
        for id in 0..10 {
            pool.put(a, fake(id, true, true));
        }
        assert_eq!(pool.idle_count(), MAX_IDLE);
        assert_eq!(pool.take(a).map(|c| c.id), Some(9));
    }
}
