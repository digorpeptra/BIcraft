//! An editor's long question beside the workspace's session (docs/dev/web-deployment.md, "Concurrency on one workspace"): when a
//! command has waited for it, the question gives the session up and begins again on another one, made of the saved file and
//! the edits that were not saved when it was asked. It answers what the editor saw; the command and the other editors go on.
//!
//! While a refresh has the session, its editors read such another one too, made once for all of them ([`State::meanwhile`]).
//!
//! Role: evaluate dax-query session (server)
//!
//! The other session takes the memory of a second copy of the file, for as long as the question runs: one for each workspace, none
//! when the server's memory is nearly full. Where it cannot be made (rows that are in no file, sources asked live, a model never
//! saved), the question keeps the session, as before.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use bicraft_engine::{Edits, Session};

use super::ops::Reopen;
use super::readview::fingerprint;
use super::{State, Workspace};

/// Whether a question of `workspace` that runs on `session` could go on beside it.
pub(super) fn possible(state: &State, workspace: &Workspace, session: &Session) -> bool {
    !workspace.beside.load(Ordering::SeqCst)
        && session.can_be_beside()
        && super::viewer::memory_left(state).is_ok()
}

/// What the other session is made of, taken while the question still holds the workspace's.
pub(super) struct Beside<'a> {
    workspace: &'a Workspace,
    open: Reopen,
    edits: Edits,
    fingerprint: u64,
}

impl<'a> Beside<'a> {
    /// `None`: it cannot be made, or another question is beside the session already.
    pub(super) fn of(state: &State, workspace: &'a Workspace, session: &Session, dir: &Path) -> Option<Self> {
        if !possible(state, workspace, session) {
            return None;
        }
        let open = Reopen::of(session)?;
        let edits = session.unsaved_edits()?;
        let fingerprint = fingerprint(dir, &open);
        (!workspace.beside.swap(true, Ordering::SeqCst)).then_some(Self {
            workspace,
            open,
            edits,
            fingerprint,
        })
    }

    /// `ask` of the other session; `None` when the file is no more the one the edits were made to.
    pub(super) fn answer<R>(self, state: &State, dir: &Path, ask: impl FnOnce(&Session) -> R) -> Option<R> {
        let _one = One(self.workspace);
        // (another file is about to take its place: opened now, it would be held)
        if self.workspace.replacing.load(Ordering::SeqCst) > 0 {
            return None;
        }
        let mut session = state.session(dir).ok()?;
        self.open.clone().apply_result(&mut session).ok()?;
        if fingerprint(dir, &self.open) != self.fingerprint {
            return None;
        }
        Some(ask(&session.beside(self.edits)))
    }
}

/// A refresh of the workspace's session (`model.refresh`), which has it alone until it is over.
pub(super) struct Refresh {
    /// The file it has open: readers read its saved state from a copy ([`super::readview`]).
    pub(super) open: Reopen,
    /// What its editors read meanwhile.
    before: Option<Arc<Before>>,
}

/// The session as it was when its refresh began.
struct Before {
    fingerprint: u64,
    /// The unsaved edits, until the session is made; `None` after, or when it could not be.
    edits: Mutex<(Option<Edits>, Option<Arc<Workspace>>)>,
}

impl Refresh {
    pub(super) fn of(session: &Session, dir: &Path) -> Option<Self> {
        let open = Reopen::of(session)?;
        let before = session.unsaved_edits().map(|edits| {
            Arc::new(Before {
                fingerprint: fingerprint(dir, &open),
                edits: Mutex::new((Some(edits), None)),
            })
        });
        Some(Self { open, before })
    }
}

impl State {
    /// Whether a refresh runs on `workspace`'s session that its editors need not wait for.
    pub(super) fn refresh_has_begun(&self, workspace: &Workspace) -> bool {
        let refresh = workspace.refreshing.lock().unwrap_or_else(|e| e.into_inner());
        let before = refresh.as_ref().and_then(|r| r.before.as_ref());
        before.is_some_and(|b| {
            let made = b.edits.lock().unwrap_or_else(|e| e.into_inner());
            made.0.is_some() || made.1.is_some()
        })
    }

    /// The session of `workspace` as it was before the refresh that runs on it, made by the first editor who asks: they read
    /// it, as readers read the saved file, and see the new rows once it is over. `None`: no refresh runs, or it cannot be made.
    pub(super) fn meanwhile(&self, workspace: &Workspace, dir: &Path) -> Option<Arc<Workspace>> {
        let (open, before) = {
            let refresh = workspace.refreshing.lock().unwrap_or_else(|e| e.into_inner());
            let refresh = refresh.as_ref()?;
            (refresh.open.clone(), Arc::clone(refresh.before.as_ref()?))
        };
        // (the others who ask wait for the same one)
        let mut made = before.edits.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(edits) = made.0.take() {
            let session = super::viewer::memory_left(self).ok().and_then(|()| {
                let mut session = self.session(dir).ok()?;
                open.clone().apply_result(&mut session).ok()?;
                // (the refresh may have written the file already)
                (fingerprint(dir, &open) == before.fingerprint).then_some(session)
            });
            made.1 = session.map(|s| Arc::new(Workspace::new(s.beside(edits), &self.config, self.now_ms())));
        }
        made.1.clone()
    }
}

/// The place of the question beside the session, free again when dropped.
struct One<'a>(&'a Workspace);

impl Drop for One<'_> {
    fn drop(&mut self) {
        self.0.beside.store(false, Ordering::SeqCst);
    }
}
