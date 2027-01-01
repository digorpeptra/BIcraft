//! The credentials a session holds in memory for its connectors: one store by source, one for a
//! connector with a single source, and how the user name and password of a database are read from
//! the parameters of `source.credentials`. Never written to a file, a journal, a log or an answer.
//!
//! Role: store credential

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::Value;

use crate::params::{opt_str, str_param};

/// What the credentials of one connector are kept by.
pub trait KeptBy {
    /// A credential as it is held.
    type Held: Clone;
    /// The store's name, as its `Debug` text gives it.
    const NAME: &'static str;
    /// What is kept, in the plural: `credentials`, `access keys`…
    const WHAT: &'static str = "credentials";
    /// What they are kept for, in the plural: `servers`, `accounts`…
    const SOURCES: &'static str = "servers";
    /// How many sources one session keeps credentials for.
    const MOST: usize = 1000;

    /// The name the credential of `source` is kept under. The name of a name is itself.
    fn key(source: &str) -> String;
}

/// Credentials by source, shared by the connectors of the session. Its `Debug` text counts them and
/// shows none.
pub struct Kept<K: KeptBy>(Arc<Mutex<HashMap<String, K::Held>>>);

impl<K: KeptBy> Clone for Kept<K> {
    fn clone(&self) -> Self {
        Kept(Arc::clone(&self.0))
    }
}

impl<K: KeptBy> Default for Kept<K> {
    fn default() -> Self {
        Kept(Arc::default())
    }
}

impl<K: KeptBy> std::fmt::Debug for Kept<K> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}({} {})", K::NAME, held(&self.0).len(), K::SOURCES)
    }
}

impl<K: KeptBy> Kept<K> {
    /// Keeps `c` for `source`, in place of the one it had.
    pub fn set(&self, source: &str, c: K::Held) -> Result<(), String> {
        let mut m = held(&self.0);
        let k = K::key(source);
        if m.len() >= K::MOST && !m.contains_key(&k) {
            return Err(format!(
                "{} are kept for {} {} at most",
                K::WHAT,
                K::MOST,
                K::SOURCES
            ));
        }
        m.insert(k, c);
        Ok(())
    }

    /// Forgets the credential of `source`; whether there was one.
    pub fn clear(&self, source: &str) -> bool {
        held(&self.0).remove(&K::key(source)).is_some()
    }

    pub fn get(&self, source: &str) -> Option<K::Held> {
        held(&self.0).get(&K::key(source)).cloned()
    }

    /// The sources a credential is kept for (their keys), sorted.
    pub fn sources(&self) -> Vec<String> {
        let mut v: Vec<String> = held(&self.0).keys().cloned().collect();
        v.sort();
        v
    }
}

/// The token of a connector that has one source in a session, shared by its connectors. Its `Debug`
/// text says whether there is one.
#[derive(Clone)]
pub struct KeptOne<T>(Arc<Mutex<Option<T>>>);

impl<T> Default for KeptOne<T> {
    fn default() -> Self {
        KeptOne(Arc::default())
    }
}

impl<T> std::fmt::Debug for KeptOne<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if held(&self.0).is_some() {
            "a token"
        } else {
            "none"
        })
    }
}

impl<T: Clone> KeptOne<T> {
    pub fn set(&self, t: T) {
        *held(&self.0) = Some(t);
    }

    pub fn clear(&self) -> bool {
        held(&self.0).take().is_some()
    }

    pub fn has(&self) -> bool {
        held(&self.0).is_some()
    }

    pub(crate) fn get(&self) -> Option<T> {
        held(&self.0).clone()
    }
}

/// What a lock holds, a thread that panicked with it or not: each change above is one step.
fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How long a name or a password may be, in the unit its server counts.
#[derive(Clone, Copy)]
pub(crate) enum Most {
    Bytes(usize),
    Chars(usize),
}

impl Most {
    fn holds(self, text: &str) -> bool {
        match self {
            Most::Bytes(n) => text.len() <= n,
            Most::Chars(n) => text.chars().count() <= n,
        }
    }
}

impl std::fmt::Display for Most {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Most::Bytes(n) => write!(f, "{n} bytes"),
            Most::Chars(n) => write!(f, "{n} characters"),
        }
    }
}

/// What a database takes as a user name and a password.
pub(crate) struct UserAndPassword<'a> {
    /// The product, as messages name it.
    pub product: &'a str,
    /// What it calls a user: `user name` or `user id`.
    pub user_is: &'a str,
    pub user: Most,
    pub password: Most,
    /// Whether an empty password is refused.
    pub required: bool,
    /// Whether both travel in an HTTP header, which holds no control character; elsewhere a NUL
    /// alone is refused.
    pub in_header: bool,
}

impl UserAndPassword<'_> {
    /// `user` and `password` of `p`, checked.
    pub(crate) fn read<'p>(&self, p: &'p Value) -> Result<(&'p str, &'p str), String> {
        let (product, user_is) = (self.product, self.user_is);
        let refused = |t: &str| match self.in_header {
            true => t.chars().any(char::is_control),
            false => t.contains('\0'),
        };
        let user = str_param(p, "user")?;
        if user.trim().is_empty() || !self.user.holds(user) || refused(user) {
            return Err(format!(
                "`user` must be a {user_is} of {product}, of 1 to {}",
                self.user
            ));
        }
        let password = match p.get("password") {
            None | Some(Value::Null) => "",
            Some(Value::String(pw)) => pw.as_str(),
            Some(_) => return Err("`password` must be text".into()),
        };
        if password.is_empty() && self.required {
            return Err(format!(
                "`password` is required: {product} signs in with a {user_is} and its password"
            ));
        }
        if !self.password.holds(password) || refused(password) {
            return Err(format!(
                "`password` is longer than {} or holds a {} character",
                self.password,
                if self.in_header { "control" } else { "NUL" }
            ));
        }
        Ok((user, password))
    }
}

/// Refuses an `authentication` other than a user name and password, by any of `names`. `expected`
/// tells what the connector takes.
pub(crate) fn only(p: &Value, names: &[&str], product: &str, expected: &str) -> Result<(), String> {
    match opt_str(p, "authentication")?.map(str::to_ascii_lowercase) {
        Some(other) if !names.contains(&other.as_str()) => Err(format!(
            "unknown `authentication` `{other}` for {product} (expected {expected})"
        )),
        _ => Ok(()),
    }
}

/// What most databases take, as [`only`] tells it.
pub(crate) const DATABASE: &str = "database: a user name and password";

#[cfg(test)]
#[path = "credentials_kept_tests.rs"]
mod tests;
