//! Readers who leave before their answer (docs/server/web-deployment.md, "Many readers"): one thread looks
//! at the connections of the viewer's requests being answered, and raises the flag of those their
//! client closed, so that nobody waits in line for them and no visual is evaluated for them.
//!
//! Role: schedule http (server)

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bicraft_http::{Conn, Transport};

/// How often the connections are looked at.
const EVERY: Duration = Duration::from_millis(100);
/// How long one look waits for the end of a connection (the shortest there is).
const LOOK: Duration = Duration::from_millis(1);

/// A connection watched; `None` once its request is answered.
type Watched = Arc<Mutex<Option<Conn>>>;

#[derive(Default)]
pub(super) struct Departures {
    /// The requests that came since the last look.
    new: Mutex<Vec<(Watched, Arc<AtomicBool>)>>,
}

/// A request being answered: its connection is watched until this is dropped.
pub(super) struct Watch {
    conn: Watched,
    pub(super) gone: Arc<AtomicBool>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        // (a look in progress ends first: it changes the connection's read timeout)
        *self.conn.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

impl Departures {
    /// Watches the connection of the request `stream` brought; `None` when it cannot be (its answer
    /// is then computed to the end).
    pub(super) fn watch(&self, stream: &Conn) -> Option<Watch> {
        let w = Watch {
            conn: Arc::new(Mutex::new(Some(stream.try_clone().ok()?))),
            gone: Arc::default(),
        };
        self.new
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((Arc::clone(&w.conn), Arc::clone(&w.gone)));
        Some(w)
    }

    /// Looks at the connections until `stop`, which is seen at once when the thread is unparked.
    pub(super) fn run(&self, stop: &AtomicBool) {
        let mut watched: Vec<(Watched, Arc<AtomicBool>)> = Vec::new();
        while !stop.load(Ordering::SeqCst) {
            {
                let mut new = self.new.lock().unwrap_or_else(PoisonError::into_inner);
                watched.append(&mut new);
            }
            // most requests are over before the first look
            std::thread::park_timeout(EVERY);
            watched.retain(|(conn, gone)| {
                let mut conn = conn.lock().unwrap_or_else(PoisonError::into_inner);
                let left = conn.as_ref().map(|c| c.peer_closed(LOOK));
                if left == Some(true) {
                    gone.store(true, Ordering::SeqCst);
                    *conn = None;
                }
                left == Some(false)
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};
    use std::time::Instant;

    #[test]
    fn a_client_who_closes_its_connection_raises_its_flag_only() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let pair = || {
            let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            (client, Conn::plain(listener.accept().unwrap().0))
        };
        let ((leaves, a), (stays, b)) = (pair(), pair());
        let (d, stop) = (Departures::default(), AtomicBool::new(false));
        std::thread::scope(|sc| {
            sc.spawn(|| d.run(&stop));
            let (a, b) = (d.watch(&a).unwrap(), d.watch(&b).unwrap());
            drop(leaves);
            let end = Instant::now() + Duration::from_secs(60);
            while !a.gone.load(Ordering::SeqCst) && Instant::now() < end {
                std::thread::yield_now();
            }
            assert!(a.gone.load(Ordering::SeqCst) && !b.gone.load(Ordering::SeqCst));
            stop.store(true, Ordering::SeqCst);
        });
        drop(stays);
    }
}
