//! What BIcraft keeps on this computer for this user between two sessions, in one place
//! (`docs/dev/memory-and-files.md`, "What is kept on this computer"): the tables loaded, the aggregations, what
//! reports last showed, which files were checked and what the refreshes of reports read. Each kind has its folder,
//! its writer and its reader (`preview_kept.rs`, `preview_eval_aggs_disk.rs`, `preview_last.rs`,
//! `preview_store_known.rs`, `refresh_kept.rs`); this module says for all of them where that folder is and whether
//! anything is kept there, keeps them together within one size, removes what lost its source, and is the
//! command `view.kept`.
//!
//! Role: describe cache-file
//!
//! - **Nothing is kept** where the user said so ([`Home::set_off`]), in a portable copy, in a server's session, nor
//!   inside a Git repository; a variable that names the kind's folder says otherwise for the last three.
//! - **One limit** ([`Home::limit`]) for all the kinds: past it the files used longest ago go first, whatever they
//!   are ([`Home::tidy`]). A kind may have a smaller one of its own, by its variable. 30 days unused, a file goes.
//! - **A file does not outlive what it was made of**: it names the files it came from, and goes once one of them is not there
//!   any more or is closed to this user ([`Home::sweep`]).

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use crate::params::{allow, opt_bool, opt_str};
use crate::preview::{aggs_sources, kept, last};
use crate::{Session, Source};

/// The most the kinds take together when nothing says otherwise.
const DEFAULT_LIMIT: u64 = 8 << 30;
/// The variable that sets it, in MiB.
const LIMIT_VARIABLE: &str = "BICRAFT_KEPT_MAX_MB";
/// The setting's file, in the settings folder: a number of MiB.
const LIMIT_FILE: &str = "kept-limit-mb";
/// The largest limit the command takes, in MiB (1 TiB).
const MAX_LIMIT_MB: u64 = 1 << 20;
/// A file no session used for this long is removed.
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);
/// A temporary file older than this was left by a writer that stopped.
const TMP_AGE: Duration = Duration::from_secs(24 * 3600);

/// The extension of the facts of columns, kept with the aggregations and named as them.
pub(crate) const FACTS_EXT: &str = "facts";

/// The kinds of things kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Kind {
    /// The rows of the tables queries loaded.
    Tables,
    /// The sums and counts made ahead for a report, and those of whole columns.
    Aggregations,
    /// What a window on a report last showed.
    LastState,
    /// The files read whole and found right.
    CheckedFiles,
    /// What the tables of the PBIX files refreshed were read from.
    Refreshes,
}

/// Their names in the command, in the order of [`Kind::ALL`].
pub(crate) const KINDS: &[&str] = &[
    "tables",
    "aggregations",
    "last_state",
    "checked_files",
    "refreshes",
];

impl Kind {
    pub const ALL: [Kind; 5] = [
        Kind::Tables,
        Kind::Aggregations,
        Kind::LastState,
        Kind::CheckedFiles,
        Kind::Refreshes,
    ];

    fn id(self) -> &'static str {
        match self {
            Kind::Tables => "tables",
            Kind::Aggregations => "aggregations",
            Kind::LastState => "last_state",
            Kind::CheckedFiles => "checked_files",
            Kind::Refreshes => "refreshes",
        }
    }

    fn named(id: &str) -> Option<Kind> {
        Self::ALL.into_iter().find(|k| k.id() == id)
    }

    /// What it is for, for who reads the command's answer.
    fn purpose(self) -> &'static str {
        match self {
            Kind::Tables => {
                "the rows of tables loaded from local files, to open a project without loading them again"
            }
            Kind::Aggregations => "sums and counts of the data, to answer a report's visuals sooner",
            Kind::LastState => {
                "the page, the slicers and the values a report last showed, to show them while its data loads"
            }
            Kind::CheckedFiles => {
                "checksums of the files read whole and found right, to answer before reading them whole again"
            }
            Kind::Refreshes => {
                "which files the tables of a report were read from, to refresh only those whose files changed"
            }
        }
    }

    /// Its folder, in the user's cache folder.
    fn folder(self) -> &'static str {
        match self {
            Kind::Tables => "tables",
            Kind::Aggregations => "aggregations",
            Kind::LastState => "last-state",
            Kind::CheckedFiles => "checked-files",
            Kind::Refreshes => "refreshes",
        }
    }

    /// The variable that names another folder, or keeps nothing (`off`).
    fn variable(self) -> &'static str {
        match self {
            Kind::Tables => "BICRAFT_TABLE_CACHE",
            Kind::Aggregations => "BICRAFT_AGG_CACHE",
            Kind::LastState => "BICRAFT_LAST_STATE",
            Kind::CheckedFiles => "BICRAFT_CHECKED_FILES",
            Kind::Refreshes => "BICRAFT_REFRESH_CACHE",
        }
    }

    /// The most this kind takes, in bytes, when its variable (`…_MAX_MB`) says so.
    fn own_limit(self) -> Option<u64> {
        megabytes(&format!("{}_MAX_MB", self.variable()))
    }

    /// The extension of its files.
    fn ext(self) -> &'static str {
        match self {
            Kind::Tables => "rows",
            Kind::Aggregations => "aggs",
            Kind::LastState => "last",
            Kind::CheckedFiles => "checked",
            Kind::Refreshes => "reads",
        }
    }

    /// The file of this kind named `name` (hexadecimal digits) in `dir`.
    pub fn file(self, dir: &Path, name: &str) -> PathBuf {
        dir.join(format!("{name}.{}", self.ext()))
    }

    /// The setting's file, in the settings folder: there when nothing of the kind is to be kept.
    fn off_file(self) -> String {
        format!("{}-off", self.folder())
    }

    /// The files the content of `path`, a file of this kind, came from; `None` when it is not one that can be read. A record of a
    /// checked file has neither its path nor anything it holds: it goes with its age.
    fn sources(self, path: &Path) -> Option<Vec<String>> {
        match self {
            Kind::Tables => kept::sources_of(path),
            Kind::Aggregations => aggs_sources(path),
            Kind::LastState => last::sources_of(path),
            Kind::CheckedFiles => Some(Vec::new()),
            Kind::Refreshes => crate::refresh_kept::sources_of(path),
        }
    }
}

fn megabytes(variable: &str) -> Option<u64> {
    let mb = bicraft_env::var(variable).ok()?.trim().parse::<u64>().ok()?;
    Some(mb.saturating_mul(1 << 20))
}

/// Why a kind is not kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    /// The user's setting.
    Setting,
    /// Its variable says `off`.
    Variable,
    Server,
    Portable,
    /// The folder would be inside a Git repository.
    Git,
    /// This user has no cache folder.
    NoFolder,
}

impl Why {
    fn id(self) -> &'static str {
        match self {
            Why::Setting => "setting",
            Why::Variable => "variable",
            Why::Server => "server",
            Why::Portable => "portable",
            Why::Git => "git",
            Why::NoFolder => "no_folder",
        }
    }
}

/// Where a session keeps things.
#[derive(Debug, Clone, Default)]
pub(crate) struct Home {
    /// The folder that holds every kind's and the settings (a test's); `None`: this user's own.
    base: Option<PathBuf>,
    /// The session is a server's.
    server: bool,
}

/// A file kept.
struct Entry {
    used: SystemTime,
    len: u64,
    kind: Kind,
    /// Being written, or left so.
    temporary: bool,
    path: PathBuf,
}

/// How many files, and their bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Size {
    pub files: u64,
    pub bytes: u64,
}

impl Size {
    fn add(&mut self, len: u64) {
        self.files = self.files.saturating_add(1);
        self.bytes = self.bytes.saturating_add(len);
    }

    pub fn json(self) -> Value {
        json!({"files": self.files, "bytes": self.bytes})
    }
}

impl Home {
    /// A home of its own, for a test.
    #[cfg(test)]
    pub fn in_folder(folder: PathBuf) -> Home {
        Home {
            base: Some(folder),
            server: false,
        }
    }

    /// Where the files of `kind` are, whether the setting keeps any or not.
    fn place(&self, kind: Kind) -> Result<PathBuf, Why> {
        if let Some(b) = &self.base {
            return if self.server {
                Err(Why::Server)
            } else {
                Ok(b.join(kind.folder()))
            };
        }
        if cfg!(test) {
            return Err(Why::NoFolder);
        }
        let said = bicraft_env::var_os(kind.variable()).filter(|v| !v.is_empty());
        let portable = matches!(bicraft_env::placement(), bicraft_env::Placement::Portable { .. });
        let cache = bicraft_env::app_dir(bicraft_env::Folder::Cache);
        placed(said, self.server, portable, cache.map(|c| c.join(kind.folder())))
    }

    /// The folder `kind` is kept in now, or why it is not.
    fn state(&self, kind: Kind) -> Result<PathBuf, Why> {
        let dir = self.place(kind)?;
        if self.is_off(kind) {
            Err(Why::Setting)
        } else {
            Ok(dir)
        }
    }

    /// The folder to keep things of `kind` in; `None`: nothing is.
    pub fn dir(&self, kind: Kind) -> Option<PathBuf> {
        self.state(kind).ok()
    }

    /// The folder the settings are in.
    fn settings(&self) -> Option<PathBuf> {
        match &self.base {
            Some(b) => Some(b.clone()),
            None if cfg!(test) => None,
            None => bicraft_env::app_dir(bicraft_env::Folder::Config),
        }
    }

    fn is_off(&self, kind: Kind) -> bool {
        self.settings().is_some_and(|d| d.join(kind.off_file()).exists())
    }

    /// Writes file `name` of the settings, or removes it (`None`).
    fn set(&self, name: &str, content: Option<&[u8]>) -> Result<(), String> {
        let dir = self
            .settings()
            .ok_or("this user has no settings folder: set the BICRAFT_ variables instead")?;
        let file = dir.join(name);
        let done = match content {
            Some(c) => bicraft_env::files::create_dirs(&dir)
                .and_then(|_made| bicraft_env::files::replace_private(&file, c)),
            None => match std::fs::remove_file(&file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            },
        };
        done.map_err(|e| format!("{}: {}", file.display(), bicraft_env::files::explain(&e)))
    }

    fn set_off(&self, kind: Kind, off: bool) -> Result<(), String> {
        self.set(&kind.off_file(), off.then_some(b""))
    }

    /// The most all the kinds take together, in bytes, and what says so.
    fn limit(&self) -> (u64, &'static str) {
        if self.base.is_none()
            && let Some(n) = megabytes(LIMIT_VARIABLE)
        {
            return (n, "variable");
        }
        let set = self
            .settings()
            .and_then(|d| std::fs::read_to_string(d.join(LIMIT_FILE)).ok())
            .and_then(|t| t.trim().parse::<u64>().ok())
            .filter(|mb| (1..=MAX_LIMIT_MB).contains(mb));
        match set {
            Some(mb) => (mb.saturating_mul(1 << 20), "setting"),
            None => (DEFAULT_LIMIT, "default"),
        }
    }

    /// The most one file of `kind` may take, in bytes.
    pub fn most(&self, kind: Kind) -> u64 {
        let all = self.limit().0;
        kind.own_limit().map_or(all, |own| own.min(all))
    }

    /// Readies `dir` for a file of `kind`; `None` when it cannot be written for this user alone, or the user
    /// turned the kind off since the file was begun.
    pub fn ready(&self, kind: Kind, dir: &Path) -> Option<()> {
        if self.is_off(kind) {
            return None;
        }
        create_private(dir).or_else(|| self.close(kind, dir))
    }

    /// Closes `dir` to others when it is this user's own folder of `kind`: versions up to 0.15.2 made it with the
    /// system's usual rights, which let a group write in it on many systems. What is there goes, since others could
    /// have written it. A folder a variable names stays as its user made it.
    fn close(&self, kind: Kind, dir: &Path) -> Option<()> {
        let named = || bicraft_env::var_os(kind.variable()).is_some_and(|v| !v.is_empty());
        if self.base.is_none() && named() {
            return None;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).ok()?;
        }
        for f in Self::files(kind, dir) {
            std::fs::remove_file(&f.path).ok()?;
        }
        private(dir).then_some(())
    }

    /// The files of `kind` in `dir`.
    fn files(kind: Kind, dir: &Path) -> impl Iterator<Item = Entry> {
        let list = std::fs::read_dir(dir).into_iter().flatten().flatten();
        list.filter_map(move |e| {
            let path = e.path();
            let temporary = temporary(kind, path.file_name()?.to_str()?)?;
            let m = e.metadata().ok().filter(std::fs::Metadata::is_file)?;
            Some(Entry {
                used: m.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                len: m.len(),
                kind,
                temporary,
                path,
            })
        })
    }

    /// After `written`, a file of `kind`, was: removes what nobody used for long, then, past the limits, what was used longest
    /// ago; never `written`.
    pub fn tidy(&self, kind: Kind, written: &Path) {
        // (the folder written in, should it not be the one of now)
        let folders = Kind::ALL.into_iter().filter_map(|k| match written.parent() {
            Some(dir) if k == kind => Some((k, dir.to_path_buf())),
            _ => Some((k, self.place(k).ok()?)),
        });
        self.trim(&folders.collect::<Vec<_>>(), Some(written), SystemTime::now());
        self.sweep_behind();
    }

    fn trim(&self, folders: &[(Kind, PathBuf)], written: Option<&Path>, now: SystemTime) {
        let mut files: Vec<Entry> = folders.iter().flat_map(|(k, d)| Self::files(*k, d)).collect();
        files.retain(|f| {
            let age = now.duration_since(f.used).unwrap_or_default();
            let old = age > if f.temporary { TMP_AGE } else { MAX_AGE };
            let goes = old && written != Some(&*f.path) && std::fs::remove_file(&f.path).is_ok();
            !goes
        });
        files.sort_by(|a, b| (a.used, &a.path).cmp(&(b.used, &b.path)));
        for kind in Kind::ALL {
            if let Some(own) = kind.own_limit() {
                within(&mut files, own, written, |f| f.kind == kind);
            }
        }
        within(&mut files, self.limit().0, written, |_| true);
    }

    /// [`Home::sweep`] on a thread nobody waits for: a source may be on a computer that does not answer. Once in the
    /// life of the process for this user's own folders.
    pub fn sweep_behind(&self) {
        static DONE: AtomicBool = AtomicBool::new(false);
        if self.base.is_none() && (cfg!(test) || DONE.swap(true, Ordering::Relaxed)) {
            return;
        }
        let home = self.clone();
        let _ = std::thread::Builder::new()
            .name("kept-sweep".into())
            .spawn(move || home.sweep());
    }

    /// Removes the files whose source is not there any more, or that this user may no longer read, and
    /// those no version of now can read.
    pub fn sweep(&self) {
        for kind in Kind::ALL {
            let dir = match self.place(kind) {
                Ok(dir) => dir,
                Err(why) => {
                    let own =
                        bicraft_env::app_dir(bicraft_env::Folder::Cache).filter(|_| self.base.is_none());
                    Self::leave_nothing(kind, why, own.map(|c| c.join(kind.folder())));
                    continue;
                }
            };
            for f in Self::files(kind, &dir).filter(|f| !f.temporary) {
                let stays = kind
                    .sources(&f.path)
                    .is_some_and(|s| !s.iter().any(|p| lost(Path::new(p))));
                if !stays {
                    let _ = std::fs::remove_file(&f.path);
                }
            }
        }
    }

    /// Removes from `own`, the folder of `kind` beside a portable copy, what versions up to 0.15.2 kept there: this one keeps
    /// nothing in it, so nothing else would. A server's or another reason's folder is also that of this user's window.
    fn leave_nothing(kind: Kind, why: Why, own: Option<PathBuf>) {
        for f in own
            .iter()
            .filter(|_| why == Why::Portable)
            .flat_map(|d| Self::files(kind, d))
        {
            let _ = std::fs::remove_file(&f.path);
        }
    }

    /// Removes everything kept of `kind`; how much there was.
    pub fn clear(&self, kind: Kind) -> (Option<PathBuf>, Size) {
        let dir = self.place(kind).ok();
        let mut gone = Size::default();
        for f in dir.iter().flat_map(|d| Self::files(kind, d)) {
            if std::fs::remove_file(&f.path).is_ok() {
                gone.add(f.len);
            }
        }
        (dir, gone)
    }
}

/// The folder of a kind whose variable is `said`, in a server's session or not, a portable copy or not; `own`: this
/// user's.
fn placed(
    said: Option<OsString>,
    server: bool,
    portable: bool,
    own: Option<PathBuf>,
) -> Result<PathBuf, Why> {
    if let Some(v) = said {
        let off = v
            .to_str()
            .is_some_and(|t| matches!(t.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false"));
        return if off {
            Err(Why::Variable)
        } else {
            Ok(PathBuf::from(v))
        };
    }
    if server {
        return Err(Why::Server);
    }
    if portable {
        return Err(Why::Portable);
    }
    let dir = own.ok_or(Why::NoFolder)?;
    if in_git(&dir) { Err(Why::Git) } else { Ok(dir) }
}

/// Removes files `which` names, the first ones first, until they take `limit` bytes at most.
fn within(files: &mut Vec<Entry>, limit: u64, written: Option<&Path>, which: impl Fn(&Entry) -> bool) {
    let mut total = files
        .iter()
        .filter(|f| which(f))
        .map(|f| f.len)
        .fold(0, u64::saturating_add);
    files.retain(|f| {
        let goes = total > limit
            && which(f)
            && !f.temporary
            && written != Some(&*f.path)
            && std::fs::remove_file(&f.path).is_ok();
        if goes {
            total = total.saturating_sub(f.len);
        }
        !goes
    });
}

/// Whether file `name` of a folder is one of `kind`, and a temporary one; `None`: not ours (a folder a variable names may hold
/// others).
fn temporary(kind: Kind, name: &str) -> Option<bool> {
    let (stem, ext) = name.split_once('.')?;
    let digits = if kind == Kind::Aggregations { 32 } else { 64 };
    if stem.len() != digits || !stem.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match ext.strip_prefix(kind.ext()) {
        Some("") => Some(false),
        _ if kind == Kind::Aggregations && ext == FACTS_EXT => Some(false),
        Some(bicraft_env::files::TMP_SUFFIX) => Some(true),
        _ => ext.starts_with("tmp").then_some(true),
    }
}

/// Whether this user can no longer read the file or folder at `path`. A disk or a network that does not
/// answer says nothing, nor a drive or a share that is not there (a disk unplugged on Windows).
fn lost(path: &Path) -> bool {
    use std::io::ErrorKind as E;
    let read = |p: &Path| {
        if std::fs::metadata(p)?.is_dir() {
            std::fs::read_dir(p).map(drop)
        } else {
            std::fs::File::open(p).map(drop)
        }
    };
    path.is_absolute()
        && path.ancestors().last().is_some_and(Path::exists)
        && read(path).is_err_and(|e| matches!(e.kind(), E::NotFound | E::PermissionDenied | E::NotADirectory))
}

/// Whether `dir` is inside a Git repository (a home folder kept under Git).
pub(crate) fn in_git(dir: &Path) -> bool {
    dir.ancestors().any(|d| d.join(".git").exists())
}

/// How a new file is opened: never an existing one, readable by its owner only (on Windows, what
/// the user's own `%LOCALAPPDATA%` gives its files).
pub(crate) fn owner_only() -> std::fs::OpenOptions {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        o.mode(0o600);
    }
    o
}

/// Creates `dir`, for its owner only; `None` when it cannot be, or others may write in it.
fn create_private(dir: &Path) -> Option<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        b.mode(0o700);
    }
    b.create(dir).ok()?;
    private(dir).then_some(())
}

/// Whether `dir` is this user's own and nobody else may write in it: what is read there, a session of theirs kept.
pub(crate) fn private(dir: &Path) -> bool {
    bicraft_env::scratch::is_private(dir)
}

/// The file at `path` was used now: it is kept longest.
pub(crate) fn used(path: &Path) {
    if let Ok(f) = std::fs::File::options().append(true).open(path) {
        let _ = f.set_modified(SystemTime::now());
    }
}

/// The files the session's stored data came from, whole paths: its document's, then those a project's rows are in.
pub(crate) fn came_from(s: &Session) -> Vec<String> {
    let mut out: BTreeSet<PathBuf> = BTreeSet::new();
    match &s.source {
        Some(Source::Package { path, .. }) => out.extend([path.clone()]),
        Some(Source::Project { path, project }) => {
            out.extend([path.clone()]);
            out.extend(crate::cache_abf::path(s).ok().flatten());
            out.extend(crate::refresh::readable_snapshot_path(project));
        }
        _ => {}
    }
    out.iter()
        .filter_map(|p| std::fs::canonicalize(p).ok()?.to_str().map(str::to_string))
        .collect()
}

impl Session {
    /// Keeps what this session keeps between sessions, and its settings, in `folder` instead of this user's own
    /// folders: a test that empties it touches nobody's.
    pub fn set_kept_folder(&mut self, folder: PathBuf) {
        self.kept_folder = Some(folder);
    }

    /// Where this session keeps things between sessions.
    pub(crate) fn kept_home(&self) -> Home {
        Home {
            base: self.kept_folder.clone(),
            server: self.server.is_some(),
        }
    }

    /// Forgets what is kept of `kind`, in this session and on the disk.
    pub(crate) fn forget_kept(&mut self, kind: Kind) -> (Option<PathBuf>, Size) {
        // what is being written now goes too
        match kind {
            Kind::Tables => self.kept_tables.finish(),
            Kind::LastState => self.last_state.forget(),
            // (the next save would write it again)
            Kind::Refreshes => self.refresh_reuse = None,
            Kind::Aggregations | Kind::CheckedFiles => {}
        }
        self.kept_home().clear(kind)
    }
}

/// `view.kept {kind?, keep?, forget?, limit_mb?}`: what is kept, whether it is, and how much it may take.
pub(crate) fn view_kept(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "keep", "forget", "limit_mb"])?;
    let kinds = match opt_str(p, "kind")? {
        None => Kind::ALL.to_vec(),
        Some(id) => vec![
            Kind::named(id).ok_or_else(|| format!("`kind` is one of {}, not `{id}`", KINDS.join(", ")))?,
        ],
    };
    let keep = opt_bool(p, "keep")?;
    let forget = opt_bool(p, "forget")?.unwrap_or(false);
    let limit = match p.get("limit_mb").filter(|v| !v.is_null()) {
        None => None,
        Some(v) => Some(
            v.as_u64()
                .filter(|mb| (1..=MAX_LIMIT_MB).contains(mb))
                .ok_or_else(|| format!("`limit_mb` is a whole number from 1 to {MAX_LIMIT_MB}"))?,
        ),
    };
    let home = s.kept_home();
    if let Some(mb) = limit {
        home.set(LIMIT_FILE, Some(mb.to_string().as_bytes()))?;
    }
    if let Some(keep) = keep {
        for k in &kinds {
            home.set_off(*k, !keep)?;
        }
    }
    let mut removed = Size::default();
    // turned off, nothing of before stays
    let removes = forget || keep == Some(false);
    if removes {
        for k in &kinds {
            let (_, gone) = s.forget_kept(*k);
            removed.files = removed.files.saturating_add(gone.files);
            removed.bytes = removed.bytes.saturating_add(gone.bytes);
        }
    }
    let folders: Vec<(Kind, PathBuf)> = Kind::ALL
        .into_iter()
        .filter_map(|k| Some((k, home.place(k).ok()?)))
        .collect();
    if limit.is_some() {
        home.trim(&folders, None, SystemTime::now());
    }
    let mut all = Size::default();
    let mut listed = Vec::new();
    for k in Kind::ALL {
        let mut size = Size::default();
        let place = folders.iter().find(|(of, _)| *of == k).map(|(_, d)| d);
        for f in place.iter().flat_map(|d| Home::files(k, d)) {
            size.add(f.len);
            all.add(f.len);
        }
        let state = home.state(k);
        listed.push(json!({
            "kind": k.id(),
            "for": k.purpose(),
            "keep": state.is_ok(),
            "why_not": state.err().map(Why::id),
            "folder": place.map(|d| d.display().to_string()),
            "files": size.files,
            "bytes": size.bytes,
        }));
    }
    let (bytes, by) = home.limit();
    let mut out = json!({
        "limit_mb": bytes >> 20,
        "limit_by": by,
        "files": all.files,
        "bytes": all.bytes,
        "kinds": listed,
    });
    if removes {
        out["removed"] = removed.json();
    }
    out["elsewhere"] = elsewhere(s);
    Ok(out)
}

/// What else BIcraft has on the disk for this user, none of it within the limit nor removed by `view.kept`: each
/// with the command that does.
fn elsewhere(s: &Session) -> Value {
    let recovery = match s.recovery_config() {
        Some(cfg) => Some(cfg.dir.clone()),
        // (a session without a file: the folder those of this user's windows use)
        None if s.kept_folder.is_none() => crate::RecoveryConfig::default_dir(),
        None => None,
    };
    let mut edits = Size::default();
    let journals = recovery.iter().filter_map(|d| std::fs::read_dir(d).ok());
    for f in journals.flatten().flatten() {
        if let Ok(m) = f.metadata()
            && m.is_file()
        {
            edits.add(m.len());
        }
    }
    let mut out = vec![json!({
        "what": "unsaved_edits",
        "for": "the edits not saved yet, to have them back after a crash",
        "folder": recovery.map(|d| d.display().to_string()),
        "files": edits.files,
        "bytes": edits.bytes,
        "removed_by": "recovery.discard",
    })];
    if let Some(Source::Project { project, .. }) = &s.source {
        let rows = crate::refresh::readable_snapshot_path(project);
        let bytes = rows.as_ref().and_then(|p| Some(std::fs::metadata(p).ok()?.len()));
        out.push(json!({
            "what": "project_rows",
            "for": "the rows the open project keeps beside it, from its last refresh",
            "folder": rows.as_deref().and_then(Path::parent).map(|d| d.display().to_string()),
            "files": u64::from(bytes.is_some()),
            "bytes": bytes.unwrap_or(0),
            "removed_by": "model.forget_data",
        }));
    }
    let store = s.sign_ins.store();
    out.push(json!({
        "what": "sign_ins",
        "for": "the sign-ins to data sources you asked to remember, and the proxy's password",
        "folder": store.describe(),
        "files": store.count(),
        "removed_by": "source.sign_out",
    }));
    Value::Array(out)
}

#[cfg(test)]
#[path = "kept_here_tests.rs"]
mod tests;
