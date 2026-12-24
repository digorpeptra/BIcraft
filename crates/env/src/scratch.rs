//! Temporary folders of the app, the command line and the server: one folder per use, open to its
//! owner only, removed when its guard goes, and what a process that was killed left behind removed
//! by a later one.
//!
//! Role: remove folder

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A folder left behind is removed once it has not changed for this long: well past the longest
/// use (a script runs half an hour at most), so a folder another process still uses stays.
const LEFT_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

/// A folder of its own under the system's temporary folder, removed with what it holds when
/// dropped, on success, on an error and on a caught panic alike.
#[derive(Debug)]
pub struct Scratch(PathBuf);

impl Scratch {
    /// Creates `bicraft-<kind>-<pid>-<nanoseconds>-<n>`, for its owner only (on Unix; on Windows
    /// it inherits the access of the user's temporary folder). The first of each `kind` in a
    /// process removes the folders of that kind that ended processes left ([`remove_left`]).
    pub fn new(kind: &str) -> io::Result<Scratch> {
        static N: AtomicU64 = AtomicU64::new(0);
        static SWEPT: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let base = std::env::temp_dir();
        let first = {
            let mut swept = SWEPT.lock().unwrap_or_else(|e| e.into_inner());
            let first = !swept.iter().any(|k| k == kind);
            if first {
                swept.push(kind.to_string());
            }
            first
        };
        if first {
            remove_left(&base, kind, SystemTime::now());
        }
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let mut last = io::Error::from(io::ErrorKind::AlreadyExists);
        for _ in 0..16 {
            let n = N.fetch_add(1, Ordering::Relaxed);
            let dir = base.join(format!("bicraft-{kind}-{}-{nanos}-{n}", std::process::id()));
            // never a folder that was already there: this one is ours to remove
            match owner_only().create(&dir) {
                Ok(()) => return Ok(Scratch(dir)),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// The folder.
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl std::ops::Deref for Scratch {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // a few tries: on Windows a file a child process just closed can stay locked briefly
        for wait in [25, 50, 75, 0] {
            // links inside are removed, not followed
            if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(wait));
        }
    }
}

fn owner_only() -> std::fs::DirBuilder {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        let mut b = std::fs::DirBuilder::new();
        b.mode(0o700);
        b
    }
    #[cfg(not(unix))]
    std::fs::DirBuilder::new()
}

/// Whether `name` is one [`Scratch::new`] gives for `kind`: the prefix, then numbers only (two
/// in the folders `bicraft-cli diff --git` made up to 0.13).
fn is_ours(name: &str, kind: &str) -> bool {
    let Some(rest) = name
        .strip_prefix("bicraft-")
        .and_then(|r| r.strip_prefix(kind))
        .and_then(|r| r.strip_prefix('-'))
    else {
        return false;
    };
    let numbers = rest.split('-');
    let count = numbers.clone().count();
    (2..=3).contains(&count)
        && numbers
            .into_iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Removes from `base` the folders of `kind` unchanged for [`LEFT_AFTER`] at `now`: a process
/// killed before its guard ran left them. Links and files are left alone, and so is any other name.
fn remove_left(base: &Path, kind: &str, now: SystemTime) {
    let Ok(entries) = std::fs::read_dir(base) else {
        return;
    };
    for e in entries.flatten() {
        if !e.file_name().to_str().is_some_and(|n| is_ours(n, kind)) {
            continue;
        }
        // the entry itself, not what a link points to
        let Ok(meta) = e.metadata() else { continue };
        let old = meta
            .modified()
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age >= LEFT_AFTER);
        if meta.is_dir() && old {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

#[cfg(test)]
#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scratch_folder_goes_with_its_guard_also_on_a_panic() {
        let s = Scratch::new("env-test").unwrap();
        let dir = s.path().to_path_buf();
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        std::fs::write(dir.join("a/b/f"), "x").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "open to others: {mode:o}");
        }
        drop(s);
        assert!(!dir.exists());

        let seen = Mutex::new(PathBuf::new());
        let r = std::panic::catch_unwind(|| {
            let s = Scratch::new("env-test").unwrap();
            *seen.lock().unwrap() = s.path().to_path_buf();
            assert!(!s.path().is_dir(), "a panic with the folder there");
        });
        assert!(r.is_err());
        let dir = seen.into_inner().unwrap_or_else(|e| e.into_inner());
        assert!(dir.is_absolute() && !dir.exists());
    }

    #[test]
    fn only_old_folders_of_the_same_kind_are_removed() {
        let base = tempdir::TempDir::new("env-left");
        let dirs = [
            "bicraft-script-12-345-6",
            "bicraft-script-12-345",
            "bicraft-script-mine-12-345",
            "bicraft-script-12",
            "bicraft-diff-12-345-6",
            "my-bicraft-script-12-345-6",
        ];
        for d in dirs {
            std::fs::create_dir_all(base.join(d).join("in")).unwrap();
        }
        std::fs::write(base.join("bicraft-script-1-2-3"), "a file").unwrap();
        let there = |n: &str| base.join(n).symlink_metadata().is_ok();
        #[cfg(unix)]
        std::os::unix::fs::symlink(base.join(dirs[3]), base.join("bicraft-script-7-8-9")).unwrap();

        // of today: another process may still use them
        remove_left(&base, "script", SystemTime::now());
        assert!(dirs.iter().all(|d| there(d)));

        remove_left(&base, "script", SystemTime::now() + LEFT_AFTER * 2);
        let left: Vec<bool> = dirs.iter().map(|d| there(d)).collect();
        assert_eq!(left, [false, false, true, true, true, true]);
        assert!(there("bicraft-script-1-2-3"));
        #[cfg(unix)]
        assert!(there("bicraft-script-7-8-9") && base.join(dirs[3]).join("in").is_dir());
    }
}
