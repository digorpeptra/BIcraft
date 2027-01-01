//! The transaction log of a Delta Lake table: the files and the schema of its last version, from
//! the JSON commits and the checkpoints of its `_delta_log` folder
//! (`docs/formats/data-sources.md`, *Delta Lake tables*).
//!
//! Role: parse table schema
//!
//! Written from the Delta Transaction Log Protocol (delta-io/delta, `PROTOCOL.md`). A log that
//! asks for something this reader does not do is refused by name, and one that contradicts the
//! protocol is an error: a table is never answered with rows it does not hold.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use bicraft_parquet::nested::{Nested, Reader as NestedReader};

use super::misc::binary;
use super::{int, parquet, text};
use crate::m::eval::Interp;
use crate::m::json;
use crate::m::remote::force_value;
use crate::m::value::{Record, Res, Table, Value, err, fatal, unsupported};

/// Most commits replayed after the checkpoint.
const MAX_COMMITS: usize = 100_000;

/// Most data files of one version.
const MAX_FILES: usize = 1_000_000;

/// The reader features this reader honours.
const FEATURES: &[&str] = &[
    "columnMapping",
    "deletionVectors",
    "timestampNtz",
    "typeWidening",
    "v2Checkpoint",
    "vacuumProtocolCheck",
];

/// An error in the log: `DataFormat.Error`.
pub(super) fn bad<T>(message: impl std::fmt::Display) -> Res<T> {
    err(
        "DataFormat.Error",
        format!("The Delta table is not valid: {message}."),
    )
}

pub(super) fn refused<T>(what: impl std::fmt::Display) -> Res<T> {
    unsupported(format!("Delta Lake tables: {what}"))
}

// ---------------------------------------------------------------------------
// The folder.

/// One folder of a listing with the shape of `Folder.Contents`: `Name`, and `Content`, a file's
/// bytes or a folder's own listing.
struct Folder {
    table: Rc<Table>,
    content: usize,
    names: HashMap<Rc<str>, usize>,
}

impl Folder {
    fn new(table: &Rc<Table>) -> Res<Self> {
        let (Some(name), Some(content)) = (table.index("Name"), table.index("Content")) else {
            return err(
                "Expression.Error",
                "`DeltaLake.Table` reads a folder listing with the columns Name and Content, as \
                 `Folder.Contents` gives it.",
            );
        };
        let mut names = HashMap::with_capacity(table.rows.len());
        for i in 0..table.rows.len() {
            let name = table.rows.value(i, name).check()?;
            if names.insert(Rc::from(text(&name)?), i).is_some() {
                return bad(format!("its folder lists `{}` twice", text(&name)?));
            }
        }
        Ok(Self {
            table: Rc::clone(table),
            content,
            names,
        })
    }

    fn get(&self, name: &str) -> Res<Option<Value>> {
        let row = self.names.get(name);
        row.map(|i| self.table.rows.value(*i, self.content).check())
            .transpose()
    }
}

/// The table's folder and those below it, each indexed the first time a file is taken from it.
pub(super) struct Tree {
    folders: HashMap<String, Folder>,
}

impl Tree {
    pub(super) fn new(root: &Rc<Table>) -> Res<Self> {
        let folders = HashMap::from([(String::new(), Folder::new(root)?)]);
        Ok(Self { folders })
    }

    /// The folder at `path` (`a/b`; the root is empty); `None` when there is none.
    fn folder(&mut self, interp: &mut Interp, path: &str) -> Res<Option<&Folder>> {
        if !self.folders.contains_key(path) {
            let mut at = String::new();
            for name in path.split('/') {
                let next = if at.is_empty() {
                    name.to_string()
                } else {
                    format!("{at}/{name}")
                };
                if !self.folders.contains_key(&next) {
                    let content = self.folders.get(&at).map(|f| f.get(name)).transpose()?.flatten();
                    let Some(content) = content else {
                        return Ok(None);
                    };
                    let Value::Table(table) = force_value(interp, content)? else {
                        return Ok(None);
                    };
                    interp.tick(table.rows.len() as u64)?;
                    self.folders.insert(next.clone(), Folder::new(&table)?);
                }
                at = next;
            }
        }
        Ok(self.folders.get(path))
    }

    /// The content of the file at `path`, which the log names.
    pub(super) fn file(&mut self, interp: &mut Interp, path: &str) -> Res<Value> {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let folder = self.folder(interp, folder)?;
        match folder.map(|f| f.get(name)).transpose()?.flatten() {
            Some(v @ Value::Binary(_)) => Ok(v),
            _ => err(
                "DataSource.Error",
                format!("The Delta table's log names the file `{path}`, which is not in its folder."),
            ),
        }
    }
}

// ---------------------------------------------------------------------------
// The files of the log.

/// How the checkpoint of one version is stored, the first preferred.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Checkpoint {
    Classic(String),
    /// Named with a UUID, in Parquet or JSON.
    Named(String),
    /// Part `part` of `of`.
    Part {
        of: u32,
        part: u32,
        name: String,
    },
}

enum LogFile {
    Commit,
    Checkpoint(Checkpoint),
}

/// The version and the role of a file of the log; `None` for the files a reader does without
/// (checksums, compacted commits, `_last_checkpoint`).
fn log_file(name: &str) -> Res<Option<(u64, LogFile)>> {
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    let Some((version, rest)) = name.split_at_checked(20) else {
        return Ok(None);
    };
    if !digits(version, 20) {
        return Ok(None);
    }
    let file = if rest == ".json" {
        LogFile::Commit
    } else if let Some(rest) = rest.strip_prefix(".checkpoint.") {
        let name = name.to_string();
        let fields: Vec<&str> = rest.split('.').collect();
        LogFile::Checkpoint(match fields.as_slice() {
            ["parquet"] => Checkpoint::Classic(name),
            [part, of, "parquet"] if digits(part, 10) && digits(of, 10) => {
                let (Ok(part), Ok(of)) = (part.parse(), of.parse()) else {
                    return bad(format!("`{name}` is a part out of range"));
                };
                Checkpoint::Part { of, part, name }
            }
            [_, "parquet" | "json"] => Checkpoint::Named(name),
            _ => return Ok(None),
        })
    } else {
        return Ok(None);
    };
    // versions are 64-bit signed integers
    match version.parse::<i64>().ok().and_then(|v| u64::try_from(v).ok()) {
        Some(v) => Ok(Some((v, file))),
        None => bad(format!("the version of `{name}` is out of range")),
    }
}

/// The files of the checkpoint to read among those of one version; `None` when it misses parts.
fn complete(mut forms: Vec<Checkpoint>) -> Option<Vec<String>> {
    forms.sort();
    let mut sets: BTreeMap<u32, Vec<(u32, String)>> = BTreeMap::new();
    for form in forms {
        match form {
            Checkpoint::Classic(name) | Checkpoint::Named(name) => return Some(vec![name]),
            Checkpoint::Part { of, part, name } => sets.entry(of).or_default().push((part, name)),
        }
    }
    let whole = sets.into_iter().find(|(of, parts)| {
        parts.len() as u64 == u64::from(*of) && parts.iter().zip(1..).all(|((part, _), i)| *part == i)
    });
    whole.map(|(_, parts)| parts.into_iter().map(|(_, name)| name).collect())
}

// ---------------------------------------------------------------------------
// Actions.

/// The non-null field `name` of a record.
fn field<'a>(r: &'a Record, name: &str) -> Option<&'a Value> {
    r.get(name).filter(|v| !v.is_null())
}

fn need_text<'a>(r: &'a Record, name: &str, of: &str) -> Res<&'a str> {
    match field(r, name) {
        Some(Value::Text(t)) => Ok(t),
        _ => bad(format!("a `{of}` without its `{name}`")),
    }
}

fn need_record<'a>(r: &'a Record, name: &str, of: &str) -> Res<&'a Rc<Record>> {
    match field(r, name) {
        Some(Value::Record(r)) => Ok(r),
        _ => bad(format!("a `{of}` without its `{name}`")),
    }
}

fn texts(v: &Value, what: &str) -> Res<Vec<Rc<str>>> {
    let Value::List(items) = v else {
        return bad(format!("`{what}` is not a list"));
    };
    let item = |v: &Value| match v {
        Value::Text(t) => Ok(Rc::clone(t)),
        _ => bad(format!("`{what}` holds something else than text")),
    };
    items.iter().map(item).collect()
}

/// A `path` of the log, a URI, with its `%XX` escapes decoded.
fn decoded(path: &str) -> Res<String> {
    let mut out = Vec::with_capacity(path.len());
    let mut bytes = path.bytes();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let mut hex = || bytes.next().and_then(|h| char::from(h).to_digit(16));
        match (hex(), hex()) {
            (Some(h), Some(l)) => out.push((h * 16 + l) as u8),
            _ => return bad(format!("the path `{path}` holds an incomplete escape")),
        }
    }
    match String::from_utf8(out) {
        Ok(s) if !s.is_empty() => Ok(s),
        _ => bad(format!("the path `{path}` cannot be read")),
    }
}

/// Whether a path is absolute: it starts with `/` or with a URI scheme.
fn is_absolute(path: &str) -> bool {
    let scheme = path.split_once(':').map(|(scheme, _)| scheme);
    path.starts_with('/')
        || scheme.is_some_and(|s| {
            s.starts_with(|c: char| c.is_ascii_alphabetic())
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
        })
}

/// Where the rows deleted of a file are written.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Vector {
    /// `u`: a file of the table's folder, `i`: in the log, `p`: a file anywhere.
    pub storage: String,
    pub at: String,
    pub offset: Option<i64>,
}

/// The rows deleted of a data file.
pub(super) struct Deleted {
    pub vector: Vector,
    /// The bytes of the vector, and how many rows it deletes.
    pub bytes: i64,
    pub rows: i64,
}

/// The part of a file that identifies it in the log: its path and its deletion vector's id.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct FileKey {
    path: String,
    vector: Option<Vector>,
    absolute: bool,
}

fn file_key(action: &Record, of: &str) -> Res<FileKey> {
    let raw = need_text(action, "path", of)?;
    let absolute = is_absolute(raw);
    let path = decoded(raw)?;
    if !absolute && path.split('/').any(|s| matches!(s, "" | "." | "..")) {
        return bad(format!("the path `{raw}` leaves the table's folder"));
    }
    let vector = match field(action, "deletionVector") {
        None => None,
        Some(Value::Record(v)) => {
            let part = |name| need_text(v, name, "deletionVector");
            Some(Vector {
                storage: part("storageType")?.into(),
                at: part("pathOrInlineDv")?.into(),
                offset: field(v, "offset").map(int).transpose()?,
            })
        }
        Some(_) => return bad("a `deletionVector` that is not a record"),
    };
    Ok(FileKey {
        path,
        vector,
        absolute,
    })
}

/// A data file of the table.
pub(super) struct DataFile {
    /// Its path in the table's folder.
    pub path: String,
    /// Its partition values, by the partition columns' physical names.
    pub partition: Rc<Record>,
    pub deleted: Option<Deleted>,
    /// What the log says of its values, a JSON text ([`super::delta_prune`]).
    pub stats: Option<Rc<str>>,
    /// Its bytes, as the log says.
    pub size: u64,
}

/// A file of the table, as the log added it.
struct Added {
    /// Its place in the log.
    place: usize,
    partition: Rc<Record>,
    /// What its deletion vector says of itself.
    vector: Option<Rc<Record>>,
    stats: Option<Rc<str>>,
    size: u64,
}

/// The state of the table as the log is replayed.
#[derive(Default)]
struct Replay {
    protocol: Option<Rc<Record>>,
    metadata: Option<Rc<Record>>,
    files: HashMap<FileKey, Added>,
    added: usize,
    sidecars: Vec<String>,
}

impl Replay {
    fn add(&mut self, action: &Record) -> Res<FileKey> {
        let key = file_key(action, "add")?;
        let partition = match action.get("partitionValues") {
            // a checkpoint's empty map ([`items_of`])
            Some(Value::List(l)) if l.is_empty() => Rc::new(Record::new(Vec::new())),
            _ => Rc::clone(need_record(action, "partitionValues", "add")?),
        };
        self.added = self.added.saturating_add(1);
        let vector = match field(action, "deletionVector") {
            Some(Value::Record(v)) => Some(Rc::clone(v)),
            _ => None,
        };
        let added = Added {
            place: self.added,
            partition,
            vector,
            stats: match field(action, "stats") {
                Some(Value::Text(t)) => Some(Rc::clone(t)),
                _ => None,
            },
            // (a guess of the work, no more)
            size: match field(action, "size") {
                Some(Value::Number(n)) => n.f() as u64,
                _ => 0,
            },
        };
        self.files.insert(key.clone(), added);
        if self.files.len() > MAX_FILES {
            return fatal(crate::Error::LimitExceeded(format!(
                "a Delta table of more than {MAX_FILES} files"
            )));
        }
        Ok(key)
    }

    fn remove(&mut self, interp: &mut Interp, action: &Record) -> Res<FileKey> {
        let key = file_key(action, "remove")?;
        if self.files.remove(&key).is_none() && key.absolute {
            // the log may name a file of the folder by its full path: which one is not known
            interp.tick(self.files.len() as u64)?;
            let same = |f: &FileKey| key.path.strip_suffix(&f.path).is_some_and(|p| p.ends_with('/'));
            if self.files.keys().any(|f| !f.absolute && same(f)) {
                return refused(format!("the file `{}` removed by an absolute path", key.path));
            }
        }
        Ok(key)
    }

    /// Applies the actions of one commit or, with `checkpoint`, of a part of a checkpoint.
    fn apply(&mut self, interp: &mut Interp, actions: Vec<Value>, checkpoint: bool) -> Res<()> {
        // a file added and removed by one commit leaves its state unknown
        let mut seen: HashMap<FileKey, bool> = HashMap::new();
        for action in actions {
            let Value::Record(action) = action else {
                return bad("an action that is not a record");
            };
            interp.tick(1)?;
            for (name, value) in action.names.iter().zip(&action.values) {
                if value.is_null() {
                    continue;
                }
                let known = matches!(&**name, "protocol" | "metaData" | "add")
                    || (&**name == "remove" && !checkpoint)
                    || (&**name == "sidecar" && checkpoint);
                if !known {
                    continue;
                }
                let Value::Record(value) = value else {
                    return bad(format!("a `{name}` that is not a record"));
                };
                let key = match &**name {
                    "protocol" => {
                        self.protocol = Some(Rc::clone(value));
                        continue;
                    }
                    "metaData" => {
                        self.metadata = Some(Rc::clone(value));
                        continue;
                    }
                    "sidecar" => {
                        self.sidecars.push(decoded(need_text(value, "path", "sidecar")?)?);
                        continue;
                    }
                    "add" => self.add(value)?,
                    _ => self.remove(interp, value)?,
                };
                let added = &**name == "add";
                let path = key.path.clone();
                // a checkpoint names each file once
                if !checkpoint && seen.insert(key, added).is_some_and(|before| before != added) {
                    return bad(format!("one commit adds and removes the file `{path}`"));
                }
            }
        }
        Ok(())
    }
}

/// The JSON actions of `content`, one per line.
fn json_actions(interp: &mut Interp, name: &str, content: &Value) -> Res<Vec<Value>> {
    let bytes = binary(content)?;
    interp.tick((bytes.len() / 64) as u64)?;
    let Ok(lines) = std::str::from_utf8(&bytes) else {
        return bad(format!("`{name}` is not UTF-8 text"));
    };
    let mut out = Vec::new();
    for (i, line) in lines.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match json::parse(line, interp.limits.max_depth, interp.limits.max_rows) {
            Ok(v) => out.push(v),
            Err(e) => return bad(format!("line {} of `{name}` is not JSON: {}", i + 1, e.0)),
        }
    }
    if out.is_empty() {
        return bad(format!("`{name}` holds no action"));
    }
    Ok(out)
}

/// The columns of a checkpoint that are read: what [`Replay::apply`] uses.
fn checkpoint_column(path: &[&str]) -> bool {
    matches!(
        path,
        ["protocol", "minReaderVersion" | "readerFeatures", ..]
            | [
                "metaData",
                "schemaString" | "partitionColumns" | "configuration",
                ..
            ]
            | ["metaData", "format", "provider"]
            | ["add", "path" | "partitionValues" | "deletionVector" | "size", ..]
            | ["sidecar", "path"]
    )
}

/// A checkpoint's value as the JSON of a commit would give it: `LIST` groups as lists, `MAP`
/// groups as records.
fn from_nested(v: Nested) -> Res<Value> {
    use bicraft_parquet::Value as P;
    Ok(match v {
        Nested::Null | Nested::Value(P::Null) => Value::Null,
        Nested::Value(P::Text(t)) => Value::text(t),
        Nested::Value(P::Int(i)) => Value::Number(crate::m::value::Num::int(i128::from(i))),
        Nested::Value(P::Bool(b)) => Value::Logical(b),
        Nested::Value(_) => return bad("a checkpoint value of another type"),
        Nested::List(_) => return bad("a checkpoint column that repeats"),
        Nested::Group(mut fields) => {
            if let [(_, Nested::List(_))] = fields.as_slice() {
                let Some((_, Nested::List(items))) = fields.pop() else {
                    return Ok(Value::Null);
                };
                return items_of(items);
            }
            let mut out = Vec::with_capacity(fields.len());
            for (name, v) in fields {
                out.push((Rc::from(&*name), from_nested(v)?));
            }
            Value::Record(Rc::new(Record::new(out)))
        }
    })
}

/// The items of a `LIST` (a group of one field each, or bare values) or a `MAP` (a group of a
/// key and a value each).
fn items_of(items: Vec<Nested>) -> Res<Value> {
    let mut list = Vec::new();
    let mut map: Vec<(Rc<str>, Value)> = Vec::new();
    for item in items {
        let mut fields = match item {
            Nested::Group(fields) => fields.into_iter().map(|(_, v)| v),
            other => {
                list.push(from_nested(other)?);
                continue;
            }
        };
        match (fields.next(), fields.next(), fields.next()) {
            (Some(v), None, None) => list.push(from_nested(v)?),
            (Some(key), Some(v), None) => match from_nested(key)? {
                Value::Text(key) if !map.iter().any(|(k, _)| *k == key) => map.push((key, from_nested(v)?)),
                _ => return bad("a checkpoint map with a key twice or without text"),
            },
            _ => return bad("a checkpoint list of another shape"),
        }
    }
    match (list.is_empty(), map.is_empty()) {
        // an empty map too, which looks the same ([`Replay::add`])
        (_, true) => Ok(Value::list(list)),
        (true, false) => Ok(Value::Record(Rc::new(Record::new(map)))),
        (false, false) => bad("a checkpoint list of another shape"),
    }
}

/// The largest checkpoint whose files' statistics are read too: they are only of use to leave files out.
const WITH_STATS: u64 = 64 << 20;

/// Reads a Parquet checkpoint or sidecar into `replay`, row group by row group.
fn parquet_actions(interp: &mut Interp, replay: &mut Replay, content: &Value) -> Res<()> {
    let caps = bicraft_parquet::Caps {
        max_cells: 32_000_000,
        max_value_bytes: interp.limits.max_bytes,
        max_value_total: interp.limits.max_bytes,
        ..parquet::caps(&interp.limits)
    };
    let source = parquet::source(content)?;
    let stats = bicraft_parquet::Source::size(&source) <= WITH_STATS;
    let read = |path: &[&str]| checkpoint_column(path) || stats && path == ["add", "stats"];
    let mut reader = match NestedReader::open(source, &caps, &read) {
        Ok(r) => r,
        Err(e) => return parquet::pq_err(e),
    };
    for i in 0..reader.groups() {
        let rows = match reader.read_group(i) {
            Ok(rows) => rows,
            Err(e) => return parquet::pq_err(e),
        };
        let actions = rows.into_iter().map(from_nested).collect::<Res<Vec<Value>>>()?;
        replay.apply(interp, actions, true)?;
    }
    Ok(())
}

/// The table's last version: its schema and its files, in the order the log added them.
pub(super) struct Snapshot {
    pub columns: Vec<DeltaColumn>,
    /// Whether the columns are found in the files by their numbers.
    pub by_id: bool,
    /// Whether a file may hold a narrower type than the table's.
    pub widened: bool,
    pub files: Vec<DataFile>,
}

const LOG: &str = "_delta_log";

/// Replays the log of the table in `tree`.
pub(super) fn snapshot(interp: &mut Interp, tree: &mut Tree) -> Res<Snapshot> {
    let Some(log) = tree.folder(interp, LOG)? else {
        return err(
            "DataSource.Error",
            "The folder holds no `_delta_log` folder: `DeltaLake.Table` reads the listing of a Delta \
             table's own folder, as a tree (`Folder.Contents`, not `Folder.Files`).",
        );
    };
    let mut commits: BTreeMap<u64, String> = BTreeMap::new();
    let mut checkpoints: BTreeMap<u64, Vec<Checkpoint>> = BTreeMap::new();
    for name in log.names.keys() {
        match log_file(name)? {
            Some((v, LogFile::Commit)) => {
                commits.insert(v, name.to_string());
            }
            Some((v, LogFile::Checkpoint(c))) => checkpoints.entry(v).or_default().push(c),
            None => {}
        }
    }
    let newest = checkpoints.keys().next_back().copied();
    let start = checkpoints
        .into_iter()
        .rev()
        .find_map(|(v, forms)| complete(forms).map(|names| (v, names)));
    let mut replay = Replay::default();
    // versions are at most `i64::MAX`, so the next one exists
    let mut next = start.as_ref().map_or(0, |(v, _)| v.saturating_add(1));
    let commits = commits.split_off(&next);
    if commits.len() > MAX_COMMITS {
        return fatal(crate::Error::LimitExceeded(format!(
            "a Delta table of more than {MAX_COMMITS} commits after its checkpoint"
        )));
    }
    if commits.is_empty() && start.is_none() {
        return bad("its `_delta_log` folder holds no commit");
    }
    // a missing commit is found before anything is read
    for version in commits.keys() {
        if *version != next {
            return bad(format!("the commit of version {next} is missing"));
        }
        next = next.saturating_add(1);
    }
    // a part of a newer checkpoint says that the table has its version
    if newest.is_some_and(|v| v >= next) {
        return bad(format!("the commit of version {next} is missing"));
    }
    for name in start.iter().flat_map(|(_, names)| names) {
        let content = tree.file(interp, &format!("{LOG}/{name}"))?;
        if name.ends_with(".json") {
            let actions = json_actions(interp, name, &content)?;
            replay.apply(interp, actions, true)?;
        } else {
            parquet_actions(interp, &mut replay, &content)?;
        }
    }
    for name in std::mem::take(&mut replay.sidecars) {
        if name.contains('/') {
            return refused(format!("the checkpoint file `{name}` named with its folder"));
        }
        let content = tree.file(interp, &format!("{LOG}/_sidecars/{name}"))?;
        parquet_actions(interp, &mut replay, &content)?;
    }
    let mut bytes = 0usize;
    for name in commits.values() {
        let content = tree.file(interp, &format!("{LOG}/{name}"))?;
        bytes = bytes.saturating_add(binary(&content)?.len());
        interp
            .limits
            .check_bytes(bytes, "a Delta table's log")
            .or_else(fatal)?;
        let actions = json_actions(interp, name, &content)?;
        replay.apply(interp, actions, false)?;
    }
    replay.finish(interp)
}

// ---------------------------------------------------------------------------
// The protocol, the schema and the files.

/// A column's type (*Schema Serialization Format*).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum DeltaType {
    Text,
    /// A signed integer of this many bits.
    Int(u32),
    Float,
    Double,
    Decimal,
    Logical,
    Binary,
    Date,
    Timestamp,
    TimestampNtz,
    /// Always null, never in the data files.
    Void,
    Struct(Vec<DeltaColumn>),
    Array(Box<DeltaType>),
    /// The types of its keys and of its values.
    Map(Box<(DeltaType, DeltaType)>),
}

/// A column of the table, or a field of a struct.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DeltaColumn {
    pub name: Rc<str>,
    /// Its name in the data files and in the partition values.
    pub physical: Rc<str>,
    /// Its number in the data files, when the columns are found by it.
    pub id: Option<i32>,
    pub ty: DeltaType,
    pub partition: bool,
}

/// How the schema names the columns of the files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mapping {
    None,
    Name,
    Id,
}

/// What the protocol asks of a reader.
struct Asked {
    mapping: bool,
    widened: bool,
}

fn primitive(name: &str) -> Option<DeltaType> {
    Some(match name {
        "string" => DeltaType::Text,
        "long" => DeltaType::Int(64),
        "integer" => DeltaType::Int(32),
        "short" => DeltaType::Int(16),
        "byte" => DeltaType::Int(8),
        "float" => DeltaType::Float,
        "double" => DeltaType::Double,
        "boolean" => DeltaType::Logical,
        "binary" => DeltaType::Binary,
        "date" => DeltaType::Date,
        "timestamp" => DeltaType::Timestamp,
        "timestamp_ntz" => DeltaType::TimestampNtz,
        "void" => DeltaType::Void,
        d if d == "decimal" || (d.starts_with("decimal(") && d.ends_with(')')) => DeltaType::Decimal,
        _ => return None,
    })
}

/// The type of the column `column`, or of what it holds.
fn delta_type(column: &str, ty: Option<&Value>, asked: &Asked, mapping: Mapping) -> Res<DeltaType> {
    let nested = match ty {
        Some(Value::Text(name)) => match primitive(name) {
            Some(ty) => return Ok(ty),
            None => return refused(format!("the type `{name}` of the column `{column}`")),
        },
        Some(Value::Record(nested)) => nested,
        _ => return bad(format!("the column `{column}` has no type")),
    };
    let of = |name: &str| delta_type(column, nested.get(name), asked, mapping);
    Ok(match need_text(nested, "type", "type")? {
        "struct" => DeltaType::Struct(fields(nested, asked, mapping)?),
        "array" => DeltaType::Array(Box::new(of("elementType")?)),
        "map" => DeltaType::Map(Box::new((of("keyType")?, of("valueType")?))),
        other => return refused(format!("the type `{other}` of the column `{column}`")),
    })
}

/// Whether a file's values of type `from` are read as the wider `to` (*Type Widening*).
pub(super) fn widens(from: &DeltaType, to: &DeltaType) -> bool {
    use DeltaType as T;
    match (from, to) {
        (T::Int(from), T::Int(to)) => from <= to,
        (T::Int(from), T::Double) => *from <= 32,
        (T::Int(_) | T::Decimal, T::Decimal) | (T::Float, T::Double) | (T::Date, T::TimestampNtz) => true,
        _ => false,
    }
}

/// Refuses a change of the field's type the protocol does not describe.
fn check_changes(name: &str, metadata: &Record) -> Res<()> {
    let changes = match field(metadata, "delta.typeChanges") {
        None => return Ok(()),
        Some(Value::List(changes)) => changes,
        Some(_) => return bad(format!("the type changes of the column `{name}` are not a list")),
    };
    for change in changes.iter() {
        let Value::Record(change) = change else {
            return bad(format!("a type change of the column `{name}` is not a record"));
        };
        let (from, to) = (
            need_text(change, "fromType", "delta.typeChanges")?,
            need_text(change, "toType", "delta.typeChanges")?,
        );
        let known = primitive(from).zip(primitive(to));
        if !known.is_some_and(|(from, to)| widens(&from, &to)) {
            return refused(format!(
                "the column `{name}` changed from the type `{from}` to `{to}`"
            ));
        }
    }
    Ok(())
}

/// The fields of a struct, the table's schema being one.
fn fields(of: &Record, asked: &Asked, mapping: Mapping) -> Res<Vec<DeltaColumn>> {
    let Some(Value::List(fields)) = field(of, "fields") else {
        return bad("a struct of its schema has no `fields`");
    };
    let mut out = Vec::with_capacity(fields.len());
    for f in fields.iter() {
        let Value::Record(f) = f else {
            return bad("a column of its schema is not a record");
        };
        let name = need_text(f, "name", "field")?;
        let metadata = || need_record(f, "metadata", "field");
        let physical = match mapping {
            Mapping::None => name,
            _ => need_text(metadata()?, "delta.columnMapping.physicalName", "field")?,
        };
        let id = match mapping {
            Mapping::Id => match field(metadata()?, "delta.columnMapping.id")
                .map(int)
                .transpose()?
            {
                Some(id) => match i32::try_from(id) {
                    Ok(id) => Some(id),
                    Err(_) => return bad(format!("the number of the column `{name}` is out of range")),
                },
                None => return bad(format!("the column `{name}` has no number")),
            },
            _ => None,
        };
        if asked.widened
            && let Some(Value::Record(metadata)) = field(f, "metadata")
        {
            check_changes(name, metadata)?;
        }
        out.push(DeltaColumn {
            name: Rc::from(name),
            physical: Rc::from(physical),
            id,
            ty: delta_type(name, f.get("type"), asked, mapping)?,
            partition: false,
        });
    }
    Ok(out)
}

/// Checks that this reader may read the table; returns what it must honour.
fn check_protocol(protocol: &Record) -> Res<Asked> {
    let version = match field(protocol, "minReaderVersion") {
        Some(v) => int(v)?,
        None => return bad("a `protocol` without its `minReaderVersion`"),
    };
    let asked = |mapping, widened| Ok(Asked { mapping, widened });
    match version {
        1 => asked(false, false),
        2 => asked(true, false),
        3 => {
            let Some(features) = field(protocol, "readerFeatures") else {
                return bad("a `protocol` of reader version 3 without its `readerFeatures`");
            };
            let features = texts(features, "readerFeatures")?;
            if let Some(f) = features.iter().find(|f| !FEATURES.contains(&&***f)) {
                return refused(format!("the reader feature `{f}`"));
            }
            let has = |feature: &str| features.iter().any(|f| &**f == feature);
            asked(has("columnMapping"), has("typeWidening"))
        }
        v if v > 3 => refused(format!("the reader version {v}")),
        v => bad(format!("the reader version {v}")),
    }
}

/// The table's columns, and whether they are found by their numbers.
fn columns(interp: &Interp, metadata: &Record, asked: &Asked) -> Res<(Vec<DeltaColumn>, bool)> {
    if let Some(Value::Record(format)) = field(metadata, "format")
        && let Some(provider) = field(format, "provider")
        && !text(provider)?.eq_ignore_ascii_case("parquet")
    {
        return refused(format!("data files in the format `{}`", text(provider)?));
    }
    let mode = match field(metadata, "configuration") {
        Some(Value::Record(c)) if asked.mapping => match field(c, "delta.columnMapping.mode") {
            Some(mode) => text(mode)?,
            None => "none",
        },
        _ => "none",
    };
    let mapping = match mode {
        "none" => Mapping::None,
        "name" => Mapping::Name,
        "id" => Mapping::Id,
        other => return refused(format!("the column mapping mode `{other}`")),
    };
    let partitions = match field(metadata, "partitionColumns") {
        Some(v) => texts(v, "partitionColumns")?,
        None => return bad("a `metaData` without its `partitionColumns`"),
    };
    let schema = need_text(metadata, "schemaString", "metaData")?;
    let schema = match json::parse(schema, interp.limits.max_depth, interp.limits.max_rows) {
        Ok(Value::Record(r)) => r,
        Ok(_) => return bad("its `schemaString` is not a struct"),
        Err(e) => return bad(format!("its `schemaString` is not JSON: {}", e.0)),
    };
    let mut out = fields(&schema, asked, mapping)?;
    interp.limits.check_columns(out.len()).or_else(fatal)?;
    for c in &mut out {
        c.partition = partitions.contains(&c.name);
        if c.partition
            && matches!(
                c.ty,
                DeltaType::Struct(_) | DeltaType::Array(_) | DeltaType::Map(_)
            )
        {
            return bad(format!("its partition column `{}` is nested", c.name));
        }
    }
    if let Some(p) = partitions.iter().find(|p| !out.iter().any(|c| c.name == **p)) {
        return bad(format!("its partition column `{p}` is not in its schema"));
    }
    Ok((out, mapping == Mapping::Id))
}

impl Replay {
    fn finish(self, interp: &Interp) -> Res<Snapshot> {
        let Some(protocol) = &self.protocol else {
            return bad("its log has no `protocol` action");
        };
        let asked = check_protocol(protocol)?;
        let Some(metadata) = &self.metadata else {
            return bad("its log has no `metaData` action");
        };
        let (columns, by_id) = columns(interp, metadata, &asked)?;
        let mut files = Vec::with_capacity(self.files.len());
        for (key, added) in self.files {
            if key.absolute {
                return refused(format!("the file `{}` named by an absolute path", key.path));
            }
            let deleted = match key.vector.zip(added.vector) {
                Some((vector, says)) => {
                    let need = |name: &str| match field(&says, name) {
                        Some(v) => int(v),
                        None => bad(format!("a `deletionVector` without its `{name}`")),
                    };
                    Some(Deleted {
                        vector,
                        bytes: need("sizeInBytes")?,
                        rows: need("cardinality")?,
                    })
                }
                None => None,
            };
            let file = DataFile {
                path: key.path,
                partition: added.partition,
                deleted,
                stats: added.stats,
                size: added.size,
            };
            files.push((added.place, file));
        }
        files.sort_by_key(|(place, _)| *place);
        let files = files.into_iter().map(|(_, f)| f).collect();
        Ok(Snapshot {
            columns,
            by_id,
            widened: asked.widened,
            files,
        })
    }
}
