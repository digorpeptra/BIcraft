//! A server that nobody asks any more gives back the memory it no longer uses (docs/server/web-deployment.md,
//! "Many readers"): what questions free stays with the allocator, for each thread that worked, and a pod
//! would go on being counted for it.
//!
//! Role: cap memory (server)

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::State;

/// How often a server looks whether it is asked.
pub(super) const EVERY: Duration = Duration::from_millis(250);
/// How long nobody has asked before it gives back: a pause between two clicks costs nothing.
const QUIET: Duration = Duration::from_secs(1);

/// Whether something was asked since the memory was last given back.
#[derive(Default)]
pub(super) struct Rest {
    /// The last time that something ran or had begun, `None` once given back.
    asked: Option<Instant>,
    /// What had begun when last looked at.
    begun: u64,
}

impl Rest {
    /// Whether to give back now: `begun` of them in all, one at least `running`.
    fn is_due(&mut self, begun: u64, running: bool, now: Instant) -> bool {
        if running || begun != self.begun {
            self.begun = begun;
            self.asked = Some(now);
            return false;
        }
        let quiet = self
            .asked
            .is_some_and(|last| now.saturating_duration_since(last) >= QUIET);
        if quiet {
            self.asked = None;
        }
        quiet
    }

    /// One look at `state`.
    pub(super) fn look(&mut self, state: &State) {
        let m = &state.metrics;
        if self.is_due(m.begun.load(Ordering::Relaxed), m.at_work(), Instant::now()) {
            bicraft_engine::give_back_memory();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_is_given_back_once_after_each_time_someone_asked() {
        let (mut r, t) = (Rest::default(), Instant::now());
        let at = |n: u32| t + QUIET * n;
        assert!(!r.is_due(0, false, at(1)), "nobody asked yet");
        assert!(!r.is_due(0, true, at(2)) && !r.is_due(0, true, at(9)), "at work");
        assert!(r.is_due(0, false, at(10)));
        assert!(!r.is_due(0, false, at(11)), "given back already");
        // a request too short to be seen running
        assert!(!r.is_due(1, false, at(12)));
        assert!(r.is_due(1, false, at(13)));
    }
}
