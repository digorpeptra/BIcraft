//! One leader among the controller's replicas, by a Kubernetes `Lease` (docs/server/web-deployment.md,
//! "Two controllers, one leader").
//!
//! Role: schedule workspace (server)
//!
//! [`Leader::step`] takes or renews the lease; [`Leased`] is the API as a leader may use it: every
//! write is refused without enough of the lease left. No wall clock decides anything: the leader
//! counts the lease from before it sent the renewal, a standby from after it read the record's
//! last change, each on its own monotonic clock, so the standby's count ends last.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::kube::{Kube, KubeError, Resource};
use crate::reconcile::unix_now;
use crate::spec::rfc3339;

/// How long the lease lasts after a renewal.
pub const LEASE: Duration = Duration::from_secs(15);
/// How often it is renewed, or looked at by a standby.
pub const RENEW: Duration = Duration::from_secs(2);
/// The limit of one API call of an elected controller; a write starts only with more than this left
/// of the lease, so it is given up before another replica can lead.
pub const CALL: Duration = Duration::from_secs(5);
/// Longest duration believed in another holder's record.
const MAX_LEASE_SECS: u64 = 3600;

/// The monotonic clock (tests move their own).
pub type Clock = Arc<dyn Fn() -> Instant + Send + Sync>;

/// What one [`Leader::step`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// This replica holds the lease.
    Leading,
    /// Another replica holds it, and this one never did.
    Standby,
    /// The lease could not be read or written: the reason. A leader leads until it runs out.
    Cut(String),
    /// This replica led and another may have since: its state is worth nothing, it must end.
    Deposed,
}

#[derive(Default)]
struct Held {
    /// The end of the lease as this replica counts it.
    until: Option<Instant>,
    /// API writes running.
    writing: usize,
}

#[derive(Default)]
struct Turn {
    /// The record's version as last read, and when that version was first read. An empty version: a
    /// lease that was there is gone.
    seen: Option<(String, Instant)>,
    /// The lease was given back, or lost: never taken again.
    over: bool,
}

/// This replica's hold on the lease.
pub struct Leader {
    kube: Arc<dyn Kube>,
    name: String,
    namespace: String,
    identity: String,
    clock: Clock,
    held: Mutex<Held>,
    written: Condvar,
    turn: Mutex<Turn>,
    led: AtomicBool,
}

impl std::fmt::Debug for Leader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Leader({} as {})", self.name, self.identity)
    }
}

/// Counts a write as running until dropped.
struct Writing<'a>(&'a Leader);

impl Drop for Writing<'_> {
    fn drop(&mut self) {
        let mut h = self.0.held();
        h.writing = h.writing.saturating_sub(1);
        self.0.written.notify_all();
    }
}

fn spec_text<'a>(lease: &'a Value, field: &str) -> &'a str {
    lease
        .pointer(&format!("/spec/{field}"))
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn version(lease: &Value) -> &str {
    lease
        .pointer("/metadata/resourceVersion")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

impl Leader {
    /// `identity` must be this process's alone.
    pub fn new(
        kube: Arc<dyn Kube>,
        namespace: &str,
        name: &str,
        identity: &str,
        clock: Clock,
    ) -> Arc<Leader> {
        Arc::new(Leader {
            kube,
            name: name.to_string(),
            namespace: namespace.to_string(),
            identity: identity.to_string(),
            clock,
            held: Mutex::new(Held::default()),
            written: Condvar::new(),
            turn: Mutex::new(Turn::default()),
            led: AtomicBool::new(false),
        })
    }

    pub fn identity(&self) -> &str {
        &self.identity
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// How much of the lease is left (`None`: not the leader).
    fn left(&self, h: &Held) -> Option<Duration> {
        h.until?
            .checked_duration_since((self.clock)())
            .filter(|d| !d.is_zero())
    }

    /// Whether this replica leads now.
    pub fn leads(&self) -> bool {
        self.left(&self.held()).is_some()
    }

    /// Whether it leads or has led: its gateway knows the workspaces.
    pub fn has_led(&self) -> bool {
        self.led.load(Ordering::SeqCst)
    }

    /// Runs one API write, or refuses it without enough of the lease left.
    fn write<T>(&self, f: impl FnOnce() -> Result<T, KubeError>) -> Result<T, KubeError> {
        {
            let mut h = self.held();
            if self.left(&h).is_none_or(|left| left <= CALL) {
                return Err(KubeError::new(
                    Some(503),
                    "this controller does not hold the lease now, so it changes nothing",
                ));
            }
            h.writing = h.writing.saturating_add(1);
        }
        let _writing = Writing(self);
        f()
    }

    fn end(&self, turn: &mut Turn) -> Step {
        turn.over = true;
        self.held().until = None;
        Step::Deposed
    }

    /// Reads the lease, and takes or renews it when that is this replica's right.
    pub fn step(&self) -> Step {
        let mut turn = self.turn.lock().unwrap_or_else(|e| e.into_inner());
        if turn.over {
            return if self.has_led() {
                Step::Deposed
            } else {
                Step::Standby
            };
        }
        let found = match self.kube.get(Resource::Lease, &self.name) {
            Ok(v) => v,
            Err(e) => return Step::Cut(e.to_string()),
        };
        // after the answer: the change read is at least as old as this
        let read = (self.clock)();
        let mine = found
            .as_ref()
            .is_some_and(|l| spec_text(l, "holderIdentity") == self.identity);
        if self.has_led() {
            // a missing lease this replica still counts on was deleted by hand: nobody else has
            // had the time to lead
            if !(mine || (found.is_none() && self.leads())) {
                return self.end(&mut turn);
            }
        } else if !mine && !Self::free(&mut turn, found.as_ref(), read) {
            return Step::Standby;
        }
        let body = match self.record(found.as_ref(), mine) {
            Ok(b) => b,
            Err(e) => return Step::Cut(e),
        };
        // before the request: the record cannot be older than this
        let sent = (self.clock)();
        let written = if found.is_some() {
            self.kube.update(Resource::Lease, &self.name, &body)
        } else {
            self.kube.create(Resource::Lease, &body)
        };
        match written {
            Ok(_) => {
                self.held().until = sent.checked_add(LEASE);
                self.led.store(true, Ordering::SeqCst);
                Step::Leading
            }
            // another replica was faster: the next step reads who
            Err(e) if e.status == Some(409) && !self.has_led() => Step::Standby,
            Err(e) => Step::Cut(e.to_string()),
        }
    }

    /// Whether a standby may take the lease `found` at `read`: nobody holds it, or its record has
    /// not changed for as long as it lasts.
    fn free(turn: &mut Turn, found: Option<&Value>, read: Instant) -> bool {
        let (version, lasts) = match found {
            // never there: a first installation
            None if turn.seen.is_none() => return true,
            None => ("", LEASE),
            Some(l) => {
                let secs = l
                    .pointer("/spec/leaseDurationSeconds")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                    .min(MAX_LEASE_SECS);
                (version(l), LEASE.max(Duration::from_secs(secs)))
            }
        };
        let since = match &turn.seen {
            Some((v, at)) if v == version => *at,
            _ => {
                turn.seen = Some((version.to_string(), read));
                read
            }
        };
        found.is_some_and(|l| spec_text(l, "holderIdentity").is_empty())
            || read.saturating_duration_since(since) >= lasts
    }

    /// The record this replica writes over `found`.
    fn record(&self, found: Option<&Value>, mine: bool) -> Result<Value, String> {
        // MicroTime: six decimals, always
        let now = rfc3339(unix_now()).replace('Z', ".000000Z");
        let mut lease = match found {
            Some(l) if version(l).is_empty() => {
                return Err("the lease has no resourceVersion: it cannot be taken safely".into());
            }
            Some(l) => l.clone(),
            None => json!({
                "apiVersion": "coordination.k8s.io/v1",
                "kind": "Lease",
                "metadata": {"name": self.name, "namespace": self.namespace},
            }),
        };
        let old = lease.get("spec").cloned().unwrap_or(Value::Null);
        let changes = old.get("leaseTransitions").and_then(Value::as_u64);
        let acquired = old.get("acquireTime").filter(|t| mine && t.is_string());
        let spec = json!({
            "holderIdentity": self.identity,
            "leaseDurationSeconds": LEASE.as_secs(),
            "acquireTime": acquired.cloned().unwrap_or_else(|| json!(now)),
            "renewTime": now,
            "leaseTransitions": match changes {
                Some(n) if mine => n,
                // a 32-bit field
                Some(n) => n.saturating_add(1).min(i32::MAX as u64),
                None => 0,
            },
        });
        match lease.as_object_mut() {
            Some(l) => l.insert("spec".into(), spec),
            None => return Err("the lease is not an object".into()),
        };
        Ok(lease)
    }

    /// Stops writing for good and gives the lease back, so a standby leads at once. Without effect
    /// on the lease (it then runs out) when a write is still running or the API does not answer;
    /// whether it was given back.
    pub fn release(&self) -> bool {
        let mut turn = self.turn.lock().unwrap_or_else(|e| e.into_inner());
        turn.over = true;
        {
            let mut h = self.held();
            if h.until.take().is_none() {
                return false;
            }
            let (h, _) = self
                .written
                .wait_timeout_while(h, CALL, |h| h.writing > 0)
                .unwrap_or_else(|e| e.into_inner());
            if h.writing > 0 {
                return false;
            }
        }
        let Ok(Some(mut lease)) = self.kube.get(Resource::Lease, &self.name) else {
            return false;
        };
        if spec_text(&lease, "holderIdentity") != self.identity || version(&lease).is_empty() {
            return false;
        }
        if let Some(spec) = lease.get_mut("spec").and_then(Value::as_object_mut) {
            spec.remove("holderIdentity");
        }
        self.kube.update(Resource::Lease, &self.name, &lease).is_ok()
    }

    /// Steps every [`RENEW`] until `stop` or [`Step::Deposed`], telling `changed` each new finding.
    pub fn run(&self, stop: &AtomicBool, changed: &dyn Fn(&Step)) {
        let mut last = None;
        while !stop.load(Ordering::SeqCst) {
            let step = self.step();
            if last.as_ref() != Some(&step) {
                changed(&step);
            }
            if step == Step::Deposed {
                return;
            }
            last = Some(step);
            let next = Instant::now();
            while next.elapsed() < RENEW && !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

/// The API as an elected controller uses it: reads pass, writes need the lease.
pub(crate) struct Leased {
    pub(crate) kube: Arc<dyn Kube>,
    pub(crate) leader: Arc<Leader>,
}

impl Kube for Leased {
    fn list(&self, r: Resource, selector: Option<&str>) -> Result<Vec<Value>, KubeError> {
        self.kube.list(r, selector)
    }
    fn get(&self, r: Resource, name: &str) -> Result<Option<Value>, KubeError> {
        self.kube.get(r, name)
    }
    fn create(&self, r: Resource, body: &Value) -> Result<Value, KubeError> {
        self.leader.write(|| self.kube.create(r, body))
    }
    fn update(&self, r: Resource, name: &str, body: &Value) -> Result<Value, KubeError> {
        self.leader.write(|| self.kube.update(r, name, body))
    }
    fn apply(&self, r: Resource, name: &str, body: &Value) -> Result<Value, KubeError> {
        self.leader.write(|| self.kube.apply(r, name, body))
    }
    fn apply_status(&self, r: Resource, name: &str, body: &Value) -> Result<Value, KubeError> {
        self.leader.write(|| self.kube.apply_status(r, name, body))
    }
    fn delete(&self, r: Resource, name: &str) -> Result<bool, KubeError> {
        self.leader.write(|| self.kube.delete(r, name))
    }
}

#[cfg(test)]
#[path = "leader_tests.rs"]
mod tests;
