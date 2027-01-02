//! The rows a project keeps from its last refresh (`refresh.rs`, `.pbi/bicraft-data.bin`), as the
//! user is told of them (gap G270): when each table was read, what makes it stale, whether git
//! would take the file, and the command that removes it.
//!
//! Role: describe data-source (import-mode)
//!
//! A table over a database or the web cannot be known unchanged without asking its source, so its
//! rows are shown with their age and read again only when asked. `model.data_state` says of each:
//! `kept`; `held` (in memory, a save writes them: `fetched.rs`); `older` (the rows shown are those of `.pbi/cache.abf`, whose table was defined otherwise, and its
//! query cannot run here: `newest_rows.rs`, G706); `query_changed` (its query, a parameter or its columns are no longer the ones the rows
//! came from: they are not shown); `other_sign_in` (they were read under another user name than
//! the one this session has for the same source, which may see other rows); `not_kept`. A query over
//! local files runs by itself once a folder is allowed (`data_root`); before that its table is
//! `not_kept` too (#50).
//!
//! The file holds no user name: [`SignIns`] keeps salted SHA-256 digests of the source and of the
//! name, enough to see that a name differs. A token has no name: it is not compared. A database
//! role or warehouse is an option of the query, so another one is a changed query.
//!
//! [`keep_out_of_git`] runs before the rows are written: without a `.gitignore` that covers
//! the file, the line is added to the project's, and nothing is written when that fails.
//!
//! [`carry`] gives a project saved as another project the rows it showed (gap G644).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use aws_lc_rs::digest::{SHA256, digest};
use bicraft_data::store::{Head, Packed, read_head};
use bicraft_model::{SemanticModel, Table};
use serde_json::{Map, Value, json};

use crate::kept_here::Kind;
use crate::newest_rows::KeptTable;
use crate::params::{allow, opt_bool, opt_str};
use crate::refresh::{OLDER_NOTE, SNAPSHOT_FILE, TableTimes, active_snapshot, read_told, snapshot_path};
use crate::{Session, Source};

/// The snapshot note with each table's fingerprint: `{table: 16 hex digits}`.
pub(crate) const TABLES_NOTE: &str = "tables";
/// The snapshot note with the sign-ins each table was read under ([`SignIns`]).
pub(crate) const SIGN_INS_NOTE: &str = "sign_ins";
/// The line of a `.gitignore` that covers the file.
const IGNORE_LINE: &str = "**/.pbi/bicraft-data.bin";
/// Largest `.gitignore` and git index read.
const MAX_GIT_FILE: u64 = 64 << 20;
/// Sources named at most.
const MAX_SOURCES: usize = 20;
/// Most sources named to the user who allows them.
const MAX_ASKED: usize = 200;

/// The user names this session gives its sources, by kind and source. Names only, in memory.
#[derive(Clone, Default)]
pub(crate) struct SourceUsers(Arc<Mutex<BTreeMap<(String, String), String>>>);

impl std::fmt::Debug for SourceUsers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SourceUsers({})", self.lock().len())
    }
}

impl SourceUsers {
    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<(String, String), String>> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Follows a `source.credentials` that succeeded: `p` its parameters, `answer` what it said.
    pub(crate) fn follow(&self, p: &Value, answer: &Value) {
        let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        let place = ["server", "url", "account", "domain"]
            .iter()
            .find_map(|k| text(answer, k));
        let (Some(kind), Some(place)) = (text(answer, "kind"), place) else {
            return;
        };
        let user = text(p, "user").filter(|u| !u.trim().is_empty());
        let stored = answer.get("stored").and_then(Value::as_bool) != Some(false);
        match user.filter(|_| stored) {
            Some(u) => self.lock().insert((kind, place), u),
            None => self.lock().remove(&(kind, place)),
        };
    }
}

/// The kind `source.credentials` and `source.sign_in` keep a connector family's credentials under.
fn credential_kind(family: &str) -> &str {
    match family {
        "odata" | "sharepoint" | "hdfs" => "web",
        "synapse" => "sqlserver",
        f => f,
    }
}

/// The account an organizational sign-in gave, once signed in.
fn account(s: &Session, kind: &str, place: &str) -> Option<String> {
    let v = s.sign_ins.status(kind, place)?;
    v.get("account").and_then(Value::as_str).map(str::to_string)
}

/// Who the session is for the sources of `family`: source → user name. The source `*` is the
/// environment's user, for the sources without one of their own.
fn users(s: &Session, family: &str) -> BTreeMap<String, String> {
    let kind = credential_kind(family);
    let mut out: BTreeMap<String, String> = s
        .source_users
        .lock()
        .iter()
        .filter(|((k, _), _)| k == kind)
        .map(|((_, place), user)| (place.clone(), user.clone()))
        .collect();
    for (k, place) in s.sign_ins.sources() {
        if k == kind
            && let Some(account) = account(s, &k, &place)
        {
            out.insert(place, account);
        }
    }
    let env = format!("BICRAFT_{}_USER", kind.to_ascii_uppercase());
    if let Ok(user) = bicraft_env::var(&env)
        && !user.trim().is_empty()
    {
        out.insert("*".into(), user);
    }
    out
}

/// What tables were read under: per table and connector family, digests of the source and of the
/// user name, under the file's own salt.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct SignIns {
    salt: String,
    tables: BTreeMap<String, Vec<(String, String, String)>>,
}

impl SignIns {
    /// The record of a snapshot's notes, or a new one with a salt of its own.
    pub(crate) fn of(notes: &[(String, String)]) -> Result<Self, String> {
        match Self::read(notes) {
            Some(known) => Ok(known),
            None => Ok(Self {
                salt: bicraft_auth::tokens::random_hex(16)?,
                tables: BTreeMap::new(),
            }),
        }
    }

    fn read(notes: &[(String, String)]) -> Option<Self> {
        let (_, text) = notes.iter().find(|(k, _)| k == SIGN_INS_NOTE)?;
        let v: Value = serde_json::from_str(text).ok()?;
        let mut tables = BTreeMap::new();
        for (table, list) in v.get("tables")?.as_object()? {
            let mut read = Vec::new();
            for e in list.as_array()? {
                let at = |i: usize| e.get(i).and_then(Value::as_str).map(str::to_string);
                read.push((at(0)?, at(1)?, at(2)?));
            }
            tables.insert(table.clone(), read);
        }
        Some(Self {
            salt: v.get("salt")?.as_str()?.to_string(),
            tables,
        })
    }

    fn hash(&self, text: &str) -> String {
        let d = digest(&SHA256, format!("{}\u{1}{text}", self.salt).as_bytes());
        bicraft_env::encode::hex(d.as_ref().get(..16).unwrap_or_default())
    }

    /// `table` was just read through `families`.
    pub(crate) fn record(&mut self, s: &Session, table: &str, families: &[&str]) {
        let mut read = Vec::new();
        for f in families {
            for (place, user) in users(s, f) {
                read.push((f.to_string(), self.hash(&place), self.hash(&user)));
            }
        }
        self.tables.insert(table.to_string(), read);
    }

    /// Calls each table by its new name (old, new).
    pub(crate) fn rename(&mut self, names: &[(String, String)]) {
        let was = std::mem::take(&mut self.tables);
        for (table, read) in was {
            let new = names.iter().filter(|(old, _)| *old == table);
            let mut new = new.map(|(_, n)| n.clone()).peekable();
            if new.peek().is_none() {
                self.tables.insert(table, read);
                continue;
            }
            for n in new {
                self.tables.insert(n, read.clone());
            }
        }
    }

    /// Keeps the tables `held` only, as a note.
    pub(crate) fn note(mut self, held: impl Fn(&str) -> bool) -> (String, String) {
        self.tables.retain(|t, read| held(t) && !read.is_empty());
        let v = json!({"salt": self.salt, "tables": self.tables});
        (SIGN_INS_NOTE.into(), v.to_string())
    }

    /// Whether `table` was read under another user name than the session's now. Names of one
    /// source are compared; the environment's stand for a source without one of its own.
    fn other(&self, s: &Session, table: &str) -> bool {
        let Some(read) = self.tables.get(table) else {
            return false;
        };
        let families: BTreeSet<&str> = read.iter().map(|(f, _, _)| f.as_str()).collect();
        families.into_iter().any(|f| {
            let now: BTreeMap<String, String> = users(s, f)
                .iter()
                .map(|(place, user)| (self.hash(place), self.hash(user)))
                .collect();
            let any = self.hash("*");
            let was = |place: &String| read.iter().find(|(g, p, _)| g == f && p == place);
            let mut seen = now
                .iter()
                .filter_map(|(place, user)| {
                    let (_, _, before) = was(place).or_else(|| was(&any))?;
                    Some(before != user)
                })
                .chain(
                    read.iter()
                        .filter(|(g, p, _)| g == f && !now.contains_key(p))
                        .filter_map(|(_, _, before)| now.get(&any).map(|user| before != user)),
                );
            seen.any(|differs| differs)
        })
    }
}

/// The rows of the last refresh a project shows, before it is saved as another one.
pub(crate) struct Carried {
    from: PathBuf,
    kept: HashMap<String, KeptTable>,
}

/// What [`carry`] is to take of the open project; `None`: nothing shown is from a refresh of BIcraft.
pub(crate) fn to_carry(s: &Session) -> Option<Carried> {
    let Some(Source::Project { project, .. }) = &s.source else {
        return None;
    };
    let kept = crate::newest_rows::of(s)?.kept.clone();
    let from = crate::refresh::readable_snapshot_path(project).filter(|_| !kept.is_empty())?;
    Some(Carried { from, kept })
}

/// The file [`carry`] writes, made before the project is saved as another one: a save that is cancelled meanwhile
/// has done nothing. `None`: it is made after.
pub(crate) struct Ready {
    model: SemanticModel,
    file: Result<Option<Packed>, String>,
}

impl Ready {
    /// Whether it is made of `model`, the one that was saved.
    pub(crate) fn is_of(&self, model: &SemanticModel) -> bool {
        self.model == *model
    }
}

/// Makes ready what [`carry`] writes into a project whose model is in TMDL (`tmdl`) or in TMSL.
pub(crate) fn make_ready(s: &Session, rows: &Carried, tmdl: bool) -> Result<Option<Ready>, String> {
    let Some(model) = s.model.as_ref() else {
        return Ok(None);
    };
    // (as the session has it once it is saved)
    let mut model = crate::convert::with_source_version(model).unwrap_or_else(|| model.clone());
    if tmdl {
        crate::convert::tmdl_form(&mut model);
    }
    let file = crate::server_limits::stoppable(|| packed_rows(s, &model, rows));
    crate::server_limits::still_time()?;
    Ok(Some(Ready { model, file }))
}

/// After the session's project was saved as another one: writes the rows of the last refresh it showed into
/// the new project, under the names they have now. A removed table's stay behind, with what the notes say of
/// it. What to tell the user, if anything.
pub(crate) fn carry(s: &Session, rows: &Carried, ready: Option<Ready>) -> Vec<String> {
    let (Some(Source::Project { project, .. }), Some(model)) = (&s.source, &s.model) else {
        return Vec::new();
    };
    let Some(to) = snapshot_path(project).filter(|to| *to != rows.from) else {
        return Vec::new();
    };
    let file = match ready.filter(|r| r.is_of(model)) {
        Some(ready) => ready.file,
        None => packed_rows(s, model, rows),
    };
    match file.and_then(|f| f.map_or(Ok(None), |f| carried(s, &f, &to))) {
        Ok(git) => git.into_iter().collect(),
        Err(e) => vec![format!(
            "the rows of the last refresh were not copied into the new project ({e}): refresh it to load them"
        )],
    }
}

/// The file of the rows `rows` for `model`; `None`: none are its own.
fn packed_rows(s: &Session, model: &SemanticModel, rows: &Carried) -> Result<Option<Packed>, String> {
    let shelf = crate::refresh_rows::Shelf::new();
    let stored: Vec<&str> = rows.kept.values().map(|k| k.stored.as_str()).collect();
    let own = read_told(&rows.from)?.with_rows(&stored, &shelf)?;
    let taken = crate::newest_rows::taken(&rows.kept, &own, model)?;
    if taken.is_empty() {
        return Ok(None);
    }
    let names: Vec<(String, String)> = taken
        .iter()
        .map(|t| (t.from.clone(), t.table.name.clone()))
        .collect();
    let now = |from: &str| names.iter().find(|(f, _)| f == from).map(|(_, n)| n.clone());
    // `{table: …}`, of the tables taken and by their names now
    let of_tables = |v: &str| -> Option<Map<String, Value>> {
        let o: Map<String, Value> = serde_json::from_str(v).ok()?;
        Some(o.into_iter().filter_map(|(t, x)| Some((now(&t)?, x))).collect())
    };
    let mut sign_ins = SignIns::read(&own.snapshot.notes);
    if let Some(r) = &mut sign_ins {
        r.rename(&names);
    }
    let sign_ins = sign_ins.map(|r| r.note(|t| names.iter().any(|(_, n)| n == t)));
    let entries = crate::kept_rows::entries(&own.snapshot.notes);
    let mut snap = own.snapshot;
    let notes = std::mem::take(&mut snap.notes);
    snap.notes = notes
        .into_iter()
        .filter_map(|(k, v)| match k.as_str() {
            TABLES_NOTE => Some(tables_note(
                taken.iter().map(|t| (t.table.name.as_str(), t.table.fingerprint)),
            )),
            SIGN_INS_NOTE => sign_ins.clone(),
            OLDER_NOTE => Some((k, Value::Object(of_tables(&v)?).to_string())),
            crate::newest_rows::COMPUTED_NOTE => Some(crate::newest_rows::computed_note(model)),
            crate::kept_rows::NOTE => {
                let mut came = Map::new();
                for t in &taken {
                    let of = model.tables.iter().find(|x| x.name == t.table.name);
                    if let (Some(of), Some(e)) = (of, entries.get(&t.from)) {
                        let rows = t.table.row_count();
                        let parts = crate::kept_rows::partition_rows(Some(e), rows).unwrap_or_default();
                        let ranges = t.table.origin == crate::refresh::RANGES;
                        came.insert(
                            of.name.clone(),
                            crate::kept_rows::entry(model, of, ranges, &parts),
                        );
                    }
                }
                Some((k, Value::Object(came).to_string()))
            }
            // a note about one table names it
            _ => match serde_json::from_str::<Value>(&v) {
                Ok(mut o) if o["table"].is_string() => {
                    let name = now(o["table"].as_str()?)?;
                    o["table"] = json!(name);
                    Some((k, o.to_string()))
                }
                _ => Some((k, v)),
            },
        })
        .collect();
    snap.tables = taken.into_iter().map(|t| t.table).collect();
    crate::refresh_rows::packed(s, &snap).map(Some)
}

fn carried(s: &Session, packed: &Packed, to: &Path) -> Result<Option<String>, String> {
    let failed = |e: &std::io::Error| format!("{}: {}", to.display(), bicraft_env::files::explain(e));
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| failed(&e))?;
    }
    let git = keep_out_of_git(to, s.server_config().map(crate::ServerConfig::root))?;
    bicraft_env::files::replace_private_by(to, |f| packed.write_to(f)).map_err(|e| failed(&e))?;
    Ok(git)
}

/// The note [`TABLES_NOTE`].
pub(crate) fn tables_note<'a>(tables: impl Iterator<Item = (&'a str, u64)>) -> (String, String) {
    let o: serde_json::Map<String, Value> = tables
        .map(|(name, f)| (name.to_string(), json!(format!("{f:016x}"))))
        .collect();
    (TABLES_NOTE.into(), Value::Object(o).to_string())
}

/// The connector families `t`'s queries call.
pub(crate) fn families(s: &Session, t: &Table) -> Vec<&'static str> {
    needs(s, t).0
}

/// [`families`], and whether `t`'s queries read local files.
fn needs(s: &Session, t: &Table) -> (Vec<&'static str>, bool) {
    let (mut out, mut files) = (Vec::new(), false);
    let ranges = crate::refresh_ranges::ranged(t)
        .then(|| crate::refresh_policy::query_of(t))
        .flatten();
    let queries = t
        .partitions
        .iter()
        .filter(|p| p.source_type.eq_ignore_ascii_case("m"))
        .filter_map(|p| p.expression.as_deref())
        .chain(ranges.as_deref());
    for q in queries {
        let (connectors, reads) = crate::query_folding::needs(s, q);
        files |= reads;
        for f in connectors {
            if !out.contains(&f) {
                out.push(f);
            }
        }
    }
    (out, files)
}

/// Whether the queries of `t` run without being allowed to: over nothing outside, or over files it may read.
pub(crate) fn runs_by_itself(s: &Session, t: &Table) -> bool {
    let (connectors, files) = needs(s, t);
    connectors.is_empty() && !(files && s.data_root.is_none())
}

/// Whether `t` holds rows a refresh loads from a query.
fn imported(model: &SemanticModel, t: &Table) -> bool {
    !t.partitions.is_empty()
        && t.partitions.iter().all(|p| {
            ["m", "policyRange"]
                .iter()
                .any(|k| p.source_type.eq_ignore_ascii_case(k))
        })
        && !crate::storage_mode::is_direct_query(model, t)
        && !crate::refresh_scope::excluded(t)
}

/// What [`state`] last said, and what it said it for: the session's revision, the file's size and time,
/// the accounts signed in (a sign-in ends on a thread of its own, between two revisions), whether a
/// folder is allowed.
type Seen = (
    u64,
    Option<(u64, std::time::SystemTime)>,
    Vec<Option<String>>,
    bool,
    // the queries a question tried in vain since (`newest_rows.rs`)
    usize,
);

/// See [`Seen`].
#[derive(Default)]
pub(crate) struct Cache(Mutex<Option<(Seen, Value)>>);

impl std::fmt::Debug for Cache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Cache(..)")
    }
}

/// See [`model_data_state`]; `null` when no project is open.
pub(crate) fn state(s: &Session) -> Value {
    let Some(Source::Project { project, .. }) = &s.source else {
        return Value::Null;
    };
    let (Some(model), Some(path)) = (s.model.as_ref(), snapshot_path(project)) else {
        return Value::Null;
    };
    let meta = std::fs::metadata(&path)
        .ok()
        .and_then(|m| Some((m.len(), m.modified().ok()?)));
    let lock = || {
        s.data_state
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    let accounts = s
        .sign_ins
        .sources()
        .iter()
        .map(|(kind, place)| account(s, kind, place))
        .collect();
    let tried = crate::newest_rows::of(s).map_or(0, |n| n.tried());
    let seen: Seen = (s.revision, meta, accounts, s.data_root.is_some(), tried);
    if let Some((before, v)) = &*lock()
        && *before == seen
    {
        return v.clone();
    }
    let v = compute(s, model, &path, meta.map(|(len, _)| len));
    *lock() = Some((seen, v.clone()));
    v
}

fn compute(s: &Session, model: &SemanticModel, path: &Path, bytes: Option<u64>) -> Value {
    let head = active_snapshot(s)
        .and_then(|p| std::fs::File::open(p).ok())
        .and_then(read_head);
    let stop = s.server_config().map(crate::ServerConfig::root);
    // Desktop's data, or a backup named: the rows on show are not a refresh's of BIcraft
    let backup = head.is_none() && matches!(crate::cache_abf::path(s), Ok(Some(_)));
    let newest = crate::newest_rows::of(s).unwrap_or_default();
    let older = crate::newest_rows::older(s);
    if backup && older.is_empty() {
        return json!({"from": "cache.abf", "path": null, "read_at": null, "bytes": null, "git": null,
                      "tables": [], "stale": [], "missing": [], "connectors": [], "files": false, "sources": []});
    }
    let Head {
        refreshed_at, notes, ..
    } = head.clone().unwrap_or_default();
    let times = TableTimes::new(&refreshed_at, &notes);
    let prints: Option<Value> = notes
        .iter()
        .find(|(k, _)| k == TABLES_NOTE)
        .and_then(|(_, v)| serde_json::from_str(v).ok());
    let sign_ins = SignIns::read(&notes).unwrap_or_default();
    let (mut tables, mut stale, mut missing) = (Vec::new(), Vec::new(), Vec::new());
    let mut connectors: Vec<&'static str> = Vec::new();
    let mut files = false;
    // when the backup's rows were read, for those shown though they are older than the model
    let backup_times: HashMap<String, String> = match older.is_empty() {
        true => HashMap::new(),
        false => crate::refresh_info::shown(s).map_or_else(HashMap::new, |i| i.times()),
    };
    for t in model.tables.iter().filter(|t| imported(model, t)) {
        let (needs, reads) = needs(s, t);
        // files no folder was allowed for: a refresh asks for it
        let shut = reads && s.data_root.is_none();
        let lower = t.name.to_lowercase();
        let from = newest.kept.get(&lower).map_or(&t.name, |k| &k.stored);
        let shown_older = older.iter().any(|o| o.table == t.name);
        let of_backup = newest.gives(s, &lower);
        // Desktop's rows are its model's: only those older than it are listed
        if backup && !shown_older {
            continue;
        }
        let print = prints.as_ref().and_then(|p| p.get(from)).and_then(Value::as_str);
        let state = match (print, &prints, &head) {
            // (no file has them yet: a save writes them)
            _ if s.read_rows.fetched.has(model, t) => "held",
            _ if shown_older => "older",
            _ if of_backup => continue,
            (Some(_), _, _) if !newest.kept.contains_key(&lower) => "query_changed",
            (Some(_), _, _) if sign_ins.other(s, from) => "other_sign_in",
            (Some(_), _, _) => "kept",
            // a file of before this note: its tables are not named without reading the rows
            (None, None, Some(_)) => "unknown",
            // a query over nothing outside, or over files it may read, runs by itself
            _ if needs.is_empty() && !shut => continue,
            _ => "not_kept",
        };
        files |= shut;
        for f in &needs {
            if !connectors.contains(f) {
                connectors.push(f);
            }
        }
        match state {
            "query_changed" | "other_sign_in" | "older" => stale.push(t.name.as_str()),
            "not_kept" => missing.push(t.name.as_str()),
            _ => {}
        }
        let read_at = match state {
            "not_kept" => None,
            "held" => s.read_rows.fetched.read_at(model, t),
            "older" => backup_times.get(&lower).cloned(),
            _ => Some(times.get(from).to_string()),
        };
        tables.push(json!({"table": t.name, "state": state, "read_at": read_at, "connectors": needs}));
    }
    json!({
        "from": if backup { Some("cache.abf") } else { head.as_ref().map(|_| "bicraft-data") },
        "path": bytes.map(|_| path.display().to_string()),
        "read_at": head.as_ref().map(|_| refreshed_at.as_str()),
        "bytes": bytes,
        "git": bytes.map(|_| git_state(path, stop).name()),
        "tables": tables,
        "stale": stale,
        "missing": missing,
        "sources": if connectors.is_empty() { json!([]) } else { sources(s) },
        "connectors": connectors,
        "files": files,
    })
}

/// What a refresh of the open report asks the user to allow, for the window's question: `{connectors,
/// files, folder_allowed, sources: [{kind, source}], computed}`, where `folder_allowed` says that the files it reads have
/// their folder already, and `computed` says that `sources` does not name them all (an address
/// made by a query, or too many). `null`: nothing, or a server whose network is closed and a source it does not reach.
pub(crate) fn refresh_asks(s: &Session) -> Value {
    let reaches = s.server_config().is_none_or(|c| c.network_allowed());
    let Some(model) = s.model.as_ref() else {
        return Value::Null;
    };
    let lock = || (s.refresh_asks.0.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
    let seen: Seen = (s.revision, None, Vec::new(), s.data_root.is_some(), 0);
    if let Some((before, v)) = &*lock()
        && *before == seen
    {
        return v.clone();
    }
    let (mut connectors, mut files) = (Vec::new(), false);
    for t in model.tables.iter().filter(|t| imported(model, t)) {
        let (needs, reads) = needs(s, t);
        files |= reads;
        for f in needs {
            if !connectors.contains(&f) {
                connectors.push(f);
            }
        }
    }
    let v = match connectors.is_empty() && !files || !reaches && !connectors.is_empty() {
        true => Value::Null,
        false => {
            let named = match connectors.is_empty() {
                true => Vec::new(),
                false => named_sources(s, MAX_ASKED.saturating_add(1)),
            };
            json!({
                "computed": !connectors.is_empty() && (named.len() > MAX_ASKED || makes_an_address(s)),
                "sources": named,
                "connectors": connectors,
                "files": files,
                "folder_allowed": s.data_root.is_some(),
            })
        }
    };
    *lock() = Some((seen, v.clone()));
    v
}

/// Whether a query calls a connector with an address, or another argument, that is not written in it.
fn makes_an_address(s: &Session) -> bool {
    let Ok(listed) = crate::sources::sources_list(s, &json!({})) else {
        return true;
    };
    let list = |v: &Value, k: &str| v.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
    list(&listed, "sources").iter().any(|call| {
        let function = call.get("function").and_then(Value::as_str).unwrap_or_default();
        let hidden = |a: &Value| a.get("value").is_none_or(Value::is_null);
        crate::refresh::family_of(function).is_some() && list(call, "arguments").iter().any(hidden)
    })
}

/// The databases and web sources the model's queries name: `[{kind, source}]`.
fn sources(s: &Session) -> Value {
    Value::Array(named_sources(s, MAX_SOURCES))
}

/// The first `most` of [`sources`].
fn named_sources(s: &Session, most: usize) -> Vec<Value> {
    let listed = crate::source_settings::source_settings(s, &json!({})).unwrap_or_default();
    listed
        .get("sources")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|v| {
            let kind = v.get("kind").and_then(Value::as_str).unwrap_or_default();
            let used = v
                .get("functions")
                .and_then(Value::as_array)
                .is_some_and(|f| !f.is_empty());
            used && !matches!(kind, "file" | "folder")
        })
        .take(most)
        .map(|v| json!({"kind": v.get("kind"), "source": v.get("source")}))
        .collect()
}

/// Why the rows an earlier refresh read for `t` are not shown, when it left some.
pub(crate) fn changed_since(s: &Session, t: &Table) -> Option<String> {
    let head = read_head(std::fs::File::open(active_snapshot(s)?).ok()?)?;
    let (_, tables) = head.notes.iter().find(|(k, _)| k == TABLES_NOTE)?;
    let tables: Map<String, Value> = serde_json::from_str(tables).ok()?;
    let at = TableTimes::new(&head.refreshed_at, &head.notes);
    let at = tables.contains_key(&t.name).then(|| at.get(&t.name))?;
    Some(format!(
        "its query, a parameter or its columns changed since its rows were read ({at}): refresh the data"
    ))
}

/// `model.data_state`: see the module's documentation.
pub(crate) fn model_data_state(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &[])?;
    if !matches!(s.source, Some(Source::Project { .. })) {
        return Err(
            "model.data_state tells of a PBIP project's rows: open one first (a PBIX holds its own, \
                    model.get's `refresh`)"
                .into(),
        );
    }
    let v = state(s);
    // a reader under model roles learns when the data was read, no table, path or source
    if crate::call_scope::served_now().is_some() {
        return Ok(json!({"read_at": v.get("read_at")}));
    }
    Ok(v)
}

/// `model.forget_data {project?, cache?}`: removes the rows kept.
pub(crate) fn model_forget_data(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["project", "cache"])?;
    let cache = opt_bool(p, "cache")?.unwrap_or(false);
    let project = opt_bool(p, "project")?.unwrap_or(!cache);
    if cache && s.server.is_some() {
        return Err("`cache` is a user's own folder: a server keeps none".into());
    }
    let mut out = json!({});
    if project {
        let Some(Source::Project { project, .. }) = &s.source else {
            return Err("model.forget_data removes the rows a PBIP project keeps: open one first".into());
        };
        let path = snapshot_path(project).ok_or("the project has no semantic model folder")?;
        let bytes = std::fs::metadata(&path).ok().map(|m| m.len());
        let removed = match std::fs::remove_file(&path) {
            Ok(()) => true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        // what a refresh that was killed left holds rows too
        bicraft_env::files::remove_left(&path);
        s.refresh = Default::default();
        s.read_rows.fetched.forget();
        // the sums and the values kept of these rows
        s.kept_home().sweep();
        out["project"] = json!({"removed": removed, "path": path.display().to_string(), "bytes": bytes});
    }
    if cache {
        let (folder, gone) = s.forget_kept(Kind::Tables);
        out["cache"] = gone.json();
        out["cache"]["folder"] = json!(folder.map(|f| f.display().to_string()));
    }
    Ok(out)
}

/// `source.credentials`, its user name noted for [`SignIns`].
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    let v = crate::sqlserver::source_credentials(s, p)?;
    // an ODBC data source's name says nothing of the source its driver reaches
    if !opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("odbc")) {
        s.source_users.follow(p, &v);
    }
    Ok(v)
}

/// What git would do with a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Git {
    /// A `.gitignore` covers it.
    Ignored,
    /// No `.gitignore` does.
    NotIgnored,
    /// The repository has it already: `.gitignore` changes nothing.
    Tracked,
}

impl Git {
    fn name(self) -> &'static str {
        match self {
            Git::Ignored => "ignored",
            Git::NotIgnored => "not_ignored",
            Git::Tracked => "tracked",
        }
    }
}

fn read_capped(path: &Path) -> Option<Vec<u8>> {
    if std::fs::metadata(path).ok()?.len() > MAX_GIT_FILE {
        return None;
    }
    std::fs::read(path).ok()
}

/// The snapshot's state for git, from its folder up to the repository's (at most 32 levels). The
/// nearest `.gitignore` with a line for it decides, its last such line. Lines are compared with the
/// usual ways to name it: git's whole matching rules are not reproduced, and a line not known here
/// counts as none.
fn git_state(snapshot: &Path, stop: Option<&Path>) -> Git {
    const PATTERNS: &[&str] = &[
        IGNORE_LINE,
        ".pbi/bicraft-data.bin",
        "bicraft-data.bin",
        "**/bicraft-data.bin",
        "**/.pbi/",
        "**/.pbi",
        ".pbi/",
        ".pbi",
        "*.bin",
        "**/*.bin",
    ];
    let mut decided = None;
    for d in snapshot.ancestors().skip(1).take(32) {
        // server mode: never read above the workspace root
        if stop.is_some_and(|r| !d.starts_with(r)) {
            break;
        }
        if decided.is_none()
            && let Some(text) = read_capped(&d.join(".gitignore"))
        {
            decided = String::from_utf8_lossy(&text)
                .lines()
                .rev()
                .map(str::trim)
                .find_map(|l| match l.strip_prefix('!') {
                    Some(not) => PATTERNS.contains(&not).then_some(Git::NotIgnored),
                    None => PATTERNS.contains(&l).then_some(Git::Ignored),
                });
        }
        if d.join(".git").exists() {
            if tracked(d, snapshot) {
                return Git::Tracked;
            }
            break;
        }
    }
    decided.unwrap_or(Git::NotIgnored)
}

/// Whether the index of the repository at `root` lists the file. An index of version 4 cuts the
/// start of its paths: the file's name is then enough.
fn tracked(root: &Path, file: &Path) -> bool {
    let git = root.join(".git");
    let dir = match std::fs::read_to_string(&git) {
        // a worktree or a submodule: `.git` is a file naming its folder
        Ok(text) => match text.trim().strip_prefix("gitdir:") {
            Some(d) => root.join(d.trim()),
            None => return false,
        },
        Err(_) => git,
    };
    let Some(index) = read_capped(&dir.join("index")) else {
        return false;
    };
    let whole: Option<Vec<&str>> = file
        .strip_prefix(root)
        .ok()
        .and_then(|r| r.components().map(|c| c.as_os_str().to_str()).collect());
    let name = match whole {
        Some(parts) if index.get(4..8) != Some(&[0, 0, 0, 4]) => parts.join("/"),
        _ => SNAPSHOT_FILE.to_string(),
    };
    index.windows(name.len()).any(|w| w == name.as_bytes())
}

/// Before the rows are written at `snapshot`: a `.gitignore` covers it, the project's own when none
/// did. What to tell the user, if anything; an error when it cannot be covered.
pub(crate) fn keep_out_of_git(snapshot: &Path, stop: Option<&Path>) -> Result<Option<String>, String> {
    match git_state(snapshot, stop) {
        Git::Ignored => return Ok(None),
        Git::Tracked => {
            return Ok(Some(format!(
                "git already follows {SNAPSHOT_FILE}, which holds the source's rows: `git rm --cached` takes it \
                 out of the next commit"
            )));
        }
        Git::NotIgnored => {}
    }
    // `<project>/<Name>.SemanticModel/.pbi/bicraft-data.bin`
    let path: PathBuf = snapshot
        .ancestors()
        .nth(3)
        .ok_or("the project has no folder")?
        .join(".gitignore");
    let refused = |why: String| {
        format!(
            "nothing was written: the rows would not be kept out of git ({}: {why}); add the line {IGNORE_LINE}",
            path.display()
        )
    };
    let mut text = match std::fs::read(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(refused(e.to_string())),
    };
    if text.last().is_some_and(|b| *b != b'\n') {
        text.push(b'\n');
    }
    text.extend_from_slice(IGNORE_LINE.as_bytes());
    text.push(b'\n');
    bicraft_env::files::replace(&path, &text).map_err(|e| refused(e.to_string()))?;
    if git_state(snapshot, stop) != Git::Ignored {
        return Err(refused("a .gitignore nearer to the file takes it in".into()));
    }
    Ok(Some(format!(
        "{IGNORE_LINE} was added to the project's .gitignore: the file holds the source's rows"
    )))
}

#[cfg(test)]
#[path = "kept_data_tests.rs"]
mod tests;
