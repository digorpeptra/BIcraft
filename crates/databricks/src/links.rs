//! The result files of a statement asked for with `EXTERNAL_LINKS`: each downloaded from the
//! storage its link names, several at a time, and handed over in the rows' order
//! (`docs/formats/databricks-results.md`).
//!
//! Role: fetch query response
//!
//! A link is a credential and goes to another host than the workspace: the token is never sent
//! there, and no message holds more of a link than its host. One the storage no longer takes is
//! asked again. The files under way and those made ahead of their turn are bounded in number and
//! in bytes.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

use bicraft_data::connect::{ConnectError, ConnectErrorKind};
use serde_json::Value;

use crate::arrow::Unread;
use crate::{Settings, Token};

/// Bytes of the files under way or waiting for their turn, past which no other one is started.
const MOST_BYTES: u64 = 128 << 20;
/// A file whose size the manifest does not give counts as this one.
const USUAL_BYTES: u64 = 16 << 20;
/// Links asked again for one file when the storage refuses them.
const MOST_RENEWED: u32 = 2;

/// Why the files of a result were not all read.
#[derive(Debug)]
pub(crate) enum Fail {
    /// The storage refuses the links or cannot be reached: the rows are to be asked for in the
    /// workspace's own answers.
    Refused(String),
    /// The files are not read as Arrow here: the rows are to be asked for as JSON.
    Shape(String),
    Error(ConnectError),
}

impl From<ConnectError> for Fail {
    fn from(e: ConnectError) -> Self {
        Fail::Error(e)
    }
}

impl From<Unread> for Fail {
    fn from(e: Unread) -> Self {
        match e {
            Unread::Shape(m) => Fail::Shape(m),
            Unread::Error(e) => Fail::Error(e),
        }
    }
}

fn net(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Network, message)
}

/// Set when the rows are no longer wanted: what is under way ends at its next step.
#[derive(Default)]
pub(crate) struct Stop(AtomicBool);

impl Stop {
    fn set(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    fn check(&self) -> Result<(), ConnectError> {
        match self.0.load(Ordering::Relaxed) {
            true => Err(net("Databricks: the reading of the result was stopped")),
            false => Ok(()),
        }
    }

    /// Waits for `time`, or until stopped.
    fn wait(&self, time: Duration) -> Result<(), ConnectError> {
        const STEP: Duration = Duration::from_millis(50);
        let mut left = time;
        while !left.is_zero() {
            self.check()?;
            bicraft_env::deadline::sleep(left.min(STEP));
            left = left.saturating_sub(STEP);
        }
        self.check()
    }
}

/// What the storage answered instead of a file.
enum Missed {
    /// The link is no longer taken, or never was.
    Ended(String),
    /// Another try may do.
    Busy(String),
    /// The storage cannot be reached at all.
    Away(String),
    Error(ConnectError),
}

/// Downloads result files: an HTTP client that never holds the token.
pub(crate) struct Links {
    pub agent: ureq::Agent,
    /// Plain HTTP to a loopback address is accepted (test endpoints only).
    pub loopback_http: bool,
}

impl Links {
    /// The file of `link`, whose place in the result is `index`; `again` gives its link anew.
    pub(crate) fn file(
        &self,
        mut link: Value,
        settings: &Settings,
        token: Option<&Token>,
        stop: &Stop,
        again: &dyn Fn() -> Result<Value, ConnectError>,
    ) -> Result<Vec<u8>, Fail> {
        let (mut renewed, mut tries) = (0u32, 0u32);
        let mut delay = settings.retry_delay;
        loop {
            stop.check()?;
            match self.download(&link, settings.max_response_bytes, token, stop) {
                Ok(bytes) => return Ok(bytes),
                Err(Missed::Ended(why)) => {
                    if renewed >= MOST_RENEWED {
                        return Err(Fail::Refused(why));
                    }
                    renewed = renewed.saturating_add(1);
                    link = again()?;
                }
                Err(Missed::Busy(why)) => {
                    if tries >= settings.retries {
                        return Err(Fail::Refused(why));
                    }
                    tries = tries.saturating_add(1);
                    stop.wait(delay)?;
                    delay = delay.saturating_mul(2);
                }
                Err(Missed::Away(why)) => return Err(Fail::Refused(why)),
                Err(Missed::Error(e)) => return Err(Fail::Error(e)),
            }
        }
    }

    fn download(
        &self,
        link: &Value,
        max_bytes: u64,
        token: Option<&Token>,
        stop: &Stop,
    ) -> Result<Vec<u8>, Missed> {
        let url = link
            .get("external_link")
            .and_then(Value::as_str)
            .ok_or_else(|| Missed::Error(net("Databricks: an external link has no URL")))?;
        // the rest of a link is a credential
        let host = url
            .parse::<ureq::http::Uri>()
            .ok()
            .and_then(|u| u.host().map(str::to_ascii_lowercase))
            .ok_or_else(|| Missed::Error(net("Databricks: an external link is not a URL")))?;
        let lower = url.to_ascii_lowercase();
        let loopback = lower.starts_with("http://127.0.0.1:") || lower.starts_with("http://localhost:");
        if !(lower.starts_with("https://") || (self.loopback_http && loopback)) {
            return Err(Missed::Error(net(format!(
                "Databricks: the external link to {host} is not HTTPS"
            ))));
        }
        let mut req = self.agent.get(url);
        if let Some(Value::Object(h)) = link.get("http_headers") {
            for (k, v) in h {
                let Some(v) = v.as_str() else { continue };
                let secret = token.is_some_and(|t| v.contains(&*t.0));
                if secret || k.eq_ignore_ascii_case("authorization") || k.eq_ignore_ascii_case("host") {
                    continue;
                }
                req = req.header(k.as_str(), v);
            }
        }
        let resp = req.call().map_err(|e| missed(&host, &e))?;
        let status = resp.status().as_u16();
        match status {
            200..=299 => {}
            408 | 429 | 500..=599 => {
                return Err(Missed::Busy(format!("the storage {host} answered HTTP {status}")));
            }
            _ => {
                return Err(Missed::Ended(format!(
                    "the storage {host} answered HTTP {status}"
                )));
            }
        }
        let mut reader = resp.into_body().into_reader();
        let mut bytes = Vec::new();
        loop {
            stop.check().map_err(Missed::Error)?;
            let got = reader
                .by_ref()
                .take(1 << 20)
                .read_to_end(&mut bytes)
                .map_err(|e| Missed::Busy(format!("the storage {host}: {}", e.kind())))?;
            if got == 0 {
                return Ok(bytes);
            }
            if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max_bytes {
                return Err(Missed::Error(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!("Databricks: a result file of {host} is over {max_bytes} bytes"),
                )));
            }
        }
    }
}

/// A request that had no answer, told without its URL.
fn missed(host: &str, e: &ureq::Error) -> Missed {
    let said = |what: &str| format!("the storage {host}: {what}");
    match e {
        ureq::Error::Timeout(ureq::Timeout::Connect | ureq::Timeout::Resolve) => {
            Missed::Away(said("no connection in time"))
        }
        ureq::Error::Timeout(_) => Missed::Busy(said("no answer in time")),
        ureq::Error::HostNotFound => Missed::Away(said("no such host")),
        ureq::Error::Io(e) => Missed::Busy(said(&e.kind().to_string())),
        ureq::Error::ConnectionFailed => Missed::Busy(said("no connection")),
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => Missed::Away(said("no secure connection")),
        // where a server's connectors may connect (`bicraft_data::reach`)
        ureq::Error::Other(_) => Missed::Away(said("this address may not be reached from here")),
        _ => Missed::Away(said("the request failed")),
    }
}

/// The files of a result being read.
struct Under {
    next: usize,
    handed: usize,
    bytes: u64,
}

/// Reads the `count` files of a result, `sizes` their bytes where known: `read` makes one on any
/// thread, `most` of them at a time, and `hand` is given each on this thread, in order.
pub(crate) fn in_order<T: Send>(
    count: usize,
    sizes: &(dyn Fn(usize) -> Option<u64> + Sync),
    most: usize,
    read: &(dyn Fn(usize, &Stop) -> Result<T, Fail> + Sync),
    hand: &mut dyn FnMut(usize, T) -> Result<(), Fail>,
) -> Result<(), Fail> {
    let stop = Stop::default();
    let under = Mutex::new(Under {
        next: 0,
        handed: 0,
        bytes: 0,
    });
    let moved = Condvar::new();
    let lock = || under.lock().unwrap_or_else(PoisonError::into_inner);
    let size = |i: usize| sizes(i).unwrap_or(USUAL_BYTES);
    let most = most.clamp(1, 16).min(count);
    // one file may wait for its turn beside each one under way
    let ahead = most.saturating_mul(2);
    let one = |i: usize| {
        std::panic::catch_unwind(AssertUnwindSafe(|| read(i, &stop))).unwrap_or_else(|_| {
            Err(Fail::Error(net(
                "Databricks: a thread that reads the result stopped",
            )))
        })
    };
    let take = || -> Option<usize> {
        let mut u = lock();
        loop {
            if stop.check().is_err() || u.next >= count {
                return None;
            }
            let waiting = u.next.saturating_sub(u.handed);
            let more = u.bytes.saturating_add(size(u.next));
            if waiting == 0 || (waiting < ahead && more <= MOST_BYTES) {
                let i = u.next;
                u.next = i.saturating_add(1);
                u.bytes = more;
                return Some(i);
            }
            u = moved.wait(u).unwrap_or_else(PoisonError::into_inner);
        }
    };
    std::thread::scope(|scope| {
        let (made, done) = channel();
        let (one, take) = (&one, &take);
        let started = (0..if most > 1 { most } else { 0 })
            .filter(|_| {
                let made = made.clone();
                let work = move || {
                    while let Some(i) = take() {
                        if made.send((i, one(i))).is_err() {
                            return;
                        }
                    }
                };
                let thread = std::thread::Builder::new().name("bicraft-results".into());
                bicraft_env::threads::let_go_in(scope, thread, work).is_ok()
            })
            .count();
        drop(made);
        let mut waiting: BTreeMap<usize, Result<T, Fail>> = BTreeMap::new();
        let mut handed = 0usize;
        let end = loop {
            if handed >= count {
                break Ok(());
            }
            let next = if started == 0 {
                one(handed)
            } else {
                loop {
                    if let Some(r) = waiting.remove(&handed) {
                        break r;
                    }
                    match done.recv() {
                        Ok((i, r)) => {
                            waiting.insert(i, r);
                        }
                        Err(_) => break Err(Fail::Error(net("Databricks: a result file was not read"))),
                    }
                }
            };
            if let Err(e) = next.and_then(|t| hand(handed, t)) {
                break Err(e);
            }
            let mut u = lock();
            u.bytes = u.bytes.saturating_sub(size(handed));
            handed = handed.saturating_add(1);
            u.handed = handed;
            drop(u);
            moved.notify_all();
        };
        {
            // under the lock, so no thread goes to sleep having missed it
            let _u = lock();
            stop.set();
        }
        moved.notify_all();
        end
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    /// Files come in order whatever the time each takes; never more than twice the threads, nor
    /// two that are together over the bytes allowed, are past the last one handed over; the
    /// error told is the first one in the rows' order, and nothing after it is handed over.
    #[test]
    fn files_are_handed_over_in_order_and_few_are_held() {
        for (size, held_most) in [(1u64, 8usize), (MOST_BYTES, 1)] {
            let handed = AtomicUsize::new(0);
            let seen = AtomicUsize::new(0);
            let read = |i: usize, _: &Stop| {
                seen.fetch_max(i + 1 - handed.load(Ordering::SeqCst), Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(if i.is_multiple_of(4) { 20 } else { 1 }));
                Ok(i)
            };
            let mut got = Vec::new();
            in_order(40, &|_| Some(size), 4, &read, &mut |i, t| {
                assert_eq!(i, t);
                got.push(t);
                handed.store(i + 1, Ordering::SeqCst);
                Ok(())
            })
            .unwrap();
            assert_eq!(got, (0..40).collect::<Vec<_>>());
            // (counted before the pool counts it: one more)
            let seen = seen.load(Ordering::SeqCst);
            assert!(seen <= held_most + 1, "{seen} files held for {held_most}");
        }
        let read = |i: usize, _: &Stop| match i {
            5 | 6 => {
                std::thread::sleep(Duration::from_millis(if i == 5 { 30 } else { 0 }));
                Err(Fail::Refused(format!("file {i}")))
            }
            i => Ok(i),
        };
        let mut got = Vec::new();
        let r = in_order(40, &|_| None, 4, &read, &mut |_, t| {
            got.push(t);
            Ok(())
        });
        assert!(matches!(&r, Err(Fail::Refused(m)) if m == "file 5"), "{r:?}");
        assert_eq!(got, [0, 1, 2, 3, 4]);
    }
}
