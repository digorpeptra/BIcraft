//! What a report last showed, kept for its next opening (`docs/dev/storage-engine.md`, "The last state of a
//! report"): the page, the slicers and the filters of the reader ([`Session::kept_state`]) and the answers of
//! the visuals of the pages seen, in one file per report of a cache folder of this user. The next session draws
//! them at once, then evaluates each visual and replaces what was kept.
//!
//! Role: cache visual row (import-mode)
//!
//! - **Asked for by a front end only** ([`Session::set_last_state`], [`crate::SnapshotLimits::last_state`]): a
//!   command, a render or an export never gives a value kept here. A visual given one says so (`data.kept`)
//!   and counts as waiting for its data ([`crate::watch::data_pending`]).
//! - **Given only where it is still the answer** ([`Keys`]): under a SHA-256 of the data's identity (the size and
//!   CRC-32 of the `DataModel`, or the files of a project's data), the model, the visual, its filters and slicers,
//!   the languages, this build of BIcraft, and the day where something of the visual reads it.
//! - **Never kept**: the answers of a model with a DirectQuery table, of rows loaded by queries or edits not
//!   saved, under View as or in server mode, of a visual that reads the time, a random number or who the
//!   user is; an error; anything read from a file not checked whole: what is known before the check ends is
//!   written once it did ([`Written::keep`]), without a word from the front end.
//! - **Hostile input**: the file has a bounded size, before and after it is inflated, and a SHA-256 of its content. One
//!   that does not match is removed.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use aws_lc_rs::digest::{Context, SHA256};
use bicraft_model::SemanticModel;
use bicraft_report::{Page, Report, Visual};
use serde_json::{Value, json};

use super::moment::Moments;
use super::store::part::FilePart;
use super::{PreviewLimits, State, answers, kept};
use crate::kept_here::{Home, Kind, came_from, private, used};
use crate::{Interactions, Session, SnapshotLimits, Source};

/// The file's first bytes.
const MAGIC: &[u8; 8] = b"BCLAST\x00\x02";
/// Most bytes of a report's answers, as text; the pages seen last go first.
const MAX_TEXT: usize = 8 << 20;
/// Most bytes of a file.
const MAX_FILE: u64 = 9 << 20;
/// Most bytes of the paths of what a file came from.
const MAX_FROM: usize = 1 << 20;
/// How often a write that waits for the check of the file looks whether it ended.
const LOOK: Duration = Duration::from_millis(100);

/// What changes from one evaluation to the next, or with who asks.
const VOLATILE: &[&str] = &[
    "NOW",
    "UTCNOW",
    "RAND",
    "RANDBETWEEN",
    "USERNAME",
    "USERPRINCIPALNAME",
    "USEROBJECTID",
    "CUSTOMDATA",
];
/// What changes with the day.
const THE_DAY: &[&str] = &["TODAY", "UTCTODAY"];
/// The nodes of a filter or a rule that read the day, as they are written in a report.
const DAY_NODES: [&str; 3] = ["\"now\":", "\"datespan\":", "\"dateadd\":"];

type Digest = [u8; 32];
/// A visual's answer, or its measure-bound values (`true`): page, visual.
type Id = (String, String, bool);

/// The last state of the session's report (see the module). Off until a front end asks for it.
#[derive(Debug, Default)]
pub(crate) struct LastState {
    /// The session is a window's.
    window: bool,
    inner: Mutex<Inner>,
    /// The files being written; the session waits for them when it is dropped.
    writes: Mutex<Vec<Writing>>,
    /// The session ends: what waits for a check takes part in it.
    ending: Arc<Ending>,
}

/// A file being written by a thread of its own.
#[derive(Debug)]
struct Writing {
    path: PathBuf,
    /// Another one takes its place, or nothing is to be kept any more.
    over: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

#[derive(Debug, Default)]
struct Ending {
    now: Mutex<bool>,
    said: Condvar,
}

impl Ending {
    fn lock(&self) -> MutexGuard<'_, bool> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits a moment, less when something was said meanwhile; whether the session ends.
    fn wait(&self) -> bool {
        let now = self.lock();
        if *now {
            return true;
        }
        let (now, _) = self
            .said
            .wait_timeout(now, LOOK)
            .unwrap_or_else(PoisonError::into_inner);
        *now
    }
}

#[derive(Debug, Default)]
struct Inner {
    /// What an earlier session kept and no evaluation of this one has answered yet.
    earlier: HashMap<Digest, Arc<Value>>,
    /// The pages shown.
    seen: HashSet<String>,
    /// The data's identity when first asked for, with the fingerprint it goes with: the rows read since
    /// are those of the files as they were then.
    data: Option<(u64, Digest)>,
    /// The part of every key that the visuals share, for a generation of the data and a model.
    base: Option<((u64, u64), Option<Digest>)>,
    /// What the last file written holds.
    written: Option<Digest>,
    /// What of the report itself its visuals' answers depend on, at a revision of the session.
    dress: Option<(u64, Digest)>,
    /// The file the answers noted last were read from, when it was not checked whole yet.
    unchecked: Option<FilePart>,
}

/// What a pass over the visuals does with the answers kept.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Use<'a> {
    /// Gives those of an earlier session to the visuals not evaluated yet.
    Give,
    /// Notes the answers known now, to be kept.
    Take(&'a Taken),
}

impl Drop for LastState {
    fn drop(&mut self) {
        *self.ending.lock() = true;
        self.ending.said.notify_all();
        self.finish();
    }
}

impl LastState {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn finish(&self) {
        let writes = std::mem::take(&mut *self.writes.lock().unwrap_or_else(PoisonError::into_inner));
        for w in writes {
            let _ = w.thread.join();
        }
    }

    /// Forgets what an earlier session kept, once what is being written was; what still waits for the check of
    /// its file never is.
    pub(crate) fn forget(&self) {
        for w in &*self.writes.lock().unwrap_or_else(PoisonError::into_inner) {
            w.over.store(true, Ordering::SeqCst);
        }
        self.ending.said.notify_all();
        self.finish();
        self.lock().earlier.clear();
    }
}

fn digest_of(parts: &[&[u8]]) -> Digest {
    let mut h = Context::new(&SHA256);
    for p in parts {
        h.update(&(p.len() as u64).to_le_bytes());
        h.update(p);
    }
    finished(h)
}

fn finished(h: Context) -> Digest {
    let mut out = Digest::default();
    for (o, b) in out.iter_mut().zip(h.finish().as_ref()) {
        *o = *b;
    }
    out
}

fn hex(d: &Digest) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Digest> {
    let mut out = Digest::default();
    if s.len() != 64 {
        return None;
    }
    for (i, o) in out.iter_mut().enumerate() {
        let at = i.checked_mul(2)?;
        *o = u8::from_str_radix(s.get(at..at.checked_add(2)?)?, 16).ok()?;
    }
    Some(out)
}

/// The file of report `path` in `dir`.
fn file_of(dir: &Path, path: &Path) -> Option<PathBuf> {
    let path = std::fs::canonicalize(path).ok()?;
    let name = digest_of(&[path.as_os_str().as_encoded_bytes()]);
    Some(Kind::LastState.file(dir, &hex(&name)))
}

fn source_path(s: &Session) -> Option<&Path> {
    match s.source.as_ref()? {
        Source::Package { path, .. } | Source::Project { path, .. } => Some(path),
        Source::Bim { .. } => None,
    }
}

/// What tells that the file at `p` is the one it was, besides its size and the time it was written, which a
/// program may set: the system's own mark of it.
fn mark(p: &Path) -> Option<Vec<u8>> {
    let m = std::fs::metadata(p).ok()?;
    #[cfg(unix)]
    let own = {
        use std::os::unix::fs::MetadataExt as _;
        (m.ino(), m.ctime(), m.ctime_nsec())
    };
    #[cfg(not(unix))]
    let own = m.created().ok();
    Some(format!("{}|{:?}|{own:?}", m.len(), m.modified().ok()).into_bytes())
}

/// The identity of the stored data, as it is now; `None` when the rows come from somewhere else.
fn data_now(s: &Session, st: &mut State) -> Option<(u64, Digest)> {
    let id = super::data_identity(s, st)?;
    let fp = st.source_fp?;
    let files: Vec<PathBuf> = match &s.source {
        Some(Source::Project { project, .. }) => super::cache_abf(s)
            .into_iter()
            .chain(crate::refresh::readable_snapshot_path(project))
            .collect(),
        _ => Vec::new(),
    };
    // a file written again since the rows were read, under the size and the time it had
    if !files.is_empty() && super::source_fingerprint(s) != fp {
        return None;
    }
    let marks = files
        .iter()
        .map(|f| mark(f))
        .collect::<Option<Vec<_>>>()?
        .concat();
    Some((fp, digest_of(&[&id.to_le_bytes(), &marks])))
}

/// Whether every row of `m` is imported.
fn imported(m: &SemanticModel) -> bool {
    m.tables
        .iter()
        .all(|t| t.partitions.is_empty() || crate::storage_mode::table_mode(m, t) == "import")
}

/// Whether a calculated column or table that the stored data do not hold, which this session computes, reads what `moments`
/// tells. (The data are opened to know it, where one of the model's does.)
fn computed_here(
    s: &Session,
    st: &mut State,
    model: &SemanticModel,
    limits: &PreviewLimits,
    moments: &Moments,
) -> bool {
    let reads = |e: Option<&String>| e.is_some_and(|e| moments.named_in(&e.to_lowercase()));
    let mut found: Vec<(&str, Option<&str>)> = Vec::new();
    for t in &model.tables {
        let columns = t.columns.iter().filter(|c| reads(c.expression.as_ref()));
        found.extend(columns.map(|c| (t.name.as_str(), Some(c.name.as_str()))));
        if super::is_calculated(t) && t.partitions.iter().any(|p| reads(p.expression.as_ref())) {
            found.push((&t.name, None));
        }
    }
    if found.is_empty() {
        return false;
    }
    let store = super::Ctx { s, st, model, limits }.store();
    let Ok(Some(store)) = store else {
        return true;
    };
    found.iter().any(|(t, c)| match c {
        Some(c) => !store.has_column(t, c),
        None => !store.has_table(t),
    })
}

/// The keys of the answers of a session as it is: what they share, and what each visual reads.
pub(super) struct Keys<'a> {
    last: &'a LastState,
    how: Use<'a>,
    base: Digest,
    volatile: Moments,
    day: Moments,
    /// The day here and at UTC, and the time between them.
    today: [u8; 24],
    /// Something computed in the session, which any visual may read, reads the day.
    every_day: bool,
}

/// The answers [`Use::Take`] noted, in the order of the pages.
pub(crate) type Taken = Mutex<Vec<(Id, Digest, Arc<Value>)>>;

impl<'a> Keys<'a> {
    /// `None` when no answer is to be given or taken in this state of the session.
    pub(super) fn of(
        s: &'a Session,
        st: &mut answers::Asker<'_>,
        how: Option<Use<'a>>,
        limits: &PreviewLimits,
    ) -> Option<Keys<'a>> {
        let how = how?;
        let last = &s.last_state;
        if !last.window {
            return None;
        }
        if s.server.is_some() || s.as_of_now().is_some() || crate::call_scope::served_now().is_some() {
            return None;
        }
        if matches!(how, Use::Give) && last.lock().earlier.is_empty() {
            return None;
        }
        let model = s.model.as_ref()?;
        let at = st.data();
        // (the rows the roles of View as keep are never kept)
        if st.results.rows.is_some() {
            return None;
        }
        if matches!(how, Use::Take(_)) {
            let part = st.state().store_unchecked()?;
            last.lock().unchecked = part;
        }
        let base = base(s, st.state(), at, model)?;
        let base = digest_of(&[
            &base,
            &dress(s),
            s.display_culture_now().unwrap_or_default().as_bytes(),
            s.ui_language_now().tag().as_bytes(),
        ]);
        let volatile = Moments::of_model(model, VOLATILE, false);
        if computed_here(s, st.state(), model, limits, &volatile) {
            return None;
        }
        let day = Moments::of_model(model, THE_DAY, false);
        let every_day = computed_here(s, st.state(), model, limits, &day);
        let mut today = [0; 24];
        let now = limits.now;
        #[cfg(test)]
        let now = now + tests::LATER.with(std::cell::Cell::get);
        let clock = [now.floor(), (now - limits.utc_offset).floor(), limits.utc_offset];
        for (to, from) in today
            .iter_mut()
            .zip(clock.iter().flat_map(|x| x.to_bits().to_le_bytes()))
        {
            *to = from;
        }
        Some(Keys {
            last,
            how,
            base,
            volatile,
            day,
            today,
            every_day,
        })
    }

    /// The key of visual `v` of `page`; `None` when its answer is not one to keep. `asked`: what the session's own
    /// key holds of the visual and its filters; `bound`: of its measure-bound values.
    pub(super) fn key(
        &self,
        report: &Report,
        page: &Page,
        v: &Visual,
        asked: &[u64],
        bound: bool,
    ) -> Option<Digest> {
        let around = serde_json::to_string(&(&report.filter_config, &page.filter_config))
            .unwrap_or_default()
            .to_lowercase();
        let reads = |m: &Moments| m.reads(v) || m.named_in(&around);
        if reads(&self.volatile) {
            return None;
        }
        let own = serde_json::to_string(&(&v.visual_extra, &v.filter_config))
            .unwrap_or_default()
            .to_lowercase();
        let day = self.every_day
            || reads(&self.day)
            || DAY_NODES.iter().any(|n| own.contains(n) || around.contains(n));
        let asked: Vec<u8> = asked.iter().flat_map(|x| x.to_le_bytes()).collect();
        Some(digest_of(&[
            &self.base,
            &asked,
            &[u8::from(bound)],
            if day { &self.today } else { &[] },
        ]))
    }

    /// The answer an earlier session kept under `key`, marked as such.
    pub(super) fn give(&self, key: Option<Digest>) -> Option<Value> {
        if !matches!(self.how, Use::Give) {
            return None;
        }
        let kept = self.last.lock().earlier.get(&key?).map(Arc::clone)?;
        let mut d = Arc::unwrap_or_clone(kept);
        d.as_object_mut()?.insert("kept".into(), json!(true));
        Some(d)
    }

    /// The session's own answer `d` to the question of `key`.
    pub(super) fn answered(&self, id: Id, key: Option<Digest>, d: &Value) {
        let Some(key) = key else { return };
        let ok = d.get("status").and_then(Value::as_str) == Some("ok");
        match self.how {
            Use::Give => {
                let mut g = self.last.lock();
                if g.earlier.remove(&key).is_some() && !ok {
                    // what was an answer no longer is one (a damaged file): the others are not trusted either
                    g.earlier.clear();
                }
            }
            Use::Take(taken) if ok => {
                let mut t = taken.lock().unwrap_or_else(PoisonError::into_inner);
                t.push((id, key, Arc::new(d.clone())));
            }
            Use::Take(_) => {}
        }
    }
}

/// What the visuals' answers read of the report around them: its theme (whether a table has a total row), its
/// settings and its own measures.
fn dress(s: &Session) -> Digest {
    if let Some((_, d)) = s.last_state.lock().dress.filter(|(at, _)| *at == s.revision) {
        return d;
    }
    let own = s.report.as_ref().map(|r| (&r.theme_collection, &r.extra));
    let own = serde_json::to_vec(&own).unwrap_or_default();
    let mut parts: Vec<&[u8]> = vec![&own];
    let json = |p: &str| p.to_ascii_lowercase().ends_with(".json");
    let resources = s.report.iter().flat_map(|r| &r.resources);
    for x in resources.filter(|x| json(&x.path)) {
        parts.extend([x.path.as_bytes(), &x.bytes]);
    }
    let d = digest_of(&parts);
    s.last_state.lock().dress = Some((s.revision, d));
    d
}

/// The part of the keys every visual shares: the data, the model and this build.
fn base(s: &Session, st: &mut State, at: (u64, u64), model: &SemanticModel) -> Option<Digest> {
    if let Some((_, b)) = s.last_state.lock().base.as_ref().filter(|(of, _)| *of == at) {
        return *b;
    }
    let made = made_base(s, st, model);
    s.last_state.lock().base = Some((at, made));
    made
}

fn made_base(s: &Session, st: &mut State, model: &SemanticModel) -> Option<Digest> {
    if !imported(model) {
        return None;
    }
    let (fp, data) = data_now(s, st)?;
    {
        let mut g = s.last_state.lock();
        match g.data {
            Some((was, first)) if was == fp && first != data => return None,
            _ => g.data = Some((fp, data)),
        }
    }
    let mut h = Hashed(Context::new(&SHA256));
    serde_json::to_writer(&mut h, model).ok()?;
    let model = finished(h.0);
    Some(digest_of(&[
        MAGIC,
        env!("CARGO_PKG_VERSION").as_bytes(),
        &kept::build().to_le_bytes(),
        &data,
        &model,
    ]))
}

struct Hashed(Context);

impl Write for Hashed {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.update(b);
        Ok(b.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The text of a file: checked whole, then inflated to [`MAX_TEXT`] at most.
fn read(path: &Path) -> Option<Value> {
    // a folder others may write in could hold answers this user's sessions never gave
    if !private(path.parent()?) {
        return None;
    }
    let f = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    f.take(MAX_FILE).read_to_end(&mut bytes).ok()?;
    let v = parse(&bytes);
    if v.is_some() {
        used(path);
    } else {
        let _ = std::fs::remove_file(path);
    }
    v
}

/// What a file came from, as JSON, and the rest of its content.
fn split(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let (len, rest) = bytes.split_first_chunk::<4>()?;
    let len = usize::try_from(u32::from_le_bytes(*len)).ok()?;
    rest.split_at_checked(len)
}

/// The report the file at `path` is of, and its data's files; `None` when it is not a file of this form.
pub(crate) fn sources_of(path: &Path) -> Option<Vec<String>> {
    let mut bytes = Vec::new();
    let head = (MAX_FROM as u64).saturating_add(64);
    std::fs::File::open(path)
        .ok()?
        .take(head)
        .read_to_end(&mut bytes)
        .ok()?;
    let rest = bytes.strip_prefix(MAGIC.as_slice())?.get(32..)?;
    serde_json::from_slice(split(rest)?.0).ok()
}

/// The file that holds the deflated text `packed` and what it came from, `from`, as JSON ([`MAX_FROM`] at most).
fn sealed(from: &[u8], packed: &[u8]) -> Vec<u8> {
    let len = u32::try_from(from.len()).unwrap_or(u32::MAX);
    let rest = [&len.to_le_bytes(), from, packed].concat();
    [MAGIC.as_slice(), &digest_of(&[&rest]), &rest].concat()
}

/// The fuzzers' entry ([`crate::fuzz`]): `data` as a file, as the deflated text of one whose SHA-256 is right, and as
/// that text; what it says of the page, the slicers and the filters is put in `s`, whose report is then drawn from.
pub(crate) fn fuzz(data: &[u8], s: &Session) {
    let text = serde_json::from_slice::<Value>(data).ok();
    for kept in [parse(data), parse(&sealed(b"[]", data)), text]
        .into_iter()
        .flatten()
    {
        assert!(listed(&kept).all(|(_, _, d)| d.is_object()));
        let (Some(view), Some(report)) = (kept.get("view"), s.report.as_ref()) else {
            continue;
        };
        let mut ix = Interactions::default();
        if s.restore_kept(&mut ix, view) {
            let _ = crate::interact::effective_shown(s, &ix, report);
            // what would be kept of it is put back as it is
            if let Some(again) = s.kept_state(&ix) {
                let mut back = Interactions::default();
                s.restore_kept(&mut back, &again);
                assert_eq!(s.kept_state(&back), Some(again));
            }
        }
    }
}

fn parse(bytes: &[u8]) -> Option<Value> {
    let rest = bytes.strip_prefix(MAGIC.as_slice())?;
    let (sum, rest) = rest.split_at_checked(32)?;
    if digest_of(&[rest]) != sum {
        return None;
    }
    let packed = split(rest)?.1;
    let mut text = Vec::new();
    // (what is around the answers is small)
    let limit = (MAX_TEXT as u64).saturating_mul(2);
    flate2::read::DeflateDecoder::new(packed)
        .take(limit)
        .read_to_end(&mut text)
        .ok()?;
    serde_json::from_slice(&text).ok()
}

/// The answers of a file: each with its visual and its key.
fn listed(v: &Value) -> impl Iterator<Item = (Id, Digest, &Value)> {
    let list = v.get("answers").and_then(Value::as_array);
    list.into_iter().flatten().filter_map(|a| {
        let text = |k: &str| a.get(k).and_then(Value::as_str);
        let bound = a.get("bound").and_then(Value::as_bool)?;
        let id = (text("page")?.to_string(), text("visual")?.to_string(), bound);
        Some((id, unhex(text("key")?)?, a.get("data").filter(|d| d.is_object())?))
    })
}

/// What a session keeps of its report.
struct Written {
    path: PathBuf,
    home: Home,
    /// The report and its data's files ([`came_from`]).
    from: Vec<String>,
    /// `None`: nothing told the data, the answers kept before stay as they are.
    base: Option<Digest>,
    view: Option<Value>,
    answers: Vec<(Id, Digest, Arc<Value>)>,
    /// The file the answers were read from, when it was not checked whole yet.
    unchecked: Option<FilePart>,
}

impl Written {
    /// Writes the file: the page at once, the answers when what they were read from was checked whole and is right.
    /// A session that ends does not wait for a quiet moment to check it. `over`: another write takes this one's place.
    fn keep(mut self, over: &AtomicBool, ending: &Ending) {
        if let Some(part) = self.unchecked.take() {
            let answers = std::mem::take(&mut self.answers);
            let base = self.base.take();
            let _ = self.write();
            loop {
                if over.load(Ordering::SeqCst) {
                    return;
                }
                match part.found() {
                    Some(true) => break,
                    Some(false) => return,
                    None => {}
                }
                if ending.wait() && part.settled().is_err() {
                    return;
                }
            }
            (self.answers, self.base) = (answers, base);
        }
        let _ = self.write();
    }

    /// Writes the file, with the answers an earlier one holds of the visuals not asked since.
    fn write(&self) -> Option<()> {
        self.home.ready(Kind::LastState, self.path.parent()?)?;
        let mut base = self.base.map(|b| Value::String(hex(&b)));
        let before = read(&self.path).filter(|b| base.is_none() || b.get("base") == base.as_ref());
        if base.is_none() {
            base = before.as_ref().and_then(|b| b.get("base").cloned());
        }
        let asked: HashSet<&Id> = self.answers.iter().map(|a| &a.0).collect();
        let earlier = before.iter().flat_map(listed).filter(|a| !asked.contains(&a.0));
        let mine = self.answers.iter().map(|(id, k, d)| (id.clone(), *k, &**d));
        let mut text = Vec::new();
        let head = json!({"base": base, "view": self.view});
        serde_json::to_writer(&mut text, &head).ok()?;
        text.pop();
        text.extend_from_slice(b",\"answers\":[");
        let mut first = true;
        for ((page, visual, bound), key, data) in mine.chain(earlier) {
            let one = json!({"page": page, "visual": visual, "bound": bound, "key": hex(&key), "data": data});
            let one = serde_json::to_vec(&one).ok()?;
            if text.len().saturating_add(one.len()) > MAX_TEXT {
                continue;
            }
            if !std::mem::take(&mut first) {
                text.push(b',');
            }
            text.extend_from_slice(&one);
        }
        text.extend_from_slice(b"]}");
        let mut packed = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
        packed.write_all(&text).ok()?;
        let packed = packed.finish().ok()?;
        let from = serde_json::to_vec(&self.from)
            .ok()
            .filter(|f| f.len() <= MAX_FROM)?;
        let file = sealed(&from, &packed);
        if file.len() as u64 > self.home.most(Kind::LastState) {
            return None;
        }
        bicraft_env::files::replace_private(&self.path, &file).ok()?;
        self.home.tidy(Kind::LastState, &self.path);
        Some(())
    }
}

impl Session {
    /// This session belongs to a window on a report: what it last showed is kept for its next opening
    /// ([`Kind::LastState`]).
    pub fn set_last_state(&mut self) {
        self.last_state.window = true;
    }

    /// The folder it is kept in, unless nothing is.
    fn last_state_dir(&self) -> Option<PathBuf> {
        let home = self.last_state.window.then(|| self.kept_home())?;
        home.dir(Kind::LastState)
    }

    /// Whether what the report last showed is kept; `None` for a session that is not a window's.
    pub(crate) fn keeps_last_state(&self) -> Option<bool> {
        self.last_state.window.then(|| self.last_state_dir().is_some())
    }

    /// The report just opened takes the page, the slicers and the filters it was last left with, and the answers kept
    /// stand in for those not evaluated yet ([`crate::SnapshotLimits::last_state`]). True when there are some.
    pub fn restore_last_state(&mut self) -> bool {
        *self.last_state.lock() = Inner::default();
        if self.server.is_some() {
            return false;
        }
        self.kept_home().sweep_behind();
        let kept = self
            .last_state_dir()
            .and_then(|d| file_of(&d, source_path(self)?))
            .and_then(|f| read(&f));
        let Some(kept) = kept else { return false };
        if let Some(view) = kept.get("view").filter(|v| v.is_object()) {
            let mut ix = std::mem::take(&mut self.interactions);
            self.restore_kept(&mut ix, view);
            self.interactions = ix;
        }
        let mut g = self.last_state.lock();
        g.earlier = listed(&kept).map(|(_, k, d)| (k, Arc::new(d.clone()))).collect();
        !g.earlier.is_empty()
    }

    /// Keeps what the report shows now for its next opening: the answers already known, nothing is evaluated. The
    /// file is written by a thread of its own, when something changed since the last one; the answers read from a file
    /// not checked whole yet, once it is ([`Written::keep`]). Does nothing while the report or the model has edits
    /// not saved.
    pub fn keep_last_state(&self) {
        let Some(w) = self.to_keep() else { return };
        let last = &self.last_state;
        let mut writes = last.writes.lock().unwrap_or_else(PoisonError::into_inner);
        // those of the same file end before this one begins: the last one written is the last one asked for
        let (before, others): (Vec<_>, Vec<_>) = std::mem::take(&mut *writes)
            .into_iter()
            .filter(|x| !x.thread.is_finished())
            .partition(|x| x.path == w.path);
        *writes = others;
        for x in &before {
            x.over.store(true, Ordering::SeqCst);
        }
        last.ending.said.notify_all();
        let over = Arc::new(AtomicBool::new(false));
        let (path, mine, ending) = (w.path.clone(), Arc::clone(&over), Arc::clone(&last.ending));
        let run = move || {
            for x in before {
                let _ = x.thread.join();
            }
            w.keep(&mine, &ending);
        };
        let thread = std::thread::Builder::new()
            .name("keep-last-state".into())
            .spawn(run);
        if let Ok(thread) = thread {
            writes.push(Writing { path, over, thread });
        }
    }

    fn to_keep(&self) -> Option<Written> {
        if self.server.is_some() || self.dirty || self.report_dirty {
            return None;
        }
        let path = file_of(&self.last_state_dir()?, source_path(self)?)?;
        let report = self.report.as_ref()?;
        let view = self.kept_state(&self.interactions);
        // the state the next opening will be in: without the selections, the drills and the sorts
        let mut ix = Interactions::default();
        if let Some(v) = &view {
            self.restore_kept(&mut ix, v);
        }
        let effective = crate::interact::effective_shown(self, &ix, report);
        let report = effective.as_ref().map_or(report, |e| &e.data);
        let taken = Taken::default();
        self.last_state.lock().unchecked = None;
        let shown = SnapshotLimits::default();
        let limits = PreviewLimits {
            rows_per_visual: shown.data_rows_per_visual,
            top_rows: false,
            offset: 0,
            reduce: false,
            table_rows: super::STORAGE_TABLE_ROWS,
            fallback_rows: shown.data_table_rows,
            budget: std::time::Duration::ZERO,
            now: super::filters::clock(self),
            utc_offset: super::filters::utc_offset(self),
        };
        let pause = super::Pause {
            on: false,
            main: false,
            only: &HashSet::new(),
            shown_page: false,
            last: Some(Use::Take(&taken)),
        };
        let (pages, visuals) = (shown.pages, shown.visuals_per_page);
        super::report_data(self, report, pages, visuals, &limits, pause);
        super::report_bound(self, report, pages, visuals, &limits, pause);
        let mut answers = taken.into_inner().unwrap_or_else(PoisonError::into_inner);
        let mut g = self.last_state.lock();
        answers.retain(|((page, ..), ..)| g.seen.contains(page));
        let base = g.base.and_then(|b| b.1);
        let text = view.as_ref().map(Value::to_string).unwrap_or_default();
        let keys: Vec<u8> = answers.iter().flat_map(|a| a.1).collect();
        let now = digest_of(&[&base.unwrap_or_default(), text.as_bytes(), &keys]);
        if g.written == Some(now) {
            return None;
        }
        g.written = Some(now);
        let unchecked = g.unchecked.take();
        drop(g);
        Some(Written {
            path,
            home: self.kept_home(),
            from: came_from(self),
            base,
            view,
            answers,
            unchecked,
        })
    }

    /// Page `page` is shown.
    pub(super) fn seen_page(&self, page: &str) {
        if self.last_state.window {
            let mut g = self.last_state.lock();
            if !g.seen.contains(page) {
                g.seen.insert(page.to_string());
            }
        }
    }
}

#[cfg(test)]
#[path = "preview_last_tests.rs"]
pub(super) mod tests;
