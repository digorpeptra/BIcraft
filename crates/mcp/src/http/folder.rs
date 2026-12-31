//! The files of `--viewer-logins-dir` that the replicas of a server share: one JSON document each,
//! read again when another replica wrote it, changed under a lock and replaced whole.
//!
//! Role: merge json session (server)

use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::Value;

/// Largest file read (bytes).
const MAX_FILE: u64 = 16 * 1024 * 1024;
/// Longest wait for the other replicas' changes.
/// (The test writes 48 times in turn, each a process on Windows: on a loaded machine past 5 s.)
const LOCK_WAIT: Duration = Duration::from_secs(if cfg!(test) { 60 } else { 5 });

/// A change made here that may not have reached the folder: the reason.
pub(super) type Saved = Result<(), String>;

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

/// The lock `name` of the folder, held until the file is dropped. An error when the file system has
/// no locks or another replica keeps it too long: the change is then made without it, and that is
/// told.
pub(super) fn lock(dir: Option<&Path>, name: &str) -> (Option<File>, Saved) {
    match dir.map(|d| take_lock(&d.join(name))) {
        None => (None, Ok(())),
        Some(Ok(file)) => (Some(file), Ok(())),
        Some(Err(e)) => (None, Err(e)),
    }
}

fn take_lock(path: &PathBuf) -> Result<File, String> {
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(failed)?;
    }
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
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

/// One file of the folder. A read compares it with the one last read: its bytes, since a time and a
/// length can stay the same on a shared volume.
pub(super) struct Shared {
    name: &'static str,
    /// What it holds, for the message when it holds something else.
    what: &'static str,
    /// The file's bytes when it was last read or written.
    seen: Vec<u8>,
}

impl Shared {
    pub(super) const fn new(name: &'static str, what: &'static str) -> Self {
        Self {
            name,
            what,
            seen: Vec::new(),
        }
    }

    /// Hands the document to `take` when the file changed since the last look; `take` says whether it
    /// is one of ours. A broken file is told once, not at every look.
    pub(super) fn sync(&mut self, dir: &Path, take: impl FnOnce(&Value) -> bool) -> Saved {
        let bytes = read(dir, self.name)?;
        if bytes == self.seen {
            return Ok(());
        }
        let ours = bytes.is_empty() || serde_json::from_slice(&bytes).is_ok_and(|doc| take(&doc));
        self.seen = bytes;
        if ours {
            Ok(())
        } else {
            Err(format!(
                "{}: not a list of {}",
                dir.join(self.name).display(),
                self.what
            ))
        }
    }

    /// Replaces the file (owner-only).
    pub(super) fn save(&mut self, dir: &Path, doc: &Value) -> Saved {
        let file = dir.join(self.name);
        let bytes = doc.to_string().into_bytes();
        bicraft_http::write_owner_only(&file, &bytes).map_err(|e| format!("{}: {e}", file.display()))?;
        self.seen = bytes;
        Ok(())
    }
}
