//! The sessions their providers ended (docs/dev/auth.md, "A sign-out at the provider"), kept in
//! `ended-sessions.json` of `--viewer-logins-dir`: a restart does not forget them, and the provider
//! tells one of the replicas that have the folder, which tells the others.
//!
//! Role: merge session token (server)

use std::path::Path;
use std::sync::Mutex;

use bicraft_auth::Authenticator;

use super::folder::{self, Saved, Shared};

const LOCK_FILE: &str = "ended-sessions.lock";

pub(super) struct SignedOut(Mutex<Inner>);

struct Inner {
    file: Shared,
    /// A sign-out could not be written: it is tried again.
    owed: bool,
}

impl SignedOut {
    pub(super) fn new() -> Self {
        Self(Mutex::new(Inner {
            file: Shared::new("ended-sessions.json", "ended sessions"),
            owed: false,
        }))
    }

    /// Takes in what the other replicas, or an earlier run, were told; writes what is still owed.
    pub(super) fn sync(&self, dir: Option<&Path>, auth: &Authenticator) -> Saved {
        let Some(dir) = dir else { return Ok(()) };
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let read = inner.file.sync(dir, |doc| auth.merge_ended(doc));
        let owed = inner.owed;
        drop(inner);
        if owed { self.keep(Some(dir), auth) } else { read }
    }

    /// Writes the sessions `auth` knows to have ended, with those the other replicas wrote.
    pub(super) fn keep(&self, dir: Option<&Path>, auth: &Authenticator) -> Saved {
        let Some(dir) = dir else { return Ok(()) };
        let (_folder, locked) = folder::lock(Some(dir), LOCK_FILE);
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        // a file that cannot be read is replaced by what this process knows
        let read = inner.file.sync(dir, |doc| auth.merge_ended(doc));
        inner.owed = true;
        inner.file.save(dir, &auth.ended_to_json())?;
        inner.owed = false;
        read.and(locked)
    }
}
