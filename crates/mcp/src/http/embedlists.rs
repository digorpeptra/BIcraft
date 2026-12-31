//! The embed tokens a server revoked and issued (docs/dev/embedding.md, "Revoking a token", "The owner's
//! screen"), shared by the replicas that have one `--viewer-logins-dir`.
//!
//! Role: merge session token (server)
//!
//! Without the folder the lists live in this process. With it, `embed-revoked.json` holds the ids
//! revoked, each until its token's expiry ([`RevokedIds`]), and `embed-issued.json` what the owner's
//! screen shows of the tokens issued ([`IssuedTokens`], never a token). Both are written owner-only.
//!
//! A change takes the folder's lock (`embed-lists.lock`), reads what the other replicas wrote, adds
//! its own and replaces the file ([`super::folder`]). What this process learnt is never forgotten for
//! a file that no longer says it, so a replica that cannot read the folder still refuses every token
//! it knows to be revoked.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use bicraft_auth::embed::{IssuedToken, IssuedTokens, RevokedIds, now_secs};

use super::folder::{self, Saved, Shared};

const LOCK_FILE: &str = "embed-lists.lock";
const WHAT: &str = "embed tokens";

/// A token's workspace and id.
pub(super) type TokenId = (String, String);

pub(super) struct EmbedLists {
    dir: Option<PathBuf>,
    revoked: Mutex<Kept<RevokedIds>>,
    issued: Mutex<Kept<IssuedTokens>>,
    /// Tokens other replicas revoked whose views here are still to close.
    learnt: Mutex<Vec<TokenId>>,
}

struct Kept<T> {
    list: T,
    file: Shared,
}

impl<T: Default> Kept<T> {
    fn new(name: &'static str) -> Mutex<Self> {
        Mutex::new(Self {
            list: T::default(),
            file: Shared::new(name, WHAT),
        })
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl EmbedLists {
    /// The lists kept in `dir`, and why one could not be read (it then starts empty).
    pub(super) fn restore(dir: Option<PathBuf>) -> (Self, Vec<String>) {
        let lists = Self {
            dir,
            revoked: Kept::new("embed-revoked.json"),
            issued: Kept::new("embed-issued.json"),
            learnt: Mutex::default(),
        };
        let errors = [lists.sync_revoked().err(), lists.sync_issued().err()];
        // no view is open yet
        lists.take_learnt();
        (lists, errors.into_iter().flatten().collect())
    }

    /// Takes in what other replicas revoked; [`Self::take_learnt`] then names the tokens this
    /// process did not know of.
    pub(super) fn sync_revoked(&self) -> Result<(), String> {
        let Some(dir) = &self.dir else { return Ok(()) };
        let mut new = Vec::new();
        let mut revoked = lock(&self.revoked);
        let Kept { list, file } = &mut *revoked;
        let read = file.sync(dir, |doc| {
            let theirs = RevokedIds::from_json(doc, now_secs());
            theirs.is_some_and(|theirs| {
                new = list.merge(&theirs, now_secs());
                true
            })
        });
        drop(revoked);
        if !new.is_empty() {
            lock(&self.learnt).append(&mut new);
        }
        read
    }

    /// The tokens learnt to be revoked since the last call, for their views to close.
    pub(super) fn take_learnt(&self) -> Vec<TokenId> {
        std::mem::take(&mut *lock(&self.learnt))
    }

    fn sync_issued(&self) -> Result<(), String> {
        let Some(dir) = &self.dir else { return Ok(()) };
        let Kept { list, file } = &mut *lock(&self.issued);
        file.sync(dir, |doc| {
            let theirs = IssuedTokens::from_json(doc, now_secs());
            theirs.is_some_and(|theirs| {
                list.merge(theirs, now_secs());
                true
            })
        })
    }

    /// Whether token `id` of `workspace` is known to be revoked.
    pub(super) fn is_revoked(&self, workspace: &str, id: &str) -> bool {
        lock(&self.revoked).list.contains(workspace, id, now_secs())
    }

    /// Revokes token `id` of `workspace` until `until`. The outer error: the list is full and
    /// nothing is revoked. The inner one: revoked here, but not written.
    pub(super) fn revoke(&self, workspace: &str, id: &str, until: u64) -> Result<Saved, String> {
        let (_folder, locked) = folder::lock(self.dir.as_deref(), LOCK_FILE);
        // a file that cannot be read is replaced by what this process knows
        let read = self.sync_revoked().and(self.sync_issued());
        let mut revoked = lock(&self.revoked);
        revoked.list.revoke(workspace, id, until, now_secs())?;
        let doc = revoked.list.to_json();
        let mut saved = match &self.dir {
            Some(dir) => revoked.file.save(dir, &doc).and(read).and(locked),
            None => Ok(()),
        };
        drop(revoked);
        let mut issued = lock(&self.issued);
        issued.list.remove(workspace, id);
        let doc = issued.list.to_json();
        if let Some(dir) = &self.dir {
            saved = saved.and(issued.file.save(dir, &doc));
        }
        Ok(saved)
    }

    /// Remembers a token just issued.
    pub(super) fn add(&self, workspace: &str, token: IssuedToken) -> Saved {
        let (_folder, locked) = folder::lock(self.dir.as_deref(), LOCK_FILE);
        let read = self.sync_issued();
        let mut issued = lock(&self.issued);
        issued.list.add(workspace, token, now_secs());
        let doc = issued.list.to_json();
        match &self.dir {
            Some(dir) => issued.file.save(dir, &doc).and(read).and(locked),
            None => Ok(()),
        }
    }

    /// The tokens of `workspace` that still hold, newest first, whichever replica issued them, and
    /// whether none was left out; an error when the other replicas' lists could not be read.
    pub(super) fn list(&self, workspace: &str) -> (Vec<IssuedToken>, bool, Saved) {
        let read = self.sync_revoked().and(self.sync_issued());
        let now = now_secs();
        let revoked = lock(&self.revoked);
        let issued = lock(&self.issued);
        let (tokens, complete) = issued.list.list(workspace, now);
        let tokens = tokens
            .into_iter()
            .filter(|t| !revoked.list.contains(workspace, &t.id, now))
            .cloned()
            .collect();
        (tokens, complete, read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(id: String) -> IssuedToken {
        IssuedToken {
            id,
            file: "a.pbip".into(),
            roles: Vec::new(),
            exports: Default::default(),
            expires: now_secs() + 600,
        }
    }

    /// Replicas that write at the same moment lose nothing of each other's.
    #[test]
    fn replicas_writing_at_once_keep_every_token() {
        let guard = crate::tempdir::TempDir::new("embed-lists");
        let dir = guard.to_path_buf();
        let replicas: Vec<EmbedLists> = (0..3).map(|_| EmbedLists::restore(Some(dir.clone())).0).collect();
        std::thread::scope(|s| {
            for (r, lists) in replicas.iter().enumerate() {
                s.spawn(move || {
                    for i in 0..8 {
                        lists.add("a", token(format!("i{r}-{i}"))).unwrap();
                        lists
                            .revoke("a", &format!("r{r}-{i}"), now_secs() + 600)
                            .unwrap()
                            .unwrap();
                    }
                });
            }
        });
        let (late, errors) = EmbedLists::restore(Some(dir.clone()));
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(late.list("a").0.len(), 24);
        for lists in replicas.iter().chain([&late]) {
            lists.sync_revoked().unwrap();
            for id in (0..3).flat_map(|r| (0..8).map(move |i| format!("r{r}-{i}"))) {
                assert!(lists.is_revoked("a", &id), "{id}");
            }
        }
        // what is known stays known when the file goes or breaks
        for broken in [Some("{"), None] {
            match broken {
                Some(text) => std::fs::write(dir.join("embed-revoked.json"), text).unwrap(),
                None => std::fs::remove_file(dir.join("embed-revoked.json")).unwrap(),
            }
            let _ = late.sync_revoked();
            assert!(late.is_revoked("a", "r0-0"));
        }
    }
}
