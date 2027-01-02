//! Auto-recovery: a journal of the commands applied since the last save (`docs/dev/recovery.md`).
//!
//! **Off by default.** A host turns it on with [`Session::set_recovery`] and a per-user folder
//! ([`RecoveryConfig::default_dir`]: `%LOCALAPPDATA%\bicraft\recovery` on Windows,
//! `~/Library/Application Support/BIcraft/recovery` on macOS, `$XDG_STATE_HOME/bicraft/recovery`
//! elsewhere; `bicraft-cli serve` uses its own `--recovery-dir`).
//! The journal is never written next to the user's file.
//!
//! **The journal.** Every successful command that edits the open file and whose registry row
//! says [`Replay::Exact`] appends one JSON line `{seq, at_ms, rev, cmd, params, guids}` (the
//! GUIDs the command generated, so a replay gives the same lineage tags and names). An atomic
//! batch is one line (`batch`), written when it commits. Lines are written with one `write` each
//! and synced to disk every [`RecoveryConfig::sync_every`] lines or
//! [`RecoveryConfig::sync_interval`], whichever comes first. The first line is a header with the
//! file's path and its identity at open or last save (size and modification time; for a PBIP
//! project, a hash of the names, sizes and times of its item files, `.pbi` left out).
//!
//! **Recovery copies.** A command with external inputs ([`Replay::Copy`]: imports, refresh, a
//! theme file), an undo or redo that goes back past the journal's start, and a journal past
//! [`RecoveryConfig::max_bytes`] write a full copy of the session's model and report instead
//! (`<journal>.<n>.copy.json`, the session's own JSON form) and restart the journal after it. The
//! journal never grows beyond its cap.
//!
//! **Lifetime.** A save deletes the journal (the file holds the edits); so does a session whose
//! edits are all undone (clean again), [`Session::recovery_close`] and `recovery.discard`. A
//! crash, a dropped session or opening another file over unsaved edits leaves it: the next
//! `file.open` of that file offers it (`recovery.list`, the snapshot's `recovery.offers`), and
//! `recovery.apply` replays it through [`Session::execute`], stopping at the first failure.
//! A live session holds an exclusive lock on its journal, so another session never offers it;
//! a holder file next to it (`<journal>.owner.json`) names that instance (process id and start),
//! so a listing says where the edits are (`recovery.list`'s `held`). Once that session is gone its edits are
//! offered here too, without opening the file again ([`Session::recovery_look_again`]).
//!
//! **Data sources.** The header and `data` lines keep where the session reads its tables' data
//! from (`data_root`, a PBIP project's explicit `cache_abf`); a recovered session gets them back.
//!
//! **Privacy.** Parameters are the user's own DAX, M, names and values. They stay in the recovery
//! folder on the user's machine (or the server's); BIcraft never logs or sends them elsewhere.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_env::files::{Replacement, TMP_SUFFIX};
use bicraft_model::SemanticModel;
use bicraft_report::Report;
use bicraft_scan::pool::Once as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::params::{allow, opt_bool, opt_str};
use crate::{Session, Source, find_command, now_ms};

/// How a command is journaled: every row of [`crate::COMMANDS`] says it, next to its `server`
/// policy, so a new command has to decide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Replay {
    /// Its parameters (and the GUIDs it generates) are enough to run it again with the same
    /// result: journaled as one line.
    Exact,
    /// It reads outside inputs (a file, a CSV, the network): a full recovery copy is written
    /// after it instead of a line.
    Copy,
    /// It does not edit the open file (read-only commands, view settings, caches, exports):
    /// not journaled.
    Skip,
    /// It changes the journal's base: opens, saves or replaces the file, or manages recovery
    /// itself.
    Base,
}

impl Replay {
    pub fn name(self) -> &'static str {
        match self {
            Replay::Exact => "exact",
            Replay::Copy => "copy",
            Replay::Skip => "skip",
            Replay::Base => "base",
        }
    }
}

/// Journal format version (the header's `bicraft_recovery`).
pub const JOURNAL_VERSION: u64 = 1;
/// Default cap of a journal file before a recovery copy replaces it.
pub const DEFAULT_MAX_JOURNAL_BYTES: u64 = 4 << 20;
/// Default number of lines written between two syncs to disk.
pub const DEFAULT_SYNC_EVERY: u32 = 256;
/// Default longest time between a line and its sync to disk.
pub const DEFAULT_SYNC_INTERVAL: Duration = Duration::from_secs(1);
/// Environment variable naming the recovery folder (overrides the per-user default).
pub const RECOVERY_DIR_ENV: &str = "BICRAFT_RECOVERY_DIR";

/// Largest journal read back.
const MAX_READ_BYTES: u64 = 256 << 20;
/// Largest recovery copy read back.
const MAX_COPY_BYTES: u64 = 4 << 30;
/// Most journal files a listing looks at.
const MAX_LISTED: usize = 1000;
/// Most files hashed for a project's identity, and the deepest folder walked.
const MAX_WALK: usize = 200_000;
const MAX_DEPTH: usize = 32;
/// Most steps replayed from one journal.
const MAX_STEPS: usize = 1_000_000;
const JOURNAL_EXT: &str = ".jsonl";
const COPY_EXT: &str = ".copy.json";
/// The holder of a live journal: `<journal>.owner.json`, written when the journal is opened and
/// removed when its session closes it (a crash leaves it, with the journal unlocked).
const OWNER_EXT: &str = ".owner.json";
/// Largest holder file read.
const MAX_OWNER_BYTES: u64 = 64 << 10;

/// Where and how a session journals ([`Session::set_recovery`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryConfig {
    /// The recovery folder (created on the first journal line).
    pub dir: PathBuf,
    /// Whose journals these are (a server's user); listings show only the same owner's.
    pub owner: Option<String>,
    /// Cap of a journal file: past it, a recovery copy replaces the lines.
    pub max_bytes: u64,
    /// Lines between two syncs to disk.
    pub sync_every: u32,
    /// Longest time a line waits for its sync.
    pub sync_interval: Duration,
}

impl RecoveryConfig {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            owner: None,
            max_bytes: DEFAULT_MAX_JOURNAL_BYTES,
            sync_every: DEFAULT_SYNC_EVERY,
            sync_interval: DEFAULT_SYNC_INTERVAL,
        }
    }

    pub fn with_owner(mut self, owner: Option<String>) -> Self {
        self.owner = owner;
        self
    }

    /// The owner as a hash of `identity` (a server's user key): journals never hold the user's
    /// name or id.
    pub fn with_owner_of(mut self, identity: &str) -> Self {
        self.owner = Some(identity_key(identity));
        self
    }

    pub fn with_max_bytes(mut self, max: u64) -> Self {
        self.max_bytes = max;
        self
    }

    /// The per-user recovery folder: `BICRAFT_RECOVERY_DIR` when set, else `data/state/recovery`
    /// next to the executable in portable mode ([`bicraft_env::Placement`]), else
    /// `%LOCALAPPDATA%\bicraft\recovery` on Windows, `~/Library/Application Support/BIcraft/recovery`
    /// on macOS, `$XDG_STATE_HOME/bicraft/recovery` (else `~/.local/state/bicraft/recovery`)
    /// elsewhere. `None` when none of them is known.
    pub fn default_dir() -> Option<PathBuf> {
        bicraft_env::app_subdir(bicraft_env::Folder::State, "recovery", RECOVERY_DIR_ENV)
    }
}

// --- GUID tape ------------------------------------------------------------------------------

#[derive(Default)]
struct Tape {
    /// GUIDs to hand out first (a replay).
    play: VecDeque<String>,
    /// GUIDs handed out while a journaled command runs.
    record: Option<Vec<String>>,
}

thread_local! {
    static TAPE: RefCell<Tape> = RefCell::new(Tape::default());
}

/// A new GUID: the next recorded one during a replay, else `fresh()`; recorded while a journaled
/// command runs (`edit::new_guid`).
pub(crate) fn taped_guid(fresh: impl FnOnce() -> String) -> String {
    let played = TAPE.with(|t| t.borrow_mut().play.pop_front());
    let g = played.unwrap_or_else(fresh);
    TAPE.with(|t| {
        if let Some(r) = t.borrow_mut().record.as_mut()
            && r.len() < 1_000_000
        {
            r.push(g.clone());
        }
    });
    g
}

fn tape_record_start() -> Option<Vec<String>> {
    TAPE.with(|t| t.borrow_mut().record.replace(Vec::new()))
}

fn tape_record_take(outer: Option<Vec<String>>) -> Vec<String> {
    TAPE.with(|t| {
        let mut t = t.borrow_mut();
        let mine = t.record.take().unwrap_or_default();
        // an enclosing recording (a nested run) keeps what this one generated too
        t.record = outer.map(|mut o| {
            o.extend(mine.iter().cloned());
            o
        });
        mine
    })
}

fn tape_play(guids: &[String]) {
    TAPE.with(|t| t.borrow_mut().play = guids.iter().cloned().collect());
}

fn tape_play_clear() {
    TAPE.with(|t| t.borrow_mut().play.clear());
}

// --- identity -------------------------------------------------------------------------------

/// What the journal's base file was at open or last save.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Identity {
    kind: String,
    size: u64,
    mtime_ms: u64,
    files: u64,
    hash: String,
}

/// FNV-1a, 64 bits: stable across runs and platforms (file names and fingerprints).
fn fnv(bytes: &[u8], mut h: u64) -> u64 {
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

const FNV_START: u64 = 0xcbf2_9ce4_8422_2325;

/// A server's user key as journals and history steps hold it: a hash, never the name or id.
pub(crate) fn identity_key(identity: &str) -> String {
    format!("u{:016x}", fnv(identity.as_bytes(), FNV_START))
}

pub(crate) fn mtime_ms(m: &std::fs::Metadata) -> u64 {
    time_ms(m.modified().ok())
}

/// `time` as an identity holds it.
pub(crate) fn time_ms(time: Option<std::time::SystemTime>) -> u64 {
    time.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The identity of a file of its own (not a project) of `size` bytes and that time.
pub(crate) fn identity_of_file(kind: &str, size: u64, mtime_ms: u64) -> Identity {
    Identity {
        kind: kind.into(),
        size,
        mtime_ms,
        files: 1,
        hash: String::new(),
    }
}

pub(crate) fn file_identity(path: &Path, kind: &str) -> Result<Identity, String> {
    let m = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(identity_of_file(kind, m.len(), mtime_ms(&m)))
}

/// Files and folders that are not the project's: `.pbi` (data kept on this machine), those of git, an
/// editor or macOS (hidden ones), and what Windows writes in a folder it shows.
pub(crate) fn beside(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy();
    (name.starts_with('.') && name != ".platform")
        || name.starts_with("~$")
        || ["desktop.ini", "thumbs.db"]
            .iter()
            .any(|n| name.eq_ignore_ascii_case(n))
}

/// Every file under `dir` but those [`beside`] it: (path relative to `root`, size, mtime).
fn walk(root: &Path, dir: &Path, depth: usize, out: &mut Vec<(String, u64, u64)>) -> Result<(), String> {
    if depth > MAX_DEPTH || out.len() >= MAX_WALK {
        return Ok(());
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        // gone since its folder was listed: its files are not among those there now
        Err(e) if depth > 0 && e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    };
    for e in entries.flatten() {
        if out.len() >= MAX_WALK {
            break;
        }
        let Ok(ft) = e.file_type() else { continue };
        if beside(&e.file_name()) {
            continue;
        }
        let p = e.path();
        if ft.is_dir() {
            // (a page's folder)
            if depth == 2 {
                bicraft_env::pause::here("a folder is listed, to be compared");
            }
            walk(root, &p, depth.saturating_add(1), out)?;
        } else if ft.is_file()
            && let Ok(m) = e.metadata()
        {
            let rel = p
                .strip_prefix(root)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, m.len(), mtime_ms(&m)));
        }
    }
    Ok(())
}

/// A project's identity, and its files (path relative to the project, size, time).
fn project_identity(project: &bicraft_pbip::Project) -> Result<(Identity, Files), String> {
    let mut files = Vec::new();
    for dir in [&project.semantic_model, &project.report].into_iter().flatten() {
        walk(&project.root, dir, 0, &mut files)?;
    }
    files.sort();
    Ok((identity_of_files(&files), files))
}

/// The identity of a project of these files, in order.
pub(crate) fn identity_of_files(files: &Files) -> Identity {
    let mut h = FNV_START;
    let (mut size, mut newest) = (0u64, 0u64);
    for (rel, len, t) in files {
        h = fnv(rel.as_bytes(), h);
        h = fnv(&len.to_le_bytes(), h);
        h = fnv(&t.to_le_bytes(), h);
        size = size.saturating_add(*len);
        newest = newest.max(*t);
    }
    Identity {
        kind: "project".into(),
        size,
        mtime_ms: newest,
        files: u64::try_from(files.len()).unwrap_or(u64::MAX),
        hash: format!("{h:016x}"),
    }
}

pub(crate) type Files = Vec<(String, u64, u64)>;

/// The key path of an open file (one journal name per file, however it was opened): the
/// absolute file path; for a project, its semantic model folder (else its report or root).
pub(crate) fn key_path(source: &Source) -> PathBuf {
    let p = match source {
        Source::Package { path, .. } | Source::Bim { path } => path.clone(),
        Source::Project { project, .. } => project
            .semantic_model
            .clone()
            .or_else(|| project.report.clone())
            .unwrap_or_else(|| project.root.clone()),
    };
    std::path::absolute(&p).unwrap_or(p)
}

fn display_path(source: &Source) -> PathBuf {
    let p = crate::commands::source_path(source).to_path_buf();
    std::path::absolute(&p).unwrap_or(p)
}

pub(crate) fn identity(source: &Source) -> Result<Identity, String> {
    identity_and_files(source).map(|(identity, _)| identity)
}

/// [`identity`], and the files of a project.
pub(crate) fn identity_and_files(source: &Source) -> Result<(Identity, Files), String> {
    let alone = |identity| (identity, Vec::new());
    match source {
        Source::Package { path, .. } => file_identity(path, "package").map(alone),
        Source::Bim { path } => file_identity(path, "bim").map(alone),
        Source::Project { project, .. } => project_identity(project),
    }
}

/// The journal name prefix of a key path: the same for every spelling of it (a link, a short
/// Windows name, the `\\?\` form a server works with).
fn key_of(path: &Path) -> String {
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let real = crate::sandbox::plain(&real);
    let s = real.to_string_lossy();
    let s = if cfg!(windows) {
        s.to_lowercase()
    } else {
        s.into_owned()
    };
    format!("{:016x}", fnv(s.as_bytes(), FNV_START))
}

/// The journal name prefix of a model never saved (`model.new`, an import read into a new
/// model): no file to key on, so every such journal shares it.
fn untitled_key() -> String {
    format!("{:016x}", fnv(b"bicraft:untitled", FNV_START))
}

/// The identity kind of a never-saved model's journal.
const UNTITLED: &str = "untitled";

/// The view settings kept with the edits: the visual text language, the captions' culture, the
/// as-of date and the reader's page (`view.*` commands, never written to the file).
const VIEW_COMMANDS: &[&str] = &[
    "view.set_language",
    "view.set_culture",
    "view.set_as_of",
    "view.interact",
];

fn view_json(s: &Session) -> Value {
    json!({
        "ui_language": s.ui_language.tag(),
        "culture": s.display_culture,
        "as_of": s.as_of.map(crate::render::as_of_text),
        "page": s.interactions.current_page(),
    })
}

/// Commands that change where the session reads its data from (journaled like view settings).
const DATA_COMMANDS: &[&str] = &["file.set_cache_abf"];

/// Where the session reads the data of its tables from, never written to the file: the folder
/// Power Query `File.Contents` may read (`data_root`) and a PBIP project's explicit cache file
/// (`cache_abf`). A recovered session gets them back, so its tables show their data again.
fn data_json(s: &Session) -> Value {
    let text = |p: &Option<PathBuf>| p.as_ref().map(|p| p.to_string_lossy().into_owned());
    json!({
        "data_root": text(&s.data_root),
        "cache_abf": text(&s.cache_abf),
    })
}

/// When this process first turned auto-recovery on (the desktop: at launch). With the process
/// id it names the instance holding a journal.
fn instance_started_ms() -> u64 {
    static STARTED: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *STARTED.once(now_ms)
}

/// A new session id (unique per process run and per base change).
fn new_sid() -> String {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let mut h = fnv(&std::process::id().to_le_bytes(), FNV_START);
    h = fnv(&n.to_le_bytes(), h);
    h = fnv(&nanos.to_le_bytes(), h);
    format!("{h:016x}")
}

/// Whether `id` is a journal name (`<16 hex>-<16 hex>`): never a path.
fn valid_id(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() == 33
        && b.get(16) == Some(&b'-')
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 16 || c.is_ascii_digit() || (b'a'..=b'f').contains(c))
}

// --- session state --------------------------------------------------------------------------

/// The open file the journal is about (a never-saved model: no path, [`untitled_key`]).
#[derive(Debug, Clone)]
struct Base {
    path: PathBuf,
    key: String,
    identity: Identity,
}

impl Base {
    fn untitled(&self) -> bool {
        self.identity.kind == UNTITLED
    }
}

#[derive(Debug)]
struct Writer {
    file: File,
    path: PathBuf,
    bytes: u64,
    /// Where what the cap counts starts: the last copy, in a journal that could not be restarted.
    counted_from: u64,
    /// Commands journaled since the start or the last copy.
    edits: usize,
    unsynced: u32,
    last_sync: Instant,
    copy: bool,
    /// The holder file ([`OWNER_EXT`]).
    owner: PathBuf,
}

impl Drop for Writer {
    /// A session that goes (a crash of the host aside) leaves its lines on disk; nobody holds
    /// the journal any more.
    fn drop(&mut self) {
        if self.unsynced > 0 {
            let _ = self.file.sync_data();
        }
        let _ = std::fs::remove_file(&self.owner);
    }
}

/// One buffered step of an atomic batch.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Step {
    cmd: String,
    params: Value,
}

/// The session's journal state.
#[derive(Debug, Default)]
pub(crate) struct Recovery {
    cfg: Option<RecoveryConfig>,
    sid: String,
    base: Option<Base>,
    writer: Option<Writer>,
    seq: u64,
    /// History entries numbered up to this one predate the journal's start, or its last copy.
    floor: u64,
    /// The steps of the atomic batch in progress.
    tx: Option<Vec<(Step, Vec<String>)>>,
    tx_copy: bool,
    tx_base: bool,
    /// Journals of the open file left by other sessions, found at open.
    offers: Vec<Value>,
    /// The journals of the open file that no session held when the offers were read ([`free`]).
    free: Vec<String>,
    /// The journal whose replay stopped here, and how far it came.
    stopped: Option<Stopped>,
    /// The last journal write error (the snapshot shows it).
    error: Option<String>,
    /// An edit is missing from the journal since that error: the next one writes a copy.
    lost: bool,
    /// The view settings last written to the journal (header or line).
    view: Option<Value>,
    /// The data sources ([`data_json`]) last written to the journal (header or line).
    data: Option<Value>,
}

impl Recovery {
    fn name(&self) -> Option<String> {
        self.base.as_ref().map(|b| format!("{}-{}", b.key, self.sid))
    }
}

/// A journal replayed up to an edit that was refused.
#[derive(Debug, Clone)]
struct Stopped {
    id: String,
    /// Its entries that are in the session, or were left out.
    done: usize,
    /// Whether the session holds something of it.
    applied: bool,
    /// The edit refused, `{command, error}`.
    refused: Value,
}

/// What [`before`] saw.
pub(crate) struct Pre {
    replay: Replay,
    crosses: bool,
    was_dirty: bool,
    outer: Option<Option<Vec<String>>>,
}

fn dirty(s: &Session) -> bool {
    s.dirty || s.report_dirty
}

fn untitled_base(s: &Session) -> bool {
    s.recovery.base.as_ref().is_some_and(Base::untitled)
}

/// A never-saved model has no file to replay lines onto: its first journaled edit is a copy.
fn copy_first(s: &Session) -> bool {
    untitled_base(s) && s.recovery.writer.is_none()
}

/// Called by [`Session::execute`] before a command runs: `None` when nothing is journaled.
pub(crate) fn before(s: &mut Session, id: &str, params: &Value) -> Option<Pre> {
    s.recovery.cfg.as_ref()?;
    let replay = find_command(id)?.replay;
    if replay == Replay::Skip {
        // a view setting or a data source goes into a journal that exists
        let noted = VIEW_COMMANDS.contains(&id) || DATA_COMMANDS.contains(&id);
        return (noted && s.recovery.writer.is_some()).then(|| Pre {
            replay,
            crosses: false,
            was_dirty: dirty(s),
            outer: None,
        });
    }
    // the file is read again over unsaved edits because another program changed it: the lines do
    // not replay onto the file as it is now, a copy brings the edits back
    if id == "file.open"
        && dirty(s)
        && s.recovery.writer.is_some()
        && let (Some(base), Some(source)) = (&s.recovery.base, &s.source)
        && !base.untitled()
        && identity(source).ok().as_ref() != Some(&base.identity)
    {
        write_copy(s);
    }
    let journaled = matches!(replay, Replay::Exact | Replay::Copy) && s.recovery.base.is_some();
    let crosses = match id {
        "edit.undo" => crate::history::crosses_floor(s, true, params, s.recovery.floor),
        "edit.redo" => crate::history::crosses_floor(s, false, params, s.recovery.floor),
        // an image read from a file: a journal line could not replay it
        _ => crate::rich::reads_file(id, params),
    };
    Some(Pre {
        replay,
        crosses,
        was_dirty: dirty(s),
        outer: journaled.then(tape_record_start),
    })
}

/// Called by [`Session::execute`] after a command ran (and the revision moved).
pub(crate) fn after(s: &mut Session, id: &str, params: &Value, pre: Option<Pre>, ok: bool) {
    let Some(pre) = pre else { return };
    // a refresh writes the open PBIX itself: the next edits are made on that file
    if ok
        && id == "model.refresh"
        && let (Some(base), Some(source)) = (s.recovery.base.as_mut(), &s.source)
        && let Some(now) = s.disk.as_ref().and_then(|d| d.identity_of(source))
    {
        base.identity = now.clone();
    }
    let guids = match pre.outer {
        Some(outer) => tape_record_take(outer),
        None => Vec::new(),
    };
    if !ok {
        return;
    }
    match pre.replay {
        Replay::Skip => note_view(s),
        Replay::Base => base_changed(s, id, pre.was_dirty),
        Replay::Exact | Replay::Copy => {
            if s.recovery.base.is_none() {
                return;
            }
            let copy = pre.replay == Replay::Copy || pre.crosses || copy_first(s);
            if let Some(tx) = s.recovery.tx.as_mut() {
                tx.push((
                    Step {
                        cmd: id.to_string(),
                        params: params.clone(),
                    },
                    guids,
                ));
                s.recovery.tx_copy |= copy;
                return;
            }
            if !dirty(s) {
                clean(s);
            } else if copy {
                write_copy(s);
            } else {
                let line = signed(json!({
                    "seq": s.recovery.seq.saturating_add(1),
                    "at_ms": now_ms(),
                    "rev": s.revision,
                    "cmd": id,
                    "params": params,
                    "guids": guids,
                }));
                append(s, &line, 1);
            }
        }
    }
}

/// A journal line with who made its edit, where several people edit the session: a replayed undo
/// takes back the same steps.
fn signed(mut line: Value) -> Value {
    if let (Some(by), Some(o)) = (crate::call_scope::author_now(), line.as_object_mut()) {
        o.insert("by".into(), json!(&*by));
    }
    line
}

/// An atomic batch starts ([`Session::batch_atomic`]).
pub(crate) fn tx_begin(s: &mut Session) {
    if s.recovery.cfg.is_some() {
        s.recovery.tx = Some(Vec::new());
        s.recovery.tx_copy = false;
        s.recovery.tx_base = false;
    }
}

/// What the batch made was merged with what others did (`merged`): its commands alone would not make it again.
pub(crate) fn tx_merged(s: &mut Session, merged: bool) {
    s.recovery.tx_copy |= merged;
}

/// The command just run was merged with what others did: it alone would not make it again.
pub(crate) fn merged(pre: &mut Option<Pre>) {
    if let Some(pre) = pre.as_mut().filter(|p| p.replay == Replay::Exact) {
        pre.replay = Replay::Copy;
    }
}

/// The batch committed: one line (or a copy).
pub(crate) fn tx_commit(s: &mut Session) {
    let Some(steps) = s.recovery.tx.take() else { return };
    if s.recovery.base.is_none() || (steps.is_empty() && !s.recovery.tx_base) {
        return;
    }
    if !dirty(s) {
        clean(s);
        return;
    }
    if s.recovery.tx_copy || (s.recovery.tx_base && steps.is_empty()) || copy_first(s) {
        write_copy(s);
        return;
    }
    if steps.is_empty() {
        return;
    }
    let n = steps.len();
    let guids: Vec<&String> = steps.iter().flat_map(|(_, g)| g.iter()).collect();
    let batch: Vec<&Step> = steps.iter().map(|(st, _)| st).collect();
    let line = signed(json!({
        "seq": s.recovery.seq.saturating_add(1),
        "at_ms": now_ms(),
        "rev": s.revision,
        "batch": batch,
        "guids": guids,
    }));
    append(s, &line, n);
}

/// The batch rolled back: its steps are dropped. A batch that moved the base (opened or saved a
/// file) puts the journal on the restored file again, with a copy when it has unsaved edits.
pub(crate) fn tx_rollback(s: &mut Session) {
    if s.recovery.tx.take().is_none() || !s.recovery.tx_base {
        return;
    }
    drop_writer(s, true);
    set_base(s);
    if dirty(s) && s.recovery.base.is_some() {
        write_copy(s);
    }
}

/// A command moved the journal's base.
fn base_changed(s: &mut Session, id: &str, was_dirty: bool) {
    if s.recovery.tx.is_some() {
        s.recovery.tx_base = true;
        if let Some(tx) = s.recovery.tx.as_mut() {
            tx.clear();
        }
        s.recovery.tx_copy = false;
    }
    let was_untitled = untitled_base(s);
    let stopped = s.recovery.stopped.clone();
    match id {
        "file.save" => {
            drop_writer(s, true);
            set_base(s);
            carry(s, stopped);
        }
        "recovery.discard" => {}
        // the edits now live in the new file (a new model's too, in its new project)
        "file.save_as" => {
            drop_writer(s, true);
            set_base(s);
            carry(s, stopped);
        }
        // the edits are now made on the file as it is, with what the other program changed
        "file.take_changes" => {
            let read = s.source.as_ref().zip(s.disk.as_ref());
            let read = read.and_then(|(source, d)| d.identity_of(source).cloned());
            if read.is_some() && read.as_ref() != s.recovery.base.as_ref().map(|b| &b.identity) {
                moved_on(s);
                s.recovery.stopped = stopped;
            }
        }
        "project.new" if was_untitled => {
            drop_writer(s, true);
            set_base(s);
            carry(s, stopped);
        }
        // the old file's unsaved edits stay recoverable
        _ => {
            drop_writer(s, !was_dirty);
            set_base(s);
        }
    }
    refresh_offers(s);
}

/// Points the journal at the open file (a new session id); no file is written yet.
fn set_base(s: &mut Session) {
    s.recovery.sid = new_sid();
    s.recovery.seq = 0;
    s.recovery.lost = false;
    s.recovery.stopped = None;
    s.recovery.floor = crate::history::entry_floor(s);
    s.recovery.view = None;
    s.recovery.data = None;
    s.recovery.base = match &s.source {
        // as the session read it: a change made since is one
        Some(src) => s
            .disk
            .as_ref()
            .and_then(|d| d.identity_of(src).cloned())
            .or_else(|| identity(src).ok())
            .map(|identity| {
                let kp = key_path(src);
                Base {
                    path: display_path(src),
                    key: key_of(&kp),
                    identity,
                }
            }),
        // a model never saved (`model.new`, an import read into a new model)
        None if s.model.is_some() || s.report.is_some() => Some(Base {
            path: PathBuf::new(),
            key: untitled_key(),
            identity: Identity {
                kind: UNTITLED.into(),
                size: 0,
                mtime_ms: 0,
                files: 0,
                hash: String::new(),
            },
        }),
        None => None,
    };
}

/// The edits of the journal are made on another state of the file: a journal of their own, with a copy,
/// takes its place; it stays (as an offer) when that one could not be written.
fn moved_on(s: &mut Session) {
    let old = s.recovery.writer.take().map(|w| (w, s.recovery.name()));
    set_base(s);
    if dirty(s) {
        write_copy(s);
    }
    let written = s.recovery.error.is_none();
    if let Some((w, name)) = old {
        let path = w.path.clone();
        drop(w);
        if written && let (Some(cfg), Some(name)) = (&s.recovery.cfg, name) {
            let _ = std::fs::remove_file(path);
            remove_copies(&cfg.dir, &name, None);
        }
    }
}

/// The session is back at its saved state: the journal goes.
fn clean(s: &mut Session) {
    drop_writer(s, true);
    s.recovery.sid = new_sid();
    s.recovery.seq = 0;
    s.recovery.lost = false;
    // the edits recovered were taken back: their journal is offered whole again
    s.recovery.stopped = s.recovery.stopped.take().filter(|x| !x.applied);
    s.recovery.floor = crate::history::entry_floor(s);
}

/// After a save: what the file now holds of a journal whose replay stopped leaves it, the edit refused and
/// those after it wait for this file. One of another file (Save As) keeps its edits there too.
fn carry(s: &Session, stopped: Option<Stopped>) {
    let (Some(st), Some(cfg), Some(base)) = (stopped, &s.recovery.cfg, &s.recovery.base) else {
        return;
    };
    if !st.applied && st.done == 0 {
        return;
    }
    let path = cfg.dir.join(format!("{}{JOURNAL_EXT}", st.id));
    let read = || -> Result<String, String> {
        let mut f = File::open(&path).map_err(|e| e.to_string())?;
        lock_left(&f)?;
        read_bounded(&mut f, MAX_READ_BYTES)
    };
    // (left as it was when it cannot be read or written: all of it is offered again)
    let Some(rest) = read().ok().and_then(|text| rest_of(&text, &st, base)) else {
        return;
    };
    let here = st.id.starts_with(&base.key);
    let to = match here {
        true => path,
        false => cfg.dir.join(format!("{}-{}{JOURNAL_EXT}", base.key, new_sid())),
    };
    if bicraft_env::files::replace(&to, &rest).is_err() {
        return;
    }
    if here {
        remove_copies(&cfg.dir, &st.id, None);
    } else if st.id.starts_with(&untitled_key()) {
        remove_journal(cfg, &st.id);
    }
}

/// The journal `text` without its copy and its first entries (`st.done`), of the file `base`.
fn rest_of(text: &str, st: &Stopped, base: &Base) -> Option<Vec<u8>> {
    let mut lines = text.split('\n').filter(|l| !l.trim().is_empty());
    let mut header: Value = lines.next().and_then(|l| serde_json::from_str(l).ok())?;
    let h = header.as_object_mut()?;
    h.insert("path".into(), json!(base.path.to_string_lossy()));
    h.insert("key".into(), json!(base.key));
    h.insert("base".into(), json!(base.identity));
    h.insert("stopped".into(), st.refused.clone());
    h.shift_remove("label");
    let mut out = line_bytes(&header).ok()?;
    let head = out.len();
    let mut passed = 0usize;
    for line in lines {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            break;
        };
        if v.get("copy").is_some() {
            out.truncate(head);
            passed = 0;
            continue;
        }
        let entry = v.get("cmd").is_some() || v.get("batch").is_some();
        if v.get("saving").is_some() || (entry && passed < st.done) {
            passed = passed.saturating_add(usize::from(entry));
            continue;
        }
        out.extend_from_slice(line.as_bytes());
        out.push(b'\n');
    }
    Some(out)
}

/// Closes the journal; with `delete`, removes it and its copy.
fn drop_writer(s: &mut Session, delete: bool) {
    let w = s.recovery.writer.take();
    let name = s.recovery.name();
    if let Some(mut w) = w {
        let path = w.path.clone();
        if delete {
            // no sync for a file about to go
            w.unsynced = 0;
        }
        drop(w);
        if delete {
            let _ = std::fs::remove_file(&path);
        }
    }
    if delete && let (Some(cfg), Some(name)) = (&s.recovery.cfg, name) {
        remove_copies(&cfg.dir, &name, None);
    }
}

fn header(s: &Session) -> Option<Value> {
    let base = s.recovery.base.as_ref()?;
    let cfg = s.recovery.cfg.as_ref()?;
    let mut h = json!({
        "bicraft_recovery": JOURNAL_VERSION,
        "path": base.path.to_string_lossy(),
        "key": base.key,
        "base": base.identity,
        "owner": cfg.owner,
        "created_ms": now_ms(),
        "pid": std::process::id(),
        "started_ms": instance_started_ms(),
        "view": view_json(s),
        "data": data_json(s),
    });
    // a new model has no file name: the listing shows the model's
    if base.untitled()
        && let (Some(o), Some(m)) = (h.as_object_mut(), s.model.as_ref())
    {
        o.insert("label".into(), Value::String(m.name.clone()));
    }
    Some(h)
}

/// A view setting or a data source changed: one line with the view settings (`view`) and the
/// data sources (`data`) that differ from the last ones written, when the journal exists.
fn note_view(s: &mut Session) {
    if s.recovery.writer.is_none() || s.recovery.tx.is_some() {
        return;
    }
    let v = view_json(s);
    let d = data_json(s);
    let view_new = s.recovery.view.as_ref() != Some(&v);
    let data_new = s.recovery.data.as_ref() != Some(&d);
    if !view_new && !data_new {
        return;
    }
    let mut line = json!({
        "seq": s.recovery.seq.saturating_add(1),
        "at_ms": now_ms(),
        "rev": s.revision,
    });
    if let Some(o) = line.as_object_mut() {
        if view_new {
            o.insert("view".into(), v.clone());
        }
        if data_new {
            o.insert("data".into(), d.clone());
        }
    }
    append(s, &line, 0);
    s.recovery.view = Some(v);
    s.recovery.data = Some(d);
}

fn line_bytes(v: &Value) -> Result<Vec<u8>, String> {
    let mut b = serde_json::to_vec(v).map_err(|e| e.to_string())?;
    b.push(b'\n');
    Ok(b)
}

/// Opens (creates, locks) the session's journal with its header.
fn ensure_writer(s: &mut Session) -> Result<(), String> {
    if s.recovery.writer.is_some() {
        return Ok(());
    }
    let (Some(cfg), Some(name)) = (s.recovery.cfg.as_ref(), s.recovery.name()) else {
        return Err("no journal base".into());
    };
    std::fs::create_dir_all(&cfg.dir).map_err(|e| format!("{}: {e}", cfg.dir.display()))?;
    let path = cfg.dir.join(format!("{name}{JOURNAL_EXT}"));
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    file.try_lock()
        .map_err(|e| format!("{}: locked by another session ({e})", path.display()))?;
    file.set_len(0).map_err(|e| e.to_string())?;
    let h = header(s).ok_or("no journal base")?;
    let head = line_bytes(&h)?;
    let mut file = file;
    if let Err(e) = file.write_all(&head) {
        drop(file);
        let _ = std::fs::remove_file(&path);
        return Err(format!("{}: {}", path.display(), bicraft_env::files::explain(&e)));
    }
    let owner = cfg.dir.join(format!("{name}{OWNER_EXT}"));
    // best effort: without it, a listing cannot name the instance holding the journal
    let _ = write_owner(&owner, &h);
    s.recovery.view = Some(view_json(s));
    s.recovery.data = Some(data_json(s));
    s.recovery.writer = Some(Writer {
        file,
        path,
        bytes: u64::try_from(head.len()).unwrap_or(u64::MAX),
        counted_from: 0,
        edits: 0,
        unsynced: 1,
        last_sync: Instant::now(),
        copy: false,
        owner,
    });
    Ok(())
}

/// Writes the holder file of a journal whose header is `h`: the instance (process id and start)
/// and what the listing shows of the journal (its file, its label, its user).
fn write_owner(path: &Path, h: &Value) -> Result<(), String> {
    let mut o = json!({"bicraft_recovery_owner": JOURNAL_VERSION});
    if let (Some(o), Some(h)) = (o.as_object_mut(), h.as_object()) {
        for k in ["path", "key", "base", "owner", "label", "pid", "started_ms"] {
            if let Some(v) = h.get(k) {
                o.insert(k.into(), v.clone());
            }
        }
    }
    bicraft_env::files::replace(path, &line_bytes(&o)?).map_err(|e| e.to_string())
}

/// Appends one line for `edits` commands (or writes a copy past the cap).
fn append(s: &mut Session, line: &Value, edits: usize) {
    let lost = s.recovery.lost;
    let result = (|| -> Result<bool, String> {
        let bytes = line_bytes(line)?;
        ensure_writer(s)?;
        let (Some(cfg), Some(w)) = (s.recovery.cfg.as_ref(), s.recovery.writer.as_mut()) else {
            return Err("no journal".into());
        };
        let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        // a line is missing (a full disk): the next ones do not replay without it, a copy does
        if lost || w.bytes.saturating_sub(w.counted_from).saturating_add(len) > cfg.max_bytes {
            return Ok(false);
        }
        bicraft_env::quota::room_for_a_line(&w.path).map_err(|e| e.to_string())?;
        put_line(w, &bytes)?;
        w.edits = w.edits.saturating_add(edits);
        w.unsynced = w.unsynced.saturating_add(1);
        if w.unsynced >= cfg.sync_every.max(1) || w.last_sync.elapsed() >= cfg.sync_interval {
            w.file.sync_data().map_err(|e| e.to_string())?;
            w.unsynced = 0;
            w.last_sync = Instant::now();
        }
        Ok(true)
    })();
    match result {
        Ok(true) => {
            s.recovery.seq = s.recovery.seq.saturating_add(1);
            s.recovery.error = None;
        }
        // past the cap: a copy replaces the lines
        Ok(false) => write_copy(s),
        Err(e) => {
            s.recovery.error = Some(e);
            s.recovery.lost = true;
        }
    }
}

/// A full recovery copy of the session's model and report.
#[derive(Serialize, Deserialize)]
struct CopyState {
    bicraft_recovery_copy: u64,
    model: Option<SemanticModel>,
    report: Option<Report>,
    model_error: Option<String>,
    report_error: Option<String>,
    dirty: bool,
    report_dirty: bool,
    /// The report's resources (the report's JSON form keeps their sizes only), hex.
    resources: Vec<(String, String)>,
    /// What the file held when the edits were made on it: another program's changes to it since are told from
    /// that, and stay. A copy of before 0.16.2 has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base: Option<CopyBase>,
}

/// The file under the edits of a [`CopyState`].
#[derive(Serialize, Deserialize)]
struct CopyBase {
    model: Option<SemanticModel>,
    report: Option<Report>,
    /// Those of its resources that are not the copy's, hex.
    resources: Vec<(String, String)>,
}

impl CopyBase {
    /// The file under the edits of `s`, when it is known and there is one.
    fn of(s: &Session) -> Option<CopyBase> {
        let untitled = s.recovery.base.as_ref().is_none_or(Base::untitled);
        let (model, report) = crate::history::as_saved(s).filter(|_| !untitled)?;
        let now = s
            .report
            .as_ref()
            .map(|r| r.resources.as_slice())
            .unwrap_or_default();
        let resources = report
            .iter()
            .flat_map(|r| &r.resources)
            .filter(|r| !now.contains(r));
        Some(CopyBase {
            resources: resources
                .map(|r| (r.path.clone(), bicraft_env::encode::hex(&r.bytes)))
                .collect(),
            model,
            report,
        })
    }
}

/// Gives the resources of `report`, read from JSON, their bytes: those of `held`, else of `other`.
fn with_bytes(report: Option<&mut Report>, held: &[(String, String)], other: &[(String, String)]) {
    for res in report.into_iter().flat_map(|r| &mut r.resources) {
        let found = held.iter().chain(other).find(|(p, _)| *p == res.path);
        if let Some((_, h)) = found {
            res.bytes = bicraft_env::encode::unhex(h).unwrap_or_default();
        }
    }
}

/// Whether `name` is a recovery copy of journal `id`: `<id>.copy.json`, or `<id>.<n>.copy.json` where the one
/// before had that name still.
fn own_copy(id: &str, name: &str) -> bool {
    name.strip_prefix(id)
        .and_then(|r| r.strip_suffix(COPY_EXT))
        .is_some_and(|n| {
            n.is_empty()
                || n.strip_prefix('.')
                    .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
        })
}

/// Removes the copies of journal `id` but `keep`, and what an interrupted write left of them.
fn remove_copies(dir: &Path, id: &str, keep: Option<&str>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let tmp = name.starts_with(id) && (name.ends_with(TMP_SUFFIX) || name.ends_with(".tmp"));
        if (tmp || own_copy(id, &name)) && Some(name.as_str()) != keep {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Puts `head` and `mark` in the journal's place, at once: until then the lines it held stay.
/// Where an open file cannot be replaced, the mark goes after them (the last copy counts).
fn restart(w: &mut Writer, head: &[u8], mark: &[u8]) -> Result<(), String> {
    // (the unsaved edits are kept whatever becomes of the command)
    let _ends = crate::server_limits::unhurried();
    let fresh = || -> std::io::Result<File> {
        let mut r = Replacement::begin(&w.path)?;
        let mut f = r.file()?;
        f.write_all(head)?;
        f.write_all(mark)?;
        // locked before it has the journal's name, so no other session ever sees it free
        let mine = r.hold()?;
        r.commit(None)?;
        Ok(mine)
    };
    let len = |b: &[u8]| u64::try_from(b.len()).unwrap_or(u64::MAX);
    match fresh() {
        Ok(mut f) => {
            f.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
            w.file = f;
            w.bytes = len(head).saturating_add(len(mark));
            w.counted_from = 0;
        }
        Err(_) => {
            w.counted_from = w.bytes;
            put_line(w, mark)?;
            w.file.sync_data().map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Writes one line at the end of the journal, or nothing: a part of a line (a full disk) would
/// hide every line after it.
fn put_line(w: &mut Writer, line: &[u8]) -> Result<(), String> {
    if let Err(e) = w.file.write_all(line) {
        let _ = w.file.set_len(w.bytes);
        let _ = w.file.seek(SeekFrom::Start(w.bytes));
        return Err(bicraft_env::files::explain(&e));
    }
    w.bytes = w
        .bytes
        .saturating_add(u64::try_from(line.len()).unwrap_or(u64::MAX));
    Ok(())
}

/// Notes in the journal that a save is about to put `files` on the disk (`{path, size, sum}` or
/// `{path, gone}` from the project's folder; `{size, mtime_ms}` for a single file). A process
/// stopped between the save and the end of its journal would else offer edits the file has.
pub(crate) fn note_saving(s: &mut Recovery, files: Value) {
    let Some(w) = s.writer.as_mut() else { return };
    if let Ok(line) = line_bytes(&json!({"saving": files}))
        && put_line(w, &line).is_ok()
    {
        let _ = w.file.sync_data();
    }
}

/// Whether the file `path` holds what the save noted by `files` was writing.
fn saved(path: &Path, files: &Value) -> bool {
    let number = |v: &Value, k: &str| v.get(k).and_then(Value::as_u64);
    let Some(list) = files.as_array() else {
        return std::fs::metadata(path).is_ok_and(|m| {
            number(files, "size") == Some(m.len()) && number(files, "mtime_ms") == Some(mtime_ms(&m))
        });
    };
    let root = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent().unwrap_or(Path::new("")).to_path_buf()
    };
    !list.is_empty()
        && list.iter().all(|f| {
            let Some(rel) = f.get("path").and_then(Value::as_str) else {
                return false;
            };
            let file = root.join(rel);
            if f.get("gone").is_some() {
                return file.symlink_metadata().is_err();
            }
            std::fs::metadata(&file).is_ok_and(|m| m.is_file() && number(f, "size") == Some(m.len()))
                && std::fs::read(&file).is_ok_and(|b| number(f, "sum") == Some(bicraft_env::files::fnv(&b)))
        })
}

/// Writes the copy (through a temporary file) and restarts the journal after it.
fn write_copy(s: &mut Session) {
    // (the unsaved edits are kept whatever becomes of the command)
    let _ends = crate::server_limits::unhurried();
    let result = (|| -> Result<(), String> {
        let (Some(cfg), Some(name)) = (s.recovery.cfg.clone(), s.recovery.name()) else {
            return Err("no journal base".into());
        };
        std::fs::create_dir_all(&cfg.dir).map_err(|e| format!("{}: {e}", cfg.dir.display()))?;
        let resources = s
            .report
            .as_ref()
            .map(|r| {
                r.resources
                    .iter()
                    .map(|x| (x.path.clone(), bicraft_env::encode::hex(&x.bytes)))
                    .collect()
            })
            .unwrap_or_default();
        let state = CopyState {
            bicraft_recovery_copy: JOURNAL_VERSION,
            model: s.model.clone(),
            report: s.report.clone(),
            model_error: s.model_error.clone(),
            report_error: s.report_error.clone(),
            dirty: s.dirty,
            report_dirty: s.report_dirty,
            resources,
            base: CopyBase::of(s),
        };
        let merges = state.base.is_some();
        // the journal first: what is in the folder without one is a leftover ([`sweep`])
        ensure_writer(s)?;
        let seq = s.recovery.seq.saturating_add(1);
        // a name of its own: the journal goes on naming the copy before until it is restarted
        let plain = format!("{name}{COPY_EXT}");
        let mut copy_name = match cfg.dir.join(&plain).symlink_metadata() {
            Err(_) => plain.clone(),
            Ok(_) => format!("{name}.{seq}{COPY_EXT}"),
        };
        let path = cfg.dir.join(&copy_name);
        let fail = |e: std::io::Error| format!("{}: {}", path.display(), bicraft_env::files::explain(&e));
        let r = Replacement::begin(&path).map_err(fail)?;
        {
            let mut w = std::io::BufWriter::new(r.file().map_err(fail)?);
            serde_json::to_writer(&mut w, &state).map_err(|e| fail(e.into()))?;
            w.flush().map_err(fail)?;
        }
        r.commit(None).map_err(fail)?;
        let head = line_bytes(&header(s).ok_or("no journal base")?)?;
        let mark = |copy: &str| {
            line_bytes(
                &json!({"seq": seq, "at_ms": now_ms(), "rev": s.revision, "copy": copy, "merges": merges}),
            )
        };
        let first = mark(&copy_name)?;
        let then = mark(&plain)?;
        let w = s.recovery.writer.as_mut().ok_or("no journal")?;
        restart(w, &head, &first)?;
        remove_copies(&cfg.dir, &name, Some(&copy_name));
        // the only name BIcraft up to 0.14 takes, now that it is free; the copy keeps the other one until then
        if copy_name != plain
            && std::fs::hard_link(&path, cfg.dir.join(&plain)).is_ok()
            && restart(w, &head, &then).is_ok()
        {
            copy_name = plain;
            remove_copies(&cfg.dir, &name, Some(&copy_name));
        }
        w.edits = 0;
        w.unsynced = 0;
        w.last_sync = Instant::now();
        w.copy = true;
        s.recovery.seq = seq;
        // a replay starts at the copy: it cannot undo what came before
        s.recovery.floor = crate::history::entry_floor(s);
        s.recovery.view = Some(view_json(s));
        s.recovery.data = Some(data_json(s));
        Ok(())
    })();
    s.recovery.lost = result.is_err();
    s.recovery.error = result.err();
}

// --- reading journals -----------------------------------------------------------------------

/// One step of a journal.
enum Entry {
    Cmd {
        cmd: String,
        params: Value,
        guids: Vec<String>,
    },
    Batch {
        steps: Vec<Step>,
        guids: Vec<String>,
    },
}

impl Entry {
    fn edits(&self) -> usize {
        match self {
            Entry::Cmd { .. } => 1,
            Entry::Batch { steps, .. } => steps.len(),
        }
    }
}

#[derive(Default)]
struct Parsed {
    header: Value,
    copy: Option<String>,
    /// The copy holds what the file was under the edits ([`CopyBase`]).
    merges: bool,
    /// Each edit and who made it ([`signed`]).
    entries: Vec<(Entry, Option<Arc<str>>)>,
    last_ms: u64,
    /// The last view settings written (header or line).
    view: Option<Value>,
    /// The last data sources written (header or line).
    data: Option<Value>,
    /// What a save after the last edit was writing ([`note_saving`]).
    saving: Option<Value>,
}

impl Parsed {
    fn untitled(&self) -> bool {
        self.header.pointer("/base/kind").and_then(Value::as_str) == Some(UNTITLED)
    }
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|g| g.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// Parses a journal's text. A torn last line (a crash mid-write) is ignored.
fn parse(text: &str) -> Result<Parsed, String> {
    let mut lines = text.split('\n');
    let header: Value = lines
        .next()
        .and_then(|l| serde_json::from_str(l).ok())
        .ok_or("not a recovery journal (no header)")?;
    if header.get("bicraft_recovery").and_then(Value::as_u64) != Some(JOURNAL_VERSION) {
        return Err("not a recovery journal of this version".into());
    }
    let mut p = Parsed {
        last_ms: header.get("created_ms").and_then(Value::as_u64).unwrap_or(0),
        view: header.get("view").filter(|v| v.is_object()).cloned(),
        data: header.get("data").filter(|v| v.is_object()).cloned(),
        header,
        copy: None,
        merges: false,
        entries: Vec::new(),
        saving: None,
    };
    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            break;
        };
        if p.entries.len() >= MAX_STEPS {
            break;
        }
        if let Some(t) = v.get("at_ms").and_then(Value::as_u64) {
            p.last_ms = p.last_ms.max(t);
        }
        if let Some(files) = v.get("saving") {
            p.saving = Some(files.clone());
            continue;
        }
        let view = v.get("view").filter(|v| v.is_object());
        let data = v.get("data").filter(|v| v.is_object());
        if view.is_some() || data.is_some() {
            if let Some(view) = view {
                p.view = Some(view.clone());
            }
            if let Some(data) = data {
                p.data = Some(data.clone());
            }
            continue;
        }
        // an edit after a save that did not happen
        p.saving = None;
        let by: Option<Arc<str>> = v.get("by").and_then(Value::as_str).map(Arc::from);
        if let Some(c) = v.get("copy").and_then(Value::as_str) {
            p.copy = Some(c.to_string());
            p.merges = v.get("merges").and_then(Value::as_bool) == Some(true);
            p.entries.clear();
        } else if let Some(cmd) = v.get("cmd").and_then(Value::as_str) {
            let e = Entry::Cmd {
                cmd: cmd.to_string(),
                params: v.get("params").cloned().unwrap_or(Value::Null),
                guids: strings(v.get("guids")),
            };
            p.entries.push((e, by));
        } else if let Some(b) = v.get("batch") {
            let steps: Vec<Step> = serde_json::from_value(b.clone()).map_err(|e| e.to_string())?;
            let e = Entry::Batch {
                steps,
                guids: strings(v.get("guids")),
            };
            p.entries.push((e, by));
        }
    }
    Ok(p)
}

fn read_bounded(f: &mut File, cap: u64) -> Result<String, String> {
    let mut text = String::new();
    Read::take(&mut *f, cap)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    Ok(text)
}

/// Reads journal `path` unless a live session holds it.
fn read_journal(path: &Path) -> Option<Result<Parsed, String>> {
    if being_made(path) {
        return None;
    }
    let mut f = File::open(path).ok()?;
    if f.try_lock_shared().is_err() {
        return None;
    }
    Some(read_bounded(&mut f, MAX_READ_BYTES).and_then(|t| parse(&t)))
}

/// Whether the journal at `path` has no header yet: its session is about to lock it, and a listing that held it
/// for an instant would refuse it that.
fn being_made(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.len() == 0)
}

/// The journals of the open file that no session holds, by name: those [`refresh_offers`] reads.
fn free(s: &Session) -> Vec<String> {
    let (Some(cfg), Some(base)) = (&s.recovery.cfg, &s.recovery.base) else {
        return Vec::new();
    };
    let Ok(dir) = std::fs::read_dir(&cfg.dir) else {
        return Vec::new();
    };
    let own = s.recovery.name();
    let mut out: Vec<String> = dir
        .flatten()
        .take(MAX_LISTED.saturating_mul(4))
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let id = name.strip_suffix(JOURNAL_EXT)?;
            let other = valid_id(id) && id.starts_with(&base.key) && own.as_deref() != Some(id);
            let path = e.path();
            (other && !being_made(&path) && File::open(&path).ok()?.try_lock_shared().is_ok())
                .then(|| id.to_string())
        })
        .collect();
    out.sort_unstable();
    out
}

/// What a listing says about a journal.
struct Found {
    id: String,
    parsed: Parsed,
}

/// Removes what stopped processes left in the folder: copies, holder files and temporary files
/// whose journal is gone, and journals cut before their first line.
fn sweep(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten().take(MAX_LISTED.saturating_mul(4)) {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some((id, rest)) = name.split_at_checked(33).filter(|(id, _)| valid_id(id)) else {
            continue;
        };
        let journal = dir.join(format!("{id}{JOURNAL_EXT}"));
        let leftover = if rest == JOURNAL_EXT {
            // a session being opened writes its header at once
            e.metadata().is_ok_and(|m| {
                m.len() == 0
                    && m.modified()
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age > Duration::from_secs(60))
            })
        } else {
            rest.starts_with('.') && journal.symlink_metadata().is_err()
        };
        if leftover {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Journals of the folder (not held by a live session), of key `key` when given, of the
/// config's owner. Journals without edits or copy are deleted on the way.
fn scan(cfg: &RecoveryConfig, key: Option<&str>, skip: Option<&str>) -> Vec<Found> {
    if key.is_none() {
        sweep(&cfg.dir);
    }
    let Ok(dir) = std::fs::read_dir(&cfg.dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in dir.flatten().take(MAX_LISTED.saturating_mul(4)) {
        if out.len() >= MAX_LISTED {
            break;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(id) = name.strip_suffix(JOURNAL_EXT) else {
            continue;
        };
        if !valid_id(id) || Some(id) == skip || key.is_some_and(|k| !id.starts_with(k)) {
            continue;
        }
        let path = e.path();
        let Some(parsed) = read_journal(&path) else {
            continue;
        };
        let Ok(parsed) = parsed else { continue };
        let owner = parsed.header.get("owner").and_then(Value::as_str);
        if owner != cfg.owner.as_deref() {
            continue;
        }
        if parsed.entries.is_empty() && parsed.copy.is_none() {
            // nothing to recover
            remove_journal(cfg, id);
            continue;
        }
        let path = parsed.header.get("path").and_then(Value::as_str).unwrap_or("");
        if let Some(files) = &parsed.saving
            && !parsed.untitled()
            && saved(Path::new(path), files)
        {
            // the process stopped once the edits were in the file
            remove_journal(cfg, id);
            continue;
        }
        out.push(Found {
            id: id.to_string(),
            parsed,
        });
    }
    out.sort_by(|a, b| b.parsed.last_ms.cmp(&a.parsed.last_ms).then(a.id.cmp(&b.id)));
    out
}

/// The current identity of the file a journal names (startup listings).
fn identity_of_path(path: &Path, kind: &str) -> Option<Identity> {
    match kind {
        "project" => bicraft_pbip::locate(path)
            .ok()
            .and_then(|p| project_identity(&p).ok())
            .map(|(identity, _)| identity),
        k => file_identity(path, k).ok(),
    }
}

/// A listing row. `current`: the open file's identity when the journal is for it; `None`
/// reads the named file's identity now.
fn offer_json(s_root: Option<&Path>, f: &Found, current: Option<&Identity>) -> Value {
    let h = &f.parsed.header;
    let path = h.get("path").and_then(Value::as_str).unwrap_or("");
    let base: Option<Identity> = h.get("base").and_then(|b| serde_json::from_value(b.clone()).ok());
    let now = match current {
        Some(c) => Some(c.clone()),
        None => base
            .as_ref()
            .and_then(|b| identity_of_path(Path::new(path), &b.kind)),
    };
    let untitled = f.parsed.untitled();
    let status = match (&base, &now) {
        _ if untitled => UNTITLED,
        (_, None) => "missing",
        (Some(b), Some(n)) if b == n => "same",
        _ => "changed",
    };
    let copy = f.parsed.copy.is_some();
    let edits: usize = f.parsed.entries.iter().map(|(e, _)| e.edits()).sum();
    let recoverable = matches!(status, "same" | "changed") || (copy && status != "missing");
    let why = match status {
        "same" => None,
        UNTITLED if copy => None,
        UNTITLED => Some("a model never saved, without its recovery copy: nothing to replay its edits onto"),
        "changed" if copy && f.parsed.merges => {
            Some("the file changed since: the edits come beside what changed in it")
        }
        "changed" if copy => Some("the file changed since: the recovery copy replaces its model and report"),
        "changed" => Some(
            "the file changed since: the edits are made again on it as it is now, one by one, up to the first that no longer applies",
        ),
        _ => Some("the file is gone"),
    };
    let data = f.parsed.data.as_ref();
    let recorded = |k: &str| data.and_then(|d| d.get(k)).and_then(Value::as_str);
    let (data_root, cache_abf) = (recorded("data_root"), recorded("cache_abf"));
    // what a recovered session cannot get back: its tables reading those files show no data
    let mut data_missing = Vec::new();
    if data_root.is_some_and(|p| !Path::new(p).is_dir()) {
        data_missing.push("data_root");
    }
    if cache_abf.is_some_and(|p| !Path::new(p).is_file()) {
        data_missing.push("cache_abf");
    }
    json!({
        "id": f.id,
        "path": shown_path(s_root, path),
        "label": label_of(h, untitled, path),
        "edits": edits,
        "copy": copy,
        "merges": f.parsed.merges,
        "at_ms": f.parsed.last_ms,
        "created_ms": h.get("created_ms").and_then(Value::as_u64).unwrap_or(0),
        "base": status,
        "recoverable": recoverable,
        "why": why,
        "data_root": data_root.map(|p| shown_path(s_root, p)),
        "cache_abf": cache_abf.map(|p| shown_path(s_root, p)),
        "data_missing": data_missing,
        // its first edits are in the file already; this one was refused
        "stopped": h.get("stopped"),
        // the instance that wrote it, gone (a live one holds its journal locked)
        "instance": instance_json(h, false),
    })
}

/// [`offer_json`] in session `s`: a journal whose replay stopped here offers what is left of it.
fn offer_here(s: &Session, f: &Found, current: Option<&Identity>) -> Value {
    let mut o = offer_json(server_root(s).as_deref(), f, current);
    if let Some(st) = s.recovery.stopped.as_ref().filter(|x| x.id == f.id) {
        let left = f.parsed.entries.iter().skip(st.done);
        o["edits"] = json!(left.map(|(e, _)| e.edits()).sum::<usize>());
        o["copy"] = json!(false);
        o["merges"] = json!(false);
        o["recoverable"] = json!(true);
        o["why"] = Value::Null;
        o["stopped"] = st.refused.clone();
    }
    o
}

/// A path as a listing shows it: relative to a server's workspace root (nothing outside it).
fn shown_path(s_root: Option<&Path>, path: &str) -> String {
    match s_root {
        Some(root) => Path::new(path)
            .strip_prefix(root)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default(),
        None => path.to_string(),
    }
}

/// A listing's label: a new model's name, else the file name.
fn label_of(h: &Value, untitled: bool, path: &str) -> String {
    match h.get("label").and_then(Value::as_str) {
        Some(l) if untitled => l.to_string(),
        _ => Path::new(path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    }
}

/// `{pid, started_ms, alive, this_instance}` of the instance named by a header or holder file
/// (`null` when it names none: a journal of an earlier version).
fn instance_json(h: &Value, alive: bool) -> Value {
    let Some(pid) = h.get("pid").and_then(Value::as_u64) else {
        return Value::Null;
    };
    let started = h.get("started_ms").and_then(Value::as_u64);
    let this = alive && pid == u64::from(std::process::id()) && started == Some(instance_started_ms());
    json!({"pid": pid, "started_ms": started, "alive": alive, "this_instance": this})
}

/// Journals of the folder held by a live session (locked), of key `key` when given, of the
/// config's owner, read from their holder files: `{id, path, label, base, edits: null, held:
/// {pid, started_ms, alive: true, this_instance}, recoverable: false, why}`. A journal locked
/// without a holder file (an earlier version) is not listed: its user cannot be checked.
fn held(cfg: &RecoveryConfig, s_root: Option<&Path>, key: Option<&str>, skip: Option<&str>) -> Vec<Value> {
    let Ok(dir) = std::fs::read_dir(&cfg.dir) else {
        return Vec::new();
    };
    let mut out: Vec<(u64, Value)> = Vec::new();
    for e in dir.flatten().take(MAX_LISTED.saturating_mul(4)) {
        if out.len() >= MAX_LISTED {
            break;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(id) = name.strip_suffix(OWNER_EXT) else {
            continue;
        };
        if !valid_id(id) || Some(id) == skip || key.is_some_and(|k| !id.starts_with(k)) {
            continue;
        }
        // held: its journal is locked by a live session (the lock goes with the process)
        let Ok(j) = File::open(cfg.dir.join(format!("{id}{JOURNAL_EXT}"))) else {
            continue;
        };
        if !matches!(j.try_lock_shared(), Err(std::fs::TryLockError::WouldBlock)) {
            continue;
        }
        drop(j);
        let Ok(mut f) = File::open(e.path()) else {
            continue;
        };
        let Ok(h) = read_bounded(&mut f, MAX_OWNER_BYTES)
            .and_then(|t| serde_json::from_str::<Value>(t.trim()).map_err(|e| e.to_string()))
        else {
            continue;
        };
        if h.get("bicraft_recovery_owner").and_then(Value::as_u64) != Some(JOURNAL_VERSION)
            || h.get("owner").and_then(Value::as_str) != cfg.owner.as_deref()
        {
            continue;
        }
        let path = h.get("path").and_then(Value::as_str).unwrap_or("");
        let untitled = h.pointer("/base/kind").and_then(Value::as_str) == Some(UNTITLED);
        // a server lists the files of its workspace only
        if let Some(root) = s_root
            && !untitled
            && !Path::new(path).starts_with(root)
        {
            continue;
        }
        let started = h.get("started_ms").and_then(Value::as_u64).unwrap_or(0);
        out.push((
            started,
            json!({
                "id": id,
                "path": shown_path(s_root, path),
                "label": label_of(&h, untitled, path),
                "base": if untitled { UNTITLED } else { "held" },
                "held": instance_json(&h, true),
                "recoverable": false,
                "why": "open in a running BIcraft session: its edits are still being made there",
            }),
        ));
    }
    out.sort_by_key(|x| std::cmp::Reverse(x.0));
    out.into_iter().map(|(_, v)| v).collect()
}

/// Every journal of `cfg`'s folder and owner held by a running session (the desktop's start
/// screen): the `held` rows of `recovery.list {all: true}`.
pub fn recovery_held(cfg: &RecoveryConfig) -> Vec<Value> {
    held(cfg, None, None, None)
}

fn server_root(s: &Session) -> Option<PathBuf> {
    s.server_config().map(|c| c.root().to_path_buf())
}

/// Whether a server lists journal `f`: its file is in the workspace, or it is a model never
/// saved (the folder is the workspace's already).
fn in_root(root: Option<&Path>, f: &Found) -> bool {
    root.is_none_or(|r| {
        f.parsed.untitled()
            || f.parsed
                .header
                .get("path")
                .and_then(Value::as_str)
                .is_some_and(|p| Path::new(p).starts_with(r))
    })
}

/// The offers for the open file, read again (none for a new model: those are listed with
/// `recovery.list {all}` and recovered by id).
fn refresh_offers(s: &mut Session) {
    // (before they are read: one let go meanwhile is found by the next look)
    s.recovery.free = free(s);
    s.recovery.offers = offers_now(s);
}

fn offers_now(s: &Session) -> Vec<Value> {
    let (Some(cfg), Some(base)) = (&s.recovery.cfg, &s.recovery.base) else {
        return Vec::new();
    };
    // (of a model never saved, only what is left of the journal it comes from)
    let key = match &s.recovery.stopped {
        Some(st) if base.untitled() => &st.id,
        None if base.untitled() => return Vec::new(),
        _ => &base.key,
    };
    let own = s.recovery.name();
    scan(cfg, Some(key), own.as_deref())
        .iter()
        .map(|f| offer_here(s, f, Some(&base.identity)))
        .collect()
}

/// Every recoverable journal of `cfg`'s folder and owner (the desktop's start screen): the
/// rows of `recovery.list {all: true}`.
pub fn recovery_offers(cfg: &RecoveryConfig) -> Vec<Value> {
    scan(cfg, None, None)
        .iter()
        .map(|f| offer_json(None, f, None))
        .collect()
}

// --- the commands ---------------------------------------------------------------------------

fn edits_now(s: &Session) -> (usize, bool) {
    s.recovery
        .writer
        .as_ref()
        .map_or((0, false), |w| (w.edits, w.copy))
}

/// The snapshot's `recovery` object (`null` when auto-recovery is off).
pub(crate) fn snapshot_json(s: &Session) -> Value {
    if s.recovery.cfg.is_none() {
        return Value::Null;
    }
    let (edits, copy) = edits_now(s);
    json!({
        "enabled": true,
        "journaled": s.recovery.base.is_some(),
        "edits": edits,
        "copy": copy,
        "error": s.recovery.error,
        "offers": s.recovery.offers,
    })
}

/// `recovery.list {all?}`.
pub(crate) fn recovery_list(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["all"])?;
    let all = opt_bool(p, "all")?.unwrap_or(false);
    let Some(cfg) = &s.recovery.cfg else {
        return Ok(json!({"enabled": false, "edits": 0, "offers": [], "held": []}));
    };
    let mut out = snapshot_json(s);
    let root = server_root(s);
    let own = s.recovery.name();
    // journals running sessions hold: which instance, so the user knows where the edits are
    let held = match &s.recovery.base {
        _ if all => held(cfg, root.as_deref(), None, own.as_deref()),
        Some(b) if !b.untitled() => held(cfg, root.as_deref(), Some(&b.key), own.as_deref()),
        _ => Vec::new(),
    };
    if let Some(o) = out.as_object_mut() {
        o.insert("held".into(), Value::Array(held));
        if !all && s.recovery_changed() {
            o.insert("offers".into(), Value::Array(offers_now(s)));
        }
    }
    if all {
        let rows: Vec<Value> = scan(cfg, None, own.as_deref())
            .iter()
            // a server lists the files of its workspace only
            .filter(|f| in_root(root.as_deref(), f))
            .map(|f| {
                let current = s
                    .recovery
                    .base
                    .as_ref()
                    .filter(|b| !b.untitled() && f.id.starts_with(&b.key))
                    .map(|b| &b.identity);
                offer_here(s, f, current)
            })
            .collect();
        if let Some(o) = out.as_object_mut() {
            o.insert("offers".into(), Value::Array(rows));
        }
    }
    Ok(out)
}

fn remove_journal(cfg: &RecoveryConfig, id: &str) -> bool {
    let j = cfg.dir.join(format!("{id}{JOURNAL_EXT}"));
    let removed = std::fs::remove_file(&j).is_ok();
    remove_copies(&cfg.dir, id, None);
    let _ = std::fs::remove_file(cfg.dir.join(format!("{id}{OWNER_EXT}")));
    removed
}

/// `recovery.discard {id?, all?, current?}`.
pub(crate) fn recovery_discard(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["id", "all", "current"])?;
    let id = opt_str(p, "id")?;
    let all = opt_bool(p, "all")?.unwrap_or(false);
    let current = opt_bool(p, "current")?.unwrap_or(false);
    let Some(cfg) = s.recovery.cfg.clone() else {
        return Err("auto-recovery is off for this session".into());
    };
    if let Some(id) = id
        && !valid_id(id)
    {
        return Err("parameter `id` must be a journal id from recovery.list".into());
    }
    let own = s.recovery.name();
    let mut gone = 0usize;
    if current && s.recovery.writer.is_some() {
        drop_writer(s, true);
        clean(s);
        gone = gone.saturating_add(1);
    }
    let targets: Vec<String> = match (id, all) {
        (Some(id), _) => vec![id.to_string()],
        (None, true) => {
            let root = server_root(s);
            scan(&cfg, None, own.as_deref())
                .into_iter()
                .filter(|f| in_root(root.as_deref(), f))
                .map(|f| f.id)
                .collect()
        }
        (None, false) if current => Vec::new(),
        (None, false) => match &s.recovery.base {
            // a new model has no file of its own: other new models' journals are not its
            Some(b) if !b.untitled() => scan(&cfg, Some(&b.key), own.as_deref())
                .into_iter()
                .map(|f| f.id)
                .collect(),
            _ => return Err("no open file: pass `id` or `all`".into()),
        },
    };
    for t in &targets {
        if Some(t.as_str()) == own.as_deref() {
            continue;
        }
        // a live session's journal stays
        let j = cfg.dir.join(format!("{t}{JOURNAL_EXT}"));
        if let Ok(f) = File::open(&j) {
            if f.try_lock().is_err() {
                continue;
            }
            drop(f);
        }
        if remove_journal(&cfg, t) {
            gone = gone.saturating_add(1);
        }
    }
    refresh_offers(s);
    Ok(json!({"discarded": gone, "offers": s.recovery.offers}))
}

/// Takes the journal another session left. A process this one is starting holds a copy of every open
/// file for an instant, a listing's shared lock with it: hence a few tries.
fn lock_left(f: &File) -> Result<(), String> {
    for _ in 0..20 {
        if f.try_lock().is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Err("these edits are open in another session".into())
}

/// Where a replay starts, and whether it goes on in the session it stopped in.
struct From {
    entry: usize,
    here: bool,
}

/// Where `recovery.apply` of `parsed` starts: after what the session already has of it and, with `skip`,
/// after the edit refused.
fn start_of(s: &Session, id: &str, parsed: &Parsed, skip: bool) -> Result<From, String> {
    let st = s.recovery.stopped.as_ref().filter(|x| x.id == id);
    if skip && st.is_none() && parsed.header.get("stopped").is_none() {
        return Err("`skip` leaves out the edit a recovery stopped at: this one has not stopped".into());
    }
    if st.is_none() && dirty(s) {
        return Err(
            "the open file has unsaved changes: save them or reopen the file before recovering".into(),
        );
    }
    Ok(From {
        entry: st.map_or(0, |x| x.done).saturating_add(usize::from(skip)),
        here: st.is_some(),
    })
}

/// `recovery.apply {id?, skip?}`: replays a journal of the open file. Runs outside the command's own
/// history step ([`Session::execute`] calls it directly): every replayed command is its own
/// step, journaled again in this session's journal.
pub(crate) fn recovery_apply(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["id", "skip"])?;
    let skip = opt_bool(p, "skip")?.unwrap_or(false);
    let Some(cfg) = s.recovery.cfg.clone() else {
        return Err("auto-recovery is off for this session".into());
    };
    let stopped = s.recovery.stopped.as_ref().map(|x| x.id.clone());
    let given = opt_str(p, "id")?.map(str::to_string).or(stopped);
    if let Some(id) = &given
        && valid_id(id)
        && id.starts_with(&untitled_key())
    {
        return apply_untitled(s, &cfg, id, skip);
    }
    let Some(base) = s.recovery.base.clone() else {
        return Err("open the file whose edits to recover first".into());
    };
    let id = match given {
        Some(id) if valid_id(&id) => id,
        Some(_) => return Err("parameter `id` must be a journal id from recovery.list".into()),
        None => {
            refresh_offers(s);
            s.recovery
                .offers
                .iter()
                .find(|o| o.get("recoverable").and_then(Value::as_bool) == Some(true))
                .and_then(|o| o.get("id").and_then(Value::as_str))
                .map(str::to_string)
                .ok_or("no recoverable edits for the open file")?
        }
    };
    if !id.starts_with(&base.key) {
        return Err("that journal belongs to another file: open it first".into());
    }
    if Some(&id) == s.recovery.name().as_ref() {
        return Err("that is this session's own journal".into());
    }
    let jpath = cfg.dir.join(format!("{id}{JOURNAL_EXT}"));
    let mut f = File::open(&jpath).map_err(|e| format!("journal {id}: {e}"))?;
    lock_left(&f)?;
    let parsed = parse(&read_bounded(&mut f, MAX_READ_BYTES)?)?;
    if parsed.header.get("owner").and_then(Value::as_str) != cfg.owner.as_deref() {
        return Err("that journal is not yours".into());
    }
    let from = start_of(s, &id, &parsed, skip)?;
    let recorded: Option<Identity> = parsed
        .header
        .get("base")
        .and_then(|b| serde_json::from_value(b.clone()).ok());
    let same = recorded.as_ref() == Some(&base.identity);
    let copy_path = match &parsed.copy {
        Some(c) if own_copy(&id, c) => Some(cfg.dir.join(c)),
        Some(_) => return Err("the journal names a recovery copy that is not its own".into()),
        None => None,
    };
    if parsed.untitled() {
        return Err("that journal belongs to another file: open it first".into());
    }
    let state = copy_path
        .filter(|_| !from.here)
        .map(|p| read_copy(&p))
        .transpose()?;
    let mut out = replay_from(s, &parsed, state, same, from.entry)?;
    drop(f);
    applied(s, &cfg, &id, &from, &mut out);
    refresh_offers(s);
    if let Some(o) = out.as_object_mut() {
        o.insert("id".into(), json!(id));
        o.insert("base".into(), json!(if same { "same" } else { "changed" }));
    }
    Ok(out)
}

/// `recovery.apply {id}` of a model never saved: the session starts a new model (as
/// `model.new`), the recovery copy replaces it, then the lines after the copy replay. The
/// session must have no unsaved edits; it needs no open file.
fn apply_untitled(s: &mut Session, cfg: &RecoveryConfig, id: &str, skip: bool) -> Result<Value, String> {
    if Some(id) == s.recovery.name().as_deref() {
        return Err("that is this session's own journal".into());
    }
    let jpath = cfg.dir.join(format!("{id}{JOURNAL_EXT}"));
    let mut f = File::open(&jpath).map_err(|e| format!("journal {id}: {e}"))?;
    lock_left(&f)?;
    let parsed = parse(&read_bounded(&mut f, MAX_READ_BYTES)?)?;
    if parsed.header.get("owner").and_then(Value::as_str) != cfg.owner.as_deref() {
        return Err("that journal is not yours".into());
    }
    if !parsed.untitled() {
        return Err("that journal is not a new model's".into());
    }
    let copy_path = match &parsed.copy {
        Some(c) if own_copy(id, c) => cfg.dir.join(c),
        Some(_) => return Err("the journal names a recovery copy that is not its own".into()),
        None => {
            return Err(
                "a model never saved, without its recovery copy: nothing to replay its edits onto".into(),
            );
        }
    };
    let from = start_of(s, id, &parsed, skip)?;
    let mut state = None;
    if !from.here {
        // read before the session changes: a bad copy leaves it as it was
        let copy = read_copy(&copy_path)?;
        let name = copy
            .model
            .as_ref()
            .map(|m| m.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "Model".into());
        s.execute("model.new", &json!({"name": name}))
            .or_else(|_| s.execute("model.new", &json!({"name": "Model"})))?;
        state = Some(copy);
    }
    let mut out = replay_from(s, &parsed, state, true, from.entry)?;
    drop(f);
    applied(s, cfg, id, &from, &mut out);
    refresh_offers(s);
    if let Some(o) = out.as_object_mut() {
        o.insert("id".into(), json!(id));
        o.insert("base".into(), json!(UNTITLED));
    }
    Ok(out)
}

/// After a replay: the journal goes once all of it applied. One that stopped on the way stays, `kept` in the answer: the
/// edits after the one refused are nowhere else. The session remembers how far it came, to go on from there.
fn applied(s: &mut Session, cfg: &RecoveryConfig, id: &str, from: &From, out: &mut Value) {
    let before = s.recovery.stopped.take().filter(|x| from.here && x.id == id);
    if out.get("complete").and_then(Value::as_bool) == Some(true) {
        remove_journal(cfg, id);
        return;
    }
    let number = |p: &str| out.pointer(p).and_then(Value::as_u64).unwrap_or(0);
    s.recovery.stopped = Some(Stopped {
        id: id.to_string(),
        done: usize::try_from(number("/failed/index")).unwrap_or(from.entry),
        applied: before.is_some_and(|x| x.applied)
            || number("/applied") > 0
            || out.get("copy").and_then(Value::as_bool) == Some(true),
        refused: json!({
            "command": out.pointer("/failed/command"),
            "error": out.pointer("/failed/error"),
        }),
    });
    if let Some(o) = out.as_object_mut() {
        o.insert("kept".into(), json!(id));
    }
}

/// Replays a parsed journal from entry `from`: its recovery copy (`state`), its lines, then its view settings.
/// `same`: the file is the one the edits were made on.
fn replay_from(
    s: &mut Session,
    parsed: &Parsed,
    state: Option<CopyState>,
    same: bool,
    from: usize,
) -> Result<Value, String> {
    let total: usize = parsed.entries.iter().skip(from).map(|(e, _)| e.edits()).sum();
    let mut used_copy = false;
    let mut over = None;
    if let Some(state) = state {
        over = overlay(s, state, same);
        used_copy = true;
    }
    let mut applied = 0usize;
    let mut failed = Value::Null;
    for (i, (e, by)) in parsed.entries.iter().enumerate().skip(from) {
        // a line of one person's session is the caller's
        let _by = by.clone().map(|by| crate::call_scope::author_key(Some(by)));
        let r = match e {
            Entry::Cmd { cmd, params, guids } => replayable(cmd, params).and_then(|()| {
                tape_play(guids);
                let r = s.execute(cmd, params).map(|_| ());
                tape_play_clear();
                r
            }),
            Entry::Batch { steps, guids } => steps
                .iter()
                .try_for_each(|st| replayable(&st.cmd, &st.params))
                .and_then(|()| {
                    tape_play(guids);
                    let list: Vec<(String, Value)> = steps
                        .iter()
                        .map(|st| (st.cmd.clone(), st.params.clone()))
                        .collect();
                    let r = s
                        .batch_atomic(&list)
                        .map(|_| ())
                        .map_err(|(k, e, _)| format!("batch step {k}: {e}"));
                    tape_play_clear();
                    r
                }),
        };
        match r {
            Ok(()) => applied = applied.saturating_add(e.edits()),
            Err(err) => {
                let cmd = match e {
                    Entry::Cmd { cmd, .. } => cmd.clone(),
                    Entry::Batch { .. } => "batch".into(),
                };
                failed = json!({"index": i, "command": cmd, "error": err});
                break;
            }
        }
    }
    let view = parsed
        .view
        .as_ref()
        .map_or_else(|| json!({"applied": 0, "errors": []}), |v| apply_view(s, v));
    let data = parsed.data.as_ref().map_or_else(
        || json!({"restored": [], "kept": [], "errors": []}),
        |d| apply_data(s, d),
    );
    Ok(json!({
        "applied": applied,
        "total": total,
        "complete": failed.is_null(),
        "failed": failed,
        "copy": used_copy,
        // what another program changed in the file and the recovered edits change too: theirs is still in the file
        "over": over,
        "view": view,
        "data": data,
        "dirty": s.dirty,
        "report_dirty": s.report_dirty,
    }))
}

/// Puts the journal's view settings back through the `view.*` commands (each that differs):
/// `{applied, errors}`.
fn apply_view(s: &mut Session, v: &Value) -> Value {
    let now = view_json(s);
    let mut steps: Vec<(&str, Value)> = Vec::new();
    let differs = |k: &str| v.get(k).is_some_and(|x| now.get(k) != Some(x));
    if differs("ui_language")
        && let Some(lang) = v.get("ui_language").and_then(Value::as_str)
    {
        steps.push(("view.set_language", json!({"ui_language": lang})));
    }
    if differs("culture") {
        let c = v.get("culture").and_then(Value::as_str);
        steps.push(("view.set_culture", json!({"culture": c})));
    }
    if differs("as_of") {
        let a = v.get("as_of").and_then(Value::as_str);
        steps.push(("view.set_as_of", json!({"as_of": a})));
    }
    if differs("page")
        && let Some(page) = v.get("page").and_then(Value::as_str)
    {
        steps.push(("view.interact", json!({"action": "page", "page": page})));
    }
    let mut applied = 0usize;
    let mut errors = Vec::new();
    for (cmd, params) in steps {
        match s.execute(cmd, &params) {
            Ok(_) => applied = applied.saturating_add(1),
            Err(e) => errors.push(json!({"command": cmd, "error": e})),
        }
    }
    json!({"applied": applied, "errors": errors})
}

/// Puts the journal's data sources back (`data_root`, `cache_abf`) where the session has none
/// of its own: `{restored, kept, errors}` (`kept`: the session was opened with another one, which
/// stays). A folder or file that is gone, or outside a server's workspace, is an error and is not
/// set: the tables reading it show no data until it is given again.
fn apply_data(s: &mut Session, d: &Value) -> Value {
    let mut restored: Vec<&str> = Vec::new();
    let mut kept: Vec<&str> = Vec::new();
    let mut errors: Vec<Value> = Vec::new();
    let server = s.server_config().cloned();
    let inside = |p: &Path| server.as_ref().is_none_or(|c| c.contains(p));
    if let Some(p) = d.get("cache_abf").and_then(Value::as_str).map(PathBuf::from) {
        match &s.cache_abf {
            Some(cur) if *cur == p => {}
            Some(_) => kept.push("cache_abf"),
            None if !p.is_file() => errors.push(json!({"name": "cache_abf",
                "error": "the cache file these edits read their data from is gone"})),
            None if !inside(&p) => errors.push(json!({"name": "cache_abf",
                "error": "the cache file these edits read their data from is outside the workspace"})),
            None => {
                // through the command, with its checks (a PBIP project, a readable file)
                let given = match &server {
                    Some(c) => p
                        .strip_prefix(c.root())
                        .map(|r| r.to_string_lossy().replace('\\', "/"))
                        .unwrap_or_default(),
                    None => p.to_string_lossy().into_owned(),
                };
                match s.execute("file.set_cache_abf", &json!({"cache_abf": given})) {
                    Ok(_) => restored.push("cache_abf"),
                    Err(e) => errors.push(json!({"name": "cache_abf", "error": e})),
                }
            }
        }
    }
    if let Some(p) = d.get("data_root").and_then(Value::as_str).map(PathBuf::from) {
        match &s.data_root {
            Some(cur) if *cur == p => {}
            Some(_) => kept.push("data_root"),
            None if !p.is_dir() => errors.push(json!({"name": "data_root",
                "error": "the data folder these edits read files from is gone"})),
            None if !inside(&p) => errors.push(json!({"name": "data_root",
                "error": "the data folder these edits read files from is outside the workspace"})),
            None => {
                s.data_root = Some(p);
                s.preview.revised();
                restored.push("data_root");
            }
        }
    }
    // the recovered session's own journal keeps them
    note_view(s);
    json!({"restored": restored, "kept": kept, "errors": errors})
}

/// Only commands journaled as lines replay (never a file, network or recovery command, even
/// from a tampered journal).
fn replayable(cmd: &str, params: &Value) -> Result<(), String> {
    if crate::rich::reads_file(cmd, params) {
        return Err(format!("`{cmd}` reading a file is not replayed from a journal"));
    }
    match find_command(cmd) {
        Some(c) if c.replay == Replay::Exact => Ok(()),
        Some(_) => Err(format!("`{cmd}` is not replayed from a journal")),
        None => Err(format!("unknown command `{cmd}`")),
    }
}

fn read_copy(path: &Path) -> Result<CopyState, String> {
    let f = File::open(path).map_err(|e| format!("the recovery copy: {e}"))?;
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if len > MAX_COPY_BYTES {
        return Err("the recovery copy is too large".into());
    }
    let state: CopyState = serde_json::from_reader(std::io::BufReader::new(f))
        .map_err(|e| format!("the recovery copy cannot be read: {e}"))?;
    if state.bicraft_recovery_copy != JOURNAL_VERSION {
        return Err("the recovery copy is of another version".into());
    }
    Ok(state)
}

/// Puts a recovery copy into the session as one undo step, then copies it into this session's
/// journal. In a file that is not the one the edits were made on (`same` is `false`), they come beside what
/// another program changed in it; answers what both changed, where the recovered edit is kept.
fn overlay(s: &mut Session, mut state: CopyState, same: bool) -> Option<String> {
    with_bytes(state.report.as_mut(), &state.resources, &[]);
    let base = state.base.take().filter(|_| !same);
    let mut over = None;
    if let Some(mut base) = base {
        with_bytes(base.report.as_mut(), &base.resources, &state.resources);
        over = on_the_file_now(s, base, &mut state);
    }
    let before = crate::history::before(s, "recovery.apply", false);
    s.model = state.model;
    s.report = state.report;
    s.model_error = state.model_error;
    s.report_error = state.report_error;
    s.dirty = state.dirty || !state.report_dirty;
    s.report_dirty = state.report_dirty;
    crate::history::after(s, "recovery.apply", before, true);
    s.revision = s.revision.saturating_add(1);
    s.preview.revised();
    write_copy(s);
    over
}

/// Makes `state`, whose edits were made on `base`, the open file with these edits. What both changed is the
/// edits', and is answered.
fn on_the_file_now(s: &Session, base: CopyBase, state: &mut CopyState) -> Option<String> {
    use crate::history_merge::{self as merge, Mine, unchosen};
    let recovered = |_: &str| Some(false);
    let mut both = Vec::new();
    let mut settle = |why: String| both.push(merge::as_file(why));
    // (a part that does not read here, or did not there, is the copy's)
    if let (Some(from), Some(to), Some(cur)) = (base.model, state.model.clone(), s.model.clone()) {
        let (from, to, cur) = (Some(Arc::new(from)), Some(Arc::new(to)), Some(Arc::new(cur)));
        let made = |mine: Mine<'_>| merge::model(&from, &to, &cur, mine);
        let merged = made(&unchosen).or_else(|why| {
            settle(why);
            made(&recovered)
        });
        state.model = merged.unwrap_or(to).map(Arc::unwrap_or_clone);
    }
    if let (Some(from), Some(to), Some(cur)) = (base.report, state.report.clone(), s.report.clone()) {
        let (from, to, cur) = (Some(Arc::new(from)), Some(Arc::new(to)), Some(Arc::new(cur)));
        let made = |mine: Mine<'_>| merge::report(&from, &to, &cur, mine);
        let merged = made(&unchosen).or_else(|why| {
            settle(why);
            made(&recovered)
        });
        state.report = merged.unwrap_or(to).map(Arc::unwrap_or_clone);
    }
    // the session's flags are against the file as it is now
    let model_as_file = state.model == s.model;
    let report_as_file = state.report == s.report;
    state.dirty = !model_as_file;
    state.report_dirty = !report_as_file;
    (!both.is_empty()).then(|| both.join("; "))
}

impl Session {
    /// Turns auto-recovery on (or off with `None`) for this session; a file already open gets
    /// its journal base now. Off by default (the CLI, tests and private sessions never journal).
    pub fn set_recovery(&mut self, cfg: Option<RecoveryConfig>) {
        instance_started_ms();
        drop_writer(self, !dirty(self));
        self.recovery.cfg = cfg;
        if self.recovery.cfg.is_some() {
            set_base(self);
        } else {
            self.recovery.base = None;
        }
        refresh_offers(self);
    }

    pub fn recovery_config(&self) -> Option<&RecoveryConfig> {
        self.recovery.cfg.as_ref()
    }

    /// Whether another session let go of a journal of the open file, or took one away, since its offers were read:
    /// [`Session::recovery_look_again`] has something to read.
    pub fn recovery_changed(&self) -> bool {
        free(self) != self.recovery.free
    }

    /// Reads the offers for the open file again when [`Session::recovery_changed`], as the edits of a session that is
    /// gone since the file was opened are now free; whether the offers are others.
    pub fn recovery_look_again(&mut self) -> bool {
        if !self.recovery_changed() {
            return false;
        }
        let before = std::mem::take(&mut self.recovery.offers);
        refresh_offers(self);
        self.recovery.offers != before
    }

    /// This session's journal file, once it has one.
    pub fn recovery_journal(&self) -> Option<PathBuf> {
        self.recovery.writer.as_ref().map(|w| w.path.clone())
    }

    /// A handle of the journal this session writes, for tests that read it meanwhile: Windows lets nobody else read
    /// a locked file. What is read from the start to the end leaves the place where the session writes next.
    #[doc(hidden)]
    pub fn recovery_journal_file(&self) -> Option<File> {
        self.recovery.writer.as_ref()?.file.try_clone().ok()
    }

    /// The last journal write error, if any (the snapshot's `recovery.error`).
    pub fn recovery_error(&self) -> Option<&str> {
        self.recovery.error.as_deref()
    }

    /// A clean close: the user chose to drop the unsaved edits, so the journal goes. (Dropping
    /// the session without this keeps it for recovery.)
    pub fn recovery_close(&mut self) {
        drop_writer(self, true);
        self.recovery.base = None;
    }

    /// Syncs the journal to disk now (a host about to stop).
    pub fn recovery_flush(&mut self) {
        if let Some(w) = self.recovery.writer.as_mut() {
            let _ = w.file.sync_data();
            w.unsynced = 0;
        }
    }

    /// This session's unsaved edits, read from its own journal, for a replay onto a new copy of
    /// its file ([`Session::recovery_rebase`]; docs/dev/recovery.md, "Rebasing onto a new file").
    /// `Err` says why they cannot be replayed there: auto-recovery off, a model never saved, no
    /// journal or a journal write error, or a recovery copy in the journal (an edit with outside
    /// inputs, an undo past the save, the size cap), which holds a whole model, not edits.
    pub fn recovery_pending(&mut self) -> Result<PendingEdits, String> {
        if self.recovery.cfg.is_none() {
            return Err("auto-recovery is off, so the edits have no journal to replay".into());
        }
        if untitled_base(self) {
            return Err("a model never saved has no file to replay its edits onto".into());
        }
        if let Some(e) = &self.recovery.error {
            return Err(format!("the journal of the edits is incomplete ({e})"));
        }
        let Some(w) = self.recovery.writer.as_mut() else {
            return Err("the edits have no journal".into());
        };
        if w.copy {
            return Err(
                "the edits include a full recovery copy (an import, a refresh, an undo past the save or a long journal), which cannot be replayed onto another file"
                    .into(),
            );
        }
        w.file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        let text = read_bounded(&mut w.file, w.bytes.min(MAX_READ_BYTES));
        w.file.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
        let parsed = parse(&text?)?;
        if parsed.copy.is_some() {
            return Err(
                "the edits include a full recovery copy, which cannot be replayed onto another file".into(),
            );
        }
        if parsed.entries.is_empty() {
            return Err("the journal holds none of the unsaved edits".into());
        }
        Ok(PendingEdits { parsed })
    }

    /// Replays `pending`, the unsaved edits of `old` ([`Session::recovery_pending`]), onto this
    /// session, which has just opened the new copy of the same file: each command its own undo
    /// step and journaled again here, stopping at the first that fails, as `recovery.apply`
    /// does. When all applied, `old`'s journal goes; otherwise `old` keeps its journal with a
    /// recovery copy of its model and report (`kept`: its id), which this session offers, so the
    /// edits that did not apply are not lost. Answers `{applied, total, complete, failed,
    /// not_applied, kept, view, dirty, report_dirty}`.
    pub fn recovery_rebase(&mut self, old: &mut Session, pending: &PendingEdits) -> Value {
        let mut out = replay_from(self, &pending.parsed, None, false, 0)
            .unwrap_or_else(|e| json!({"applied": 0, "complete": false, "failed": {"index": 0, "error": e}}));
        let complete = out.get("complete").and_then(Value::as_bool) == Some(true);
        let failed_at = out
            .pointer("/failed/index")
            .and_then(Value::as_u64)
            .and_then(|i| usize::try_from(i).ok());
        let not_applied: Vec<Value> = match failed_at {
            Some(i) if !complete => pending
                .parsed
                .entries
                .iter()
                .skip(i)
                .map(|(e, _)| match e {
                    Entry::Cmd { cmd, .. } => json!({"command": cmd}),
                    Entry::Batch { steps, .. } => json!({
                        "command": "batch",
                        "steps": steps.iter().map(|s| s.cmd.as_str()).collect::<Vec<_>>(),
                    }),
                })
                .collect(),
            _ => Vec::new(),
        };
        let kept = if complete {
            old.recovery_close();
            Ok(None)
        } else {
            // the edited model as it was, offered for recovery once `old` lets its journal go
            write_copy(old);
            let kept = match &old.recovery.error {
                None => Ok(old.recovery.name()),
                Some(e) => Err(e.clone()),
            };
            drop_writer(old, false);
            old.recovery.base = None;
            refresh_offers(self);
            kept
        };
        if let Some(o) = out.as_object_mut() {
            o.insert("total".into(), json!(pending.len()));
            o.insert("not_applied".into(), Value::Array(not_applied));
            match kept {
                Ok(k) => o.insert("kept".into(), json!(k)),
                Err(e) => o.insert("kept_error".into(), json!(e)),
            };
        }
        out
    }
}

/// A session's unsaved edits as journal lines ([`Session::recovery_pending`]).
pub struct PendingEdits {
    parsed: Parsed,
}

impl PendingEdits {
    /// No edit: a session with nothing unsaved but the text of its tabs, which no journal keeps.
    pub fn none() -> Self {
        Self {
            parsed: Parsed::default(),
        }
    }

    /// How many edits (a batch counts its steps).
    pub fn len(&self) -> usize {
        self.parsed.entries.iter().map(|(e, _)| e.edits()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.parsed.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tempdir::TempDir;

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
    }

    fn measure(s: &mut Session, name: &str) {
        run(
            s,
            "measure.add",
            json!({"table": "T", "name": name, "expression": "1"}),
        );
    }

    /// The disk is full for one line (the journal is a file that takes none), then is not: the
    /// edit whose line is missing comes back with the others.
    #[test]
    fn an_edit_the_journal_could_not_take_is_in_the_next_copy() {
        let dir = TempDir::new("recovery-full");
        let mut s = Session::new();
        run(&mut s, "project.new", json!({"dir": dir.path(), "name": "Shop"}));
        run(&mut s, "table.import", json!({"name": "T", "csv": "A\n1\n"}));
        run(&mut s, "file.save", json!({}));
        drop(s);
        let cfg = RecoveryConfig::new(dir.join("recovery"));
        let open = || {
            let mut s = Session::new();
            s.set_recovery(Some(cfg.clone()));
            run(&mut s, "file.open", json!({"path": dir.join("Shop.pbip")}));
            s
        };
        let mut s = open();
        measure(&mut s, "One");
        let w = s.recovery.writer.as_mut().unwrap();
        let read_only = File::open(&w.path).unwrap();
        let file = std::mem::replace(&mut w.file, read_only);
        measure(&mut s, "Two");
        assert!(s.recovery.error.is_some());
        s.recovery.writer.as_mut().unwrap().file = file;
        measure(&mut s, "Three");
        assert!(s.recovery.error.is_none());
        measure(&mut s, "Four");
        drop(s);

        let mut s = open();
        run(&mut s, "recovery.apply", json!({}));
        let names: Vec<_> = s.model.as_ref().unwrap().tables[0]
            .measures
            .iter()
            .map(|m| m.name.as_str())
            .collect();
        assert_eq!(names, ["One", "Two", "Three", "Four"]);
    }

    /// The edits that another session of the file held as it was opened are offered once that session is gone, without
    /// opening the file again; those it saved, or dropped, are not.
    #[test]
    fn edits_held_at_the_opening_are_offered_once_free() {
        let dir = TempDir::new("recovery-held");
        let mut s = Session::new();
        run(&mut s, "project.new", json!({"dir": dir.path(), "name": "Shop"}));
        run(&mut s, "table.import", json!({"name": "T", "csv": "A\n1\n"}));
        run(&mut s, "file.save", json!({}));
        drop(s);
        let cfg = RecoveryConfig::new(dir.join("recovery"));
        let open = || {
            let mut s = Session::new();
            s.set_recovery(Some(cfg.clone()));
            run(&mut s, "file.open", json!({"path": dir.join("Shop.pbip")}));
            s
        };
        let offers = |s: &mut Session| {
            let list = run(s, "recovery.list", json!({}));
            list["offers"].as_array().unwrap().len()
        };
        // one that holds edits as the file opens, one that makes its edits after
        for late in [false, true] {
            let mut other = open();
            let mut s = if late {
                let s = open();
                measure(&mut other, "Late");
                s
            } else {
                measure(&mut other, "Early");
                open()
            };
            assert_eq!((offers(&mut s), s.recovery_look_again()), (0, false));
            drop(other);
            assert_eq!(offers(&mut s), 1, "the list");
            assert!(s.recovery_look_again());
            assert_eq!(snapshot_json(&s)["offers"].as_array().unwrap().len(), 1);
            assert!(!s.recovery_look_again(), "once");
            run(&mut s, "recovery.apply", json!({}));
            s.recovery_close();
        }
        let mut other = open();
        measure(&mut other, "Dropped");
        let mut s = open();
        other.recovery_close();
        assert_eq!((offers(&mut s), s.recovery_look_again()), (0, false));
    }

    /// A process stopped while it wrote a copy, at every point of it: the journal still names a
    /// copy that is there, and what is left of the other one goes.
    #[test]
    fn a_copy_cut_short_leaves_the_journal_before_it() {
        let dir = TempDir::new("recovery-copy-cut");
        let cfg = RecoveryConfig::new(dir.join("recovery"));
        let mut s = Session::new();
        s.set_recovery(Some(cfg.clone()));
        run(&mut s, "model.new", json!({"name": "New"}));
        run(&mut s, "table.import", json!({"name": "T", "csv": "A\n1\n"}));
        measure(&mut s, "One");
        let id = s.recovery.name().unwrap();
        drop(s);
        // the copy after it was written, and the journal not restarted yet
        std::fs::write(cfg.dir.join(format!("{id}.99{COPY_EXT}")), "{}").unwrap();
        std::fs::write(cfg.dir.join(format!("{id}.100{COPY_EXT}{TMP_SUFFIX}")), "{").unwrap();
        // and the leftovers of a journal that is gone
        let gone = id.replace(|c: char| c.is_ascii_hexdigit(), "0");
        std::fs::write(cfg.dir.join(format!("{gone}.3{COPY_EXT}")), "{}").unwrap();
        // and a journal cut before its first line, once no session can be about to write it
        let empty = File::create(cfg.dir.join(gone.replace("0-", "1-") + JOURNAL_EXT)).unwrap();
        let minutes_ago = std::time::SystemTime::now() - Duration::from_secs(300);
        empty.set_modified(minutes_ago).unwrap();
        let mut s = Session::new();
        s.set_recovery(Some(cfg.clone()));
        let list = run(&mut s, "recovery.list", json!({"all": true}));
        assert_eq!(list["offers"][0]["recoverable"], true, "{list}");
        run(&mut s, "recovery.apply", json!({"id": id}));
        assert!(s.model.as_ref().unwrap().tables[0].measures[0].name == "One");
        s.recovery_close();
        assert_eq!(std::fs::read_dir(&cfg.dir).unwrap().count(), 0);
    }
}
