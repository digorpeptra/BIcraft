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

use bicraft_engine::ServerConfig;
use serde_json::Value;

use super::ops::Reopen;

/// Largest file read, in bytes.
const MAX_FILE: u64 = 64 * 1024;
/// Files read at most when the server starts.
const MAX_FILES: usize = 10_000;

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
