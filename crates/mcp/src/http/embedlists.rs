//! The embed tokens a server revoked and issued (docs/server/embedding.md, "Revoking a token", "The owner's
//! screen"), shared by the replicas that have one `--viewer-logins-dir`.
//!
//! Role: merge session token (server)
//!
//! Without the folder the lists live in this process. With it, `embed-revoked.json` holds the ids
//! revoked, each until its token's expiry ([`RevokedIds`]), and `embed-issued.json` what the owner's
//! screen shows of the tokens issued ([`IssuedTokens`], never a token). Both are written owner-only.
//!
//! A change takes the folder's lock (`embed-lists.lock`), reads what the other replicas wrote, adds
//! its own and replaces the file. A read compares the file with the one last read: its bytes, since
//! a time and a length can stay the same on a shared volume. What this process learnt is never
//! forgotten for a file that no longer says it, so a replica that cannot read the folder still
//! refuses every token it knows to be revoked.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use bicraft_auth::embed::{IssuedToken, IssuedTokens, RevokedIds, now_secs};
use serde_json::Value;

const REVOKED_FILE: &str = "embed-revoked.json";
const ISSUED_FILE: &str = "embed-issued.json";
const LOCK_FILE: &str = "embed-lists.lock";
/// Largest file read (bytes).
const MAX_FILE: u64 = 16 * 1024 * 1024;
/// Longest wait for the other replicas' changes.
/// (The test writes 48 times in turn, each a process on Windows: on a loaded machine past 5 s.)
const LOCK_WAIT: Duration = Duration::from_secs(if cfg!(test) { 60 } else { 5 });

/// A token's workspace and id.
pub(super) type TokenId = (String, String);

pub(super) struct EmbedLists {
    dir: Option<PathBuf>,
    revoked: Mutex<Kept<RevokedIds>>,
    issued: Mutex<Kept<IssuedTokens>>,
    /// Tokens other replicas revoked whose views here are still to close.
    learnt: Mutex<Vec<TokenId>>,
}

#[derive(Default)]
struct Kept<T> {
    list: T,
    /// The file's bytes when it was last read or written.
    seen: Vec<u8>,
}

/// A change made here that may not have reached the folder: the reason.
type Saved = Result<(), String>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The bytes of `dir/name`; none when there is no such file.
fn read(dir: &Path, name: &str) -> Result<Vec<u8>, String> {
    let file = dir.join(name);
    let failed = |e: std::io::Error| format!("{}: {e}", file.display());
    match std::fs::metadata(&file) {
        Ok(m) if m.len() > MAX_FILE => return Err(format!("{}: larger than 16 MiB", file.display())),
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(failed(e)),
    }
    std::fs::read(&file).map_err(failed)
}

/// The folder's lock, held until the file is dropped. An error when the file system has no locks or
/// another replica keeps it too long: the change is then made without it, and that is told.
fn lock_folder(dir: &Path) -> Result<File, String> {
    let failed = |e: std::io::Error| format!("{}: {e}", dir.join(LOCK_FILE).display());
    std::fs::create_dir_all(dir).map_err(failed)?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(LOCK_FILE))
        .map_err(failed)?;
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(std::fs::TryLockError::WouldBlock) if start.elapsed() < LOCK_WAIT => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(failed(e.into())),
        }
    }
}

impl<T> Kept<T> {
    /// Reads `dir/name` when it changed and hands it to `merge` with this process's list.
    fn sync(
        &mut self,
        dir: &Path,
        name: &str,
        parse: fn(&Value, u64) -> Option<T>,
        merge: impl FnOnce(&mut T, T),
    ) -> Result<(), String> {
        let bytes = read(dir, name)?;
        if bytes == self.seen {
            return Ok(());
        }
        let list = (!bytes.is_empty())
            .then(|| {
                let doc = serde_json::from_slice(&bytes).ok()?;
                parse(&doc, now_secs())
            })
            .flatten();
        // a broken file is told once, not at every look
        let broken = list.is_none() && !bytes.is_empty();
        self.seen = bytes;
        if let Some(list) = list {
            merge(&mut self.list, list);
        }
        if broken {
            return Err(format!(
                "{}: not a list of embed tokens",
                dir.join(name).display()
            ));
        }
        Ok(())
    }

    fn save(&mut self, dir: &Path, name: &str, doc: &Value) -> Saved {
        let file = dir.join(name);
        let bytes = doc.to_string().into_bytes();
        bicraft_http::write_owner_only(&file, &bytes).map_err(|e| format!("{}: {e}", file.display()))?;
        self.seen = bytes;
        Ok(())
    }
}

impl EmbedLists {
    /// The lists kept in `dir`, and why one could not be read (it then starts empty).
    pub(super) fn restore(dir: Option<PathBuf>) -> (Self, Vec<String>) {
        let lists = Self {
            dir,
            revoked: Mutex::default(),
            issued: Mutex::default(),
            learnt: Mutex::default(),
        };
        let errors = [lists.sync_revoked().err(), lists.sync_issued().err()];
        // no view is open yet
        lists.take_learnt();
        (lists, errors.into_iter().flatten().collect())
    }

    /// Whether the lists are in a folder other replicas may write to.
    pub(super) fn shared(&self) -> bool {
        self.dir.is_some()
    }

    /// Takes in what other replicas revoked; [`Self::take_learnt`] then names the tokens this
    /// process did not know of.
    pub(super) fn sync_revoked(&self) -> Result<(), String> {
        let Some(dir) = &self.dir else { return Ok(()) };
        let mut new = Vec::new();
        let read = lock(&self.revoked).sync(dir, REVOKED_FILE, RevokedIds::from_json, |mine, theirs| {
            new = mine.merge(&theirs, now_secs());
        });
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
        lock(&self.issued).sync(dir, ISSUED_FILE, IssuedTokens::from_json, |mine, theirs| {
            mine.merge(theirs, now_secs());
        })
    }

    /// Whether token `id` of `workspace` is known to be revoked.
    pub(super) fn is_revoked(&self, workspace: &str, id: &str) -> bool {
        lock(&self.revoked).list.contains(workspace, id, now_secs())
    }

    /// Revokes token `id` of `workspace` until `until`. The outer error: the list is full and
    /// nothing is revoked. The inner one: revoked here, but not written.
    pub(super) fn revoke(&self, workspace: &str, id: &str, until: u64) -> Result<Saved, String> {
        let (_folder, locked) = self.lock_folder();
        // a file that cannot be read is replaced by what this process knows
        let read = self.sync_revoked().and(self.sync_issued());
        let mut revoked = lock(&self.revoked);
        revoked.list.revoke(workspace, id, until, now_secs())?;
        let doc = revoked.list.to_json();
        let mut saved = match &self.dir {
            Some(dir) => revoked.save(dir, REVOKED_FILE, &doc).and(read).and(locked),
            None => Ok(()),
        };
        drop(revoked);
        let mut issued = lock(&self.issued);
        issued.list.remove(workspace, id);
        let doc = issued.list.to_json();
        if let Some(dir) = &self.dir {
            saved = saved.and(issued.save(dir, ISSUED_FILE, &doc));
        }
        Ok(saved)
    }

    fn lock_folder(&self) -> (Option<File>, Saved) {
        match self.dir.as_deref().map(lock_folder) {
            None => (None, Ok(())),
            Some(Ok(file)) => (Some(file), Ok(())),
            Some(Err(e)) => (None, Err(e)),
        }
    }

    /// Remembers a token just issued.
    pub(super) fn add(&self, workspace: &str, token: IssuedToken) -> Saved {
        let (_folder, locked) = self.lock_folder();
        let read = self.sync_issued();
        let mut issued = lock(&self.issued);
        issued.list.add(workspace, token, now_secs());
        let doc = issued.list.to_json();
        match &self.dir {
            Some(dir) => issued.save(dir, ISSUED_FILE, &doc).and(read).and(locked),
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
                Some(text) => std::fs::write(dir.join(REVOKED_FILE), text).unwrap(),
                None => std::fs::remove_file(dir.join(REVOKED_FILE)).unwrap(),
            }
            let _ = late.sync_revoked();
            assert!(late.is_revoked("a", "r0-0"));
        }
    }
}
