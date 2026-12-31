//! The viewer's browser logins, and the login links not opened yet (docs/dev/auth.md, "The viewer in a
//! browser"). They live in memory, and with `--viewer-logins-dir` in a file of that folder too: kept
//! across restarts, and shared by the replicas that have the same folder.
//!
//! Role: write session token (server)
//!
//! The file, `viewer-logins.json`, is written owner-only ([`bicraft_http::write_owner_only`]: mode
//! 0600 on Unix, one owner entry on Windows). It holds, per login and per link, the SHA-256 of the
//! cookie's or the link's value (never the value: the file cannot be replayed), the workspace, the
//! identity, the SHA-256 of the API token it was made with (`credential`, for a token identity: the
//! login ends when that token is removed or replaced), the session at its provider (`session`, for an
//! OIDC identity: a logout there ends the login) and the deadlines as Unix seconds. An unreadable or
//! malformed file starts with no login (the server logs why) rather than refusing to start.
//!
//! What begins or ends does so under the folder's lock ([`change`]): the file is read, changed and
//! replaced. So a login that was in the file and is there no more was ended by another replica
//! ([`Logins::take_in`]), and one this process could not write stays until it can.
//!
//! The same folder keeps the embed tokens' lists ([`super::embedlists`]).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bicraft_auth::b64;
use bicraft_auth::{Identity, ProviderSession};
use serde_json::{Value, json};

use super::State;
use super::folder::{self, Saved, Shared};
use super::readview::identity_key;

const FILE: &str = "viewer-logins.json";
const LOCK_FILE: &str = "viewer-logins.lock";
/// Pending login codes and logins at most, and one identity's among them (its oldest go first).
pub(super) const MAX_CODES: usize = 1024;
pub(super) const MAX_LOGINS: usize = 4096;
const MAX_CODES_EACH: usize = MAX_CODES / 8;
const MAX_LOGINS_EACH: usize = MAX_LOGINS / 8;
/// A login's newer idle deadline is written at most this often (what begins or ends is written at
/// once)...
const SAVE_EVERY: Duration = Duration::from_secs(60);
/// ...and at once when the one the other replicas know is this near.
const NEAR: Duration = Duration::from_secs(300);

/// The SHA-256 of a cookie's or a link's value.
pub(super) type Key = [u8; 32];

/// One browser login (its key is kept beside it).
pub(super) struct Login {
    pub(super) identity: Identity,
    pub(super) workspace: String,
    /// The SHA-256 of the API token a token identity logged in with ([`bicraft_auth::Authenticator::token`]).
    pub(super) credential: Option<[u8; 32]>,
    /// The session at its provider an OIDC identity's access token came from: the login ends with
    /// it ([`bicraft_auth::Authenticator::logout`]).
    pub(super) session: Option<ProviderSession>,
    pub(super) expires: Instant,
    pub(super) idle_until: Instant,
    /// In the folder's file when it was last read or written.
    pub(super) kept: bool,
}

/// A login link not opened yet.
pub(super) struct Pending {
    pub(super) identity: Identity,
    pub(super) workspace: String,
    /// The SHA-256 of the API token a token identity asked with.
    pub(super) credential: Option<[u8; 32]>,
    /// The provider's session an OIDC identity asked with.
    pub(super) session: Option<ProviderSession>,
    pub(super) expires: Instant,
    /// As [`Login::kept`].
    pub(super) kept: bool,
}

/// The logins and the links.
pub(super) struct Logins {
    pub(super) codes: HashMap<Key, Pending>,
    pub(super) sessions: HashMap<Key, Login>,
    /// The folder they are kept in (`--viewer-logins-dir`).
    dir: Option<PathBuf>,
    file: Shared,
    /// When the file was last written.
    saved_at: Option<Instant>,
    /// An idle deadline moved since.
    dirty: bool,
    /// A change could not be written: it is tried again.
    owed: bool,
    /// What ended here and may still be in the file, until it would have expired anyway: never
    /// taken back from there.
    ended: HashMap<Key, Instant>,
}

impl Logins {
    /// The logins kept in `dir` by an earlier run or by the other replicas, and why they could not be
    /// read (there is then none).
    pub(super) fn restore(dir: Option<PathBuf>) -> (Logins, Option<String>) {
        let mut l = Logins {
            codes: HashMap::new(),
            sessions: HashMap::new(),
            dir,
            file: Shared::new(FILE, "viewer logins"),
            saved_at: None,
            dirty: false,
            owed: false,
            ended: HashMap::new(),
        };
        let error = l.sync().err();
        (l, error)
    }

    /// Takes in what the other replicas wrote.
    pub(super) fn sync(&mut self) -> Saved {
        let Some(dir) = self.dir.clone() else {
            return Ok(());
        };
        let mut found = None;
        let read = self.file.sync(&dir, |doc| {
            found = Found::parse(doc);
            found.is_some()
        });
        if let Some(found) = found {
            self.take_in(found);
        }
        read
    }

    fn take_in(&mut self, found: Found) {
        // ended elsewhere: it was in the file, and is there no more
        self.sessions.retain(|k, l| !l.kept || found.names.contains(k));
        self.codes.retain(|k, p| !p.kept || found.names.contains(k));
        for (key, theirs) in found.sessions {
            if self.ended.contains_key(&key) {
                continue;
            }
            if let Some(l) = self.sessions.get_mut(&key) {
                l.idle_until = l.idle_until.max(theirs.idle_until);
                l.kept = true;
            } else if self.sessions.len() < MAX_LOGINS {
                self.sessions.insert(key, theirs);
            }
        }
        for (key, theirs) in found.codes {
            if self.ended.contains_key(&key) {
                continue;
            }
            if let Some(p) = self.codes.get_mut(&key) {
                p.kept = true;
            } else if self.codes.len() < MAX_CODES {
                self.codes.insert(key, theirs);
            }
        }
    }

    /// A login used now: it lasts `idle` more. Whether the file should say so at once.
    pub(super) fn used(&mut self, key: &Key, now: Instant, idle: Duration) -> bool {
        let Some(login) = self.sessions.get_mut(key) else {
            return false;
        };
        let near = login.idle_until.saturating_duration_since(now) < NEAR;
        login.idle_until = now.checked_add(idle).unwrap_or(now);
        self.dirty = true;
        self.dir.is_some() && (near || self.due(now))
    }

    /// Whether something waits to be written.
    pub(super) fn due(&self, now: Instant) -> bool {
        let rested = self
            .saved_at
            .is_none_or(|t| now.saturating_duration_since(t) >= SAVE_EVERY);
        self.owed || (self.dirty && rested)
    }

    pub(super) fn purge(&mut self, now: Instant) {
        self.codes.retain(|_, p| p.expires > now);
        self.sessions.retain(|_, l| l.expires > now && l.idle_until > now);
        self.ended.retain(|_, until| *until > now);
    }

    /// Ends the logins `which` picks: how many.
    pub(super) fn end(&mut self, which: impl Fn(&Key, &Login) -> bool) -> usize {
        let before = self.sessions.len();
        let ended = &mut self.ended;
        self.sessions.retain(|k, l| {
            let ends = which(k, l);
            if ends {
                ended.insert(*k, l.expires);
            }
            !ends
        });
        before.saturating_sub(self.sessions.len())
    }

    /// Ends the links `which` picks.
    pub(super) fn end_codes(&mut self, which: impl Fn(&Pending) -> bool) {
        let ended = &mut self.ended;
        self.codes.retain(|k, p| {
            let ends = which(p);
            if ends {
                ended.insert(*k, p.expires);
            }
            !ends
        });
    }

    /// Takes the link `key` names: single use, whatever happens next.
    pub(super) fn redeem(&mut self, key: &Key) -> Option<Pending> {
        let p = self.codes.remove(key)?;
        self.ended.insert(*key, p.expires);
        Some(p)
    }

    /// Drops the oldest pending codes of `identity` until one more is within its share.
    pub(super) fn code_room(&mut self, identity: &Identity) {
        let over = past_share(&self.codes, MAX_CODES_EACH, identity, |p| {
            (&p.identity, p.expires)
        });
        for k in over {
            self.redeem(&k);
        }
    }

    /// The same of its logins.
    pub(super) fn login_room(&mut self, identity: &Identity) {
        let over = past_share(&self.sessions, MAX_LOGINS_EACH, identity, |l| {
            (&l.identity, l.expires)
        });
        self.end(|k, _| over.contains(k));
    }

    /// Writes the file.
    fn save(&mut self, now: Instant) -> Saved {
        let Some(dir) = &self.dir else { return Ok(()) };
        let unix = unix_now();
        let entry = |key: &Key,
                     workspace: &str,
                     identity: &Identity,
                     credential: &Option<[u8; 32]>,
                     session: &Option<ProviderSession>,
                     expires: Instant| {
            json!({
                "sha256": b64::hex(key),
                "workspace": workspace,
                "identity": identity.to_json(),
                "credential": credential.as_ref().map(|c| b64::hex(c)),
                "session": session.as_ref().map(ProviderSession::to_json),
                "expires": to_unix(expires, now, unix),
            })
        };
        let logins: Vec<Value> = self
            .sessions
            .iter()
            .map(|(k, l)| {
                let mut e = entry(k, &l.workspace, &l.identity, &l.credential, &l.session, l.expires);
                e["idle_until"] = json!(to_unix(l.idle_until, now, unix));
                e
            })
            .collect();
        let links: Vec<Value> = self
            .codes
            .iter()
            .map(|(k, p)| entry(k, &p.workspace, &p.identity, &p.credential, &p.session, p.expires))
            .collect();
        self.saved_at = Some(now);
        self.owed = true;
        self.file
            .save(dir, &json!({"version": 1, "logins": logins, "links": links}))?;
        self.owed = false;
        self.dirty = false;
        self.ended.clear();
        self.sessions.values_mut().for_each(|l| l.kept = true);
        self.codes.values_mut().for_each(|p| p.kept = true);
        Ok(())
    }
}

/// Changes the logins under the folder's lock, on top of what the other replicas wrote, then writes
/// them when `f` says that something began or ended (or an earlier write is still owed). `now` is
/// the moment of the change.
pub(super) fn change<R>(state: &State, f: impl FnOnce(&mut Logins, Instant) -> (R, bool)) -> R {
    // outside the logins' own lock: another replica's change is not waited for by every request
    let dir = state.config.logins_dir.as_deref();
    let (_folder, locked) = folder::lock(dir, LOCK_FILE);
    let mut logins = state.logins.lock().unwrap_or_else(|e| e.into_inner());
    // a file that cannot be read is replaced by what this process knows
    let read = logins.sync();
    let now = Instant::now();
    let (out, changed) = f(&mut logins, now);
    let kept = if dir.is_some() && (changed || logins.due(now)) {
        logins.save(now).and(read).and(locked)
    } else {
        read
    };
    drop(logins);
    super::viewer::logins_kept(state, kept);
    out
}

/// The entries of `identity` in `map` that expire first, past `share` with one more.
fn past_share<T>(
    map: &HashMap<Key, T>,
    share: usize,
    identity: &Identity,
    of: impl Fn(&T) -> (&Identity, Instant),
) -> Vec<Key> {
    let key = identity_key(identity);
    let mut own: Vec<(Instant, Key)> = map
        .iter()
        .map(|(k, v)| (of(v), k))
        .filter(|((i, _), _)| identity_key(i) == key)
        .map(|((_, t), k)| (t, *k))
        .collect();
    own.sort_unstable();
    let extra = own.len().saturating_add(1).saturating_sub(share.max(1));
    own.into_iter().take(extra).map(|(_, k)| k).collect()
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// An instant as Unix seconds (`now` is the same moment on both clocks).
fn to_unix(t: Instant, now: Instant, unix: u64) -> u64 {
    unix.saturating_add(t.saturating_duration_since(now).as_secs())
}

/// Unix seconds as an instant; `None` when already past.
fn from_unix(secs: u64, now: Instant, unix: u64) -> Option<Instant> {
    let left = secs.checked_sub(unix).filter(|s| *s > 0)?;
    now.checked_add(Duration::from_secs(left))
}

/// What a file says: the entries that still hold, and the keys of all of them (one whose time has
/// passed there may have been used here since).
struct Found {
    sessions: Vec<(Key, Login)>,
    codes: Vec<(Key, Pending)>,
    names: HashSet<Key>,
}

impl Found {
    /// `None` when `doc` is no such file; an unreadable entry is dropped, the others kept.
    fn parse(doc: &Value) -> Option<Found> {
        let (now, unix) = (Instant::now(), unix_now());
        let mut out = Found {
            sessions: Vec::new(),
            codes: Vec::new(),
            names: HashSet::new(),
        };
        let mut read = |e: &Value| -> Option<(Key, Pending)> {
            let key: Key = b64::unhex(e.get("sha256")?.as_str()?)?.try_into().ok()?;
            out.names.insert(key);
            let workspace = e.get("workspace")?.as_str()?;
            if !super::valid_workspace_id(workspace) {
                return None;
            }
            Some((
                key,
                Pending {
                    identity: Identity::from_json(e.get("identity")?)?,
                    workspace: workspace.to_string(),
                    credential: match e.get("credential") {
                        None | Some(Value::Null) => None,
                        Some(c) => Some(b64::unhex(c.as_str()?)?.try_into().ok()?),
                    },
                    session: match e.get("session") {
                        None | Some(Value::Null) => None,
                        Some(s) => Some(ProviderSession::from_json(s)?),
                    },
                    expires: from_unix(e.get("expires")?.as_u64()?, now, unix)?,
                    kept: true,
                },
            ))
        };
        for e in doc.get("logins")?.as_array()?.iter().take(MAX_LOGINS) {
            let idle = e.get("idle_until").and_then(Value::as_u64);
            if let Some((key, p)) = read(e)
                && let Some(idle_until) = idle.and_then(|t| from_unix(t, now, unix))
            {
                out.sessions.push((
                    key,
                    Login {
                        identity: p.identity,
                        workspace: p.workspace,
                        credential: p.credential,
                        session: p.session,
                        expires: p.expires,
                        idle_until,
                        kept: true,
                    },
                ));
            }
        }
        // a server older than the shared links writes none
        let links = doc.get("links").and_then(Value::as_array);
        for e in links.into_iter().flatten().take(MAX_CODES) {
            out.codes.extend(read(e));
        }
        Some(out)
    }
}
