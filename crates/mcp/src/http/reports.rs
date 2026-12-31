//! The reports a reader may open on a workspace, for the home of a phone (docs/dev/server-mode.md, "The
//! reports of a workspace"): their names, when their data was read, a small picture of the page each
//! opens on, and going from one to another in the page's own view.
//!
//! Role: list report (server)
//!
//! - **Who sees what.** A reader without model roles may read the workspace's files, so every report is
//!   listed at once. One held to model roles is told of a report only once it was opened under those
//!   roles and they hold there: until then, and for ever when they do not, nothing says it exists, neither
//!   the list nor the answer to its name ([`NO_REPORT`]). Embed tokens and editors have no list.
//! - **The picture** is drawn under the reader's own roles and language, from the report as its author
//!   saved it, and kept under them, whole ([`Asked`]): it is given to nobody held to others. A
//!   report whose page takes too long, or is too large ([`PICTURE_FILE`]), has none.
//! - **One report is looked at at a time**, on a session of its own that goes at once, so the copies
//!   readers read stay. A list answers within [`PATIENCE`] or so with what is known, and says when
//!   there is more to come.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, TryLockError};
use std::time::{Duration, Instant};

use bicraft_auth::Access;
use bicraft_engine::{Interactions, ServedRoles, ServerConfig, Session, SnapshotLimits};
use serde_json::{Value, json};

use super::State;
use super::ops::{Reopen, TEMP_DIR};
use super::readview::{Served, fingerprint};
use super::viewer::{Caller, build};

/// The answer to a report that is not there and to one the reader may not open: the same words.
pub(super) const NO_REPORT: &str = "no such report in this workspace";
/// The answer to a report the reader may open and whose file does not.
pub(super) const NOT_READ: &str = "the file of this report cannot be read";
/// Reports listed at most, the entries of the workspace looked at for them, and how deep.
const MAX_REPORTS: usize = 500;
const MAX_ENTRIES: usize = 20_000;
const MAX_DEPTH: usize = 16;
/// A list answers after this long with what it knows (one report may take longer).
const PATIENCE: Duration = Duration::from_millis(700);
/// How long the visuals of a picture may take, and the largest file one is drawn of.
const PICTURE_MS: u64 = 2_000;
const PICTURE_FILE: u64 = 256 << 20;
/// The width of a picture, in pixels.
const PICTURE_WIDTH: u32 = 640;
/// A report that did not open, or whose roles did not hold, is looked at again after this long.
const AGAIN: Duration = Duration::from_secs(600);
/// What is kept of the reports looked at, per workspace.
const MAX_LOOKS: usize = 2_000;
const MAX_LOOKS_BYTES: usize = 32 << 20;

/// Who a report was looked at for, whole, and in which state of its file.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Asked {
    path: String,
    fingerprint: u64,
    roles: Option<ServedRoles>,
    language: Option<String>,
}

/// What was seen of a report.
#[derive(Clone)]
struct Look {
    /// The reader may open it, and there is a report to show.
    shown: bool,
    /// When its rows were last read.
    refreshed: Option<String>,
    /// Its picture, with the name it is asked for by.
    picture: Option<(String, Arc<[u8]>)>,
    /// Not opened, or not under these roles: looked at again after this.
    until: Option<Instant>,
    used: u64,
}

/// The reports of a workspace looked at lately.
#[derive(Default)]
pub(super) struct Looks {
    kept: Mutex<(HashMap<Asked, Look>, u64)>,
}

impl Looks {
    fn get(&self, key: &Asked) -> Option<Look> {
        let mut g = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        let (map, tick) = &mut *g;
        *tick = tick.wrapping_add(1);
        let look = map
            .get_mut(key)
            .filter(|l| l.until.is_none_or(|t| Instant::now() < t))?;
        look.used = *tick;
        Some(look.clone())
    }

    fn keep(&self, key: Asked, mut look: Look) {
        let mut g = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        let (map, tick) = &mut *g;
        *tick = tick.wrapping_add(1);
        look.used = *tick;
        // what was seen of an older state of the file is over
        map.retain(|k, _| k.path != key.path || k.fingerprint == key.fingerprint);
        map.insert(key, look);
        let size = |l: &Look| l.picture.as_ref().map_or(0, |(_, p)| p.len());
        let mut bytes = map.values().map(size).fold(0usize, usize::saturating_add);
        while map.len() > MAX_LOOKS || bytes > MAX_LOOKS_BYTES {
            let oldest = map.iter().min_by_key(|(_, l)| l.used).map(|(k, _)| k.clone());
            let Some(gone) = oldest.and_then(|k| map.remove(&k)) else {
                break;
            };
            bytes = bytes.saturating_sub(size(&gone));
        }
    }
}

/// Whether `caller` has a list of reports: a reader of the server, not of a frame.
pub(super) fn offered(caller: &Caller) -> bool {
    caller.embed.is_none() && caller.access < Access::Editor
}

/// The reports of workspace folder `dir`, by path, and whether some were left out; `Err` when the folder
/// cannot be read. Links are not followed, nor the folders whose name starts with a dot.
fn files(dir: &Path) -> Result<(Vec<String>, bool), ()> {
    let mut found = Vec::new();
    let mut cut = false;
    let mut seen = 0usize;
    let mut stack = vec![(dir.to_path_buf(), String::new(), 0usize)];
    while let Some((folder, prefix, depth)) = stack.pop() {
        let entries = match std::fs::read_dir(&folder) {
            Ok(e) => e,
            Err(_) if depth > 0 => continue,
            Err(_) => return Err(()),
        };
        for entry in entries.flatten() {
            seen = seen.saturating_add(1);
            if seen > MAX_ENTRIES {
                return Ok((sorted(found), true));
            }
            let (Ok(kind), Some(name)) = (entry.file_type(), entry.file_name().to_str().map(str::to_string))
            else {
                continue;
            };
            let path = format!("{prefix}{name}");
            let lower = name.to_ascii_lowercase();
            let hidden = name.starts_with('.') || (depth == 0 && name.eq_ignore_ascii_case(TEMP_DIR));
            // (the folders of a project hold its parts)
            let part = [".report", ".semanticmodel", ".dataset"]
                .iter()
                .any(|e| lower.ends_with(e));
            if kind.is_dir() && !hidden && !part {
                if depth < MAX_DEPTH {
                    stack.push((entry.path(), format!("{path}/"), depth.saturating_add(1)));
                } else {
                    cut = true;
                }
            } else if kind.is_file() && !hidden && (lower.ends_with(".pbix") || lower.ends_with(".pbip")) {
                found.push(path);
            }
        }
    }
    let mut found = sorted(found);
    cut |= found.len() > MAX_REPORTS;
    found.truncate(MAX_REPORTS);
    Ok((found, cut))
}

fn sorted(mut all: Vec<String>) -> Vec<String> {
    all.sort_by_cached_key(|p| p.to_lowercase());
    all
}

/// The file `path` names, as every read of the workspace names it.
fn spec(dir: &Path, path: &str) -> Option<Reopen> {
    let cfg = ServerConfig::new(dir).ok()?;
    Reopen::from_open_params(&cfg, &json!({"path": path})).ok()
}

/// One request about the reports of a workspace.
pub(super) struct Reports<'a> {
    pub state: &'a State,
    pub looks: &'a Looks,
    pub caller: &'a Caller,
    pub id: &'a str,
    pub dir: &'a Path,
    /// The language its words are written in ([`super::readerlang`]).
    pub language: Option<String>,
    /// Whether the caller has left.
    pub left: &'a dyn Fn() -> bool,
}

impl Reports<'_> {
    /// The list: `{version, reports: [{id, name, folder, refreshed, picture, known}], more, truncated}`. With
    /// `names`, a report the caller may be told of is not looked at for the rest.
    pub fn list(&self, names: bool) -> Result<Value, String> {
        let (files, truncated) =
            files(self.dir).map_err(|()| "the reports of this workspace cannot be read".to_string())?;
        let names = names && self.caller.roles.is_none();
        let started = Instant::now();
        let mut more = false;
        let mut reports = Vec::with_capacity(files.len());
        for path in files {
            let Some(spec) = spec(self.dir, &path) else {
                continue;
            };
            let key = self.asked(&path, &spec);
            let known = self.looks.get(&key).or_else(|| {
                let time = !names && started.elapsed() < PATIENCE && !(self.left)();
                time.then(|| self.look(key, spec, false)).flatten()
            });
            more |= known.is_none() && !names;
            // under roles, nothing is said of a report before they were seen to hold
            if known.as_ref().map_or(self.caller.roles.is_some(), |l| !l.shown) {
                continue;
            }
            let (folder, file) = path.rsplit_once('/').unwrap_or(("", &path));
            let name = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
            reports.push(json!({
                "id": path,
                "name": name,
                "folder": folder,
                "refreshed": known.as_ref().and_then(|l| l.refreshed.clone()),
                "picture": known.as_ref().and_then(|l| Some(l.picture.as_ref()?.0.clone())),
                "known": known.is_some(),
            }));
        }
        Ok(json!({"version": 1, "reports": reports, "more": more, "truncated": truncated}))
    }

    /// The file of report `path`, when the caller may open it.
    pub fn open(&self, path: &str) -> Option<Reopen> {
        let (files, _) = files(self.dir).ok()?;
        let path = files.iter().find(|f| *f == path)?;
        let spec = spec(self.dir, path)?;
        if self.caller.roles.is_some() {
            let key = self.asked(path, &spec);
            let known = self.looks.get(&key);
            known
                .or_else(|| self.look(key, spec.clone(), true))
                .filter(|l| l.shown)?;
        }
        Some(spec)
    }

    /// The picture named `name`, when it was drawn for the caller's roles.
    pub fn picture(&self, name: &str) -> Option<Arc<[u8]>> {
        let g = self.looks.kept.lock().unwrap_or_else(|e| e.into_inner());
        g.0.iter().find_map(|(k, l)| {
            let (n, png) = l.picture.as_ref()?;
            (n == name && k.roles == self.caller.roles).then(|| Arc::clone(png))
        })
    }

    fn asked(&self, path: &str, spec: &Reopen) -> Asked {
        Asked {
            path: path.to_string(),
            fingerprint: fingerprint(self.dir, spec),
            roles: self.caller.roles.clone(),
            language: self.language.clone(),
        }
    }

    /// Opens the report for the caller, and keeps what was seen; `None` when another one is being
    /// looked at (unless `wait`), the server's memory is short or the caller left.
    fn look(&self, key: Asked, spec: Reopen, wait: bool) -> Option<Look> {
        let _one = match self.state.looking.try_lock() {
            Ok(g) => g,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            Err(TryLockError::WouldBlock) if wait => {
                self.state.looking.lock().unwrap_or_else(|e| e.into_inner())
            }
            Err(TryLockError::WouldBlock) => return None,
        };
        // (the one before may have looked at it for the same roles)
        if let Some(l) = self.looks.get(&key) {
            return Some(l);
        }
        if super::viewer::memory_left(self.state).is_err() {
            return None;
        }
        let look = self.see(spec);
        if (self.left)() {
            return None;
        }
        self.looks.keep(key, look.clone());
        Some(look)
    }

    fn see(&self, spec: Reopen) -> Look {
        let roles = self.caller.roles.as_ref();
        let mut look = Look {
            // (one that does not open says so when it is asked for; under roles nothing is said)
            shown: roles.is_none(),
            refreshed: None,
            picture: None,
            until: Instant::now().checked_add(AGAIN),
            used: 0,
        };
        let size = std::fs::metadata(self.dir.join(spec.path())).map_or(u64::MAX, |m| m.len());
        let Ok(mut s) = self.state.session(self.dir) else {
            return look;
        };
        if spec.apply_result(&mut s).is_err() {
            return look;
        }
        let pages = s.report.as_ref().map_or(0, |r| r.pages.len());
        look.shown = pages > 0 && (roles.is_none() || s.roles_refused().is_none());
        if look.shown {
            look.until = None;
            look.refreshed = s.data_read_at();
            if size <= PICTURE_FILE {
                look.picture = self.draw(&s);
            }
        }
        look
    }

    /// The page the report opens on, small; `None` when it is not whole in time.
    fn draw(&self, s: &Session) -> Option<(String, Arc<[u8]>)> {
        let limits = SnapshotLimits {
            shown_page_only: true,
            validate: false,
            data_budget_ms: PICTURE_MS,
            ..SnapshotLimits::default()
        };
        let roles = self.caller.roles.as_ref();
        let ix = Interactions::default();
        let built = build(
            self.id,
            s,
            &ix,
            &Served::Copy,
            false,
            self.state,
            true,
            roles,
            &limits,
            None,
        );
        let pages = built.snap.pointer("/report/pages")?.as_array()?;
        let active = built.snap.pointer("/report/active_page").and_then(Value::as_str);
        let page = pages
            .iter()
            .position(|p| active.is_some() && p.get("name").and_then(Value::as_str) == active)
            .unwrap_or(0);
        if bicraft_engine::watch::visuals_waiting(&built.snap).0 > 0 {
            return None;
        }
        let assets = built.images();
        let png = bicraft_view::page_picture(&built.snap, &assets, page, PICTURE_WIDTH)?;
        let name = bicraft_auth::tokens::random_hex(16).ok()?;
        Some((name, Arc::from(png)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_that_cannot_be_read_is_not_an_empty_one() {
        assert_eq!(files(Path::new("no such folder of reports")), Err(()));
    }
}
