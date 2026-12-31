//! What each signed-in reader left in a report, given back on their next visit (docs/server/auth.md,
//! "The viewer in a browser"): the page, the slicers and the filters they changed
//! ([`bicraft_engine::Session::kept_state`]).
//!
//! Role: write session report filter (server)
//!
//! An entry belongs to one identity on one file of one workspace, under the model roles, user and
//! custom data it had: its key is the SHA-256 of them all ([`key`]), so no other reader, and not
//! the same reader under other roles, is ever given it. Callers without an identity of their own
//! (a server without authentication, an embed token's frame) and editors have none.
//!
//! Entries live in memory, and with `--viewer-logins-dir` also in that folder, one file each
//! under `viewer-kept/`, written owner-only ([`bicraft_http::write_owner_only`]) by a thread of
//! its own ([`KeptViews::flush`]): a file holds the state and its time, never a name. Both keep
//! [`MAX_ENTRIES`] at most, the oldest going first, for [`MAX_AGE_SECS`] after the last change.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use bicraft_auth::b64;
use bicraft_engine::ServedRoles;
use serde_json::{Value, json};

/// The entries' folder in `--viewer-logins-dir`.
const DIR: &str = "viewer-kept";
/// Entries kept at most, and their JSON text at most, in memory.
const MAX_ENTRIES: usize = 4096;
const MAX_BYTES: usize = 32 * 1024 * 1024;
/// Largest file read (the engine keeps 256 KiB of state at most).
const MAX_FILE: u64 = 512 * 1024;
/// An entry is forgotten this long after its last change (90 days).
const MAX_AGE_SECS: u64 = 90 * 24 * 3600;

pub(super) type Key = [u8; 32];
/// The state as JSON text, and when it was last changed (Unix seconds).
type Entry = (Arc<str>, u64);

#[derive(Default)]
pub(super) struct KeptViews {
    dir: Option<PathBuf>,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    entries: HashMap<Key, Entry>,
    bytes: usize,
    /// Entries whose file is behind (written, or removed when the entry is gone).
    behind: HashSet<Key>,
}

/// Whose state, on what: every part with its length, so no two callers share a text.
pub(super) fn key(identity: &str, workspace: &str, file: &str, roles: Option<&ServedRoles>) -> Key {
    let mut parts: Vec<&str> = vec![identity, workspace, file];
    if let Some(r) = roles {
        parts.push(&r.user);
        parts.push(if r.custom_data.is_some() { "data" } else { "none" });
        parts.push(r.custom_data.as_deref().unwrap_or_default());
        let mut names: Vec<&str> = r.roles.iter().map(String::as_str).collect();
        names.sort_unstable();
        parts.extend(names);
    }
    let text: String = parts.iter().map(|p| format!("{}:{p};", p.len())).collect();
    bicraft_auth::tokens::digest(&text)
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Inner {
    fn put(&mut self, key: Key, text: Arc<str>, at: u64) {
        self.drop_entry(&key);
        self.bytes = self.bytes.saturating_add(text.len());
        self.entries.insert(key, (text, at));
        while self.entries.len() > MAX_ENTRIES || self.bytes > MAX_BYTES {
            let Some(oldest) = self.entries.iter().min_by_key(|(_, e)| e.1).map(|(k, _)| *k) else {
                break;
            };
            self.drop_entry(&oldest);
            self.behind.insert(oldest);
        }
    }

    fn drop_entry(&mut self, key: &Key) -> bool {
        let Some((text, _)) = self.entries.remove(key) else {
            return false;
        };
        self.bytes = self.bytes.saturating_sub(text.len());
        true
    }
}

impl KeptViews {
    /// The entries an earlier run left in `dir` (`--viewer-logins-dir`), those too old removed.
    /// An unreadable file is no entry.
    pub(super) fn restore(dir: Option<&Path>) -> Self {
        let dir = dir.map(|d| d.join(DIR));
        let mut inner = Inner::default();
        let now = unix_now();
        for f in dir
            .iter()
            .filter_map(|d| std::fs::read_dir(d).ok())
            .flatten()
            .flatten()
        {
            let path = f.path();
            let Some(key) = key_of(&path) else { continue };
            match read(&path).filter(|(_, at)| now.saturating_sub(*at) < MAX_AGE_SECS) {
                Some((text, at)) => inner.put(key, text, at),
                None => {
                    inner.behind.insert(key);
                }
            }
        }
        Self {
            dir,
            inner: Mutex::new(inner),
        }
    }

    pub(super) fn on_disk(&self) -> bool {
        self.dir.is_some()
    }

    /// The state kept under `key`.
    pub(super) fn get(&self, key: &Key) -> Option<Value> {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let (text, at) = g.entries.get(key)?;
        if unix_now().saturating_sub(*at) >= MAX_AGE_SECS {
            return None;
        }
        let text = Arc::clone(text);
        drop(g);
        serde_json::from_str(&text).ok()
    }

    /// Keeps `state` under `key`, or forgets what was kept there (`None`).
    pub(super) fn set(&self, key: Key, state: Option<&Value>) {
        let text = state.map(|s| Arc::from(s.to_string()));
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let changed = match text {
            Some(text) => {
                let same = g.entries.get(&key).is_some_and(|(old, _)| *old == text);
                g.put(key, text, unix_now());
                !same
            }
            None => g.drop_entry(&key),
        };
        if changed && self.dir.is_some() {
            g.behind.insert(key);
        }
    }

    /// Writes the files that are behind; the first error, those files then staying behind.
    pub(super) fn flush(&self) -> Result<(), String> {
        let Some(dir) = &self.dir else { return Ok(()) };
        let todo: Vec<(Key, Option<Entry>)> = {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let keys = std::mem::take(&mut g.behind);
            keys.into_iter()
                .map(|k| (k, g.entries.get(&k).cloned()))
                .collect()
        };
        let mut result = Ok(());
        for (key, entry) in todo {
            let file = dir.join(format!("{}.json", b64::hex(&key)));
            let done = match entry {
                Some((text, at)) => {
                    let text = format!("{{\"version\":1,\"at\":{at},\"state\":{text}}}");
                    bicraft_http::write_owner_only(&file, text.as_bytes())
                }
                None => match std::fs::remove_file(&file) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    r => r,
                },
            };
            if let Err(e) = done {
                let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                g.behind.insert(key);
                result = result.and(Err(format!("{}: {e}", dir.display())));
            }
        }
        result
    }
}

/// The key a file of the folder is named by.
pub(super) fn key_of(path: &Path) -> Option<Key> {
    let name = path.file_name()?.to_str()?.strip_suffix(".json")?;
    b64::unhex(name)?.try_into().ok()
}

fn read(path: &Path) -> Option<Entry> {
    if std::fs::metadata(path).ok()?.len() > MAX_FILE {
        return None;
    }
    let doc: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    if doc.get("version") != Some(&json!(1)) {
        return None;
    }
    let state = doc.get("state").filter(|s| s.is_object())?;
    Some((Arc::from(state.to_string()), doc.get("at")?.as_u64()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_one_readers_on_one_file_under_one_set_of_roles() {
        let roles = |names: &[&str], user: &str, data: Option<&str>| ServedRoles {
            roles: names.iter().map(|n| n.to_string()).collect(),
            user: user.into(),
            custom_data: data.map(str::to_string),
        };
        let base = roles(&["East", "West"], "ana", None);
        let mine = key("token\u{1}ana", "a", "r.pbip", Some(&base));
        assert_eq!(
            mine,
            key(
                "token\u{1}ana",
                "a",
                "r.pbip",
                Some(&roles(&["West", "East"], "ana", None))
            )
        );
        for other in [
            key("token\u{1}bob", "a", "r.pbip", Some(&base)),
            key("token\u{1}ana", "b", "r.pbip", Some(&base)),
            key("token\u{1}ana", "a", "s.pbip", Some(&base)),
            key("token\u{1}ana", "a", "r.pbip", None),
            key(
                "token\u{1}ana",
                "a",
                "r.pbip",
                Some(&roles(&["East"], "ana", None)),
            ),
            key(
                "token\u{1}ana",
                "a",
                "r.pbip",
                Some(&roles(&["East", "West"], "ana", Some(""))),
            ),
            key(
                "token\u{1}ana",
                "a",
                "r.pbip",
                Some(&roles(&["East", "West"], "bob", None)),
            ),
        ] {
            assert_ne!(mine, other);
        }
    }

    #[test]
    fn the_oldest_entries_make_room() {
        let kept = KeptViews::default();
        let big = json!({"x": "y".repeat(MAX_BYTES / 3)});
        for i in 0..4u8 {
            kept.set([i; 32], Some(&big));
        }
        let held = (0..4u8).filter(|i| kept.get(&[*i; 32]).is_some()).count();
        assert!((1..4).contains(&held), "{held}");
    }
}
