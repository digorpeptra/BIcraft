//! The sessions of document views on their way out (docs/dev/recovery.md, "Recovery"): a view that is closed, expires,
//! makes room for another or is revoked leaves the list first, and its session goes after, outside the list's lock. Only
//! then is the journal of its unsaved edits free to be offered. Who opens a file in between waits for it here.
//!
//! Role: schedule session (server)

use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

use super::Workspace;

/// Dropped once the session beside it is ([`Workspace::here`]).
#[derive(Default)]
pub(super) struct Here;

/// The longest wait: a session whose command runs on after its view is gone may take long, and its edits are then
/// offered once it is gone ([`super::outside`]).
const MOST: Duration = Duration::from_secs(10);
const LOOK: Duration = Duration::from_millis(5);

#[derive(Default)]
pub(super) struct Leaving(Mutex<Vec<(String, Weak<Here>)>>);

impl Leaving {
    /// The session `w` of `owner`'s view is leaving: to be called before the lock of the views' list is let go, so that
    /// who finds the view gone finds its session here. One without unsaved edits leaves nothing to wait for.
    pub(super) fn leaves(&self, owner: &str, w: &Workspace) {
        if w.session.try_write().is_some_and(|s| !s.holds_unsaved()) {
            return;
        }
        let mut list = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        list.retain(|(_, here)| here.strong_count() > 0);
        list.push((owner.to_string(), Arc::downgrade(&w.here)));
    }

    /// Waits until the sessions `owner`'s views left are gone ([`MOST`] at most): journals are offered to their owner
    /// only.
    pub(super) fn wait(&self, owner: &str) {
        let since = Instant::now();
        loop {
            {
                let mut list = self.0.lock().unwrap_or_else(PoisonError::into_inner);
                // (the last handle is let go after what the session did as it went)
                list.retain(|(_, here)| here.upgrade().is_some());
                if !list.iter().any(|(o, _)| o == owner) {
                    return;
                }
            }
            if since.elapsed() >= MOST {
                return;
            }
            std::thread::sleep(LOOK);
        }
    }
}
