//! More files `file.open` reads (ROADMAP M11.36), each into a new, unsaved model (as
//! `model.new` makes one: save it with `file.save_as`), so `objects.import` takes them as a
//! source too (it opens its source with `file.open`):
//!
//! - `.vpax` (VertiPaq Analyzer): the `Model.bim` part when there is one, else the model
//!   `DaxModel.json` describes, and its storage statistics; there is no data;
//! - `.pbids` (Power BI data source file): one table per connection, its query built from the
//!   connection's protocol and address;
//! - `.pq` / `.m` (M text: a section document, or one expression) and `.pqt` (Power Query
//!   template: a ZIP holding `MashupDocument.pq` and its metadata): the queries;
//! - Dataflow Gen2 (`mashup.pq` with its `queryMetadata.json`, either file opened) and the CDM
//!   `model.json` of a dataflow (entities, their attributes and the `pbi:mashup` document) or the
//!   `*.manifest.cdm.json` of a CDM folder with its schema documents.
//!
//! What a file holds and the reader does not use is listed in the result (`unread`, and one of
//! the `notes`), never dropped in silence (`unread.rs`).
//!
//! The layouts are in `docs/formats/import-sources.md`, from public descriptions only. Inputs
//! are hostile: sizes are capped, ZIPs read with decompression caps, JSON nesting is capped by
//! the JSON parser (128 levels), M nesting by `bicraft_data::Limits`; nothing here parses XML,
//! so DTDs and entities are never expanded.

use crate::cdm_manifest::MAX_FILES;
use bicraft_model::NameCase;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bicraft_model::{Column, DataType, NamedExpression, Partition, Relationship, SemanticModel, Table};
use serde_json::{Map, Value, json};

use crate::Session;
use crate::pbids::lit;
use crate::unread::Unread;

/// Largest text file read (`.pbids`, `.pq`, `.m`, `model.json`, `queryMetadata.json`).
pub const MAX_TEXT_BYTES: u64 = 64 << 20;
/// Largest ZIP read (`.vpax`, `.pqt`).
pub const MAX_ZIP_BYTES: u64 = 512 << 20;
/// Decompression caps of those ZIPs (a ZIP bomb is refused part by part).
const ZIP_LIMITS: bicraft_opc::ReadLimits = bicraft_opc::ReadLimits {
    max_part_bytes: 512 << 20,
    max_total_bytes: 1 << 30,
};
/// [`ZIP_LIMITS`], and on a server a quarter of its memory limit at most.
fn zip_limits() -> bicraft_opc::ReadLimits {
    crate::sandbox::zip_limits(ZIP_LIMITS, bicraft_mem::served_limit())
}
/// Most connections, queries, entities or tables read from one file.
pub const MAX_OBJECTS: usize = 10_000;

/// The kinds of file this module reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Vpax,
    Pbids,
    /// M text (`.pq`, `.m`).
    M,
    Pqt,
    /// A CDM `model.json`.
    Cdm,
    /// A Dataflow Gen2 `queryMetadata.json` (the M document passed apart).
    Dataflow,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Vpax => "vpax",
            Kind::Pbids => "pbids",
            Kind::M => "m",
            Kind::Pqt => "pqt",
            Kind::Cdm => "cdm",
            Kind::Dataflow => "dataflow",
        }
    }
}

/// Most notes and places the snapshot carries ([`Session::import_notes`]).
const MAX_SHOWN: usize = 200;
/// Longest name or text of a note the snapshot carries.
const MAX_SHOWN_TEXT: usize = 200;

/// A remark on how a file was read: its text, and its `kind` with the names it speaks of, for the
/// window to say it in its own language.
#[derive(Debug, Clone)]
pub struct Note {
    pub kind: &'static str,
    pub text: String,
    pub names: Vec<(&'static str, String)>,
}

impl Note {
    pub(crate) fn new(kind: &'static str, text: impl Into<String>, names: &[(&'static str, &str)]) -> Note {
        Note {
            kind,
            text: text.into(),
            names: names.iter().map(|(k, v)| (*k, (*v).to_string())).collect(),
        }
    }

    /// `{kind, text, <each name>}`, its texts cut.
    fn to_json(&self) -> Value {
        let cut = |t: &str| Value::String(t.chars().take(MAX_SHOWN_TEXT).collect());
        let mut o = Map::new();
        o.insert("kind".into(), json!(self.kind));
        o.insert("text".into(), cut(&self.text));
        for (k, v) in &self.names {
            o.insert((*k).into(), cut(v));
        }
        Value::Object(o)
    }
}

/// What a reader made of a file.
#[derive(Debug, Clone)]
pub struct Imported {
    pub kind: Kind,
    pub model: SemanticModel,
    /// `.vpax`: the storage statistics.
    pub statistics: Option<Value>,
    pub notes: Vec<Note>,
    /// What the file says about itself and the model has no place for (its producer, its dates,
    /// the kinds of its connections).
    pub about: Map<String, Value>,
    /// The fields and parts of the file the reader did not use.
    pub unread: Unread,
}

impl Imported {
    pub(crate) fn new(kind: Kind, model: SemanticModel) -> Imported {
        Imported {
            kind,
            model,
            statistics: None,
            notes: Vec::new(),
            about: Map::new(),
            unread: Unread::default(),
        }
    }
}

/// The kind of `path` by its extension (`json` files by their content, read by [`read_path`]).
pub fn kind_of_path(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "vpax" => Some("vpax"),
        "pbids" => Some("pbids"),
        "pq" | "m" => Some("m"),
        "pqt" => Some("pqt"),
        "json" => Some("json"),
        _ => None,
    }
}

fn read_capped(path: &Path, cap: u64) -> Result<Vec<u8>, String> {
    let len = std::fs::metadata(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .len();
    if len > cap {
        return Err(format!(
            "{}: {len} bytes, more than the {cap} bytes bicraft reads from this kind of file",
            path.display()
        ));
    }
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn text_of(bytes: &[u8], what: &str) -> Result<String, String> {
    bicraft_opc::decode_text(what, bytes)
        .map(|(t, _)| t)
        .map_err(|e| format!("{what}: {e}"))
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Model")
        .to_string()
}

/// Reads one file of this module's kinds.
pub fn read_path(path: &Path) -> Result<Imported, String> {
    let name = stem(path);
    match kind_of_path(path) {
        Some("vpax") => read_bytes(Kind::Vpax, &name, &read_capped(path, MAX_ZIP_BYTES)?, None),
        Some("pqt") => read_bytes(Kind::Pqt, &name, &read_capped(path, MAX_ZIP_BYTES)?, None),
        Some("pbids") => read_bytes(Kind::Pbids, &name, &read_capped(path, MAX_TEXT_BYTES)?, None),
        Some("m") => {
            // a Dataflow's mashup.pq reads its queryMetadata.json beside it
            let meta = path.with_file_name("queryMetadata.json");
            let is_mashup = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("mashup.pq"));
            let bytes = read_capped(path, MAX_TEXT_BYTES)?;
            if is_mashup && meta.is_file() {
                let mbytes = read_capped(&meta, MAX_TEXT_BYTES)?;
                return read_bytes(
                    Kind::Dataflow,
                    &dataflow_name(&mbytes, &name),
                    &mbytes,
                    Some(&bytes),
                );
            }
            read_bytes(Kind::M, &name, &bytes, None)
        }
        Some("json") => {
            let bytes = read_capped(path, MAX_TEXT_BYTES)?;
            let v = parse_json(&bytes, "the JSON file")?;
            if crate::cdm_manifest::is_manifest(&v) {
                let folder = path.parent().unwrap_or(Path::new(""));
                return crate::cdm::read_manifest(
                    &name,
                    &v,
                    folder,
                    &mut LakeFolder {
                        folder,
                        own: path.file_name().map(PathBuf::from).unwrap_or_default(),
                        total: 0,
                    },
                );
            }
            if v.get("entities").is_some() {
                return read_bytes(Kind::Cdm, &name, &bytes, None);
            }
            if v.get("queriesMetadata").is_some() {
                let mashup = path.with_file_name("mashup.pq");
                let doc = read_capped(&mashup, MAX_TEXT_BYTES).map_err(|e| {
                    format!("a Dataflow's queryMetadata.json needs its mashup.pq beside it: {e}")
                })?;
                return read_bytes(Kind::Dataflow, &dataflow_name(&bytes, &name), &bytes, Some(&doc));
            }
            Err(format!(
                "{}: not a CDM model.json or manifest (no `entities`) nor a Dataflow queryMetadata.json (no `queriesMetadata`)",
                path.display()
            ))
        }
        _ => Err(format!("{}: not a file this reader knows", path.display())),
    }
}

/// A schema document a manifest in `folder` names: a file under that folder, also once its links
/// are followed. `total`: what the manifest's documents weigh so far.
fn schema_document(folder: &Path, rel: &Path, total: &mut u64) -> Result<Value, String> {
    let short = |e: std::io::Error| e.kind().to_string();
    let folder = if folder.as_os_str().is_empty() {
        Path::new(".")
    } else {
        folder
    };
    let root = folder.canonicalize().map_err(short)?;
    let file = root.join(rel).canonicalize().map_err(short)?;
    if !file.starts_with(&root) {
        return Err("it is outside the folder".into());
    }
    *total = total.saturating_add(std::fs::metadata(&file).map_err(short)?.len());
    if *total > MAX_TEXT_BYTES {
        return Err(format!("the documents weigh more than {MAX_TEXT_BYTES} bytes"));
    }
    parse_json(&read_capped(&file, MAX_TEXT_BYTES)?, "the document")
}

/// A manifest's folder on the disk.
struct LakeFolder<'a> {
    folder: &'a Path,
    own: PathBuf,
    /// What the documents read so far weigh.
    total: u64,
}

impl crate::cdm_manifest::Lake for LakeFolder<'_> {
    fn own(&self) -> PathBuf {
        self.own.clone()
    }

    fn document(&mut self, rel: &Path) -> Result<Value, String> {
        schema_document(self.folder, rel, &mut self.total)
    }

    fn files(&mut self, rel: &Path) -> Result<Vec<String>, String> {
        let short = |e: std::io::Error| e.kind().to_string();
        let root = match self.folder.as_os_str().is_empty() {
            true => Path::new("."),
            false => self.folder,
        };
        let root = root.canonicalize().map_err(short)?;
        let from = root.join(rel).canonicalize().map_err(short)?;
        if !from.starts_with(&root) {
            return Err("it is outside the folder".into());
        }
        let (mut out, mut looked) = (Vec::new(), 0usize);
        let mut left = vec![(from, String::new())];
        while let Some((folder, under)) = left.pop() {
            for entry in std::fs::read_dir(&folder).map_err(short)? {
                let entry = entry.map_err(short)?;
                looked = looked.saturating_add(1);
                if looked > 10 * MAX_FILES || out.len() >= MAX_FILES {
                    return Err(format!("the folder holds more than {MAX_FILES} files"));
                }
                // (a name that is no text is no part of a pattern's path)
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                let kind = entry.file_type().map_err(short)?;
                if kind.is_dir() {
                    left.push((entry.path(), format!("{under}{name}/")));
                } else if kind.is_file() {
                    out.push(format!("{under}{name}"));
                }
            }
        }
        Ok(out)
    }
}

/// Reads a manifest whose documents are all `doc`, over a folder of two files (the readers' fuzz tests).
pub fn read_manifest_bytes(name: &str, bytes: &[u8], doc: &[u8]) -> Result<Imported, String> {
    let v = parse_json(bytes, "the manifest")?;
    struct Same<'a>(&'a [u8]);
    impl crate::cdm_manifest::Lake for Same<'_> {
        fn own(&self) -> PathBuf {
            PathBuf::from("default.manifest.cdm.json")
        }
        fn document(&mut self, _: &Path) -> Result<Value, String> {
            parse_json(self.0, "the document")
        }
        fn files(&mut self, _: &Path) -> Result<Vec<String>, String> {
            Ok(vec!["2026/01/a.csv".into(), "b.csv".into()])
        }
    }
    crate::cdm::read_manifest(name, &v, Path::new("folder"), &mut Same(doc))
}

fn dataflow_name(meta: &[u8], fallback: &str) -> String {
    parse_json(meta, "queryMetadata.json")
        .ok()
        .and_then(|v| v.get("name").and_then(Value::as_str).map(str::to_string))
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| fallback.to_string())
}

/// Reads `bytes` as a file of `kind`; `name` names the model (the file's stem). `doc`: the M
/// document of a [`Kind::Dataflow`] (`bytes` is then its `queryMetadata.json`).
pub fn read_bytes(kind: Kind, name: &str, bytes: &[u8], doc: Option<&[u8]>) -> Result<Imported, String> {
    match kind {
        Kind::Vpax => read_vpax(name, bytes),
        Kind::Pbids => read_pbids(name, bytes),
        Kind::M => {
            let text = text_of(bytes, "the M file")?;
            let mut out = Imported::new(kind, new_model(name, None));
            add_mashup(&mut out, &text, &Meta::default(), &HashMap::new())?;
            Ok(out)
        }
        Kind::Pqt => read_pqt(name, bytes),
        Kind::Cdm => crate::cdm::read(name, bytes),
        Kind::Dataflow => {
            let meta_v = parse_json(bytes, "queryMetadata.json")?;
            let text = text_of(doc.unwrap_or_default(), "mashup.pq")?;
            let culture = meta_v.get("documentLocale").and_then(Value::as_str);
            let mut out = Imported::new(kind, new_model(name, culture));
            let meta = Meta::from_doc(&meta_v);
            add_mashup(&mut out, &text, &meta, &HashMap::new())?;
            query_settings(&mut out, &meta_v, "queryMetadata.json", &meta);
            Ok(out)
        }
    }
}

pub(crate) fn parse_json(bytes: &[u8], what: &str) -> Result<Value, String> {
    crate::sandbox::check_text(bytes).map_err(|e| format!("{what}: {e}"))?;
    let text = text_of(bytes, what)?;
    serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| format!("{what}: {e}"))
}

pub(crate) fn new_model(name: &str, culture: Option<&str>) -> SemanticModel {
    let culture = culture
        .filter(|c| {
            !c.is_empty() && c.len() <= 20 && c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
        })
        .unwrap_or("en-US");
    crate::edit::empty_model(name, culture)
}

/// A name no other table or expression of `m` has (`base`, then `base (2)`…).
fn free_name(m: &SemanticModel, base: &str) -> String {
    let base = if base.trim().is_empty() {
        "Query"
    } else {
        base.trim()
    };
    let taken = |n: &str| {
        m.tables.iter().any(|t| t.name.same_name(n))
            || m.expressions.iter().any(|e| e.name.eq_ignore_ascii_case(n))
    };
    if !taken(base) {
        return base.to_string();
    }
    (2..)
        .map(|i| format!("{base} ({i})"))
        .find(|n| !taken(n))
        .unwrap_or_else(|| base.to_string())
}

pub(crate) fn m_table(
    m: &mut SemanticModel,
    name: &str,
    expression: &str,
    mode: &str,
    columns: Vec<Column>,
) -> String {
    let name = free_name(m, name);
    let mut t = Table {
        name: name.clone(),
        lineage_tag: Some(crate::edit::new_guid()),
        columns,
        partitions: vec![Partition {
            name: name.clone(),
            mode: Some(mode.into()),
            source_type: "m".into(),
            expression: Some(expression.to_string()),
            ..Default::default()
        }],
        ..Default::default()
    };
    crate::desktop_defaults::new_table(&mut t);
    m.tables.push(t);
    name
}

// ---------------------------------------------------------------------------------------------
// M documents (.pq, .m, .pqt, Dataflow Gen2, CDM)
// ---------------------------------------------------------------------------------------------

/// What a Power Query document's metadata says of one query (Microsoft Learn, "Dataflow
/// definition", *QueriesMetadata*).
#[derive(Debug, Default, Clone)]
struct QueryMeta {
    /// `loadEnabled`; `None` when it is not said (the documented default is true).
    load: Option<bool>,
    hidden: bool,
    group: Option<String>,
}

/// The queries' metadata of a Power Query document.
#[derive(Debug, Default)]
pub(crate) struct Meta {
    /// lower-case query name → its metadata; `None`: no metadata (guess from the expression).
    queries: Option<HashMap<String, QueryMeta>>,
    /// The fields of the entries that are not used, by name.
    other: Vec<String>,
}

impl Meta {
    /// From a document holding `queriesMetadata` at any depth up to 4.
    pub(crate) fn from_doc(v: &Value) -> Meta {
        fn find(v: &Value, depth: usize) -> Option<&Map<String, Value>> {
            let o = v.as_object()?;
            for (k, x) in o {
                if k.eq_ignore_ascii_case("queriesMetadata") {
                    return x.as_object();
                }
            }
            if depth == 0 {
                return None;
            }
            o.values().find_map(|x| find(x, depth - 1))
        }
        let Some(q) = find(v, 4) else {
            return Meta::default();
        };
        let mut queries = HashMap::new();
        let mut other = Vec::new();
        for (name, m) in q.iter().take(MAX_OBJECTS) {
            let mut one = QueryMeta::default();
            let mut shown = name.clone();
            for (k, v) in m.as_object().into_iter().flatten() {
                match k.to_ascii_lowercase().as_str() {
                    "loadenabled" => one.load = v.as_bool(),
                    "ishidden" => one.hidden = v.as_bool().unwrap_or(false),
                    "querygroupid" => one.group = v.as_str().map(str::to_string),
                    "queryname" => {
                        if let Some(n) = v.as_str() {
                            shown = n.to_string();
                        }
                    }
                    // the query's id, which nothing outside the document refers to
                    "queryid" => {}
                    _ if v.is_null() || *v == Value::Bool(false) => {}
                    _ => other.push(k.clone()),
                }
            }
            queries.insert(shown.to_lowercase(), one);
        }
        Meta {
            queries: Some(queries),
            other,
        }
    }

    /// Marks the queries named as loaded (a CDM folder's entities are its loaded queries).
    pub(crate) fn load_all<'a>(&mut self, names: impl Iterator<Item = &'a str>) {
        let queries = self.queries.get_or_insert_with(HashMap::new);
        for n in names {
            queries.entry(n.to_lowercase()).or_default().load = Some(true);
        }
    }

    fn of(&self, name: &str) -> Option<&QueryMeta> {
        self.queries.as_ref()?.get(&name.to_lowercase())
    }

    fn loads(&self, name: &str, expression: &str) -> bool {
        match &self.queries {
            // a query the metadata does not name is not one its editor loads
            Some(_) => match self.of(name) {
                Some(q) => q
                    .load
                    .unwrap_or_else(|| !looks_like_function_or_parameter(expression)),
                None => false,
            },
            None => !looks_like_function_or_parameter(expression),
        }
    }
}

/// The document's own settings (Microsoft Learn, "Dataflow definition", *Metadata*): its query
/// groups, its privacy setting and its connections' kinds; the rest is listed as not used.
pub(crate) fn query_settings(out: &mut Imported, v: &Value, at: &str, meta: &Meta) {
    let Some(o) = v.as_object() else { return };
    // the groups: id → (name, parent, description), then each one's path
    let mut groups: HashMap<&str, (&str, Option<&str>)> = HashMap::new();
    let listed = v.get("queryGroups").and_then(Value::as_array);
    let text = |g: &'_ Value, k: &str| -> Option<String> { g.get(k)?.as_str().map(str::to_string) };
    for g in listed.into_iter().flatten().take(MAX_OBJECTS) {
        if let (Some(id), Some(name)) = (
            g.get("id").and_then(Value::as_str),
            g.get("name").and_then(Value::as_str),
        ) {
            groups.insert(id, (name, g.get("parentId").and_then(Value::as_str)));
        }
        if let Some(g) = g.as_object() {
            out.unread.object(
                &format!("{at}: queryGroups[]"),
                g,
                &["id", "name", "description", "parentId", "order"],
            );
        }
    }
    let folder = |id: &str| -> Option<String> {
        let mut names = Vec::new();
        let mut at = Some(id);
        while let Some((name, parent)) = at.and_then(|i| groups.get(i)) {
            names.push(name.replace('\\', "/"));
            // a group nested in itself ends here
            if names.len() > 64 {
                break;
            }
            at = *parent;
        }
        names.reverse();
        (!names.is_empty()).then(|| names.join("\\"))
    };
    let mut ordered: Vec<&Value> = listed.into_iter().flatten().take(MAX_OBJECTS).collect();
    ordered.sort_by_key(|g| g.get("order").and_then(Value::as_i64).unwrap_or(i64::MAX));
    let model_groups: Vec<Value> = ordered
        .into_iter()
        .filter_map(|g| {
            let f = folder(g.get("id")?.as_str()?)?;
            Some(match text(g, "description").filter(|d| !d.is_empty()) {
                Some(d) => json!({"folder": f, "description": d}),
                None => json!({"folder": f}),
            })
        })
        .collect();
    if !model_groups.is_empty() {
        out.model
            .extra
            .insert("queryGroups".into(), Value::Array(model_groups));
    }
    let group_of = |name: &str| meta.of(name)?.group.as_deref().and_then(folder);
    for t in &mut out.model.tables {
        if let Some(f) = group_of(&t.name) {
            for p in &mut t.partitions {
                p.extra.insert("queryGroup".into(), json!(f));
            }
        }
    }
    for e in &mut out.model.expressions {
        if let Some(f) = group_of(&e.name) {
            e.extra.insert("queryGroup".into(), json!(f));
        }
    }
    if v.get("fastCombine").and_then(Value::as_bool) == Some(true) {
        out.model
            .extra
            .insert("dataAccessOptions".into(), json!({"fastCombine": true}));
    }
    let mut kinds: Vec<&str> = v
        .get("connections")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_OBJECTS)
        .filter_map(|c| c.get("kind").and_then(Value::as_str))
        .collect();
    kinds.sort_unstable();
    kinds.dedup();
    if !kinds.is_empty() {
        let listed = kinds.join(", ");
        out.notes.push(Note::new(
            "connections",
            format!("its connections ({listed}) are not imported: sign in to the sources again"),
            &[("connections", &listed)],
        ));
        out.about.insert("connections".into(), json!(kinds));
    }
    for k in &meta.other {
        let short: String = k.chars().take(100).collect();
        out.unread.add(&format!("{at}: queriesMetadata.{short}"));
    }
    if v.get("allowNativeQueries").and_then(Value::as_bool) == Some(false) {
        out.unread.add(&format!("{at}: allowNativeQueries"));
    }
    out.unread.object(
        &format!("{at}: "),
        o,
        &[
            "formatVersion",
            "name",
            "queryGroups",
            "documentLocale",
            "culture",
            "queriesMetadata",
            "connections",
            "fastCombine",
            // true is the default; false is listed above
            "allowNativeQueries",
            // the M text (a CDM model.json's pbi:mashup)
            "document",
        ],
    );
}

/// A function (`(x) => …`, `each …`) or a parameter (`… meta [IsParameterQuery = true …]`):
/// Desktop keeps those as queries that load nothing.
fn looks_like_function_or_parameter(e: &str) -> bool {
    let t = e.trim_start();
    let compact: String = e
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    t.starts_with("each ")
        || (t.starts_with('(')
            && compact
                .find(")=>")
                .is_some_and(|f| compact.find("let").is_none_or(|l| f < l)))
        || compact.contains("isparameterquery=true")
}

/// Adds the queries of the M text `doc` (a section document, or one expression named after the
/// model) to `out`: loaded queries become import tables (with `columns` when known, by query
/// name), the others shared expressions.
pub(crate) fn add_mashup(
    out: &mut Imported,
    doc: &str,
    meta: &Meta,
    columns: &HashMap<String, Vec<Column>>,
) -> Result<(), String> {
    let limits = bicraft_data::Limits::default();
    let body = doc.trim_start_matches('\u{feff}');
    type Member = (String, String, Option<String>);
    let members: Vec<Member> = if bicraft_data::m::scan::is_section(body, &limits) {
        let (_, members) = bicraft_data::m::scan::section_members(body, &limits)
            .map_err(|e| format!("the M document: {e}"))?;
        members
            .into_iter()
            .map(|m| (m.name, m.expression, m.attributes))
            .collect()
    } else {
        if body.trim().is_empty() {
            return Err("the M file is empty".into());
        }
        if body.len() > limits.max_bytes {
            return Err(format!("the M file is larger than {} bytes", limits.max_bytes));
        }
        vec![(out.model.name.clone(), body.trim().to_string(), None)]
    };
    if members.len() > MAX_OBJECTS {
        return Err(format!("more than {MAX_OBJECTS} queries"));
    }
    if members.is_empty() {
        out.notes
            .push(Note::new("no_query", "the document has no query", &[]));
    }
    for (name, expression, attributes) in members {
        let description = attributes.as_deref().and_then(|a| attribute_text(out, a));
        if expression.contains(EXTERNAL_RESOURCE) {
            out.notes.push(Note::new(
                "outside_transform",
                format!("`{name}` stands for a transform kept outside the M document (a mapping data flow): it does not run"),
                &[("query", &name)],
            ));
        }
        if meta.loads(&name, &expression) {
            let cols = columns.get(&name.to_lowercase()).cloned().unwrap_or_default();
            let no_columns = cols.is_empty();
            let made = m_table(&mut out.model, &name, &expression, "import", cols);
            if no_columns {
                out.notes.push(Note::new(
                    "no_columns",
                    format!("table `{made}` has no columns yet: they come from its query (load them with table.import and replace: true, or table.set_data, or refresh in Power BI Desktop)"),
                    &[("table", &made)],
                ));
            }
            if let Some(t) = out.model.tables.iter_mut().find(|t| t.name == made) {
                t.description = description;
                t.is_hidden = meta.of(&name).is_some_and(|q| q.hidden);
            }
        } else {
            let name = free_name(&out.model, &name);
            out.model.expressions.push(NamedExpression {
                name,
                kind: "m".into(),
                expression,
                description,
                lineage_tag: Some(crate::edit::new_guid()),
                ..Default::default()
            });
        }
    }
    Ok(())
}

/// What a Dataflow writes as the M of a mapping data flow (Microsoft Learn, "Dataflow
/// definition"): the transform itself is an `.mdf` part.
const EXTERNAL_RESOURCE: &str = "___ExternalResource-Placeholder___";

/// The `Description` of a member's attribute record; the other attributes are listed as not
/// used.
fn attribute_text(out: &mut Imported, attributes: &str) -> Option<String> {
    let limits = bicraft_data::Limits::default();
    let (lits, _) = bicraft_data::m::scan::text_literals(attributes, &limits).ok()?;
    let mut description = None;
    for l in lits {
        match l.field.as_deref() {
            Some("Description") => description = Some(l.value),
            Some(f) => {
                let short: String = f.chars().take(100).collect();
                out.unread.add(&format!("query attribute {short}"));
            }
            None => {}
        }
    }
    if description.is_none() && !attributes.contains('"') {
        out.unread.add("query attributes");
    }
    description.filter(|d| !d.is_empty())
}

fn read_pqt(name: &str, bytes: &[u8]) -> Result<Imported, String> {
    let pkg = bicraft_opc::Package::read_bytes_with(bytes, &zip_limits())
        .map_err(|e| format!("the Power Query template cannot be read: {e}"))?;
    let pq = pkg
        .parts
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case("MashupDocument.pq"))
        .or_else(|| {
            pkg.parts
                .iter()
                .find(|p| p.name.to_ascii_lowercase().ends_with(".pq"))
        })
        .or_else(|| {
            pkg.parts
                .iter()
                .find(|p| p.name.to_ascii_lowercase().ends_with(".m"))
        })
        .ok_or("the Power Query template holds no M document (MashupDocument.pq)")?;
    let doc = text_of(&pq.data, &pq.name)?;
    let mut used = vec![pq.name.clone(), "[Content_Types].xml".to_string()];
    let mut meta = Meta::default();
    let mut settings: Option<(String, Value)> = None;
    let mut culture = None;
    let (mut title, mut description) = (None, None);
    for p in pkg
        .parts
        .iter()
        .filter(|p| p.name.to_ascii_lowercase().ends_with(".json"))
    {
        if let Ok(v) = parse_json(&p.data, &p.name) {
            let m = Meta::from_doc(&v);
            if m.queries.is_some() && settings.is_none() {
                // the settings sit beside `queriesMetadata`, at the top or one level down
                let holder = std::iter::once(&v)
                    .chain(v.as_object().into_iter().flat_map(|o| o.values()))
                    .find(|x| {
                        x.as_object()
                            .is_some_and(|o| o.keys().any(|k| k.eq_ignore_ascii_case("queriesMetadata")))
                    })
                    .cloned()
                    .unwrap_or_else(|| v.clone());
                culture = ["documentLocale", "culture"]
                    .iter()
                    .find_map(|k| holder.get(*k).or_else(|| v.get(*k)))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                meta = m;
                used.push(p.name.clone());
                settings = Some((p.name.clone(), holder));
            } else if p.name.eq_ignore_ascii_case("Metadata.json")
                && let Some(o) = v.as_object()
            {
                // the template's own name and description, as the export dialog asks for them
                for (k, x) in o {
                    match k.to_ascii_lowercase().as_str() {
                        "name" => title = x.as_str().map(str::to_string),
                        "description" => description = x.as_str().map(str::to_string),
                        _ => {}
                    }
                }
                used.push(p.name.clone());
            }
        }
    }
    let title = title.filter(|t| !t.trim().is_empty());
    let mut out = Imported::new(
        Kind::Pqt,
        new_model(title.as_deref().unwrap_or(name), culture.as_deref()),
    );
    out.model.description = description.filter(|d| !d.is_empty());
    add_mashup(&mut out, &doc, &meta, &HashMap::new())?;
    if let Some((at, v)) = &settings {
        query_settings(&mut out, v, at, &meta);
    }
    for p in &pkg.parts {
        if !used.contains(&p.name) {
            let short: String = p.name.chars().take(100).collect();
            out.unread.add(&format!("part {short}"));
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// .pbids
// ---------------------------------------------------------------------------------------------

/// The connections of a `.pbids` file (each `{details: {protocol, address, query?}, mode?}`).
fn pbids_connections(bytes: &[u8]) -> Result<Vec<Value>, String> {
    Ok(pbids_document(bytes)?.1)
}

/// A `.pbids` file's document and its connections.
fn pbids_document(bytes: &[u8]) -> Result<(Value, Vec<Value>), String> {
    let v = crate::pbids::parse(&text_of(bytes, "the .pbids file")?)?;
    let conns = v
        .get("connections")
        .and_then(Value::as_array)
        .ok_or("the .pbids file has no `connections` list")?;
    if conns.is_empty() {
        return Err("the .pbids file has no connection".into());
    }
    if conns.len() > MAX_OBJECTS {
        return Err(format!("the .pbids file has more than {MAX_OBJECTS} connections"));
    }
    let conns = conns.clone();
    Ok((v, conns))
}

/// A connection's protocol, its address and its native query.
struct PbidsConn<'a> {
    protocol: &'a str,
    addr: &'a Value,
    query: Option<&'a str>,
}

impl<'a> PbidsConn<'a> {
    fn of(c: &'a Value, i: usize) -> Result<Self, String> {
        let d = c
            .get("details")
            .ok_or(format!("connection {}: no `details`", i + 1))?;
        let protocol = d
            .get("protocol")
            .and_then(Value::as_str)
            .ok_or(format!("connection {}: no `details.protocol`", i + 1))?;
        Ok(PbidsConn {
            protocol,
            addr: d.get("address").unwrap_or(&Value::Null),
            query: d
                .get("query")
                .and_then(Value::as_str)
                .filter(|q| !q.trim().is_empty()),
        })
    }

    fn a(&self, k: &str) -> Option<&'a str> {
        self.addr.get(k).and_then(Value::as_str).filter(|s| !s.is_empty())
    }

    fn need(&self, k: &str, i: usize) -> Result<&'a str, String> {
        self.a(k).ok_or(format!(
            "connection {} ({}): no `address.{k}`",
            i + 1,
            self.protocol
        ))
    }
}

/// What `source.navigate` takes to list connection `i` of a `.pbids` file (its Navigator), and
/// whether that reaches over the network (a database or a URL: the caller connects, with its
/// credentials, by running `source.navigate` with these parameters). `Err`: why the connection
/// has no Navigator in BIcraft.
pub(crate) fn pbids_navigate(c: &Value, i: usize) -> Result<(Value, bool), String> {
    let k = PbidsConn::of(c, i)?;
    match k.protocol.to_ascii_lowercase().as_str() {
        "tds" => {
            let server = k.need("server", i)?;
            let db = k.a("database").ok_or(format!(
                "connection {} names a server without a database: the Navigator lists one database's tables",
                i + 1
            ))?;
            let mut p = json!({"kind": "sqlserver", "server": server, "database": db});
            if let (Some(q), Some(o)) = (k.query, p.as_object_mut()) {
                o.insert("query".into(), json!(q));
            }
            Ok((p, true))
        }
        "folder" => Ok((json!({"kind": "folder", "path": k.need("path", i)?}), false)),
        "file" => {
            let path = k.need("path", i)?;
            let ext = path
                .rsplit_once('.')
                .map(|(_, e)| e.to_ascii_lowercase())
                .unwrap_or_default();
            let kind = match ext.as_str() {
                "csv" | "txt" | "tsv" => "csv",
                "xlsx" | "xlsm" | "xlsb" | "xls" | "ods" => "excel",
                "json" => "json",
                _ => {
                    return Err(format!(
                        "connection {}: the Navigator lists Excel workbooks, text and JSON files, not a .{ext} file",
                        i + 1
                    ));
                }
            };
            Ok((json!({"kind": kind, "path": path}), false))
        }
        // the databases whose Navigator BIcraft has
        db @ ("mysql" | "postgresql" | "db2") => {
            let (server, database) = (k.need("server", i)?, k.need("database", i)?);
            Ok((json!({"kind": db, "server": server, "database": database}), true))
        }
        "oracle" => Ok((json!({"kind": "oracle", "server": k.need("server", i)?}), true)),
        "sap-hana-sql" => Ok((json!({"kind": "saphana", "server": k.need("server", i)?}), true)),
        "webhdfs" => Ok((json!({"kind": "hdfs", "url": k.need("url", i)?}), true)),
        "odata" => Ok((json!({"kind": "odata", "url": k.need("url", i)?}), true)),
        "http" => Ok((json!({"kind": "web", "url": k.need("url", i)?}), true)),
        "sharepoint-list" => Ok((json!({"kind": "sharepoint_list", "url": k.need("url", i)?}), true)),
        other => Err(format!(
            "connection {} ({other}): BIcraft has no Navigator for this protocol",
            i + 1
        )),
    }
}

/// Every connection of a `.pbids` file with its Navigator's parameters (`navigate`, `network`)
/// or the reason it has none (`reason`).
pub(crate) fn pbids_navigation(bytes: &[u8]) -> Result<Vec<Value>, String> {
    let conns = pbids_connections(bytes)?;
    Ok(conns
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let protocol = PbidsConn::of(c, i).map(|k| k.protocol.to_string()).ok();
            match pbids_navigate(c, i) {
                Ok((p, network)) => {
                    json!({"connection": i + 1, "protocol": protocol, "navigate": p, "network": network})
                }
                Err(e) => json!({"connection": i + 1, "protocol": protocol, "reason": e}),
            }
        })
        .collect())
}

fn read_pbids(name: &str, bytes: &[u8]) -> Result<Imported, String> {
    let (doc, conns) = pbids_document(bytes)?;
    let mut out = Imported::new(Kind::Pbids, new_model(name, None));
    if let Some(o) = doc.as_object() {
        out.unread.object("", o, &["version", "connections"]);
    }
    if let Some(v) = doc.get("version").filter(|v| v.as_str() != Some("0.1")) {
        let version: String = v.to_string().chars().take(40).collect();
        out.notes.push(Note::new(
            "version",
            format!("the file says version {version}: it is read as 0.1, the version described"),
            &[("version", &version)],
        ));
    }
    if conns.len() > 1 {
        let count = conns.len().to_string();
        out.notes.push(Note::new(
            "many_connections",
            format!("the file holds {count} connections: BIcraft makes a table for each; Power BI Desktop refuses a file with more than one"),
            &[("count", &count)],
        ));
    }
    for (i, c) in conns.iter().enumerate() {
        let at = format!("connections[{i}]");
        let k = PbidsConn::of(c, i)?;
        let details = c.get("details").unwrap_or(&Value::Null);
        let expr = crate::pbids::query(details, i, &format!("{at}.details"), &mut out.unread)?;
        if let Some(o) = c.as_object() {
            out.unread.object(&at, o, &["details", "options", "mode"]);
        }
        if let Some(o) = c.get("options").and_then(Value::as_object) {
            out.unread.object(&format!("{at}.options"), o, &[]);
        }
        let protocol = k.protocol;
        let mode = match c.get("mode").and_then(Value::as_str) {
            Some(m) if m.eq_ignore_ascii_case("directquery") => "directQuery",
            Some(m) if m.eq_ignore_ascii_case("import") => "import",
            Some(_) => {
                out.unread.add(&format!("{at}.mode (Import is taken)"));
                "import"
            }
            None => {
                out.notes.push(Note::new(
                    "no_mode",
                    "the connection names no mode, so Power BI Desktop asks for one: Import is taken (table.set_storage_mode)",
                    &[],
                ));
                "import"
            }
        };
        let table = m_table(&mut out.model, name, &expr, mode, Vec::new());
        out.notes.push(Note::new(
            "no_columns",
            format!("table `{table}` reads the {protocol} source; its columns come from the query (load them with table.import and replace: true, or refresh in Power BI Desktop)"),
            &[("table", &table)],
        ));
    }
    if let Ok(nav) = pbids_navigation(bytes)
        && nav.iter().any(|c| c.get("navigate").is_some())
    {
        out.notes.push(Note::new(
            "navigator",
            "source.navigate {path} on the .pbids lists its source's items, as Get data's Navigator does",
            &[],
        ));
    }
    Ok(out)
}

/// The query of a local file, by its extension (as Desktop's Get data would start it).
pub(crate) fn file_query(path: &str) -> String {
    let ext = path
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    let contents = format!("File.Contents({})", lit(path));
    match ext.as_str() {
        "csv" | "txt" | "tsv" => format!(
            "let\n    Source = Csv.Document({contents}, [Delimiter = \"{}\", Encoding = 65001, QuoteStyle = QuoteStyle.Csv]),\n    Promoted = Table.PromoteHeaders(Source, [PromoteAllScalars = true])\nin\n    Promoted",
            if ext == "tsv" { "#(tab)" } else { "," }
        ),
        "xlsx" | "xlsm" | "xls" | "xlsb" | "ods" => format!("Excel.Workbook({contents}, null, true)"),
        "json" => format!("Json.Document({contents})"),
        "xml" => format!("Xml.Tables({contents})"),
        "parquet" => format!("Parquet.Document({contents})"),
        "accdb" | "mdb" => format!("Access.Database({contents}, [CreateNavigationProperties=true])"),
        "db" | "sqlite" | "sqlite3" | "db3" => bicraft_data::m::navigate::sqlite_source(path),
        "duckdb" | "ddb" => bicraft_data::m::navigate::duckdb_source(path),
        _ => contents,
    }
}

// ---------------------------------------------------------------------------------------------
// .vpax
// ---------------------------------------------------------------------------------------------

/// The items of a Json.NET array (`{"$id", "$values": […]}`) or a plain one.
fn items(v: Option<&Value>) -> &[Value] {
    match v {
        Some(Value::Array(a)) => a,
        Some(Value::Object(o)) => o
            .get("$values")
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice),
        _ => &[],
    }
}

/// A name, note or expression: a plain string, or an object holding it.
fn text(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.clone()),
        Value::Object(o) => ["Name", "Note", "Expression"]
            .iter()
            .find_map(|k| o.get(*k).and_then(Value::as_str))
            .map(str::to_string),
        _ => None,
    }
    .filter(|s| !s.is_empty())
}

fn num(v: Option<&Value>) -> u64 {
    v.and_then(|x| x.as_u64().or_else(|| x.as_f64().map(|f| f.max(0.0) as u64)))
        .unwrap_or(0)
}

fn read_vpax(name: &str, bytes: &[u8]) -> Result<Imported, String> {
    let pkg = bicraft_opc::Package::read_bytes_with(bytes, &zip_limits())
        .map_err(|e| format!("the VPAX file cannot be read: {e}"))?;
    let part = |n: &str| pkg.parts.iter().find(|p| p.name.eq_ignore_ascii_case(n));
    let dax = part("DaxModel.json").ok_or("the VPAX file has no DaxModel.json")?;
    let doc = parse_json(&dax.data, "DaxModel.json")?;
    let bim = match part("Model.bim") {
        Some(p) => {
            crate::sandbox::check_text(&p.data).map_err(|e| format!("Model.bim: {e}"))?;
            let t = text_of(&p.data, "Model.bim")?;
            Some(
                bicraft_tmsl::read(t.trim_start_matches('\u{feff}'))
                    .map_err(|e| format!("Model.bim: {e}"))?,
            )
        }
        None => None,
    };
    let mut notes = vec![Note::new(
        "no_rows",
        "a VPAX holds no data: the model opens without rows",
        &[],
    )];
    let (model, from) = match bim {
        Some(m) => (m, "Model.bim"),
        None => (dax_model(name, &doc, &mut notes)?, "DaxModel.json"),
    };
    let statistics = vpax_statistics(&doc);
    let mut out = Imported::new(Kind::Vpax, model);
    out.statistics = Some(
        json!({"model_from": from, "tables": statistics.0, "relationships": statistics.1,
        "extractor": doc.get("ExtractorApp"), "extraction_date": doc.get("ExtractionDate")}),
    );
    out.notes = notes;
    for k in [
        "ExtractorApp",
        "ExtractorAppVersion",
        "ExtractionDate",
        "DaxModelVersion",
    ] {
        if let Some(x) = doc.get(k).filter(|x| x.is_string()) {
            out.about.insert(k.into(), x.clone());
        }
    }
    // with a Model.bim the model is whole, and DaxModel.json gives the statistics only
    if from == "DaxModel.json" {
        dax_model_unread(&doc, &mut out.unread);
    }
    for p in &pkg.parts {
        let known = ["DaxModel.json", "Model.bim", "[Content_Types].xml"];
        if !known.iter().any(|k| p.name.eq_ignore_ascii_case(k)) {
            let short: String = p.name.chars().take(100).collect();
            out.unread.add(&format!("part {short}"));
        }
    }
    Ok(out)
}

/// The fields of `DaxModel.json` [`dax_model`] reads, or that [`vpax_statistics`] and the file's
/// identification use; any other that holds something is listed.
fn dax_model_unread(doc: &Value, unread: &mut Unread) {
    const ROOT: &[&str] = &[
        "$id",
        "DaxModelVersion",
        "ExtractorApp",
        "ExtractorAppVersion",
        "ExtractorLib",
        "ExtractorLibVersion",
        "DaxModelLib",
        "DaxModelLibVersion",
        "ModelName",
        "CompatibilityLevel",
        "CompatibilityMode",
        "ExtractionDate",
        "ServerMode",
        "Tables",
        "Relationships",
        "Culture",
    ];
    const TABLE: &[&str] = &[
        "$id",
        "Model",
        "TableName",
        "TableType",
        "IsHidden",
        "IsPrivate",
        "IsLocalDateTable",
        "IsTemplateDateTable",
        "TableExpression",
        "RowsCount",
        "ReferentialIntegrityViolationCount",
        "Description",
        "IsDateTable",
        "Columns",
        "Measures",
        "UserHierarchies",
        "Partitions",
    ];
    const COLUMN: &[&str] = &[
        "$id",
        "$ref",
        "Table",
        "ColumnName",
        "ColumnCardinality",
        "DataType",
        "ColumnType",
        "IsHidden",
        "Encoding",
        "DisplayFolder",
        "FormatString",
        "Description",
        "EncodingHint",
        "IsAvailableInMDX",
        "IsKey",
        "IsNullable",
        "IsUnique",
        "ColumnExpression",
        "SourceColumn",
        "SortByColumnName",
        "State",
        "IsRowNumber",
        "DictionarySize",
        "ColumnHierarchies",
        "ColumnSegments",
        "DataSize",
        "HierarchiesSize",
        "TotalSize",
        "Selectivity",
    ];
    const MEASURE: &[&str] = &[
        "$id",
        "Table",
        "MeasureName",
        "MeasureExpression",
        "FormatStringExpression",
        "DisplayFolder",
        "Description",
        "IsHidden",
        "DataType",
        "FormatString",
    ];
    const RELATIONSHIP: &[&str] = &[
        "$id",
        "FromColumn",
        "FromCardinalityType",
        "ToColumn",
        "ToCardinalityType",
        "RelyOnReferentialIntegrity",
        "JoinOnDateBehavior",
        "CrossFilteringBehavior",
        "Type",
        "IsActive",
        "Name",
        "SecurityFilteringBehavior",
        "UsedSizeFrom",
        "UsedSizeTo",
        "MissingKeys",
        "InvalidRows",
    ];
    let mut each = |at: &str, v: Option<&Value>, known: &[&str]| {
        for o in items(v).iter().take(MAX_OBJECTS).filter_map(Value::as_object) {
            unread.object(at, o, known);
        }
    };
    for t in items(doc.get("Tables")).iter().take(MAX_OBJECTS) {
        each("Tables[].Columns[]", t.get("Columns"), COLUMN);
        each("Tables[].Measures[]", t.get("Measures"), MEASURE);
    }
    each("Tables[]", doc.get("Tables"), TABLE);
    each("Relationships[]", doc.get("Relationships"), RELATIONSHIP);
    if let Some(o) = doc.as_object() {
        unread.object("", o, ROOT);
    }
}

/// A TOM boolean `DaxModel.json` holds, kept in the object's properties when it is not the
/// default.
fn put_flag(extra: &mut Map<String, Value>, o: &Value, k: &str, tmsl: &str, default: bool) {
    if let Some(b) = o.get(k).and_then(Value::as_bool).filter(|b| *b != default) {
        extra.insert(tmsl.into(), json!(b));
    }
}

/// A TOM enum value `DaxModel.json` holds (`OneDirection`), in TMSL's spelling, when it is not
/// the default.
fn put_enum(extra: &mut Map<String, Value>, o: &Value, k: &str, tmsl: &str, default: &str) {
    let Some(v) = text(o.get(k)).filter(|v| !v.eq_ignore_ascii_case(default)) else {
        return;
    };
    let mut c = v.chars();
    if let Some(first) = c.next() {
        let v: String = first.to_lowercase().chain(c).collect();
        extra.insert(tmsl.into(), json!(v));
    }
}

/// The model `DaxModel.json` describes (when the VPAX has no `Model.bim`).
fn dax_model(name: &str, doc: &Value, notes: &mut Vec<Note>) -> Result<SemanticModel, String> {
    let model_name = text(doc.get("ModelName")).unwrap_or_else(|| name.to_string());
    let mut m = new_model(&model_name, doc.get("Culture").and_then(Value::as_str));
    if let Some(level) = doc.get("CompatibilityLevel").and_then(Value::as_u64) {
        m.compatibility_level = u32::try_from(level).ok();
    }
    // column objects by `$id`, for the relationships' references
    let mut by_id: HashMap<String, (String, String)> = HashMap::new();
    let tables = items(doc.get("Tables"));
    if tables.len() > MAX_OBJECTS {
        return Err(format!("DaxModel.json: more than {MAX_OBJECTS} tables"));
    }
    for t in tables {
        let Some(tname) = text(t.get("TableName")) else {
            continue;
        };
        let mut table = Table {
            name: tname.clone(),
            is_hidden: t.get("IsHidden").and_then(Value::as_bool).unwrap_or(false),
            description: text(t.get("Description")),
            lineage_tag: Some(crate::edit::new_guid()),
            ..Default::default()
        };
        for c in items(t.get("Columns")).iter().take(MAX_OBJECTS) {
            let Some(cname) = text(c.get("ColumnName")) else {
                continue;
            };
            if let Some(id) = c.get("$id").and_then(Value::as_str) {
                by_id.insert(id.to_string(), (tname.clone(), cname.clone()));
            }
            let kind = c.get("ColumnType").and_then(Value::as_str).unwrap_or("Data");
            if kind.eq_ignore_ascii_case("RowNumber")
                || c.get("IsRowNumber").and_then(Value::as_bool) == Some(true)
            {
                continue;
            }
            let expression = text(c.get("ColumnExpression"));
            let mut extra = Map::new();
            put_flag(&mut extra, c, "IsKey", "isKey", false);
            put_flag(&mut extra, c, "IsUnique", "isUnique", false);
            put_flag(&mut extra, c, "IsNullable", "isNullable", true);
            put_flag(&mut extra, c, "IsAvailableInMDX", "isAvailableInMdx", true);
            put_enum(&mut extra, c, "EncodingHint", "encodingHint", "Default");
            table.columns.push(Column {
                name: cname.clone(),
                data_type: DataType::from_tmsl(c.get("DataType").and_then(Value::as_str).unwrap_or("")),
                source_column: if expression.is_none() {
                    text(c.get("SourceColumn")).or(Some(cname.clone()))
                } else {
                    None
                },
                expression,
                is_hidden: c.get("IsHidden").and_then(Value::as_bool).unwrap_or(false),
                format_string: text(c.get("FormatString")),
                display_folder: text(c.get("DisplayFolder")),
                description: text(c.get("Description")),
                sort_by_column: text(c.get("SortByColumnName")),
                lineage_tag: Some(crate::edit::new_guid()),
                extra,
                ..Default::default()
            });
        }
        for x in items(t.get("Measures")).iter().take(MAX_OBJECTS) {
            let Some(mname) = text(x.get("MeasureName")) else {
                continue;
            };
            let mut extra = Map::new();
            if let Some(e) = text(x.get("FormatStringExpression")) {
                extra.insert("formatStringDefinition".into(), json!({"expression": e}));
            }
            table.measures.push(bicraft_model::Measure {
                name: mname,
                expression: text(x.get("MeasureExpression")).unwrap_or_default(),
                format_string: text(x.get("FormatString")),
                display_folder: text(x.get("DisplayFolder")),
                description: text(x.get("Description")),
                is_hidden: x.get("IsHidden").and_then(Value::as_bool).unwrap_or(false),
                lineage_tag: Some(crate::edit::new_guid()),
                extra,
                ..Default::default()
            });
        }
        if let Some(e) = text(t.get("TableExpression")) {
            table.partitions.push(Partition {
                name: tname.clone(),
                mode: Some("import".into()),
                source_type: "calculated".into(),
                expression: Some(e),
                ..Default::default()
            });
        }
        put_flag(&mut table.extra, t, "IsPrivate", "isPrivate", false);
        if t.get("IsDateTable").and_then(Value::as_bool) == Some(true) {
            table.extra.insert("dataCategory".into(), json!("Time"));
        }
        let hierarchies = dax_hierarchies(t, &by_id, notes);
        if !hierarchies.is_empty() {
            table
                .extra
                .insert("hierarchies".into(), Value::Array(hierarchies));
        }
        m.tables.push(table);
    }
    let col = |v: Option<&Value>| -> Option<(String, String)> {
        let o = v?.as_object()?;
        let id = o.get("$ref").or_else(|| o.get("$id"))?.as_str()?;
        by_id.get(id).cloned()
    };
    for r in items(doc.get("Relationships")).iter().take(MAX_OBJECTS) {
        let (Some((ft, fc)), Some((tt, tc))) = (col(r.get("FromColumn")), col(r.get("ToColumn"))) else {
            notes.push(Note::new(
                "relationship_unknown",
                "a relationship whose columns are not found was left out",
                &[],
            ));
            continue;
        };
        let card = |k: &str| {
            r.get(k)
                .and_then(Value::as_str)
                .map(|s| s.to_ascii_lowercase())
                .filter(|s| s == "one" || s == "many")
        };
        let mut extra = Map::new();
        put_flag(
            &mut extra,
            r,
            "RelyOnReferentialIntegrity",
            "relyOnReferentialIntegrity",
            false,
        );
        put_enum(
            &mut extra,
            r,
            "JoinOnDateBehavior",
            "joinOnDateBehavior",
            "DateAndTime",
        );
        put_enum(
            &mut extra,
            r,
            "SecurityFilteringBehavior",
            "securityFilteringBehavior",
            "OneDirection",
        );
        m.relationships.push(Relationship {
            extra,
            name: text(r.get("Name")).unwrap_or_else(crate::edit::new_guid),
            from_table: ft,
            from_column: fc,
            to_table: tt,
            to_column: tc,
            is_active: r.get("IsActive").and_then(Value::as_bool).unwrap_or(true),
            cross_filtering_behavior: r
                .get("CrossFilteringBehavior")
                .and_then(Value::as_str)
                .filter(|s| s.eq_ignore_ascii_case("BothDirections"))
                .map(|_| "bothDirections".to_string()),
            from_cardinality: card("FromCardinalityType"),
            to_cardinality: card("ToCardinalityType"),
            ..Default::default()
        });
    }
    notes.push(Note::new(
        "no_queries",
        "the VPAX has no Model.bim: tables have no partition (no query)",
        &[],
    ));
    Ok(m)
}

/// The user hierarchies of a table of `DaxModel.json`, as TMSL holds them (`by_id`: the column
/// objects met so far; the table's own columns come before its hierarchies).
fn dax_hierarchies(
    t: &Value,
    by_id: &HashMap<String, (String, String)>,
    notes: &mut Vec<Note>,
) -> Vec<Value> {
    let mut out = Vec::new();
    for h in items(t.get("UserHierarchies")).iter().take(MAX_OBJECTS) {
        let Some(name) = text(h.get("HierarchyName")) else {
            continue;
        };
        let mut levels = Vec::new();
        for l in items(h.get("Levels")).iter().take(MAX_OBJECTS) {
            let column = l
                .get("$ref")
                .or_else(|| l.get("$id"))
                .and_then(Value::as_str)
                .and_then(|id| by_id.get(id))
                .map(|(_, c)| c.clone())
                .or_else(|| text(l.get("ColumnName")));
            if let Some(c) = column {
                levels.push(json!({"name": c, "ordinal": levels.len(), "column": c,
                    "lineageTag": crate::edit::new_guid()}));
            }
        }
        if levels.is_empty() {
            notes.push(Note::new(
                "hierarchy",
                format!("hierarchy `{name}` left out: its levels are not found"),
                &[("hierarchy", &name)],
            ));
            continue;
        }
        let mut o = Map::new();
        o.insert("name".into(), json!(name));
        put_flag(&mut o, h, "IsHidden", "isHidden", false);
        o.insert("lineageTag".into(), json!(crate::edit::new_guid()));
        o.insert("levels".into(), Value::Array(levels));
        out.push(Value::Object(o));
    }
    out
}

/// The storage statistics of `DaxModel.json`: per table and column, and per relationship.
fn vpax_statistics(doc: &Value) -> (Vec<Value>, Vec<Value>) {
    let mut tables = Vec::new();
    // column objects by `$id`, for the relationships' references
    let mut by_id: HashMap<String, String> = HashMap::new();
    for t in items(doc.get("Tables")).iter().take(MAX_OBJECTS) {
        let Some(name) = text(t.get("TableName")) else {
            continue;
        };
        let mut cols = Vec::new();
        let mut total = 0u64;
        for c in items(t.get("Columns")).iter().take(MAX_OBJECTS) {
            if let (Some(id), Some(cname)) = (c.get("$id").and_then(Value::as_str), text(c.get("ColumnName")))
            {
                by_id.insert(id.to_string(), format!("{name}[{cname}]"));
            }
            let size = num(c.get("TotalSize"));
            total = total.saturating_add(size);
            cols.push(json!({
                "name": text(c.get("ColumnName")),
                "cardinality": num(c.get("ColumnCardinality")),
                "data_size": num(c.get("DataSize")),
                "dictionary_size": num(c.get("DictionarySize")),
                "hierarchies_size": num(c.get("HierarchiesSize")),
                "total_size": size,
                "encoding": c.get("Encoding").and_then(Value::as_str),
                "row_number": c.get("IsRowNumber").and_then(Value::as_bool).unwrap_or(false),
            }));
        }
        let hier: u64 = items(t.get("UserHierarchies"))
            .iter()
            .map(|h| num(h.get("UsedSize")))
            .fold(0, u64::saturating_add);
        tables.push(json!({
            "name": name,
            "rows": num(t.get("RowsCount")),
            "columns_size": total,
            "user_hierarchies_size": hier,
            "total_size": total.saturating_add(hier),
            "referential_integrity_violations": num(t.get("ReferentialIntegrityViolationCount")),
            "columns": cols,
        }));
    }
    let col = |v: Option<&Value>| -> Option<String> {
        let o = v?.as_object()?;
        let id = o.get("$ref").or_else(|| o.get("$id"))?.as_str()?;
        by_id.get(id).cloned()
    };
    let rels = items(doc.get("Relationships"))
        .iter()
        .take(MAX_OBJECTS)
        .map(|r| {
            json!({
                "name": text(r.get("Name")),
                "from": col(r.get("FromColumn")),
                "to": col(r.get("ToColumn")),
                "used_size_from": num(r.get("UsedSizeFrom")),
                "used_size_to": num(r.get("UsedSizeTo")),
                "missing_keys": num(r.get("MissingKeys")),
                "invalid_rows": num(r.get("InvalidRows")),
            })
        })
        .collect();
    (tables, rels)
}

/// `model.storage_stats` of a new model read from a `.vpax` file: the file's statistics
/// ([`vpax_statistics`]) in the command's shape, `source` `"vpax"`. The file has no segments,
/// partitions or refresh times: those fields are left out, and `segments: true` is refused.
pub(crate) fn vpax_storage_stats(stats: &Value, params: &Value) -> Result<Value, String> {
    crate::params::allow(params, &["table", "columns", "segments", "row_number"])?;
    let only = crate::params::opt_str(params, "table")?;
    let with_columns = crate::params::opt_bool(params, "columns")?.unwrap_or(true);
    let with_row_number = crate::params::opt_bool(params, "row_number")?.unwrap_or(false);
    if crate::params::opt_bool(params, "segments")? == Some(true) {
        return Err("a .vpax file's statistics have no segments: segments need stored data".into());
    }
    let tables = stats
        .get("tables")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let name_of = |t: &Value| {
        t.get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    if let Some(n) = only
        && !tables.iter().any(|t| name_of(t).eq_ignore_ascii_case(n))
    {
        return Err(format!("the .vpax file has no table named '{n}'"));
    }
    let u = |v: &Value, k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0);
    let total: u64 = tables
        .iter()
        .map(|t| u(t, "total_size"))
        .fold(0, u64::saturating_add);
    let sum = |cols: &[Value], k: &str| cols.iter().map(|c| u(c, k)).fold(0u64, u64::saturating_add);
    let out_tables: Vec<Value> = tables
        .iter()
        .filter(|t| only.is_none_or(|n| name_of(t).eq_ignore_ascii_case(n)))
        .map(|t| {
            let cols = t.get("columns").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
            let size = u(t, "total_size");
            let mut v = json!({
                "name": name_of(t),
                "rows": u(t, "rows"),
                "total_size": size,
                "percent_of_model": if total == 0 { 0.0 } else { size as f64 * 100.0 / total as f64 },
                "columns_size": u(t, "columns_size"),
                "dictionary_size": sum(cols, "dictionary_size"),
                "data_size": sum(cols, "data_size"),
                "hierarchy_size": sum(cols, "hierarchies_size"),
                "user_hierarchies_size": u(t, "user_hierarchies_size"),
                "referential_integrity_violations": u(t, "referential_integrity_violations"),
            });
            if with_columns && let Some(o) = v.as_object_mut() {
                let rows = u(t, "rows");
                let list: Vec<Value> = cols
                    .iter()
                    .filter(|c| with_row_number || c.get("row_number").and_then(Value::as_bool) != Some(true))
                    .map(|c| {
                        let card = u(c, "cardinality");
                        json!({
                            "name": c.get("name"),
                            "encoding": c.get("encoding").and_then(Value::as_str).map(str::to_ascii_lowercase),
                            "cardinality": card,
                            "selectivity": if rows == 0 { 0.0 } else { card as f64 / rows as f64 },
                            "is_row_number": c.get("row_number").and_then(Value::as_bool).unwrap_or(false),
                            "dictionary_size": u(c, "dictionary_size"),
                            "data_size": u(c, "data_size"),
                            "hierarchy_size": u(c, "hierarchies_size"),
                            "total_size": u(c, "total_size"),
                        })
                    })
                    .collect();
                o.insert("columns".into(), Value::Array(list));
            }
            v
        })
        .collect();
    let relationships: Vec<Value> = stats
        .get("relationships")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .filter(|r| {
            only.is_none_or(|n| {
                ["from", "to"].iter().any(|k| {
                    r.get(*k)
                        .and_then(Value::as_str)
                        .and_then(|c| c.split_once('['))
                        .is_some_and(|(t, _)| t.eq_ignore_ascii_case(n))
                })
            })
        })
        .map(|r| {
            let (from, to) = (u(r, "used_size_from"), u(r, "used_size_to"));
            json!({
                "name": r.get("name"),
                "from": r.get("from"),
                "to": r.get("to"),
                "size_from": from,
                "size_to": to,
                "size": from.saturating_add(to),
                "missing_keys": u(r, "missing_keys"),
            })
        })
        .collect();
    Ok(json!({
        "source": "vpax",
        "streamed": false,
        "total_size": total,
        "table_count": tables.len(),
        "tables": out_tables,
        "relationships": relationships,
        "extractor": stats.get("extractor"),
        "extraction_date": stats.get("extraction_date"),
        "note": "the statistics the .vpax file records, as its extractor measured them; BIcraft did not read the data",
    }))
}

// ---------------------------------------------------------------------------------------------
// file.open
// ---------------------------------------------------------------------------------------------

/// What [`Session::import_notes`] keeps of the file read.
fn shown_notes(path: &Path, imp: &Imported) -> Value {
    let name: String = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .chars()
        .take(MAX_SHOWN_TEXT)
        .collect();
    let mut unread = match imp.unread.to_json() {
        Value::Array(a) => a,
        _ => Vec::new(),
    };
    let more_unread = imp.unread.len().saturating_sub(unread.len().min(MAX_SHOWN));
    unread.truncate(MAX_SHOWN);
    json!({
        "file": name,
        "format": imp.kind.name(),
        "notes": imp.notes.iter().take(MAX_SHOWN).map(Note::to_json).collect::<Vec<_>>(),
        "more_notes": imp.notes.len().saturating_sub(MAX_SHOWN),
        "unread": unread,
        "more_unread": more_unread,
    })
}

/// `file.open` of a file of this module: the session gets a new, unsaved model.
pub(crate) fn open(
    s: &mut Session,
    path: &Path,
    data_root: Option<std::path::PathBuf>,
) -> Result<Value, String> {
    let mut imp = read_path(path)?;
    // what the window shows (`Session::import_notes`): the places by themselves, not the note
    // that sums them up
    let shown = shown_notes(path, &imp);
    if let Some(n) = imp.unread.note() {
        imp.notes.push(Note::new("unread", n, &[]));
    }
    let notes: Vec<&str> = imp.notes.iter().map(|n| n.text.as_str()).collect();
    let tables = imp.model.tables.len();
    let expressions = imp.model.expressions.len();
    let name = imp.model.name.clone();
    s.source = None;
    s.cache_abf = None;
    s.model = Some(imp.model);
    crate::source_settings::forget_confirmation(s);
    s.model_error = None;
    s.dirty = true;
    s.report = None;
    s.report_error = None;
    s.report_dirty = false;
    s.diagram_layout = None;
    s.editor_settings = None;
    s.data_root = data_root;
    s.vpax_statistics = imp.statistics.clone();
    s.import_notes = Some(shown);
    let mut out = json!({
        "path": path.display().to_string(),
        "format": imp.kind.name(),
        "details": {"type": "new", "note": "read into a new model, not saved yet: save it with file.save_as"},
        "model": {"name": name, "tables": tables, "expressions": expressions},
        "notes": notes,
        "dirty": true,
    });
    if let (Some(st), Some(o)) = (imp.statistics, out.as_object_mut()) {
        o.insert("statistics".into(), st);
    }
    if let Some(o) = out.as_object_mut() {
        o.insert("unread".into(), imp.unread.to_json());
        if let Some(about) = crate::cdm::about_json(&imp.about) {
            o.insert("about".into(), about);
        }
    }
    // a .pbids: each connection's Navigator (source.navigate on the file lists it)
    if imp.kind == Kind::Pbids
        && let Ok(bytes) = read_capped(path, MAX_TEXT_BYTES)
        && let Ok(nav) = pbids_navigation(&bytes)
        && let Some(o) = out.as_object_mut()
    {
        o.insert("connections".into(), Value::Array(nav));
    }
    Ok(out)
}
