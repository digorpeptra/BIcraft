//! The viewer's browser logins kept across restarts (`--viewer-logins-dir`; docs/auth.md, "The
//! viewer in a browser"). Off by default: logins then live in memory only.
//!
//! Role: write session token (server)
//!
//! One file, `viewer-logins.json` in the configured folder, written owner-only
//! ([`bicraft_http::write_owner_only`]: mode 0600 on Unix, one owner entry on Windows). It holds,
//! per login, the SHA-256 of the cookie value (never the value: the file cannot be replayed as a
//! cookie), the workspace, the identity, the SHA-256 of the API token the login was made with
//! (`credential`, for a token identity: the login ends when that token is removed or replaced)
//! and the two deadlines as Unix seconds. Logins whose
//! deadline passed are dropped on load; an unreadable or malformed file starts with no login
//! (the server logs why) rather than refusing to start.
//!
//! The same folder keeps `embed-revoked.json`, the ids of the embed tokens an owner revoked
//! (docs/embedding.md, "Revoking a token"), each until its token's expiry
//! ([`bicraft_auth::embed::RevokedIds`]): written owner-only at each revocation, read at start.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bicraft_auth::Identity;
use bicraft_auth::b64;
use serde_json::{Value, json};

/// The file's name in the folder.
pub(super) const FILE: &str = "viewer-logins.json";
/// Largest file read (bytes).
const MAX_FILE: u64 = 16 * 1024 * 1024;

/// One browser login (its key, the SHA-256 of the cookie value, is kept beside it).
pub(super) struct Login {
    pub(super) identity: Identity,
    pub(super) workspace: String,
    /// The SHA-256 of the API token a token identity logged in with ([`bicraft_auth::Authenticator::token`]).
    pub(super) credential: Option<[u8; 32]>,
    pub(super) expires: Instant,
    pub(super) idle_until: Instant,
}

fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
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

/// The logins of the folder's file still valid now, at most `max`. A missing file is no login;
/// a broken one is an error (the caller starts with none).
pub(super) fn load(dir: &Path, max: usize) -> Result<Vec<([u8; 32], Login)>, String> {
    let file = path(dir);
    let meta = match std::fs::metadata(&file) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    if meta.len() > MAX_FILE {
        return Err(format!("{}: larger than 16 MiB", file.display()));
    }
    let bytes = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let doc: Value = serde_json::from_slice(&bytes).map_err(|_| format!("{}: not JSON", file.display()))?;
    let list = doc
        .get("logins")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{}: no `logins` list", file.display()))?;
    let (now, unix) = (Instant::now(), unix_now());
    let mut out = Vec::new();
    for l in list.iter().take(max) {
        let entry = || -> Option<([u8; 32], Login)> {
            let key: [u8; 32] = b64::unhex(l.get("sha256")?.as_str()?)?.try_into().ok()?;
            let workspace = l.get("workspace")?.as_str()?;
            if !super::valid_workspace_id(workspace) {
                return None;
            }
            Some((
                key,
                Login {
                    identity: Identity::from_json(l.get("identity")?)?,
                    workspace: workspace.to_string(),
                    credential: match l.get("credential") {
                        None | Some(Value::Null) => None,
                        Some(c) => Some(b64::unhex(c.as_str()?)?.try_into().ok()?),
                    },
                    expires: from_unix(l.get("expires")?.as_u64()?, now, unix)?,
                    idle_until: from_unix(l.get("idle_until")?.as_u64()?, now, unix)?,
                },
            ))
        };
        // an expired or unreadable entry is dropped, the others kept
        if let Some(s) = entry() {
            out.push(s);
        }
    }
    Ok(out)
}

/// The revoked embed tokens' file in the folder.
const REVOKED_FILE: &str = "embed-revoked.json";

/// The revoked embed token ids kept in `dir`, the expired ones dropped. A missing file is none; a
/// broken one is an error (the caller starts with none).
pub(super) fn load_revoked(dir: &Path) -> Result<bicraft_auth::embed::RevokedIds, String> {
    let file = dir.join(REVOKED_FILE);
    let meta = match std::fs::metadata(&file) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Default::default()),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    if meta.len() > MAX_FILE {
        return Err(format!("{}: larger than 16 MiB", file.display()));
    }
    let bytes = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let doc: Value = serde_json::from_slice(&bytes).map_err(|_| format!("{}: not JSON", file.display()))?;
    bicraft_auth::embed::RevokedIds::from_json(&doc, unix_now())
        .ok_or_else(|| format!("{}: no `revoked` list", file.display()))
}

/// Writes the revoked embed token ids (owner-only, replacing the file).
pub(super) fn save_revoked(dir: &Path, revoked: &bicraft_auth::embed::RevokedIds) -> Result<(), String> {
    let file = dir.join(REVOKED_FILE);
    bicraft_http::write_owner_only(&file, revoked.to_json().to_string().as_bytes())
        .map_err(|e| format!("{}: {e}", file.display()))
}

/// Writes the logins (owner-only, replacing the file).
pub(super) fn save<'a>(
    dir: &Path,
    logins: impl Iterator<Item = (&'a [u8; 32], &'a Login)>,
) -> Result<(), String> {
    let (now, unix) = (Instant::now(), unix_now());
    let list: Vec<Value> = logins
        .map(|(key, s)| {
            json!({
                "sha256": b64::hex(key),
                "workspace": s.workspace,
                "identity": s.identity.to_json(),
                "credential": s.credential.as_ref().map(|c| b64::hex(c)),
                "expires": to_unix(s.expires, now, unix),
                "idle_until": to_unix(s.idle_until, now, unix),
            })
        })
        .collect();
    let text = json!({"version": 1, "logins": list}).to_string();
    let file = path(dir);
    bicraft_http::write_owner_only(&file, text.as_bytes()).map_err(|e| format!("{}: {e}", file.display()))
}
