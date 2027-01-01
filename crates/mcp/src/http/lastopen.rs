//! The file each workspace had open, kept for the next run of the server (docs/dev/web-deployment.md, "Concurrency on one
//! workspace"): after a restart the workspace opens it again with its first request, as after an idle close, so that readers
//! do not wait for an editor to.
//!
//! Role: write session (server)
//!
//! One small file for each workspace, owner-only, in the private folder the operator gave: `workspace-open/` of
//! `--viewer-logins-dir`, else `.workspace-open/` of `--recovery-dir`; without either nothing is kept. It holds paths relative to the
//! workspace, which are looked at again as those of a `file.open`, and no other thing of the session.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use bicraft_engine::ServerConfig;
use serde_json::Value;

use super::ops::Reopen;

/// Largest file read, in bytes.
const MAX_FILE: u64 = 64 * 1024;
/// Files read at most when the server starts.
const MAX_FILES: usize = 10_000;

/// Age from which a file being written is what a server that was killed left: another server may share the folder.
const REMNANT: Duration = Duration::from_secs(60);

pub(super) struct LastOpen {
    dir: Option<PathBuf>,
    /// What the file of each workspace holds.
    kept: Mutex<HashMap<String, Value>>,
}

impl LastOpen {
    pub(super) fn new(logins_dir: Option<&Path>, recovery_dir: Option<&Path>) -> Self {
        let dir = logins_dir
            .map(|d| d.join("workspace-open"))
            .or_else(|| recovery_dir.map(|d| d.join(".workspace-open")));
        Self {
            dir,
            kept: Mutex::new(HashMap::new()),
        }
    }

    /// The files the workspaces under `root` had open when the server last ran; one that cannot be read is none.
    pub(super) fn restore(&self, root: &Path) -> HashMap<String, Reopen> {
        let mut out = HashMap::new();
        let entries = self.dir.as_ref().and_then(|d| std::fs::read_dir(d).ok());
        for f in entries.into_iter().flatten().flatten().take(MAX_FILES) {
            let path = f.path();
            if is_remnant(&f) {
                let _ = std::fs::remove_file(&path);
                continue;
            }
            let id = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".json"));
            let Some(id) = id.filter(|id| super::valid_workspace_id(id)) else {
                continue;
            };
            if f.metadata().map_or(true, |m| m.len() > MAX_FILE) {
                continue;
            }
            let params = std::fs::read(&path)
                .ok()
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
            let Some(params) = params else { continue };
            let spec = ServerConfig::new(root.join(id))
                .ok()
                .and_then(|cfg| Reopen::from_open_params(&cfg, &params).ok());
            if let Some(spec) = spec {
                out.insert(id.to_string(), spec);
                self.kept().insert(id.to_string(), params);
            }
        }
        out
    }

    fn kept(&self) -> std::sync::MutexGuard<'_, HashMap<String, Value>> {
        self.kept.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Workspace `id` has `open`: written when it is another than before. `Err`: why it could not be, told once for each file.
    pub(super) fn note(&self, id: &str, open: &Reopen) -> Result<(), String> {
        let Some(dir) = &self.dir else {
            return Ok(());
        };
        let params = open.params();
        if self.kept().get(id) == Some(&params) {
            return Ok(());
        }
        let bytes = params.to_string().into_bytes();
        self.kept().insert(id.to_string(), params);
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        bicraft_http::write_owner_only(&dir.join(format!("{id}.json")), &bytes).map_err(|e| e.to_string())
    }
}

/// Whether `f` is the temporary file of a write that never ended ([`bicraft_http::write_owner_only`]).
fn is_remnant(f: &std::fs::DirEntry) -> bool {
    let named = f.file_name().to_string_lossy().ends_with(".tmp");
    let written = f.metadata().and_then(|m| m.modified()).ok();
    named
        && written
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > REMNANT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_killed_server_was_writing_goes_at_the_next_start() {
        let dir = crate::tempdir::TempDir::new("last-open");
        let open = dir.join("workspace-open");
        std::fs::create_dir_all(&open).unwrap();
        let (old, new) = (open.join("a.json.1.tmp"), open.join("b.json.2.tmp"));
        for p in [&old, &new] {
            std::fs::write(p, "{").unwrap();
        }
        let hour = Duration::from_secs(3600);
        let f = std::fs::File::options().write(true).open(&old).unwrap();
        f.set_modified(std::time::SystemTime::now() - hour).unwrap();
        drop(f);
        assert!(LastOpen::new(Some(&dir), None).restore(&dir).is_empty());
        assert!(!old.exists() && new.exists());
    }
}
