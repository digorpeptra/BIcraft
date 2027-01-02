//! The sessions their providers ended (docs/dev/auth.md, "A sign-out at the provider"), kept by the gateway in
//! a Secret of the cluster: a restart of the controller, or another one that takes over, still refuses the access
//! tokens of a person who was signed out.
//!
//! Role: store session token (server)
//!
//! The Secret is made with the release, empty, so that the controller needs no right to create one: it reads and
//! replaces that object alone. It is a Secret since it names people as their provider does. Two controllers
//! never lose each other's: a write replaces only the version it read, and adds to it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use bicraft_auth::Authenticator;
use serde_json::{Value, json};

use crate::kube::{Kube, KubeError, Resource};

/// The key of the Secret.
const KEY: &str = "ended-sessions.json";
/// Most bytes written: a Secret holds 1 MiB.
const MAX_BYTES: usize = 900_000;
/// How long after a failure the cluster is asked again.
const RETRY: Duration = Duration::from_secs(2);
/// Writes tried when another one comes first.
const TRIES: usize = 4;

/// The Secret, and what this controller did with it.
pub struct SignOuts {
    kube: Arc<dyn Kube>,
    name: String,
    /// The Secret was read, or there is none to read.
    read: AtomicBool,
    /// A thread has something left to write.
    owed: AtomicBool,
    /// When the Secret could not be read; held by who reads or writes it.
    failed: Mutex<Option<Instant>>,
}

impl SignOuts {
    /// `kube`: the API as the gateway's controller may use it ([`crate::Controller::kube`]).
    pub fn new(kube: Arc<dyn Kube>, name: &str) -> Arc<Self> {
        Arc::new(Self {
            kube,
            name: name.to_string(),
            read: AtomicBool::new(false),
            owed: AtomicBool::new(false),
            failed: Mutex::new(None),
        })
    }

    /// Whether `auth` knows what the Secret says, which is read at the first call. While it is `false`,
    /// nobody can be let in: a person signed out could be among them.
    pub fn ready(&self, auth: &Authenticator) -> bool {
        if self.read.load(Ordering::SeqCst) {
            return true;
        }
        let mut failed = self.failed.lock().unwrap_or_else(PoisonError::into_inner);
        if !self.read.load(Ordering::SeqCst) && failed.is_none_or(|at| at.elapsed() >= RETRY) {
            let done = self.read(auth).map(|_| ());
            self.settle(&mut failed, &done);
        }
        self.read.load(Ordering::SeqCst)
    }

    /// Writes the sessions `auth` knows to have ended. What fails is said in the log, and tried again by a
    /// thread until it is done: no request waits for it.
    pub fn keep(self: &Arc<Self>, auth: &Arc<Authenticator>) {
        if self.write(auth) || self.owed.swap(true, Ordering::SeqCst) {
            return;
        }
        let (own, auth) = (Arc::clone(self), Arc::clone(auth));
        let again = std::thread::Builder::new()
            .name("bicraft-sign-outs".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(RETRY);
                    // (one that ends from now on and is not written starts another thread)
                    own.owed.store(false, Ordering::SeqCst);
                    if own.write(&auth) || own.owed.swap(true, Ordering::SeqCst) {
                        return;
                    }
                }
            });
        if again.is_err() {
            self.owed.store(false, Ordering::SeqCst);
        }
    }

    /// Whether nothing is left to write: it was, or this installation has nowhere to.
    fn write(&self, auth: &Authenticator) -> bool {
        let mut failed = self.failed.lock().unwrap_or_else(PoisonError::into_inner);
        let done = self.replace(auth);
        self.settle(&mut failed, &done)
    }

    /// Notes how a call ended; whether it need not be tried again.
    fn settle(&self, failed: &mut Option<Instant>, done: &Result<(), KubeError>) -> bool {
        let Err(e) = done else {
            *failed = None;
            self.read.store(true, Ordering::SeqCst);
            return true;
        };
        // not there, or not this controller's: a fault of the installation that waiting does not mend. The
        // sessions ended are then kept in memory, as without the option
        let never = matches!(e.status, Some(403 | 404));
        if failed.is_none() || never {
            eprintln!(
                "bicraft controller: the sessions ended at their provider cannot be kept in the Secret {}: {e}",
                self.name
            );
        }
        *failed = Some(Instant::now());
        if never {
            self.read.store(true, Ordering::SeqCst);
        }
        never
    }

    /// Adds to `auth` what the Secret says, and gives the Secret.
    fn read(&self, auth: &Authenticator) -> Result<Value, KubeError> {
        let found = self.kube.get(Resource::Secret, &self.name)?;
        let secret = found.ok_or_else(|| KubeError::new(Some(404), "there is no such Secret"))?;
        let text = secret.pointer(&format!("/data/{KEY}")).and_then(Value::as_str);
        if let Some(text) = text {
            let doc = bicraft_env::encode::unbase64(text)
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
            if !doc.is_some_and(|doc| auth.merge_ended(&doc)) {
                eprintln!(
                    "bicraft controller: the Secret {} does not read as a list of ended sessions: it is written anew",
                    self.name
                );
            }
        }
        Ok(secret)
    }

    fn replace(&self, auth: &Authenticator) -> Result<(), KubeError> {
        for _ in 0..TRIES {
            let mut secret = self.read(auth)?;
            let text = bicraft_env::encode::base64(&within(auth.ended_to_json(), MAX_BYTES));
            let Some(object) = secret.as_object_mut() else {
                return Err(KubeError::new(None, "the Secret is not an object"));
            };
            object.insert("data".into(), json!({ KEY: text }));
            match self.kube.update(Resource::Secret, &self.name, &secret) {
                Ok(_) => return Ok(()),
                // another one wrote since: what it said is read and kept
                Err(e) if e.status == Some(409) => {}
                Err(e) => return Err(e),
            }
        }
        Err(KubeError::new(Some(409), "the Secret changes at every try"))
    }
}

/// The document as text, without its oldest sessions when it is too long.
fn within(mut doc: Value, most: usize) -> Vec<u8> {
    loop {
        let text = doc.to_string().into_bytes();
        let list = doc.get_mut("ended").and_then(Value::as_array_mut);
        match list.filter(|l| text.len() > most && !l.is_empty()) {
            Some(list) => {
                // (the oldest of each issuer come first: in the order of their times)
                list.sort_by_key(|e| e.get("at").and_then(Value::as_i64));
                list.drain(..list.len().div_ceil(4));
            }
            None => return text,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_oldest_go_when_the_list_is_too_long() {
        let list: Vec<Value> = (0..100)
            .map(|n| json!({"sid": "x".repeat(50), "at": 99 - n}))
            .collect();
        let doc = json!({"version": 1, "ended": list});
        let text = within(doc.clone(), 3000);
        assert!(text.len() <= 3000);
        let kept: Value = serde_json::from_slice(&text).unwrap();
        let kept = kept["ended"].as_array().unwrap();
        assert!(!kept.is_empty() && kept.iter().any(|e| e["at"] == 99) && kept.iter().all(|e| e["at"] != 0));
        assert_eq!(within(doc.clone(), usize::MAX), doc.to_string().into_bytes());
    }
}
