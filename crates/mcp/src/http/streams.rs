//! The event streams of the open pages (`GET …/api/events`), served by one thread: a page that is only looked at
//! costs a connection and some hundred bytes, not a thread that sleeps (G485).
//!
//! Role: serve http session (server)
//!
//! The thread looks at each stream when a workspace changes ([`Bell`]) and every [`STREAM_TICK`] otherwise. What it sends is
//! smaller than any system's socket buffer, so a write waits only for a client that stopped reading: it has [`SLOW`], then its
//! stream ends, and its page opens another if it is still there.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use bicraft_http::{Conn, Transport};

use super::State;
use super::viewer::{PageStream, STREAM_TICK};

/// How long a write may keep the other pages waiting.
const SLOW: Duration = Duration::from_millis(250);

/// Rung when what some page shows may have changed.
#[derive(Default)]
pub(super) struct Bell {
    rung: Mutex<bool>,
    changed: Condvar,
}

impl Bell {
    pub(super) fn ring(&self) {
        *self.rung.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.changed.notify_all();
    }

    /// Waits until it is rung, or `wait` is over.
    fn wait(&self, wait: Duration) {
        let rung = self.rung.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut rung, _) = self
            .changed
            .wait_timeout_while(rung, wait, |rung| !*rung)
            .unwrap_or_else(PoisonError::into_inner);
        *rung = false;
    }
}

/// The streams the thread serves.
#[derive(Default)]
pub(super) struct Streams {
    pub(super) bell: Arc<Bell>,
    /// Those opened since its last round.
    new: Mutex<Vec<(Conn, PageStream)>>,
}

impl Streams {
    /// Serves `page` on `stream` from now on.
    pub(super) fn take(&self, stream: Conn, page: PageStream) {
        self.new
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((stream, page));
        self.bell.ring();
    }

    /// The thread: serves the streams until the server stops, which ends them.
    pub(super) fn run(&self, state: &State) {
        let mut open: Vec<(Conn, PageStream)> = Vec::new();
        loop {
            let new = std::mem::take(&mut *self.new.lock().unwrap_or_else(PoisonError::into_inner));
            open.extend(new.into_iter().map(|(stream, page)| {
                let _ = stream.set_write_timeout(Some(SLOW));
                (stream, page)
            }));
            open.retain_mut(|(stream, page)| {
                let goes_on = page.step(state, stream);
                if !goes_on {
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                    state.viewer_streams.fetch_sub(1, Ordering::SeqCst);
                }
                goes_on
            });
            // (a server that stops ended them all just now)
            if state.stop.load(Ordering::SeqCst) {
                return;
            }
            self.bell.wait(STREAM_TICK);
        }
    }
}
