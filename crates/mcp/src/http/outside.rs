//! Files of the workspaces that another program changed beside the server: the editors' windows are told before
//! their next save (docs/dev/several-programs.md, gap G684). So are the unsaved edits that another session held as
//! the file was opened, a closed tab's whose command ran on or a stopping server's: they are offered once it is gone
//! (docs/dev/recovery.md, gap G1519).
//!
//! Role: observe path (server)
//!
//! Only the files of sessions that an open page shows are looked at. A session that is busy is looked at
//! the next time: a look waits for nobody and nobody waits for it.

use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use super::readview::Views;
use super::viewer::DocView;
use super::{State, Workspace};

/// How often the files are looked at. A change is told once two looks in a row saw the same.
pub(super) const EVERY: Duration = Duration::from_secs(1);
/// A file is then left alone for this many times as long as the look took: a project of thousands of files, or
/// one on a slow share, does not keep the server busy.
const REST: u32 = 50;

/// What the looks at a session's file saw.
#[derive(Default)]
pub(super) struct Outside {
    /// The state of a changed file at the last look.
    seen: Option<u64>,
    /// It was the same twice: the pages are told.
    told: bool,
    /// Not before then.
    next: Option<Instant>,
}

impl Workspace {
    /// Whether its pages are to say that another program changed the open file.
    pub(super) fn changed_outside(&self) -> bool {
        self.outside.lock().unwrap_or_else(PoisonError::into_inner).told
    }

    /// Looks at the open file; whether its pages have something new to say.
    fn look_outside(&self) -> bool {
        let start = Instant::now();
        let early = |next: Option<Instant>| next.is_some_and(|t| start < t);
        if early(self.outside.lock().unwrap_or_else(PoisonError::into_inner).next) {
            return false;
        }
        let Ok(session) = self.session.read_within(Some(Duration::ZERO), None) else {
            return false;
        };
        let now = session.changed_by_another_program();
        let freed = session.recovery_changed();
        drop(session);
        // (a session that somebody took meanwhile is looked at the next time)
        let offered = freed
            && self
                .session
                .try_write()
                .is_some_and(|mut s| s.recovery_look_again());
        let mut last = self.outside.lock().unwrap_or_else(PoisonError::into_inner);
        let told = now.is_some() && last.seen == now;
        last.seen = now;
        last.next = start.checked_add(start.elapsed().saturating_mul(REST));
        (std::mem::replace(&mut last.told, told) != told) | offered
    }
}

/// One round over the sessions that open pages show.
pub(super) fn look(state: &State) {
    let all: Vec<(String, Arc<Views>)> = {
        let views = state.views.lock().unwrap_or_else(PoisonError::into_inner);
        views.iter().map(|(id, v)| (id.clone(), Arc::clone(v))).collect()
    };
    for (id, views) in all {
        let (mut shown, mut tabs) = (false, Vec::new());
        {
            let viewers = views.viewers.lock().unwrap_or_else(PoisonError::into_inner);
            for (vid, v) in viewers.iter().filter(|(_, v)| v.is_open()) {
                match v.document() {
                    None => shown = true,
                    Some(DocView::Edit(w)) => tabs.push((vid.clone(), Arc::clone(w))),
                    Some(DocView::Read(_)) => {}
                }
            }
        }
        for (vid, w) in tabs {
            if w.look_outside() {
                views.bump_view(&vid);
            }
        }
        // (an idle session stays closed)
        let Some(w) = shown.then(|| state.checkout_open(&id)).flatten() else {
            continue;
        };
        if w.look_outside() {
            views.bump();
        }
        w.pending.fetch_sub(1, Ordering::SeqCst);
    }
}
