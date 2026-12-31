//! Process-wide gauges of the engine's background work, read by `bicraft-cli serve`'s `/metrics`
//! (docs/dev/web-deployment.md, "Logs and metrics"): the spill files of backups moved out of memory under a
//! budget (`docs/dev/memory-and-files.md`, "The backup under a limit"), the background aggregation builds, and the
//! secured states kept
//! for model roles and View as (`preview_rls.rs`). Plain atomics, updated where the work starts
//! and ends; reading them takes no lock and never touches a session.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// Bytes held by this process' spill files now.
pub(crate) static SPILL_BYTES: AtomicU64 = AtomicU64::new(0);
/// Aggregation builds running now.
static AGG_RUNNING: AtomicUsize = AtomicUsize::new(0);
/// Aggregation builds ended with tables, and ended without (cancelled, refused, failed).
static AGG_BUILT: AtomicU64 = AtomicU64::new(0);
static AGG_STOPPED: AtomicU64 = AtomicU64::new(0);
/// Secured states kept now by this process' sessions, and the bytes they hold alone.
static SECURED_STATES: AtomicUsize = AtomicUsize::new(0);
static SECURED_BYTES: AtomicU64 = AtomicU64::new(0);
/// Secured states built, and dropped to make room, since the process started.
static SECURED_BUILDS: AtomicU64 = AtomicU64::new(0);
static SECURED_EVICTIONS: AtomicU64 = AtomicU64::new(0);

/// A snapshot of the gauges.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EngineGauges {
    /// Spill files alive now, and their bytes.
    pub spill_files: usize,
    pub spill_bytes: u64,
    /// Background aggregation builds running now.
    pub aggregation_builds_running: usize,
    /// Builds ended with aggregation tables since the process started.
    pub aggregation_builds_done: u64,
    /// Builds ended without (cancelled by a newer report, refused memory, failed).
    pub aggregation_builds_stopped: u64,
    /// Secured states kept now by every session (model roles, View as), and the bytes they hold
    /// alone (counted when their last evaluation ended).
    pub secured_states: usize,
    pub secured_bytes: u64,
    /// Secured states built, and dropped to make room, since the process started.
    pub secured_builds: u64,
    pub secured_evictions: u64,
}

/// The engine's gauges now.
pub fn engine_gauges() -> EngineGauges {
    EngineGauges {
        spill_files: crate::preview::spill_files_alive(),
        spill_bytes: SPILL_BYTES.load(Ordering::Relaxed),
        aggregation_builds_running: AGG_RUNNING.load(Ordering::Relaxed),
        aggregation_builds_done: AGG_BUILT.load(Ordering::Relaxed),
        aggregation_builds_stopped: AGG_STOPPED.load(Ordering::Relaxed),
        secured_states: SECURED_STATES.load(Ordering::Relaxed),
        secured_bytes: SECURED_BYTES.load(Ordering::Relaxed),
        secured_builds: SECURED_BUILDS.load(Ordering::Relaxed),
        secured_evictions: SECURED_EVICTIONS.load(Ordering::Relaxed),
    }
}

/// The secured states kept by a group of sessions and the bytes they hold alone, beside the
/// process-wide totals: `bicraft-cli serve` gives one to every session of a workspace
/// ([`crate::Session::set_secured_gauge`]) for its `workspace` series. Plain atomics, read
/// without touching a session.
#[derive(Debug, Default)]
pub struct SecuredGauge {
    states: AtomicUsize,
    bytes: AtomicU64,
}

impl SecuredGauge {
    /// Secured states kept now by the sessions given this gauge.
    pub fn states(&self) -> usize {
        self.states.load(Ordering::Relaxed)
    }

    /// The bytes those states hold alone.
    pub fn bytes(&self) -> u64 {
        self.bytes.load(Ordering::Relaxed)
    }

    /// Moves the counts from `old` to `new` (states kept, bytes they hold alone).
    pub(crate) fn changed(&self, old: (usize, usize), new: (usize, usize)) {
        move_by(&self.states, &self.bytes, old, new);
    }
}

/// Moves a (states, bytes) pair of atomics from `old` to `new`: every state and byte removed was
/// added before (a session reports only its own).
fn move_by(states: &AtomicUsize, bytes: &AtomicU64, old: (usize, usize), new: (usize, usize)) {
    if new.0 > old.0 {
        states.fetch_add(new.0 - old.0, Ordering::Relaxed);
    } else if old.0 > new.0 {
        states.fetch_sub(old.0 - new.0, Ordering::Relaxed);
    }
    let (old, new) = (old.1 as u64, new.1 as u64);
    if new > old {
        bytes.fetch_add(new - old, Ordering::Relaxed);
    } else if old > new {
        bytes.fetch_sub(old - new, Ordering::Relaxed);
    }
}

/// A session's secured states went from `old` to `new` (states kept, bytes they hold alone).
pub(crate) fn secured_changed(old: (usize, usize), new: (usize, usize)) {
    move_by(&SECURED_STATES, &SECURED_BYTES, old, new);
}

/// A secured state was built.
pub(crate) fn secured_built() {
    SECURED_BUILDS.fetch_add(1, Ordering::Relaxed);
}

/// A secured state was dropped to make room.
pub(crate) fn secured_evicted() {
    SECURED_EVICTIONS.fetch_add(1, Ordering::Relaxed);
}

/// A spill file's length went from `old` to `new` bytes.
pub(crate) fn spill_bytes_changed(old: usize, new: usize) {
    let (old, new) = (old as u64, new as u64);
    if new > old {
        SPILL_BYTES.fetch_add(new - old, Ordering::Relaxed);
    } else if old > new {
        // every byte removed was added before (the file only reports its own length)
        SPILL_BYTES.fetch_sub(old - new, Ordering::Relaxed);
    }
}

/// One background aggregation build in progress; ends as built or stopped when dropped.
pub(crate) struct AggBuild {
    built: bool,
}

impl AggBuild {
    pub(crate) fn start() -> Self {
        AGG_RUNNING.fetch_add(1, Ordering::Relaxed);
        Self { built: false }
    }

    pub(crate) fn built(&mut self) {
        self.built = true;
    }
}

impl Drop for AggBuild {
    fn drop(&mut self) {
        AGG_RUNNING.fetch_sub(1, Ordering::Relaxed);
        if self.built {
            AGG_BUILT.fetch_add(1, Ordering::Relaxed);
        } else {
            AGG_STOPPED.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gauges_move_with_the_work() {
        let before = engine_gauges();
        {
            let mut b = AggBuild::start();
            assert!(engine_gauges().aggregation_builds_running >= 1);
            b.built();
        }
        drop(AggBuild::start());
        let after = engine_gauges();
        assert!(after.aggregation_builds_done > before.aggregation_builds_done);
        assert!(after.aggregation_builds_stopped > before.aggregation_builds_stopped);
        // a length change moves the spill bytes by the difference (other tests may spill too)
        spill_bytes_changed(0, 1 << 30);
        assert!(SPILL_BYTES.load(Ordering::Relaxed) >= 1 << 30);
        spill_bytes_changed(1 << 30, 0);
    }
}
